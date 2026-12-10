//! The unboxed, provisional pi driver (decision 0075, levels 1 and 2).
//!
//! Its fixed argv and wire reader follow pi 1.9's headless JSONL record.

use std::{
    io,
    path::{Path, PathBuf},
};

use brokkr_core::seat::PI_TRANSCRIPT_KIND;
use brokkr_protocol::adapter_data::{PI_REJOIN_SHAPE, PI_SESSION_ROOT};
use brokkr_protocol::DeclaredTranscriptKind;
use serde::Deserialize;
use serde_json::Value;

use super::{ArgvBuilder, DriverError, DriverRun, HarnessDriver, LaunchContext, SeatArgv};
use crate::adapters::mcp::{self, Edge, McpRefusal};
use crate::adapters::resume_gate::standing_markers;
use crate::adapters::spawn::{observed_version_in, spawn_fed_in};
use crate::adapters::stream_turn::{plain, streamed_lines};
use crate::adapters::{originating_harness_version, resume_gate, Invocation, ResumeGate};
use crate::native_controls::SealedServers;
use crate::overrides::Override;
use crate::secret;

mod fold;
mod retain;
mod session;
#[cfg(test)]
pub(crate) mod tests;

const PROVIDER: &str = "pi";
pub(super) const MODEL_FLAG: &str = "--model";
pub(super) const THINKING_FLAG: &str = "--thinking";
const ALLOW_FLAG: &str = "--allow-bash";
const DEFAULT_THINKING: &str = "high";
const VERSION: &str = "1.9.0";
const GATE_FILE: &str = "allow-gate.js";
const GATE: &str = include_str!("pi/allow-gate.js");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PiDriver;

#[derive(Debug, thiserror::Error)]
pub(crate) enum LaunchError {
    #[error(
        "pi rejoin requires the declared unboxed pi 1.9.0 resume shape and its originating version"
    )]
    Resume,
    #[error("pi's recorded session address intersects a bound secret")]
    MaskedAddress,
    #[error("pi could not read the seat's declared transcript or root kind")]
    Declaration,
    #[error("pi's offered session is missing its exact recorded address")]
    Target,
    #[error(transparent)]
    Session(#[from] session::StoreError),
    #[error("pi requires a plain provider/model pin with --model")]
    Pin,
    #[error("pi admits --model, --thinking and --allow-bash once each, with separate values")]
    Arguments,
    #[error("pi requires a run-local scratch or result directory")]
    Scratch,
    #[error("pi's engine directory cannot be expressed as UTF-8")]
    Unnamed,
    #[error("could not stage pi's private engine directory and allow-gate: {}", .0.kind())]
    Stage(#[source] io::Error),
}

struct Controls<'a> {
    pin: &'a str,
    effort: &'a str,
    grants: &'a str,
}

impl<'a> Controls<'a> {
    fn read(seat: &'a SeatArgv) -> Result<Self, LaunchError> {
        let pin = seat.model.as_deref().ok_or(LaunchError::Pin)?;
        if pin.len() > 80
            || !pin
                .split_once('/')
                .is_some_and(|(p, m)| plain(p) && plain(m))
        {
            return Err(LaunchError::Pin);
        }
        let grants = match seat.passthrough.as_slice() {
            [] => "",
            [flag, value] if flag == ALLOW_FLAG && !value.starts_with('-') => value,
            _ => return Err(LaunchError::Arguments),
        };
        Ok(Self {
            pin,
            effort: seat.effort.as_deref().unwrap_or(DEFAULT_THINKING),
            grants,
        })
    }

    fn command(
        &self,
        binary: &str,
        dir: &Path,
        start: &session::Start,
    ) -> Result<Vec<String>, LaunchError> {
        let dir = dir.to_str().ok_or(LaunchError::Unnamed)?;
        let home = start.home().to_str().ok_or(LaunchError::Unnamed)?;
        let session = match start {
            session::Start::Cold { id, .. } => ["--session-id", id],
            session::Start::Rejoin(session) => [
                "--session",
                session.path.to_str().ok_or(LaunchError::Unnamed)?,
            ],
        };
        Ok(ArgvBuilder::new(binary)
            .args(["-p", "--mode", "json", "--session-dir", home])
            .args(session)
            .arg("--agent-dir")
            .arg(dir)
            .args([
                "--no-approve",
                "--no-extensions",
                "--no-mcp",
                "--no-skills",
                "--no-prompt-templates",
                "--no-themes",
                "--offline",
                MODEL_FLAG,
                self.pin,
                THINKING_FLAG,
                self.effort,
                "--tools",
                "read,bash,edit,write",
                "-e",
            ])
            .arg(format!("{dir}/{GATE_FILE}"))
            .args([ALLOW_FLAG, self.grants])
            .build())
    }
}

pub(crate) struct PiPlan {
    _engine_dir: tempfile::TempDir,
    command: Vec<String>,
    pin: String,
    effort: String,
    start: session::Start,
    retained: retain::Publication,
}

impl PiPlan {
    fn early_cold(
        &self,
        header: Option<&session::Header>,
        bindings: &[secret::BoundSecret],
        emit: &mut dyn FnMut(&crate::adapters::step::Emitted),
    ) -> Option<retain::Published> {
        let (true, session::Start::Cold { home, .. }, Some(header)) =
            (self.retained.transcript, &self.start, header)
        else {
            return None;
        };
        self.retained
            .cold(home, header, bindings, emit)
            .ok()
            .flatten()
    }
}

impl HarnessDriver for PiDriver {
    type Plan = PiPlan;

    fn binary_override(&self) -> Override {
        Override::PiBin
    }

    fn driver_name(&self) -> String {
        PROVIDER.to_owned()
    }

    fn provider_name(&self) -> &'static str {
        PROVIDER
    }

    fn supports_resume(&self) -> bool {
        true
    }

    fn plan_launch(&self, ctx: &LaunchContext<'_>, probe: bool) -> Result<PiPlan, DriverError> {
        plan_with(ctx, probe, || uuid::Uuid::new_v4().to_string())
    }

    fn execute(
        &self,
        plan: PiPlan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        let fed = spawn_fed_in(&plan.command, ctx.prompt, (ctx.workdir, &[]), ctx.bindings)?;
        let mut fold = fold::Fold::new(&plan.pin, &plan.effort, Some(&plan.start));
        let mut early = None;
        let turn = streamed_lines(
            fed,
            &mut fold,
            |fold, bytes| {
                fold.read(bytes, &mut |header, event| {
                    if early.is_none() {
                        early = plan.early_cold(header, ctx.bindings, run.emit);
                    }
                    (run.emit)(event);
                })
            },
            fold::Fold::observed,
        )?;
        if fold.stream_refused() {
            if let Some(early) = early.as_mut() {
                early.invalidate(run.emit);
            }
        }
        let header = fold.header.take();
        let invocation = fold.finish(turn, ctx.bindings)?;
        plan.retained.settle(
            &plan.start,
            header.as_ref(),
            early,
            invocation,
            ctx.bindings,
            run.emit,
        )
    }
}

fn plan_with(
    ctx: &LaunchContext<'_>,
    probe: bool,
    new_id: impl FnOnce() -> String,
) -> Result<PiPlan, DriverError> {
    let controls = Controls::read(ctx.seat)?;
    let isolated = admit(ctx)?;
    let retained = publication(ctx, probe, &isolated)?;
    let root = scratch(ctx)?;
    let start = match ctx.session {
        Some(id) => session::Start::rejoin(&root, id, Target::from_input(ctx.input)?),
        None => session::Start::cold(&root, new_id()),
    }
    .map_err(LaunchError::Session)?;
    let dir = stage(&root)?;
    let command = controls.command(ctx.bin, dir.path(), &start)?;
    Ok(PiPlan {
        _engine_dir: dir,
        command,
        pin: controls.pin.to_owned(),
        effort: controls.effort.to_owned(),
        start,
        retained,
    })
}

use session::Target;

impl<'a> Target<'a> {
    fn from_input(input: &'a Value) -> Result<Self, LaunchError> {
        let value = input
            .pointer("/resume_context/owned_target")
            .ok_or(LaunchError::Target)?;
        Self::deserialize(value).map_err(|_| LaunchError::Target)
    }
}

fn publication(
    ctx: &LaunchContext<'_>,
    probe: bool,
    isolation: &mcp::Isolated,
) -> Result<retain::Publication, LaunchError> {
    let declares = |kind| matches!(kind, Some(DeclaredTranscriptKind::Other(word)) if word == PI_TRANSCRIPT_KIND);
    let transcript =
        DeclaredTranscriptKind::read_from(ctx.input).map_err(|_| LaunchError::Declaration)?;
    let root = DeclaredTranscriptKind::read_root_session_from(ctx.input)
        .map_err(|_| LaunchError::Declaration)?;
    let transcript = !probe && declares(transcript);
    let version = if transcript
        && declares(root)
        && measured(ctx.input)
        && isolation.resumes(PROVIDER, PI_REJOIN_SHAPE)
    {
        let command = [ctx.bin.to_string(), "--version".to_string()];
        observed_version_in(&command, "", &[]).filter(|observed| observed == VERSION)
    } else {
        None
    };
    if ctx.session.is_some()
        && (version.is_none() || originating_harness_version(ctx.input) != version.as_deref())
    {
        return Err(LaunchError::Resume);
    }
    Ok(retain::Publication {
        transcript,
        version,
    })
}

fn measured(input: &Value) -> bool {
    standing_markers(input) == Some(("not applicable", "none"))
        && matches!(resume_gate(input, PI_REJOIN_SHAPE), ResumeGate::Enabled { applies_to } if applies_to == VERSION)
}

fn admit(ctx: &LaunchContext<'_>) -> Result<mcp::Isolated, DriverError> {
    let edge = Edge::new(ctx.input);
    let isolated = mcp::isolated(PROVIDER, &edge, ctx.seat.raw(), ctx.session.is_some())?;
    if let Some(Ok(sealed)) = edge.sealed() {
        if sealed.isolation.servers != SealedServers::Empty {
            return Err(McpRefusal::NotSealed { provider: PROVIDER }.into());
        }
    }
    let composed = crate::adapters::composed_launch(PROVIDER, ctx.seat.raw(), ctx.input).map_err(
        |reason| DriverError::LaunchComposition(secret::mask_projected(&reason, ctx.bindings)),
    )?;
    // Opaque composition preserves the authored and managed input
    // arguments in order, as sealed_hands_or_extra_native_flags_cannot_reach_pi
    // asserts. Only additional native argv can change the plan.
    if !composed.managed.is_empty() {
        return Err(LaunchError::Arguments.into());
    }
    Ok(isolated)
}

fn scratch(ctx: &LaunchContext<'_>) -> Result<PathBuf, LaunchError> {
    let path = match ctx.input.get(PI_SESSION_ROOT) {
        Some(root) => root.as_str().map(Path::new),
        None => ctx
            .input
            .get("scratch_dir")
            .and_then(Value::as_str)
            .map(Path::new)
            .or_else(|| {
                ctx.input
                    .get("result_path")
                    .and_then(Value::as_str)
                    .and_then(|path| Path::new(path).parent())
            }),
    };
    let root = path
        .filter(|root| root.is_absolute())
        .ok_or(LaunchError::Scratch)?;
    session::root(root).map_err(LaunchError::Session)
}

fn stage(root: &Path) -> Result<tempfile::TempDir, LaunchError> {
    let dir = tempfile::Builder::new()
        .prefix("brokkr-pi-")
        .tempdir_in(root)
        .map_err(LaunchError::Stage)?;
    std::fs::write(dir.path().join(GATE_FILE), GATE).map_err(LaunchError::Stage)?;
    Ok(dir)
}
