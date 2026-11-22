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

/// #1091 ar10, M1: doctor's probe box masks its run state's seat scratch
/// roots, in a library's layout (`.forge`) and an adopter's
/// (`.brokkr/state`), as exec's and serve's boxes do. A tree stands in each
/// root, as a live unboxed seat's and a live session's would, and the probe,
/// a script in the worktree the box runs in, counts every entry it can see
/// below either root: none, though the probe's own session stands there
/// too. Removal control: hand the box the session's own `artifacts` and
/// take the masks from the artifact root's parent again, and the probe
/// sees the trees and its own session.
#[cfg(target_os = "linux")]
#[test]
fn the_probes_box_masks_its_run_states_seat_scratch_roots_in_both_layouts() {
    use std::os::unix::fs::PermissionsExt;
    for (folder, layout) in [(false, ".forge"), (true, ".brokkr/state")] {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().canonicalize().unwrap().join("work");
        let made = if folder {
            work.join(".brokkr")
        } else {
            work.clone()
        };
        std::fs::create_dir_all(made).unwrap();
        let state = work.join(layout);
        for root in ["hands", "scratch"] {
            std::fs::create_dir_all(state.join(root).join("tree")).unwrap();
            let owner_only = std::fs::Permissions::from_mode(0o700);
            std::fs::set_permissions(state.join(root), owner_only).unwrap();
        }
        let (s, probe) = (state.display(), work.join("probe"));
        let script = format!("#!/bin/sh\nfind '{s}/hands' '{s}/scratch' -mindepth 1 | wc -l\n");
        std::fs::write(&probe, script).unwrap();
        std::fs::set_permissions(&probe, std::fs::Permissions::from_mode(0o755)).unwrap();
        // A box is built here, or the proof is skipped as every boundary
        // proof is (decision 0054 ruling 9): the probe's own answer.
        if probe_in_box(&HandsSpec::default(), &work, "sh").is_err() {
            return brokkr_protocol::hands::skip_boundary_proof(
                brokkr_protocol::hands::boundary_evidence_required(),
                "no box can be built here",
            );
        }
        let seen = probe_in_box(&HandsSpec::default(), &work, "./probe");
        assert_eq!(seen, Ok(Some("0".to_string())), "{layout}");
    }
}
