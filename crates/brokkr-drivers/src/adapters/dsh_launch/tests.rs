use super::*;
use crate::adapters::tests::binding;
use crate::env_guard::EnvGuard;
use crate::transcript::{DshHome, DshHomeError};

/// The hands launch a pre-spawn refusal is judged on: a driver the
/// probe cannot run, atop `home`.
fn hands_launch(dir: &std::path::Path, home: DshHome) -> DshLaunch {
    let root = dir.join("root");
    std::fs::create_dir_all(&root).unwrap();
    DshLaunch {
        git_config: None,
        command: vec!["/nonexistent/dsh".to_string()],
        rejoining: None,
        refusal: None,
        observed: Some("0.2.1-rc.2".to_string()),
        wrapper_digest: None,
        stream_mode: None,
        first_seq: None,
        engine_file: None,
        locator: "seat".to_string(),
        root: root.clone(),
        persistence_home: home.path().to_path_buf(),
        workdir: ".".to_string(),
        overlay: dsh_seat_overlay_with(None, None, &root, None, None).unwrap(),
        effortless: true,
        facts: crate::hands::GitFacts::default(),
        staged: None,
        home,
        hands: Some(dsh_hands::Hands {
            release: dsh_hands::Release::V0_2_1,
            mode: dsh_hands::Mode::ReadOnly,
        }),
    }
}

#[test]
fn composition_probe_keeps_the_launch_prefix_and_removes_the_session_tail() {
    let dir = tempfile::tempdir().unwrap();
    let mut launch = hands_launch(dir.path(), DshHome::operator().unwrap());
    for (profile, name, patch) in [
        ("--profile", "headless", "--patch"),
        ("--other", "headless", "--patch"),
        ("--profile", "other", "--patch"),
        ("--profile", "headless", "--other"),
    ] {
        let prefix = [profile, name, patch, "/o.yml"];
        let tail = ["--json", "--session-id", "session-1"];
        launch.command = ["dsh"]
            .into_iter()
            .chain(prefix)
            .chain(tail)
            .map(str::to_owned)
            .collect();
        let canonical = (profile, name, patch) == ("--profile", "headless", "--patch");
        let mut expected = prefix.to_vec();
        if !canonical {
            expected.extend(tail);
        }
        expected.push("--dump-config");
        let probe = probe_command(&launch, "", &[]).unwrap();
        assert_eq!(probe.get_args().collect::<Vec<_>>(), expected);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn completed_dsh_launch_promotes_the_staged_seat_ref() {
    use crate::adapters::tests::{dsh_stream_launch, real_linked_worktree};

    let _env = EnvGuard::lock();
    let (dir, workdir, facts) = real_linked_worktree();
    let scope = dsh_sandbox::GitScope {
        workspace: workdir.clone(),
        git_dir: facts.git_dir.unwrap(),
        common_dir: facts.common_dir.unwrap(),
    };
    let git = |common: &Path, args: &[&str]| {
        let output = std::process::Command::new("git")
            .arg("--git-dir")
            .arg(common)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    };
    let branch = "refs/heads/slice";
    let rev = ["rev-parse", branch];
    let from = git(&scope.common_dir, &rev);
    for changed in [false, true] {
        let store = dsh_sandbox::stage_seat_store(&scope).unwrap();
        if changed {
            let tree = git(
                store.store_path(),
                &["rev-parse", "refs/heads/slice^{tree}"],
            );
            let commit = git(
                store.store_path(),
                &["commit-tree", &tree, "-p", &from, "-m", "seat work"],
            );
            git(store.store_path(), &["update-ref", branch, &commit]);
        }
        let to = git(store.store_path(), &rev);
        assert_eq!(git(&scope.common_dir, &rev), from);
        let mut launch = dsh_stream_launch(Path::new("/bin/true"), dir.path(), None, None);
        launch.staged = Some((String::new(), scope.clone(), store));
        let inv = invoke_dsh_launch_observed(
            launch,
            DshCommand::argv_only(vec!["/bin/true".into()]),
            &[],
            &mut ProbeAnswer::new(false),
            &mut |_| {},
            |child| child.wait().map(|status| status.code()),
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(git(&scope.common_dir, &rev), to);
        let expected = if changed {
            format!("brokkr seat: promoted the seat's commits to {branch} ({from} -> {to})")
        } else {
            String::new()
        };
        assert_eq!(inv.stderr.trim(), expected);
    }
}

/// A binding the injector refuses because its value is not UTF-8.
fn invalid_utf8() -> Vec<secret::BoundSecret> {
    let store = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(store.path(), b"TOKEN=abcd\xff\n").unwrap();
    secret::resolve_bindings(store.path(), &["TOKEN".into()]).unwrap()
}

/// A hands seat whose driver cannot compose its tree is refused before
/// any child spawns: the composed-tree check is on this launch's path,
/// not only in a helper.
#[test]
fn a_hands_launch_is_refused_before_it_spawns_when_its_tree_is_unreadable() {
    let dir = tempfile::tempdir().unwrap();
    let launch = hands_launch(dir.path(), DshHome::operator().unwrap());
    // The refused launch never reaches its three observers, so each is
    // exercised once here and then handed to the invocation, whose
    // refusal proves they were not needed.
    let mut emit = |_: &Emitted| {};
    let wait = |_: &mut Spawned| Ok(None);
    let mut observer = |_: &DshObservation| {};
    emit(&Emitted::new(Step::SeatTurn, json!({})));
    let mut child =
        crate::process::spawned::spawn(&mut std::process::Command::new("true")).unwrap();
    assert_eq!(wait(&mut child).unwrap(), None);
    let _ = child.wait();
    observer(&DshObservation {
        line: DshStreamLine::End,
        census: None,
        last_seq: None,
        disposition: DshDisposition::Cold,
    });
    let problem = invoke_dsh_launch_observed(
        launch,
        DshCommand::argv_only(vec!["/nonexistent/dsh".to_string()]),
        &[],
        &mut ProbeAnswer::new(false),
        &mut emit,
        wait,
        &mut observer,
    )
    .err()
    .expect("the unreadable composed tree refuses");
    assert_eq!(problem, dsh_hands::Composition::Unreadable.to_string());
}

/// Each pre-spawn refusal is typed by the error it carries, matched by
/// variant, and prints today's full words (#896 round 6; decision 0071
/// ruling 8).
#[test]
fn the_pre_spawn_refusals_are_typed_and_keep_their_words() {
    let mut env = EnvGuard::lock();
    let dir = tempfile::tempdir().unwrap();
    let workdir = dir.path().to_str().unwrap();
    let unreadable = refused_before_spawn(
        &hands_launch(dir.path(), DshHome::operator().unwrap()),
        workdir,
        &[],
    )
    .unwrap_err();
    assert!(matches!(
        unreadable,
        PreSpawnRefusal::Composition(dsh_hands::Composition::Unreadable)
    ));
    assert_eq!(
        unreadable.to_string(),
        dsh_hands::Composition::Unreadable.to_string()
    );

    env.set("HOME", dir.path());
    let engine = DshHome::stage(workdir).unwrap();
    let fixed = refused_before_spawn(
        &hands_launch(dir.path(), engine),
        workdir,
        &[binding("DSH_HOME", "elsewhere")],
    )
    .unwrap_err();
    // The variant here, the name in its words below: a guard on the
    // name would be a branch no refusal takes.
    assert!(matches!(
        fixed,
        PreSpawnRefusal::Home(DshHomeError::FixedBinding(_))
    ));
    assert_eq!(
        fixed.to_string(),
        DshHomeError::FixedBinding("DSH_HOME".into()).to_string()
    );

    let invalid = invalid_utf8();
    let refused = refused_before_spawn(
        &hands_launch(dir.path(), DshHome::operator().unwrap()),
        workdir,
        &invalid,
    )
    .unwrap_err();
    assert!(matches!(
        refused,
        PreSpawnRefusal::Command(HarnessCommandRefusal::Secret(secret::BindError::NotUtf8(_)))
    ));
    assert_eq!(refused.to_string(), "secret 'TOKEN' is not valid UTF-8");
}

/// The between-lines poll is driven by the watch's three conditions:
/// a cold seat has no offer to confirm, a rejoin whose init event has
/// not named the offer has nothing to settle, a settled watch is not
/// revisited, and only a named, unsettled rejoin settles on the idle
/// tick (decision 0103 ruling 4(a); design D7). It holds with no `HOME`
/// and no `DSH_HOME` in the process, as while another test holds them
/// away, which a rerun of itself in a process without them proves
/// (#1224).
#[test]
fn the_between_lines_poll_settles_only_a_named_unsettled_offer() {
    fn poll_once(launch: &DshLaunch, watch: &mut DshRootWatch) -> (bool, usize) {
        let mut hold = LaunchHold::new("deepseek", launch.plan());
        let mut tail = DshTail::default();
        let mut turns = 0u64;
        let mut meta = Map::new();
        let mut probe = ProbeAnswer::new(true);
        let mut observed = 0usize;
        let mut state = DshStreamState {
            mode: crate::adapter_data::DshStreamMode::LegacyPlugin,
            launch,
            bindings: &[],
            watch,
            hold: &mut hold,
            tail: &mut tail,
            turns: &mut turns,
            session_meta: &mut meta,
            probe: &mut probe,
            refusal: None,
        };
        let answered = state.poll(&mut |_| {}, &mut |_: &DshObservation| {
            observed += 1;
        });
        (answered, observed)
    }

    // A homeless rerun is homeless: neither name reached it.
    if std::env::var_os(HOMELESS).is_some() {
        assert_eq!(std::env::var_os("HOME"), None);
        assert_eq!(std::env::var_os("DSH_HOME"), None);
    }
    let dir = tempfile::tempdir().unwrap();
    crate::adapters::tests::plant_dsh_session(dir.path(), "seat", "--w--", "session-1", 27);
    let root = dir.path().join("seat");
    let shim = crate::adapters::tests::executable(dir.path(), "dsh-poll", "#!/bin/sh\nexit 0\n");

    // A cold launch never enters the confirmation poll.
    let cold = crate::adapters::tests::dsh_stream_launch(&shim, &root, None, None);
    let mut cold_watch = DshRootWatch::new(&cold, Transcript::dsh(&cold.home));
    assert_eq!(poll_once(&cold, &mut cold_watch), (false, 0));

    // A named, unsettled rejoin settles on the idle tick.
    let launch =
        crate::adapters::tests::dsh_stream_launch(&shim, &root, Some("session-1"), Some(27));
    let mut pending = DshRootWatch::new(&launch, Transcript::dsh(&launch.home));
    assert!(pending.confirming());
    assert!(!pending.settled);
    pending.named_offer = Some(CapturedId::from_offered("session-1"));
    assert_eq!(poll_once(&launch, &mut pending), (false, 1));

    // An offer the init event has not named has nothing to settle.
    let mut unnamed = DshRootWatch::new(&launch, Transcript::dsh(&launch.home));
    unnamed.named_offer = None;
    assert_eq!(poll_once(&launch, &mut unnamed), (false, 0));

    // A settled watch is terminal: no later idle tick revisits it.
    let mut settled = DshRootWatch::new(&launch, Transcript::dsh(&launch.home));
    settled.named_offer = Some(CapturedId::from_offered("session-1"));
    settled.refuse();
    assert_eq!(poll_once(&launch, &mut settled), (false, 0));

    // Run as itself, it reruns its binary, filtered to itself, with no
    // `HOME` and no `DSH_HOME`, so this process's own stay with the
    // tests that read them unguarded. Each is set first, so a removal
    // left out reaches the rerun whatever this process holds.
    if std::env::var_os(HOMELESS).is_some() {
        return;
    }
    let rerun = std::process::Command::new(std::env::current_exe().unwrap())
        .args([UNHOMED, "--exact", "--test-threads=1"])
        .env(HOMELESS, "1")
        .env("HOME", dir.path())
        .env("DSH_HOME", dir.path())
        .env_remove("HOME")
        .env_remove("DSH_HOME")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&rerun.stdout);
    // A filter that matches nothing exits zero and asserts nothing.
    assert!(said.contains("1 passed"), "{said}");
}

/// What a homeless run of this binary reads: that it is one.
const HOMELESS: &str = "BROKKR_TEST_HOMELESS";

/// [`the_between_lines_poll_settles_only_a_named_unsettled_offer`] by
/// its full name, which a homeless run is filtered to.
const UNHOMED: &str =
    "adapters::dsh_launch::tests::the_between_lines_poll_settles_only_a_named_unsettled_offer";

/// The one harness spawn builder's refusals are typed, carry the
/// injector's own error, and print exactly the words both existing text
/// boundaries printed before (#896 round 4; decision 0071 ruling 8).
#[test]
fn harness_command_refusals_are_typed_and_keep_their_words() {
    let empty = harness_command(&[], "", &[], &[]).unwrap_err();
    assert_eq!(empty, HarnessCommandRefusal::Empty);
    assert_eq!(empty.to_string(), "empty command");

    let invalid = invalid_utf8();
    let refused = harness_command(&["true".into()], "", &[], &invalid).unwrap_err();
    assert_eq!(
        refused,
        HarnessCommandRefusal::Secret(secret::BindError::NotUtf8("TOKEN".into()))
    );
    assert_eq!(refused.to_string(), "secret 'TOKEN' is not valid UTF-8");
}
