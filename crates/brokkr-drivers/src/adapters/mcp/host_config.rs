//! Select the host root for per-launch configuration.

use std::{
    ffi::OsStr,
    io,
    os::fd::{AsRawFd, OwnedFd},
    path::{Component, Path, PathBuf},
};

use brokkr_hands::hands::workspace_host_mounts;
use brokkr_protocol::adapter_data::KEPT_SESSION_HOME;
use brokkr_protocol::hands_data::Sealed;
use rustix::fs::{fstat, mkdirat, openat, statat, unlinkat, AtFlags, Mode, OFlags, CWD};
use serde_json::Value;

use super::{sealed_reach, ARTIFACT_ROOT};

const HOST_TEMP: &str = "/tmp";

/// Why selecting or creating an Ultra host stage directory failed closed (decision 0166).
#[derive(Debug, thiserror::Error)]
pub(crate) enum StageRootError {
    #[error(
        "stage root '{}' lies inside mounted box path '{}'",
        root.display(),
        bind.display()
    )]
    InsideMount { root: PathBuf, bind: PathBuf },
    #[error(
        "could not prepare Ultra scratch root '{}': {kind}",
        path.display()
    )]
    ScratchRoot { path: PathBuf, kind: io::ErrorKind },
    #[error(
        "Ultra stage directory '{}' changed identity between creation and open",
        path.display()
    )]
    StageDirReplaced { path: PathBuf },
    #[error(
        "could not stage the private engine directory and launch configuration: {}",
        .0.kind()
    )]
    Io(#[from] io::Error),
}

/// Private Ultra launch directory created by the driver (mode 0700), opened
/// with `O_DIRECTORY | O_NOFOLLOW`, verified through its open descriptor's
/// resolved path, and removed on drop (decision 0166).
pub(crate) struct UltraStageDir {
    fd: OwnedFd,
    path: PathBuf,
}

impl UltraStageDir {
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Create a mode-0600 file directly inside this verified directory
    /// descriptor with `O_CREAT | O_EXCL | O_NOFOLLOW`.
    pub(crate) fn create_private_file(&self, name: &str) -> io::Result<std::fs::File> {
        let flags =
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        let fd = openat(&self.fd, name, flags, Mode::from_raw_mode(0o600))?;
        Ok(std::fs::File::from(fd))
    }
}

impl Drop for UltraStageDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

struct DirGuard<'a> {
    parent: &'a OwnedFd,
    leaf: &'a str,
    armed: bool,
}

impl Drop for DirGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let _ = unlinkat(self.parent, self.leaf, AtFlags::REMOVEDIR);
        }
    }
}

enum ParentChoice {
    Scratch(OwnedFd),
    Fallback(Option<PathBuf>),
}

/// A workspace namespace has its own /tmp. The host's fixed temporary
/// root also avoids inheriting a TMPDIR that another seat can write.
pub fn host_config_root(workdir: &str, input: &Value) -> io::Result<PathBuf> {
    outside_seat_paths(Path::new(HOST_TEMP), workdir, input)
}

struct StageHooks<'a> {
    before_create: &'a mut dyn FnMut(&Path),
    after_stage_mkdir: &'a mut dyn FnMut(&OwnedFd, &OsStr),
    fd_path: &'a dyn Fn(&OwnedFd) -> io::Result<PathBuf>,
}

/// Create a fresh private Ultra launch directory inside an external scratch
/// directory or the host root, verify its open descriptor's identity and
/// resolved path against every mounted box path and seat data path, and hold
/// the descriptor for descriptor-relative credential writes (decision 0166).
pub(crate) fn create_ultra_stage_dir(
    workdir: &str,
    input: &Value,
    prefix: &str,
) -> Result<UltraStageDir, StageRootError> {
    create_stage_dir(workdir, input, prefix, None)
}

/// A bound launch must stay below its engine-owned root. Never fall back
/// to an unregistered directory if that root cannot be used.
pub(crate) fn create_stage_dir(
    workdir: &str,
    input: &Value,
    prefix: &str,
    bound: Option<&Path>,
) -> Result<UltraStageDir, StageRootError> {
    let mut before_create = |_: &Path| {};
    let mut after_stage_mkdir = |_: &OwnedFd, _: &OsStr| {};
    create_ultra_stage_dir_with(
        workdir,
        input,
        prefix,
        bound,
        StageHooks {
            before_create: &mut before_create,
            after_stage_mkdir: &mut after_stage_mkdir,
            fd_path: &resolve_fd_path,
        },
    )
}

fn create_ultra_stage_dir_with(
    workdir: &str,
    input: &Value,
    prefix: &str,
    bound: Option<&Path>,
    mut hooks: StageHooks<'_>,
) -> Result<UltraStageDir, StageRootError> {
    let workdir_path = workdir_or_dot(workdir);
    let reach = sealed_reach(input);
    if let Some(parent) = bound {
        let check = |path: &Path| check_stage_root(path, workdir_path, input, &reach, None);
        check(parent)?;
        return create_stage_in(
            &open_dir_nofollow(parent)?,
            prefix,
            &mut hooks,
            &|resolved| {
                if resolved.parent() != Some(parent) {
                    return Err(StageRootError::StageDirReplaced {
                        path: resolved.to_owned(),
                    });
                }
                check(resolved)
            },
        );
    }
    let (parent_fd, fallback_scratch) = match open_scratch_root(
        scratch_dir(input),
        workdir_path,
        input,
        &reach,
        hooks.before_create,
    )? {
        ParentChoice::Scratch(fd) => (fd, None),
        ParentChoice::Fallback(scratch) => {
            let root = Path::new(HOST_TEMP).canonicalize()?;
            check_stage_root(&root, workdir_path, input, &reach, scratch.as_deref())?;
            (open_dir_nofollow(&root)?, scratch)
        }
    };
    create_stage_in(&parent_fd, prefix, &mut hooks, &|resolved| {
        check_stage_root(
            resolved,
            workdir_path,
            input,
            &reach,
            fallback_scratch.as_deref(),
        )
    })
}

fn open_scratch_root(
    raw_scratch: Option<&Path>,
    workdir: &Path,
    input: &Value,
    reach: &Sealed,
    before_create: &mut dyn FnMut(&Path),
) -> Result<ParentChoice, StageRootError> {
    let Some(raw) = raw_scratch else {
        return Ok(ParentChoice::Fallback(None));
    };
    let (candidate, existed) = match raw.canonicalize() {
        Ok(existing) => (existing, true),
        Err(_) => (resolve_candidate(raw), false),
    };
    if in_workdir(&candidate, workdir, reach) {
        return Ok(ParentChoice::Fallback(Some(candidate)));
    }
    check_stage_root(&candidate, workdir, input, reach, None)?;
    before_create(&candidate);
    let fd = if existed {
        open_dir_nofollow(&candidate).map_err(|err| scratch_root_io(&candidate, err))?
    } else {
        create_scratch_root(&candidate)?
    };
    Ok(ParentChoice::Scratch(fd))
}

fn create_scratch_root(candidate: &Path) -> Result<OwnedFd, StageRootError> {
    let (Some(parent), Some(leaf)) = (candidate.parent(), candidate.file_name()) else {
        return Err(StageRootError::ScratchRoot {
            path: candidate.to_path_buf(),
            kind: io::ErrorKind::InvalidInput,
        });
    };
    let parent_fd = open_dir_nofollow(parent).map_err(|err| scratch_root_io(candidate, err))?;
    mkdir_open_pinned(&parent_fd, leaf, candidate, scratch_root_io, &mut |_, _| {})
}

fn create_stage_in(
    parent_fd: &OwnedFd,
    prefix: &str,
    hooks: &mut StageHooks<'_>,
    guard: &dyn Fn(&Path) -> Result<(), StageRootError>,
) -> Result<UltraStageDir, StageRootError> {
    let leaf = format!("{prefix}{}", uuid::Uuid::new_v4().simple());
    let fd = mkdir_open_pinned(
        parent_fd,
        OsStr::new(&leaf),
        Path::new(&leaf),
        stage_dir_io,
        hooks.after_stage_mkdir,
    )?;
    let mut cleanup = DirGuard {
        parent: parent_fd,
        leaf: &leaf,
        armed: true,
    };
    let path = (hooks.fd_path)(&fd)?;
    guard(&path)?;
    cleanup.armed = false;
    Ok(UltraStageDir { fd, path })
}

fn mkdir_open_pinned_io(
    parent_fd: &OwnedFd,
    leaf: &OsStr,
    after_mkdir: &mut dyn FnMut(&OwnedFd, &OsStr),
) -> io::Result<Option<OwnedFd>> {
    mkdirat(parent_fd, leaf, Mode::from_raw_mode(0o700)).map_err(io::Error::from)?;
    let created = statat(parent_fd, leaf, AtFlags::SYMLINK_NOFOLLOW).map_err(io::Error::from)?;
    after_mkdir(parent_fd, leaf);
    let fd = openat(parent_fd, leaf, dir_open_flags(), Mode::empty()).map_err(io::Error::from)?;
    let opened = fstat(&fd).map_err(io::Error::from)?;
    Ok(((created.st_dev, created.st_ino) == (opened.st_dev, opened.st_ino)).then_some(fd))
}

fn mkdir_open_pinned(
    parent_fd: &OwnedFd,
    leaf: &OsStr,
    display_path: &Path,
    on_io: fn(&Path, io::Error) -> StageRootError,
    after_mkdir: &mut dyn FnMut(&OwnedFd, &OsStr),
) -> Result<OwnedFd, StageRootError> {
    match mkdir_open_pinned_io(parent_fd, leaf, after_mkdir) {
        Ok(Some(fd)) => Ok(fd),
        Ok(None) => Err(StageRootError::StageDirReplaced {
            path: display_path.to_path_buf(),
        }),
        Err(err) => Err(on_io(display_path, err)),
    }
}

fn scratch_root_io(path: &Path, err: io::Error) -> StageRootError {
    StageRootError::ScratchRoot {
        path: path.to_path_buf(),
        kind: err.kind(),
    }
}

fn stage_dir_io(_path: &Path, err: io::Error) -> StageRootError {
    StageRootError::Io(err)
}

fn dir_open_flags() -> OFlags {
    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC
}

fn open_dir_nofollow(path: &Path) -> io::Result<OwnedFd> {
    if !path.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "stage path must be absolute",
        ));
    }
    let mut parts = Vec::new();
    for component in path.components().skip(1) {
        let Component::Normal(part) = component else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "stage path contains a non-normal component",
            ));
        };
        parts.push(part);
    }
    let mut fd = openat(CWD, "/", dir_open_flags(), Mode::empty()).map_err(io::Error::from)?;
    for part in parts {
        fd = openat(&fd, part, dir_open_flags(), Mode::empty()).map_err(io::Error::from)?;
    }
    Ok(fd)
}

#[cfg(target_os = "linux")]
fn resolve_fd_path(fd: &OwnedFd) -> io::Result<PathBuf> {
    std::fs::read_link(format!("/proc/self/fd/{}", fd.as_raw_fd()))
}

#[cfg(target_os = "macos")]
fn resolve_fd_path(fd: &OwnedFd) -> io::Result<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut buf = [0u8; libc::PATH_MAX as usize];
    // SAFETY: `fd` is an open directory descriptor and `buf` holds `PATH_MAX` bytes for `F_GETPATH`.
    if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_GETPATH, buf.as_mut_ptr()) } == -1 {
        return Err(io::Error::last_os_error());
    }
    let len = buf.iter().position(|&byte| byte == 0).unwrap_or(buf.len());
    Ok(PathBuf::from(std::ffi::OsStr::from_bytes(&buf[..len])))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn resolve_fd_path(_fd: &OwnedFd) -> io::Result<PathBuf> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "Ultra descriptor path verification requires Linux or macOS",
    ))
}

pub(super) fn outside_seat_paths(temp: &Path, workdir: &str, input: &Value) -> io::Result<PathBuf> {
    let reach = sealed_reach(input);
    let root = temp.canonicalize()?;
    let reachable = seat_paths(workdir_or_dot(workdir), input)
        .into_iter()
        .flatten()
        .chain(scratch_dir(input))
        .chain([reach.worktree().path()])
        .chain(reach.binds().iter().map(|bind| bind.path()));
    if reachable
        .filter_map(|path| path.canonicalize().ok())
        .any(|path| root.starts_with(path))
    {
        return Err(io::Error::other(
            "the host temporary directory is inside the seat's paths",
        ));
    }
    Ok(root)
}

fn workdir_or_dot(workdir: &str) -> &Path {
    Path::new(if workdir.is_empty() { "." } else { workdir })
}

fn in_workdir(candidate: &Path, workdir: &Path, reach: &Sealed) -> bool {
    let worktree = reach.worktree().path();
    let bases = [
        Some(workdir),
        (!worktree.as_os_str().is_empty()).then_some(worktree),
    ];
    bases
        .into_iter()
        .flatten()
        .any(|base| candidate.starts_with(resolve_candidate(base)))
}

fn scratch_dir(input: &Value) -> Option<&Path> {
    input
        .get("scratch_dir")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty())
        .map(Path::new)
}

fn seat_paths<'a>(workdir: &'a Path, input: &'a Value) -> [Option<&'a Path>; 4] {
    let path = |key| input.get(key).and_then(Value::as_str).map(Path::new);
    [
        Some(workdir),
        path("result_path").and_then(Path::parent),
        path(ARTIFACT_ROOT),
        path(KEPT_SESSION_HOME),
    ]
}

fn check_stage_root(
    candidate: &Path,
    workdir: &Path,
    input: &Value,
    reach: &Sealed,
    resolved_scratch: Option<&Path>,
) -> Result<(), StageRootError> {
    let mounted = workspace_host_mounts(reach)
        .into_iter()
        .chain(seat_paths(workdir, input).into_iter().flatten())
        .filter(|entry| !entry.as_os_str().is_empty())
        .map(resolve_candidate)
        .chain(resolved_scratch.map(Path::to_path_buf))
        .find(|mounted| candidate.starts_with(mounted));
    if let Some(bind) = mounted {
        return Err(StageRootError::InsideMount {
            root: candidate.to_path_buf(),
            bind,
        });
    }
    Ok(())
}

fn resolve_candidate(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or(path.to_path_buf());
    abs.ancestors()
        .find_map(|ancestor| {
            let resolved = ancestor.canonicalize().ok()?;
            let tail = abs.strip_prefix(ancestor).unwrap_or(Path::new(""));
            Some(if tail.as_os_str().is_empty() {
                resolved
            } else {
                resolved.join(tail)
            })
        })
        .unwrap_or(abs)
}

#[cfg(test)]
pub(crate) mod tests;
