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

mod answers;
mod ask;
mod bounded;
mod checkout;
mod config_record;
#[cfg(any(test, feature = "test-support"))]
pub mod corpus;
mod direction;
mod env;
mod filter;
mod index;
#[cfg(any(test, feature = "test-support"))]
pub(super) mod launch;
mod pins;
mod refusal;
pub(in crate::hands) mod route;
pub(in crate::hands) use answers::unquote as answers_unquote;
pub use answers::{AnswerShape, ConfigListing, IndexStage};
#[cfg(test)]
pub(crate) use ask::test_probe;
pub(in crate::hands) use ask::{config_file_enables_worktree_config, Listing};
pub use ask::{
    guard_listing, DataQuestion, EngineQuestion, ExitStatusKind, Question, RouteQuestion,
    Unanswered,
};
pub use bounded::{bounded_output, bounded_output_with_input, bounded_output_within};
#[cfg(any(test, feature = "test-support"))]
pub use bounded::{counting_question_deadlines, with_question_deadline};
pub use checkout::{expected_checkout, CheckoutDiscovery};
pub use env::GitEnvironment;
pub use filter::{classify_content_filters, ContentFilterCheck};
pub use pins::{expected_git_dirs, refuse_primary_commondir, GitPinTrust, GitPins};
pub use refusal::{
    ArmRefusal, ArmRefusalKind, Decision0164Kind, EntryCause, GitPinError, RefusalKind, RouteOrigin,
};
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

/// Read the git facts from the host. A workdir that is not a repository
/// carries none, and the box then has no git to mask. A Git that gave no
/// answer refuses: it says nothing about whether one stands there.
pub fn git_facts(workdir: &Path) -> Result<GitFacts, GitPinError> {
    git_facts_for(workdir, super::HandsBoundary::Namespace)
}

/// Read the host's Git facts using the repository trust of this boundary.
pub fn git_facts_for(
    workdir: &Path,
    boundary: super::HandsBoundary,
) -> Result<GitFacts, GitPinError> {
    let (git_dir, common_dir) = git_dirs_for(workdir, boundary)?;
    Ok(GitFacts {
        git_dir,
        common_dir,
        identity: git_identity_for(workdir, boundary)?,
    })
}

/// What the Git `command` answers of `repository` on a success, or nothing
/// where it exits otherwise. A Git that gave no answer refuses with its
/// cause, except one that never started where no `.git` entry stands: no
/// repository is there for it to have read.
pub fn git_answer(
    repository: &Path,
    command: &mut Command,
) -> Result<Option<Vec<u8>>, GitPinError> {
    match bounded_output(command) {
        Ok(out) => Ok(out.status.success().then_some(out.stdout)),
        Err(Unanswered::NotStarted(_)) if !in_a_checkout(repository) => Ok(None),
        Err(cause) => Err(GitPinError::unanswered(repository, cause)),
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
    pinned_command(scrubbed_git_command(pins.program()), pins, trust)
}

fn pinned_command(mut cmd: Command, pins: &GitPins, trust: GitPinTrust) -> Command {
    apply_trust(&mut cmd, pins.cwd(), trust);
    pins.pin(&mut cmd);
    cmd
}

fn apply_trust(cmd: &mut Command, cwd: &Path, trust: GitPinTrust) {
    cmd.current_dir(cwd);
    match trust {
        GitPinTrust::Namespace => {}
        GitPinTrust::Container => apply_safe_directory(cmd, cwd),
        GitPinTrust::VerifySnapshot => apply_verify_safe_directories(cmd, cwd),
    }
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

pub(super) fn scrubbed_git_command(program: impl AsRef<OsStr>) -> Command {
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
/// Both are absent where Git names no repository. The second is asked only
/// once the first is answered, so a stalled repository is waited on once.
pub(super) fn git_dirs_for(
    workdir: &Path,
    boundary: super::HandsBoundary,
) -> Result<(Option<PathBuf>, Option<PathBuf>), GitPinError> {
    pins::refuse_irregular_alternates_at(workdir)?;
    git_dirs_with(|question| {
        let mut cmd = match boundary {
            super::HandsBoundary::Container => scoped_git_command(workdir),
            super::HandsBoundary::Namespace => base_git_command(workdir),
        };
        cmd.args(["rev-parse", "--path-format=absolute", question]);
        git_answer(workdir, &mut cmd)
    })
}

fn git_dirs_with(
    mut discovery: impl FnMut(&str) -> Result<Option<Vec<u8>>, GitPinError>,
) -> Result<(Option<PathBuf>, Option<PathBuf>), GitPinError> {
    let Some(git) = discovery("--git-dir")? else {
        return Ok((None, None));
    };
    let Some(common) = discovery("--git-common-dir")? else {
        return Ok((None, None));
    };
    Ok(parse_git_dirs(&git, &common))
}

/// Who the seat commits as in `workdir`, as the host resolves it (plain `git`
/// without `safe.directory` bypass for `namespace` mode).
pub(super) fn git_identity(workdir: &Path) -> Result<Vec<(String, String)>, GitPinError> {
    git_identity_for(workdir, super::HandsBoundary::Namespace)
}

/// [`git_identity`] scoped to `boundary`: adds `-c safe.directory=<exact_worktree>`
/// only under [`super::HandsBoundary::Container`].
pub(super) fn git_identity_for(
    workdir: &Path,
    boundary: super::HandsBoundary,
) -> Result<Vec<(String, String)>, GitPinError> {
    let mut identity = Vec::new();
    for (env, key) in [("NAME", "user.name"), ("EMAIL", "user.email")] {
        let mut cmd = git_identity_command(workdir, boundary);
        let answer = git_answer(workdir, cmd.args(["config", key]))?.unwrap_or_default();
        let value = String::from_utf8_lossy(&answer).trim().to_string();
        if !value.is_empty() {
            identity.push((format!("GIT_AUTHOR_{env}"), value.clone()));
            identity.push((format!("GIT_COMMITTER_{env}"), value));
        }
    }
    Ok(identity)
}

/// Why `git rev-parse --show-toplevel` did not name a worktree in a
/// checkout (#1091 ar18, L5).
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum ToplevelError {
    /// Git gave no answer in the workdir.
    #[error("git rev-parse gave no answer: {0}")]
    Unanswered(Unanswered),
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
        bounded_output(git_command_for(&pins, GitPinTrust::Namespace).args(["rev-parse", question]))
    })
}

/// [`toplevel`] with a substitutable Git invocation seam so every
/// [`ToplevelError`] variant is exercised without mutating `PATH`. A
/// question that went unanswered in a checkout refuses, and the next one is
/// not asked.
fn toplevel_with(
    workdir: &Path,
    mut ask: impl FnMut(&str) -> Result<std::process::Output, Unanswered>,
) -> Result<Option<PathBuf>, ToplevelError> {
    let mut answer = |question| match ask(question) {
        Err(Unanswered::NotStarted(_)) if !in_a_checkout(workdir) => Ok(None),
        answer => answer.map(Some).map_err(ToplevelError::Unanswered),
    };
    let Some(inside) = answer("--is-inside-work-tree")? else {
        return Ok(None);
    };
    if inside.status.success() && inside.stdout.starts_with(b"false") {
        return Ok(None);
    }
    match answer("--show-toplevel")? {
        Some(out) if out.status.success() => parse_git_directory(&out.stdout)
            .map(Some)
            .ok_or(ToplevelError::MalformedPath),
        Some(out) if in_a_checkout(workdir) => Err(ToplevelError::Answered {
            status: out.status,
            stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
        }),
        _ => Ok(None),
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

#[cfg(test)]
mod tests;

#[cfg(test)]
mod coverage_c_tests {
    use super::*;

    #[test]
    fn git_dirs_with_returns_none_when_common_dir_question_returns_none() {
        let result = git_dirs_with(|question| match question {
            "--git-dir" => Ok(Some(b"/tmp/repo/.git\n".to_vec())),
            "--git-common-dir" => Ok(None),
            other => panic!("unexpected question {other}"),
        });
        assert_eq!(result, Ok((None, None)));
    }
}
