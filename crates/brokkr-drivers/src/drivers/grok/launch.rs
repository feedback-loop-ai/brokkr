//! The pinned Grok Build launch (unboxed level 1 and boxed level 3) and its private HOME.

use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs, io,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
};

use brokkr_protocol::native_controls::SealedBoundary;
use rustix::fs::{access, Access};

use super::{
    boxed::{self, ToolSurface},
    gate, kept, PROVIDER,
};
use crate::{
    adapters::{self, mcp},
    drivers::{ArgvBuilder, DriverError, LaunchContext, SeatArgv},
    hands::SERVER_NAME,
    secret,
};

const GRANTS_FLAG: &str = "--allow-bash";
const AUTH: &str = ".grok/auth.json";

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error("grok seat needs a model pin (-m) and an effort pin (--reasoning-effort)")]
    MissingPins,
    #[error("grok seat refuses model '{0}': outside the measured catalogue")]
    Model(String),
    #[error("grok seat refuses effort '{effort}' for model '{model}'")]
    Effort { model: &'static str, effort: String },
    #[error("grok seat refuses unexpected launch arguments")]
    Arguments,
    #[error("{0}")]
    Composed(String),
    #[error("grok seat refuses invalid terminal grant '{0}'")]
    Grant(String),
    #[error("boxed grok seat refuses --allow-bash because native tools are disabled")]
    BoxedBash,
    #[error("grok seat could not read the seat's declared transcript or root kind")]
    Declaration,
    #[error("grok seat cannot use the supplied kept session address")]
    Target,
    #[error("grok seat could not place the durable store: {0}")]
    Protected(#[from] brokkr_hands::protected::Unprotected),
    #[error("grok seat could not open the kept session home: {0}")]
    KeptSite(#[source] io::Error),
    #[error(transparent)]
    Store(#[from] kept::StoreError),
    #[error("grok's recorded session address intersects a bound secret")]
    MaskedAddress,
    #[error("grok seat refuses operator HOME: {0}")]
    Home(&'static str),
    #[error("grok seat could not resolve the operator's ~/.grok/auth.json credential")]
    Credential,
    #[error("grok seat could not resolve the absolute brokkr executable for the hook")]
    Executable,
    #[error("grok seat could not resolve its working directory: {0}")]
    Workdir(io::Error),
    #[error("grok seat working directory is not UTF-8")]
    WorkdirText,
    #[error("grok seat could not stage its private launch: {0}")]
    Stage(#[source] io::Error),
    #[error("grok seat could not stage its private launch: {0}")]
    StageRoot(#[from] mcp::StageRootError),
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Pin {
    pub(super) request: &'static str,
    pub(super) served: &'static str,
    xhigh: bool,
}

const MODELS: &[Pin] = &[
    Pin {
        request: "grok-4.7",
        served: "grok-4.7-build",
        xhigh: true,
    },
    Pin {
        request: "grok-4.7-build-fast",
        served: "grok-4.7-build-fast",
        xhigh: true,
    },
    Pin {
        request: "grok-4.6",
        served: "grok-4.6-build",
        xhigh: true,
    },
    Pin {
        request: "grok-4.5",
        served: "grok-4.5-build",
        xhigh: false,
    },
];

impl Pin {
    pub(super) fn read(model: &str, effort: &str) -> Result<Self, Error> {
        let pin = MODELS
            .iter()
            .copied()
            .find(|pin| pin.request == model)
            .ok_or(Error::Model(model.into()))?;
        let supported = match effort {
            "low" | "medium" | "high" => true,
            "xhigh" => pin.xhigh,
            _ => false,
        };
        if !supported {
            return Err(Error::Effort {
                model: pin.request,
                effort: effort.into(),
            });
        }
        Ok(pin)
    }
}

pub(super) enum Hands {
    Native,
    Boxed { command: String, args: Vec<String> },
}

pub(super) struct Serving {
    hands: Hands,
    resumes: bool,
}

impl Serving {
    fn new(
        ctx: &LaunchContext<'_>,
        edge: &mcp::Edge<'_>,
        isolated: &mcp::Isolated,
        hands: Hands,
    ) -> Self {
        // A measured resume shape alone does not establish which hands we launch.
        let resumes = kept::REJOIN.shape_for(ctx.input).is_some_and(|shape| {
            let agrees = match hands {
                Hands::Native => shape == kept::REJOIN.standing.1,
                Hands::Boxed { .. } => {
                    let boundary = edge
                        .sealed()
                        .and_then(|sealed| sealed.as_ref().ok())
                        .and_then(|sealed| sealed.dialect.stands);
                    boundary == Some(SealedBoundary::Namespace)
                        && kept::REJOIN
                            .standings
                            .contains(&((SealedBoundary::Namespace.word(), "boxed"), shape))
                }
            };
            agrees && isolated.resumes_sealed(PROVIDER, shape)
        });
        Self { hands, resumes }
    }
}

struct RebuildSpec {
    binary: String,
    effort: String,
    prompt: PathBuf,
    auth: PathBuf,
    gate_config: Option<String>,
}

pub(crate) struct Plan {
    pub(super) pin: Pin,
    pub(super) surface: ToolSurface,
    pub(super) argv: Vec<String>,
    pub(super) directory: PathBuf,
    pub(super) cwd: String,
    pub(super) env: BTreeMap<String, OsString>,
    pub(super) home: PathBuf,
    pub(super) turn: kept::TurnPlan,
    rebuild: RebuildSpec,
    // Own the private files through result and session verification.
    scratch: mcp::UltraStageDir,
}

fn new_session_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Plan {
    pub(super) fn isolate(ctx: &LaunchContext<'_>) -> Result<Serving, DriverError> {
        let edge = mcp::Edge::new(ctx.input);
        let isolated = mcp::isolated(PROVIDER, &edge, ctx.seat.raw(), ctx.session.is_some())?;
        let hands = match mcp::boxed_hands(PROVIDER, &edge, &isolated, ctx.workdir)? {
            Some((command, args)) => Hands::Boxed { command, args },
            None => Hands::Native,
        };
        Ok(Serving::new(ctx, &edge, &isolated, hands))
    }

    pub(super) fn build(ctx: &LaunchContext<'_>, probe: bool) -> Result<Self, DriverError> {
        admit(ctx).map_err(|error| masked(error, ctx))?;
        let serving = Self::isolate(ctx)?;
        let operator = std::env::var_os("HOME");
        let executable = std::env::current_exe().unwrap_or_default();
        let bin = host_binary(ctx.bin, std::env::var_os("PATH").as_deref());
        let host = LaunchContext {
            bin: &bin,
            ..ctx.clone()
        };
        Self::stage_for(
            &host,
            probe,
            serving,
            operator.as_deref(),
            &executable,
            new_session_id,
        )
        .map_err(|error| masked(error, ctx))
    }

    #[cfg(test)]
    pub(super) fn stage(
        ctx: &LaunchContext<'_>,
        operator: Option<&OsStr>,
        executable: &Path,
    ) -> Result<Self, Error> {
        Self::stage_with_hands(ctx, operator, executable, Hands::Native)
    }

    #[cfg(test)]
    pub(super) fn stage_with_hands(
        ctx: &LaunchContext<'_>,
        operator: Option<&OsStr>,
        executable: &Path,
        hands: Hands,
    ) -> Result<Self, Error> {
        let edge = mcp::Edge::new(ctx.input);
        let isolated = mcp::isolated(PROVIDER, &edge, ctx.seat.raw(), ctx.session.is_some())
            .expect("valid test MCP input");
        Self::stage_for(
            ctx,
            false,
            Serving::new(ctx, &edge, &isolated, hands),
            operator,
            executable,
            new_session_id,
        )
    }

    pub(super) fn stage_for(
        ctx: &LaunchContext<'_>,
        probe: bool,
        serving: Serving,
        operator: Option<&OsStr>,
        executable: &Path,
        new_id: impl FnOnce() -> String,
    ) -> Result<Self, Error> {
        let Serving { hands, resumes } = serving;
        let is_boxed = matches!(hands, Hands::Boxed { .. });
        let (pin, effort, grants) = controls(ctx.seat, is_boxed)?;
        let gate_config = native_gate_config(&hands, executable, &grants)?;
        let (directory, cwd) = resolve_workdir(ctx.workdir)?;
        let auth = credential(operator)?;
        let scratch = mcp::create_ultra_stage_dir(ctx.workdir, ctx.input, "brokkr-grok-")?;
        let prompt = scratch.path().join("prompt");
        let temp = scratch.path().join("tmp");
        fs::create_dir(&temp).map_err(Error::Stage)?;
        fs::write(&prompt, ctx.prompt).map_err(Error::Stage)?;
        let turn = kept::TurnPlan::plan(
            ctx,
            probe,
            resumes,
            &cwd,
            &auth,
            gate_config.as_deref(),
            new_id,
        )?;
        let (home, session_arg) = match &turn {
            kept::TurnPlan::Kept(kept) => (
                kept.start.home().to_path_buf(),
                Some(kept.start.session_arg()),
            ),
            kept::TurnPlan::Unretained { .. } => {
                let home = scratch.path().join("home");
                stage_home(&home, &auth, gate_config.as_deref()).map_err(Error::Stage)?;
                (home, None)
            }
        };
        let inputs = CommandInputs {
            bin: ctx.bin,
            cwd: &cwd,
            prompt: &prompt,
            pin,
            effort,
            session: session_arg,
        };
        let surface = stage_surface(hands, scratch.path())?;
        let argv = inputs.build(surface, scratch.path());
        let env = environment(&home, &temp);
        Ok(Self {
            pin,
            surface,
            argv,
            directory,
            cwd,
            env,
            home,
            turn,
            rebuild: RebuildSpec {
                binary: ctx.bin.to_owned(),
                effort: effort.to_owned(),
                prompt,
                auth,
                gate_config,
            },
            scratch,
        })
    }

    pub(super) fn observe_version(&mut self, observed: Option<String>) -> Result<(), Error> {
        let kept::TurnPlan::Kept(kept) = &mut self.turn else {
            return Ok(());
        };
        match kept::REJOIN.observed(kept.qualify, observed) {
            Ok(version) => kept.version = Some(version),
            Err(reason) if kept.start.rejoining().is_some() => {
                kept.refusal = Some(reason);
                let cold = kept::Start::cold_staged(
                    &kept.root,
                    std::mem::take(&mut kept.cold_id),
                    &self.rebuild.auth,
                    self.rebuild.gate_config.as_deref(),
                )?;
                self.home = cold.home().to_path_buf();
                self.env.insert("HOME".into(), self.home.as_os_str().into());
                self.argv = CommandInputs {
                    bin: &self.rebuild.binary,
                    cwd: &self.cwd,
                    prompt: &self.rebuild.prompt,
                    pin: self.pin,
                    effort: &self.rebuild.effort,
                    session: Some(cold.session_arg()),
                }
                .build(self.surface, self.scratch.path());
                kept.start = cold;
            }
            Err(_) => {}
        }
        Ok(())
    }
}

struct CommandInputs<'a> {
    bin: &'a str,
    cwd: &'a str,
    prompt: &'a Path,
    pin: Pin,
    effort: &'a str,
    session: Option<(&'a str, &'a str)>,
}

fn native_gate_config(
    hands: &Hands,
    executable: &Path,
    grants: &[&str],
) -> Result<Option<String>, Error> {
    match hands {
        Hands::Native => {
            let executable = executable
                .to_str()
                .filter(|_| executable.is_absolute())
                .ok_or(Error::Executable)?;
            Ok(Some(gate::config(executable, grants)))
        }
        Hands::Boxed { .. } => Ok(None),
    }
}

fn resolve_workdir(workdir: &str) -> Result<(PathBuf, String), Error> {
    let directory = Path::new(if workdir.is_empty() { "." } else { workdir })
        .canonicalize()
        .map_err(Error::Workdir)?;
    let cwd = directory.to_str().ok_or(Error::WorkdirText)?.to_owned();
    Ok((directory, cwd))
}

fn stage_surface(hands: Hands, scratch: &Path) -> Result<ToolSurface, Error> {
    match hands {
        Hands::Native => Ok(ToolSurface::Native),
        Hands::Boxed { command, args } => {
            let agent = scratch.join(boxed::AGENT_FILE);
            fs::write(&agent, boxed::agent_markdown(SERVER_NAME, &command, &args))
                .map_err(Error::Stage)?;
            Ok(ToolSurface::boxed_default())
        }
    }
}

impl CommandInputs<'_> {
    fn build(self, surface: ToolSurface, scratch: &Path) -> Vec<String> {
        match surface {
            ToolSurface::Native => command(
                self.bin,
                self.cwd,
                self.prompt,
                self.pin,
                self.effort,
                self.session,
            ),
            ToolSurface::Boxed { .. } => boxed_command(
                self.bin,
                self.cwd,
                self.prompt,
                &scratch.join(boxed::AGENT_FILE),
                self.pin,
                self.effort,
                self.session,
            ),
        }
    }
}

pub(super) fn admit(ctx: &LaunchContext<'_>) -> Result<(), Error> {
    let raw = ctx.seat.raw();
    let composed = adapters::composed_launch(PROVIDER, raw, ctx.input).map_err(Error::Composed)?;
    // Opaque composition keeps the verified authored and fragment argv
    // intact. grok_composition_keeps_the_verified_argv binds that invariant.
    if !composed.managed.is_empty() {
        return Err(Error::Arguments);
    }
    Ok(())
}

/// Resolve a bare `binary` against the host's `search` path, because the child
/// is looked up on its own strict PATH, which holds no per-user install. Only
/// an absolute entry is searched: a relative one would name a file in the
/// seat's workdir. A name found nowhere is returned as it was given, so the
/// spawn reports it.
pub(super) fn host_binary(binary: &str, search: Option<&OsStr>) -> String {
    if binary.contains('/') {
        return binary.to_owned();
    }
    search
        .into_iter()
        .flat_map(std::env::split_paths)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(binary))
        .find(|file| file.is_file() && access(file, Access::EXEC_OK).is_ok())
        .and_then(|file| file.into_os_string().into_string().ok())
        .unwrap_or_else(|| binary.to_owned())
}

fn controls(seat: &SeatArgv, boxed: bool) -> Result<(Pin, &str, Vec<&str>), Error> {
    let (Some(model), Some(effort)) = (&seat.model, &seat.effort) else {
        return Err(Error::MissingPins);
    };
    let pin = Pin::read(model, effort)?;
    let grants = match seat.passthrough.as_slice() {
        [] => Vec::new(),
        [flag, _] if flag == GRANTS_FLAG && boxed => return Err(Error::BoxedBash),
        [flag, grants] if flag == GRANTS_FLAG => grants
            .split(',')
            .map(|grant| {
                gate::valid_grant(grant)
                    .then_some(grant)
                    .ok_or(Error::Grant(grant.into()))
            })
            .collect::<Result<Vec<_>, _>>()?,
        _ => return Err(Error::Arguments),
    };
    Ok((pin, effort, grants))
}

fn credential(operator: Option<&OsStr>) -> Result<PathBuf, Error> {
    let operator = operator.ok_or(Error::Home("HOME is unset"))?;
    if operator.is_empty() {
        return Err(Error::Home("HOME is empty"));
    }
    let path = Path::new(operator);
    if !path.is_absolute() {
        return Err(Error::Home("HOME must be an absolute path"));
    }
    if !path.is_dir() {
        return Err(Error::Home("HOME is not an existing directory"));
    }
    let auth = path
        .join(AUTH)
        .canonicalize()
        .map_err(|_| Error::Credential)?;
    if !auth.is_file() {
        return Err(Error::Credential);
    }
    Ok(auth)
}

fn stage_home(home: &Path, auth: &Path, config: Option<&str>) -> io::Result<()> {
    fs::create_dir_all(home.join(".grok"))?;
    symlink(auth, home.join(AUTH))?;
    if let Some(config) = config {
        fs::write(home.join(".grok/config.toml"), config)?;
    }
    Ok(())
}

pub(super) fn command(
    binary: &str,
    directory: &str,
    prompt: &Path,
    pin: Pin,
    effort: &str,
    session: Option<(&str, &str)>,
) -> Vec<String> {
    // Decision 0187 (amending 0172 ruling 2): AGENTS.md is read once by the
    // engine and delivered through the unified seat prompt (`--prompt-file`),
    // never re-read by the driver or duplicated on `--rules`.
    let argv = base_command(binary, directory, prompt, pin, effort).args([
        "--always-approve",
        "--no-memory",
        "--no-subagents",
        "--disable-web-search",
    ]);
    with_session(argv, session)
}

fn with_session(argv: ArgvBuilder, session: Option<(&str, &str)>) -> Vec<String> {
    let argv = match session {
        Some((flag, id)) => argv.args([flag, id]),
        None => argv,
    };
    argv.build()
}

pub(super) fn boxed_command(
    binary: &str,
    directory: &str,
    prompt: &Path,
    agent: &Path,
    pin: Pin,
    effort: &str,
    session: Option<(&str, &str)>,
) -> Vec<String> {
    let allow = boxed::allow_rule(SERVER_NAME);
    let argv = base_command(binary, directory, prompt, pin, effort).args([
        "--agent",
        &agent.to_string_lossy(),
        "--tools",
        boxed::GATEWAY_TOOLS,
        "--allow",
        &allow,
        "--no-memory",
        "--no-subagents",
        "--disable-web-search",
    ]);
    with_session(argv, session)
}

fn base_command(
    binary: &str,
    directory: &str,
    prompt: &Path,
    pin: Pin,
    effort: &str,
) -> ArgvBuilder {
    ArgvBuilder::new(binary).args([
        "--prompt-file",
        &prompt.to_string_lossy(),
        "--output-format",
        "stream-json",
        "--cwd",
        directory,
        "-m",
        pin.request,
        "--reasoning-effort",
        effort,
    ])
}

fn environment(home: &Path, temp: &Path) -> BTreeMap<String, OsString> {
    let mut env = BTreeMap::from([
        ("HOME".into(), home.as_os_str().into()),
        ("PATH".into(), "/usr/bin:/bin".into()),
        ("TMPDIR".into(), temp.as_os_str().into()),
        ("LANG".into(), "C.UTF-8".into()),
        ("GROK_TELEMETRY_ENABLED".into(), "0".into()),
        ("DISABLE_TELEMETRY".into(), "1".into()),
        ("GROK_TELEMETRY_TRACE_UPLOAD".into(), "0".into()),
        ("DISABLE_ERROR_REPORTING".into(), "1".into()),
        ("GROK_DISABLE_AUTOUPDATER".into(), "1".into()),
    ]);
    for compatibility in ["CLAUDE", "CURSOR", "CODEX"] {
        for surface in ["SKILLS", "RULES", "AGENTS", "MCPS", "HOOKS", "SESSIONS"] {
            env.insert(
                format!("GROK_{compatibility}_{surface}_ENABLED"),
                "0".into(),
            );
        }
    }
    env
}

pub(super) fn masked(error: impl std::fmt::Display, ctx: &LaunchContext<'_>) -> DriverError {
    masked_in(error, ctx.input, &ctx.secrets.current())
}

pub(super) fn masked_in(
    error: impl std::fmt::Display,
    input: &serde_json::Value,
    bindings: &[secret::BoundSecret],
) -> DriverError {
    let message = match input.get("phase").and_then(serde_json::Value::as_str) {
        Some(seat) => format!("seat '{seat}': {error}"),
        None => error.to_string(),
    };
    let words = adapters::escapes::without_ansi(&message);
    DriverError::MaskedGrok(secret::mask_projected(&words, bindings))
}
