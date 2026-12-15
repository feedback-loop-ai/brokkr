//! Fold opencode stream rows and verify the completed turn against its export.

use brokkr_core::seat::OPENCODE_TRANSCRIPT_KIND;
use serde_json::{json, Map, Value};
use thiserror::Error;

use super::escapes::without_ansi;
use super::spawn::{spawn_fed_clean, ConcludeError, Unstarted};
use super::stderr::StderrEnd;
use super::step::{Emitted, Step};
use super::stream_turn::{plain, streamed_lines, Line, Turn};
use super::{AdapterKind, Invocation, LaunchTerminal};
use crate::drivers::kept_rejoin::{checked_retraction, publish_decline, track_launch, Decline};
use crate::drivers::opencode::launch::{check_managed, LaunchError, Pin, Plan, REJOIN};
use crate::drivers::LaunchContext;
use crate::hands::SERVER_NAME;
use crate::secret;
use crate::{PreSessionRefusal, RefusalClass};

mod export;
mod session;
pub(crate) use session::kept_directory;
mod wire;
use wire::{Event, FinishReason, Row, Usage};

#[derive(Debug, Error)]
pub(crate) enum TurnError {
    #[error("opencode wrote an unreadable stream row")]
    Row,
    #[error("opencode stream did not name one session")]
    Session,
    #[error("opencode stream session differs from the offered id")]
    OfferedSession,
    #[error("opencode refused the rejoin: Session not found")]
    UnknownSession(String),
    #[error("opencode export names a different session")]
    ExportSession,
    #[error("opencode export names a different session directory")]
    ExportDirectory,
    #[error("opencode export does not show the current turn appended")]
    ExportTurn,
    #[error("could not keep the opencode transcript: {0}")]
    Keep(#[source] std::io::Error),
    #[error("opencode cannot publish the session address losslessly")]
    MaskedAddress,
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
    finished_part: Option<export::FinishedPart>,
    offered: Option<String>,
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
        if !brokkr_core::seat::is_opencode_session_id(&row.session) {
            return Err(TurnError::Session);
        }
        if self.offered.as_ref().is_some_and(|id| id != &row.session) {
            return Err(TurnError::OfferedSession);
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
                self.finished_part = Some(part.identity);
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

fn decline_diagnostic(decline: &Decline, bindings: &[secret::BoundSecret]) -> String {
    let words = without_ansi(&decline.to_string());
    format!(
        "opencode rejoin declined: {}",
        secret::mask_projected(&words, bindings)
    )
}

pub(crate) fn invoke(
    mut plan: Plan,
    ctx: &LaunchContext<'_>,
    observed_version: Option<String>,
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, TurnError> {
    let (outcome, started) = track_launch(emit, |emit| {
        invoke_turn(&mut plan, ctx, observed_version, emit)
    });
    if let Err(TurnError::UnknownSession(id)) = &outcome {
        emit(&checked_retraction(
            AdapterKind::Opencode,
            OPENCODE_TRANSCRIPT_KIND,
            id,
            REJOIN.version,
            &ctx.secrets.current(),
            TurnError::MaskedAddress,
        )?);
    }
    if !started {
        publish_decline(
            AdapterKind::Opencode,
            OPENCODE_TRANSCRIPT_KIND,
            plan.decline.as_ref(),
            &ctx.secrets.current(),
            &mut *emit,
            TurnError::MaskedAddress,
        )?;
    }
    outcome
}

fn invoke_turn(
    plan: &mut Plan,
    ctx: &LaunchContext<'_>,
    observed_version: Option<String>,
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, TurnError> {
    let proof = session::TurnProof::prepare(plan, ctx, observed_version)?;
    if let Some(decline) = &plan.decline {
        eprintln!("{}", decline_diagnostic(decline, &ctx.secrets.current()));
    }
    check_managed(&plan.managed)?;
    let mut fold = match run_turn(plan, ctx, emit)? {
        TurnOutcome::Fold(fold) => fold,
        TurnOutcome::Refused(invocation) => return Ok(invocation),
    };
    let confirmed = proof.complete(plan, ctx, &fold)?;
    emit(&Emitted::new(Step::TurnCompleted, json!({"turn": 1})));
    let id = std::mem::take(&mut fold.session);
    let mut invocation = answer(fold, &plan.pin, &ctx.secrets.current());
    confirmed.publish(plan, ctx, id, &mut invocation, emit)?;
    Ok(invocation)
}

enum TurnOutcome {
    Fold(Fold),
    Refused(Invocation),
}

fn run_turn(
    plan: &Plan,
    ctx: &LaunchContext<'_>,
    emit: &mut dyn FnMut(&Emitted),
) -> Result<TurnOutcome, TurnError> {
    let fed = spawn_fed_clean(
        &plan.argv,
        ctx.prompt,
        &plan.directory,
        &plan.env,
        &ctx.secrets.current(),
    )?;
    let mut fold = Fold {
        offered: plan.offered.clone(),
        ..Fold::default()
    };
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
        return refused_row(error, fold.worked, &ctx.secrets.current()).map(TurnOutcome::Refused);
    }
    complete_stream(&turn)?;
    match (
        fold.ended(turn.exit_code, turn.captured.bytes()),
        &plan.offered,
    ) {
        (Ok(()), _) => Ok(TurnOutcome::Fold(fold)),
        (Err(TurnError::Exit(1)), Some(id)) if session::session_missing(turn.captured.bytes()) => {
            Err(TurnError::UnknownSession(id.clone()))
        }
        (Err(TurnError::Exit(code)), _) => Ok(TurnOutcome::Refused(invocation(
            code,
            None,
            Map::new(),
            None,
        ))),
        (Err(error), _) => Err(error),
    }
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

pub(crate) fn check_bindings(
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
pub(crate) mod tests;
