//! An attempt-local Muse HOME inside the supplied scratch or the host's temporary
//! root, canonical login interlock and sealed launch.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, UNIX_EPOCH};

use rustix::fs::{
    fchmod, flock, fstat, mkdirat, openat, statat, symlinkat, unlinkat, AtFlags, Dir,
    FlockOperation, Mode, OFlags, Stat, CWD,
};
use rustix::io::Errno;

use super::gate::{self, Grant, GRANTS_FLAG};
use super::msp::Server;
use super::{EFFORT_FLAG, MODEL_FLAG};
use crate::adapter_data::{MUSE_BINARY_FLAG, MUSE_LOCK_DEADLINE};
use crate::adapters;
use crate::adapters::mcp::{self, Edge, McpRefusal};
use crate::drivers::{ArgvBuilder, LaunchContext};
use crate::overrides::{self, Override, OverrideError};

mod cleanup;

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error("muse needs a pinned model")]
    Model,
    #[error("muse model '{0}' has no measured effort list")]
    UnknownModel(String),
    #[error("muse needs a pinned reasoning effort")]
    Effort,
    #[error("muse reasoning effort '{effort}' is unavailable for pinned model '{model}'")]
    UnsupportedEffort { model: String, effort: String },
    #[error("muse does not accept authored options: {0}")]
    Options(String),
    #[error("muse shell grant is not a literal program or prefix: {0}")]
    Grant(String),
    #[error("muse launch refused: login credential {0} is unavailable; run muse login")]
    Credential(PathBuf),
    #[error("muse launch refused: the operator's HOME is unusable ({0})")]
    Home(&'static str),
    #[error("muse launch refused: scratch_dir is not a non-empty absolute path")]
    Scratch,
    #[error("muse launch refused: scratch_dir leaves the workspace or follows a symlink")]
    ScratchEscape,
    #[error("muse launch refused: cannot stage private configuration: {0}")]
    Stage(#[from] std::io::Error),
    #[error("muse launch refused: {0}")]
    Composition(String),
    #[error("muse launch refused: {0}")]
    Isolation(#[from] McpRefusal),
    #[error("muse launch refused: could not open or acquire login lock {path:?}: {source}")]
    Lock { path: PathBuf, source: Errno },
    #[error("muse launch refused: login lock {0:?} is held by another Muse seat")]
    LockBusy(PathBuf),
    #[error("muse launch refused: attempt deadline expired waiting for login lock {0:?}")]
    LockDeadline(PathBuf),
}

#[derive(Debug)]
pub(crate) struct Plan {
    pub(super) pin: Pin,
    pub(super) workdir: PathBuf,
    pub(super) env: BTreeMap<String, OsString>,
    pub(super) argv: Vec<String>,
    pub(super) home: StagedHome,
    staged: StagedFiles,
    pub(super) grants: Vec<Grant>,
    pub(super) resume_isolated: bool,
    lock: PathBuf,
    pub(super) server: Option<Server>,
    pub(super) deadline: Option<Instant>,
}

#[derive(Debug)]
struct StagedXdg {
    dot_local: Stat,
    xdg_data: Stat,
    xdg_state: Stat,
    xdg_cache: Stat,
    tmp: Stat,
    runtime: Stat,
}

#[derive(Debug)]
pub(super) struct StagedFiles {
    dot_config: Stat,
    muse_cfg: Stat,
    xdg: StagedXdg,
    settings: Stat,
    settings_bytes: Vec<u8>,
    auth_link: Stat,
    decisions: Stat,
    prompt: Stat,
    prompt_bytes: Vec<u8>,
}

#[derive(Debug)]
pub(super) struct StagedHome {
    path: PathBuf,
    /// The canonical directory `rel_stage` is walked from: the workspace root
    /// for a supplied `scratch_dir`, otherwise the host's temporary root.
    anchor: PathBuf,
    rel_stage: Vec<OsString>,
    scratch_fd: OwnedFd,
    stage_name: OsString,
    stage_fd: OwnedFd,
    stage_stat: Stat,
    managed: cleanup::ManagedStage,
}

impl StagedHome {
    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    fn stage_dir(
        &mut self,
        parent: BorrowedFd<'_>,
        name: &str,
        rel: &[&str],
    ) -> std::io::Result<(OwnedFd, Stat)> {
        let (fd, stat) = create_stage_dir(parent, name, Mode::RWXU)?;
        self.managed.record_dir(rel, fd.as_fd(), stat)?;
        Ok((fd, stat))
    }
}

impl Drop for StagedHome {
    fn drop(&mut self) {
        cleanup::clear_owned_tree(&self.managed, self.stage_fd.as_fd());
        if statat(
            &self.scratch_fd,
            &self.stage_name,
            AtFlags::SYMLINK_NOFOLLOW,
        )
        .is_ok_and(|actual| same_identity(&actual, &self.stage_stat).is_ok())
        {
            let _ = unlinkat(&self.scratch_fd, &self.stage_name, AtFlags::REMOVEDIR);
        }
    }
}

#[derive(Debug)]
pub(super) struct Pin {
    pub(super) model: String,
    pub(super) effort: String,
}

impl Pin {
    pub(super) fn read(ctx: &LaunchContext<'_>) -> Result<Self, Error> {
        let model = ctx.seat.model.clone().ok_or(Error::Model)?;
        let effort = ctx.seat.effort.clone().ok_or(Error::Effort)?;
        let efforts = match model.as_str() {
            "muse-wonder-1.0" | "muse-ember-1.1" | "muse-ember-1.0" | "muse-spark-1.3" => {
                &["minimal", "low", "medium", "high", "xhigh", "max"][..]
            }
            "muse-spark-1.2" => &["minimal", "low", "medium", "high", "xhigh"],
            _ => return Err(Error::UnknownModel(model)),
        };
        if !efforts.contains(&effort.as_str()) {
            return Err(Error::UnsupportedEffort { model, effort });
        }
        Ok(Self { model, effort })
    }
}

impl Plan {
    pub(super) fn build(ctx: &LaunchContext<'_>) -> Result<Self, Error> {
        let pin = Pin::read(ctx)?;
        let (grants, resume_isolated, server) = composition(ctx)?;
        let home = operator_home(std::env::var_os("HOME"))?;
        let mut plan = Self::stage_with(
            ctx,
            pin,
            grants,
            server,
            &home,
            &std::env::current_exe()?,
            &|name| std::env::var_os(name),
        )?;
        plan.resume_isolated = resume_isolated;
        Ok(plan)
    }

    pub(super) fn stage_with(
        ctx: &LaunchContext<'_>,
        pin: Pin,
        grants: Vec<Grant>,
        server: Option<Server>,
        operator: &Path,
        brokkr: &Path,
        read_env: &dyn Fn(&str) -> Option<OsString>,
    ) -> Result<Self, Error> {
        let (canonical_auth, lock) = resolve_credential(operator)?;
        let (workdir, mut home) = if server.is_some() {
            let workdir = Path::new(ctx.workdir).canonicalize()?;
            let parent = host_temp_parent(&workdir, ctx.input)?;
            (workdir, create_stage(parent)?)
        } else {
            open_stage_home(Path::new(ctx.workdir), ctx.input)?
        };
        let mut env = environment(home.path(), read_env);
        let hook = server.is_none().then_some(brokkr);
        let (prompt, staged) = stage_home(&mut home, &canonical_auth, hook, &grants, ctx.prompt)?;
        let argv = match &server {
            Some(_) => super::msp::launch(ctx.bin, &pin, &mut env),
            None => exec_argv(ctx.bin, &pin, path_text(&prompt)?),
        };
        Ok(Self {
            pin,
            workdir,
            home,
            staged,
            server,
            env,
            argv,
            grants,
            resume_isolated: false,
            lock,
            deadline: ctx
                .input
                .get(MUSE_LOCK_DEADLINE)
                .and_then(serde_json::Value::as_u64)
                .map(lock_deadline),
        })
    }

    pub(super) fn lock(&self) -> Result<LoginLock, Error> {
        lock(&self.lock, self.deadline)
    }

    /// Re-open the stage pathname one component at a time from its anchor
    /// with `O_NOFOLLOW | O_DIRECTORY`, check it matches the held stage
    /// descriptor's `(st_dev, st_ino)`, and confirm the entire managed stage
    /// tree (including XDG data/state/cache directories, absence of extra
    /// inputs, and staged file identities and bytes) matches staging.
    pub(super) fn verify_stage(&self) -> Result<(), Error> {
        let stage_fd = reopen_stage_dir(&self.home.anchor, &self.home.rel_stage)?;
        verify_fd_identity(stage_fd.as_fd(), &self.home.stage_stat)?;
        verify_dir_entries(
            stage_fd.as_fd(),
            &[
                ".cache",
                ".config",
                ".local",
                "decisions.jsonl",
                "prompt",
                "runtime",
                "tmp",
            ],
        )?;
        let dot_config = verify_stage_dir(
            stage_fd.as_fd(),
            ".config",
            &self.staged.dot_config,
            &["muse"],
        )?;
        let muse_cfg = verify_stage_dir(
            dot_config.as_fd(),
            "muse",
            &self.staged.muse_cfg,
            &["auth.json", "settings.json"],
        )?;
        verify_stage_file(
            muse_cfg.as_fd(),
            "settings.json",
            &self.staged.settings,
            &self.staged.settings_bytes,
        )?;
        verify_stage_symlink(muse_cfg.as_fd(), "auth.json", &self.staged.auth_link)?;
        verify_xdg_dirs(stage_fd.as_fd(), &self.staged.xdg)?;
        verify_stage_file(
            stage_fd.as_fd(),
            "decisions.jsonl",
            &self.staged.decisions,
            b"",
        )?;
        verify_stage_file(
            stage_fd.as_fd(),
            "prompt",
            &self.staged.prompt,
            &self.staged.prompt_bytes,
        )?;
        Ok(())
    }
}

/// Exclusive advisory login lock. When the driver's process tree is confirmed
/// settled (the subreaper sees no living descendants), drop unlocks the open
/// file description so a concurrent thread's fork-before-exec cannot hold it
/// past the turn; otherwise drop closes only this descriptor so any surviving
/// descendant keeps the lock until it exits.
pub(super) struct LoginLock(OwnedFd);

impl AsFd for LoginLock {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.0.as_fd()
    }
}

impl LoginLock {
    fn release(&self, settled: bool) {
        if settled {
            let _ = flock(&self.0, FlockOperation::Unlock);
        }
    }
}

impl Drop for LoginLock {
    fn drop(&mut self) {
        self.release(brokkr_protocol::process::tree_settled());
    }
}

fn resolve_credential(operator: &Path) -> Result<(PathBuf, PathBuf), Error> {
    let auth = operator.join(".config/muse/auth.json");
    let Some(canonical) = auth.canonicalize().ok().filter(|path| path.is_file()) else {
        return Err(Error::Credential(auth));
    };
    let lock = canonical
        .parent()
        .ok_or(Error::Credential(auth))?
        .join(".brokkr-seat.lock");
    Ok((canonical, lock))
}

fn create_stage_dir(
    parent: BorrowedFd<'_>,
    name: &str,
    mode: Mode,
) -> std::io::Result<(OwnedFd, Stat)> {
    mkdirat(parent, name, mode)?;
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = openat(parent, name, flags, Mode::empty())?;
    fchmod(&fd, mode)?;
    let stat = fstat(&fd)?;
    Ok((fd, stat))
}

fn create_stage_file(parent: BorrowedFd<'_>, name: &str, body: &[u8]) -> std::io::Result<Stat> {
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let fd = openat(parent, name, flags, Mode::RUSR | Mode::WUSR)?;
    let mut file = File::from(fd);
    file.write_all(body)?;
    Ok(fstat(&file)?)
}

fn stage_settings_bytes(
    brokkr: Option<&Path>,
    log: &Path,
    grants: &[Grant],
) -> std::io::Result<Vec<u8>> {
    let settings = match brokkr {
        Some(bin) => gate::settings(path_text(bin)?, path_text(log)?, grants),
        None => serde_json::json!({"schema_version": 1}),
    };
    Ok(settings.to_string().into_bytes())
}

fn stage_home(
    home: &mut StagedHome,
    canonical_auth: &Path,
    brokkr: Option<&Path>,
    grants: &[Grant],
    prompt_body: &str,
) -> std::io::Result<(PathBuf, StagedFiles)> {
    let home_path = home.path().to_path_buf();
    let stage_fd = home.stage_fd.as_fd().try_clone_to_owned()?;
    let fd = stage_fd.as_fd();
    let (dot_config_fd, dot_config) = home.stage_dir(fd, ".config", &[".config"])?;
    let cfg_fd = dot_config_fd.as_fd();
    let (muse_cfg_fd, muse_cfg) = home.stage_dir(cfg_fd, "muse", &[".config", "muse"])?;
    let xdg = stage_xdg_dirs(fd, home)?;
    symlinkat(canonical_auth, &muse_cfg_fd, "auth.json")?;
    let auth_link = statat(&muse_cfg_fd, "auth.json", AtFlags::SYMLINK_NOFOLLOW)?;
    home.managed
        .record_file(&[".config", "muse"], "auth.json", auth_link);
    let decisions = create_stage_file(fd, "decisions.jsonl", b"")?;
    home.managed.record_file(&[], "decisions.jsonl", decisions);
    let log = home_path.join("decisions.jsonl");
    let settings_bytes = stage_settings_bytes(brokkr, &log, grants)?;
    let settings = create_stage_file(muse_cfg_fd.as_fd(), "settings.json", &settings_bytes)?;
    home.managed
        .record_file(&[".config", "muse"], "settings.json", settings);
    let prompt_bytes = prompt_body.as_bytes().to_vec();
    let prompt = create_stage_file(fd, "prompt", &prompt_bytes)?;
    home.managed.record_file(&[], "prompt", prompt);
    Ok((
        home_path.join("prompt"),
        StagedFiles {
            dot_config,
            muse_cfg,
            xdg,
            settings,
            settings_bytes,
            auth_link,
            decisions,
            prompt,
            prompt_bytes,
        },
    ))
}

fn stage_xdg_dirs(stage_fd: BorrowedFd<'_>, home: &mut StagedHome) -> std::io::Result<StagedXdg> {
    let (dot_local_fd, dot_local) = home.stage_dir(stage_fd, ".local", &[".local"])?;
    let local_fd = dot_local_fd.as_fd();
    let (_, xdg_data) = home.stage_dir(local_fd, "share", &[".local", "share"])?;
    let (_, xdg_state) = home.stage_dir(local_fd, "state", &[".local", "state"])?;
    let (_, xdg_cache) = home.stage_dir(stage_fd, ".cache", &[".cache"])?;
    let (_, tmp) = home.stage_dir(stage_fd, "tmp", &["tmp"])?;
    let (_, runtime) = home.stage_dir(stage_fd, "runtime", &["runtime"])?;
    Ok(StagedXdg {
        dot_local,
        xdg_data,
        xdg_state,
        xdg_cache,
        tmp,
        runtime,
    })
}

fn verify_xdg_dirs(stage_fd: BorrowedFd<'_>, xdg: &StagedXdg) -> Result<(), Error> {
    let dot_local = verify_stage_dir(stage_fd, ".local", &xdg.dot_local, &["share", "state"])?;
    let _xdg_data = verify_stage_dir(dot_local.as_fd(), "share", &xdg.xdg_data, &[])?;
    let _xdg_state = verify_stage_dir(dot_local.as_fd(), "state", &xdg.xdg_state, &[])?;
    let _xdg_cache = verify_stage_dir(stage_fd, ".cache", &xdg.xdg_cache, &[])?;
    let _tmp = verify_stage_dir(stage_fd, "tmp", &xdg.tmp, &[])?;
    let runtime = verify_stage_dir(stage_fd, "runtime", &xdg.runtime, &[])?;
    verify_mode(runtime.as_fd(), Mode::RWXU)?;
    Ok(())
}

fn verify_mode(fd: BorrowedFd<'_>, expected: Mode) -> Result<(), Error> {
    let actual = fstat(fd).ok().ok_or(Error::ScratchEscape)?;
    let perms =
        Mode::from_raw_mode(actual.st_mode).intersection(Mode::RWXU | Mode::RWXG | Mode::RWXO);
    if perms != expected {
        return Err(Error::ScratchEscape);
    }
    Ok(())
}

fn open_dir_nofollow(parent: BorrowedFd<'_>, path: &Path) -> Result<OwnedFd, Error> {
    openat(
        parent,
        path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()
    .ok_or(Error::ScratchEscape)
}

fn reopen_stage_dir(anchor: &Path, rel_stage: &[OsString]) -> Result<OwnedFd, Error> {
    let mut dir_fd = open_dir_nofollow(CWD, anchor)?;
    for part in rel_stage {
        dir_fd = open_dir_nofollow(dir_fd.as_fd(), Path::new(part))?;
    }
    Ok(dir_fd)
}

fn same_identity(actual: &Stat, expected: &Stat) -> Result<(), Error> {
    if (actual.st_dev, actual.st_ino) != (expected.st_dev, expected.st_ino) {
        return Err(Error::ScratchEscape);
    }
    Ok(())
}

fn verify_fd_identity(fd: BorrowedFd<'_>, expected: &Stat) -> Result<(), Error> {
    let actual = fstat(fd).ok().ok_or(Error::ScratchEscape)?;
    same_identity(&actual, expected)
}

fn verify_dir_entries(dir_fd: BorrowedFd<'_>, expected: &[&str]) -> Result<(), Error> {
    let scan_fd = openat(
        dir_fd,
        ".",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()
    .ok_or(Error::ScratchEscape)?;
    let mut dir = Dir::read_from(scan_fd).ok().ok_or(Error::ScratchEscape)?;
    let mut seen = Vec::new();
    for entry in &mut dir {
        let entry = entry.ok().ok_or(Error::ScratchEscape)?;
        let name = entry.file_name();
        if name == c"." || name == c".." {
            continue;
        }
        seen.push(OsStr::from_bytes(name.to_bytes()).to_os_string());
    }
    seen.sort();
    let expected: Vec<OsString> = expected.iter().map(OsString::from).collect();
    if seen != expected {
        return Err(Error::ScratchEscape);
    }
    Ok(())
}

fn verify_stage_dir(
    parent: BorrowedFd<'_>,
    name: &str,
    expected: &Stat,
    expected_entries: &[&str],
) -> Result<OwnedFd, Error> {
    let fd = open_dir_nofollow(parent, Path::new(name))?;
    verify_fd_identity(fd.as_fd(), expected)?;
    verify_dir_entries(fd.as_fd(), expected_entries)?;
    Ok(fd)
}

fn verify_stage_file(
    parent: BorrowedFd<'_>,
    name: &str,
    expected: &Stat,
    expected_body: &[u8],
) -> Result<(), Error> {
    let fd = openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .ok()
    .ok_or(Error::ScratchEscape)?;
    verify_fd_identity(fd.as_fd(), expected)?;
    let mut body = Vec::new();
    File::from(fd)
        .take(expected_body.len() as u64 + 1)
        .read_to_end(&mut body)
        .ok()
        .ok_or(Error::ScratchEscape)?;
    if body != expected_body {
        return Err(Error::ScratchEscape);
    }
    Ok(())
}

fn verify_stage_symlink(parent: BorrowedFd<'_>, name: &str, expected: &Stat) -> Result<(), Error> {
    let actual = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)
        .ok()
        .ok_or(Error::ScratchEscape)?;
    same_identity(&actual, expected)
}

fn operator_home(raw: Option<OsString>) -> Result<PathBuf, Error> {
    let home = raw
        .filter(|value| !value.is_empty())
        .ok_or(Error::Home("HOME is unset or empty"))?;
    let path = PathBuf::from(home);
    if !path.is_absolute() {
        return Err(Error::Home("HOME is relative"));
    }
    if !path.is_dir() {
        return Err(Error::Home("HOME is not a directory"));
    }
    Ok(path)
}

fn relative_scratch(
    workdir: &Path,
    canonical_workdir: &Path,
    supplied: &serde_json::Value,
) -> Result<Vec<OsString>, Error> {
    let text = supplied
        .as_str()
        .filter(|path| !path.is_empty())
        .ok_or(Error::Scratch)?;
    let path = Path::new(text);
    if !path.is_absolute() {
        return Err(Error::Scratch);
    }
    let rel = path
        .strip_prefix(workdir)
        .or_else(|_| path.strip_prefix(canonical_workdir))
        .ok()
        .ok_or(Error::ScratchEscape)?;
    let mut parts = Vec::new();
    for component in rel.components() {
        let Component::Normal(part) = component else {
            return Err(Error::ScratchEscape);
        };
        parts.push(part.to_os_string());
    }
    if parts.is_empty() {
        return Err(Error::ScratchEscape);
    }
    Ok(parts)
}

/// The held directory a fresh stage is created in, at `rel` below `anchor`.
struct StageParent {
    anchor: PathBuf,
    rel: Vec<OsString>,
    path: PathBuf,
    fd: OwnedFd,
}

fn open_stage_home(
    workdir: &Path,
    input: &serde_json::Value,
) -> Result<(PathBuf, StagedHome), Error> {
    let canonical_workdir = workdir.canonicalize()?;
    let parent = match input.get("scratch_dir") {
        Some(supplied) => {
            let rel = relative_scratch(workdir, &canonical_workdir, supplied)?;
            workspace_parent(&canonical_workdir, rel)?
        }
        None => host_temp_parent(&canonical_workdir, input)?,
    };
    Ok((canonical_workdir, create_stage(parent)?))
}

/// The supplied scratch directory, made where it is missing and reached from
/// the workspace root without following a symlink.
fn workspace_parent(canonical_workdir: &Path, rel: Vec<OsString>) -> Result<StageParent, Error> {
    let mut fd = openat(
        CWD,
        canonical_workdir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(std::io::Error::from)?;
    let dir_mode = Mode::RWXU | Mode::RGRP | Mode::XGRP | Mode::ROTH | Mode::XOTH;
    let mut path = canonical_workdir.to_path_buf();
    for part in &rel {
        let _ = mkdirat(&fd, part, dir_mode);
        fd = open_dir_nofollow(fd.as_fd(), Path::new(part))?;
        path.push(part);
    }
    Ok(StageParent {
        anchor: canonical_workdir.to_path_buf(),
        rel,
        path,
        fd,
    })
}

/// The host's temporary root, for a seat the runtime gives no `scratch_dir`
/// (every boundary without `workspace_scratch`). A root inside the seat's own
/// paths refuses, so the stage never lands in the worktree.
fn host_temp_parent(
    canonical_workdir: &Path,
    input: &serde_json::Value,
) -> Result<StageParent, Error> {
    let root = mcp::host_config_root(path_text(canonical_workdir)?, input)?;
    Ok(StageParent {
        fd: open_dir_nofollow(CWD, &root)?,
        anchor: root.clone(),
        rel: Vec::new(),
        path: root,
    })
}

fn create_stage(parent: StageParent) -> Result<StagedHome, Error> {
    let stage_name = format!("brokkr-muse-{}", uuid::Uuid::new_v4().simple());
    mkdirat(&parent.fd, &stage_name, Mode::RWXU).map_err(std::io::Error::from)?;
    let stage_path = parent.path.join(&stage_name);
    let stage_fd = openat(
        &parent.fd,
        &stage_name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(std::io::Error::from)?;
    fchmod(&stage_fd, Mode::RWXU).map_err(std::io::Error::from)?;
    let stage_stat = fstat(&stage_fd).map_err(std::io::Error::from)?;
    let actual = fd_path(stage_fd.as_fd(), &stage_path)?;
    verify_stage_path(&stage_path, &parent.fd, &stage_name, &actual)?;
    let stage_name = OsString::from(stage_name);
    let mut rel_stage = parent.rel;
    rel_stage.push(stage_name.clone());
    Ok(StagedHome {
        path: stage_path,
        anchor: parent.anchor,
        rel_stage,
        scratch_fd: parent.fd,
        stage_name,
        stage_fd,
        stage_stat,
        managed: cleanup::ManagedStage::default(),
    })
}

fn verify_stage_path(
    expected: &Path,
    scratch_fd: &OwnedFd,
    stage_name: &str,
    actual: &Path,
) -> Result<(), Error> {
    if actual != expected {
        let _ = unlinkat(scratch_fd, stage_name, AtFlags::REMOVEDIR);
        return Err(Error::ScratchEscape);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn fd_path(fd: BorrowedFd<'_>, _expected: &Path) -> std::io::Result<PathBuf> {
    use std::os::fd::AsRawFd;
    fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd()))
}

#[cfg(not(target_os = "linux"))]
fn fd_path(fd: BorrowedFd<'_>, expected: &Path) -> std::io::Result<PathBuf> {
    let canonical = expected.canonicalize()?;
    let opened = rustix::fs::fstat(fd).map_err(std::io::Error::from)?;
    let meta = rustix::fs::lstat(&canonical).map_err(std::io::Error::from)?;
    if (opened.st_dev, opened.st_ino) != (meta.st_dev, meta.st_ino) {
        return Err(std::io::Error::other("staged directory moved"));
    }
    Ok(canonical)
}

fn lock_deadline(epoch_ms: u64) -> Instant {
    let end = UNIX_EPOCH + Duration::from_millis(epoch_ms);
    let remaining = end
        .duration_since(std::time::SystemTime::now())
        .unwrap_or_default();
    Instant::now() + remaining
}

fn lock(path: &Path, deadline: Option<Instant>) -> Result<LoginLock, Error> {
    lock_with(path, deadline, &mut |fd| {
        flock(fd, FlockOperation::NonBlockingLockExclusive)
    })
}

fn lock_with(
    path: &Path,
    deadline: Option<Instant>,
    try_lock: &mut dyn FnMut(&OwnedFd) -> Result<(), Errno>,
) -> Result<LoginLock, Error> {
    if deadline.is_some_and(|end| Instant::now() >= end) {
        return Err(Error::LockDeadline(path.into()));
    }
    let lock_error = |source| Error::Lock {
        path: path.into(),
        source,
    };
    let fd = openat(
        CWD,
        path,
        OFlags::CREATE | OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOFOLLOW,
        Mode::RUSR | Mode::WUSR,
    )
    .map_err(lock_error)?;
    let pause = Duration::from_millis(20);
    loop {
        if deadline.is_some_and(|end| Instant::now() >= end) {
            return Err(Error::LockDeadline(path.into()));
        }
        match try_lock(&fd) {
            Ok(()) => return Ok(LoginLock(fd)),
            Err(Errno::WOULDBLOCK) => {
                let Some(end) = deadline else {
                    return Err(Error::LockBusy(path.into()));
                };
                let remaining = end.saturating_duration_since(Instant::now());
                std::thread::sleep(pause.min(remaining));
            }
            Err(source) => return Err(lock_error(source)),
        }
    }
}

fn composition(ctx: &LaunchContext<'_>) -> Result<(Vec<Grant>, bool, Option<Server>), Error> {
    let extra = ctx.seat.raw();
    let composed =
        adapters::composed_launch("muse", extra, ctx.input).map_err(Error::Composition)?;
    let edge = Edge::new(ctx.input);
    let isolation = mcp::isolated("muse", &edge, extra, ctx.session.is_some())?;
    if !composed.managed.is_empty() {
        return Err(Error::Options(composed.managed.join(" ")));
    }
    let (_, options) = binary_option(&ctx.seat.passthrough);
    let grants = match options {
        [] => Ok(Vec::new()),
        [flag, raw] if flag == GRANTS_FLAG => raw
            .split(',')
            .map(|grant| Grant::parse(grant).ok_or_else(|| Error::Grant(grant.into())))
            .collect(),
        extras => Err(Error::Options(extras.join(" "))),
    }?;
    let server = mcp::boxed_hands("muse", &edge, &isolation, ctx.workdir)?
        .map(|(command, args)| Server::new(command, args, ctx.prompt));
    let qualified = super::keep::REJOIN
        .shape_for(ctx.input)
        .is_some_and(|shape| isolation.resumes_sealed("muse", shape));
    Ok((grants, qualified, server))
}

pub(crate) fn binary(extra: &[String]) -> Result<String, OverrideError> {
    let (declared, _) = binary_option(extra);
    let over = Override::MuseBin;
    Ok(overrides::read_set(over)?
        .unwrap_or_else(|| declared.unwrap_or(over.fallback()).to_string()))
}

fn binary_option(extra: &[String]) -> (Option<&str>, &[String]) {
    match extra {
        [flag, path, tail @ ..] if flag == MUSE_BINARY_FLAG => (Some(path), tail),
        _ => (None, extra),
    }
}

fn path_text(path: &Path) -> std::io::Result<&str> {
    path.to_str()
        .ok_or(std::io::Error::other("muse private path is not UTF-8"))
}

/// Inherit only `PATH` from the host environment (following opencode's clean
/// unboxed-seat environment, falling back to `/usr/bin:/bin` when unset or
/// empty); every other variable is engine-owned.
fn environment(
    home: &Path,
    read_env: &dyn Fn(&str) -> Option<OsString>,
) -> BTreeMap<String, OsString> {
    let path = read_env("PATH")
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| OsString::from("/usr/bin:/bin"));
    [
        ("HOME", home.into()),
        ("XDG_CONFIG_HOME", home.join(".config")),
        ("XDG_DATA_HOME", home.join(".local/share")),
        ("XDG_CACHE_HOME", home.join(".cache")),
        ("XDG_STATE_HOME", home.join(".local/state")),
        ("XDG_RUNTIME_DIR", home.join("runtime")),
        ("TMPDIR", home.join("tmp")),
    ]
    .into_iter()
    .map(|(key, value)| (key.into(), value.into_os_string()))
    .chain([
        ("PATH".into(), path),
        ("LANG".into(), "C.UTF-8".into()),
        ("MUSE_NO_AUTO_UPDATE".into(), "1".into()),
    ])
    .collect()
}

fn exec_argv(bin: &str, pin: &Pin, prompt: &str) -> Vec<String> {
    ArgvBuilder::new(bin)
        .args([
            "exec",
            "--json",
            "--disable-sandbox",
            "--disable-web-tools",
            "--approval-mode",
            "never",
            "--approval-judge",
            "off",
            "--disable-reminders",
            "--contributor-mode",
            "off",
            "-c",
            "telemetry.enabled=false",
            "--no-foreign-personal-context",
            MODEL_FLAG,
            &pin.model,
            EFFORT_FLAG,
            &pin.effort,
            "--prompt-file",
            prompt,
        ])
        .build()
}

#[cfg(test)]
mod tests;
