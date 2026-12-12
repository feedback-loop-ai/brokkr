//! The unboxed, provisional pi driver (decision 0075, level 1).
//!
//! Its fixed argv and wire reader follow pi 1.9's headless JSONL record.

use std::{io, path::Path};

use super::version_check::VersionProbeTarget;
use super::{ArgvBuilder, DriverError, DriverRun, HarnessDriver, LaunchContext, SeatArgv};
use crate::adapters::mcp::{self, Edge, McpRefusal};
use crate::adapters::spawn::spawn_fed_in;
use crate::adapters::stream_turn::{plain, streamed_lines};
use crate::adapters::Invocation;
use crate::native_controls::SealedServers;
use crate::overrides::Override;
use crate::secret;

mod fold;
#[cfg(test)]
pub(crate) mod tests;

const PROVIDER: &str = "pi";
pub(super) const MODEL_FLAG: &str = "--model";
pub(super) const THINKING_FLAG: &str = "--thinking";
const ALLOW_FLAG: &str = "--allow-bash";
const DEFAULT_THINKING: &str = "high";
const GATE_FILE: &str = "allow-gate.js";
const GATE: &str = include_str!("pi/allow-gate.js");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PiDriver;

#[derive(Debug, thiserror::Error)]
pub(crate) enum LaunchError {
    #[error("pi runs without a session and cannot resume")]
    Resume,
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

    fn command(&self, binary: &str, [flag, dir]: &[String; 2]) -> Vec<String> {
        ArgvBuilder::new(binary)
            .args(["-p", "--mode", "json", "--no-session"])
            .args([flag.as_str(), dir.as_str()])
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
            .build()
    }
}

pub(crate) struct PiPlan {
    _engine_dir: tempfile::TempDir,
    agent_dir_args: [String; 2],
    command: Vec<String>,
    pin: String,
    effort: String,
}

impl HarnessDriver for PiDriver {
    type Plan = PiPlan;

    fn binary_override(&self) -> Override {
        Override::PiBin
    }

    fn driver_name(&self) -> String {
        crate::adapter_data::AdapterKind::Pi
            .capability_name()
            .to_owned()
    }

    fn provider_name(&self) -> &'static str {
        crate::adapter_data::AdapterKind::Pi.command_name()
    }

    fn plan_launch(&self, ctx: &LaunchContext<'_>, _probe: bool) -> Result<PiPlan, DriverError> {
        if ctx.session.is_some() {
            return Err(LaunchError::Resume.into());
        }
        let controls = Controls::read(ctx.seat)?;
        admit(ctx)?;
        let dir = stage(ctx)?;
        let agent_dir_args = agent_dir_args(dir.path())?;
        let command = controls.command(ctx.bin, &agent_dir_args);
        Ok(PiPlan {
            _engine_dir: dir,
            agent_dir_args,
            command,
            pin: controls.pin.to_owned(),
            effort: controls.effort.to_owned(),
        })
    }

    fn version_probe_target<'a>(
        &self,
        plan: &'a PiPlan,
        ctx: &'a LaunchContext<'_>,
    ) -> Option<VersionProbeTarget<'a>> {
        Some(VersionProbeTarget::Inherited {
            bin: &plan.command[0],
            workdir: ctx.workdir,
            env: Vec::new(),
            args: &plan.agent_dir_args,
        })
    }

    fn execute(
        &self,
        plan: PiPlan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        let fed = spawn_fed_in(&plan.command, ctx.prompt, (ctx.workdir, &[]), ctx.bindings)?;
        let mut fold = fold::Fold::new(&plan.pin, &plan.effort);
        let turn = streamed_lines(
            fed,
            &mut fold,
            |fold, bytes| fold.read(bytes, ctx.bindings, run.emit),
            fold::Fold::observed,
        )?;
        fold.finish(turn, ctx.bindings)
    }
}

fn agent_dir_args(dir: &Path) -> Result<[String; 2], LaunchError> {
    let path = dir.to_str().ok_or(LaunchError::Unnamed)?;
    Ok(["--agent-dir".to_owned(), path.to_owned()])
}

fn admit(ctx: &LaunchContext<'_>) -> Result<(), DriverError> {
    let edge = Edge::new(ctx.input);
    mcp::isolated(PROVIDER, &edge, ctx.seat.raw(), false)?;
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
    Ok(())
}

fn stage(ctx: &LaunchContext<'_>) -> Result<tempfile::TempDir, LaunchError> {
    let root = ctx
        .input
        .get("scratch_dir")
        .and_then(serde_json::Value::as_str)
        .map(Path::new)
        .or(ctx
            .input
            .get("result_path")
            .and_then(serde_json::Value::as_str)
            .and_then(|path| Path::new(path).parent()))
        .filter(|root| root.is_absolute())
        .ok_or(LaunchError::Scratch)?;
    std::fs::create_dir_all(root).map_err(LaunchError::Stage)?;
    let dir = tempfile::Builder::new()
        .prefix("brokkr-pi-")
        .tempdir_in(root)
        .map_err(LaunchError::Stage)?;
    std::fs::write(dir.path().join(GATE_FILE), GATE).map_err(LaunchError::Stage)?;
    Ok(dir)
}
