//! Muse Code's provisional, unboxed level-one driver.

mod calls;
mod fold;
pub(crate) mod gate;
mod launch;
mod proof;
mod steps;
mod wire;

use std::os::fd::{AsFd, BorrowedFd};

use serde_json::{json, Map, Value};

use super::{DriverError, DriverRun, HarnessDriver, LaunchContext, VersionProbeTarget};
use crate::adapters::escapes::without_ansi;
use crate::adapters::spawn::{
    refuse_config_bindings, spawn_fed_clean, ConcludeError, FedChild, Hints, Unstarted,
};
use crate::adapters::stderr::StderrEnd;
use crate::adapters::step::{Emitted, Step};
use crate::adapters::stream_turn::{streamed_lines, Line, Turn};
use crate::adapters::{Invocation, LaunchTerminal};
use crate::overrides::Override;
use crate::{secret, PreSessionRefusal, RefusalClass};

use fold::Fold;
pub(crate) use launch::binary;
use launch::Plan;

pub(super) const MODEL_FLAG: &str = "--model";
pub(super) const EFFORT_FLAG: &str = "--reasoning-effort";

#[derive(Debug, thiserror::Error)]
enum Error {
    #[error("muse wrote an unreadable stream row")]
    Row,
    #[error("muse stream does not name one session in the measured schema")]
    Session,
    #[error("muse stream ended without a model configuration")]
    MissingInit,
    #[error("muse stream ended without a terminal row")]
    MissingTerminal,
    #[error("muse completed without an answer")]
    EmptyAnswer,
    #[error("muse stream ended with an unknown terminal row: {0}")]
    UnknownTerminal(String),
    #[error("muse turn failed: {0}")]
    Failed(String),
    #[error("muse {source_name} reported unexpected run outcome '{reported}'")]
    RunOutcome {
        source_name: &'static str,
        reported: String,
    },
    #[error("muse refused with exit {code}: {reason}")]
    Exit { code: i32, reason: String },
    #[error("muse provider refusal (HTTP {status}): {reason}")]
    Provider { status: u16, reason: String },
    #[error("muse launch refused: login credential is unavailable or malformed; run muse login")]
    Credential,
    #[error("muse permission refused: {0}")]
    ToolDenied(String),
    #[error("muse reported a hidden model call")]
    Hidden,
    #[error("muse stderr could not be read to EOF")]
    Stderr,
    #[error("muse export could not be read or verified for the turn")]
    Export,
    #[error("muse pin '{expected}' differs from reported model '{served}'")]
    Model { expected: String, served: String },
    #[error("muse pin '{expected}' differs from reported model label '{served}'")]
    Label { expected: String, served: String },
    #[error("muse {source_name} call evidence '{subject}': {problem}")]
    CallEvidence {
        source_name: &'static str,
        subject: String,
        problem: calls::Problem,
    },
    #[error("muse JSON object carries a non-string model field '{0}'")]
    UncheckedModel(String),
    #[error("muse JSON object carries duplicate key '{0}'")]
    DuplicateKey(String),
    #[error("muse session log could not be read or verified for the turn")]
    SessionLog,
    #[error("muse hook decision log could not be read or verified for the turn")]
    DecisionLog,
    #[error("muse wrote an unreadable tool command or result")]
    ShellResult,
    #[error("muse tool '{0}' is not admitted to this seat")]
    UnauditedTool(String),
    #[error("muse hook did not complete with rewrite_selected for call {0}")]
    HookFailed(String),
    #[error("muse tool call lacks a matching allow decision: {0}")]
    Unaudited(String),
    #[error(transparent)]
    Conclude(#[from] ConcludeError),
    #[error(transparent)]
    Spawn(#[from] Unstarted),
}

#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub(crate) struct MuseDriver;

pub(crate) enum Launch {
    Ready(Box<Plan>),
    MissingCredential,
}

impl HarnessDriver for MuseDriver {
    type Plan = Launch;

    fn binary_override(&self) -> Override {
        Override::MuseBin
    }

    fn driver_name(&self) -> String {
        crate::adapter_data::AdapterKind::Muse
            .capability_name()
            .to_owned()
    }

    fn provider_name(&self) -> &'static str {
        "muse"
    }

    fn plan_launch(&self, ctx: &LaunchContext<'_>, _probe: bool) -> Result<Launch, DriverError> {
        match Plan::build(ctx) {
            Ok(plan) => Ok(Launch::Ready(Box::new(plan))),
            Err(launch::Error::Credential(_)) => Ok(Launch::MissingCredential),
            Err(error) => Err(masked(error, &ctx.secrets.current())),
        }
    }

    fn pre_spawn_check(
        &self,
        launch: &Self::Plan,
        ctx: &LaunchContext<'_>,
    ) -> Result<(), DriverError> {
        let Launch::Ready(plan) = launch else {
            return Ok(());
        };
        let bindings = ctx.secrets.current();
        refuse_config_bindings("muse", &bindings, &plan.env, &["MUSE_", "TBH_"], None)
            .map_err(|conflict| masked(conflict, &bindings))
    }

    fn execute(
        &self,
        launch: Launch,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        let Launch::Ready(plan) = launch else {
            return Ok(pre_session_refusal(
                None,
                &Error::Credential,
                &ctx.secrets.current(),
            ));
        };
        execute_with(&plan, ctx, run, &mut || plan.lock())
    }
}

fn execute_with(
    plan: &Plan,
    ctx: &LaunchContext<'_>,
    run: &mut DriverRun<'_>,
    acquire_lock: &mut dyn FnMut() -> Result<launch::LoginLock, launch::Error>,
) -> Result<Invocation, DriverError> {
    let bindings = ctx.secrets.current();
    let login = acquire_lock().map_err(|error| masked(error, &bindings))?;
    verify_stage(plan, &bindings)?;
    let target = VersionProbeTarget::Isolated {
        bin: &plan.argv[0],
        workdir: &plan.workdir,
        env: &plan.env,
        hints: Hints::Omit,
        inherit: Some(login.as_fd()),
    };
    super::version_check::check_launch_version(
        "muse",
        Some(&target),
        ctx.input,
        run.probe.requested(),
        &bindings,
        false,
    )?;
    verify_stage(plan, &bindings)?;
    turn(plan, run, &bindings, login.as_fd()).map_err(|error| masked(error, &bindings))
}

fn verify_stage(plan: &Plan, bindings: &[secret::BoundSecret]) -> Result<(), DriverError> {
    plan.verify_stage().map_err(|error| masked(error, bindings))
}

fn turn(
    plan: &Plan,
    run: &mut DriverRun<'_>,
    bindings: &[secret::BoundSecret],
    login: BorrowedFd<'_>,
) -> Result<Invocation, Error> {
    let child = spawn_fed_clean(
        &plan.argv,
        "",
        &plan.workdir,
        &plan.env,
        bindings,
        Hints::Omit,
        Some(login),
    )?;
    turn_on(child, plan, run, bindings, login)
}

fn turn_on(
    child: FedChild,
    plan: &Plan,
    run: &mut DriverRun<'_>,
    bindings: &[secret::BoundSecret],
    login: BorrowedFd<'_>,
) -> Result<Invocation, Error> {
    let mut fold = Fold::default();
    let mut fault = None;
    let turn = streamed_lines(
        child,
        &mut fold,
        |fold, row| match fold.read(row, &plan.pin.model) {
            Ok(()) => Line::Read,
            Err(error) => {
                fault = Some(error);
                Line::Unsettled
            }
        },
        |fold| fold.terminal.is_some(),
    )?;
    if let Some(error) = fault {
        return Err(error);
    }
    complete_stream(&turn)?;
    let answer = match fold.answer(turn.exit_code, turn.captured.bytes()) {
        Ok(answer) => answer,
        Err(error) => {
            if let Some(status) = pre_session_status(&error, fold.worked) {
                return Ok(pre_session_refusal(status, &error, bindings));
            }
            return Err(error);
        }
    };
    let session = fold.session.ok_or(Error::Session)?;
    let (expected_steps, usage) = fold.expected_steps()?;
    let exported = proof::export(plan, session, expected_steps, bindings, login)?;
    proof::audit(plan, session, &fold, &exported)?;
    let mut session_meta = usage.record();
    session_meta.insert("model".into(), Value::from(plan.pin.model.as_str()));
    session_meta.insert("num_turns".into(), Value::from(1));
    session_meta.insert(
        "transcript".into(),
        crate::transcript::Transcript::none().value(),
    );
    (run.emit)(&Emitted::new(Step::TurnCompleted, json!({"turn": 1})));
    Ok(Invocation {
        exit_code: 0,
        session_meta,
        notes: String::new(),
        stderr: String::new(),
        state: None,
        refusal: None,
        answer: Some(json!({
            "text": secret::mask_projected(&without_ansi(answer), bindings),
        })),
        launch: LaunchTerminal::Cold,
        result_exists: None,
    })
}

fn complete_stream(turn: &Turn) -> Result<(), Error> {
    if turn.unread {
        return Err(Error::Row);
    }
    if !matches!(turn.captured.end(), StderrEnd::Eof) {
        return Err(Error::Stderr);
    }
    Ok(())
}

fn pre_session_status(error: &Error, worked: bool) -> Option<Option<u16>> {
    if worked {
        return None;
    }
    match error {
        Error::Provider { status, .. } => Some(Some(*status)),
        Error::Credential => Some(None),
        _ => None,
    }
}

fn pre_session_refusal(
    status: Option<u16>,
    error: &Error,
    bindings: &[secret::BoundSecret],
) -> Invocation {
    let words = secret::mask_projected(&without_ansi(&error.to_string()), bindings);
    let refusal =
        PreSessionRefusal::from_parts(RefusalClass::Other, words, status.map(i64::from), None);
    // Muse classifies pre-work provider and credential refusals from its own
    // structured launch/stream evidence at any child exit (zero, nonzero or
    // signal), never as advisory notices that a result file or signal can drop.
    Invocation {
        exit_code: 1,
        session_meta: Map::new(),
        notes: String::new(),
        stderr: String::new(),
        state: None,
        refusal: Some(refusal),
        answer: None,
        launch: LaunchTerminal::Cold,
        result_exists: Some(false),
    }
}

fn same_model(pin: &str, model: &str) -> Result<(), Error> {
    if pin == model {
        return Ok(());
    }
    Err(Error::Model {
        expected: pin.into(),
        served: model.into(),
    })
}

fn masked(error: impl std::fmt::Display, bindings: &[secret::BoundSecret]) -> DriverError {
    let words = without_ansi(&error.to_string());
    DriverError::MaskedMuse(secret::mask_projected(&words, bindings))
}

#[cfg(test)]
pub(crate) mod tests;
