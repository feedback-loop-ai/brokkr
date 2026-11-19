//! The box's exit code and the host's git facts, read through stand-ins
//! for `bwrap` and `git` on a private PATH (#419). A real bubblewrap
//! cannot be told to die by a signal on cue, and a real git never prints
//! its directories and then fails; the stand-ins do both, so these tests
//! run on every host, namespaces or not. Before #419 only brokkr-cli's
//! `hands` suite held `run_boxed`'s code, and no suite held a signalled
//! box's `-1` or a failed `git rev-parse`.
//!
//! Every test here holds the environment guard for its whole body, which
//! also serialises them: no test forks while another is writing a
//! stand-in, so no stand-in is exec'd while a write handle is open on it.

#[path = "../../../tests/support/env_guard.rs"]
mod env_guard;

use brokkr_protocol::hands::{execute_in, git_facts, run_boxed, run_boxed_in, seal, Sealed};
use brokkr_protocol::hands::{GitFacts, HandsSpec, Placement};

/// The engine's temporary directory placed for a box over `work`, which
/// it stands outside: Git is never asked, and would answer "not ignored".
fn placed(work: &Path) -> Placement {
    let unasked = |_: &Path, _: &str| Ok::<bool, std::convert::Infallible>(false);
    Placement::of(&std::env::temp_dir(), work, work, unasked).unwrap()
}
use env_guard::EnvGuard;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// A `bwrap` whose box exits with the code its command names, or dies by
/// SIGKILL when the command is `signal`. The command is the last argument.
const BWRAP: &str = "#!/bin/sh\n\
for last do :; done\n\
case \"$last\" in\n\
  signal) kill -KILL $$ ;;\n\
  *) exit \"$last\" ;;\n\
esac\n";

/// A `git` that prints two absolute directories, as `rev-parse` does, and
/// then exits with `status`.
fn git(status: u8) -> String {
    format!("#!/bin/sh\nprintf '/stand-in/git-dir\\n/stand-in/common-dir\\n'\nexit {status}\n")
}

/// A directory holding the two stand-ins, for a PATH of its own.
fn stand_ins(root: &Path, git_status: u8) -> PathBuf {
    let dir = root.join(format!("bin-{git_status}"));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, text) in [("bwrap", BWRAP.to_string()), ("git", git(git_status))] {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    dir
}

fn command(text: &str) -> Vec<String> {
    vec![text.to_string()]
}

/// The engine's artifact root as it makes one under `dir` (U8a).
fn artifact_root(dir: &Path) -> PathBuf {
    let artifacts = dir.join("artifacts");
    std::fs::create_dir_all(&artifacts).unwrap();
    artifacts
}

/// The reach a default box in `dir` is sealed, Git asked through the PATH
/// in force (U8a2c).
fn sealed(dir: &Path) -> Sealed {
    seal(
        &HandsSpec::default(),
        &dir.join("home"),
        dir,
        &git_facts(dir),
        None,
    )
}

/// A box killed by a signal has no exit code, and says so as `-1`, both
/// through the bounded `execute_in` and the pass-through `run_boxed_in`.
#[test]
fn a_box_killed_by_a_signal_reports_minus_one() {
    let _env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let bwrap = stand_ins(dir.path(), 1).join("bwrap");
    let (spec, reach) = (HandsSpec::default(), sealed(dir.path()));
    let session = dir.path().join("session");
    let artifacts = artifact_root(dir.path());
    let executed = execute_in(
        &bwrap,
        &spec,
        dir.path(),
        &artifacts,
        &reach,
        &dir.path().join("scratch"),
        &session,
        &[],
        "signal",
        Duration::from_secs(60),
    )
    .unwrap();
    assert_eq!((executed.exit_code, executed.timed_out), (-1, false));
    let run = |text: &str| {
        run_boxed_in(
            &bwrap,
            &spec,
            dir.path(),
            &artifacts,
            &reach,
            &session,
            &[],
            None,
            &command(text),
        )
    };
    assert_eq!(run("signal"), Ok(-1));
    assert_eq!(run("0"), Ok(0));
    assert_eq!(run("3"), Ok(3));
}

/// `run_boxed` finds bwrap on PATH and returns the box's own code.
#[test]
fn run_boxed_returns_the_exit_code_of_the_box() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    env.set("PATH", stand_ins(dir.path(), 1));
    let (artifacts, reach) = (artifact_root(dir.path()), sealed(dir.path()));
    let run = |text: &str| {
        run_boxed(
            &HandsSpec::default(),
            dir.path(),
            &placed(dir.path()),
            &artifacts,
            &reach,
            None,
            &command(text),
        )
    };
    assert_eq!(run("0"), Ok(0));
    assert_eq!(run("3"), Ok(3));
    assert_eq!(run("signal"), Ok(-1));
}

/// A session tree that cannot be made refuses the box before it spawns
/// (#415). The engine's `TMPDIR` stands outside the worktree, so the
/// worktree refusal (#1091) is not what answers. It is a plain file, so
/// the placement, which holds the directory it resolved open, refuses it
/// in its own words before any session entry is made (#1091 ar4).
#[test]
fn run_boxed_refuses_when_its_session_cannot_be_made() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    env.set("PATH", stand_ins(dir.path(), 1));
    let file = outside.path().join("not-a-directory");
    std::fs::write(&file, "").unwrap();
    env.set("TMPDIR", &file);
    let unasked = |_: &Path, _: &str| Ok::<bool, std::convert::Infallible>(false);
    let refused = Placement::of(&file, dir.path(), dir.path(), unasked).unwrap_err();
    assert_eq!(
        refused.to_string(),
        format!(
            "hands temporary directory '{}' cannot be resolved: Not a directory (os error 20)",
            file.display()
        )
    );
    assert!(std::fs::metadata(&file).unwrap().is_file(), "nothing made");
}

/// A `git rev-parse` that fails names no directory, whatever it printed
/// before failing; the same output from a `git` that succeeds does.
#[test]
fn a_failed_rev_parse_names_no_git_directory() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    env.set("PATH", stand_ins(dir.path(), 0));
    let facts = git_facts(dir.path());
    assert_eq!(
        (facts.git_dir, facts.common_dir),
        (
            Some(PathBuf::from("/stand-in/git-dir")),
            Some(PathBuf::from("/stand-in/common-dir"))
        ),
        "the stand-in is the git the facts are read from"
    );
    env.set("PATH", stand_ins(dir.path(), 1));
    assert_eq!(git_facts(dir.path()), GitFacts::default());
}
