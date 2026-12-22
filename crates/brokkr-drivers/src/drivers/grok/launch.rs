//! The pinned, unboxed Grok Build launch and its private HOME.

use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
    fs::{self, OpenOptions},
    io::{self, Read},
    os::unix::fs::{symlink, OpenOptionsExt},
    path::{Path, PathBuf},
};

use rustix::fs::{access, Access};

use super::{gate, PROVIDER};
use crate::{
    adapters::{self, mcp},
    drivers::{ArgvBuilder, DriverError, LaunchContext, SeatArgv},
    native_controls::SealedServers,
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
    #[error("grok seat does not support boxed hands or MCP server carriage")]
    Hands,
    #[error("grok seat does not support resume")]
    Resume,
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

pub(crate) struct Plan {
    pub(super) pin: Pin,
    pub(super) argv: Vec<String>,
    pub(super) directory: PathBuf,
    pub(super) env: BTreeMap<String, OsString>,
    pub(super) home: PathBuf,
    // Own the private files through result and session verification.
    _scratch: tempfile::TempDir,
}

impl Plan {
    pub(super) fn build(ctx: &LaunchContext<'_>) -> Result<Self, DriverError> {
        admit(ctx).map_err(|error| masked(error, ctx))?;
        let edge = mcp::Edge::new(ctx.input);
        mcp::isolated(PROVIDER, &edge, ctx.seat.raw(), false)?;
        let operator = std::env::var_os("HOME");
        let executable = std::env::current_exe().unwrap_or_default();
        let bin = host_binary(ctx.bin, std::env::var_os("PATH").as_deref());
        let host = LaunchContext {
            bin: &bin,
            ..ctx.clone()
        };
        Self::stage(&host, operator.as_deref(), &executable).map_err(|error| masked(error, ctx))
    }

    pub(super) fn stage(
        ctx: &LaunchContext<'_>,
        operator: Option<&OsStr>,
        executable: &Path,
    ) -> Result<Self, Error> {
        let (pin, effort, grants) = controls(ctx.seat)?;
        let executable = executable
            .to_str()
            .filter(|_| executable.is_absolute())
            .ok_or(Error::Executable)?;
        let directory = Path::new(if ctx.workdir.is_empty() {
            "."
        } else {
            ctx.workdir
        })
        .canonicalize()
        .map_err(Error::Workdir)?;
        let cwd = directory.to_str().ok_or(Error::WorkdirText)?;
        let rules = read_rules(&directory)?;
        let auth = credential(operator)?;
        let root = staging_root(ctx.workdir, ctx.input).map_err(Error::Stage)?;
        let scratch = mcp::private_config_dir(&root, "brokkr-grok-").map_err(Error::Stage)?;
        let home = scratch.path().join("home");
        let prompt = scratch.path().join("prompt");
        let temp = scratch.path().join("tmp");
        stage_home(&home, &auth, &gate::config(executable, &grants)).map_err(Error::Stage)?;
        fs::create_dir(&temp).map_err(Error::Stage)?;
        fs::write(&prompt, ctx.prompt).map_err(Error::Stage)?;
        let argv = command(ctx.bin, cwd, &prompt, pin, effort, rules.as_deref());
        let env = environment(&home, &temp);
        Ok(Self {
            pin,
            argv,
            directory,
            env,
            home,
            _scratch: scratch,
        })
    }
}

pub(super) fn admit(ctx: &LaunchContext<'_>) -> Result<(), Error> {
    if ctx.session.is_some() {
        return Err(Error::Resume);
    }
    let raw = ctx.seat.raw();
    let composed = adapters::composed_launch(PROVIDER, raw, ctx.input).map_err(Error::Composed)?;
    // Opaque composition keeps the verified authored and fragment argv
    // intact. grok_composition_keeps_the_verified_argv binds that invariant.
    if !composed.managed.is_empty() {
        return Err(Error::Arguments);
    }
    let edge = mcp::Edge::new(ctx.input);
    let carries_servers = edge.sealed().is_some_and(|input| {
        input.as_ref().is_ok_and(|input| {
            input.isolation.servers != SealedServers::Empty
                || input
                    .dialect
                    .stands
                    .is_some_and(crate::native_controls::SealedBoundary::boxes)
        })
    });
    if carries_servers || mcp::hands_are_boxed(ctx.input) {
        return Err(Error::Hands);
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

fn controls(seat: &SeatArgv) -> Result<(Pin, &str, Vec<&str>), Error> {
    let (Some(model), Some(effort)) = (&seat.model, &seat.effort) else {
        return Err(Error::MissingPins);
    };
    let pin = Pin::read(model, effort)?;
    let grants = match seat.passthrough.as_slice() {
        [] => Vec::new(),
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

fn staging_root(workdir: &str, input: &serde_json::Value) -> io::Result<PathBuf> {
    match input
        .get("scratch_dir")
        .and_then(serde_json::Value::as_str)
        .filter(|path| !path.is_empty())
    {
        Some(dir) => {
            let path = Path::new(dir);
            fs::create_dir_all(path)?;
            path.canonicalize()
        }
        None => mcp::host_config_root(workdir, input),
    }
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

fn stage_home(home: &Path, auth: &Path, config: &str) -> io::Result<()> {
    fs::create_dir_all(home.join(".grok"))?;
    symlink(auth, home.join(AUTH))?;
    fs::write(home.join(".grok/config.toml"), config)
}

pub(super) fn command(
    binary: &str,
    directory: &str,
    prompt: &Path,
    pin: Pin,
    effort: &str,
    rules: Option<&str>,
) -> Vec<String> {
    let argv = ArgvBuilder::new(binary).args([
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
        "--always-approve",
        "--no-memory",
        "--no-subagents",
        "--disable-web-search",
    ]);
    match rules {
        Some(text) => argv.arg(format!("--rules={text}")),
        None => argv,
    }
    .build()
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
    let message = match ctx.input.get("phase").and_then(serde_json::Value::as_str) {
        Some(seat) => format!("seat '{seat}': {error}"),
        None => error.to_string(),
    };
    let words = adapters::escapes::without_ansi(&message);
    DriverError::MaskedGrok(secret::mask_projected(&words, &ctx.secrets.current()))
}
