//! Unprivileged outer-container profile loading, `.brokkr/work/` scratch
//! provisioning, mixed-panel isolation enforcement, and deterministic
//! read-only workspace tree SHA-256 guards (decision 0142; #1570).

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use brokkr_core::realms::Boundary;
use brokkr_hands::hands::{
    snapshot_workspace_with_git_dirs, ContainerHandsPolicy, ContainerProfile,
    ContainerProfileError, HandsBoundary, NetworkIsolation, SealedContainer, ServeOptions,
    SnapshotError, SnapshotGitScope, WorkspaceSnapshot, CONTAINER_PROFILE_FILE,
};
use thiserror::Error;

use crate::bundle::{ExecutableBody, Invocation, PanelMember, SeatBody, SeatClass, StepBody};
use crate::engine::heads::tree::{
    encode as encode_tree_evidence, encode_tree_unreadable, TreeEvidence, Unreadable, PATH_LIMIT,
};
use crate::places;

/// Why loading a host or realm `container.json` failed. Always fails closed.
#[derive(Debug, Error)]
pub enum ContainerLoadError {
    #[error("reading container profile {}: {source}", path.display())]
    Unreadable {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(transparent)]
    Invalid(#[from] ContainerProfileError),
}

/// Format the refusal wording for a mixed read-only + writable concurrent
/// panel under `boundary: container` once for both [`MixedContainerPanel`] and
/// [`crate::boundary::Unboxable::ContainerMixedPanel`] (decision 0071 ruling 5).
pub(crate) fn format_mixed_container_panel(
    site: &str,
    read_only: &[String],
    writable: &[String],
) -> String {
    format!(
        "the `container` boundary refuses mixed read-only ({read_only:?}) and writable \
         ({writable:?}) concurrent panel at site '{site}'; outer-container full-tree \
         snapshot verification cannot separate concurrent mutations from a read-only vs \
         writable sibling in one shared checkout (decision 0142 ruling 4)"
    )
}

/// Refusal when a concurrent panel under `boundary: container` mixes read-only
/// and writable members in one shared checkout (decision 0142 ruling 4).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{}", format_mixed_container_panel(&self.site, &self.read_only, &self.writable))]
pub(crate) struct MixedContainerPanel {
    pub(crate) site: String,
    pub(crate) read_only: Vec<String>,
    pub(crate) writable: Vec<String>,
}

/// Map a realm [`Boundary`] to the hands-layer [`HandsBoundary`] once across
/// `brokkr-runtime` (decision 0071 ruling 5; #1570). Only `Boundary::Container`
/// selects container-scoped git `safe.directory` and container serving options;
/// `namespace` mode is never broadened.
pub(crate) fn hands_boundary(boundary: Boundary) -> HandsBoundary {
    match boundary {
        Boundary::Container => HandsBoundary::Container,
        Boundary::Namespace
        | Boundary::MicroVm
        | Boundary::Seatbelt
        | Boundary::Harness
        | Boundary::Open => HandsBoundary::Namespace,
    }
}

fn manifest_is_container(manifest: &serde_json::Value) -> bool {
    let site_container = manifest
        .get("boundary")
        .and_then(serde_json::Value::as_object)
        .is_some_and(|map| map.values().any(|v| v.as_str() == Some("container")));
    if site_container {
        return true;
    }
    let Some(realm) = manifest
        .pointer("/realms/realm")
        .and_then(serde_json::Value::as_str)
    else {
        return false;
    };
    manifest
        .pointer("/realms/map/realms")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|realms| {
            realms.iter().any(|entry| {
                entry.get("name").and_then(serde_json::Value::as_str) == Some(realm)
                    && entry.get("boundary").and_then(serde_json::Value::as_str)
                        == Some("container")
            })
        })
}

/// Derive [`HandsBoundary`] from a run journal's pinned `manifest.boundary`,
/// returning [`HandsBoundary::Container`] ONLY when the run itself was started
/// under `boundary: container` (never broadening `namespace` mode; decision
/// 0071 ruling 5; #1570).
pub fn manifest_boundary(events: &[brokkr_core::EventEnvelope]) -> HandsBoundary {
    let is_container = events.iter().any(|event| {
        event.event_type == brokkr_core::EventType::RunStarted
            && event
                .payload
                .get("manifest")
                .is_some_and(manifest_is_container)
    });
    if is_container {
        HandsBoundary::Container
    } else {
        HandsBoundary::Namespace
    }
}

/// Runtime container execution state held on [`crate::Engine`].
#[derive(Debug, Clone, Default)]
pub(crate) struct ContainerState {
    pub(crate) profile: ContainerProfile,
}

impl ContainerState {
    /// Derive the sealed container serving configuration for `boundary` and
    /// `workdir`, `None` outside `Boundary::Container` (decision 0071 ruling 5).
    pub(crate) fn sealed_container(
        &self,
        boundary: Boundary,
        workdir: &Path,
    ) -> Option<SealedContainer> {
        if boundary != Boundary::Container {
            return None;
        }
        Some(
            self.profile
                .sealed_serve(self.session_scratch_root(workdir)),
        )
    }

    /// Derive [`ServeOptions`] from `sealed` through the one shared helper
    /// (decision 0071 ruling 5).
    pub(crate) fn serve_options<'a>(
        boundary: Boundary,
        sealed: Option<&'a SealedContainer>,
    ) -> ServeOptions<'a> {
        ServeOptions::for_container(hands_boundary(boundary), sealed)
    }

    /// Explicit operator opt-ins governing container hands validation
    /// (decision 0142 rulings 2 and 3).
    pub(crate) fn hands_policy(&self) -> ContainerHandsPolicy {
        ContainerHandsPolicy {
            attest_outer_container: self.profile.attest_outer_container(),
            allow_unisolated_binds: self.profile.allow_unisolated_binds(),
            network: NetworkIsolation::from_attested(self.profile.network_isolated()),
            allow_shared_store_reach: self.profile.allow_shared_store_reach(),
        }
    }

    /// The container session scratch root inside `<workdir>/.brokkr/work/sessions`
    /// when `workspace_scratch` is enabled.
    pub(crate) fn session_scratch_root(&self, workdir: &Path) -> Option<PathBuf> {
        self.profile
            .workspace_scratch()
            .then(|| places::workspace_work_dir(workdir).join("sessions"))
    }
}

/// Host-level container profile path: `$XDG_CONFIG_HOME/brokkr/container.json`,
/// else `$HOME/.config/brokkr/container.json`.
pub fn host_container_profile_path(
    xdg_config_home: Option<&Path>,
    home: Option<&Path>,
) -> Option<PathBuf> {
    let base = match xdg_config_home.filter(|p| !p.as_os_str().is_empty()) {
        Some(xdg) => xdg.join("brokkr"),
        None => home
            .filter(|p| !p.as_os_str().is_empty())?
            .join(".config")
            .join("brokkr"),
    };
    Some(base.join(CONTAINER_PROFILE_FILE))
}

/// Realm-level container profile path: `<workspace>/.brokkr/container.json`.
pub fn realm_container_profile_path(workspace: &Path) -> PathBuf {
    workspace.join(places::FOLDER).join(CONTAINER_PROFILE_FILE)
}

fn read_optional_profile(path: &Path) -> Result<Option<ContainerProfile>, ContainerLoadError> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(ContainerLoadError::Unreadable {
                path: path.to_path_buf(),
                source,
            });
        }
    };
    let label = path.display().to_string();
    Ok(Some(ContainerProfile::parse(&label, &text)?))
}

/// Load and merge optional host and realm `container.json` declarations.
/// Absent files produce the strict default (empty allowlist, workspace scratch
/// disabled); any present but malformed or disallowed file fails closed.
pub fn load_container_profile(
    workspace: &Path,
    xdg_config_home: Option<&Path>,
    home: Option<&Path>,
) -> Result<ContainerProfile, ContainerLoadError> {
    let host = match host_container_profile_path(xdg_config_home, home) {
        Some(path) => read_optional_profile(&path)?.unwrap_or_default(),
        None => ContainerProfile::default(),
    };
    let realm =
        read_optional_profile(&realm_container_profile_path(workspace))?.unwrap_or_default();
    Ok(host.merge(&realm))
}

/// [`load_container_profile`] reading `XDG_CONFIG_HOME` and `HOME` from the
/// current process environment.
pub fn load_container_profile_from_env(
    workspace: &Path,
) -> Result<ContainerProfile, ContainerLoadError> {
    let xdg = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from);
    let home = std::env::var_os("HOME").map(PathBuf::from);
    load_container_profile(workspace, xdg.as_deref(), home.as_deref())
}

fn with_path<T>(path: &Path, result: std::io::Result<T>) -> std::io::Result<T> {
    match result {
        Ok(value) => Ok(value),
        Err(err) => Err(std::io::Error::new(
            err.kind(),
            format!("{}: {err}", path.display()),
        )),
    }
}

fn open_dir(path: &Path) -> std::io::Result<rustix::fd::OwnedFd> {
    use rustix::fs::{Mode, OFlags};
    with_path(
        path,
        rustix::fs::open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(std::io::Error::from),
    )
}

/// Create `name` under `parent` if absent and open it with
/// `O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC`, propagating `mkdirat`
/// errors other than `EEXIST` and failing closed with `path` attached if
/// `name` is a symlink or non-directory (#1570).
fn ensure_subdir(
    parent: &rustix::fd::OwnedFd,
    name: &str,
    path: &Path,
) -> std::io::Result<rustix::fd::OwnedFd> {
    use rustix::fs::{Mode, OFlags};
    let dir_mode = Mode::RWXU | Mode::RGRP | Mode::XGRP | Mode::ROTH | Mode::XOTH;
    match rustix::fs::mkdirat(parent, name, dir_mode) {
        Ok(()) | Err(rustix::io::Errno::EXIST) => {}
        Err(err) => return with_path(path, Err(std::io::Error::from(err))),
    }
    with_path(
        path,
        rustix::fs::openat(
            parent,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(std::io::Error::from),
    )
}

/// Open `name` inside `dir_fd` read-only with `O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC`
/// and verify via `fstat` that the opened descriptor is a non-hard-linked
/// regular file (`is_file() && nlink() == 1`) so symlinks, hard links, FIFOs,
/// directories, devices, and sockets fail closed immediately without blocking
/// (#1570).
fn open_checked_regular_file(
    dir_fd: &rustix::fd::OwnedFd,
    name: &str,
    path: &Path,
) -> std::io::Result<std::fs::File> {
    use rustix::fs::{Mode, OFlags};
    use std::os::unix::fs::MetadataExt;
    let fd = with_path(
        path,
        rustix::fs::openat(
            dir_fd,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(std::io::Error::from),
    )?;
    let file = std::fs::File::from(fd);
    let meta = with_path(path, file.metadata())?;
    if !meta.file_type().is_file() {
        let kind = if meta.file_type().is_dir() {
            ErrorKind::IsADirectory
        } else {
            ErrorKind::InvalidInput
        };
        return Err(std::io::Error::new(
            kind,
            format!("{}: is not a regular file", path.display()),
        ));
    }
    if meta.nlink() != 1 {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            format!(
                "{}: must not be hard-linked (nlink={})",
                path.display(),
                meta.nlink()
            ),
        ));
    }
    Ok(file)
}

fn read_existing_gitignore(
    work_fd: &rustix::fd::OwnedFd,
    path: &Path,
) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let mut file = match open_checked_regular_file(work_fd, ".gitignore", path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let mut bytes = Vec::new();
    with_path(path, file.read_to_end(&mut bytes))?;
    Ok(Some(bytes))
}

fn next_gitignore_temp_name() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    format!(".gitignore.tmp.{}.{seq}", std::process::id())
}

fn replace_gitignore_atomically(
    work_fd: &rustix::fd::OwnedFd,
    tmp_name: &str,
    path: &Path,
    write_body: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
    rename: impl FnOnce(&rustix::fd::OwnedFd, &str) -> std::io::Result<()>,
) -> std::io::Result<()> {
    use rustix::fs::{AtFlags, Mode, OFlags};
    let mode = Mode::RUSR | Mode::WUSR | Mode::RGRP | Mode::ROTH;
    let fd = with_path(
        path,
        rustix::fs::openat(
            work_fd,
            tmp_name,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            mode,
        )
        .map_err(std::io::Error::from),
    )?;
    let mut file = std::fs::File::from(fd);
    let outcome = write_body(&mut file).and_then(|()| {
        drop(file);
        rename(work_fd, tmp_name)
    });
    if let Err(err) = outcome {
        let _ = rustix::fs::unlinkat(work_fd, tmp_name, AtFlags::empty());
        return with_path(path, Err(err));
    }
    Ok(())
}

/// Atomically create or replace `.gitignore` inside `work_fd` without ever
/// truncating or overwriting an existing inode in place, so even under a
/// concurrent hard-link swap to a tracked file that file's inode is never
/// mutated (#1570).
fn write_checked_gitignore(work_fd: &rustix::fd::OwnedFd, path: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let _ = read_existing_gitignore(work_fd, path)?;
    let tmp_name = next_gitignore_temp_name();
    replace_gitignore_atomically(
        work_fd,
        &tmp_name,
        path,
        |file| file.write_all(b"*\n"),
        |dir_fd, src| {
            rustix::fs::renameat(dir_fd, src, dir_fd, ".gitignore").map_err(std::io::Error::from)
        },
    )
}

/// Ensure `<workdir>/.brokkr/work` exists without following symlinked
/// `.brokkr` or `.brokkr/work` ancestors and carries a strict self-ignoring
/// `.gitignore` equal to `*\n` (no `!` unignore negation rules) so prompt,
/// work, session, and result files located inside the workspace remain cleanly
/// gitignored and excluded from deliverables (#1570).
///
/// Validates `.brokkr` and `.brokkr/work` step-by-step via `mkdirat`
/// (propagating errors other than `EEXIST`) + `openat(O_DIRECTORY | O_NOFOLLOW)`,
/// opens existing `.gitignore` with `O_RDONLY | O_NOFOLLOW | O_NONBLOCK`
/// verifying regular-file status and `nlink() == 1` via `fstat`, and creates
/// or replaces it atomically via `openat(O_CREAT | O_EXCL | O_NOFOLLOW)` on a
/// unique sibling temp file followed by `renameat` (unlinking the temp file on
/// failure) so symlinked ancestors, hard-linked `.gitignore`, symlinks, FIFOs,
/// directories, devices, and sockets fail closed immediately with the failing
/// path attached and no existing inode is ever truncated in place.
pub fn ensure_workspace_work_dir(workdir: &Path) -> std::io::Result<PathBuf> {
    let root_fd = open_dir(workdir)?;
    let brokkr_path = workdir.join(places::FOLDER);
    let brokkr_fd = ensure_subdir(&root_fd, places::FOLDER, &brokkr_path)?;
    let dir = places::workspace_work_dir(workdir);
    let work_fd = ensure_subdir(&brokkr_fd, places::WORK, &dir)?;
    let ignore = dir.join(".gitignore");
    if read_existing_gitignore(&work_fd, &ignore)?.as_deref() != Some(b"*\n".as_slice()) {
        write_checked_gitignore(&work_fd, &ignore)?;
    }
    Ok(dir)
}

/// The full-tree read-only guard retains the paths it observed at arm time
/// so a seat cannot change where the verification reads Git metadata.
#[derive(Debug)]
pub(crate) struct ReadOnlyStart {
    workdir: PathBuf,
    excludes: Vec<PathBuf>,
    ledger: Option<PathBuf>,
    git_scope: SnapshotGitScope,
    before: Result<WorkspaceSnapshot, SnapshotError>,
}

/// Arm the deterministic read-only workspace snapshot (decision 0142 ruling 4).
pub(crate) fn snapshot_for_ro_guard(
    workdir: PathBuf,
    excludes: Vec<PathBuf>,
    ledger: Option<PathBuf>,
) -> Result<ReadOnlyStart, SnapshotError> {
    if !workdir.is_dir() {
        return Err(SnapshotError::NotADirectory { path: workdir });
    }
    let git_scope = crate::engine::worktree::git_dirs_for_ro_guard(&workdir)?;
    let before = read_ro_snapshot(&workdir, &excludes, ledger.as_deref(), &git_scope);
    Ok(ReadOnlyStart {
        workdir,
        excludes,
        ledger,
        git_scope,
        before,
    })
}

fn read_ro_snapshot(
    workdir: &Path,
    excludes: &[PathBuf],
    ledger: Option<&Path>,
    git_scope: &SnapshotGitScope,
) -> Result<WorkspaceSnapshot, SnapshotError> {
    let refs: Vec<&Path> = excludes.iter().map(PathBuf::as_path).collect();
    snapshot_workspace_with_git_dirs(workdir, &refs, ledger, Some(git_scope))
}

pub(crate) fn check_ro_guard(start: Result<ReadOnlyStart, SnapshotError>) -> Option<String> {
    check_ro_guard_with(start, crate::engine::worktree::git_dirs_for_ro_guard)
}

fn check_ro_guard_with(
    start: Result<ReadOnlyStart, SnapshotError>,
    discover: impl FnOnce(&Path) -> Result<SnapshotGitScope, SnapshotError>,
) -> Option<String> {
    let Ok(start) = start else {
        return Some(encode_tree_unreadable(Unreadable::Start));
    };
    let after = read_ro_snapshot(
        &start.workdir,
        &start.excludes,
        start.ledger.as_deref(),
        &start.git_scope,
    );
    if let Some(defect) = encode_ro_tree_defect(start.before, after) {
        return Some(defect);
    }
    match discover(&start.workdir) {
        Ok(after_scope) if after_scope == start.git_scope => None,
        Ok(_) | Err(_) => Some(encode_tree_unreadable(Unreadable::End)),
    }
}

/// Compare before- and after-snapshots and encode any workspace mutation or
/// unreadable snapshot as a typed `GATE-CHANGED-TREE` indeterminate reason
/// reusing [`TreeEvidence`] from `engine::heads::tree` (decision 0071 ruling 5).
pub(crate) fn encode_ro_tree_defect(
    before: Result<WorkspaceSnapshot, SnapshotError>,
    after: Result<WorkspaceSnapshot, SnapshotError>,
) -> Option<String> {
    match (before, after) {
        (Ok(before), Ok(after)) => before.diff(&after).map(|mutation| {
            let all = mutation.all_paths();
            let paths: Vec<String> = all
                .iter()
                .take(PATH_LIMIT)
                .map(|p| p.display().to_string())
                .collect();
            let omitted = all.len().saturating_sub(paths.len());
            encode_tree_evidence(&TreeEvidence::Changed {
                omitted,
                paths: &paths,
            })
        }),
        (Err(_), Ok(_)) => Some(encode_tree_unreadable(Unreadable::Start)),
        (Ok(_), Err(_)) => Some(encode_tree_unreadable(Unreadable::End)),
        (Err(_), Err(_)) => Some(encode_tree_unreadable(Unreadable::Both)),
    }
}

/// Whether the compiled site `label` declares read-only office access
/// (`access: "read-only"`), even when hired under `class: work` (#1570).
pub(crate) fn site_is_read_only(bundle: &crate::Bundle, label: &str) -> bool {
    bundle.sites.get(label).is_some_and(|facts| {
        facts.access == Some(brokkr_protocol::native_controls::Access::ReadOnly)
    })
}

/// Classify a concurrent panel under `boundary: container` (decision
/// 0142 ruling 4): returns `Ok(true)` when every member is read-only, `Ok(false)`
/// when every member is writable, and `Err(MixedContainerPanel)` when a panel
/// mixes read-only and writable members in one shared checkout.
pub(crate) fn panel_read_only_mode(
    bundle: &crate::Bundle,
    panel_label: &str,
    members: &[PanelMember],
) -> Result<bool, MixedContainerPanel> {
    let mut read_only = Vec::new();
    let mut writable = Vec::new();
    for member in members {
        let member_label = format!("{panel_label}:{}", member.name);
        if member.class == SeatClass::Gate || site_is_read_only(bundle, &member_label) {
            read_only.push(member.name.clone());
        } else {
            writable.push(member.name.clone());
        }
    }
    if !read_only.is_empty() && !writable.is_empty() {
        return Err(MixedContainerPanel {
            site: panel_label.to_string(),
            read_only,
            writable,
        });
    }
    Ok(!read_only.is_empty())
}

fn find_mixed_in_body(
    bundle: &crate::Bundle,
    site_label: &str,
    body: &SeatBody,
) -> Option<MixedContainerPanel> {
    match body {
        SeatBody::Invocation(Invocation::Single { .. }) => None,
        SeatBody::Invocation(Invocation::Panel { members, .. }) => {
            panel_read_only_mode(bundle, site_label, members).err()
        }
        SeatBody::Sequence { steps } => steps.iter().find_map(|step| match &step.body {
            StepBody::Invocation(Invocation::Panel { members, .. }) => {
                let label = format!("{site_label}:{}", step.name);
                panel_read_only_mode(bundle, &label, members).err()
            }
            StepBody::Invocation(Invocation::Single { .. }) | StepBody::Dialect { .. } => None,
        }),
        SeatBody::Select { cases, default } => cases
            .iter()
            .find_map(|(case, sub)| {
                find_mixed_in_body(bundle, &format!("{site_label}:{case}"), sub)
            })
            .or_else(|| {
                default.as_deref().and_then(|sub| {
                    find_mixed_in_body(bundle, &format!("{site_label}:default"), sub)
                })
            }),
    }
}

/// Find the first mixed read-only + writable concurrent panel anywhere in
/// `bundle` (standalone, sequence step, or select case) so `boundary: container`
/// refuses it fail-closed before any journal row is written.
pub(crate) fn find_mixed_container_panel(bundle: &crate::Bundle) -> Option<MixedContainerPanel> {
    bundle
        .seats
        .iter()
        .find_map(|(name, seat)| find_mixed_in_body(bundle, name, &seat.body))
}

/// The directory a run's seat results stand in, and each result file an
/// effect's input names under it (#346): one derivation for the seat
/// input, the read-only excludes and the directory's creation alike.
pub(crate) struct ResultPaths {
    dir: PathBuf,
}

impl ResultPaths {
    /// The directory holding seat result JSON files.
    pub(crate) fn dir(&self) -> &Path {
        &self.dir
    }

    /// `<effect><suffix>.json` in the directory, spelled as the seat's
    /// input carries it.
    pub(crate) fn file(&self, effect_id: &str, suffix: &str) -> String {
        let file = self.dir.join(format!("{effect_id}{suffix}.json"));
        file.to_string_lossy().into_owned()
    }
}

impl crate::Engine {
    /// Install the loaded host/realm container profile on this engine (#1570).
    pub fn set_container_profile(&mut self, profile: ContainerProfile) {
        self.container.profile = profile;
    }

    /// The engine's boundary lowered to [`HandsBoundary`] for container-scoped
    /// git commands (never broadening `namespace` mode).
    pub(crate) fn hands_boundary(&self) -> HandsBoundary {
        hands_boundary(self.boundary)
    }

    /// Where seat result JSON files are written: `<workdir>/.brokkr/work/results`
    /// when `workspace_scratch` is enabled, otherwise `<run_local>/results`.
    pub(crate) fn result_paths(&self, workdir: &Path) -> ResultPaths {
        let parent = if self.container.profile.workspace_scratch() {
            places::workspace_work_dir(workdir)
        } else {
            self.run_local()
        };
        ResultPaths {
            dir: parent.join(crate::engine::RESULTS),
        }
    }

    /// Optional in-workspace prompt/scratch directory `<workdir>/.brokkr/work/scratch`
    /// when `workspace_scratch` is enabled; `None` keeps legacy `/tmp` staging.
    pub(crate) fn scratch_dir(&self, workdir: &Path) -> Option<PathBuf> {
        self.container
            .profile
            .workspace_scratch()
            .then(|| places::workspace_work_dir(workdir).join(crate::engine::SEAT_SCRATCH))
    }

    /// Exact active engine-owned scratch and state paths to exclude from
    /// read-only full-tree snapshots under `boundary: container`, derived from
    /// canonical path helpers. When `workspace_scratch` is `false`, `.brokkr/work`
    /// is NOT excluded and `.forge` / `.brokkr/state` as a whole are NOT excluded,
    /// so arbitrary writes like `.brokkr/work/untracked.txt` or `.forge/planted`
    /// trigger `GATE-CHANGED-TREE`.
    pub(crate) fn container_ro_excludes(&self, workdir: &Path) -> Vec<PathBuf> {
        let run_local = self.run_local();
        let mut excludes = vec![
            self.result_paths(workdir).dir,
            crate::engine::boxed::artifact_root(&run_local),
            run_local.join(crate::engine::SEAT_SCRATCH),
        ];
        if self.container.profile.workspace_scratch() {
            excludes.push(places::workspace_work_dir(workdir));
        }
        if let Some(sqlite) = self.store.as_sqlite() {
            let db = sqlite.path();
            excludes.push(db.to_path_buf());
            for suffix in ["-wal", "-shm", "-journal", crate::run_lock::DIRECTORY] {
                let mut os = db.as_os_str().to_os_string();
                os.push(suffix);
                excludes.push(PathBuf::from(os));
            }
        }
        excludes
    }

    /// Ensure the results directory (and `.brokkr/work/.gitignore` when
    /// `workspace_scratch` is enabled) exists before spawning seats, failing
    /// closed when `.brokkr/work/.gitignore` or scratch directories cannot be
    /// validated or written (#1570).
    pub(crate) fn ensure_results_dir(&self) -> std::io::Result<()> {
        let workdir = self.workdir();
        if self.container.profile.workspace_scratch() {
            let work = ensure_workspace_work_dir(&workdir)?;
            let scratch = work.join(crate::engine::SEAT_SCRATCH);
            with_path(&scratch, std::fs::create_dir_all(&scratch))?;
            if self.boundary == Boundary::Container {
                // Results live elsewhere in this mode. Establish the
                // artifact root's parent before any read-only span starts.
                crate::engine::boxed::make_root(&self.run_local())
                    .map_err(std::io::Error::other)?;
            }
        }
        let results = self.result_paths(&workdir).dir;
        with_path(&results, std::fs::create_dir_all(&results))
    }

    /// Whether an effect body requires full-tree read-only SHA-256 enforcement
    /// under `boundary: container`, refusing mixed read-only + writable panels.
    pub(crate) fn container_body_read_only(
        &self,
        body: &ExecutableBody<'_>,
        site_name: &str,
        gate_effect: bool,
    ) -> Result<bool, MixedContainerPanel> {
        if self.boundary != Boundary::Container {
            return Ok(false);
        }
        match body {
            ExecutableBody::Sequence { steps } => {
                for step in *steps {
                    if let StepBody::Invocation(Invocation::Panel { members, .. }) = &step.body {
                        let label = format!("{site_name}:{}", step.name);
                        panel_read_only_mode(&self.bundle, &label, members)?;
                    }
                }
                Ok(false)
            }
            ExecutableBody::Invocation(Invocation::Single { .. }) => {
                Ok(gate_effect || site_is_read_only(&self.bundle, site_name))
            }
            ExecutableBody::Invocation(Invocation::Panel { members, .. }) => {
                panel_read_only_mode(&self.bundle, site_name, members)
            }
        }
    }

    /// Whether a sequence step requires full-tree read-only SHA-256
    /// enforcement under `boundary: container`. Mixed read-only + writable
    /// panels are refused before dispatch starts by [`Self::container_body_read_only`]
    /// and [`crate::boundary::refuse_unboxable_with`]; any residual mixed panel
    /// fails closed to `true` (enforcing the read-only guard).
    pub(crate) fn container_step_is_read_only(
        &self,
        is_gate: bool,
        label: &str,
        body: &StepBody,
    ) -> bool {
        if self.boundary != Boundary::Container {
            return false;
        }
        if is_gate {
            return true;
        }
        match body {
            StepBody::Invocation(Invocation::Single { .. }) => {
                site_is_read_only(&self.bundle, label)
            }
            StepBody::Invocation(Invocation::Panel { members, .. }) => {
                panel_read_only_mode(&self.bundle, label, members).unwrap_or(true)
            }
            StepBody::Dialect { .. } => false,
        }
    }
}

/// Refuse an input carrying `container_serve` before the engine seals it (#1570).
pub(crate) fn refuse_unsealed_container_serve(
    input: &serde_json::Value,
    refusal: &mut Option<String>,
) {
    let key = brokkr_hands::hands::CONTAINER_SERVE;
    if input.get(key).is_some() {
        refusal.get_or_insert_with(|| {
            format!(
                "dispatch refused: the input arrived carrying sealed container options \
                 ('{key}') before the engine sealed any (#1570)"
            )
        });
    }
}

impl crate::Bundle {
    /// Pin the resolved container profile into this bundle and its manifest's
    /// `files["@container/profile"]` digest so resume refuses any mutation to
    /// `.brokkr/container.json` or host container configuration (#1570), and
    /// refresh any pinned `crew.base_recipe_digest` so container runs keep a
    /// consistent structural recipe identity (decision 0181).
    pub fn pin_container_profile(&mut self, profile: ContainerProfile) {
        let value = serde_json::to_value(&profile).expect("ContainerProfile serializes");
        let digest = brokkr_core::canonical::sha256_hex(&value);
        self.manifest["files"]
            .as_object_mut()
            .expect("compiled bundle manifest holds files object")
            .insert(
                crate::bundle::CONTAINER_PROFILE_KEY.to_string(),
                serde_json::Value::String(digest),
            );
        if let Some(record) = self.crew_record.as_mut() {
            record.base_recipe_digest = brokkr_core::crew::base_recipe_digest(
                &self.manifest,
                self.chain_state.record.as_ref(),
            );
            self.manifest["crew"] =
                serde_json::to_value(&*record).expect("crew manifest record serializes");
        }
        self.container_profile = Some(profile);
    }
}

#[cfg(test)]
mod tests;
