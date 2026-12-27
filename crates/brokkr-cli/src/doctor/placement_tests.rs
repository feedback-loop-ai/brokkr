//! #1091 ar4, A5; ar8, P1: doctor's dialect probe places its session as
//! serve's and exec's are, below the run state a launch from the worktree
//! writes and whatever the engine's TMPDIR, before anything is made, so its
//! box is refused, never built, where that run state would put a session
//! tree in the worktree's change set.

use std::process::Command;

use super::*;

/// The probe over an adopter's Git worktree (decision 0083) whose run
/// state `.brokkr/state` Git does not ignore places its session under that
/// run state's root under the person's protected per-user root, never in
/// the worktree (#1091 ar14, W2): no `hands` or `scratch` is made in
/// `.brokkr/state`, and the root's session root stands. A HOME that names
/// nothing the walk can reach refuses the probe in the walk's own words, as
/// a box that could not be built.
#[test]
fn the_probes_session_is_placed_or_the_probe_refuses() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path().canonicalize().unwrap();
    let work = dir.join("work");
    std::fs::create_dir_all(work.join(".brokkr")).unwrap();
    let mut init = Command::new("git");
    let init = init.args(["init", "-q"]).current_dir(&work).status();
    assert!(init.unwrap().success());
    crate::hands::HOME.set(dir.join("absent"));
    let refused = probe_in_box(&HandsSpec::default(), &work, "sh");
    let absent = brokkr_hands::protected::Unprotected::Absent(dir.join("absent"));
    let words = format!("the box could not be built: hands run state root: {absent}");
    assert_eq!(refused, Err(words));
    std::fs::create_dir(dir.join("home")).unwrap();
    crate::hands::HOME.set(dir.join("home"));
    // A box is built here or not; the placement stands before either.
    let _probed = probe_in_box(&HandsSpec::default(), &work, "sh");
    let state = work.join(".brokkr/state");
    let keyed = brokkr_hands::hands::Keyed::of(&dir.join("home"), &state);
    assert!(
        keyed.path().join("hands").is_dir(),
        "the session root stands"
    );
    for legacy in ["hands", "scratch"] {
        assert!(!state.join(legacy).exists(), "no {legacy} in the worktree");
    }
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
        let home = dir.path().canonicalize().unwrap().join("home");
        std::fs::create_dir(&home).unwrap();
        crate::hands::HOME.set(home);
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
            return brokkr_hands::hands::skip_boundary_proof(
                brokkr_hands::hands::boundary_evidence_required(),
                "no box can be built here",
            );
        }
        let seen = probe_in_box(&HandsSpec::default(), &work, "./probe");
        assert_eq!(seen, Ok(Some("0".to_string())), "{layout}");
    }
}

/// When `execute` returns an error inside `probe_in_box` (here an authored
/// bind that covers `/tmp`, refused before spawning bwrap), doctor wraps it
/// with `unbuilt`. macOS has no bubblewrap, and `execute` refuses for want
/// of it before any bind is judged: that refusal is wrapped there.
#[test]
fn probe_in_box_wraps_execute_refusal_as_unbuilt() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let work = root.join("work");
    let home = root.join("home");
    std::fs::create_dir_all(work.join(".brokkr")).unwrap();
    std::fs::create_dir(&home).unwrap();
    crate::hands::HOME.set(home);
    let spec = HandsSpec::parse(&serde_json::json!({
        "kind": "workspace",
        "binds": [{"path": "/tmp", "mode": "ro"}]
    }))
    .unwrap();
    let err = probe_in_box(&spec, &work, "sh").unwrap_err();
    let refused = if cfg!(target_os = "macos") {
        "hands need bubblewrap: no `bwrap` on PATH, and the boundary is never simulated"
    } else {
        "hands namespace: hands.binds entry '/tmp' covers the call's private /tmp"
    };
    assert_eq!(err, format!("the box could not be built: {refused}"));
}

#[test]
fn probe_in_box_wraps_git_facts_refusal_as_unbuilt() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().canonicalize().unwrap().join("home");
    let work = dir.path().canonicalize().unwrap().join("broken-git");
    std::fs::create_dir(&home).unwrap();
    std::fs::create_dir_all(work.join(".git")).unwrap();
    std::fs::write(work.join(".git/commondir"), "../elsewhere\n").unwrap();
    crate::hands::HOME.set(home);
    let err = probe_in_box(&HandsSpec::default(), &work, "sh").unwrap_err();
    assert!(
        err.starts_with("the box could not be built:"),
        "expected unbuilt prefix, got: {err}"
    );
}
