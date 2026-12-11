//! The provisional pi driver (decision 0075, levels 1 and 3).
//!
//! Its fixed argv and wire reader follow pi 1.9's headless JSONL record.

use std::{io, path::Path};

use super::{ArgvBuilder, DriverError, DriverRun, HarnessDriver, LaunchContext, SeatArgv};
use crate::adapters::mcp::{self, Edge};
use crate::adapters::spawn::spawn_fed_in;
use crate::adapters::stream_turn::{plain, streamed_lines};
use crate::adapters::Invocation;
use crate::hands::SERVER_NAME;
use crate::overrides::Override;
use crate::secret;

mod fold;
#[cfg(test)]
pub(crate) mod tests;

const PROVIDER: &str = "pi";
const AGENT_DIR_ENV: &str = "PI_CODING_AGENT_DIR";
pub(super) const MODEL_FLAG: &str = "--model";
pub(super) const THINKING_FLAG: &str = "--thinking";
const ALLOW_FLAG: &str = "--allow-bash";
const DEFAULT_THINKING: &str = "high";
const MCP_FILE: &str = "mcp.json";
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
    #[error("boxed pi cannot use --allow-bash because its Bash tool is disabled")]
    BoxedBash,
    #[error("pi requires a run-local scratch or result directory")]
    Scratch,
    #[error("pi's engine directory cannot be expressed as UTF-8")]
    Unnamed,
    #[error("could not stage pi's private engine directory and launch configuration: {}", .0.kind())]
    Stage(#[source] io::Error),
}

enum Hands {
    Native,
    Boxed { command: String, args: Vec<String> },
}

impl Hands {
    fn stage(&self, dir: &Path) -> io::Result<()> {
        match self {
            Self::Native => std::fs::write(dir.join(GATE_FILE), GATE),
            Self::Boxed { command, args } => {
                let document = serde_json::json!({
                    "mcpServers": {
                        (SERVER_NAME): {"command": command, "args": args, "exposure": "direct"}
                    }
                });
                mcp::written(&dir.join(MCP_FILE), &document)
            }
        }
    }

    fn expected_tools(&self) -> Option<&'static [&'static str]> {
        match self {
            Self::Native => None,
            Self::Boxed { .. } => Some(&[crate::adapters::DEFAULT_WORKSPACE_TOOL]),
        }
    }
}

struct Controls<'a> {
    pin: &'a str,
    effort: &'a str,
    grants: Option<&'a str>,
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
            [] => None,
            [flag, value] if flag == ALLOW_FLAG && !value.starts_with('-') => Some(value.as_str()),
            _ => return Err(LaunchError::Arguments),
        };
        Ok(Self {
            pin,
            effort: seat.effort.as_deref().unwrap_or(DEFAULT_THINKING),
            grants,
        })
    }

    fn command(&self, binary: &str, dir: &str, hands: &Hands) -> Vec<String> {
        let argv = ArgvBuilder::new(binary)
            .args(["-p", "--mode", "json", "--no-session", "--agent-dir"])
            .arg(dir)
            .args(["--no-approve", "--no-extensions"]);
        let argv = match hands {
            Hands::Native => argv.arg("--no-mcp"),
            Hands::Boxed { .. } => argv.args(["-e", "builtin:mcp", "--no-builtin-tools"]),
        };
        let argv = argv.args([
            "--no-skills",
            "--no-prompt-templates",
            "--no-themes",
            "--offline",
            MODEL_FLAG,
            self.pin,
            THINKING_FLAG,
            self.effort,
        ]);
        match hands {
            Hands::Native => argv
                .args(["--tools", "read,bash,edit,write", "-e"])
                .arg(format!("{dir}/{GATE_FILE}"))
                .args([ALLOW_FLAG, self.grants.unwrap_or_default()]),
            Hands::Boxed { .. } => argv,
        }
        .build()
    }
}

pub(crate) struct PiPlan {
    _engine_dir: tempfile::TempDir,
    agent_dir: String,
    command: Vec<String>,
    pin: String,
    effort: String,
    expected_tools: Option<&'static [&'static str]>,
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

    fn plan_launch(&self, ctx: &LaunchContext<'_>, _probe: bool) -> Result<PiPlan, DriverError> {
        if ctx.session.is_some() {
            return Err(LaunchError::Resume.into());
        }
        let controls = Controls::read(ctx.seat)?;
        let hands = admit(ctx)?;
        if matches!(hands, Hands::Boxed { .. }) && controls.grants.is_some() {
            return Err(LaunchError::BoxedBash.into());
        }
        let dir = stage(ctx)?;
        hands.stage(dir.path()).map_err(LaunchError::Stage)?;
        let agent_dir = agent_dir_name(dir.path())?.to_owned();
        let command = controls.command(ctx.bin, &agent_dir, &hands);
        Ok(PiPlan {
            _engine_dir: dir,
            agent_dir,
            command,
            pin: controls.pin.to_owned(),
            effort: controls.effort.to_owned(),
            expected_tools: hands.expected_tools(),
        })
    }

    fn execute(
        &self,
        plan: PiPlan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        // Both selectors point to the engine directory for boxed launches,
        // even if the caller or a seat binding provided a different value.
        let fixed = [(AGENT_DIR_ENV, plan.agent_dir.as_str())];
        let env = if plan.expected_tools.is_some() {
            fixed.as_slice()
        } else {
            &[]
        };
        let fed = spawn_fed_in(&plan.command, ctx.prompt, (ctx.workdir, env), ctx.bindings)?;
        let mut fold = fold::Fold::new(&plan.pin, &plan.effort, plan.expected_tools);
        let turn = streamed_lines(
            fed,
            &mut fold,
            |fold, bytes| fold.read(bytes, ctx.bindings, run.emit),
            fold::Fold::observed,
        )?;
        fold.finish(turn, ctx.bindings)
    }
}

fn admit(ctx: &LaunchContext<'_>) -> Result<Hands, DriverError> {
    let edge = Edge::new(ctx.input);
    let isolated = mcp::isolated(PROVIDER, &edge, ctx.seat.raw(), false)?;
    let composed = crate::adapters::composed_launch(PROVIDER, ctx.seat.raw(), ctx.input).map_err(
        |reason| DriverError::LaunchComposition(secret::mask_projected(&reason, ctx.bindings)),
    )?;
    // Opaque composition preserves the authored and managed input
    // arguments in order, as unadmitted_hands_or_extra_native_flags_cannot_reach_pi
    // asserts. Only additional native argv can change the plan.
    if !composed.managed.is_empty() {
        return Err(LaunchError::Arguments.into());
    }
    Ok(
        match mcp::pi_hands(PROVIDER, &edge, &isolated, ctx.workdir)? {
            None => Hands::Native,
            Some((command, args)) => Hands::Boxed { command, args },
        },
    )
}

fn agent_dir_name(dir: &Path) -> Result<&str, LaunchError> {
    dir.to_str().ok_or(LaunchError::Unnamed)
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
    tempfile::Builder::new()
        .prefix("brokkr-pi-")
        .tempdir_in(root)
        .map_err(LaunchError::Stage)
}
