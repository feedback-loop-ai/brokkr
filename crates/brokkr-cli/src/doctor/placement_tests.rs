//! #1091 ar4, A5; ar8, P1: doctor's dialect probe places its session as
//! serve's and exec's are, below the run state a launch from the worktree
//! writes and whatever the engine's TMPDIR, before anything is made, so its
//! box is refused, never built, where that run state would put a session
//! tree in the worktree's change set.

use super::*;

/// The probe over an adopter's Git worktree (decision 0083) whose run
/// state `.brokkr/state` Git does not ignore refuses in the placement's own
/// words, as a box that could not be built, and nothing is made there. The
/// engine's TMPDIR is the process's, outside the worktree, so it is the run
/// state that refuses, never the TMPDIR. The probe never reaches a
/// bubblewrap.
#[test]
fn the_probes_session_is_placed_or_the_probe_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    let work = dir.join("work");
    std::fs::create_dir_all(work.join(".brokkr")).unwrap();
    let mut init = Command::new("git");
    let init = init.args(["init", "-q"]).current_dir(&work).status();
    assert!(init.unwrap().success());
    let probed = probe_in_box(&HandsSpec::default(), &work, "sh");
    let root = work.join(".brokkr/state/hands");
    let refused = format!(
        "the box could not be built: hands session root '{}' resolves inside the worktree \
         '{}' beneath no path Git ignores there, where a seat's change could include a session \
         tree; keep the engine's run state outside the worktree or beneath an ignored path",
        root.display(),
        work.display()
    );
    assert_eq!(probed, Err(refused));
    assert!(!work.join(".brokkr/state").exists(), "nothing is made");
}
