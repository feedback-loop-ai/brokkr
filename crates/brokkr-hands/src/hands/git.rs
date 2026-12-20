//! What the host's Git says about a worktree, asked outside the box
//! (decision 0043 ruling 6). Moved out of `hands.rs`, frozen at its
//! baseline, when the box's Git directories became the sealed reach's
//! (decision 0065 slice two, U8a2c): Git is asked them to seal a reach and
//! to observe it again, never for where a box mounts them.

use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use crate::process::spawned::output;

#[cfg(any(test, feature = "test-support"))]
pub mod corpus;
mod direction;
mod env;
mod filter;
mod nested;
mod pins;
mod refusal;
pub(in crate::hands) mod route;
pub use env::GitEnvironment;
pub use filter::{classify_content_filters, ContentFilterCheck};
pub(in crate::hands) use nested::{
    is_git_dir, nested_git_entries, resolve_commondir, resolve_nested_git,
};
pub use pins::{expected_git_dirs, refuse_primary_commondir, GitPinTrust, GitPins};
pub use refusal::{ArmRefusal, EntryCause, GitPinError};
pub use route::CanonicalPath;

/// What the host knows about the worktree's git that the box must be
/// told, gathered OUTSIDE the box before it is built (decision 0043
/// ruling 6): where the two git directories are, and who the seat
/// commits as.
///
/// A repository has two identities, and a linked `git worktree` makes
/// the difference load-bearing: `--git-dir` names the per-worktree
/// directory (the one holding this worktree's `index` and `HEAD`), while
/// `--git-common-dir` names the shared one (the main checkout's `.git`,
/// holding `objects`, `refs` and `config`). A primary checkout has one
/// path for both.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GitFacts {
    /// The per-worktree git directory, absolute. Inside the worktree for
    /// a primary checkout; under the shared `.git/worktrees/<name>` for
    /// a linked worktree. `None` when the workdir is not a repository.
    pub git_dir: Option<PathBuf>,
    /// The shared git directory, absolute — the main checkout's `.git`
    /// for a linked worktree. `None` when the workdir is not a repository.
    pub common_dir: Option<PathBuf>,
    /// `user.name` and `user.email` as the host resolves them, as the
    /// environment entries git reads them from.
    pub identity: Vec<(String, String)>,
}

/// Read the git facts from the host. Never errors: a workdir that is not
/// a repository simply carries none, and the box then has no git to
/// mask.
pub fn git_facts(workdir: &Path) -> GitFacts {
    git_facts_for(workdir, super::HandsBoundary::Namespace)
}

/// Read the host's Git facts using the repository trust of this boundary.
pub fn git_facts_for(workdir: &Path, boundary: super::HandsBoundary) -> GitFacts {
    let (git_dir, common_dir) = git_dirs_for(workdir, boundary);
    GitFacts {
        git_dir,
        common_dir,
        identity: git_identity_for(workdir, boundary),
    }
}

/// Whether `dir/.git` marks a local repository boundary that upward Git
/// discovery must not cross (#1570). Gitfiles, symlinks (including dangling
/// ones), unreadable directories, and non-empty directories (including a
/// repository whose `HEAD` is corrupt) all bound discovery. A completely empty
/// `.git/` directory does not, matching Git so a planted empty `sub/.git/`
/// inside a subdirectory of a repository cannot anchor `safe.directory` to the
/// subdirectory or blind the gate tree check (decision 0071 ruling 5).
fn dot_git_metadata(dir: &Path) -> Option<std::fs::Metadata> {
    std::fs::symlink_metadata(dir.join(".git")).ok()
}

pub fn has_local_git(dir: &Path) -> bool {
    let Some(meta) = dot_git_metadata(dir) else {
        return false;
    };
    !meta.is_dir() || is_non_empty_or_unreadable_dir(std::fs::read_dir(dir.join(".git")))
}

/// Whether a physical `.git` entry stands at `dir`, whatever its type or
/// whether Git can read it as a repository. The one definition both
/// [`has_local_git`] and the runtime's unpinnable-entry check read.
pub fn has_git_entry(dir: &Path) -> bool {
    dot_git_metadata(dir).is_some()
}

fn is_non_empty_or_unreadable_dir(read: std::io::Result<std::fs::ReadDir>) -> bool {
    match read {
        Ok(mut entries) => entries.next().is_some(),
        Err(_) => true,
    }
}

/// Resolve the exact worktree directory for Git's `-c safe.directory=<path>`
/// (#1570): the nearest ancestor holding a bounding `.git` entry (per
/// [`has_local_git`], or `worktree` itself when outside a repository), resolved
/// to a canonical absolute path. Never returns `*`, an empty path, a relative
/// path, a path containing a NUL byte, or a scope with a terminal literal `*`
/// (which Git treats as a subtree).
pub fn safe_directory_value(worktree: &Path) -> Option<PathBuf> {
    let absolute = std::fs::canonicalize(worktree)
        .or_else(|_| std::path::absolute(worktree))
        .ok()?;
    let resolved = absolute
        .ancestors()
        .find(|at| has_local_git(at))
        .unwrap_or(&absolute);
    // `fs::canonicalize` and `std::path::absolute` on Unix only succeed with a
    // non-empty `/`-rooted path (never empty, relative, or `*`); that invariant
    // is pinned by `safe_directory_value_is_always_absolute_and_never_wildcard`
    // (decision 0071 ruling 9).
    // Git interprets a terminal /* as subtree trust even when a directory
    // named * actually exists (decision 0162 ruling 4).
    if worktree.ends_with("*")
        || resolved.ends_with("*")
        || resolved.as_os_str().as_encoded_bytes().contains(&0)
    {
        return None;
    }
    Some(resolved.to_path_buf())
}

/// Format `safe.directory=<exact_worktree_path>` as an `OsString` suitable for
/// `git -c <arg>`. Never produces `safe.directory=*`.
pub(crate) fn safe_directory_arg(worktree: &Path) -> Option<OsString> {
    let exact = safe_directory_value(worktree)?;
    let mut arg = OsString::from("safe.directory=");
    arg.push(exact.as_os_str());
    Some(arg)
}

/// Pinned `-c` options applied to every scrubbed engine Git invocation so
/// repository-local or per-user configuration cannot alter bare-repo discovery,
/// ignore/attribute resolution, diff/numstat/patch shaping, quoting, colors, or
/// status listings (decision 0164).
///
/// Pinned keys:
/// - `safe.bareRepository=explicit`: refuse implicit bare-repository discovery
/// - `core.abbrev=auto`: prevent repo-local abbrev overrides from inflating patch headers
/// - `core.attributesFile=/dev/null`: block per-user or custom attributes files
/// - `core.bigFileThreshold=512m`: prevent repo-local thresholds from marking text diffs binary
/// - `core.excludesFile=/dev/null`: block per-user or custom excludes files
/// - `core.fsmonitor=false`: never invoke a repository-configured fsmonitor hook
/// - `core.hooksPath=/dev/null`: never invoke repository-configured hooks
/// - `core.quotePath=true`: deterministic path quoting (plumbing callers may override)
/// - `core.useBuiltinFSMonitor=false`: disable builtin fsmonitor daemon
/// - `core.useReplaceRefs=false`: never resolve git replace refs
/// - `color.ui=false`, `color.diff=false`, `color.status=false`: suppress ANSI colors
/// - `diff.algorithm=myers`: deterministic diff algorithm
/// - `diff.context=3`: deterministic unified hunk context lines
/// - `diff.default.binary=false`: prevent repo-local default diff driver from marking text diffs binary
/// - `diff.dstPrefix=b/`: deterministic destination path prefix
/// - `diff.ignoreSubmodules=none`: never hide submodule changes
/// - `diff.indentHeuristic=true`: deterministic hunk alignment
/// - `diff.interHunkContext=0`: never merge adjacent hunks
/// - `diff.mnemonicPrefix=false`: disable mnemonic diff prefixes
/// - `diff.noprefix=false`: keep `a/` and `b/` diff prefixes
/// - `diff.orderFile=/dev/null`: deterministic diff ordering without external order files
/// - `diff.relative=false`: keep diff paths relative to checkout root
/// - `diff.renames=false`: never pair renames or copies
/// - `diff.srcPrefix=a/`: deterministic source path prefix
/// - `diff.statGraphWidth=0`: default `--stat` graph width
/// - `diff.statNameWidth=0`: default `--stat` filename width
/// - `diff.submodule=short`: deterministic short submodule diff rendering
/// - `diff.suppressBlankEmpty=false`: keep leading space on blank context lines
/// - `status.relativePaths=false`: keep status paths relative to checkout root
/// - `status.renames=false`: never pair renames in status
/// - `status.showUntrackedFiles=normal`: deterministic default untracked listing
/// - `core.alternateRefsCommand=/bin/false`: never run an alternate-refs program
/// - `core.askPass=/bin/false`, `core.editor=/bin/false`,
///   `sequence.editor=/bin/false`, `core.sshCommand=/bin/false`: no helper,
///   editor, or ssh command can run
/// - `core.gitProxy=/bin/false`: never run a repository-configured git:// proxy
/// - `core.pager=cat`: never start a repository-configurable pager
/// - `credential.helper=` (empty): no credential helper can run
/// - `diff.external=` (empty): never run an external diff program
/// - `gpg.program=/bin/false`, `gpg.openpgp.program=/bin/false`,
///   `gpg.x509.program=/bin/false`, `gpg.ssh.program=/bin/false`: no signature
///   verification helper can run
/// - `log.showSignature=false`: never verify commit or tag signatures on log
/// - `protocol.allow=never`: belt-and-braces denial of transports whose
///   `protocol.<name>.allow` does not override it; repository config can set
///   `protocol.<name>.allow=always`, so the transport guarantee is the
///   environment pin `GIT_ALLOW_PROTOCOL=` (empty) beside `GIT_NO_LAZY_FETCH=1`
///   in [`scrubbed_git_command_with_env`], which outranks repository config
/// - `uploadpack.packObjectsHook=/bin/false`: never run an upload-pack hook
///
/// Every invocation also sets `GIT_NO_LAZY_FETCH=1` (a read never fetches a
/// missing promised object) and `GIT_ALLOW_PROTOCOL=` (empty: no protocol is
/// allowed, including per-protocol repository config and remote-helper
/// aliases). It clears the inherited environment and keeps only the host-global
/// config keys, so `GIT_EXTERNAL_DIFF`, `GIT_SSH`, `GIT_SSH_COMMAND`,
/// `GIT_ASKPASS`, `GIT_PROXY_COMMAND`, `GIT_DIR`, `GIT_CONFIG_COUNT` and the
/// other `GIT_*` variables are dropped; `SSH_ASKPASS` is not prefixed `GIT_`,
/// but the dropped `GIT_ASKPASS` and `core.askPass=/bin/false` keep Git from
/// selecting it (documented askpass precedence, `git help config`).
///
/// Measured on Git 2.53.0 with a marker program: `log.showSignature` +
/// `gpg.program` on a `gpgsig` commit, `diff.external` on `git diff`,
/// `credential.helper` on `git credential fill`, and `core.fsmonitor` on
/// `git status` each execute the marker without the pin and execute nothing
/// with it. A partial clone with `extensions.partialClone=o`,
/// `remote.o.promisor=true` and a missing promised commit ran `ext::sh -c
/// touch% <marker>` with `protocol.ext.allow=always` and, with
/// `remote.o.vcs=zz`, `protocol.zz.allow=always` and
/// `alias.remote-zz='!touch <marker>'`, on `log`, `show`, `cat-file -t` and
/// `cat-file --batch-check`; `protocol.allow=never` did not stop either.
/// With `GIT_ALLOW_PROTOCOL=` (empty) or `GIT_ALLOW_PROTOCOL=none` and
/// `protocol.allow=never`, neither wrote the marker on any of those reads;
/// `GIT_NO_LAZY_FETCH=1` likewise wrote nothing and failed the read with
/// `fatal: bad object` / `could not get object info`. Tests prove
/// `log.showSignature` with the `gpg.openpgp.program`/`gpg.program` pins
/// (`git/tests.rs` directly and `git_pin_fixture` driven through anchor,
/// keep_refs and ledger), `diff.external`, `credential.helper`, the lazy-fetch
/// `ext::` and remote-helper alias repositories (`git_lazy_fetch_fixture`
/// driven through anchor, keep_refs, ledger and backup collection),
/// `GIT_NO_LAZY_FETCH`/`GIT_ALLOW_PROTOCOL` directly, and `core.fsmonitor`
/// (`git/tests.rs`). `protocol.allow=never` alone is not sufficient and is
/// only test-proven to deny the `file` transport when no
/// `protocol.<name>.allow` overrides it. The remaining keys are pinned from
/// Git's documented configuration contract (`git help config`): they need a
/// tty (`core.pager`, `core.editor`, `sequence.editor`), a credential prompt
/// or ssh transport (`core.askPass`, `core.sshCommand`), the x509 or ssh
/// signature format selector (`gpg.x509.program`, `gpg.ssh.program`), a
/// server-side upload-pack process (`uploadpack.packObjectsHook`), an
/// alternate object store (`core.alternateRefsCommand`), or a git:// daemon
/// (`core.gitProxy`). `remote.<name>.uploadpack` and `fetch.*` have no
/// wildcard pin; they require a transport, which `GIT_ALLOW_PROTOCOL` and
/// `GIT_NO_LAZY_FETCH` deny. Promisor settings (`extensions.partialClone`,
/// `remote.<name>.promisor`) are proved by the lazy-fetch fixture.
const SCRUBBED_GIT_CONFIG_ARGS: [&str; 98] = [
    "-c",
    "safe.bareRepository=explicit",
    "-c",
    "core.abbrev=auto",
    "-c",
    "core.attributesFile=/dev/null",
    "-c",
    "core.bigFileThreshold=512m",
    "-c",
    "core.excludesFile=/dev/null",
    "-c",
    "core.fsmonitor=false",
    "-c",
    DISABLED_HOOKS,
    "-c",
    "core.quotePath=true",
    "-c",
    "core.useBuiltinFSMonitor=false",
    "-c",
    "core.useReplaceRefs=false",
    "-c",
    "color.ui=false",
    "-c",
    "color.diff=false",
    "-c",
    "color.status=false",
    "-c",
    "diff.algorithm=myers",
    "-c",
    "diff.context=3",
    "-c",
    "diff.default.binary=false",
    "-c",
    "diff.dstPrefix=b/",
    "-c",
    "diff.ignoreSubmodules=none",
    "-c",
    "diff.indentHeuristic=true",
    "-c",
    "diff.interHunkContext=0",
    "-c",
    "diff.mnemonicPrefix=false",
    "-c",
    "diff.noprefix=false",
    "-c",
    "diff.orderFile=/dev/null",
    "-c",
    "diff.relative=false",
    "-c",
    "diff.renames=false",
    "-c",
    "diff.srcPrefix=a/",
    "-c",
    "diff.statGraphWidth=0",
    "-c",
    "diff.statNameWidth=0",
    "-c",
    "diff.submodule=short",
    "-c",
    "diff.suppressBlankEmpty=false",
    "-c",
    "status.relativePaths=false",
    "-c",
    "status.renames=false",
    "-c",
    "status.showUntrackedFiles=normal",
    "-c",
    "core.alternateRefsCommand=/bin/false",
    "-c",
    "core.askPass=/bin/false",
    "-c",
    "core.editor=/bin/false",
    "-c",
    "core.gitProxy=/bin/false",
    "-c",
    "core.pager=cat",
    "-c",
    "core.sshCommand=/bin/false",
    "-c",
    "credential.helper=",
    "-c",
    "diff.external=",
    "-c",
    "gpg.openpgp.program=/bin/false",
    "-c",
    "gpg.program=/bin/false",
    "-c",
    "gpg.ssh.program=/bin/false",
    "-c",
    "gpg.x509.program=/bin/false",
    "-c",
    "log.showSignature=false",
    "-c",
    "protocol.allow=never",
    "-c",
    "sequence.editor=/bin/false",
    "-c",
    "uploadpack.packObjectsHook=/bin/false",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConfigScope {
    Isolated,
    HostGlobal,
}

pub(super) fn apply_safe_directory(cmd: &mut Command, worktree: &Path) {
    if let Some(arg) = safe_directory_arg(worktree) {
        cmd.arg("-c").arg(arg);
    }
}

/// Build a `git` command rooted at `worktree` with a strictly scoped
/// `-c safe.directory=<exact_worktree_path>` (never `*`) so internal git checks
/// under `boundary: container` succeed under an isolated `HOME` or container
/// UID mismatch (#1570). Callers outside container mode must use
/// [`git_command_for`] so `namespace` mode never bypasses git ownership checks.
pub(crate) fn scoped_git_command(worktree: &Path) -> Command {
    let mut cmd = base_git_command(worktree);
    apply_safe_directory(&mut cmd, worktree);
    cmd
}

/// Build the one shared engine Git invocation from resolved [`GitPins`],
/// under `trust`. Every engine read receives the pinned `--git-dir`,
/// `--work-tree` (when there is a work tree) and `GIT_COMMON_DIR`, so no
/// caller can run Git unpinned or follow a seat-written `commondir`
/// (decision 0164 ruling 4). Both modes scrub all inherited `GIT_*`
/// environment variables, disable system and global Git configuration, and
/// pin discovery, diff, status, and program-running configuration.
pub fn git_command_for(pins: &GitPins, trust: GitPinTrust) -> Command {
    let cwd = pins.cwd();
    let mut cmd = match trust {
        GitPinTrust::Namespace => base_git_command(cwd),
        GitPinTrust::Container => scoped_git_command(cwd),
        GitPinTrust::VerifySnapshot => {
            let mut cmd = base_git_command(cwd);
            apply_verify_safe_directories(&mut cmd, cwd);
            cmd
        }
    };
    pins.pin(&mut cmd);
    cmd
}

/// Add exact literal `safe.directory` entries for an opt-in verify snapshot
/// (#1571): the spelling it was given and its canonical path when distinct.
pub(super) fn apply_verify_safe_directories(cmd: &mut Command, worktree: &Path) {
    cmd.arg("-c").arg(safe_directory_literal_arg(worktree));
    if let Ok(canonical) = std::fs::canonicalize(worktree) {
        if canonical != worktree {
            cmd.arg("-c").arg(safe_directory_literal_arg(&canonical));
        }
    }
}

fn safe_directory_literal_arg(path: &Path) -> OsString {
    let mut arg = OsString::from("safe.directory=");
    arg.push(path.as_os_str());
    arg
}

fn base_git_command(worktree: &Path) -> Command {
    let mut cmd = scrubbed_git_command("git");
    cmd.current_dir(worktree);
    cmd
}

fn is_empty_dir(read: std::io::Result<std::fs::ReadDir>) -> bool {
    match read {
        Ok(mut entries) => entries.next().is_none(),
        Err(_) => false,
    }
}

fn is_usable_empty_git_home(path: &Path, uid: u32) -> bool {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    let mode = meta.mode() & 0o7777;
    if !meta.is_dir() || meta.uid() != uid || mode != 0o500 {
        return false;
    }
    is_empty_dir(std::fs::read_dir(path))
}

/// Create or reuse a non-writable, owner-only empty directory directly under
/// `root` (never `$TMPDIR`, which callers may point inside a worktree: #1091)
/// so isolated engine Git invocations never read host `HOME` or
/// `XDG_CONFIG_HOME` files and never leak per-process directories.
fn empty_git_home_in(root: &Path, uid: u32) -> PathBuf {
    let fixed = root.join(format!("brokkr-git-home-{uid}"));
    if std::fs::DirBuilder::new()
        .mode(0o500)
        .create(&fixed)
        .is_ok()
    {
        let _ = std::fs::set_permissions(&fixed, std::fs::Permissions::from_mode(0o500));
    }
    if is_usable_empty_git_home(&fixed, uid) {
        fixed
    } else {
        PathBuf::from("/dev/null")
    }
}

fn empty_git_home() -> &'static Path {
    static EMPTY_HOME: OnceLock<PathBuf> = OnceLock::new();
    EMPTY_HOME
        .get_or_init(|| empty_git_home_in(Path::new("/tmp"), rustix::process::geteuid().as_raw()))
}

fn keep_inherited_env(key: &OsStr, scope: ConfigScope) -> bool {
    match env::classify_env(key) {
        env::GitEnvVar::NotGit => true,
        env::GitEnvVar::Location(_) => scope == ConfigScope::HostGlobal,
        env::GitEnvVar::CommandScope(_)
        | env::GitEnvVar::Direction(_)
        | env::GitEnvVar::OtherGit => false,
    }
}

fn scrubbed_git_command_with_env(
    program: impl AsRef<OsStr>,
    inherited: impl IntoIterator<Item = (impl AsRef<OsStr>, impl AsRef<OsStr>)>,
    scope: ConfigScope,
) -> Command {
    let mut cmd = Command::new(program);
    cmd.env_clear();
    for (key, value) in inherited {
        if keep_inherited_env(key.as_ref(), scope) {
            cmd.env(key, value);
        }
    }
    if scope == ConfigScope::Isolated {
        let empty_home = empty_git_home();
        cmd.env("HOME", empty_home)
            .env("XDG_CONFIG_HOME", empty_home)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null");
    }
    pin_programs(cmd, Hooks::Disable)
}

const DISABLED_HOOKS: &str = "core.hooksPath=/dev/null";

enum Hooks {
    Disable,
    Observe,
}

fn pin_programs(mut cmd: Command, hooks: Hooks) -> Command {
    cmd.env("GIT_ATTR_NOSYSTEM", "1");
    // Environment variables outrank repository config: no engine read ever
    // lazily fetches a missing promised object, and no transport protocol is
    // allowed even when repository config sets `protocol.<name>.allow=always`
    // or a remote-helper alias. Measured on Git 2.53.0 (see
    // `SCRUBBED_GIT_CONFIG_ARGS`).
    cmd.env("GIT_NO_LAZY_FETCH", "1");
    cmd.env("GIT_ALLOW_PROTOCOL", "");
    for pair in SCRUBBED_GIT_CONFIG_ARGS.as_chunks::<2>().0 {
        if matches!(hooks, Hooks::Observe) && pair[1] == DISABLED_HOOKS {
            continue;
        }
        cmd.args(pair);
    }
    cmd
}

pub(super) fn scrubbed_git_command(program: &str) -> Command {
    scrubbed_git_command_with_env(program, std::env::vars_os(), ConfigScope::Isolated)
}

fn git_identity_command(workdir: &Path, boundary: super::HandsBoundary) -> Command {
    let mut cmd =
        scrubbed_git_command_with_env("git", std::env::vars_os(), ConfigScope::HostGlobal);
    cmd.current_dir(workdir);
    if boundary == super::HandsBoundary::Container {
        apply_safe_directory(&mut cmd, workdir);
    }
    cmd
}

/// The two Git directories Git names for `workdir` under `boundary`:
/// the shared observation for sealing and rechecking a box's reach (U8a2c).
/// Both are absent where Git names no repository.
pub(super) fn git_dirs_for(
    workdir: &Path,
    boundary: super::HandsBoundary,
) -> (Option<PathBuf>, Option<PathBuf>) {
    let discovery = |question: &str| {
        let mut cmd = match boundary {
            super::HandsBoundary::Container => scoped_git_command(workdir),
            super::HandsBoundary::Namespace => base_git_command(workdir),
        };
        let out = output(cmd.args(["rev-parse", "--path-format=absolute", question])).ok()?;
        out.status.success().then_some(out.stdout)
    };
    let Some((git, common)) = discovery("--git-dir").zip(discovery("--git-common-dir")) else {
        return (None, None);
    };
    parse_git_dirs(&git, &common)
}

/// Who the seat commits as in `workdir`, as the host resolves it (plain `git`
/// without `safe.directory` bypass for `namespace` mode).
pub(super) fn git_identity(workdir: &Path) -> Vec<(String, String)> {
    git_identity_for(workdir, super::HandsBoundary::Namespace)
}

/// [`git_identity`] scoped to `boundary`: adds `-c safe.directory=<exact_worktree>`
/// only under [`super::HandsBoundary::Container`].
pub(super) fn git_identity_for(
    workdir: &Path,
    boundary: super::HandsBoundary,
) -> Vec<(String, String)> {
    let git = |args: &[&str]| -> Option<String> {
        let out = output(git_identity_command(workdir, boundary).args(args)).ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
            .filter(|text| !text.is_empty())
    };
    let mut identity = Vec::new();
    for (env, key) in [("NAME", "user.name"), ("EMAIL", "user.email")] {
        if let Some(value) = git(&["config", key]) {
            identity.push((format!("GIT_AUTHOR_{env}"), value.clone()));
            identity.push((format!("GIT_COMMITTER_{env}"), value));
        }
    }
    identity
}

/// Why `git rev-parse --show-toplevel` did not name a worktree in a
/// checkout (#1091 ar18, L5).
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum ToplevelError {
    /// Git itself could not be invoked in the workdir.
    #[error("git rev-parse could not be run: {0}")]
    Invoke(std::io::ErrorKind),
    /// The successful answer did not name an absolute path.
    #[error("git rev-parse --show-toplevel returned a malformed absolute path")]
    MalformedPath,
    /// Git ran and answered with a non-zero status.
    #[error("git rev-parse answered {status}: {stderr}")]
    Answered {
        status: std::process::ExitStatus,
        stderr: String,
    },
    /// The repository pin was refused before Git could be asked.
    #[error(transparent)]
    Pin(#[from] GitPinError),
}

/// The Git worktree that contains `workdir`, as Git itself answers it
/// (#1091 ar7, B2): `git rev-parse --show-toplevel`, run in `workdir`, never
/// a walk for a `.git` entry, which a stray one in a subdirectory, or a
/// checkout whose metadata Git finds otherwise, would answer wrongly.
/// `None` only where Git answers nothing and no `.git` entry stands at
/// `workdir` or above it: no repository, so the workdir is its own
/// worktree, and where Git answers that it is in none, as inside Git's own
/// metadata (a `.git` directory, which a seat's reach may name): no
/// worktree holds it. Where one stands and Git cannot answer, its words are
/// the refusal; nothing is guessed.
pub(super) fn toplevel(workdir: &Path) -> Result<Option<PathBuf>, ToplevelError> {
    let pins = GitPins::resolve(workdir, GitPinTrust::Namespace)?;
    // `resolve` already asked Git for `--show-toplevel` and verified it
    // against the enclosing checkout boundary, so a resolved worktree needs
    // no second invocation.
    if let Some(toplevel) = pins.toplevel() {
        return Ok(Some(toplevel.to_path_buf()));
    }
    toplevel_with(workdir, |question| {
        git_command_for(&pins, GitPinTrust::Namespace)
            .args(["rev-parse", question])
            .output()
    })
}

/// [`toplevel`] with a substitutable Git invocation seam so both
/// [`ToplevelError`] variants are exercised without mutating `PATH`.
fn toplevel_with(
    workdir: &Path,
    mut ask: impl FnMut(&str) -> std::io::Result<std::process::Output>,
) -> Result<Option<PathBuf>, ToplevelError> {
    let inside = ask("--is-inside-work-tree");
    if inside.is_ok_and(|out| out.status.success() && out.stdout.starts_with(b"false")) {
        return Ok(None);
    }
    match ask("--show-toplevel") {
        Ok(out) if out.status.success() => parse_git_directory(&out.stdout)
            .map(Some)
            .ok_or(ToplevelError::MalformedPath),
        _ if !in_a_checkout(workdir) => Ok(None),
        Ok(out) => Err(ToplevelError::Answered {
            status: out.status,
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        }),
        Err(cause) => Err(ToplevelError::Invoke(cause.kind())),
    }
}

/// Whether a bounding `.git` entry stands at `dir` or above it.
fn in_a_checkout(dir: &Path) -> bool {
    dir.ancestors().any(has_local_git)
}

/// Read one absolute directory answer from `git rev-parse`. Git does not
/// offer NUL-delimited output for this query. Asking for one path at a time
/// leaves only the last newline as a delimiter.
pub fn parse_git_directory(stdout: &[u8]) -> Option<PathBuf> {
    let path = PathBuf::from(OsStr::from_bytes(stdout.strip_suffix(b"\n")?));
    path.is_absolute().then_some(path)
}

/// Interpret the two independent answers as a pair so a partial reading
/// supplies neither directory to the box.
pub(super) fn parse_git_dirs(git: &[u8], common: &[u8]) -> (Option<PathBuf>, Option<PathBuf>) {
    match (parse_git_directory(git), parse_git_directory(common)) {
        (Some(git), Some(common)) => (Some(git), Some(common)),
        _ => (None, None),
    }
}

fn config_record_key(record: &[u8]) -> &[u8] {
    match record.iter().position(|&b| b == b'\n') {
        Some(pos) => &record[..pos],
        None => record,
    }
}

fn is_git_bool_enabled(record: &[u8]) -> bool {
    let Some(pos) = record.iter().position(|&b| b == b'\n') else {
        return true;
    };
    let value = &record[pos + 1..];
    !(value.is_empty()
        || value.eq_ignore_ascii_case(b"false")
        || value.eq_ignore_ascii_case(b"no")
        || value.eq_ignore_ascii_case(b"off")
        || value == b"0")
}

/// Whether `git config --null --list` output (with or without `--show-scope`)
/// enables `extensions.worktreeConfig` or already loaded any `worktree`-scoped
/// entry (decision 0164 ruling 4).
///
/// Measured on Git 2.53.0: when `extensions.worktreeConfig` is absent or false
/// in repository config, Git ignores `.git/config.worktree` completely
/// (neither `git config --show-scope --list` nor `git status --porcelain`
/// reads it). When enabled (including as a bare key or with
/// `core.repositoryformatversion = 0`), `-c extensions.worktreeConfig=false`
/// does not stop Git from loading `config.worktree`, so engine reads refuse
/// whenever it is enabled.
pub fn worktree_config_enabled(config_null_list: &[u8], with_scope: bool) -> bool {
    let mut enabled = false;
    let fields: Vec<&[u8]> = config_null_list.split(|&b| b == 0).collect();
    if with_scope {
        for &[scope, record] in fields.as_chunks::<2>().0 {
            if scope == b"worktree" {
                return true;
            }
            if config_record_key(record) == b"extensions.worktreeconfig" {
                enabled = is_git_bool_enabled(record);
            }
        }
        return enabled;
    }
    for record in fields {
        if config_record_key(record) == b"extensions.worktreeconfig" {
            enabled = is_git_bool_enabled(record);
        }
    }
    enabled
}

/// Whether repository `config` enables `extensions.worktreeConfig`
/// (decision 0164 ruling 4). A missing file returns `Ok(false)`; an
/// unreadable or syntactically invalid config fails closed.
pub(super) fn config_file_enables_worktree_config(config: &Path) -> std::io::Result<bool> {
    if matches!(
        std::fs::symlink_metadata(config),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound
    ) {
        return Ok(false);
    }
    let out = output(scrubbed_git_command("git").args([
        OsStr::new("config"),
        OsStr::new("--file"),
        config.as_os_str(),
        OsStr::new("--includes"),
        OsStr::new("--null"),
        OsStr::new("--list"),
    ]))?;
    if !out.status.success() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "git config could not read '{}': {}",
                config.display(),
                String::from_utf8_lossy(&out.stderr).trim()
            ),
        ));
    }
    Ok(worktree_config_enabled(&out.stdout, false))
}

#[cfg(test)]
mod tests;
