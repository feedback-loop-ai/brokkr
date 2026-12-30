use std::os::unix::fs::{symlink, PermissionsExt};

use super::*;
use crate::adapter_data::AdapterKind;
use crate::drivers::tests::helpers::{launch_ctx, strings};
use crate::drivers::SeatArgv;
use crate::native_controls::SealedServers;
use serde_json::json;

#[test]
fn muse_launch_requires_pins_and_the_models_own_effort() {
    let input = json!({});
    let pin = |extra: &[&str]| {
        let seat = SeatArgv::parse_for(AdapterKind::Muse, &strings(extra));
        Pin::read(&launch_ctx("muse", &seat, ".", &input))
    };
    assert!(matches!(pin(&[EFFORT_FLAG, "high"]), Err(Error::Model)));
    assert!(matches!(
        pin(&[MODEL_FLAG, "muse-spark-1.2"]),
        Err(Error::Effort)
    ));
    assert!(
        matches!(pin(&[MODEL_FLAG, "unknown", EFFORT_FLAG, "low"]), Err(Error::UnknownModel(model)) if model == "unknown")
    );
    for effort in ["max", "ultra", "none"] {
        assert!(
            matches!(pin(&[MODEL_FLAG, "muse-spark-1.2", EFFORT_FLAG, effort]), Err(Error::UnsupportedEffort { model, effort: bad }) if model == "muse-spark-1.2" && bad == effort)
        );
    }
    for model in [
        "muse-wonder-1.0",
        "muse-ember-1.1",
        "muse-ember-1.0",
        "muse-spark-1.3",
    ] {
        let pin = pin(&[MODEL_FLAG, model, EFFORT_FLAG, "max"]).unwrap();
        assert_eq!((pin.model.as_str(), pin.effort.as_str()), (model, "max"));
    }
}

fn assert_golden_argv(argv: &[String], home: &Path) {
    assert_eq!(
        argv,
        strings(&[
            "/usr/local/bin/muse-bin-1.4.28",
            "exec",
            "--json",
            "--disable-sandbox",
            "--disable-web-tools",
            "--approval-mode",
            "never",
            "--approval-judge",
            "off",
            "--disable-reminders",
            "--contributor-mode",
            "off",
            "-c",
            "telemetry.enabled=false",
            "--no-foreign-personal-context",
            "--model",
            "muse-spark-1.3",
            "--reasoning-effort",
            "low",
            "--prompt-file",
            home.join("prompt").to_str().unwrap()
        ])
    );
}

#[test]
fn muse_launch_golden_with_and_without_grants() {
    let dir = tempfile::tempdir().unwrap();
    let auth = dir.path().join(".config/muse/auth.json");
    fs::create_dir_all(auth.parent().unwrap()).unwrap();
    fs::write(&auth, "{}").unwrap();
    let engine = Path::new("/engine/brokkr");
    let scratch = dir.path().join("scratch");
    let input = json!({"workdir": dir.path(), "scratch_dir": scratch});
    for (tail, command_tail, host_path, expected_path) in [
        (
            &[GRANTS_FLAG, "ls,gh pr view"][..],
            " 'ls' 'gh pr view'",
            Some("/opt/cargo/bin:/usr/bin:/bin"),
            "/opt/cargo/bin:/usr/bin:/bin",
        ),
        (&[][..], "", None, "/usr/bin:/bin"),
        (&[][..], "", Some(""), "/usr/bin:/bin"),
    ] {
        let extra = [&[MODEL_FLAG, "muse-spark-1.3", EFFORT_FLAG, "low"], tail].concat();
        let seat = SeatArgv::parse_for(AdapterKind::Muse, &strings(&extra));
        let ctx = launch_ctx(
            "/usr/local/bin/muse-bin-1.4.28",
            &seat,
            dir.path().to_str().unwrap(),
            &input,
        );
        let plan = Plan::stage_with(
            &ctx,
            Pin::read(&ctx).unwrap(),
            composition(&ctx).unwrap().0,
            None,
            dir.path(),
            engine,
            &|name| {
                (name == "PATH")
                    .then_some(host_path)
                    .flatten()
                    .map(OsString::from)
            },
        )
        .unwrap();
        let home = plan.home.path();
        assert!(home.starts_with(scratch.canonicalize().unwrap()));
        assert_golden_argv(&plan.argv, home);
        assert_eq!(
            plan.env.keys().map(String::as_str).collect::<Vec<_>>(),
            [
                "HOME",
                "LANG",
                "MUSE_NO_AUTO_UPDATE",
                "PATH",
                "TMPDIR",
                "XDG_CACHE_HOME",
                "XDG_CONFIG_HOME",
                "XDG_DATA_HOME",
                "XDG_RUNTIME_DIR",
                "XDG_STATE_HOME",
            ]
        );
        assert_eq!(plan.env["HOME"], home.as_os_str());
        let runtime = home.join("runtime");
        assert_eq!(plan.env["XDG_RUNTIME_DIR"], runtime.as_os_str());
        assert!(runtime.starts_with(scratch.canonicalize().unwrap()));
        assert!(runtime.is_dir());
        assert_eq!(
            fs::metadata(&runtime).unwrap().permissions().mode() & 0o777,
            0o700
        );
        assert_eq!(plan.env["PATH"], expected_path);
        assert_eq!(plan.env["MUSE_NO_AUTO_UPDATE"], "1");
        assert_eq!(fs::read_to_string(home.join("prompt")).unwrap(), ctx.prompt);
        let config = home.join(".config/muse");
        assert_eq!(
            fs::read_link(config.join("auth.json")).unwrap(),
            auth.canonicalize().unwrap()
        );
        let settings: serde_json::Value =
            serde_json::from_slice(&fs::read(config.join("settings.json")).unwrap()).unwrap();
        assert_eq!(
            settings,
            json!({"schema_version":1,"hooks":{"PreToolUse":[{"hooks":[{
                "type":"command","command":format!("'/engine/brokkr' 'driver' 'muse' '--gate' '{}'{command_tail}",home.join("decisions.jsonl").display())
            }]}]}})
        );
    }
}

#[test]
fn unusable_operator_home_refuses_before_reading_credentials() {
    let file = tempfile::NamedTempFile::new().unwrap();
    for (raw, expected) in [
        (None, "unset or empty"),
        (Some(OsString::new()), "unset or empty"),
        (Some(OsString::from("relative/home")), "relative"),
        (
            Some(file.path().as_os_str().to_os_string()),
            "not a directory",
        ),
    ] {
        let error = operator_home(raw).unwrap_err();
        assert!(
            matches!(error, Error::Home(reason) if reason.contains(expected)),
            "{error}"
        );
    }
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        operator_home(Some(dir.path().as_os_str().to_os_string())).unwrap(),
        dir.path()
    );
}

#[test]
fn supplied_empty_relative_or_non_string_scratch_dir_refuses() {
    let dir = tempfile::tempdir().unwrap();
    for input in [
        json!({"scratch_dir": null}),
        json!({"scratch_dir": ""}),
        json!({"scratch_dir": "relative/scratch"}),
        json!({"scratch_dir": 123}),
    ] {
        assert!(matches!(
            open_stage_home(dir.path(), &input),
            Err(Error::Scratch)
        ));
    }
}

#[test]
fn a_worktree_holding_the_temporary_root_refuses_a_private_stage() {
    let refused = open_stage_home(Path::new("/tmp"), &json!({}));
    assert!(
        matches!(&refused, Err(Error::Stage(error))
            if error.to_string() == "the host temporary directory is inside the seat's paths"),
        "{refused:?}"
    );
}

#[test]
fn round10_d3_symlinked_scratch_leaf_and_escape_refuse_and_ordinary_stages() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    let outside = dir.path().join("outside");
    fs::create_dir_all(workspace.join(".brokkr/work")).unwrap();
    fs::create_dir_all(&outside).unwrap();

    // 1. Symlinked .brokkr/work/scratch leaf pointing outside refuses with nothing written there.
    let scratch_link = workspace.join(".brokkr/work/scratch");
    symlink(&outside, &scratch_link).unwrap();
    let input = json!({"workdir": &workspace, "scratch_dir": &scratch_link});
    assert!(matches!(
        open_stage_home(&workspace, &input),
        Err(Error::ScratchEscape)
    ));
    assert!(
        fs::read_dir(&outside).unwrap().next().is_none(),
        "nothing may be staged outside the workspace"
    );

    // 2. Outside workspace, parent traversal, and equal-to-workdir scratch_dir each refuse.
    for bad in [
        outside.join("scratch"),
        workspace.join(".brokkr/work/../outside"),
        workspace.clone(),
    ] {
        let bad_input = json!({"workdir": &workspace, "scratch_dir": bad});
        assert!(matches!(
            open_stage_home(&workspace, &bad_input),
            Err(Error::ScratchEscape)
        ));
    }

    // 3. Removing the symlink restores ordinary staging inside .brokkr/work/scratch with mode 0700.
    fs::remove_file(&scratch_link).unwrap();
    let (canonical_ws, home) = open_stage_home(&workspace, &input).unwrap();
    let expected_scratch = canonical_ws.join(".brokkr/work/scratch");
    assert!(home.path().starts_with(&expected_scratch));
    assert_eq!(
        fs::metadata(home.path()).unwrap().permissions().mode() & 0o777,
        0o700
    );

    // 4. Symlinked workspace root with canonicalized scratch_dir still succeeds.
    let ws_link = dir.path().join("ws-link");
    symlink(&workspace, &ws_link).unwrap();
    let canonical_input = json!({"workdir": &ws_link, "scratch_dir": &expected_scratch});
    let (_, linked_home) = open_stage_home(&ws_link, &canonical_input).unwrap();
    assert!(linked_home.path().starts_with(&expected_scratch));

    // 5. verify_stage_path unlinks the stage dir and refuses if the descriptor path disagrees.
    let scratch_fd = openat(
        CWD,
        &expected_scratch,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .unwrap();
    let probe = "brokkr-muse-probe-mismatch";
    mkdirat(&scratch_fd, probe, Mode::RWXU).unwrap();
    assert!(matches!(
        verify_stage_path(
            &expected_scratch.join(probe),
            &scratch_fd,
            probe,
            &outside.join(probe),
        ),
        Err(Error::ScratchEscape)
    ));
    assert!(!expected_scratch.join(probe).exists());
}

#[test]
fn two_homes_linking_one_login_share_one_lock_and_no_deadline_refuses_at_once() {
    // Another test's fork holds a copy of the lock until its exec.
    if !crate::process::in_its_own_engine("drivers::muse::launch::tests::two_homes_linking_one_login_share_one_lock_and_no_deadline_refuses_at_once") {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let shared = dir.path().join("shared/auth.json");
    fs::create_dir_all(shared.parent().unwrap()).unwrap();
    fs::write(&shared, "{}").unwrap();

    let home_a = dir.path().join("home-a");
    let home_b = dir.path().join("home-b");
    for home in [&home_a, &home_b] {
        let cfg = home.join(".config/muse");
        fs::create_dir_all(&cfg).unwrap();
        symlink(&shared, cfg.join("auth.json")).unwrap();
    }
    let seat = SeatArgv::parse_for(
        AdapterKind::Muse,
        &strings(&[MODEL_FLAG, "muse-spark-1.3", EFFORT_FLAG, "low"]),
    );
    let input = json!({"workdir": dir.path(), "scratch_dir": dir.path().join("scratch")});
    let ctx = launch_ctx("muse", &seat, dir.path().to_str().unwrap(), &input);
    let plan_a = Plan::stage_with(
        &ctx,
        Pin::read(&ctx).unwrap(),
        Vec::new(),
        None,
        &home_a,
        Path::new("/engine/brokkr"),
        &|_| None,
    )
    .unwrap();
    let plan_b = Plan::stage_with(
        &ctx,
        Pin::read(&ctx).unwrap(),
        Vec::new(),
        None,
        &home_b,
        Path::new("/engine/brokkr"),
        &|_| None,
    )
    .unwrap();
    let expected_lock = shared
        .canonicalize()
        .unwrap()
        .parent()
        .unwrap()
        .join(".brokkr-seat.lock");
    assert_eq!(plan_a.lock, expected_lock);
    assert_eq!(plan_b.lock, expected_lock);

    let held = plan_a.lock().unwrap();
    let Err(error) = plan_b.lock() else {
        panic!("expected busy lock");
    };
    assert!(matches!(&error, Error::LockBusy(failed) if failed == &expected_lock));
    assert!(error.to_string().contains(".brokkr-seat.lock"));
    drop(held);
    drop(plan_b.lock().unwrap());
}

#[test]
fn a_second_muse_seat_waits_for_the_login_lock_until_its_deadline() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(".brokkr-seat.lock");
    let held = lock(&path, None).unwrap();
    let end = Instant::now() + Duration::from_millis(45);
    let Err(error) = lock(&path, Some(end)) else {
        panic!("expected lock deadline");
    };
    assert!(Instant::now() >= end);
    assert!(matches!(&error, Error::LockDeadline(failed) if failed == &path));
    assert!(error.to_string().contains(".brokkr-seat.lock"));
    drop(held);
    drop(lock(&path, Some(Instant::now() + Duration::from_secs(2))).unwrap());
}

#[test]
fn passed_deadline_refuses_before_trying_a_free_or_released_lock() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(".brokkr-seat.lock");

    // Free lock with a deadline already past refuses before calling flock.
    let mut attempts = 0usize;
    let past = Instant::now() - Duration::from_millis(1);
    let Err(error) = lock_with(&path, Some(past), &mut |_| {
        attempts += 1;
        Ok(())
    }) else {
        panic!("expected lock deadline");
    };
    assert!(matches!(&error, Error::LockDeadline(failed) if failed == &path));
    assert_eq!(attempts, 0);

    // Holder releases while contender sleeps past its deadline -> refuses without acquiring.
    let held = lock(&path, None).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    let lock_path = path.clone();
    let waiter = std::thread::spawn(move || {
        let end = Instant::now() + Duration::from_millis(15);
        let mut tries = 0usize;
        let outcome = lock_with(&lock_path, Some(end), &mut |fd| {
            tries += 1;
            let result = flock(fd, FlockOperation::NonBlockingLockExclusive);
            let _ = tx.send(());
            result
        });
        (outcome, tries)
    });
    rx.recv().unwrap();
    drop(held);
    let (outcome, tries) = waiter.join().unwrap();
    assert!(matches!(&outcome, Err(Error::LockDeadline(failed)) if failed == &path));
    assert_eq!(tries, 1);

    // Through Plan::stage_with with MUSE_LOCK_DEADLINE (covers lock_deadline).
    let auth = dir.path().join(".config/muse/auth.json");
    fs::create_dir_all(auth.parent().unwrap()).unwrap();
    fs::write(&auth, "{}").unwrap();
    let seat = SeatArgv::parse_for(
        AdapterKind::Muse,
        &strings(&[MODEL_FLAG, "muse-spark-1.3", EFFORT_FLAG, "low"]),
    );
    let stage_deadline = |epoch_ms: u64| {
        let input = json!({
            "workdir": dir.path(),
            "scratch_dir": dir.path().join("scratch"),
            MUSE_LOCK_DEADLINE: epoch_ms,
        });
        let ctx = launch_ctx("muse", &seat, dir.path().to_str().unwrap(), &input);
        Plan::stage_with(
            &ctx,
            Pin::read(&ctx).unwrap(),
            Vec::new(),
            None,
            dir.path(),
            Path::new("/engine/brokkr"),
            &|_| None,
        )
        .unwrap()
    };
    assert!(matches!(
        stage_deadline(1).lock(),
        Err(Error::LockDeadline(_))
    ));
    let future_ms = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64
        + 60_000;
    drop(stage_deadline(future_ms).lock().unwrap());
}

#[test]
fn credential_lock_composition_and_binary_error_paths_refuse() {
    let dir = tempfile::tempdir().unwrap();

    // Missing auth.json and directory auth.json both refuse with Error::Credential.
    let err = resolve_credential(dir.path()).unwrap_err();
    assert!(matches!(
        &err,
        Error::Credential(path) if path == &dir.path().join(".config/muse/auth.json")
    ));
    assert!(err.to_string().contains("run muse login"), "{err}");
    fs::create_dir_all(dir.path().join(".config/muse/auth.json")).unwrap();
    assert!(matches!(
        resolve_credential(dir.path()),
        Err(Error::Credential(_))
    ));

    // Unopenable lock path (missing parent) and non-WOULDBLOCK flock error -> Error::Lock.
    let missing_lock = dir.path().join("no-such-dir/.brokkr-seat.lock");
    assert!(matches!(
        lock(&missing_lock, None),
        Err(Error::Lock { path, source }) if path == missing_lock && source == Errno::NOENT
    ));
    let real_lock = dir.path().join(".brokkr-seat.lock");
    assert!(matches!(
        lock_with(&real_lock, None, &mut |_| Err(Errno::NOLCK)),
        Err(Error::Lock { path, source }) if path == real_lock && source == Errno::NOLCK
    ));

    // Composition refusals: unreadable sealed isolation, boxed MCP servers, managed options,
    // unknown passthrough options, and malformed shell grants.
    let base_extra = [MODEL_FLAG, "muse-spark-1.3", EFFORT_FLAG, "low"];
    let seat = SeatArgv::parse_for(AdapterKind::Muse, &strings(&base_extra));
    let bad_sealed = json!({ crate::native_controls::SERVING_INPUTS: "not-an-object" });
    assert!(matches!(
        composition(&launch_ctx("muse", &seat, ".", &bad_sealed)),
        Err(Error::Isolation(McpRefusal::Unreadable))
    ));

    let mut boxed = crate::native_controls::SealedServing::default();
    boxed.isolation.servers = SealedServers::Hands;
    let boxed_input = json!({ crate::native_controls::SERVING_INPUTS: boxed.value() });
    assert!(matches!(
        composition(&launch_ctx("muse", &seat, ".", &boxed_input)),
        Err(Error::Isolation(McpRefusal::NotSealed { provider: "muse" }))
    ));

    let mut unboxed = crate::native_controls::SealedServing::default();
    unboxed.isolation.servers = SealedServers::Empty;
    unboxed.isolation.cold = crate::native_controls::SealedAssessment::Measured;
    let unboxed_input = json!({ crate::native_controls::SERVING_INPUTS: unboxed.value() });
    assert!(composition(&launch_ctx("muse", &seat, ".", &unboxed_input))
        .unwrap()
        .0
        .is_empty());

    let managed_input = json!({
        "native_controls": {
            "inventory": "known",
            "provider": "muse",
            "harness": "muse",
            "on": [],
            "off": [],
            "argv": ["--approve"],
            "guards": [],
        },
        "launch_arguments": {
            "authored": strings(&base_extra),
            "managed": [],
        }
    });
    assert!(matches!(
        composition(&launch_ctx("muse", &seat, ".", &managed_input)),
        Err(Error::Options(text)) if text == "--approve"
    ));

    let bad_opt_seat = SeatArgv::parse_for(
        AdapterKind::Muse,
        &strings(&[
            MODEL_FLAG,
            "muse-spark-1.3",
            EFFORT_FLAG,
            "low",
            "--preset",
            "miniswe",
        ]),
    );
    assert!(matches!(
        composition(&launch_ctx("muse", &bad_opt_seat, ".", &json!({}))),
        Err(Error::Options(text)) if text == "--preset miniswe"
    ));

    let bad_grant_seat = SeatArgv::parse_for(
        AdapterKind::Muse,
        &strings(&[
            MODEL_FLAG,
            "muse-spark-1.3",
            EFFORT_FLAG,
            "low",
            GRANTS_FLAG,
            "ls ;",
        ]),
    );
    assert!(matches!(
        composition(&launch_ctx("muse", &bad_grant_seat, ".", &json!({}))),
        Err(Error::Grant(text)) if text == "ls ;"
    ));

    // Binary resolution without BROKKR_MUSE_BIN set falls back to declared or default.
    assert_eq!(binary(&[]).unwrap(), "muse");
    assert_eq!(
        binary(&strings(&[MUSE_BINARY_FLAG, "/opt/muse-bin-1.4.28"])).unwrap(),
        "/opt/muse-bin-1.4.28"
    );
}

#[test]
fn login_lock_unlocks_only_when_tree_is_confirmed_settled() {
    // Another test's fork holds a copy of the lock until its exec.
    if !crate::process::in_its_own_engine(
        "drivers::muse::launch::tests::login_lock_unlocks_only_when_tree_is_confirmed_settled",
    ) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(".brokkr-seat.lock");

    // Unsettled: closing the driver fd keeps the OFD locked while an inherited copy lives.
    let guard = lock(&path, None).unwrap();
    let inherited = guard.as_fd().try_clone_to_owned().unwrap();
    guard.release(false);
    drop(guard);
    assert!(matches!(lock(&path, None), Err(Error::LockBusy(_))));
    drop(inherited);

    // Settled: unlocking releases the OFD immediately even if another handle shares it.
    let guard = lock(&path, None).unwrap();
    let dup = guard.as_fd().try_clone_to_owned().unwrap();
    guard.release(true);
    let reacquired = lock(&path, None).unwrap();
    drop(reacquired);
    drop(guard);
    drop(dup);
}

#[test]
fn stage_home_writes_through_validated_descriptor_ignoring_replaced_scratch_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let workspace = dir.path().join("workspace");
    let scratch = workspace.join(".brokkr/work/scratch");
    let moved = dir.path().join("scratch-moved");
    let outside = dir.path().join("outside");
    let auth = dir.path().join("operator-auth.json");
    fs::create_dir_all(&workspace).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(&auth, r#"{"access_token":"tok"}"#).unwrap();

    let input = json!({"workdir": &workspace, "scratch_dir": &scratch});
    let (_, mut home) = open_stage_home(&workspace, &input).unwrap();
    let stage_name = home.path().file_name().unwrap().to_owned();

    // Simulate a concurrent writer moving the scratch dir and planting a symlink
    // to an outside directory at the original path between validation and staging.
    fs::rename(&scratch, &moved).unwrap();
    let outside_stage = outside.join(&stage_name);
    fs::create_dir_all(&outside_stage).unwrap();
    let sentinel = outside_stage.join("keep.txt");
    fs::write(&sentinel, "untouched").unwrap();
    symlink(&outside, &scratch).unwrap();

    let (prompt, _) = stage_home(
        &mut home,
        &auth,
        Some(Path::new("/engine/brokkr")),
        &[],
        "secret prompt",
    )
    .unwrap();
    assert_eq!(prompt, home.path().join("prompt"));

    // Every staged file and XDG directory landed inside the validated descriptor's real directory.
    let real_stage = moved.join(&stage_name);
    let unrelated = moved.join("unrelated.txt");
    fs::write(&unrelated, "keep-me").unwrap();
    assert_eq!(
        fs::read_link(real_stage.join(".config/muse/auth.json")).unwrap(),
        auth
    );
    assert!(real_stage.join(".config/muse/settings.json").is_file());
    assert_eq!(
        fs::read_to_string(real_stage.join("prompt")).unwrap(),
        "secret prompt"
    );
    assert!(real_stage.join("decisions.jsonl").is_file());
    assert!(real_stage.join(".local/share").is_dir());
    assert!(real_stage.join(".local/state").is_dir());
    assert!(real_stage.join(".cache").is_dir());
    assert!(real_stage.join("tmp").is_dir());
    let runtime_mode = fs::metadata(real_stage.join("runtime"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(runtime_mode, 0o700);

    // Dropping `home` removes only the owned staging directory via held descriptors,
    // without following the planted symlink or deleting unrelated entries.
    drop(home);
    assert!(
        !real_stage.exists(),
        "owned stage directory under moved scratch must be cleaned up on drop"
    );
    assert_eq!(fs::read_to_string(&unrelated).unwrap(), "keep-me");
    assert_eq!(fs::read_to_string(&sentinel).unwrap(), "untouched");
    let entries: Vec<_> = fs::read_dir(&outside_stage)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(
        entries,
        vec![OsString::from("keep.txt")],
        "staging and drop through a symlinked replacement must never touch outside the workspace"
    );
}
