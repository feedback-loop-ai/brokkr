//! The provisional pi driver (decision 0075, levels 1 through 3).
//!
//! Its fixed argv and wire reader follow pi 1.10's headless JSONL record.

use std::{io, path::Path};

use brokkr_core::egress::PI_AGENT_DIR_ENV as AGENT_DIR_ENV;
use brokkr_core::seat::PI_TRANSCRIPT_KIND;
use brokkr_protocol::adapter_data::{
    split_route, AdapterKind, KEPT_SESSION_HOME, PI_ULTRA_BOXING, PI_ULTRA_ROUTE,
};
use brokkr_protocol::DeclaredTranscriptKind;
use serde::Deserialize;
use serde_json::Value;

use super::durable_home::DurableHome;
use super::kept_rejoin::{checked_retraction, publish_decline, track_launch, Decline, Rule};
use super::secret_mask::AttemptSecrets;
use super::version_check::VersionProbeTarget;
use super::{ArgvBuilder, DriverError, DriverRun, HarnessDriver, LaunchContext, SeatArgv};
use crate::adapters::mcp::{self, Edge};
use crate::adapters::resume_gate::standing_markers;
use crate::adapters::spawn::spawn_fed_in;
use crate::adapters::step::Emitted;
use crate::adapters::stream_turn::{plain, streamed_lines};
use crate::adapters::Invocation;
use crate::hands::SERVER_NAME;
use crate::native_controls::SealedBoundary;
use crate::overrides::Override;
use crate::secret;

mod auth;
mod fold;
mod models;
mod retain;
mod session;
#[cfg(test)]
pub(crate) mod tests;

const PROVIDER: &str = "pi";
pub(super) const MODEL_FLAG: &str = "--model";
pub(super) const THINKING_FLAG: &str = "--thinking";
const ALLOW_FLAG: &str = "--allow-bash";
const DEFAULT_THINKING: &str = "high";
const VERSION: &str = "1.10.0";
const REJOIN: Rule = Rule::kept(AdapterKind::Pi, DeclaredTranscriptKind::PiSession, VERSION);
const MCP_FILE: &str = "mcp.json";
const GATE_FILE: &str = "allow-gate.js";
const GATE: &str = include_str!("pi/allow-gate.js");

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PiDriver;

#[derive(Debug, thiserror::Error)]
pub(crate) enum LaunchError {
    #[error("{PI_ULTRA_BOXING}")]
    UltraUnboxed,
    #[error(transparent)]
    UltraEffort(#[from] models::EffortRefusal),
    #[error(transparent)]
    UltraCredential(#[from] auth::StageError),
    #[error("pi's recorded session address intersects a bound secret")]
    MaskedAddress,
    #[error("pi could not read the seat's declared transcript or root kind")]
    Declaration,
    #[error("pi cannot use the supplied kept session address")]
    Target,
    #[error("pi could not place the durable store: {0}")]
    Protected(#[from] brokkr_hands::protected::Unprotected),
    #[error("pi could not open the kept session home: {0}")]
    KeptSite(#[source] io::Error),
    #[error(transparent)]
    Session(#[from] session::StoreError),
    #[error("pi requires a plain provider/model pin with --model")]
    Pin,
    #[error("pi admits --model, --thinking and --allow-bash once each, with separate values")]
    Arguments,
    #[error("boxed pi cannot use --allow-bash because its Bash tool is disabled")]
    BoxedBash,
    #[error("could not resolve pi's working directory: {}", .0.kind())]
    Workdir(#[source] io::Error),
    #[error("pi's engine directory cannot be expressed as UTF-8")]
    Unnamed,
    #[error("could not stage pi's private engine directory and launch configuration: {}", .0.kind())]
    Stage(#[source] io::Error),
    #[error(transparent)]
    StageRoot(#[from] mcp::StageRootError),
    #[error(transparent)]
    StagedRefresh(#[from] crate::drivers::secret_mask::StagedRefreshError),
}

enum Hands {
    Native,
    Boxed { command: String, args: Vec<String> },
}

impl Hands {
    fn check_turn(&self, bash_grants: bool) -> Result<(), LaunchError> {
        if matches!(self, Self::Boxed { .. }) && bash_grants {
            return Err(LaunchError::BoxedBash);
        }
        Ok(())
    }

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

struct Controls {
    pin: String,
    effort: String,
    grants: Option<String>,
}

impl Controls {
    fn read(seat: &SeatArgv) -> Result<Self, LaunchError> {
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
            pin: pin.to_owned(),
            effort: seat
                .effort
                .as_deref()
                .unwrap_or(DEFAULT_THINKING)
                .to_owned(),
            grants: grants.map(str::to_owned),
        })
    }

    fn ultra(&self) -> bool {
        split_route(&self.pin).0 == Some(PI_ULTRA_ROUTE)
    }

    fn command(
        &self,
        binary: &str,
        dir: &str,
        turn: &TurnPlan,
    ) -> Result<Vec<String>, LaunchError> {
        let command = match turn {
            TurnPlan::Kept(kept) => {
                let home = kept.start.home().to_str().ok_or(LaunchError::Unnamed)?;
                let [flag, target] = match &kept.start {
                    session::Start::Cold { id, .. } => ["--session-id", id],
                    session::Start::Rejoin(session) => [
                        "--session",
                        session.path.to_str().ok_or(LaunchError::Unnamed)?,
                    ],
                };
                self.command_with(
                    binary,
                    dir,
                    &["--session-dir", home, flag, target],
                    turn.boxed(),
                )
            }
            TurnPlan::Unretained { boxed, .. } => {
                self.command_with(binary, dir, &["--no-session"], *boxed)
            }
        };
        Ok(command)
    }

    fn command_with(
        &self,
        binary: &str,
        dir: &str,
        session_args: &[&str],
        boxed: bool,
    ) -> Vec<String> {
        let argv = ArgvBuilder::new(binary)
            .args(["-p", "--mode", "json"])
            .args(session_args.iter().copied())
            .args(["--agent-dir", dir, "--no-approve", "--no-extensions"]);
        let argv = if boxed {
            argv.args(["-e", "builtin:mcp", "--no-builtin-tools"])
        } else {
            argv.arg("--no-mcp")
        };
        let argv = argv.args([
            "--no-skills",
            "--no-prompt-templates",
            "--no-themes",
            "--offline",
            MODEL_FLAG,
            &self.pin,
            THINKING_FLAG,
            &self.effort,
        ]);
        let argv = if boxed {
            argv
        } else {
            argv.args(["--tools", "read,bash,edit,write", "-e"])
                .arg(format!("{dir}/{GATE_FILE}"))
                .args([ALLOW_FLAG, self.grants.as_deref().unwrap_or_default()])
        };
        argv.build()
    }
}

enum StageDir {
    Standard(tempfile::TempDir),
    Ultra {
        dir: mcp::UltraStageDir,
        secrets: Option<AttemptSecrets>,
    },
}

impl StageDir {
    fn path(&self) -> &Path {
        match self {
            Self::Standard(dir) => dir.path(),
            Self::Ultra { dir, .. } => dir.path(),
        }
    }
}

impl Drop for StageDir {
    fn drop(&mut self) {
        if let Self::Ultra {
            secrets: Some(secrets),
            ..
        } = self
        {
            secrets.unwatch_staged();
        }
    }
}

pub(crate) struct PiPlan {
    _engine_dir: StageDir,
    agent_dir: String,
    command: Vec<String>,
    probe_command: Vec<String>,
    workdir: String,
    controls: Controls,
    turn: TurnPlan,
}

enum TurnPlan {
    Kept(Box<KeptTurn>),
    Unretained {
        boxed: bool,
        decline: Option<Decline>,
    },
}

impl TurnPlan {
    fn plan(
        ctx: &LaunchContext<'_>,
        probe: bool,
        rejoin_sealed: bool,
        hands: Hands,
        workdir: &str,
        new_id: impl FnOnce() -> String,
    ) -> Result<Self, LaunchError> {
        let boxed = matches!(hands, Hands::Boxed { .. });
        Ok(match ctx.input.get(KEPT_SESSION_HOME).filter(|_| !probe) {
            Some(home) => Self::Kept(Box::new(KeptTurn::plan(
                ctx,
                home,
                rejoin_sealed,
                workdir,
                boxed,
                new_id,
            )?)),
            None => Self::Unretained {
                boxed,
                decline: if ctx.session.is_some() {
                    assessment(ctx, rejoin_sealed, None::<()>)?.1.err()
                } else {
                    None
                },
            },
        })
    }

    fn boxed(&self) -> bool {
        match self {
            Self::Kept(kept) => kept.retained.boxed,
            Self::Unretained { boxed, .. } => *boxed,
        }
    }

    fn decline(&self) -> Option<&Decline> {
        match self {
            Self::Kept(kept) => kept.retained.refusal.as_ref(),
            Self::Unretained { decline, .. } => decline.as_ref(),
        }
    }
}

struct KeptTurn {
    start: session::Start,
    retained: retain::Publication,
    qualify: bool,
    root: DurableHome,
    cold_id: String,
}

impl KeptTurn {
    fn plan(
        ctx: &LaunchContext<'_>,
        home: &Value,
        rejoin_sealed: bool,
        workdir: &str,
        boxed: bool,
        new_id: impl FnOnce() -> String,
    ) -> Result<Self, LaunchError> {
        let path = home
            .as_str()
            .filter(|text| brokkr_core::seat::is_clean_transcript_path(text))
            .map(Path::new)
            .ok_or(LaunchError::Target)?;
        let (transcript, standing) = assessment(ctx, rejoin_sealed, Some(()))?;
        let root = DurableHome::open_for_launch(path, LaunchError::Target)?;
        root.check_site_for_launch(LaunchError::KeptSite)?;
        let qualify = standing.is_ok();
        let offered = ctx.session.map(|id| {
            REJOIN.offer(ctx.input, standing)?;
            open_offer(&root, id, ctx.input, workdir, boxed)
        });
        let cold_id = new_id();
        let (start, refusal) = match offered.transpose() {
            Ok(Some(start)) => (start, None),
            declined => (
                session::Start::cold(&root, cold_id.clone())?,
                declined.err(),
            ),
        };
        Ok(Self {
            start,
            retained: retain::Publication {
                boxed,
                transcript,
                version: None,
                refusal,
            },
            qualify,
            root,
            cold_id,
        })
    }

    fn early_cold(
        &self,
        header: Option<&session::Header>,
        secrets: &AttemptSecrets,
        emit: &mut dyn FnMut(&crate::adapters::step::Emitted),
    ) -> Option<retain::Published> {
        let (true, session::Start::Cold { home, .. }, Some(header)) =
            (self.retained.transcript, &self.start, header)
        else {
            return None;
        };
        self.retained
            .cold(home, header, secrets, emit)
            .ok()
            .flatten()
    }
}

fn open_offer(
    root: &DurableHome,
    id: &str,
    input: &Value,
    workdir: &str,
    boxed: bool,
) -> Result<session::Start, Decline> {
    let target = Target::from_input(input).map_err(Decline::instance_changed)?;
    let session =
        session::Session::reopen(root, id, target, boxed).map_err(Decline::instance_changed)?;
    if session.header.cwd != workdir {
        return Err(Decline::Directory {
            kept: session.header.cwd.into(),
            attempt: workdir.into(),
        });
    }
    Ok(session::Start::Rejoin(session))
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

    fn supports_resume(&self) -> bool {
        true
    }

    fn plan_launch(&self, ctx: &LaunchContext<'_>, probe: bool) -> Result<PiPlan, DriverError> {
        plan_with(ctx, probe, || uuid::Uuid::new_v4().to_string())
    }

    fn verify_staged(&self, ctx: &LaunchContext<'_>) -> Result<(), DriverError> {
        ctx.secrets.verify_staged().map_err(LaunchError::from)?;
        Ok(())
    }

    fn version_probe_target<'a>(
        &self,
        plan: &'a PiPlan,
        _ctx: &'a LaunchContext<'_>,
    ) -> Option<VersionProbeTarget<'a>> {
        Some(VersionProbeTarget::Inherited {
            bin: &plan.probe_command[0],
            workdir: &plan.workdir,
            env: agent_environment(&plan.agent_dir).into(),
            args: &plan.probe_command[1..],
        })
    }

    fn qualifies_rejoin(&self, plan: &PiPlan) -> bool {
        matches!(&plan.turn, TurnPlan::Kept(kept) if kept.qualify)
    }

    fn execute(
        &self,
        mut plan: PiPlan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        let observed = run.observed_version.take();
        let (outcome, started) = track_launch(run.emit, |emit| {
            plan.observe_version(ctx.bin, observed)
                .and_then(|()| plan.run_turn(ctx, emit))
        });
        if !started {
            publish_decline(
                AdapterKind::Pi,
                PI_TRANSCRIPT_KIND,
                plan.turn.decline(),
                &ctx.secrets.current(),
                &mut *run.emit,
                LaunchError::MaskedAddress,
            )?;
        }
        // Capture any final in-turn credential refresh before `_engine_dir` drops.
        ctx.secrets.verify_staged().map_err(LaunchError::from)?;
        outcome
    }
}

impl PiPlan {
    fn observe_version(&mut self, bin: &str, observed: Option<String>) -> Result<(), DriverError> {
        if let TurnPlan::Kept(kept) = &mut self.turn {
            match REJOIN.observed(kept.qualify, observed) {
                Ok(version) => kept.retained.version = Some(version),
                Err(reason) if kept.start.rejoining().is_some() => {
                    kept.retained.refusal = Some(reason);
                    kept.start =
                        session::Start::cold(&kept.root, std::mem::take(&mut kept.cold_id))
                            .map_err(LaunchError::from)?;
                    self.command = self.controls.command(bin, &self.agent_dir, &self.turn)?;
                }
                Err(_) => {}
            }
        }
        Ok(())
    }

    fn run_turn(
        &mut self,
        ctx: &LaunchContext<'_>,
        emit: &mut dyn FnMut(&Emitted),
    ) -> Result<Invocation, DriverError> {
        self.run_turn_with(ctx, emit, &mut |_| {}, &mut |_| {})
    }

    fn run_turn_with(
        &mut self,
        ctx: &LaunchContext<'_>,
        emit: &mut dyn FnMut(&Emitted),
        before_check: &mut dyn FnMut(&Path),
        after_check: &mut dyn FnMut(&Path),
    ) -> Result<Invocation, DriverError> {
        // Both selectors name the same private directory, after seat bindings.
        let env = agent_environment(&self.agent_dir);
        let kept = match &self.turn {
            TurnPlan::Kept(kept) => Some(kept.as_ref()),
            TurnPlan::Unretained { .. } => None,
        };
        let mut shape = if self.turn.boxed() {
            fold::Shape::boxed(&[crate::adapters::DEFAULT_WORKSPACE_TOOL])
        } else {
            fold::Shape::default()
        };
        shape.start = kept.map(|turn| &turn.start);
        // Check the retraction before the provider can append to the kept file.
        let retraction = kept
            .and_then(|kept| kept.start.rejoining())
            .map(|id| {
                checked_retraction(
                    AdapterKind::Pi,
                    PI_TRANSCRIPT_KIND,
                    id,
                    VERSION,
                    &ctx.secrets.current(),
                    LaunchError::MaskedAddress,
                )
            })
            .transpose()?;
        before_check(self._engine_dir.path());
        ctx.secrets.verify_staged().map_err(LaunchError::from)?;
        after_check(self._engine_dir.path());
        let fed = {
            let bindings = ctx.secrets.bindings();
            spawn_fed_in(&self.command, ctx.prompt, (&self.workdir, &env), &bindings)?
        };
        let mut fold = fold::Fold::new(
            &self.controls.pin,
            &self.controls.effort,
            shape,
            &ctx.secrets,
        );
        let mut early = None;
        let turn = streamed_lines(
            fed,
            &mut fold,
            |fold, bytes| {
                fold.read(bytes, &mut |header, event| {
                    if early.is_none() {
                        early = kept.and_then(|kept| kept.early_cold(header, &ctx.secrets, emit));
                    }
                    emit(event);
                })
            },
            fold::Fold::observed,
        )?;
        let header = fold.header.take();
        let invocation = fold.finish(turn, || {
            if let Some(early) = early.as_mut() {
                early.invalidate(emit);
            } else if let Some(row) = retraction.as_ref() {
                emit(row);
            }
        })?;
        let Some(kept) = kept else {
            return Ok(invocation);
        };
        kept.retained.settle(
            &kept.start,
            header.as_ref(),
            early,
            invocation,
            &ctx.secrets,
            emit,
        )
    }
}

fn plan_with(
    ctx: &LaunchContext<'_>,
    probe: bool,
    new_id: impl FnOnce() -> String,
) -> Result<PiPlan, DriverError> {
    let controls = Controls::read(ctx.seat)?;
    let (rejoin_sealed, hands) = admit(ctx)?;
    let ultra = controls.ultra();
    if ultra {
        if matches!(hands, Hands::Native) {
            return Err(LaunchError::UltraUnboxed.into());
        }
        models::check_effort(&controls.pin, &controls.effort).map_err(LaunchError::from)?;
    }
    hands.check_turn(controls.grants.is_some())?;
    let mut dir = stage_host(ctx, &hands, ultra)?;
    if let StageDir::Ultra {
        dir: ultra_dir,
        secrets,
    } = &mut dir
    {
        let staged = auth::stage(ultra_dir).map_err(LaunchError::from)?;
        ctx.secrets.watch_staged(
            staged.path,
            staged.digest,
            staged.secrets,
            auth::read_refreshed_secrets,
        );
        *secrets = Some(ctx.secrets.clone());
    }
    let agent_dir = agent_dir_name(dir.path())?.to_owned();
    let workdir = launch_workdir(ctx.workdir)?;
    let turn = TurnPlan::plan(ctx, probe, rejoin_sealed, hands, &workdir, new_id)?;
    let command = controls.command(ctx.bin, &agent_dir, &turn)?;
    let probe_command = if matches!(turn, TurnPlan::Kept(_)) {
        controls.command_with(ctx.bin, &agent_dir, &["--no-session"], turn.boxed())
    } else {
        command.clone()
    };
    Ok(PiPlan {
        _engine_dir: dir,
        agent_dir,
        command,
        probe_command,
        workdir,
        controls,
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

fn assessment<H>(
    ctx: &LaunchContext<'_>,
    rejoin_sealed: bool,
    home: Option<H>,
) -> Result<(bool, Result<H, Decline>), LaunchError> {
    let transcript = DeclaredTranscriptKind::read_from(ctx.input)
        .map_err(|_| LaunchError::Declaration)?
        == Some(REJOIN.kind);
    let assessment = REJOIN
        .assess(ctx.input, transcript, rejoin_sealed, home)
        .map_err(|_| LaunchError::Declaration)?;
    Ok((transcript, assessment))
}

// The shared rule maps the markers to a measured shape. Only let that
// shape qualify the launch whose sealed hands and boundary it describes.
fn seals_rejoin(input: &Value, edge: &Edge<'_>, isolated: &mcp::Isolated, hands: &Hands) -> bool {
    let Some(Ok(sealed)) = edge.sealed() else {
        return false;
    };
    let standing = match hands {
        Hands::Native if sealed.dialect.stands.is_some() => return false,
        Hands::Native => (brokkr_core::realms::NOT_APPLICABLE, "none"),
        Hands::Boxed { .. } => {
            if sealed.dialect.stands != Some(SealedBoundary::Namespace) {
                return false;
            }
            (SealedBoundary::Namespace.word(), "boxed")
        }
    };
    standing_markers(input) == Some(standing)
        && REJOIN
            .shape_for(input)
            .is_some_and(|shape| isolated.resumes_sealed(PROVIDER, shape))
}

fn admit(ctx: &LaunchContext<'_>) -> Result<(bool, Hands), DriverError> {
    let edge = Edge::new(ctx.input);
    let isolated = mcp::isolated(PROVIDER, &edge, ctx.seat.raw(), ctx.session.is_some())?;
    let composed = crate::adapters::composed_launch(PROVIDER, ctx.seat.raw(), ctx.input).map_err(
        |reason| {
            DriverError::LaunchComposition(secret::mask_projected(&reason, &ctx.secrets.current()))
        },
    )?;
    // Opaque composition preserves the authored and managed input
    // arguments in order, as unadmitted_hands_or_extra_native_flags_cannot_reach_pi
    // asserts. Only additional native argv can change the plan.
    if !composed.managed.is_empty() {
        return Err(LaunchError::Arguments.into());
    }
    let hands = match mcp::boxed_hands(PROVIDER, &edge, &isolated, ctx.workdir)? {
        Some((command, args)) => Hands::Boxed { command, args },
        // isolated checks the sealed set against the boundary, and boxed_hands
        // rejects boxed intent without an admitted hands set.
        None => Hands::Native,
    };
    Ok((seals_rejoin(ctx.input, &edge, &isolated, &hands), hands))
}

fn agent_dir_name(dir: &Path) -> Result<&str, LaunchError> {
    dir.to_str().ok_or(LaunchError::Unnamed)
}

fn launch_workdir(workdir: &str) -> Result<String, LaunchError> {
    let original = Path::new(if workdir.is_empty() { "." } else { workdir });
    let path = original.canonicalize().map_err(LaunchError::Workdir)?;
    path.into_os_string()
        .into_string()
        .map_err(|_| LaunchError::Unnamed)
}

fn agent_environment(agent_dir: &str) -> [(&str, &str); 1] {
    [(AGENT_DIR_ENV, agent_dir)]
}

fn stage_host(
    ctx: &LaunchContext<'_>,
    hands: &Hands,
    ultra: bool,
) -> Result<StageDir, LaunchError> {
    if ultra {
        let dir = mcp::create_ultra_stage_dir(ctx.workdir, ctx.input, "brokkr-pi-")?;
        hands.stage(dir.path()).map_err(LaunchError::Stage)?;
        Ok(StageDir::Ultra { dir, secrets: None })
    } else {
        let root = mcp::host_config_root(ctx.workdir, ctx.input).map_err(LaunchError::Stage)?;
        stage(&root, hands).map(StageDir::Standard)
    }
}

fn stage(root: &Path, hands: &Hands) -> Result<tempfile::TempDir, LaunchError> {
    let dir = mcp::private_config_dir(root, "brokkr-pi-").map_err(LaunchError::Stage)?;
    hands.stage(dir.path()).map_err(LaunchError::Stage)?;
    Ok(dir)
}
