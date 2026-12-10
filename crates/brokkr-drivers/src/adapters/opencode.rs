//! Fold opencode stream rows and verify the completed turn against its export.

use std::io::Read;

use serde_json::{json, Map, Value};
use thiserror::Error;

use super::escapes::without_ansi;
use super::spawn::{spawn_fed_clean, ConcludeError, FoldDisposition, Unstarted};
use super::stderr::StderrEnd;
use super::step::{Emitted, Step};
use super::stream_turn::{plain, streamed_lines, Line, Turn};
use super::{Invocation, LaunchTerminal};
use crate::drivers::opencode::launch::{check_managed, LaunchError, Pin, Plan};
use crate::drivers::{ArgvBuilder, LaunchContext};
use crate::hands::SERVER_NAME;
use crate::secret;
use crate::{PreSessionRefusal, RefusalClass};

mod export;
mod wire;
use wire::{Event, FinishReason, Row, Usage};

#[derive(Debug, Error)]
pub(crate) enum TurnError {
    #[error("opencode wrote an unreadable stream row")]
    Row,
    #[error("opencode stream did not name one session")]
    Session,
    #[error("opencode ended on an auto-rejected permission request")]
    SoftDenial,
    #[error("opencode stream ended without a final step_finish with reason stop")]
    Incomplete,
    #[error("opencode's workspace hands server did not start")]
    HandsUnavailable,
    #[error("opencode's stderr could not be read to EOF")]
    Stderr,
    #[error("opencode refused launch or exited with code {0}")]
    Exit(i32),
    #[error("opencode reported {name}{status}", status = .status.map(|code| format!(" (HTTP {code})")).unwrap_or_default())]
    Provider { name: String, status: Option<u16> },
    #[error("opencode reported UnknownError: model '{model}' was not found or {key} is unset")]
    Unavailable { model: String, key: String },
    #[error("opencode export could not be read for the turn")]
    Export,
    #[error("opencode export disagrees with the pin '{expected}' and names '{served}'")]
    Substitution { expected: String, served: String },
    #[error("opencode cannot bind the configuration variable {0}")]
    Binding(String),
    #[error(transparent)]
    Launch(#[from] LaunchError),
    #[error(transparent)]
    Spawn(#[from] Unstarted),
    #[error(transparent)]
    Conclude(#[from] ConcludeError),
}

#[derive(Default)]
struct Fold {
    session: String,
    answer: String,
    finish: Option<FinishReason>,
    totals: Usage,
    error: Option<TurnError>,
    worked: bool,
}

impl Fold {
    fn read(
        &mut self,
        bytes: &[u8],
        pin: &Pin,
        emit: &mut dyn FnMut(&Emitted),
    ) -> Result<(), TurnError> {
        let row: Row = serde_json::from_slice(bytes).map_err(|_| TurnError::Row)?;
        if !plain(&row.session) {
            return Err(TurnError::Session);
        }
        if self.session.is_empty() {
            self.session = row.session;
        } else if self.session != row.session {
            return Err(TurnError::Session);
        }
        self.finish = None;
        self.worked |= !matches!(row.event, Event::Unknown | Event::Error { .. });
        match row.event {
            Event::StepStart => emit(&Emitted::new(Step::TurnStarted, json!({}))),
            Event::Text { part } => self.answer.push_str(&part.text),
            Event::Reasoning | Event::Unknown => {}
            Event::ToolUse { part } => emit(&Emitted::new(
                Step::SeatTurn,
                json!({"tool": part.tool, "status": part.state.status}),
            )),
            Event::StepFinish { part } => {
                self.finish = Some(part.reason);
                self.totals.add(&part);
            }
            Event::Error { error } => return Err(error.refusal(pin)),
        }
        Ok(())
    }

    fn ended(&self, code: i32, stderr: &[u8]) -> Result<(), TurnError> {
        let text = without_ansi(&String::from_utf8_lossy(stderr));
        if text.lines().any(|line| {
            line.contains("permission requested:") && line.trim_end().ends_with("; auto-rejecting")
        }) {
            return Err(TurnError::SoftDenial);
        }
        if self.finish == Some(FinishReason::ToolCalls) {
            return Err(TurnError::SoftDenial);
        }
        if code != 0 {
            return Err(TurnError::Exit(code));
        }
        match self.finish {
            Some(FinishReason::Stop) => Ok(()),
            _ => Err(TurnError::Incomplete),
        }
    }
}

pub(crate) fn invoke(
    plan: &Plan,
    ctx: &LaunchContext<'_>,
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, TurnError> {
    check_bindings(ctx.bindings, &plan.env, &plan.pin.key)?;
    let fed = spawn_fed_clean(
        &plan.argv,
        ctx.prompt,
        &plan.directory,
        &plan.env,
        ctx.bindings,
    )?;
    let mut fold = Fold::default();
    let turn = streamed_lines(
        fed,
        &mut fold,
        |fold, row| match fold.read(row, &plan.pin, emit) {
            Ok(()) => Line::Read,
            Err(error) => {
                fold.error = Some(error);
                Line::Unsettled
            }
        },
        |fold| fold.finish.is_some(),
    )?;
    if plan.boxed && hands_unavailable(turn.captured.bytes()) {
        return Err(TurnError::HandsUnavailable);
    }
    if let Some(error) = fold.error.take() {
        return refused_row(error, fold.worked, ctx.bindings);
    }
    complete_stream(&turn)?;
    match fold.ended(turn.exit_code, turn.captured.bytes()) {
        Ok(()) => {}
        Err(TurnError::Exit(code)) => return Ok(invocation(code, None, Map::new(), None)),
        Err(error) => return Err(error),
    }
    verify_export(plan, ctx, &fold.session)?;
    emit(&Emitted::new(Step::TurnCompleted, json!({"turn": 1})));
    Ok(answer(fold, &plan.pin, ctx.bindings))
}

/// Classify the captured diagnostic in place. None of its words leave the driver.
fn hands_unavailable(stderr: &[u8]) -> bool {
    let text = without_ansi(&String::from_utf8_lossy(stderr));
    text.lines().any(|line| {
        line.contains("message=\"server unavailable\"")
            && line
                .split_ascii_whitespace()
                .any(|field| field.strip_prefix("key=") == Some(SERVER_NAME))
    })
}

fn complete_stream(turn: &Turn) -> Result<(), TurnError> {
    if turn.unread {
        return Err(TurnError::Row);
    }
    if !matches!(turn.captured.end(), StderrEnd::Eof) {
        return Err(TurnError::Stderr);
    }
    Ok(())
}

fn refused_row(
    error: TurnError,
    worked: bool,
    bindings: &[secret::BoundSecret],
) -> Result<Invocation, TurnError> {
    let status = match &error {
        TurnError::Provider { status, .. } if !worked => status.map(i64::from),
        TurnError::Unavailable { .. } if !worked => None,
        _ => return Err(error),
    };
    let class = if status == Some(429) {
        RefusalClass::RateLimit
    } else {
        RefusalClass::Other
    };
    let words = secret::mask_projected(&without_ansi(&error.to_string()), bindings);
    let refusal = PreSessionRefusal::from_parts(class, words, status, None);
    Ok(invocation(1, Some(refusal), Map::new(), None))
}

fn check_bindings(
    bindings: &[secret::BoundSecret],
    env: &std::collections::BTreeMap<String, std::ffi::OsString>,
    key: &str,
) -> Result<(), TurnError> {
    for binding in bindings {
        let name = binding.name();
        if name.starts_with("OPENCODE_")
            || name.starts_with("XDG_")
            || (env.contains_key(name) && name != key)
        {
            return Err(TurnError::Binding(name.into()));
        }
    }
    Ok(())
}

fn verify_export(plan: &Plan, ctx: &LaunchContext<'_>, session: &str) -> Result<(), TurnError> {
    check_managed(&plan.managed)?;
    let argv = ArgvBuilder::new(ctx.bin).args(["export", session]).build();
    let mut fed = spawn_fed_clean(&argv, "", &plan.directory, &plan.env, ctx.bindings)?;
    let mut output = Vec::new();
    let read = fed.take_stdout().read_to_end(&mut output);
    let (status, stderr) = fed.conclude(FoldDisposition::of(read.is_err(), true))?;
    let _ = stderr.take(true);
    read.ok().ok_or(TurnError::Export)?;
    if !status.success() {
        return Err(TurnError::Export);
    }
    export::verify(&output, session, &plan.pin)
}

fn answer(fold: Fold, pin: &Pin, bindings: &[secret::BoundSecret]) -> Invocation {
    let mut session_meta = Map::new();
    session_meta.insert("model".into(), Value::from(pin.model.as_str()));
    session_meta.insert("effort".into(), Value::from(pin.effort.as_str()));
    session_meta.insert("num_turns".into(), Value::from(1));
    session_meta.extend(fold.totals.record());
    session_meta.insert(
        "transcript".into(),
        crate::transcript::Transcript::none().value(),
    );
    invocation(
        0,
        None,
        session_meta,
        Some(Value::String(secret::mask_projected(
            &fold.answer,
            bindings,
        ))),
    )
}

fn invocation(
    exit_code: i32,
    refusal: Option<PreSessionRefusal>,
    session_meta: Map<String, Value>,
    answer: Option<Value>,
) -> Invocation {
    Invocation {
        exit_code,
        session_meta,
        notes: String::new(),
        stderr: String::new(),
        state: None,
        refusal,
        answer,
        launch: LaunchTerminal::Cold,
        result_exists: None,
    }
}

#[cfg(test)]
mod tests;
