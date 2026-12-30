//! The reach an attempt's boxes are built from (decision 0065 slice two,
//! U8a2c; CR2, MB3): the one its admission sealed for each boxed writer,
//! held for the attempt under a lease or holding none, which the engine
//! composes every box of those hands from and carries to hands as a typed
//! fact; a box whose hands it sealed nothing for refuses.

use brokkr_core::realms::Boundary;

use super::*;
use crate::bundle::{Aggregate, Invocation};
use crate::engine::boxed::{Unnamed, Unprepared};
use crate::engine::AttemptIds;

/// An exec seat's command, which `hands exec` boxes whole.
fn exec_seat() -> Vec<String> {
    ["/usr/local/bin/brokkr", "driver", "exec", "--", "true"]
        .map(String::from)
        .to_vec()
}

/// A fresh engine whose single work seat is boxed under `namespace` by
/// hands binding `pad` in its worktree, absent: its directory, the engine,
/// the hands, and `pad`.
fn boxed_seat() -> (tempfile::TempDir, Engine, HandsSpec, PathBuf) {
    let (dir, mut engine) = engine(single_body(exec_seat()));
    let pad = worktree(&engine).join("pad");
    let spec = hands(&[&pad]);
    set_site_hands(&mut engine.bundle, "work", spec.clone());
    engine.boundary = Boundary::Namespace;
    (dir, engine, spec, pad)
}

/// The work seat's attempt `attempt` admitted under `coordination`.
fn admitted(engine: &mut Engine, coordination: Coordination<'_>) -> bool {
    let seat = engine.bundle.seats["work"].clone();
    let (body, _) = seat.body.selected(None).unwrap();
    let ids = Attempt::work("attempt");
    let admitted = engine.admit_in(
        coordination,
        &ids,
        Target { body, gate: false },
        &Selection::new(),
        unhurried(),
    );
    admitted.unwrap()
}

/// The reach `--reach` carries in `argv`.
fn carried(argv: &[String]) -> String {
    let at = argv
        .iter()
        .position(|part| part == "--reach")
        .expect("a carried reach");
    argv[at + 1].clone()
}

/// A boxed seat's box is built from the reach its admission sealed, under
/// a lease (the reach its reservation holds) or holding none (C1): its
/// spawn, composed once it was admitted, carries that very reach to `hands
/// exec`, though a source absent then stands now and a reach sealed now
/// would differ; hands then refuses the box by that source.
#[test]
fn a_seats_box_is_built_from_the_reach_its_admission_sealed() {
    crate::engine::tests::own_engine!();
    let host = Host::new();
    for leased in [true, false] {
        let (_dir, mut engine, spec, pad) = boxed_seat();
        let root = || leased.then(|| opened(&host.home));
        assert!(
            admitted(&mut engine, (host.home.clone(), &root)),
            "{leased}"
        );
        let held = engine
            .attempt
            .reach
            .sealed(&spec)
            .cloned()
            .expect("sealed at admission");
        let at = host.reservation(&worktree(&engine), &engine.run_id);
        if leased {
            let read: Reservation = serde_json::from_slice(&std::fs::read(&at).unwrap()).unwrap();
            let Reach::Boxed { sealed, .. } = &read.attempts["attempt"].writers[0].reach else {
                panic!("a boxed writer")
            };
            assert_eq!(**sealed, held, "the reach its reservation holds");
        } else {
            assert!(!at.exists(), "no reservation was taken");
        }
        std::fs::create_dir(&pad).unwrap();
        let work = worktree(&engine);
        let store = engine.kept_store().clone();
        let now = hands::seal(
            &spec,
            &host.home,
            &work,
            &hands::git_facts(&work).unwrap(),
            Some(store.sealed()),
        );
        assert_ne!(now, held, "a reach sealed now differs");
        let spawn = engine.compose_at(
            Some("work"),
            AttemptIds::new("effect", "attempt"),
            true,
            exec_seat(),
            Some(&spec),
            None,
            "",
        );
        assert_eq!(spawn.refusal, None, "{leased}");
        assert_eq!(
            carried(&spawn.argv),
            serde_json::to_string(&held).unwrap(),
            "{leased}"
        );
        assert_eq!(
            hands::drifted(&held, &spec, &work).unwrap(),
            Some(pad.clone()),
            "{leased}"
        );
    }
}

/// Fake foreign ownership in an isolated test process so other Git readers
/// in the suite never inherit the test's ownership override.
#[test]
fn admission_seals_and_rechecks_foreign_git_only_under_container() {
    const REPO: &str = "BROKKR_TEST_ADMISSION_FOREIGN_REPO";
    if let Some(repo) = std::env::var_os(REPO).map(PathBuf::from) {
        seal_and_recheck_foreign_git(&repo);
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap();
    crate::engine::tests::git_commit(&repo, "base");
    let test = concat!(
        module_path!(),
        "::admission_seals_and_rechecks_foreign_git_only_under_container"
    );
    let bin_dir = tempfile::tempdir().unwrap();
    let foreign_path = crate::engine::worktree::tests::foreign_owner_git_path(bin_dir.path());
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test.split_once("::").unwrap().1, "--nocapture"])
        .env(REPO, repo)
        .env("PATH", foreign_path)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success() && stdout.contains("1 passed"),
        "{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn seal_and_recheck_foreign_git(repo: &Path) {
    let (_dir, mut engine, spec, _) = boxed_seat();
    engine.repo = repo.to_path_buf();
    let seat = engine.bundle.seats["work"].clone();
    let (body, _) = seat.body.selected(None).unwrap();
    let git_dir = repo.join(".git");
    for (boundary, expected) in [
        (Boundary::Namespace, None),
        (Boundary::Container, Some(git_dir.as_path())),
    ] {
        let host = Host::new();
        let _protecting = protecting(host.home(), &host.worktree("peer"));
        engine.boundary = boundary;
        let (claim, private) = engine
            .claim_with_git(
                host.home(),
                ClaimSite {
                    attempt: "attempt",
                    site: "work",
                },
                Target { body, gate: false },
                &Selection::new(),
            )
            .unwrap();
        assert!(private.is_none());
        let (_, writers) = engine.writers(host.home(), repo, "work", body);
        for reach in [claim.authored.sealed(&spec).unwrap(), reach_from(&writers)] {
            assert_eq!(
                reach.git().map(|git| git.dir().path()),
                expected,
                "{boundary:?}"
            );
        }
        let admission = host.admit(&claim);
        // A boxed writer beside evidence requires Linux's mount-table proof.
        if !cfg!(target_os = "linux") {
            assert_eq!(
                admission,
                Err(Unadmitted::Evidence(Conflict::Shown(host.root())))
            );
            continue;
        }
        let held = admission.unwrap();
        assert!(held.staked);
        assert_eq!(recheck(&held), Ok(()), "{boundary:?}");
        if boundary == Boundary::Container {
            std::fs::rename(&git_dir, repo.join("old-git")).unwrap();
            assert_eq!(
                recheck(&held),
                Err(Unadmitted::Evidence(Conflict::Redirected(git_dir.clone())))
            );
        }
    }
}

fn reach_from(writers: &[(HandsSpec, Reach)]) -> &hands::Sealed {
    let [(_, Reach::Boxed { sealed, .. })] = writers else {
        panic!("one boxed writer");
    };
    sealed
}

/// U8h (operator ruling 1 of 2026-10-23): admission seals the engine's
/// secrets store in each boxed writer's reach, by its canonical place
/// beside its configured spelling (ruling 17), and a reservation sealed
/// before it was, its reach without the store or with the store's path
/// alone, no longer reads: amending it refuses with MB3's identity cause,
/// never a box that hides nothing.
#[test]
fn a_reservation_sealed_without_the_store_no_longer_reads() {
    crate::engine::tests::own_engine!();
    for older in [None, Some("/sealed/before/ruling-17/secrets.env")] {
        let host = Host::new();
        let (_dir, mut engine, _, _) = boxed_seat();
        let root = || Some(opened(&host.home));
        assert!(admitted(&mut engine, (host.home.clone(), &root)));
        let at = host.reservation(&worktree(&engine), &engine.run_id);
        let mut read: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&at).unwrap()).unwrap();
        let sealed = &mut read["attempts"]["attempt"]["writers"][0]["reach"]["boxed"]["sealed"];
        let (place, spelling) = (engine.secrets_store_path(), engine.secrets_store_spelling());
        assert_eq!(
            sealed["store"],
            json!({"place": place, "spelling": spelling})
        );
        match older {
            None => drop(sealed.as_object_mut().unwrap().remove("store")),
            Some(path) => sealed["store"] = json!(path),
        }
        std::fs::write(&at, serde_json::to_vec(&read).unwrap()).unwrap();
        let held = engine.attempt.held.clone().expect("a lease");
        let refused = release(&held, unhurried());
        assert_eq!(refused, Err(Unadmitted::Identity(Unknown::Participant(at))));
    }
}

/// A box whose hands its admission sealed no reach for, as no admitted
/// attempt's are, refuses its spawn: nothing derives a reach for it again.
/// The engine refuses it before anything is made, as such a reach seals no
/// store (U8m), ahead of MB3's identity cause its command refuses with.
#[test]
fn a_box_whose_hands_were_sealed_nothing_refuses_its_spawn() {
    let (_dir, mut engine, spec, _) = boxed_seat();
    let spawn = engine.compose_at(
        Some("work"),
        AttemptIds::new("no-reach", "attempt"),
        true,
        exec_seat(),
        Some(&spec),
        None,
        "",
    );
    let text = format!(
        "dispatch refused: {}: the box's reach was not sealed at admission, or is not UTF-8, so \
         no box of these hands is built from it (U8a2c)",
        brokkr_hands::broker::Refusal::Identity
    );
    assert_eq!(Unnamed::Unsealed.to_string(), text);
    let storeless = Some(Unprepared::Storeless.to_string());
    assert_eq!(spawn.refusal, storeless);
    let other = hands(&[&worktree(&engine).join("other")]);
    engine.sealed_for(Path::new("/home/fixture"), &other);
    let spawn = engine.compose_at(
        Some("work"),
        AttemptIds::new("sealed", "attempt"),
        true,
        exec_seat(),
        Some(&spec),
        None,
        "",
    );
    assert_eq!(spawn.refusal, storeless, "another hands' reach");
}

/// Run 6's L3 and I2 (U8h ruling 18): admission resolves the run's kept
/// store only for a boxed writer, so an attempt with no box never resolves
/// the store, and the reach it seals for a boxed one names the very place
/// the run keeps, as the seat's input does.
#[test]
fn only_a_boxed_writer_resolves_the_kept_store_and_seals_that_place() {
    let (_dir, mut engine, spec, _) = boxed_seat();
    let body = single_body(exec_seat());
    let (body, _) = body.selected(None).unwrap();
    let (home, work) = (Path::new("/home/fixture"), worktree(&engine));
    engine.boundary = Boundary::Open;
    let (writers, boxes) = engine.writers(home, &work, "work", body);
    assert_eq!(
        (writers[0].reach.clone(), boxes.len()),
        (Reach::Unbounded, 0)
    );
    assert_eq!(engine.store_place.get(), None, "nothing resolved the store");
    engine.boundary = Boundary::Namespace;
    let (_, boxes) = engine.writers(home, &work, "work", body);
    let Reach::Boxed { sealed, .. } = &boxes[0].1 else {
        panic!("a boxed writer of {spec:?}")
    };
    let kept = engine.store_place.get().map(|kept| kept.place.clone());
    let place = hands::sealed_store(sealed).map(Path::to_path_buf);
    let named = engine.secrets_store_path();
    assert_eq!((kept, place), (Some(Ok(named.clone())), Some(named)));
}

/// A panel member or a step of the ship phase is composed from its site's
/// own hands, which the phase's journal bind widens for the reservation:
/// admission seals both, so every box the attempt composes is built from a
/// reach it sealed.
#[test]
fn a_ship_members_own_hands_are_sealed_beside_the_widened_ones() {
    let members = vec![member("m", exec_seat())];
    let aggregate = Aggregate::UnanimousPass;
    let body = SeatBody::Invocation(Invocation::Panel { members, aggregate });
    let (_dir, mut engine) = engine(body.clone());
    let own = hands(&[&worktree(&engine).join("pad")]);
    set_site_hands(&mut engine.bundle, "ship:m", own.clone());
    engine.boundary = Boundary::Namespace;
    let widened = engine.runtime_hands("ship:m").unwrap();
    assert_ne!(widened, own, "the journal lies outside the worktree");
    let (body, _) = body.selected(None).unwrap();
    let work = worktree(&engine);
    let (writers, boxes) = engine.writers(Path::new("/home/fixture"), &work, "ship", body);
    let specs: Vec<&HandsSpec> = boxes.iter().map(|(spec, _)| spec).collect();
    assert_eq!(specs, [&own, &widened]);
    assert_eq!(writers.len(), 1, "one writer, its reach the widened one");
    assert_eq!(writers[0].reach, boxes[1].1);
}

/// A private store's box holds the store writable and apart even when git
/// names no common directory for the worktree: there is then no shared
/// common directory to withhold, and none whose objects to read.
#[test]
fn a_private_store_with_no_common_directory_named_is_the_only_source_apart() {
    let host = Host::new();
    let work = host.worktree("work");
    let (private_store, trusted) = (host.worktree("private"), host.worktree("trusted"));
    let private = hands::PrivateCommon::new(
        brokkr_protocol::hands_data::Source::new(private_store.clone(), None),
        brokkr_protocol::hands_data::Source::new(trusted, None),
    );
    let store = host.home.join("secrets.env");
    let unnamed = hands::GitFacts {
        git_dir: None,
        common_dir: None,
        identity: Vec::new(),
    };
    let spec = hands(&[]);
    let built = |private| {
        let reach = boxed_reach_with_private(
            &spec,
            &host.home,
            &work,
            &unnamed,
            (&store, &store),
            private,
        );
        let Reach::Boxed {
            writable,
            readable,
            sources,
            ..
        } = reach
        else {
            panic!("a boxed reach")
        };
        (writable, readable, sources)
    };
    let (plain_writable, plain_readable, _) = built(None);
    let (writable, readable, sources) = built(Some(&private));
    assert_eq!(plain_writable, std::slice::from_ref(&work));
    assert_eq!(writable, [work.clone(), private_store.clone()]);
    assert_eq!(readable, plain_readable);
    assert_eq!(sources, [work, private_store]);
}
