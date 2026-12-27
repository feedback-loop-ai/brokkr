//! The pinned Grok Build launch (unboxed level 1 and boxed level 3) and its private HOME.

use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs::{self, OpenOptions},
    io::{self, Read},
    os::unix::fs::{symlink, OpenOptionsExt},
    path::{Path, PathBuf},
};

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
const RULES_LIMIT: u64 = 64 * 1024;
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
    #[error("grok seat could not read AGENTS.md as UTF-8 rules: {0}")]
    Rules(io::Error),
    #[error("grok seat refuses AGENTS.md over 64 KiB")]
    RulesTooLong,
    #[error("grok seat refuses AGENTS.md containing a NUL byte")]
    RulesNul,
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

struct RebuildSpec {
    binary: String,
    effort: String,
    prompt: PathBuf,
    rules: Option<String>,
    auth: PathBuf,
    gate_config: String,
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
    _scratch: mcp::UltraStageDir,
}

fn new_session_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl Plan {
    pub(super) fn build(ctx: &LaunchContext<'_>, probe: bool) -> Result<Self, DriverError> {
        admit(ctx).map_err(|error| masked(error, ctx))?;
        let edge = mcp::Edge::new(ctx.input);
        let isolated = mcp::isolated(PROVIDER, &edge, ctx.seat.raw(), ctx.session.is_some())?;
        let hands = match mcp::boxed_hands(PROVIDER, &edge, &isolated, ctx.workdir)? {
            Some((command, args)) => Hands::Boxed { command, args },
            None => Hands::Native,
        };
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
            &isolated,
            operator.as_deref(),
            &executable,
            hands,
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
            &isolated,
            operator,
            executable,
            hands,
            new_session_id,
        )
    }

    pub(super) fn stage_for(
        ctx: &LaunchContext<'_>,
        probe: bool,
        isolated: &mcp::Isolated,
        operator: Option<&OsStr>,
        executable: &Path,
        hands: Hands,
        new_id: impl FnOnce() -> String,
    ) -> Result<Self, Error> {
        let is_boxed = matches!(hands, Hands::Boxed { .. });
        let (pin, effort, grants) = controls(ctx.seat, is_boxed)?;
        let config = native_gate_config(&hands, executable, &grants)?;
        let (directory, cwd) = resolve_workdir(ctx.workdir)?;
        let rules = read_rules(&directory)?;
        let auth = credential(operator)?;
        let scratch = mcp::create_ultra_stage_dir(ctx.workdir, ctx.input, "brokkr-grok-")?;
        let prompt = scratch.path().join("prompt");
        let temp = scratch.path().join("tmp");
        fs::create_dir(&temp).map_err(Error::Stage)?;
        fs::write(&prompt, ctx.prompt).map_err(Error::Stage)?;
        let gate_config = config.clone().unwrap_or_default();
        let turn = kept::TurnPlan::plan(
            ctx,
            probe || is_boxed,
            isolated,
            &cwd,
            &auth,
            &gate_config,
            new_id,
        )?;
        let (home, session_arg) = match &turn {
            kept::TurnPlan::Kept(kept) => (
                kept.start.home().to_path_buf(),
                Some(kept.start.session_arg()),
            ),
            kept::TurnPlan::Unretained { .. } => {
                let home = scratch.path().join("home");
                stage_home(&home, &auth, config.as_deref()).map_err(Error::Stage)?;
                (home, None)
            }
        };
        let inputs = CommandInputs {
            bin: ctx.bin,
            cwd: &cwd,
            prompt: &prompt,
            pin,
            effort,
            rules: rules.as_deref(),
            session: session_arg,
        };
        let (surface, argv) = stage_surface(hands, scratch.path(), &inputs)?;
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
                rules,
                auth,
                gate_config,
            },
            _scratch: scratch,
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
                    &self.rebuild.gate_config,
                )?;
                self.home = cold.home().to_path_buf();
                self.env.insert("HOME".into(), self.home.as_os_str().into());
                self.argv = command(
                    &self.rebuild.binary,
                    &self.cwd,
                    &self.rebuild.prompt,
                    self.pin,
                    &self.rebuild.effort,
                    self.rebuild.rules.as_deref(),
                    Some(cold.session_arg()),
                );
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
    rules: Option<&'a str>,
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

fn stage_surface(
    hands: Hands,
    scratch: &Path,
    inputs: &CommandInputs<'_>,
) -> Result<(ToolSurface, Vec<String>), Error> {
    match hands {
        Hands::Native => Ok((
            ToolSurface::Native,
            command(
                inputs.bin,
                inputs.cwd,
                inputs.prompt,
                inputs.pin,
                inputs.effort,
                inputs.rules,
                inputs.session,
            ),
        )),
        Hands::Boxed { command, args } => {
            let agent = scratch.join(boxed::AGENT_FILE);
            fs::write(&agent, boxed::agent_markdown(SERVER_NAME, &command, &args))
                .map_err(Error::Stage)?;
            Ok((
                ToolSurface::boxed_default(),
                boxed_command(
                    inputs.bin,
                    inputs.cwd,
                    inputs.prompt,
                    &agent,
                    inputs.pin,
                    inputs.effort,
                    inputs.rules,
                ),
            ))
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

fn read_rules(directory: &Path) -> Result<Option<String>, Error> {
    let opened = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(directory.join("AGENTS.md"));
    let file = match opened {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(Error::Rules(error)),
    };
    if !file.metadata().map_err(Error::Rules)?.is_file() {
        return Err(Error::Rules(io::Error::other("expected a regular file")));
    }
    let mut bytes = Vec::new();
    file.take(RULES_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(Error::Rules)?;
    if bytes.len() as u64 > RULES_LIMIT {
        return Err(Error::RulesTooLong);
    }
    if bytes.contains(&0) {
        return Err(Error::RulesNul);
    }
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|error| Error::Rules(io::Error::other(error)))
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
    rules: Option<&str>,
    session: Option<(&str, &str)>,
) -> Vec<String> {
    let argv = base_command(binary, directory, prompt, pin, effort).args([
        "--always-approve",
        "--no-memory",
        "--no-subagents",
        "--disable-web-search",
    ]);
    let argv = match session {
        Some((flag, id)) => argv.args([flag, id]),
        None => argv,
    };
    with_rules(argv, rules).build()
}

pub(super) fn boxed_command(
    binary: &str,
    directory: &str,
    prompt: &Path,
    agent: &Path,
    pin: Pin,
    effort: &str,
    rules: Option<&str>,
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
    with_rules(argv, rules).build()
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

fn with_rules(argv: ArgvBuilder, rules: Option<&str>) -> ArgvBuilder {
    match rules {
        Some(text) => argv.arg(format!("--rules={text}")),
        None => argv,
    }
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
