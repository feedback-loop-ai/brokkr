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

use brokkr_hands::hands::{
    boundary_evidence_required, execute_in, git_facts, run_boxed, run_boxed_in, seal,
    skip_boundary_proof, Sealed, HANDS_BOX_ENV,
};

fn skip_if_boxed_without_sysfs() -> bool {
    if std::env::var_os(HANDS_BOX_ENV).is_some() {
        skip_boundary_proof(
            boundary_evidence_required(),
            "a seat's hands box hides /sys, so H7 refuses a live box build",
        );
        return true;
    }
    false
}
use brokkr_hands::hands::{GitFacts, HandsSpec, Keyed, Placement};

/// The run state `state` placed for a box over `work`: its root under a
/// HOME of the test's own beside it, `state`'s parent's `home`, outside the
/// worktree, so Git is never asked, and would answer "not ignored" (#1091
/// ar8, P1; ar14, W2), whatever the host's `TMPDIR`.
fn placed(state: &Path, work: &Path) -> Placement {
    let unasked = |_: &Path, _: &str| Ok::<bool, std::convert::Infallible>(false);
    Placement::of(&keyed(state), work, unasked).unwrap()
}

/// The root of the run state `state` under the HOME `state`'s parent's
/// `home`, made 0700 (#1091 ar14, W2).
fn keyed(state: &Path) -> Keyed {
    let home = state.parent().unwrap().canonicalize().unwrap().join("home");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::set_permissions(&home, std::fs::Permissions::from_mode(0o700)).unwrap();
    Keyed::of(&home, state)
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

/// A `git` that prints the requested absolute directory and exits with `status`.
fn git(status: u8) -> String {
    format!(
        "#!/bin/sh\n\
         for last do :; done\n\
         case \"$last\" in\n\
           --git-dir) printf '/stand-in/git-dir\\n' ;;\n\
           --git-common-dir) printf '/stand-in/common-dir\\n' ;;\n\
           *) exit 1 ;;\n\
         esac\n\
         exit {status}\n"
    )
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
/// in force (U8a2c). Its HOME, `home`, stands outside `dir`: a box whose
/// writable view holds HOME is refused before it spawns (#1091 ar14, W4).
fn sealed(dir: &Path, home: &Path) -> Sealed {
    seal(
        &HandsSpec::default(),
        home,
        dir,
        &git_facts(dir).unwrap(),
        None,
    )
}

/// A box killed by a signal has no exit code, and says so as `-1`, both
/// through the bounded `execute_in` and the pass-through `run_boxed_in`.
#[test]
fn a_box_killed_by_a_signal_reports_minus_one() {
    if skip_if_boxed_without_sysfs() {
        return;
    }
    let _env = EnvGuard::lock();
    let (dir, home) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let bwrap = stand_ins(dir.path(), 1).join("bwrap");
    let (spec, reach) = (HandsSpec::default(), sealed(dir.path(), home.path()));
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
    if skip_if_boxed_without_sysfs() {
        return;
    }
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    env.set("PATH", stand_ins(dir.path(), 1));
    let placement = placed(&state.path().join("state"), dir.path());
    let home = state.path().join("home");
    let (artifacts, reach) = (artifact_root(dir.path()), sealed(dir.path(), &home));
    let run = |text: &str| {
        run_boxed(
            &HandsSpec::default(),
            dir.path(),
            &placement,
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
/// (#415). The run state stands outside the worktree, so the worktree
/// refusal (#1091) is not what answers. It is a plain file: the placement,
/// which holds its parent and makes nothing, admits it, and the session
/// the box would run in refuses when it enters the run state as its
/// anchor (#1091 ar8, P1). The stand-in box is never reached, and the file
/// is left as it was.
#[test]
fn run_boxed_refuses_when_its_session_cannot_be_made() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    env.set("PATH", stand_ins(dir.path(), 1));
    // The run state's root stands; its seat scratch root is a plain file.
    let root = keyed(&outside.path().join("state"));
    root.anchor().unwrap();
    let file = root.path().join("scratch");
    std::fs::write(&file, "").unwrap();
    let unasked = |_: &Path, _: &str| Ok::<bool, std::convert::Infallible>(false);
    let placement = Placement::of(&root, dir.path(), unasked).unwrap();
    let home = outside.path().join("home");
    let (artifacts, reach) = (artifact_root(dir.path()), sealed(dir.path(), &home));
    let refused = run_boxed(
        &HandsSpec::default(),
        dir.path(),
        &placement,
        &artifacts,
        &reach,
        None,
        &command("0"),
    );
    assert_eq!(
        refused,
        Err("hands session: Not a directory (os error 20)".to_string())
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
    let facts = git_facts(dir.path()).unwrap();
    assert_eq!(
        (facts.git_dir, facts.common_dir),
        (
            Some(PathBuf::from("/stand-in/git-dir")),
            Some(PathBuf::from("/stand-in/common-dir"))
        ),
        "the stand-in is the git the facts are read from"
    );
    env.set("PATH", stand_ins(dir.path(), 1));
    assert_eq!(git_facts(dir.path()).unwrap(), GitFacts::default());
}
