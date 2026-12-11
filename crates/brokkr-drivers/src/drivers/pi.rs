//! The provisional pi driver (decision 0075, levels 1 through 3).
//!
//! Its fixed argv and wire reader follow pi 1.9's headless JSONL record.

use std::{
    io,
    path::{Path, PathBuf},
};

use brokkr_core::seat::PI_TRANSCRIPT_KIND;
use brokkr_protocol::adapter_data::{KEPT_SESSION_HOME, PI_REJOIN_SHAPE};
use brokkr_protocol::DeclaredTranscriptKind;
use serde::Deserialize;
use serde_json::Value;

use super::{ArgvBuilder, DriverError, DriverRun, HarnessDriver, LaunchContext, SeatArgv};
use crate::adapters::mcp::{self, Edge};
use crate::adapters::resume_gate::standing_markers;
use crate::adapters::spawn::{observed_version_in, spawn_fed_in};
use crate::adapters::stream_turn::{plain, streamed_lines};
use crate::adapters::{originating_harness_version, resume_gate, Invocation, ResumeGate};
use crate::hands::SERVER_NAME;
use crate::overrides::Override;
use crate::secret;

mod fold;
mod retain;
mod session;
#[cfg(test)]
pub(crate) mod tests;

const PROVIDER: &str = "pi";
const AGENT_DIR_ENV: &str = "PI_CODING_AGENT_DIR";
pub(super) const MODEL_FLAG: &str = "--model";
pub(super) const THINKING_FLAG: &str = "--thinking";
const ALLOW_FLAG: &str = "--allow-bash";
const DEFAULT_THINKING: &str = "high";
const VERSION: &str = "1.9.0";
const MCP_FILE: &str = "mcp.json";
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
    #[error("boxed pi runs without a session and cannot resume")]
    BoxedResume,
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

    fn command(
        &self,
        binary: &str,
        dir: &str,
        turn: &TurnPlan,
    ) -> Result<Vec<String>, LaunchError> {
        let argv = ArgvBuilder::new(binary).args(["-p", "--mode", "json"]);
        let argv = match turn {
            TurnPlan::Kept(kept) => {
                let home = kept.start.home().to_str().ok_or(LaunchError::Unnamed)?;
                let session = match &kept.start {
                    session::Start::Cold { id, .. } => ["--session-id", id],
                    session::Start::Rejoin(session) => [
                        "--session",
                        session.path.to_str().ok_or(LaunchError::Unnamed)?,
                    ],
                };
                argv.args(["--session-dir", home]).args(session)
            }
            TurnPlan::Boxed(_) => argv.arg("--no-session"),
        };
        let argv = argv.args(["--agent-dir", dir, "--no-approve", "--no-extensions"]);
        let argv = match turn {
            TurnPlan::Kept(_) => argv.arg("--no-mcp"),
            TurnPlan::Boxed(_) => argv.args(["-e", "builtin:mcp", "--no-builtin-tools"]),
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
        Ok(match turn {
            TurnPlan::Kept(_) => argv
                .args(["--tools", "read,bash,edit,write", "-e"])
                .arg(format!("{dir}/{GATE_FILE}"))
                .args([ALLOW_FLAG, self.grants.unwrap_or_default()]),
            TurnPlan::Boxed(_) => argv,
        }
        .build())
    }
}

pub(crate) struct PiPlan {
    _engine_dir: tempfile::TempDir,
    agent_dir: String,
    command: Vec<String>,
    pin: String,
    effort: String,
    turn: TurnPlan,
}

enum TurnPlan {
    Kept(KeptTurn),
    Boxed(&'static [&'static str]),
}

struct KeptTurn {
    start: session::Start,
    retained: retain::Publication,
}

impl KeptTurn {
    fn plan(
        ctx: &LaunchContext<'_>,
        probe: bool,
        isolated: &mcp::Isolated,
        new_id: impl FnOnce() -> String,
    ) -> Result<(tempfile::TempDir, Self), LaunchError> {
        // The engine supplies this root after composing seat input. Every
        // box masks it. A standalone visit has only a session fallback.
        let marked = ctx
            .input
            .get(KEPT_SESSION_HOME)
            .map(|_| scratch(ctx))
            .transpose()?;
        let dir = match &marked {
            Some(root) => stage(root, &Hands::Native),
            None => stage_host(ctx, &Hands::Native),
        }?;
        let retained = publication(ctx, probe, isolated, agent_dir_name(dir.path())?)?;
        let root = match marked {
            Some(root) => root,
            None => scratch(ctx)?,
        };
        let start = match ctx.session {
            Some(id) => session::Start::rejoin(&root, id, Target::from_input(ctx.input)?),
            None => session::Start::cold(&root, new_id()),
        }
        .map_err(LaunchError::Session)?;
        Ok((dir, Self { start, retained }))
    }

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
        // Both selectors name the same private directory, after seat bindings.
        let env = [(AGENT_DIR_ENV, plan.agent_dir.as_str())];
        let (shape, kept) = match &plan.turn {
            TurnPlan::Kept(kept) => (fold::Shape::Kept(&kept.start), Some(kept)),
            TurnPlan::Boxed(tools) => (fold::Shape::boxed(tools), None),
        };
        let fed = spawn_fed_in(&plan.command, ctx.prompt, (ctx.workdir, &env), ctx.bindings)?;
        let mut fold = fold::Fold::new(&plan.pin, &plan.effort, shape);
        let mut early = None;
        let turn = streamed_lines(
            fed,
            &mut fold,
            |fold, bytes| {
                fold.read(bytes, &mut |header, event| {
                    if early.is_none() {
                        early =
                            kept.and_then(|kept| kept.early_cold(header, ctx.bindings, run.emit));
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
        let Some(kept) = kept else {
            return Ok(invocation);
        };
        kept.retained.settle(
            &kept.start,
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
    let (isolated, hands) = admit(ctx)?;
    let (dir, turn) = match hands {
        Hands::Native => {
            let (dir, kept) = KeptTurn::plan(ctx, probe, &isolated, new_id)?;
            (dir, TurnPlan::Kept(kept))
        }
        Hands::Boxed { .. } => {
            if ctx.session.is_some() {
                return Err(LaunchError::BoxedResume.into());
            }
            if controls.grants.is_some() {
                return Err(LaunchError::BoxedBash.into());
            }
            (
                stage_host(ctx, &hands)?,
                TurnPlan::Boxed(&[crate::adapters::DEFAULT_WORKSPACE_TOOL]),
            )
        }
    };
    let agent_dir = agent_dir_name(dir.path())?.to_owned();
    let command = controls.command(ctx.bin, &agent_dir, &turn)?;
    Ok(PiPlan {
        _engine_dir: dir,
        agent_dir,
        command,
        pin: controls.pin.to_owned(),
        effort: controls.effort.to_owned(),
        turn,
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
    agent_dir: &str,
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
        observed_version_in(&command, "", &[(AGENT_DIR_ENV, agent_dir)])
            .filter(|observed| observed == VERSION)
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

fn admit(ctx: &LaunchContext<'_>) -> Result<(mcp::Isolated, Hands), DriverError> {
    let edge = Edge::new(ctx.input);
    let isolated = mcp::isolated(PROVIDER, &edge, ctx.seat.raw(), ctx.session.is_some())?;
    let composed = crate::adapters::composed_launch(PROVIDER, ctx.seat.raw(), ctx.input).map_err(
        |reason| DriverError::LaunchComposition(secret::mask_projected(&reason, ctx.bindings)),
    )?;
    // Opaque composition preserves the authored and managed input
    // arguments in order, as unadmitted_hands_or_extra_native_flags_cannot_reach_pi
    // asserts. Only additional native argv can change the plan.
    if !composed.managed.is_empty() {
        return Err(LaunchError::Arguments.into());
    }
    let hands = match mcp::boxed_hands(PROVIDER, &edge, &isolated, ctx.workdir)? {
        Some((command, args)) => Hands::Boxed { command, args },
        // isolated checks the sealed set against the boundary, and pi_hands
        // rejects boxed intent without an admitted hands set.
        None => Hands::Native,
    };
    Ok((isolated, hands))
}

fn agent_dir_name(dir: &Path) -> Result<&str, LaunchError> {
    dir.to_str().ok_or(LaunchError::Unnamed)
}

fn scratch(ctx: &LaunchContext<'_>) -> Result<PathBuf, LaunchError> {
    let path = match ctx.input.get(KEPT_SESSION_HOME) {
        Some(root) => root.as_str().map(Path::new),
        None => session_fallbacks(ctx.input).into_iter().flatten().next(),
    };
    let root = path
        .filter(|root| root.is_absolute())
        .ok_or(LaunchError::Scratch)?;
    session::root(root).map_err(LaunchError::Session)
}

fn session_fallbacks(input: &Value) -> [Option<&Path>; 2] {
    [
        input
            .get("scratch_dir")
            .and_then(Value::as_str)
            .map(Path::new),
        input
            .get("result_path")
            .and_then(Value::as_str)
            .and_then(|path| Path::new(path).parent()),
    ]
}

fn stage_host(ctx: &LaunchContext<'_>, hands: &Hands) -> Result<tempfile::TempDir, LaunchError> {
    // A namespace has its own /tmp and cannot bind the host's /tmp.
    // TMPDIR may name a subtree a different seat was given as a bind.
    let root = host_root(ctx, Path::new("/tmp"))?;
    stage(&root, hands)
}

fn host_root(ctx: &LaunchContext<'_>, temp: &Path) -> Result<PathBuf, LaunchError> {
    let [scratch, result] = session_fallbacks(ctx.input);
    let workdir = Path::new(if ctx.workdir.is_empty() {
        "."
    } else {
        ctx.workdir
    });
    let root = temp.canonicalize().map_err(LaunchError::Stage)?;
    if [Some(workdir), scratch, result]
        .into_iter()
        .flatten()
        .filter_map(|path| path.canonicalize().ok())
        .any(|path| root.starts_with(path))
    {
        return Err(LaunchError::Stage(io::Error::other(
            "the host temporary directory is inside the seat's paths",
        )));
    }
    Ok(root)
}

fn stage(root: &Path, hands: &Hands) -> Result<tempfile::TempDir, LaunchError> {
    let dir = mcp::private_config_dir(root, "brokkr-pi-").map_err(LaunchError::Stage)?;
    hands.stage(dir.path()).map_err(LaunchError::Stage)?;
    Ok(dir)
}
