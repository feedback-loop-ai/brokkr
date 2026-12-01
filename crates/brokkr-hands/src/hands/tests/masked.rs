//! #1091 ar8, P1: every seat scratch tree stands below the run state, in
//! its session and seat scratch roots, and every workspace box masks each
//! root a writable mount shows, so no boxed seat creates, renames or
//! removes anything there; P2: below that chain, no other uid and no boxed
//! seat can change an entry between the last look and use.

use std::os::fd::AsFd;
use std::os::unix::fs::MetadataExt;

use super::*;
use crate::hands::sealed::{BindRefused, Unkept, Unmasked};
use crate::hands::session::SESSIONS;
use crate::hands::tests::homed;

/// A worktree under a fresh root, a Git repository, holding its run state
/// at `state` (relative), its artifact root and its two seat scratch roots
/// standing at 0700 as a placed session leaves them: the box's argv, built
/// over it, and the run state.
fn masked_box(
    state: &str,
    spec: &HandsSpec,
) -> (tempfile::TempDir, PathBuf, std::io::Result<Vec<String>>) {
    let (dir, root, work) = fixture();
    git(&work, &["init", "-q"]);
    let state = work.join(state);
    for made in [SESSIONS, SEAT_SCRATCH, "artifacts"] {
        std::fs::create_dir_all(state.join(made)).unwrap();
    }
    for made in [SESSIONS, SEAT_SCRATCH] {
        let perms = std::fs::Permissions::from_mode(0o700);
        std::fs::set_permissions(state.join(made), perms).unwrap();
    }
    let reach = sealed(spec, &work, &root.join("home"));
    let argv = boxed_from(spec, &work, &state.join("artifacts"), &reach, &root);
    (dir, state, argv)
}

/// Where `argv` masks `target`: the index of the target its `--perms 0700
/// --tmpfs` names.
fn masked_at(argv: &[String], target: &Path) -> Option<usize> {
    let target = target.to_str().unwrap();
    (argv.windows(4))
        .position(|words| words == ["--perms", "0700", "--tmpfs", target])
        .map(|at| at + 3)
}

/// Every mount in `argv` after `from` whose destination is `target` or
/// holds it: a mount there would cover the mask.
fn covering_after(argv: &[String], from: usize, target: &Path) -> Vec<String> {
    let mut covering = Vec::new();
    for (at, word) in argv.iter().enumerate().skip(from + 1) {
        let flag = argv[at - 1].as_str();
        let destination = matches!(flag, "--tmpfs" | "--dir")
            || (at >= 2
                && matches!(
                    argv[at - 2].as_str(),
                    "--bind"
                        | "--ro-bind"
                        | "--bind-try"
                        | "--ro-bind-try"
                        | "--bind-fd"
                        | "--ro-bind-fd"
                ));
        if destination && target.starts_with(word) {
            covering.push(word.clone());
        }
    }
    covering
}

/// A library's worktree, its run state `.forge` in it, and an adopter's,
/// its `.brokkr/state`: in each the box masks both seat scratch roots with
/// an empty 0700 tmpfs, once the worktree and every pin of the chain to the
/// artifact root are mounted, and nothing mounted after either covers it.
/// Removal control: drop `Masked::mask`'s loop in `mount_binds`, and both
/// layouts' roots go unmasked.
#[test]
fn both_layouts_run_state_seat_scratch_roots_are_masked_after_every_writable_mount() {
    for state in [".forge", ".brokkr/state"] {
        let (_dir, state, argv) = masked_box(state, &HandsSpec::default());
        let argv = argv.unwrap();
        let work = state.ancestors().find(|at| at.ends_with("work")).unwrap();
        let worktree = (argv.windows(3))
            .position(|words| {
                ["--bind", "--bind-fd"].contains(&words[0].as_str()) && Path::new(&words[2]) == work
            })
            .expect("the worktree is bound read-write");
        for root in [SESSIONS, SEAT_SCRATCH].map(|root| state.join(root)) {
            let at = masked_at(&argv, &root).unwrap_or_else(|| panic!("{root:?}: {argv:?}"));
            assert!(at > worktree, "{root:?} is masked after the worktree");
            let covering = covering_after(&argv, at, &root);
            assert_eq!(covering, Vec::<String>::new(), "{argv:?}");
        }
    }
}

/// A writable bind that is a seat scratch root, lies in one, or resolves
/// into one through a link refuses, typed, before anything is mounted; the
/// same bind read-only mounts, and is masked over like the rest of the
/// root. Removal control: drop `Masked::outside`, and the writable binds
/// mount.
#[test]
fn a_writable_bind_in_a_run_states_seat_scratch_root_refuses_by_type() {
    let (dir, root, work) = fixture();
    let state = work.join(".forge");
    for made in ["hands/s/call", "scratch", "artifacts"] {
        std::fs::create_dir_all(state.join(made)).unwrap();
    }
    let linked = root.join("linked");
    std::os::unix::fs::symlink(state.join("hands/s"), &linked).unwrap();
    let canonical = |root: &str| state.join(root).canonicalize().unwrap();
    for (bind, at) in [
        (state.join("hands"), canonical("hands")),
        (state.join("hands/s/call"), canonical("hands")),
        (state.join("scratch"), canonical("scratch")),
        (linked.clone(), canonical("hands")),
    ] {
        let spec = tmpdir::one_bind(bind.to_str().unwrap(), BindMode::Rw);
        let reach = sealed(&spec, &work, &root.join("home"));
        let refused =
            boxed_from(&spec, &work, &state.join("artifacts"), &reach, &root).unwrap_err();
        let refused = refused
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<BindRefused>());
        let masked = BindRefused::Masked {
            bind: bind.display().to_string(),
            root: at,
        };
        assert_eq!(refused, Some(&masked), "{}", bind.display());
    }
    let spec = tmpdir::one_bind(state.join("hands/s").to_str().unwrap(), BindMode::Ro);
    let reach = sealed(&spec, &work, &root.join("home"));
    let argv = boxed_from(&spec, &work, &state.join("artifacts"), &reach, &root).unwrap();
    assert!(
        masked_at(&argv, &state.join(SESSIONS)).is_some(),
        "{argv:?}"
    );
    let refused = BindRefused::Masked {
        bind: "b".to_string(),
        root: dir.path().join("r"),
    };
    assert_eq!(
        refused.to_string(),
        format!(
            "hands.binds entry 'b' lies in the run state's seat scratch root '{}', which no box \
             may write",
            dir.path().join("r").display()
        )
    );
}

/// An artifact root that is not a run state's `artifacts` anchors no
/// session and refuses the box, typed, in its own words; the engine's
/// spelling names its parent.
#[test]
fn an_artifact_root_that_is_no_run_states_refuses_the_box() {
    let (_dir, root, work) = fixture();
    let elsewhere = root.join("evidence");
    std::fs::create_dir(&elsewhere).unwrap();
    let spec = HandsSpec::default();
    let reach = sealed(&spec, &work, &root.join("home"));
    let refused = boxed_from(&spec, &work, &elsewhere, &reach, &root).unwrap_err();
    let refused = refused
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<Misplaced>());
    let unanchored = Misplaced::Unanchored {
        artifacts: elsewhere.clone(),
    };
    assert_eq!(refused, Some(&unanchored));
    assert_eq!(
        unanchored.to_string(),
        format!(
            "hands artifact root '{}' is not the 'artifacts' directory of a run state, so no run \
             state anchors the box's session tree",
            elsewhere.display()
        )
    );
    assert_eq!(
        run_state(&root.join("state/artifacts")),
        Ok(root.join("state").as_path())
    );
    let relative = Path::new("state/artifacts");
    let refused = Err(Misplaced::Unanchored {
        artifacts: relative.to_path_buf(),
    });
    assert_eq!(run_state(relative), refused);
}

/// What a seat tries on the anchor's chain from inside the box: in each
/// seat scratch root it makes a file and a directory and removes the tree
/// standing there; then it renames and removes the root itself, and renames
/// the anchor. Each rename or removal that took prints its name.
fn chain_script(state: &Path) -> String {
    let state = state.display();
    format!(
        "for r in {SESSIONS} {SEAT_SCRATCH}; do \
           touch '{state}'/$r/made; mkdir '{state}'/$r/dir; rm -rf '{state}'/$r/tree; \
           mv '{state}'/$r '{state}'/$r.moved 2>/dev/null && echo moved-$r; \
           rm -rf '{state}'/$r 2>/dev/null; [ -d '{state}'/$r ] || echo removed-$r; \
         done 2>/dev/null; \
         mv '{state}' '{state}.moved' 2>/dev/null && echo moved-anchor; \
         rm -rf '{state}' 2>/dev/null; [ -d '{state}' ] || echo removed-anchor; echo end"
    )
}

/// #1091 ar9, Q3: a real boxed call, in both layouts, cannot create,
/// rename or remove anything in its run state's chain. A seat that tries
/// every one ([`chain_script`]) changes only the mask: on the host each
/// seat scratch root still holds just the tree that stood there, its file
/// unchanged, and the anchor and both roots stand where they stood.
/// Removal control: drop `Masked::mask`'s loop in `mount_binds`, and the
/// seat removes both trees and makes its own entries on the host.
#[test]
fn a_boxed_seat_changes_nothing_in_its_run_states_chain() {
    if !can_create_namespace() {
        return skip_boundary_proof(
            boundary_evidence_required(),
            "this environment cannot create a bubblewrap namespace",
        );
    }
    for layout in [".forge", ".brokkr/state"] {
        let (_dir, root, work) = fixture();
        git(&work, &["init", "-q"]);
        let state = work.join(layout);
        std::fs::create_dir_all(state.join("artifacts")).unwrap();
        for made in [SESSIONS, SEAT_SCRATCH] {
            std::fs::create_dir_all(state.join(made).join("tree")).unwrap();
            std::fs::write(state.join(made).join("tree/held"), "engine's").unwrap();
            let perms = std::fs::Permissions::from_mode(0o700);
            std::fs::set_permissions(state.join(made), perms).unwrap();
        }
        let spec = HandsSpec::default();
        let reach = sealed(&spec, &work, &root.join("home"));
        let (scratch, session) = (root.join("scratch"), root.join("session"));
        let (artifacts, script) = (state.join("artifacts"), chain_script(&state));
        let ran = execute_in(
            &require_bwrap().unwrap(),
            &spec,
            &work,
            &artifacts,
            &reach,
            &scratch,
            &session,
            &[],
            &script,
            Duration::from_secs(30),
        )
        .unwrap();
        assert_eq!(
            (ran.exit_code, ran.stdout.as_str()),
            (0, "end\n"),
            "{layout}: {}",
            ran.render()
        );
        for made in [SESSIONS, SEAT_SCRATCH] {
            let names = std::fs::read_dir(state.join(made)).unwrap();
            let names: Vec<_> = names.map(|entry| entry.unwrap().file_name()).collect();
            assert_eq!(names, ["tree"], "{layout}: {made}");
            let held = std::fs::read_to_string(state.join(made).join("tree/held")).unwrap();
            assert_eq!(held, "engine's", "{layout}: {made}");
        }
        for moved in [SESSIONS, SEAT_SCRATCH].map(|root| state.join(format!("{root}.moved"))) {
            assert!(!moved.exists(), "{layout}: {}", moved.display());
        }
    }
}

/// The modes of `leaf` and every directory above it up to `top`, each with
/// its owner, as a uid other than the engine's would meet them.
fn chain_from(top: &Path, leaf: &Path) -> Vec<(PathBuf, u32, u32)> {
    let chain = leaf.ancestors().take_while(|at| at.starts_with(top));
    chain
        .map(|at| {
            let meta = std::fs::symlink_metadata(at).unwrap();
            (
                at.to_path_buf(),
                meta.uid(),
                meta.permissions().mode() & 0o7777,
            )
        })
        .collect()
}

/// #1091 ar8, P2, the boundary below the chain, against another uid: a run
/// state's root whose seat scratch roots stood open to every user (0777, as
/// `create_dir_all` leaves them under umask 000) is closed before any tree
/// is made, so at the last look before use ([`unchanged`]) every directory
/// from the run state's root down to a call's private tmp is the engine's
/// and writable by no other uid, which then can change nothing there
/// before use. Removal control: skip narrowing the session root in
/// `Session::placed` (`Existing::Keep`), and the root stays 0777 in the
/// chain.
#[test]
fn another_uid_can_write_nothing_in_the_chain_at_the_last_look() {
    let (_dir, root, work) = fixture();
    let unasked = |_: &Path, _: &str| -> Result<bool, &'static str> { panic!("outside") };
    let keyed = homed(&root);
    let placement = Placement::of(&keyed, &work, unasked).unwrap();
    let state = keyed.path();
    for open in [SESSIONS, SEAT_SCRATCH] {
        std::fs::create_dir_all(state.join(open)).unwrap();
        std::fs::set_permissions(state.join(open), std::fs::Permissions::from_mode(0o777)).unwrap();
    }
    let session = Session::placed("test", &placement).unwrap();
    let anchor = session.anchor().unwrap();
    let below = Path::new("call/tmp");
    let held = private_dir(&anchor, below, Existing::Narrow).unwrap();
    unchanged(&anchor, below, held.as_fd()).unwrap();
    let engine = rustix::process::geteuid().as_raw();
    let leaf = session.path().join(below);
    let chain = chain_from(&state, &leaf);
    assert_eq!(chain.len(), 5, "{chain:?}");
    for (at, owner, mode) in chain {
        assert_eq!(
            (owner, mode & 0o022),
            (engine, 0),
            "{}: {mode:o}",
            at.display()
        );
        assert_eq!(mode, 0o700, "{}", at.display());
    }
    let scratch = std::fs::metadata(state.join(SEAT_SCRATCH)).unwrap();
    assert_eq!(scratch.permissions().mode() & 0o7777, 0o700);
}

/// #1091 ar8, P2, the boundary below the chain, against the boxed seat; ar14,
/// W2: a real box call over a worktree that holds its run state's anchor,
/// placed as production places it ([`run_boxed`]), finds neither its own
/// session tree, its call scratch nor its overlay layers by any name: they
/// stand under the engine's protected per-user root, which the box shows
/// nowhere, so nothing the seat tries there lands, and the session's own
/// removal leaves its session root empty. Removal control: put the session
/// back under `<state>/hands` (`Placement::of` rooted at the run state's
/// anchor), and the seat lists and moves its session tree.
#[test]
fn the_boxed_seat_reaches_nothing_of_its_own_session_by_name() {
    if !can_create_namespace() {
        return skip_boundary_proof(
            boundary_evidence_required(),
            "this environment cannot create a bubblewrap namespace",
        );
    }
    let (_dir, root, work) = fixture();
    git(&work, &["init", "-q"]);
    let anchor = work.join(".forge");
    std::fs::create_dir_all(anchor.join("artifacts")).unwrap();
    let (spec, seen) = (HandsSpec::default(), root.join("seen"));
    let keyed = homed(&root);
    let reach = sealed(&spec, &work, &root.join("home"));
    let ignored =
        |_: &Path, rel: &str| -> Result<bool, &'static str> { Ok(rel.starts_with(".forge/")) };
    let placement = Placement::of(&keyed, &work, ignored).unwrap();
    let (s, report) = (keyed.path().display().to_string(), work.join("seen"));
    let script = format!(
        "ls -A '{s}/{SESSIONS}' '{s}/{SEAT_SCRATCH}' > '{r}' 2>/dev/null; \
         for e in '{s}/{SESSIONS}'/* '{s}/{SEAT_SCRATCH}'/*; do \
           [ -e \"$e\" ] && chmod 777 \"$e\" && mv \"$e\" \"$e.moved\" && echo \"$e\" >> '{r}'; \
         done; true",
        r = report.display()
    );
    let command = ["sh".to_string(), "-c".to_string(), script];
    let artifacts = anchor.join("artifacts");
    let ran = run_boxed(&spec, &work, &placement, &artifacts, &reach, None, &command).unwrap();
    assert_eq!(ran, 0);
    std::fs::rename(&report, &seen).unwrap();
    assert_eq!(
        std::fs::read_to_string(&seen).unwrap(),
        "",
        "the seat saw nothing"
    );
    for root in [SESSIONS, SEAT_SCRATCH] {
        let left = std::fs::read_dir(keyed.path().join(root)).unwrap().count();
        assert_eq!(left, 0, "{root}: the session removed itself, nothing moved");
    }
}

/// A placed session stands in its run state's root's session root, and
/// its placement makes the chain the engine's alone: both seat scratch
/// roots, standing wider, are narrowed to 0700 before the tree is made in
/// the session root.
#[test]
fn a_placed_session_stands_in_its_run_states_session_root_owner_only() {
    let (_dir, root, work) = fixture();
    let unasked = |_: &Path, _: &str| -> Result<bool, &'static str> { panic!("outside") };
    let keyed = homed(&root);
    let placement = Placement::of(&keyed, &work, unasked).unwrap();
    let state = keyed.path();
    for (made, mode) in [(SESSIONS, 0o755), (SEAT_SCRATCH, 0o775)] {
        std::fs::create_dir_all(state.join(made)).unwrap();
        let perms = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(state.join(made), perms).unwrap();
    }
    let session = Session::placed("test", &placement).unwrap();
    assert_eq!(
        session.path().parent(),
        Some(state.join(SESSIONS).as_path())
    );
    for made in [SESSIONS, SEAT_SCRATCH] {
        let mode = std::fs::metadata(state.join(made))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o7777, 0o700, "{made}");
    }
}

/// #1091 ar10, M1; ar14, W2: a box's masks are taken from where its session
/// was placed, whatever artifact root it is handed: the legacy seat scratch
/// roots at the layout positions of the worktree its placement proved. A
/// real box call over a worktree whose `.forge` still holds a legacy tree
/// in each root, its session placed as production places it, and handed an
/// artifact root in no run state at all, as doctor's probe was handed one
/// before ar10, still shows its seat both roots empty. Removal control:
/// take the masks from the artifact root's parent again (`Masks::Named` in
/// `execute`), and the seat counts the legacy trees.
#[test]
fn every_box_takes_its_masks_from_its_sessions_placement_whatever_its_artifact_root() {
    if !can_create_namespace() {
        return skip_boundary_proof(
            boundary_evidence_required(),
            "this environment cannot create a bubblewrap namespace",
        );
    }
    let (_dir, root, work) = fixture();
    git(&work, &["init", "-q"]);
    let state = work.join(".forge");
    for legacy in [SESSIONS, SEAT_SCRATCH] {
        std::fs::create_dir_all(state.join(legacy).join("tree")).unwrap();
    }
    let ignored =
        |_: &Path, rel: &str| -> Result<bool, &'static str> { Ok(rel.starts_with(".forge/")) };
    homed(&root);
    let keyed = Keyed::of(&root.join("home"), &state);
    let placement = Placement::of(&keyed, &work, ignored).unwrap();
    let session = Session::placed("test", &placement).unwrap();
    let artifacts = root.join("elsewhere/artifacts");
    std::fs::create_dir_all(&artifacts).unwrap();
    let spec = HandsSpec::default();
    let reach = sealed(&spec, &work, &root.join("home"));
    let s = state.display();
    let script = format!("find '{s}/{SESSIONS}' '{s}/{SEAT_SCRATCH}' -mindepth 1 | wc -l");
    let timeout = Duration::from_secs(30);
    let ran = execute(&spec, &work, &artifacts, &reach, &session, &script, timeout).unwrap();
    let seen = (ran.exit_code, ran.stdout.as_str());
    assert_eq!(seen, (0, "0\n"), "{}", ran.render());
}

/// #1091 ar14, W2: a worktree with no legacy seat scratch root at its
/// layout positions needs no mask, and its box is built; a session placed
/// in a temporary directory, in no run state, has no worktree to take masks
/// from, and refuses, typed, before anything is spawned, its call never
/// running the seat's command. Removal control: answer a stateless
/// session's masks with none (`Masked::of` defaulting), and the
/// temporary session's box is built.
#[test]
fn a_box_needs_no_legacy_mask_but_a_stateless_session_refuses_before_spawn() {
    let (_dir, root, work) = fixture();
    let state = root.join("state");
    let unasked = |_: &Path, _: &str| -> Result<bool, &'static str> { panic!("outside") };
    let placement = Placement::of(&homed(&root), &work, unasked).unwrap();
    let session = Session::placed("test", &placement).unwrap();
    let (spec, ran) = (HandsSpec::default(), work.join("ran"));
    let reach = sealed(&spec, &work, &root.join("home"));
    let (artifacts, timeout) = (state.join("artifacts"), Duration::from_secs(30));
    std::fs::create_dir_all(&artifacts).unwrap();
    let script = format!("touch '{}'", ran.display());
    let built = |session: &Session| placed_built(&spec, &work, &artifacts, &reach, session);
    let call = |session: &Session| {
        let called = execute(&spec, &work, &artifacts, &reach, session, &script, timeout);
        called.map(|ran| ran.exit_code).ok()
    };
    let built_ok = built(&session)
        .map(|_| ())
        .map_err(|cause| cause.to_string());
    assert_eq!(built_ok, Ok(()), "no legacy root, no mask, a box");
    // A session placed in a temporary directory, in no run state, has no
    // worktree to take masks from, and refuses so.
    let ignored = |_: &Path, _: &str| Ok::<bool, std::convert::Infallible>(true);
    let temporary = Placement::temporary(&root.join("temp"), &work, ignored).unwrap();
    let stateless = Session::placed("test", &temporary).unwrap();
    assert_eq!(unmasked_by(built(&stateless)), Unmasked::Stateless);
    assert_eq!(call(&stateless), None);
    assert!(!ran.exists(), "the seat's command never ran");
    assert_eq!(
        Unmasked::Stateless.to_string(),
        "hands box: its session was placed in no run state, so no run state's seat scratch \
         roots can be masked from it"
    );
}

/// The box a production call in `session` builds over `work`, handed
/// `artifacts` and built from `reach`, its masks taken from the session's
/// placement as `execute` takes them: the builder boundary a refusal is
/// matched at, typed, before anything spawns.
fn placed_built(
    spec: &HandsSpec,
    work: &Path,
    artifacts: &Path,
    reach: &Sealed,
    session: &Session,
) -> std::io::Result<Vec<String>> {
    let held = session.anchor()?;
    let scratch = crate::hands::session::call_scratch(&held).map_err(|unmade| unmade.cause)?;
    let workspace = Workspace {
        masks: crate::hands::sealed::Masks::Placed(session.placement()),
        spec,
        workdir: work,
        artifacts,
        sealed: reach,
        scratch: scratch.held(),
        writes: OverlayWrites::Session(&held),
        identity: &[],
        bundle_root: None,
    };
    allow_boxed_without_sysfs();
    workspace.boxed(&one("true")).map(described)
}

/// What a box's build refused with, as the masks' own variant.
fn unmasked_by(built: std::io::Result<Vec<String>>) -> Unmasked {
    let cause = built.expect_err("the box was built");
    let refused = cause.get_ref().and_then(|inner| inner.downcast_ref());
    refused.cloned().unwrap_or_else(|| panic!("{cause}"))
}

/// #1091 ar11, R1: a box refuses, before anything spawns, when a writable
/// view shows another run state's seat scratch roots, which its masks do
/// not cover. Two run states, the second's legacy seat scratch roots
/// standing as an engine before #1091 ar14 left them, live: an adopter's
/// `.brokkr/state` nested in the first's writable worktree, and a
/// library's `.forge` at the root of another worktree a box of the first
/// state runs over. Each box's build refuses, typed, naming the view and
/// the second state's `hands`, and the seat's command never runs. Removal
/// control: skip the check (`masked.alone` in `mount_binds`), and both
/// builds return an argv with the second state's roots writable.
#[test]
fn a_box_whose_writable_view_shows_another_run_states_scratch_refuses_before_spawn() {
    let (_dir, root, work) = fixture();
    let ignored = |_: &Path, _: &str| Ok::<bool, std::convert::Infallible>(true);
    let place = |state: &Path, work: &Path| {
        Session::placed(
            "test",
            &Placement::of(&homed(state), work, ignored).unwrap(),
        )
        .unwrap()
    };
    let state = root.join("state");
    let artifacts = state.join("artifacts");
    let library = root.join("library");
    std::fs::create_dir(&library).unwrap();
    let (nested, at_root) = (work.join("nested/.brokkr/state"), library.join(".forge"));
    for (view, other) in [(&work, &nested), (&library, &at_root)] {
        git(view, &["init", "-q"]);
        for legacy in [SESSIONS, SEAT_SCRATCH] {
            std::fs::create_dir_all(other.join(legacy)).unwrap();
        }
        let session = place(&state, view);
        std::fs::create_dir_all(&artifacts).unwrap();
        let spec = HandsSpec::default();
        let reach = sealed(&spec, view, &root.join("home"));
        let built = placed_built(&spec, view, &artifacts, &reach, &session);
        let shown = Unmasked::Shown {
            view: view.to_path_buf(),
            root: other.join(SESSIONS),
        };
        assert_eq!(unmasked_by(built), shown);
        let ran = view.join("ran");
        let script = format!("touch '{}'", ran.display());
        let timeout = Duration::from_secs(30);
        let called = execute(&spec, view, &artifacts, &reach, &session, &script, timeout);
        assert_eq!(called.map(|ran| ran.exit_code).ok(), None);
        assert!(!ran.exists(), "the seat's command never ran");
    }
    let shown = Unmasked::Shown {
        view: PathBuf::from("/w"),
        root: PathBuf::from("/w/.forge/hands"),
    };
    assert_eq!(
        shown.to_string(),
        "hands box: the writable view '/w' shows the run-state seat scratch root \
         '/w/.forge/hands', which is not one this box masks; no box is built with it writable"
    );
}

/// #1091 ar12, H1; ar14, W2: no run state's hands or scratch is placed in
/// a worktree, so a link there moves none. In R1's own setup, a boxed seat
/// of the first state plants `nested/.brokkr -> ../zzz` in its writable
/// worktree, where a nested adopter has no `.brokkr` yet: the nested
/// state's session is placed under its root at its key, under the engine's
/// protected per-user root, nothing stands below `zzz`, and a box over the
/// worktree spawns. Removal control: put the session back under
/// `<state>/hands` (`Placement::of` rooted at the run state's anchor), and
/// the nested state's roots stand at `zzz/state`, and the box refuses them.
#[test]
fn a_run_states_session_is_never_placed_in_the_worktree() {
    let (_dir, root, work) = fixture();
    let ignored = |_: &Path, _: &str| Ok::<bool, std::convert::Infallible>(true);
    let (state, nested) = (root.join("state"), work.join("nested"));
    std::fs::create_dir_all(work.join("zzz")).unwrap();
    std::fs::create_dir(&nested).unwrap();
    git(&work, &["init", "-q"]);
    git(&nested, &["init", "-q"]);
    std::os::unix::fs::symlink("../zzz", nested.join(".brokkr")).unwrap();
    let adopter = nested.join(".brokkr/state");
    homed(&root);
    let keyed = Keyed::of(&root.join("home"), &adopter);
    let theirs = Session::placed("test", &Placement::of(&keyed, &nested, ignored).unwrap());
    let theirs = theirs.unwrap();
    assert!(
        theirs.path().starts_with(keyed.path().join(SESSIONS)),
        "{theirs:?}"
    );
    assert_eq!(
        std::fs::read_dir(work.join("zzz")).unwrap().count(),
        0,
        "nothing in zzz"
    );
    let session = Session::placed(
        "test",
        &Placement::of(&homed(&state), &work, ignored).unwrap(),
    );
    let (session, artifacts) = (session.unwrap(), state.join("artifacts"));
    std::fs::create_dir_all(&artifacts).unwrap();
    let spec = HandsSpec::default();
    let reach = sealed(&spec, &work, &root.join("home"));
    let built = placed_built(&spec, &work, &artifacts, &reach, &session);
    assert_eq!(built.map(|_| ()).map_err(|cause| cause.to_string()), Ok(()));
    // Spawning needs a namespace, which a boxed verify cannot nest; the
    // build above is the refusal's whole decision, so it stands alone there.
    if can_create_namespace() {
        let ran = work.join("ran");
        let script = format!("touch '{}'", ran.display());
        let timeout = Duration::from_secs(30);
        let called = execute(&spec, &work, &artifacts, &reach, &session, &script, timeout);
        assert_eq!(called.map(|ran| ran.exit_code).ok(), Some(0));
        assert!(ran.exists(), "the box over the worktree spawned");
    }
}

/// #1091 ar12, H2: the Git common directory a linked worktree's box mounts
/// read-write is one of its writable views, scanned as the worktree is. A
/// second run state's seat scratch roots at a layout position in that
/// common directory refuse the box's build, typed, naming the common
/// directory and the second state's `hands`. Removal control: leave the
/// generated mount out of the inventory (`Sealed::generated` the worktree
/// alone), and the build returns an argv.
#[test]
fn a_box_whose_git_common_directory_shows_another_run_states_scratch_refuses() {
    let (_dir, root, _) = fixture();
    let (main, linked) = (root.join("main"), root.join("linked"));
    linked_worktree(&main, &linked);
    let other = main.join(".git/nested/.forge");
    for made in [SESSIONS, SEAT_SCRATCH] {
        std::fs::create_dir_all(other.join(made)).unwrap();
    }
    let ignored = |_: &Path, _: &str| Ok::<bool, std::convert::Infallible>(true);
    let state = root.join("state");
    let placement = Placement::of(&homed(&state), &linked, ignored).unwrap();
    let session = Session::placed("test", &placement);
    let (session, artifacts) = (session.unwrap(), state.join("artifacts"));
    std::fs::create_dir_all(&artifacts).unwrap();
    let spec = HandsSpec::default();
    let reach = sealed(&spec, &linked, &root.join("home"));
    let built = placed_built(&spec, &linked, &artifacts, &reach, &session);
    let shown = Unmasked::Shown {
        view: main.join(".git"),
        root: other.join(SESSIONS),
    };
    assert_eq!(unmasked_by(built), shown);
}

/// #1091 ar11, R1, the walk's bound: it finishes or the box refuses. A
/// worktree standing inside a run state's seat scratch root refuses at
/// that root; one holding a directory the walk cannot read refuses there;
/// and one holding more directories than the walk's bound refuses as
/// unbounded. Each is refused at the build, typed. Removal controls:
/// drop the ancestors' look, the read's refusal or the bound, and each
/// build returns an argv.
#[test]
fn the_walk_of_a_writable_view_finishes_or_refuses_the_box() {
    let (_dir, root, _) = fixture();
    let state = root.join("state");
    let artifacts = state.join("artifacts");
    let (inside, plain) = (
        root.join("other/.forge/scratch/attempt"),
        root.join("plain"),
    );
    for view in [&inside, &plain] {
        std::fs::create_dir_all(view.join("a/b")).unwrap();
    }
    let ignored = |_: &Path, _: &str| Ok::<bool, std::convert::Infallible>(true);
    let built = |view: &Path| {
        let placement = Placement::of(&homed(&state), view, ignored).unwrap();
        let session = Session::placed("test", &placement).unwrap();
        std::fs::create_dir_all(&artifacts).unwrap();
        let (spec, home) = (HandsSpec::default(), root.join("home"));
        let reach = sealed(&spec, view, &home);
        unmasked_by(placed_built(&spec, view, &artifacts, &reach, &session))
    };
    let shown = Unmasked::Shown {
        view: inside.clone(),
        root: root.join("other/.forge/scratch"),
    };
    assert_eq!(built(&inside), shown);

    let unread = plain.join("a/b");
    std::fs::set_permissions(&unread, std::fs::Permissions::from_mode(0o000)).unwrap();
    let refused = built(&plain);
    std::fs::set_permissions(&unread, std::fs::Permissions::from_mode(0o700)).unwrap();
    let denied = std::io::Error::from_raw_os_error(libc::EACCES).to_string();
    let unwalked = Unmasked::Unwalked {
        view: plain.clone(),
        dir: unread,
        cause: denied,
    };
    assert_eq!(refused, unwalked);

    crate::hands::sealed::WALK_BOUND.set(Some(2));
    let refused = built(&plain);
    crate::hands::sealed::WALK_BOUND.set(None);
    assert_eq!(refused, Unmasked::Unbounded { view: plain });
    let words = [
        Unmasked::Unbounded {
            view: PathBuf::from("/w"),
        },
        Unmasked::Unwalked {
            view: PathBuf::from("/w"),
            dir: PathBuf::from("/w/d"),
            cause: "denied".to_string(),
        },
    ];
    assert_eq!(
        words.map(|refused| refused.to_string()),
        [
            "hands box: the writable view '/w' holds more than 100000 directories, so the walk \
             for another run state's seat scratch roots cannot finish; no box is built over it",
            "hands box: '/w/d' in the writable view '/w' cannot be read: denied; the walk for \
             another run state's seat scratch roots cannot finish, so no box is built over it",
        ]
    );
}

/// One keyed session used by writable-view admission tests.
struct ProtectedViews {
    _dir: tempfile::TempDir,
    work: PathBuf,
    home: PathBuf,
    artifacts: PathBuf,
    keyed: Keyed,
    session: Session,
}

impl ProtectedViews {
    fn new() -> Self {
        let (dir, root, work) = fixture();
        homed(&root);
        let home = root.join("home");
        let state = root.join("state");
        let keyed = Keyed::of(&home, &state);
        let unasked = |_: &Path, _: &str| -> Result<bool, &'static str> { panic!("outside") };
        let placement = Placement::of(&keyed, &work, unasked).unwrap();
        let session = Session::placed("test", &placement).unwrap();
        let artifacts = state.join("artifacts");
        std::fs::create_dir_all(&artifacts).unwrap();
        std::fs::create_dir(home.join(".cache")).unwrap();
        Self {
            _dir: dir,
            work,
            home,
            artifacts,
            keyed,
            session,
        }
    }

    fn build(&self, view: &Path) -> std::io::Result<Vec<String>> {
        let raw = serde_json::json!({"kind": "workspace", "binds": [{"path": view, "mode": "rw"}]});
        let spec = HandsSpec::parse(&raw).unwrap();
        let reach = sealed(&spec, &self.work, &self.home);
        placed_built(&spec, &self.work, &self.artifacts, &reach, &self.session)
    }
}

/// #1091 ar14, W4: a box's writable view never holds the engine's
/// protected per-user root's chain. A read-write bind at HOME, at
/// `~/.local`, `~/.local/state` or `~/.local/state/brokkr`, or inside the
/// root, `run-states/<key>`, is each refused, typed, at the box's build,
/// before anything spawns; one at `~/.cache` is built. The box's own
/// session binds, made below the root from held descriptors, are no view.
/// Removal control: drop the refusal (`kept.refuse` in `mount_binds`), and
/// the HOME case builds.
#[test]
fn a_writable_view_holding_the_protected_roots_chain_refuses_before_spawn() {
    let fixture = ProtectedViews::new();
    let home = &fixture.home;
    let kept = home.join(".local/state/brokkr/run-states");
    let chain = [".", ".local", ".local/state", ".local/state/brokkr"].map(|at| home.join(at));
    let views = chain.into_iter().chain([fixture.keyed.path()]);
    for view in views {
        let view = view.canonicalize().unwrap();
        let refused = fixture.build(&view).expect_err("the box was built");
        let refused = refused
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<Unkept>());
        let held = Unkept::Held {
            view: view.clone(),
            root: kept.clone(),
        };
        assert_eq!(refused, Some(&held), "{}", view.display());
    }
    let cache = fixture
        .build(&home.join(".cache"))
        .map(|_| ())
        .map_err(|cause| cause.to_string());
    assert_eq!(cache, Ok(()), "a writable ~/.cache is admitted");
    let held = Unkept::Held {
        view: PathBuf::from("/h"),
        root: PathBuf::from("/h/.local/state/brokkr/run-states"),
    };
    assert_eq!(
        held.to_string(),
        "hands box: the writable view '/h' holds the engine's protected per-user root \
         '/h/.local/state/brokkr/run-states', one of its ancestors or HOME, or lies inside it; \
         no box is built with it writable"
    );
}

/// #1091 ar15, H2: the mount judgment is the box's pre-spawn judgment of
/// every writable source. With the mount table unreadable, a box whose one
/// read-write bind is `~/.cache`, which the identity exclusion admits, is
/// refused at its build, typed, before anything spawns; with the table
/// readable it is built. Skipping the check of the sealed handles admits
/// the box with the table unreadable.
#[cfg(target_os = "linux")]
#[test]
fn an_unreadable_mount_table_refuses_every_box_before_spawn() {
    use crate::hands::sealed::{Bound, Unmapped, MOUNT_TABLE};
    let fixture = ProtectedViews::new();
    let home = &fixture.home;
    let cache = home.join(".cache");
    let denied = std::io::ErrorKind::PermissionDenied;
    MOUNT_TABLE.set(Some(Err(std::io::Error::from(denied))));
    let refused = fixture.build(&cache).expect_err("built");
    let refused = refused
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<Bound>());
    let unmapped = Bound::Unmapped {
        at: home.join(".local/state/brokkr/run-states"),
        cause: Unmapped::Unread(denied),
    };
    assert_eq!(refused, Some(&unmapped));
    let built = fixture.build(&cache);
    assert_eq!(built.map(|_| ()).map_err(|cause| cause.to_string()), Ok(()));
    // A bind sealed absent mounts nothing.
    let built = fixture.build(&home.join("absent"));
    assert_eq!(built.map(|_| ()).map_err(|cause| cause.to_string()), Ok(()));
}

#[test]
fn recursive_mounts_in_generated_views_and_rw_binds_refuse_before_spawn() {
    use crate::hands::evidence::contained;
    use crate::hands::namespace::mountinfo::Contained;
    use crate::hands::sealed::{Bound, MOUNT_TABLE};

    let fixture = ProtectedViews::new();
    let cache = fixture.home.join(".cache");
    let root = fixture.home.join(".local/state/brokkr/run-states");
    let within = fixture.keyed.path().join("scratch");
    let Contained::Mount(id) = contained(&root) else {
        panic!("the protected root's mount must be named");
    };
    let mut ids: Vec<u64> = root
        .ancestors()
        .map(|at| match contained(at) {
            Contained::Mount(mount) => mount,
            other => panic!("mount for {} must be named: {other:?}", at.display()),
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let nested_id = ids.iter().copied().max().unwrap() + 1;
    let base: String = ids
        .iter()
        .map(|mount| format!("{mount} 0 8:1 / / rw - ext4 /dev/sda1 rw\n"))
        .collect();
    for view in [&fixture.work, &cache] {
        let point = view.join("sub");
        let table = format!(
            "{base}{nested_id} {id} 8:1 {} {} rw - ext4 /dev/sda1 rw\n",
            within.display(),
            point.display(),
        );
        MOUNT_TABLE.set(Some(Ok(table.into_bytes())));
        let refused = fixture
            .build(&cache)
            .expect_err("box built with a protected submount");
        let refused = refused
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<Bound>());
        assert_eq!(
            refused,
            Some(&Bound::Inside {
                view: view.clone(),
                within: within.clone(),
                root: root.clone(),
            }),
        );
    }
}

/// #1091 ar22, H7: end-to-end pre-spawn refusal through `LOOP_BACKINGS` when
/// `/sys/block` cannot be read or a bound loop device is backed inside
/// `run-states`.
#[cfg(target_os = "linux")]
fn assert_bound_refusal(
    fixture: &ProtectedViews,
    cache: &Path,
    expected: crate::hands::sealed::Bound,
) {
    let refused = fixture.build(cache).expect_err("built");
    let found = refused
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<crate::hands::sealed::Bound>());
    assert_eq!(found, Some(&expected));
}

#[cfg(target_os = "linux")]
#[test]
fn an_unreadable_or_inside_loop_backing_refuses_every_box_before_spawn() {
    use crate::hands::sealed::{Bound, LoopBacking, LOOP_BACKINGS};

    let denied = std::io::ErrorKind::PermissionDenied;
    let fixture = ProtectedViews::new();
    let (cache, root) = (
        fixture.home.join(".cache"),
        crate::hands::sealed::kept_root(&fixture.home),
    );
    LOOP_BACKINGS.set(Some(Err((PathBuf::from("/sys/block"), denied))));
    assert_bound_refusal(
        &fixture,
        &cache,
        Bound::LoopUnread {
            at: PathBuf::from("/sys/block"),
            cause: denied,
        },
    );

    let img = root.join("k/disk.img");
    LOOP_BACKINGS.set(Some(Ok(vec![LoopBacking {
        device: PathBuf::from("loop4"),
        backing: img.clone(),
    }])));
    assert_bound_refusal(
        &fixture,
        &cache,
        Bound::LoopBacking {
            device: PathBuf::from("loop4"),
            backing: img,
            root,
        },
    );
}
