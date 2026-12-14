use std::fs;
use std::process::Command;

use super::*;

#[test]
fn load_container_profile_defaults_when_absent_and_merges_host_and_realm() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    let xdg = dir.path().join("xdg");
    fs::create_dir_all(&ws).unwrap();

    let empty = load_container_profile(&ws, Some(&xdg), None).unwrap();
    assert!(empty.env_allowlist.is_empty());
    assert!(!empty.workspace_scratch());

    fs::create_dir_all(xdg.join("brokkr")).unwrap();
    fs::write(
        xdg.join("brokkr/container.json"),
        r#"{"env_allowlist":{"proxy":["HTTPS_PROXY"]},"workspace_scratch":false}"#,
    )
    .unwrap();
    fs::create_dir_all(ws.join(".brokkr")).unwrap();
    fs::write(
        ws.join(".brokkr/container.json"),
        r#"{"env_allowlist":{"harness_homes":["CODEX_HOME"]},"workspace_scratch":true}"#,
    )
    .unwrap();

    let merged = load_container_profile(&ws, Some(&xdg), None).unwrap();
    assert_eq!(merged.env_allowlist.proxy, vec!["HTTPS_PROXY"]);
    assert_eq!(merged.env_allowlist.harness_homes, vec!["CODEX_HOME"]);
    assert!(merged.workspace_scratch());
}

#[test]
fn load_container_profile_fails_closed_on_disallowed_variable() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    fs::create_dir_all(ws.join(".brokkr")).unwrap();
    fs::write(
        ws.join(".brokkr/container.json"),
        r#"{"env_allowlist":{"proxy":["GH_TOKEN"]}}"#,
    )
    .unwrap();

    let err = load_container_profile(&ws, None, None).unwrap_err();
    assert!(matches!(
        err,
        ContainerLoadError::Invalid(ContainerProfileError::DisallowedProxyVar { ref name })
        if name == "GH_TOKEN"
    ));
}

#[test]
fn ensure_workspace_work_dir_is_gitignored_even_with_untracked_files_all() {
    let dir = tempfile::tempdir().unwrap();
    let status = Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir.path())
        .status()
        .unwrap();
    assert!(status.success());

    // Pre-existing `.brokkr/work/.gitignore` with a negation rule (`*\n!result.json\n`)
    // must be strictly rewritten to `*\n` so result JSON files never leak into `git status`.
    let pre = dir.path().join(".brokkr/work");
    fs::create_dir_all(&pre).unwrap();
    fs::write(pre.join(".gitignore"), "*\n!result.json\n").unwrap();

    let work = ensure_workspace_work_dir(dir.path()).unwrap();
    assert_eq!(fs::read_to_string(work.join(".gitignore")).unwrap(), "*\n");
    fs::write(work.join("result.json"), "{}").unwrap();
    fs::create_dir_all(work.join("results")).unwrap();
    fs::write(work.join("results/r.json"), "{}").unwrap();
    fs::write(work.join("prompt.md"), "hello").unwrap();

    let out = Command::new("git")
        .args(["status", "--porcelain", "--untracked-files=all"])
        .current_dir(dir.path())
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(
        out.stdout.is_empty(),
        "expected clean git status, got: {}",
        String::from_utf8_lossy(&out.stdout)
    );
}

fn take_ro_snapshot(workdir: &Path) -> Result<WorkspaceSnapshot, SnapshotError> {
    snapshot_for_ro_guard(workdir.to_path_buf(), Vec::new(), None)?.before
}

#[test]
fn ro_tree_defect_encodes_typed_gate_changed_tree_and_unreadable_states() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("a.rs"), "fn a() {}\n").unwrap();

    // Clean snapshot produces no defect.
    let before = take_ro_snapshot(dir.path());
    let after = take_ro_snapshot(dir.path());
    assert_eq!(encode_ro_tree_defect(before, after), None);

    // Mutated workspace encodes typed GATE-CHANGED-TREE evidence.
    let before = take_ro_snapshot(dir.path());
    fs::write(dir.path().join("a.rs"), "fn a() { panic!() }\n").unwrap();
    let after = take_ro_snapshot(dir.path());
    let defect = encode_ro_tree_defect(before, after).expect("mutation must report defect");
    assert_eq!(
        defect,
        r#"GATE-CHANGED-TREE {"omitted":0,"paths":["a.rs"]}"#
    );

    // Unreadable start/end/both fail closed as GATE-CHANGED-TREE.
    let missing = dir.path().join("missing");
    assert_eq!(
        check_ro_guard(snapshot_for_ro_guard(missing.clone(), Vec::new(), None)).as_deref(),
        Some(r#"GATE-CHANGED-TREE {"end_unreadable":false,"start_unreadable":true}"#)
    );
    let err_start = take_ro_snapshot(&missing);
    let ok_end = take_ro_snapshot(dir.path());
    assert_eq!(
        encode_ro_tree_defect(err_start, ok_end).as_deref(),
        Some(r#"GATE-CHANGED-TREE {"end_unreadable":false,"start_unreadable":true}"#)
    );
    let ok_start = take_ro_snapshot(dir.path());
    let err_end = take_ro_snapshot(&missing);
    assert_eq!(
        encode_ro_tree_defect(ok_start, err_end).as_deref(),
        Some(r#"GATE-CHANGED-TREE {"end_unreadable":true,"start_unreadable":false}"#)
    );
    assert_eq!(
        encode_ro_tree_defect(take_ro_snapshot(&missing), take_ro_snapshot(&missing)).as_deref(),
        Some(r#"GATE-CHANGED-TREE {"end_unreadable":true,"start_unreadable":true}"#)
    );
}

#[test]
fn container_profile_paths_unreadable_and_idempotent_work_gitignore() {
    let dir = tempfile::tempdir().unwrap();
    let ws = dir.path().join("ws");
    let home = dir.path().join("home");
    fs::create_dir_all(&ws).unwrap();
    fs::create_dir_all(home.join(".config/brokkr")).unwrap();

    // host_container_profile_path: XDG wins, else HOME, else None (empty ignored).
    assert_eq!(host_container_profile_path(None, None), None);
    assert_eq!(
        host_container_profile_path(Some(Path::new("")), Some(Path::new(""))),
        None
    );
    assert_eq!(
        host_container_profile_path(None, Some(&home)),
        Some(home.join(".config/brokkr/container.json"))
    );

    // Unreadable profile (directory at container.json) fails closed as Unreadable.
    fs::create_dir_all(ws.join(".brokkr/container.json")).unwrap();
    let err = load_container_profile(&ws, None, None).unwrap_err();
    assert!(
        matches!(err, ContainerLoadError::Unreadable { .. }),
        "{err}"
    );
    fs::remove_dir(ws.join(".brokkr/container.json")).unwrap();

    // Second call to ensure_workspace_work_dir hits the already-`*\n` branch.
    let work = ensure_workspace_work_dir(&ws).unwrap();
    let work_again = ensure_workspace_work_dir(&ws).unwrap();
    assert_eq!(work, work_again);
    assert_eq!(fs::read_to_string(work.join(".gitignore")).unwrap(), "*\n");

    // sealed_container returns None outside Container and Some inside Container.
    let state = ContainerState::default();
    assert!(state.sealed_container(Boundary::Namespace, &ws).is_none());
    assert!(state.sealed_container(Boundary::Container, &ws).is_some());
}

#[test]
fn manifest_boundary_and_unsealed_container_serve_guard_cover_all_branches() {
    let make = |event_type, payload| {
        crate::envelope_builder::EnvelopeBuilder::new(event_type, payload)
            .at("2026-12-06T00:00:00Z")
            .hash("a".repeat(64))
            .build()
    };
    assert_eq!(manifest_boundary(&[]), HandsBoundary::Namespace);
    assert_eq!(
        manifest_boundary(&[make(
            brokkr_core::EventType::PhaseEntered,
            serde_json::json!({"phase": "work"}),
        )]),
        HandsBoundary::Namespace
    );
    assert_eq!(
        manifest_boundary(&[make(
            brokkr_core::EventType::RunStarted,
            serde_json::json!({"manifest": {"boundary": {"work": "namespace"}}}),
        )]),
        HandsBoundary::Namespace
    );
    assert_eq!(
        manifest_boundary(&[make(
            brokkr_core::EventType::RunStarted,
            serde_json::json!({"manifest": {"boundary": {"work": "container"}}}),
        )]),
        HandsBoundary::Container
    );
    assert_eq!(
        manifest_boundary(&[make(
            brokkr_core::EventType::RunStarted,
            serde_json::json!({
                "manifest": {
                    "realms": {
                        "realm": "app",
                        "map": {"realms": [
                            {"name": "other", "boundary": "container"},
                            {"name": "app", "boundary": "namespace"}
                        ]}
                    }
                }
            }),
        )]),
        HandsBoundary::Namespace
    );
    assert_eq!(
        manifest_boundary(&[make(
            brokkr_core::EventType::RunStarted,
            serde_json::json!({
                "manifest": {
                    "realms": {
                        "realm": "app",
                        "map": {"realms": [
                            {"name": "app", "boundary": "container"}
                        ]}
                    }
                }
            }),
        )]),
        HandsBoundary::Container
    );

    let mut refusal = None;
    refuse_unsealed_container_serve(&serde_json::json!({}), &mut refusal);
    assert!(refusal.is_none());
    refuse_unsealed_container_serve(
        &serde_json::json!({ brokkr_hands::hands::CONTAINER_SERVE: {} }),
        &mut refusal,
    );
    assert!(
        refusal
            .as_deref()
            .unwrap_or("")
            .contains("sealed container options"),
        "{refusal:?}"
    );
}

fn compile_minimal_container_bundle(dir: &Path) -> crate::Bundle {
    let bundle_dir = dir.join("bundle");
    fs::create_dir_all(bundle_dir.join("roles")).unwrap();
    fs::write(bundle_dir.join("roles/seat.md"), "# Seat\n").unwrap();
    fs::write(
        bundle_dir.join("policy.json"),
        r#"{
          "schema": "forge.phase-machine/v1",
          "phases": ["work", "review", "done", "stop"],
          "initial": "work",
          "terminal": ["done", "stop"],
          "rules": [
            {"id": "W", "from": "work", "result": "ok", "next": "review", "reason": "ok"},
            {"id": "R-OK", "from": "review", "result": "clean", "next": "done", "reason": "clean"},
            {"id": "R-STOP", "from": "review", "result": "residual", "next": "stop", "severity": "hard", "reason": "hold"}
          ]
        }"#,
    )
    .unwrap();
    fs::write(
        bundle_dir.join("bundle.json"),
        serde_json::json!({
            "name": "ct-unit",
            "policy": "policy.json",
            "seats": {
                "work": {
                    "class": "work",
                    "results": ["ok"],
                    "role": "roles/seat.md",
                    "driver": {"command": ["true"]}
                },
                "review": {
                    "class": "gate",
                    "results": ["clean", "residual"],
                    "role": "roles/seat.md",
                    "driver": {"command": ["{brokkr}", "driver", "exec", "--", "true"]},
                    "hands": "workspace"
                }
            }
        })
        .to_string(),
    )
    .unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    crate::Bundle::compile_with(&bundle_dir, &root.join("agents"), &root.join("adapters")).unwrap()
}

fn make_test_member(role: &Path, name: &str, class: SeatClass) -> PanelMember {
    PanelMember {
        name: name.to_string(),
        role_path: role.to_path_buf(),
        command: vec!["true".into()],
        candidates: Vec::new(),
        written: vec!["true".into()],
        class,
        law: crate::bundle::MemberLaw::open(),
    }
}

fn make_test_step(name: &str, body: StepBody) -> crate::bundle::SequenceStep {
    crate::bundle::SequenceStep {
        name: name.into(),
        class: SeatClass::Work,
        results: vec!["ok".into()],
        body,
        ends_on: Vec::new(),
        hard_results: Vec::new(),
        residual: brokkr_core::findings::ResidualPair::declared_in::<&str>(&[]),
        declares_change: false,
    }
}

#[test]
fn container_mixed_panel_detection_covers_select_cases_default_and_sequence() {
    use std::collections::BTreeMap;

    use crate::bundle::{Aggregate, DialectExecution};

    let dir = tempfile::tempdir().unwrap();
    let base_bundle = compile_minimal_container_bundle(dir.path());
    let role = dir.path().join("bundle/roles/seat.md");
    let mixed = vec![
        make_test_member(&role, "ro", SeatClass::Gate),
        make_test_member(&role, "rw", SeatClass::Work),
    ];
    let all_ro = vec![make_test_member(&role, "ro", SeatClass::Gate)];

    let mut b_case = base_bundle.clone();
    let mut cases = BTreeMap::new();
    cases.insert(
        "fast".to_string(),
        SeatBody::Invocation(Invocation::Panel {
            members: mixed.clone(),
            aggregate: Aggregate::ReviewPanel,
        }),
    );
    b_case.seats.get_mut("work").unwrap().body = SeatBody::Select {
        cases,
        default: None,
    };
    assert_eq!(
        find_mixed_container_panel(&b_case).unwrap().site,
        "work:fast"
    );

    let mut b_default = base_bundle.clone();
    b_default.seats.get_mut("work").unwrap().body = SeatBody::Select {
        cases: BTreeMap::new(),
        default: Some(Box::new(SeatBody::Invocation(Invocation::Panel {
            members: mixed,
            aggregate: Aggregate::ReviewPanel,
        }))),
    };
    assert_eq!(
        find_mixed_container_panel(&b_default).unwrap().site,
        "work:default"
    );

    let mut b_clean = base_bundle;
    let mut clean_cases = BTreeMap::new();
    clean_cases.insert(
        "clean".to_string(),
        SeatBody::Sequence {
            steps: vec![
                make_test_step(
                    "s1",
                    StepBody::Dialect {
                        execution: DialectExecution {
                            argv: Vec::new(),
                            state: None,
                        },
                    },
                ),
                make_test_step(
                    "s2",
                    StepBody::Invocation(Invocation::Panel {
                        members: all_ro,
                        aggregate: Aggregate::ReviewPanel,
                    }),
                ),
            ],
        },
    );
    b_clean.seats.get_mut("work").unwrap().body = SeatBody::Select {
        cases: clean_cases,
        default: None,
    };
    assert_eq!(find_mixed_container_panel(&b_clean), None);
}

#[test]
fn container_step_and_body_read_only_cover_all_arms_across_boundaries() {
    use crate::bundle::{Aggregate, DialectExecution};
    use brokkr_protocol::native_controls::Access;

    let dir = tempfile::tempdir().unwrap();
    let base_bundle = compile_minimal_container_bundle(dir.path());
    let role = dir.path().join("bundle/roles/seat.md");
    let single_step = StepBody::Invocation(Invocation::Single {
        role_path: role.clone(),
        command: vec!["true".into()],
        candidates: Vec::new(),
        written: vec!["true".into()],
        class: (),
    });
    let dialect_step = StepBody::Dialect {
        execution: DialectExecution {
            argv: Vec::new(),
            state: None,
        },
    };
    let ro_panel = StepBody::Invocation(Invocation::Panel {
        members: vec![make_test_member(&role, "ro", SeatClass::Gate)],
        aggregate: Aggregate::ReviewPanel,
    });
    let rw_panel = StepBody::Invocation(Invocation::Panel {
        members: vec![make_test_member(&role, "rw", SeatClass::Work)],
        aggregate: Aggregate::ReviewPanel,
    });
    let mixed_panel = StepBody::Invocation(Invocation::Panel {
        members: vec![
            make_test_member(&role, "ro", SeatClass::Gate),
            make_test_member(&role, "rw", SeatClass::Work),
        ],
        aggregate: Aggregate::ReviewPanel,
    });

    let ns_store = brokkr_store::Store::open(&dir.path().join("ns.db")).unwrap();
    let ns_engine = crate::Engine::start(ns_store, base_bundle.clone(), "ns", None).unwrap();
    assert!(!ns_engine.container_step_is_read_only(true, "work:s1", &single_step));
    assert!(!ns_engine
        .container_body_read_only(&ExecutableBody::Sequence { steps: &[] }, "work", false)
        .unwrap());

    let mut ct_bundle = base_bundle;
    let mut ro_facts = ct_bundle.sites.get("work").unwrap().clone();
    ro_facts.access = Some(Access::ReadOnly);
    ct_bundle.sites.insert("work:ro-single".into(), ro_facts);
    let ct_store = brokkr_store::Store::open(&dir.path().join("ct.db")).unwrap();
    let mut ct_engine = crate::Engine::start(ct_store, ct_bundle, "ct", None).unwrap();
    ct_engine.boundary = Boundary::Container;

    assert!(ct_engine.container_step_is_read_only(true, "work:gate", &single_step));
    assert!(ct_engine.container_step_is_read_only(false, "work:ro-single", &single_step));
    assert!(!ct_engine.container_step_is_read_only(false, "work:rw-single", &single_step));
    assert!(ct_engine.container_step_is_read_only(false, "work:p", &ro_panel));
    assert!(!ct_engine.container_step_is_read_only(false, "work:p", &rw_panel));
    assert!(ct_engine.container_step_is_read_only(false, "work:p", &mixed_panel));
    assert!(!ct_engine.container_step_is_read_only(false, "work:d", &dialect_step));

    let clean_seq = vec![
        make_test_step("d", dialect_step),
        make_test_step("p", ro_panel),
    ];
    assert!(!ct_engine
        .container_body_read_only(
            &ExecutableBody::Sequence { steps: &clean_seq },
            "work",
            false
        )
        .unwrap());
}

#[test]
fn hands_boundary_maps_every_boundary_variant_exhaustively() {
    assert_eq!(
        hands_boundary(Boundary::Container),
        HandsBoundary::Container
    );
    for other in [
        Boundary::Namespace,
        Boundary::Seatbelt,
        Boundary::Harness,
        Boundary::Open,
    ] {
        assert_eq!(hands_boundary(other), HandsBoundary::Namespace);
    }
}

#[test]
fn dispatch_fails_closed_when_workspace_work_gitignore_cannot_be_written() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(repo.join(".brokkr/work/.gitignore")).unwrap();

    // Direct helper rejects a directory sitting at `.brokkr/work/.gitignore`.
    let err = ensure_workspace_work_dir(&repo).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::IsADirectory);

    let bundle = compile_minimal_container_bundle(dir.path());
    let store = brokkr_store::Store::open(&dir.path().join("fail.db")).unwrap();
    let mut engine =
        crate::Engine::start(store, bundle, "gitignore-fail", Some(repo.clone())).unwrap();
    engine.boundary = Boundary::Container;
    engine.set_container_profile(
        ContainerProfile::parse(
            "test",
            r#"{"workspace_scratch":true,"network_isolated":true}"#,
        )
        .unwrap(),
    );

    // `ensure_results_dir` propagates the failure instead of discarding it.
    let dir_err = engine.ensure_results_dir().unwrap_err();
    assert_eq!(dir_err.kind(), std::io::ErrorKind::IsADirectory);

    // Driving dispatch parks fail-closed instead of running the seat and writing unignored files.
    let end = engine.drive().unwrap();
    assert!(matches!(
        end.state.run,
        brokkr_core::fold::Run::AwaitingOperator { .. }
    ));
    let events = engine.store.load(&engine.run_id).unwrap();
    let parked = events
        .iter()
        .find(|ev| ev.event_type == brokkr_core::EventType::RunParked)
        .expect("RunParked event");
    let reason = parked.payload["reason"].as_str().unwrap_or("");
    assert!(
        reason.contains("workspace scratch/results directory preparation failed")
            && reason.contains(".brokkr/work/.gitignore"),
        "expected fail-closed parking reason naming .brokkr/work/.gitignore, got: {reason}"
    );
    assert!(
        !events
            .iter()
            .any(|ev| ev.event_type == brokkr_core::EventType::EffectStarted),
        "dispatch must not start the seat when .brokkr/work/.gitignore fails"
    );
}

#[test]
fn workspace_scratch_requires_run_local_directory_only_under_container() {
    use crate::engine::boxed::Unrooted;

    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    let bundle = compile_minimal_container_bundle(dir.path());
    let store = brokkr_store::Store::open(&dir.path().join("run.db")).unwrap();
    let mut engine = crate::Engine::start(store, bundle, "scratch", Some(repo.clone())).unwrap();
    engine.set_container_profile(ContainerProfile {
        workspace_scratch: Some(true),
        ..Default::default()
    });
    let run_local = engine.run_local();
    fs::write(&run_local, "occupied").unwrap();
    let results = repo.join(".brokkr/work/results");

    engine.boundary = Boundary::Container;
    let err = engine.ensure_results_dir().unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::Other);
    assert_eq!(
        err.get_ref().and_then(|err| err.downcast_ref::<Unrooted>()),
        Some(&Unrooted::Unmade(
            run_local,
            std::io::ErrorKind::AlreadyExists
        ))
    );
    assert!(!results.exists());

    engine.boundary = Boundary::Namespace;
    engine.ensure_results_dir().unwrap();
    assert!(results.is_dir());
}

#[test]
fn encode_ro_tree_defect_reports_gate_changed_tree_for_real_git_worktree_head_file() {
    let dir = tempfile::tempdir().unwrap();
    let main_repo = dir.path().join("main");
    let wt = dir.path().join("wt");
    std::fs::create_dir_all(&main_repo).unwrap();
    let _ = crate::engine::tests::git_commit(&main_repo, "init");
    let wt_status = std::process::Command::new("git")
        .args(["worktree", "add", "-q", "-b", "wt-branch"])
        .arg(&wt)
        .current_dir(&main_repo)
        .status()
        .unwrap();
    assert!(wt_status.success());
    std::fs::create_dir_all(wt.join(".git-worktree")).unwrap();
    std::fs::write(wt.join(".git-worktree/HEAD"), "tracked-v1\n").unwrap();
    let before = take_ro_snapshot(&wt);
    std::fs::write(wt.join(".git-worktree/HEAD"), "tracked-v2\n").unwrap();
    let after = take_ro_snapshot(&wt);
    let defect = encode_ro_tree_defect(before, after)
        .expect("mutating real .git-worktree/HEAD must emit GATE-CHANGED-TREE");
    assert!(
        defect.contains("GATE-CHANGED-TREE") && defect.contains(".git-worktree/HEAD"),
        "expected GATE-CHANGED-TREE naming .git-worktree/HEAD, got: {defect}"
    );
}

#[test]
fn ensure_workspace_work_dir_refuses_symlink_and_fifo_gitignore_without_blocking() {
    use std::os::unix::fs::symlink;
    use std::time::{Duration, Instant};

    let dir = tempfile::tempdir().unwrap();

    // (a) Symlink at `.brokkr/work/.gitignore` pointing to a regular file containing `*\n`
    // MUST be refused on both read and write, naming the failing path.
    let sym_repo = dir.path().join("sym-repo");
    let target = dir.path().join("real-gitignore");
    std::fs::write(&target, "*\n").unwrap();
    std::fs::create_dir_all(sym_repo.join(".brokkr/work")).unwrap();
    let sym_ignore = sym_repo.join(".brokkr/work/.gitignore");
    symlink(&target, &sym_ignore).unwrap();

    let sym_err = ensure_workspace_work_dir(&sym_repo).unwrap_err();
    assert!(
        sym_err.to_string().contains(".brokkr/work/.gitignore"),
        "symlink refusal must include failing path, got: {sym_err}"
    );
    let sym_work_fd = open_dir(sym_ignore.parent().unwrap()).unwrap();
    let write_sym_err = write_checked_gitignore(&sym_work_fd, &sym_ignore).unwrap_err();
    assert!(
        write_sym_err
            .to_string()
            .contains(".brokkr/work/.gitignore"),
        "write symlink refusal must include failing path, got: {write_sym_err}"
    );

    // (b) FIFO at `.brokkr/work/.gitignore` with no writer MUST be refused promptly
    // without blocking, naming the failing path.
    let fifo_repo = dir.path().join("fifo-repo");
    std::fs::create_dir_all(fifo_repo.join(".brokkr/work")).unwrap();
    let fifo_ignore = fifo_repo.join(".brokkr/work/.gitignore");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo_ignore)
        .status()
        .unwrap();
    assert!(status.success(), "mkfifo failed");

    let started = Instant::now();
    let fifo_err = ensure_workspace_work_dir(&fifo_repo).unwrap_err();
    let elapsed = started.elapsed();
    assert!(
        elapsed < Duration::from_secs(2),
        "FIFO .gitignore must fail promptly without blocking (took {elapsed:?})"
    );
    assert_eq!(fifo_err.kind(), std::io::ErrorKind::InvalidInput);
    assert!(
        fifo_err.to_string().contains(".brokkr/work/.gitignore"),
        "FIFO refusal must include failing path, got: {fifo_err}"
    );
    let fifo_work_fd = open_dir(fifo_ignore.parent().unwrap()).unwrap();
    let write_fifo_err = write_checked_gitignore(&fifo_work_fd, &fifo_ignore).unwrap_err();
    assert!(
        write_fifo_err
            .to_string()
            .contains(".brokkr/work/.gitignore"),
        "write FIFO refusal must include failing path, got: {write_fifo_err}"
    );
}

#[test]
fn ensure_workspace_work_dir_replaces_gitignore_atomically_and_propagates_mkdirat_errors() {
    use std::os::unix::fs::MetadataExt;
    let dir = tempfile::tempdir().unwrap();
    let tampered_repo = dir.path().join("tampered-repo");
    std::fs::create_dir_all(tampered_repo.join(".brokkr/work")).unwrap();
    let tampered_ignore = tampered_repo.join(".brokkr/work/.gitignore");
    std::fs::write(&tampered_ignore, "*\n!leak.txt\n").unwrap();
    let old_file = std::fs::File::open(&tampered_ignore).unwrap();
    let old_ino = old_file.metadata().unwrap().ino();
    ensure_workspace_work_dir(&tampered_repo).unwrap();
    assert_eq!(std::fs::read_to_string(&tampered_ignore).unwrap(), "*\n");
    let new_ino = std::fs::symlink_metadata(&tampered_ignore).unwrap().ino();
    assert_ne!(
        old_ino, new_ino,
        ".gitignore rewrite must replace via renameat rather than mutating the old inode in place"
    );
    drop(old_file);

    // (d) Temp-file failure (write or rename) removes the sibling temp file cleanly and attaches path.
    let work_dir = tampered_repo.join(".brokkr/work");
    let work_fd = open_dir(&work_dir).unwrap();
    let write_fail = replace_gitignore_atomically(
        &work_fd,
        ".gitignore.tmp.write-fail",
        &tampered_ignore,
        |_| Err(std::io::Error::other("disk full")),
        |_, _| unreachable!("rename must not run when write fails"),
    )
    .unwrap_err();
    assert!(write_fail.to_string().contains(".brokkr/work/.gitignore"));
    assert!(!work_dir.join(".gitignore.tmp.write-fail").exists());

    let rename_fail = replace_gitignore_atomically(
        &work_fd,
        ".gitignore.tmp.rename-fail",
        &tampered_ignore,
        |_| Ok(()),
        |_, _| Err(std::io::Error::other("rename refused")),
    )
    .unwrap_err();
    assert!(rename_fail.to_string().contains(".brokkr/work/.gitignore"));
    assert!(!work_dir.join(".gitignore.tmp.rename-fail").exists());

    // Pre-existing temp name fails with AlreadyExists (O_EXCL) without clobbering it.
    let collision = work_dir.join(".gitignore.tmp.collide");
    std::fs::write(&collision, "keep").unwrap();
    let collide_err = replace_gitignore_atomically(
        &work_fd,
        ".gitignore.tmp.collide",
        &tampered_ignore,
        |_| unreachable!(),
        |_, _| unreachable!(),
    )
    .unwrap_err();
    assert_eq!(collide_err.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read_to_string(&collision).unwrap(), "keep");

    // (e) `ensure_subdir` rejects regular file at `.brokkr` (`EEXIST` -> `ENOTDIR`) and propagates
    // non-`EEXIST` `mkdirat` errors (e.g. `PermissionDenied` on a read-only parent when non-root).
    let file_brokkr = dir.path().join("file-brokkr");
    std::fs::create_dir_all(&file_brokkr).unwrap();
    std::fs::write(file_brokkr.join(".brokkr"), "not a dir").unwrap();
    let file_err = ensure_workspace_work_dir(&file_brokkr).unwrap_err();
    assert!(file_err.to_string().contains(".brokkr"));

    if rustix::process::geteuid().as_raw() != 0 {
        use std::os::unix::fs::PermissionsExt;
        let ro_repo = dir.path().join("ro-repo");
        std::fs::create_dir_all(&ro_repo).unwrap();
        std::fs::set_permissions(&ro_repo, std::fs::Permissions::from_mode(0o555)).unwrap();
        let ro_err = ensure_workspace_work_dir(&ro_repo).unwrap_err();
        std::fs::set_permissions(&ro_repo, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            ro_err.kind(),
            std::io::ErrorKind::PermissionDenied,
            "mkdirat EACCES must propagate instead of collapsing to NotFound: {ro_err}"
        );
        assert!(ro_err.to_string().contains(".brokkr"));
    }
}

#[test]
fn ensure_workspace_work_dir_refuses_symlinked_ancestors_and_hardlinked_gitignore() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();

    // (a1) `.brokkr` as a symlink to a sibling directory -> refused, sibling untouched.
    let sym_brokkr_repo = dir.path().join("sym-brokkr-repo");
    let sibling_a = dir.path().join("sibling-a");
    std::fs::create_dir_all(&sym_brokkr_repo).unwrap();
    std::fs::create_dir_all(&sibling_a).unwrap();
    symlink(&sibling_a, sym_brokkr_repo.join(".brokkr")).unwrap();
    let err = ensure_workspace_work_dir(&sym_brokkr_repo).unwrap_err();
    assert!(
        err.to_string().contains(".brokkr"),
        "symlinked .brokkr refusal must name path, got: {err}"
    );
    assert!(
        !sibling_a.join("work").exists(),
        "sibling directory behind symlinked .brokkr must remain untouched"
    );

    // (a2) `.brokkr/work` as a symlink to a sibling directory -> refused, sibling untouched.
    let sym_work_repo = dir.path().join("sym-work-repo");
    let sibling_b = dir.path().join("sibling-b");
    std::fs::create_dir_all(sym_work_repo.join(".brokkr")).unwrap();
    std::fs::create_dir_all(&sibling_b).unwrap();
    symlink(&sibling_b, sym_work_repo.join(".brokkr/work")).unwrap();
    let err = ensure_workspace_work_dir(&sym_work_repo).unwrap_err();
    assert!(
        err.to_string().contains(".brokkr/work"),
        "symlinked .brokkr/work refusal must name path, got: {err}"
    );
    assert!(
        !sibling_b.join(".gitignore").exists(),
        "sibling directory behind symlinked .brokkr/work must remain untouched"
    );

    // (b) `.brokkr/work/.gitignore` hard-linked to a tracked regular file -> refused, tracked file untouched.
    let hl_repo = dir.path().join("hardlink-repo");
    std::fs::create_dir_all(hl_repo.join(".brokkr/work")).unwrap();
    let tracked = hl_repo.join("tracked.txt");
    std::fs::write(&tracked, "important-tracked-bytes\n").unwrap();
    let hl_ignore = hl_repo.join(".brokkr/work/.gitignore");
    std::fs::hard_link(&tracked, &hl_ignore).unwrap();

    let err = ensure_workspace_work_dir(&hl_repo).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    assert!(
        err.to_string().contains(".brokkr/work/.gitignore"),
        "hard-link refusal must name failing path, got: {err}"
    );
    let hl_work_fd = open_dir(hl_ignore.parent().unwrap()).unwrap();
    let write_err = write_checked_gitignore(&hl_work_fd, &hl_ignore).unwrap_err();
    assert_eq!(write_err.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(
        std::fs::read_to_string(&tracked).unwrap(),
        "important-tracked-bytes\n",
        "hard-linked tracked file must never be truncated or overwritten"
    );

    // (c) Non-existent workdir fails closed with workdir path attached.
    let missing = dir.path().join("does-not-exist");
    let missing_err = ensure_workspace_work_dir(&missing).unwrap_err();
    assert!(
        missing_err.to_string().contains("does-not-exist"),
        "missing workdir refusal must include path, got: {missing_err}"
    );
}

#[test]
fn container_ro_ledger_resolves_layout_symlink_and_external_state() {
    let dir = tempfile::tempdir().unwrap();
    let real_repo = dir.path().join("real-repo");
    fs::create_dir(&real_repo).unwrap();
    let link_repo = dir.path().join("link-repo");
    std::os::unix::fs::symlink(&real_repo, &link_repo).unwrap();
    let outside_state = dir.path().join("external-state");

    let bundle = compile_minimal_container_bundle(dir.path());
    let store = brokkr_store::Store::open(&dir.path().join("ledger.db")).unwrap();
    let mut engine =
        crate::Engine::start(store, bundle, "ledger-layout", Some(real_repo.clone())).unwrap();
    let run_id = engine.run_id.clone();

    // Recipe-library layout (`state: None`) exempts `.forge/ledger/<run_id>.md`.
    assert_eq!(
        engine.container_ro_ledger(&real_repo),
        Some(PathBuf::from(format!(".forge/ledger/{run_id}.md")))
    );

    // Adopter folder layout exempts `.brokkr/state/ledger/<run_id>.md`.
    engine.state = Some(real_repo.join(".brokkr/state"));
    assert_eq!(
        engine.container_ro_ledger(&real_repo),
        Some(PathBuf::from(format!(".brokkr/state/ledger/{run_id}.md")))
    );

    // Symlinked workdir with canonicalized folder state resolves to the same relative path.
    engine.repo = link_repo.clone();
    engine.state = Some(fs::canonicalize(&real_repo).unwrap().join(".brokkr/state"));
    assert_eq!(
        engine.container_ro_ledger(&link_repo),
        Some(PathBuf::from(format!(".brokkr/state/ledger/{run_id}.md")))
    );

    // External state outside the workdir exempts nothing inside the workdir.
    engine.repo = real_repo.clone();
    engine.state = Some(outside_state);
    assert_eq!(engine.container_ro_ledger(&real_repo), None);

    // Missing workdir with external state fails closed to None.
    assert_eq!(
        engine.container_ro_ledger(&dir.path().join("missing-workdir")),
        None
    );
}

#[test]
fn ro_guard_from_subdirectory_catches_enclosing_git_info_exclude_and_linked_worktree_mutations() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("checkout");
    let sub = repo.join("packages/app");
    fs::create_dir_all(&sub).unwrap();
    let _ = crate::engine::tests::git_commit(&repo, "init");

    // Primary checkout operated from a subdirectory: mutating the enclosing
    // checkout's `.git/info/exclude` MUST fail the read-only guard.
    let before = take_ro_snapshot(&sub);
    let exclude = repo.join(".git/info/exclude");
    let mut existing = fs::read_to_string(&exclude).unwrap_or_default();
    existing.push_str("*.secret\n");
    fs::write(&exclude, existing).unwrap();
    let after = take_ro_snapshot(&sub);
    let defect = encode_ro_tree_defect(before, after).expect(
        "mutating enclosing .git/info/exclude from a subdirectory must emit GATE-CHANGED-TREE",
    );
    assert!(
        defect.contains("GATE-CHANGED-TREE") && defect.contains("info/exclude"),
        "expected GATE-CHANGED-TREE naming info/exclude, got: {defect}"
    );

    // Linked worktree operated from a subdirectory: mutating shared
    // `<common_dir>/info/exclude` MUST be caught, while a commit on an
    // unrelated sibling worktree branch MUST NOT trigger a false positive.
    let wt = dir.path().join("wt");
    let wt_sub = wt.join("packages/app");
    let add = std::process::Command::new("git")
        .args(["worktree", "add", "-q", "-b", "wt-branch"])
        .arg(&wt)
        .current_dir(&repo)
        .status()
        .unwrap();
    assert!(add.success());
    fs::create_dir_all(&wt_sub).unwrap();

    let before_sibling = take_ro_snapshot(&wt_sub);
    let _ = crate::engine::tests::git_commit(&repo, "sibling-branch-commit");
    let after_sibling = take_ro_snapshot(&wt_sub);
    assert_eq!(
        encode_ro_tree_defect(before_sibling, after_sibling),
        None,
        "unrelated sibling worktree commit must not trip subdir linked-worktree guard"
    );

    let before_common = take_ro_snapshot(&wt_sub);
    let mut common_exclude = fs::read_to_string(&exclude).unwrap_or_default();
    common_exclude.push_str("*.wt-secret\n");
    fs::write(&exclude, common_exclude).unwrap();
    let after_common = take_ro_snapshot(&wt_sub);
    let wt_defect = encode_ro_tree_defect(before_common, after_common)
        .expect("mutating shared common info/exclude from a linked worktree subdir must emit GATE-CHANGED-TREE");
    assert!(
        wt_defect.contains("GATE-CHANGED-TREE") && wt_defect.contains("info/exclude"),
        "expected GATE-CHANGED-TREE naming info/exclude, got: {wt_defect}"
    );

    // Corrupt local `.git` inside an enclosing checkout fails closed as `SnapshotError::Io`.
    let corrupt = repo.join("corrupt-local");
    fs::create_dir_all(corrupt.join(".git")).unwrap();
    fs::write(corrupt.join(".git/HEAD"), "garbage\n").unwrap();
    assert!(matches!(
        take_ro_snapshot(&corrupt),
        Err(SnapshotError::Io { .. })
    ));
}

#[test]
fn check_ro_guard_refuses_close_time_discovery_mismatch_and_error() {
    let dir = tempfile::tempdir().unwrap();
    let repo_a = dir.path().join("repo-a");
    let repo_b = dir.path().join("repo-b");
    fs::create_dir(&repo_a).unwrap();
    fs::create_dir(&repo_b).unwrap();
    let _ = crate::engine::tests::git_commit(&repo_a, "init-a");
    let _ = crate::engine::tests::git_commit(&repo_b, "init-b");
    let scope_b = crate::engine::worktree::git_dirs_for_ro_guard(&repo_b).unwrap();

    let start_ok = snapshot_for_ro_guard(repo_a.clone(), vec![], None);
    let same = crate::engine::worktree::git_dirs_for_ro_guard(&repo_a).unwrap();
    assert_eq!(check_ro_guard_with(start_ok, |_| Ok(same)), None);

    let start_mismatch = snapshot_for_ro_guard(repo_a.clone(), vec![], None);
    let defect_mismatch = check_ro_guard_with(start_mismatch, |_| Ok(scope_b));
    assert_eq!(
        defect_mismatch.as_deref(),
        Some(r#"GATE-CHANGED-TREE {"end_unreadable":true,"start_unreadable":false}"#)
    );

    let start_err = snapshot_for_ro_guard(repo_a.clone(), vec![], None);
    let defect_err = check_ro_guard_with(start_err, |p| {
        Err(SnapshotError::NotADirectory {
            path: p.to_path_buf(),
        })
    });
    assert_eq!(
        defect_err.as_deref(),
        Some(r#"GATE-CHANGED-TREE {"end_unreadable":true,"start_unreadable":false}"#)
    );
}
