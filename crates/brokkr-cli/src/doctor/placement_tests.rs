//! #1091 ar4, A5: doctor's dialect probe places its session as serve's
//! and exec's are, before anything is made, so its box is refused, never
//! built, where the engine's temporary directory would put a session tree
//! in the worktree's change set.

use super::*;

/// The probe over a Git worktree whose engine TMPDIR is an unignored
/// directory inside it refuses in the placement's own words, as a box that
/// could not be built, and nothing is made there. The probe never reaches
/// a bubblewrap.
#[test]
fn the_probes_session_is_placed_or_the_probe_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().canonicalize().unwrap().join("work");
    std::fs::create_dir(&work).unwrap();
    let mut init = Command::new("git");
    let init = init.args(["init", "-q"]).current_dir(&work).status();
    assert!(init.unwrap().success());
    let tmp = work.join("brokkr-1091-unignored-temp");
    let probed = {
        let mut env = crate::tests::env_guard::EnvGuard::lock();
        env.set("TMPDIR", &tmp);
        probe_in_box(&HandsSpec::default(), &work, "sh")
    };
    let refused = format!(
        "the box could not be built: hands temporary directory '{}' resolves inside the worktree \
         '{}' beneath no path Git ignores there, where a seat's change could include a session \
         tree; give the engine a TMPDIR outside the worktree or beneath an ignored path",
        tmp.display(),
        work.display()
    );
    assert_eq!(probed, Err(refused));
    assert!(!tmp.exists(), "nothing is made");
}
