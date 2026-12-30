//! Fold opencode stream rows and verify the completed turn against its export.

use brokkr_protocol::process::MonoInstant;
use std::path::Path;

use brokkr_core::seat::OPENCODE_TRANSCRIPT_KIND;
use serde_json::{json, Map, Value};
use thiserror::Error;

use super::escapes::without_ansi;
use super::spawn::{
    refuse_config_bindings, spawn_fed_clean, BindingConflict, ConcludeError, Unstarted,
};
use super::stderr::StderrEnd;
use super::step::{Emitted, Step};
use super::stream_turn::{plain, streamed_lines, Line, Turn};
use super::{AdapterKind, Invocation, LaunchTerminal};
use crate::drivers::kept_rejoin::{checked_decline, track_launch, Decline};
use crate::drivers::opencode::launch::{LaunchError, Pin, Plan};
use crate::drivers::{opencode::workspace_tool, LaunchContext};
use crate::secret;
use crate::{PreSessionRefusal, RefusalClass};

mod export;
pub(crate) use export::WarmMismatch;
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
    #[error("opencode stream session differs from the engine id")]
    OfferedSession,
    #[error("opencode export did not find the offered session")]
    ExportMissing,
    #[error("opencode export names a different session")]
    ExportSession,
    #[error("opencode export names a different session directory")]
    ExportDirectory,
    #[error("opencode export does not contain the recorded pre-turn history")]
    ExportHistory,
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
    #[error("opencode warned about configuration")]
    ConfigWarning,
    #[error("opencode completed a tool other than the workspace hands tool")]
    BoxedTool,
    #[error("opencode's workspace hands server did not start: {0}")]
    HandsUnavailable(String),
    #[error("opencode's stderr could not be read to EOF")]
    Stderr,
    #[error("opencode refused launch or exited with code {0}")]
    Exit(i32),
    #[error("opencode reported {name}{status}", status = .status.map(|code| format!(" (HTTP {code})")).unwrap_or_default())]
    Provider { name: String, status: Option<u16> },
    #[error(
        "opencode reported provider.no-route: model '{model}' is unavailable or {key} is unset"
    )]
    Unavailable { model: String, key: String },
    #[error(
        "not_logged_in: opencode reported provider.no-route for '{model}'; run `{sign_in}`",
        sign_in = crate::drivers::opencode::auth::SIGN_IN
    )]
    UltraUnavailable { model: String },
    #[error(
        "quota_exhausted: opencode's Google AI Ultra plan allowance or limit was reached{status}",
        status = .status.map(|code| format!(" (HTTP {code})")).unwrap_or_default()
    )]
    UltraQuota { status: Option<u16> },
    #[error("opencode export could not be read for the turn")]
    Export,
    #[error("opencode export could not be spawned for the turn")]
    ExportSpawn,
    #[error("opencode export timed out before finishing")]
    ExportTimedOut,
    #[error(
        "opencode export exceeded the {cap}-byte size bound",
        cap = brokkr_core::seat::TRANSCRIPT_SOURCE_CAP
    )]
    ExportTooLarge,
    #[error("opencode export does not name a served model and effort")]
    ExportModel,
    #[error("opencode export disagrees with the pin '{expected}' and names '{served}'")]
    Substitution { expected: String, served: String },
    #[error("opencode result file already existed before the turn started")]
    StaleResult,
    #[error(
        "opencode result path holds a {kind}, not a regular file{after}",
        after = .after.map(|cause| format!(" (after {cause})")).unwrap_or_default()
    )]
    NonFileResult {
        kind: ResultEntryKind,
        after: Option<WarmMismatch>,
    },
    #[error(transparent)]
    Launch(LaunchError),
    #[error(transparent)]
    UltraCredential(crate::drivers::opencode::auth::StageError),
    #[error(transparent)]
    StagedRefresh(#[from] crate::drivers::secret_mask::StagedRefreshError),
    #[error(transparent)]
    Spawn(#[from] Unstarted),
    #[error(transparent)]
    Conclude(#[from] ConcludeError),
}

impl From<LaunchError> for TurnError {
    fn from(error: LaunchError) -> Self {
        match error {
            LaunchError::UltraCredential(error) => Self::UltraCredential(error),
            other => Self::Launch(other),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ResultEntryKind {
    Directory,
    Symlink,
    Other,
}

impl ResultEntryKind {
    fn of(kind: std::fs::FileType) -> Self {
        if kind.is_dir() {
            Self::Directory
        } else if kind.is_symlink() {
            Self::Symlink
        } else {
            Self::Other
        }
    }
}

impl std::fmt::Display for ResultEntryKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Directory => "directory",
            Self::Symlink => "symbolic link",
            Self::Other => "special file",
        })
    }
}

#[derive(Default)]
struct Fold {
    session: String,
    answer: String,
    finish: Option<FinishReason>,
    finished_message: Option<String>,
    boxed: bool,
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
        if !matches!(row.event, Event::Error { .. }) {
            self.check_session(&row.session)?;
        }
        self.finish = None;
        self.worked |= !matches!(row.event, Event::Unknown | Event::Error { .. });
        match row.event {
            Event::StepStart => emit(&Emitted::new(Step::TurnStarted, json!({}))),
            Event::Text { part } => self.answer.push_str(&part.text),
            Event::Reasoning | Event::Unknown => {}
            Event::ToolUse { part } => {
                if self.boxed
                    && part.state.status == wire::ToolStatus::Completed
                    && part.tool != workspace_tool()
                {
                    return Err(TurnError::BoxedTool);
                }
                // One invocation is one judged turn: the tool checkpoint
                // names that positive turn and only seat-record fields
                // (decision 0175).
                emit(&Emitted::new(
                    Step::SeatTurn,
                    json!({"turn": 1, "tool": part.tool}),
                ));
            }
            Event::StepFinish { part } => {
                self.finish = Some(part.reason);
                self.totals.add(&part);
                self.finished_message = part.message;
            }
            Event::Error { error } => return Err(error.refusal(pin)),
        }
        Ok(())
    }

    fn check_session(&mut self, session: &str) -> Result<(), TurnError> {
        if !brokkr_core::seat::is_opencode_session_id(session) {
            return Err(TurnError::Session);
        }
        if self.offered.as_ref().is_some_and(|id| id != session) {
            return Err(TurnError::OfferedSession);
        }
        if self.session.is_empty() {
            session.clone_into(&mut self.session);
        } else if self.session != session {
            return Err(TurnError::Session);
        }
        Ok(())
    }

    fn ended(&self, code: i32) -> Result<(), TurnError> {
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

fn emit_decline(
    secrets: &crate::drivers::secret_mask::AttemptSecrets,
    decline: &Decline,
    emit: &mut dyn FnMut(&Emitted),
) -> Result<(), TurnError> {
    // Snapshot the checked row. The live emitter refreshes this same mask.
    let row = checked_decline(
        AdapterKind::Opencode,
        OPENCODE_TRANSCRIPT_KIND,
        decline,
        &secrets.current(),
        TurnError::MaskedAddress,
    )?;
    emit(&row);
    Ok(())
}

pub(crate) fn invoke(
    mut plan: Plan,
    ctx: &LaunchContext<'_>,
    observed_version: Option<String>,
    attempt_deadline: Option<MonoInstant>,
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, TurnError> {
    let (outcome, started) = track_launch(emit, |emit| {
        invoke_turn(&mut plan, ctx, observed_version, attempt_deadline, emit)
    });
    if let Some(decline) = plan.decline.as_ref().filter(|_| !started) {
        let checkpoint = emit_decline(&ctx.secrets, decline, emit);
        // A masked checkpoint must not replace the typed config refusal.
        if !matches!(outcome, Err(TurnError::ConfigWarning)) {
            checkpoint?;
        }
    }
    ctx.secrets.verify_staged().map_err(TurnError::from)?;
    outcome
}

fn invoke_turn(
    plan: &mut Plan,
    ctx: &LaunchContext<'_>,
    observed_version: Option<String>,
    attempt_deadline: Option<MonoInstant>,
    emit: &mut dyn FnMut(&Emitted),
) -> Result<Invocation, TurnError> {
    let proof = session::TurnProof::prepare(plan, ctx, observed_version, attempt_deadline)?;
    if let Some(decline) = &plan.decline {
        eprintln!("{}", decline_diagnostic(decline, &ctx.secrets.current()));
    }
    plan.check_isolation()?;
    require_absent(result_path(ctx.input))?;
    let mut fold = match run_turn(plan, ctx, emit)? {
        TurnOutcome::Fold(fold) => fold,
        TurnOutcome::Refused(invocation) => return Ok(invocation),
    };
    let confirmed = proof.complete(plan, ctx, &fold, emit)?;
    emit(&Emitted::new(Step::TurnCompleted, json!({"turn": 1})));
    let id = std::mem::take(&mut fold.session);
    let mut invocation = answer(fold, &plan.pin, &ctx.secrets.current());
    confirmed.publish(plan, ctx, id, &mut invocation, emit)?;
    Ok(invocation)
}

pub(super) fn result_path(input: &Value) -> Option<&Path> {
    input
        .get("result_path")
        .and_then(Value::as_str)
        .map(Path::new)
}

fn inspect_result(path: &Path) -> Result<Option<std::fs::FileType>, std::io::Error> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
        Ok(meta) => Ok(Some(meta.file_type())),
    }
}

fn require_absent(path: Option<&Path>) -> Result<(), TurnError> {
    match path.map(inspect_result) {
        None | Some(Ok(None)) => Ok(()),
        Some(Ok(Some(kind))) if !kind.is_file() => Err(TurnError::NonFileResult {
            kind: ResultEntryKind::of(kind),
            after: None,
        }),
        Some(_) => Err(TurnError::StaleResult),
    }
}

pub(super) fn post_turn_result_error(path: Option<&Path>, mismatch: WarmMismatch) -> TurnError {
    match path.map(inspect_result) {
        Some(Ok(Some(kind))) if !kind.is_file() => TurnError::NonFileResult {
            kind: ResultEntryKind::of(kind),
            after: Some(mismatch),
        },
        _ => mismatch.error(),
    }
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
        &ctx.secrets.verified_bindings()?,
        super::spawn::Hints::Apply,
        None,
    )?;
    let mut fold = Fold {
        offered: Some(plan.session.clone()),
        boxed: plan.boxed,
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
    );
    let turn = turn?;
    check_logs(turn.captured.bytes(), plan.boxed)?;
    if let Some(error) = fold.error.take() {
        return refused_row(error, fold.worked, &ctx.secrets.current()).map(TurnOutcome::Refused);
    }
    complete_stream(&turn)?;
    match fold.ended(turn.exit_code) {
        Ok(()) => Ok(TurnOutcome::Fold(fold)),
        Err(TurnError::Exit(code)) => Ok(TurnOutcome::Refused(invocation(
            code,
            None,
            Map::new(),
            None,
        ))),
        Err(error) => Err(error),
    }
}

/// Classify captured diagnostics in place. Only validated server names leave the driver.
pub(crate) fn check_logs(stderr: &[u8], boxed: bool) -> Result<(), TurnError> {
    let text = without_ansi(&String::from_utf8_lossy(stderr));
    if text
        .lines()
        .any(|line| line.contains("configuration normalization diagnostic"))
    {
        return Err(TurnError::ConfigWarning);
    }
    for line in text.lines() {
        if boxed {
            if let Some(server) = failed_mcp_server(line) {
                return Err(TurnError::HandsUnavailable(server));
            }
        }
        if line.contains("permission requested:") && line.trim_end().ends_with("; auto-rejecting") {
            return Err(TurnError::SoftDenial);
        }
    }
    Ok(())
}

fn failed_mcp_server(line: &str) -> Option<String> {
    if !line.contains("message=\"mcp connect failed\"") {
        return None;
    }
    let server = server_field(line)
        .filter(|name| plain(name))
        .unwrap_or("unknown");
    Some(server.into())
}

fn server_field(mut rest: &str) -> Option<&str> {
    while let Some((field, tail)) = next_field(rest) {
        if let Some(raw) = field.strip_prefix("server=") {
            return field_value(raw);
        }
        rest = tail;
    }
    None
}

fn next_field(rest: &str) -> Option<(&str, &str)> {
    let rest = rest.trim_start_matches(|ch: char| ch.is_ascii_whitespace());
    if rest.is_empty() {
        return None;
    }
    let mut quoted = false;
    for (idx, ch) in rest.char_indices() {
        if ch == '"' {
            quoted = !quoted;
        } else if !quoted && ch.is_ascii_whitespace() {
            return Some((&rest[..idx], &rest[idx..]));
        }
    }
    Some((rest, ""))
}

fn field_value(raw: &str) -> Option<&str> {
    match raw.strip_prefix('"') {
        Some(quoted) => quoted.strip_suffix('"'),
        None => Some(raw),
    }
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
    let (class, status) = match &error {
        TurnError::UltraQuota { status } if !worked => {
            (RefusalClass::RateLimit, status.map(i64::from))
        }
        TurnError::Provider { status, .. } if !worked => {
            let code = status.map(i64::from);
            let class = if code == Some(429) {
                RefusalClass::RateLimit
            } else {
                RefusalClass::Other
            };
            (class, code)
        }
        TurnError::Unavailable { .. } | TurnError::UltraUnavailable { .. } if !worked => {
            (RefusalClass::Other, None)
        }
        _ => return Err(error),
    };
    let words = secret::mask_projected(&without_ansi(&error.to_string()), bindings);
    let refusal = PreSessionRefusal::from_parts(class, words, status, None);
    Ok(invocation(1, Some(refusal), Map::new(), None))
}

pub(crate) fn check_bindings(
    bindings: &[secret::BoundSecret],
    env: &std::collections::BTreeMap<String, std::ffi::OsString>,
    key: Option<&str>,
) -> Result<(), BindingConflict> {
    refuse_config_bindings("opencode", bindings, env, &["OPENCODE_"], key)
}

fn answer(fold: Fold, pin: &Pin, bindings: &[secret::BoundSecret]) -> Invocation {
    let mut session_meta = Map::new();
    session_meta.insert("model".into(), Value::from(pin.model.as_str()));
    session_meta.insert("effort".into(), Value::from(pin.effort.as_str()));
    session_meta.insert("num_turns".into(), Value::from(1));
    session_meta.extend(fold.totals.record(!pin.is_ultra()));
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
        failure_diagnostic: String::new(),
        stderr: String::new(),
        state: None,
        refusal,
        refusal_after_start: None,
        answer,
        launch: LaunchTerminal::Cold,
        result_exists: None,
    }
}

#[cfg(test)]
pub(crate) mod tests;
