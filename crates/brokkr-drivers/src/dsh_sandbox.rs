//! The dsh harness sandbox runner (decision 0054).
//!
//! A dsh seat is confined by dsh's OWN sandbox
//! (`@deepseek-ai/dsh-sandbox-local`): a read-only host root plus a
//! writable session workspace, and nothing else. That boundary cannot
//! express an extra writable root — `SandboxExecutionPolicy` is
//! `{mode, workspaceRoot}` and `bwrapProfileArgs` binds only
//! `workspaceRoot` — so a seat in a linked `git worktree` cannot write
//! the metadata git keeps outside the worktree, and `git add` /
//! `git commit` fails to create
//! `$GIT_COMMON_DIR/worktrees/<name>/index.lock`.
//!
//! The provider's supported extension point is its `runnerCommand`: a
//! bwrap-compatible runner that receives the provider's profile
//! arguments and may refine them before executing bubblewrap. `brokkr
//! driver dsh` points that runner at [`RUNNER_VERB`] for a
//! `workspace-write` seat whose git metadata lies outside the workspace,
//! reusing the shared private Git common-directory implementation in
//! `brokkr-hands` (decision 0138 ruling 7).
//!
//! **The shared repository is never writable.** What the seat gets is
//! its own per-worktree directory — `index`, `HEAD`, its reflog — and a
//! PRIVATE common directory the driver staged: only this worktree's own
//! branch ref (no sibling branch refs), an `objects` directory whose
//! `info/alternates` names the real object store read-only, and empty
//! reflogs. The box's git follows it because the worktree's `commondir`
//! file, the one file git reads to find the shared directory, is masked
//! with a read-only bind naming that private store. So a commit in the
//! seat writes its objects and moves its branch inside the private store,
//! and the shared `objects`, `refs`, `packed-refs`, `logs` and every
//! sibling worktree stay outside the write set entirely — read-only under
//! the profile's own `--ro-bind / /`.
//!
//! Afterwards the trusted driver PROMOTES the worktree's own checked-out
//! branch (and, for workspace-boxed seats, run-scoped `refs/forge/*`
//! anchors the seat modified). Git refuses to check one branch out in two
//! worktrees, so that ref is this seat's and no sibling's; the promotion
//! fetches the seat's objects into the shared store through git's own
//! local transport (`fetch.fsckObjects=true`) and applies all changed
//! refs atomically with `--no-deref` compare-and-swap against the
//! baselines recorded BEFORE the seat started, so a branch the host moved
//! meanwhile refuses rather than being overwritten.
//!
//! **The store the box held is RECLAIMED before any trusted git reads
//! it.** The seat writes that directory, and the promotion then hands it
//! to git as a repository — so the runner first verifies the directory's
//! `(dev, ino)` with `O_NOFOLLOW | O_DIRECTORY`, strips every
//! administrative name in it, and re-authors `HEAD`, `config`, and
//! `objects/info/alternates` afresh from the shared repository.
//! `commondir` is why: git reads a git directory's common directory from
//! `<dir>/commondir` for ANY directory, including one given as `--git-dir`
//! (measured), so one file the box created would point the promotion's
//! `rev-parse` and its `upload-pack` at a configuration, a `HEAD`, a ref
//! store and an `alternates` line the SEAT chose.
//!
//! Only ONE layout is served here: a genuine linked worktree, whose
//! administrative directory Git itself would have placed at
//! `<common>/worktrees/<name>` and whose `gitdir` back-pointer names a
//! `.git` in this seat's own workspace directory — the directory, not
//! the `.git` path, because that path is one the seat can replace with a
//! symlink to somebody else's. Everything else refuses before the seat
//! starts (decision 0054's threat model). Git resolves `--git-dir` and
//! `--git-common-dir` by FOLLOWING a `.git` file, and a `.git` file
//! inside the workspace is a file the model can write: without the
//! topology and back-pointer checks a seat could hand the driver a
//! `commondir` naming an unrelated repository and have the runner bind
//! that repository's per-worktree metadata.
//!
//! The trusted paths travel in the runner's own argv, resolved by the
//! trusted driver BEFORE the seat starts, never re-resolved from a
//! workspace file the model can edit: the session workspace, the two git
//! directories, the bubblewrap the driver probed, the private store, and
//! the staged directory holding the three files the runner mounts
//! read-only. The runner executes that absolute bubblewrap itself; it
//! never searches `PATH` for one, so the boundary is the binary the
//! driver measured. It reads the profile it was handed to decide whether
//! those staged files are reachable, and refuses every bubblewrap option
//! it cannot read rather than guessing how many arguments follow it or
//! which host path the box could write through it.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::hands::bwrap::{Bwrap, Mount};
pub use crate::hands::{
    keep_store, promote_seat_commits, scope_refusal, stage_seat_store, GitScope, Promotion,
    SeatGitStore,
};
use crate::hands::{
    same_path, staged_file_refusal, within, ALTERNATES_FILE, COMMONDIR_FILE, MASK_FILE,
};

mod errors;

pub use errors::{
    KeptStore, RowRefusal, RunnerFlag, RunnerRefusal, ScopeRefusal, StagedRefusal, StoreError,
};

/// The stderr prefix dsh classifies as a runner failure, so a refusal
/// here reads "the command never ran", never "the command was denied".
pub const RUNNER_FAILURE_SIGNATURE: &str = "brokkr-dsh-sandbox-runner: ";

/// The bwrap-compatible verb the adapter names as dsh's runner.
pub const RUNNER_VERB: &str = "dsh-sandbox-runner";

/// Build the bubblewrap argv from the runner's argv: the runner's own
/// scope flags, then the profile the dsh provider composed, then the
/// command. Only the profile prefix is read; the command is opaque. The
/// program is the absolute bubblewrap named by `--bwrap`, never a `PATH`
/// lookup.
pub fn runner_argv(args: &[String]) -> Result<Vec<String>, RunnerRefusal> {
    let (scope, paths, rest) = parse_scope(args)?;
    let (profile, command) = split_profile(rest)?;
    let rooted = Mount::RoBind.flag();
    if profile.len() < 3 || profile[0] != rooted || profile[1] != "/" || profile[2] != "/" {
        return Err(RunnerRefusal::NotRootedReadOnly);
    }
    let binds = writable_binds(profile)?;
    let mut argv = vec![paths.bwrap.to_string_lossy().into_owned()];
    argv.extend(profile.iter().cloned());
    if workspace_writable(&binds, &scope.workspace) {
        argv.extend(scoped_git_binds(&scope, &paths, &binds)?);
    }
    argv.push("--".to_string());
    argv.extend(command.iter().cloned());
    Ok(argv)
}

/// The host paths the runner needs beside the git scope: the bubblewrap
/// the driver probed, the private common directory the seat writes, and
/// the staged directory holding the files the runner mounts read-only.
struct RunnerPaths {
    bwrap: PathBuf,
    store: PathBuf,
    trusted: PathBuf,
}

impl RunnerPaths {
    fn mask(&self) -> PathBuf {
        self.trusted.join(MASK_FILE)
    }

    fn commondir(&self) -> PathBuf {
        self.trusted.join(COMMONDIR_FILE)
    }

    fn alternates(&self) -> PathBuf {
        self.trusted.join(ALTERNATES_FILE)
    }
}

/// The runner's own flags, and the profile that follows them. A flag
/// given twice, or without its path, is a malformed runner invocation,
/// not something to interpret generously. `--bwrap`, `--store` and
/// `--trusted` must be absolute: the runner executes the binary and
/// mounts the directories the driver staged, and a relative spelling
/// would be resolved by a working directory the seat can move.
fn parse_scope(args: &[String]) -> Result<(GitScope, RunnerPaths, &[String]), RunnerRefusal> {
    let mut workspace: Option<PathBuf> = None;
    let mut git_dir: Option<PathBuf> = None;
    let mut common_dir: Option<PathBuf> = None;
    let mut bwrap: Option<PathBuf> = None;
    let mut store: Option<PathBuf> = None;
    let mut trusted: Option<PathBuf> = None;
    let mut index = 0;
    while index < args.len() {
        let Some(flag) = RunnerFlag::parse(&args[index]) else {
            break;
        };
        let slot = match flag {
            RunnerFlag::Workspace => &mut workspace,
            RunnerFlag::GitDir => &mut git_dir,
            RunnerFlag::CommonDir => &mut common_dir,
            RunnerFlag::Bwrap => &mut bwrap,
            RunnerFlag::Store => &mut store,
            RunnerFlag::Trusted => &mut trusted,
        };
        let value = args.get(index + 1).ok_or(RunnerRefusal::NeedsPath(flag))?;
        if slot.replace(PathBuf::from(value)).is_some() {
            return Err(RunnerRefusal::GivenTwice(flag));
        }
        index += 2;
    }
    let required = |value: Option<PathBuf>, flag| value.ok_or(RunnerRefusal::Required(flag));
    let workspace = required(workspace, RunnerFlag::Workspace)?;
    let git_dir = required(git_dir, RunnerFlag::GitDir)?;
    let common_dir = required(common_dir, RunnerFlag::CommonDir)?;
    let bwrap = required(bwrap, RunnerFlag::Bwrap)?;
    let store = required(store, RunnerFlag::Store)?;
    let trusted = required(trusted, RunnerFlag::Trusted)?;
    for (flag, path) in [
        (RunnerFlag::Bwrap, &bwrap),
        (RunnerFlag::Store, &store),
        (RunnerFlag::Trusted, &trusted),
    ] {
        if !path.is_absolute() {
            let path = path.clone();
            return Err(RunnerRefusal::NotAbsolute { flag, path });
        }
    }
    Ok((
        GitScope {
            workspace,
            git_dir,
            common_dir,
        },
        RunnerPaths {
            bwrap,
            store,
            trusted,
        },
        &args[index..],
    ))
}

/// The profile before the bare `--`, and the command after it.
fn split_profile(rest: &[String]) -> Result<(&[String], &[String]), RunnerRefusal> {
    let split = rest
        .iter()
        .position(|token| token == "--")
        .ok_or(RunnerRefusal::NoSeparator)?;
    Ok((&rest[..split], &rest[split + 1..]))
}

/// One bubblewrap option: how many arguments follow it, and — when the
/// option grants the box WRITE access to a host path — which of those
/// arguments name a host path it can write, each with the argument that
/// says where that path is MOUNTED when the option mounts it anywhere.
struct ProfileFlag {
    arity: usize,
    writes: &'static [(usize, Option<usize>)],
}

/// Bubblewrap 0.11's options, by name. The table is exhaustive on
/// purpose: an option the runner does not know is refused rather than
/// stepped over, because stepping over it means guessing how many
/// arguments follow — and a wrong guess reads an ARGUMENT as a flag, or
/// a flag as an argument, and the answer to "can the box write the files
/// the runner mounts read-only?" is then measured against the wrong
/// tokens. Only `--bind`, `--bind-try`, `--dev-bind`, `--dev-bind-try`
/// and `--overlay` name a host path the box can write; `--tmpfs`,
/// `--dir`, `--dev`, `--proc`, `--mqueue`, `--tmp-overlay` and
/// `--ro-overlay` make writable mount points with no host source behind
/// them, and every `--ro-` form is read-only by name.
///
/// `--overlay RWSRC WORKDIR DEST` names TWO host paths the box can fill:
/// the upper layer it writes through `DEST`, and the working directory
/// the kernel writes beside it, which is mounted nowhere.
///
/// `--bind-fd FD DEST` is deliberately absent. Its arity is known, but
/// its source is a file descriptor the runner cannot turn back into a
/// host path, so it cannot answer whether the staged files are reachable
/// through it. An option this runner cannot MEASURE is refused for the
/// same reason as one whose arity it does not know. `--args FD` is also
/// absent: it hides further options, including writable binds, in an
/// opaque descriptor that this scan cannot inspect.
fn profile_flag(flag: &str) -> Option<ProfileFlag> {
    let plain = |arity| Some(ProfileFlag { arity, writes: &[] });
    // The four host mounts are read back by the builder's own table, so
    // what the runner reads and what it writes cannot disagree.
    if let Some(mount) = Mount::from_flag(flag) {
        return Some(ProfileFlag {
            arity: 2,
            writes: if mount.writable() {
                &[(0, Some(1))]
            } else {
                &[]
            },
        });
    }
    match flag {
        "--help"
        | "--version"
        | "--level-prefix"
        | "--unshare-all"
        | "--share-net"
        | "--unshare-user"
        | "--unshare-user-try"
        | "--unshare-ipc"
        | "--unshare-pid"
        | "--unshare-net"
        | "--unshare-uts"
        | "--unshare-cgroup"
        | "--unshare-cgroup-try"
        | "--clearenv"
        | "--new-session"
        | "--die-with-parent"
        | "--as-pid-1"
        | "--disable-userns"
        | "--assert-userns-disabled" => plain(0),
        "--argv0" | "--userns" | "--userns2" | "--pidns" | "--uid" | "--gid" | "--hostname"
        | "--chdir" | "--unsetenv" | "--lock-file" | "--sync-fd" | "--remount-ro"
        | "--exec-label" | "--file-label" | "--proc" | "--dev" | "--tmpfs" | "--mqueue"
        | "--dir" | "--seccomp" | "--add-seccomp-fd" | "--block-fd" | "--userns-block-fd"
        | "--info-fd" | "--json-status-fd" | "--cap-add" | "--cap-drop" | "--perms" | "--size"
        | "--overlay-src" | "--tmp-overlay" | "--ro-overlay" => plain(1),
        "--setenv" | "--ro-bind-fd" | "--file" | "--bind-data" | "--ro-bind-data" | "--symlink"
        | "--chmod" => plain(2),
        "--dev-bind" | "--dev-bind-try" => Some(ProfileFlag {
            arity: 2,
            writes: &[(0, Some(1))],
        }),
        "--overlay" => Some(ProfileFlag {
            arity: 3,
            writes: &[(0, Some(2)), (1, None)],
        }),
        _ => None,
    }
}

/// One read-write grant in the profile: the host path the box can write,
/// and where that path is mounted inside the box, for the options that
/// mount it somewhere.
#[derive(Debug, PartialEq, Eq)]
struct WritableBind<'a> {
    source: &'a Path,
    destination: Option<&'a Path>,
}

/// Every read-write grant in the profile the runner was handed. Two
/// questions are answered from this one reading of the argv it was
/// actually given, rather than from what a dsh version's
/// `bwrapProfileArgs` is expected to emit: which grant makes this a
/// `workspace-write` seat — which needs the destination, because the
/// grant is `--bind <workspace> <workspace>` — and which host paths the
/// box can WRITE, which is every source here, mounted or not.
fn writable_binds(profile: &[String]) -> Result<Vec<WritableBind<'_>>, RunnerRefusal> {
    let mut binds = Vec::new();
    let mut index = 0;
    while index < profile.len() {
        let flag = &profile[index];
        let Some(shape) = profile_flag(flag) else {
            return Err(RunnerRefusal::UnreadOption(flag.clone()));
        };
        if index + shape.arity >= profile.len() {
            return Err(RunnerRefusal::Truncated(flag.clone()));
        }
        for &(source, destination) in shape.writes {
            binds.push(WritableBind {
                source: Path::new(&profile[index + 1 + source]),
                destination: destination.map(|at| Path::new(&profile[index + 1 + at])),
            });
        }
        index += 1 + shape.arity;
    }
    Ok(binds)
}

/// True when the profile binds the session workspace read-write at its
/// own path, which is what `workspace-write` means to the provider. A
/// `read-only` profile carries no such bind, and the runner then adds
/// nothing.
fn workspace_writable(binds: &[WritableBind<'_>], workspace: &Path) -> bool {
    binds
        .iter()
        .any(|bind| bind.destination == Some(bind.source) && same_path(bind.source, workspace))
}

/// Why the files the driver staged cannot be mounted read-only, or
/// `None`. All three stand for something git READS and the box must not
/// choose: the per-worktree config, the `commondir` that says which
/// common directory the seat's git writes, and the private store's
/// `alternates`. A bind is only as read-only as its source is
/// unreachable, so the directory holding them must lie outside every
/// path the box can write — the source of every read-write bind in the
/// profile the runner was handed, plus the read-write set this runner is
/// about to add itself. The seat's own workspace is one of those profile
/// sources, so it needs no separate arm.
fn trusted_refusal(
    paths: &RunnerPaths,
    scope: &GitScope,
    binds: &[WritableBind<'_>],
) -> Option<StagedRefusal> {
    if let Some(root) = binds
        .iter()
        .map(|bind| bind.source)
        .chain([scope.git_dir.as_path(), paths.store.as_path()])
        .find(|root| within(&paths.trusted, root))
    {
        return Some(StagedRefusal::Writable {
            trusted: paths.trusted.clone(),
            root: root.to_path_buf(),
        });
    }
    [
        (paths.mask(), true),
        (paths.commondir(), false),
        (paths.alternates(), false),
    ]
    .iter()
    .find_map(|(path, empty)| staged_file_refusal(path, *empty))
}

/// The scoped write set, in mount order: later binds sit over earlier
/// ones, so a mask always follows the bind it hides. Refuses a scope
/// that [`scope_refusal`] rejects rather than mounting it wider.
///
/// Nothing under the SHARED git directory is here except this worktree's
/// own administrative directory. The shared `objects`, `refs`,
/// `packed-refs` and `logs` are reached through the private store the
/// driver staged, and reached for READING through its `alternates`; the
/// seat's writes land in the store and the driver promotes one ref out of
/// it afterwards.
fn scoped_git_binds(
    scope: &GitScope,
    paths: &RunnerPaths,
    binds: &[WritableBind<'_>],
) -> Result<Vec<String>, RunnerRefusal> {
    // A primary checkout keeps its whole git directory under the
    // workspace the provider already made writable: nothing to add.
    if scope.common_dir.starts_with(&scope.workspace) {
        return Ok(Vec::new());
    }
    if let Some(problem) = scope_refusal(scope) {
        return Err(RunnerRefusal::Scope(problem));
    }
    if let Some(problem) = trusted_refusal(paths, scope, binds) {
        return Err(RunnerRefusal::Staged(problem));
    }
    let mut argv = Bwrap::default();
    let git = &scope.git_dir;
    let common = &scope.common_dir;
    let store = &paths.store;
    // The per-worktree directory holds index, HEAD and its reflog. Every
    // served scope keeps it outside the workspace (`scope_refusal` proves
    // it is `<common>/worktrees/<name>`), so it always needs the bind.
    argv.bind_in_place(Mount::Bind, git);
    // Config, wherever git reads it, is masked rather than bound
    // read-only-try: `--ro-bind-try` no-ops when the host file is absent —
    // the normal state of a linked worktree's per-worktree directory —
    // and the writable directory around it would then let a boxed command
    // CREATE one. A repository that has run `git sparse-checkout` carries
    // `extensions.worktreeConfig`, so the host would honour a
    // `core.hooksPath` written into `config.worktree`. Bubblewrap creates
    // the mount point for a missing destination, so the host gains an
    // empty file and the box gains no way to fill it.
    argv.mask(&paths.mask(), &git.join("config"));
    argv.mask(&paths.mask(), &git.join("config.worktree"));
    // `commondir` is the file git reads to find the shared directory, and
    // this is where the whole boundary turns: the box's git is handed the
    // PRIVATE store instead. Read-only and hard, so a write is `EROFS`
    // and unlink or rename over the mount point is `EBUSY`; the host's own
    // file is untouched, so a host `git` in the same worktree still reads
    // the real shared directory.
    argv.mask(&paths.commondir(), &git.join("commondir"));
    // The worktree's pointer back to its own `.git` file stays what the
    // host wrote: left writable, a boxed command could point the next
    // seat's resolution somewhere else.
    argv.bind_in_place(Mount::RoBind, &git.join("gitdir"));
    // So does the worktree's `HEAD`, and for the same reason one level
    // up: `HEAD` is what says which branch this worktree OWNS, and it is
    // the ref the driver promotes. Left writable, a seat could point it
    // at a sibling's branch and have the NEXT seat's honest commits
    // promoted onto it. A commit does not need to write `HEAD` — it moves
    // the branch `HEAD` names — so the work path is untouched; switching
    // branches or rebasing inside a seat is not served, and says so with
    // a lock failure rather than by quietly widening the write set.
    argv.bind_in_place(Mount::RoBind, &git.join("HEAD"));
    argv.tmpfs(&git.join("hooks"));
    // The private common directory: the seat's objects, refs and reflogs.
    // Read-only inside the store, because each is something git reads and
    // the seat must not choose: the repository's config (so `git config
    // --local` cannot plant a `core.hooksPath`), the shared HEAD, and the
    // alternates line that makes the real object store readable.
    argv.bind_in_place(Mount::Bind, store);
    argv.mask(&common.join("config"), &store.join("config"));
    // The store's `config.worktree` is live for the same reason the
    // per-worktree one is, and it matters one step further: `<store>/config`
    // is a copy of the shared config, so it carries
    // `extensions.worktreeConfig` for a repository that has run `git
    // sparse-checkout` — and the TRUSTED driver runs `git --git-dir=<store>`
    // over that config after the seat exits. Masked with the same empty
    // file, so the box cannot leave a configuration behind for the
    // promotion to read.
    argv.mask(&paths.mask(), &store.join("config.worktree"));
    argv.mask(&common.join("HEAD"), &store.join("HEAD"));
    argv.mask(&paths.alternates(), &store.join("objects/info/alternates"));
    // The hooks the seat's git would run are an empty tmpfs, per-worktree
    // and shared: the host's hooks are never on the seat's hook path, and
    // anything the seat writes there dies with the box.
    argv.tmpfs(&store.join("hooks"));
    // The order above is fixed, so no mask is shadowed by a later mount;
    // the builder holds that rule where the argv is finished, and the
    // fixtures' argv tests would refuse a profile that broke it.
    argv.finish().map_err(RunnerRefusal::Mounts)
}

/// True when this bubblewrap can build the empty-root profile here. The
/// probe is the provider's own: a read-only root around `true`.
pub fn bwrap_usable(bwrap: &Path) -> bool {
    let mut command = Command::new(bwrap);
    crate::adapters::spawn::budgeted_succeeds(command.args(["--ro-bind", "/", "/", "--", "true"]))
}

/// Refuse a bubblewrap that is present but cannot build the namespace.
pub fn require_usable_bwrap(bwrap: &Path) -> Result<(), RowRefusal> {
    if bwrap_usable(bwrap) {
        return Ok(());
    }
    Err(RowRefusal::Unusable(bwrap.to_path_buf()))
}

/// The `--patch` row that points dsh's sandbox provider at the runner.
/// One patch file is the launcher's only override channel, so this row
/// travels beside the seat's transcript and model rows. The resolved
/// bubblewrap and the two staged directories are trusted paths too: the
/// runner executes and mounts exactly what the driver staged, so the
/// boundary is what the driver measured rather than whatever the seat's
/// environment holds when a command runs.
pub fn sandbox_row(
    program: &str,
    bwrap: &Path,
    staged: &SeatGitStore,
    scope: &GitScope,
) -> Result<String, RowRefusal> {
    let mut row = format!(
        "# Written by `brokkr driver dsh` for one seat: the sandbox provider\n\
         # runs every command through this bwrap-compatible runner, which adds\n\
         # the scoped binds a linked worktree's commit needs and nothing else.\n\
         - id: sandbox\n\
         \x20 config:\n\
         \x20   runnerCommand:\n\
         \x20     - '{}'\n\
         \x20     - '{RUNNER_VERB}'\n",
        yaml_scalar(program)?
    );
    for (flag, path) in [
        (RunnerFlag::Workspace, scope.workspace.as_path()),
        (RunnerFlag::GitDir, scope.git_dir.as_path()),
        (RunnerFlag::CommonDir, scope.common_dir.as_path()),
        (RunnerFlag::Bwrap, bwrap),
        (RunnerFlag::Store, staged.store_path()),
        (RunnerFlag::Trusted, staged.trusted_path()),
    ] {
        row.push_str(&format!(
            "\x20     - '{flag}'\n\x20     - '{}'\n",
            yaml_scalar(&path.to_string_lossy())?
        ));
    }
    row.push_str(&format!(
        "\x20   runnerFailureSignatures:\n\
         \x20     - '{RUNNER_FAILURE_SIGNATURE}'\n\
         \x20     - 'bwrap: '\n"
    ));
    Ok(row)
}

/// A single-quoted YAML scalar with its quotes doubled. A path that
/// spans a line is refused rather than written, the same discipline the
/// transcript and settings rows use.
pub(crate) fn yaml_scalar(value: &str) -> Result<String, RowRefusal> {
    if value.contains('\n') || value.contains('\r') {
        return Err(RowRefusal::Multiline(value.to_string()));
    }
    Ok(value.replace('\'', "''"))
}

#[cfg(test)]
mod tests;
