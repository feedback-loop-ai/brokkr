//! Engine-level arm refusals (design DD11, DD15, task 5.4): through
//! `Engine::drive`, a refused arm parks before any attempt start or seat
//! launch, names its typed location and replay keeps the same park.

use std::path::Path;

use brokkr_core::envelope::EventType;
use brokkr_core::fold::ParkReason;
use brokkr_core::realms::Boundary;
use brokkr_hands::hands::corpus::{Fixture, Layout, Refusal};
use serde_json::{json, Value};

use crate::bundle::{GateAssessment, SeatBody, WorkSite};
use crate::engine::heads::TreeReads;
use crate::engine::tests::{engine, single_body};
use crate::engine::verdict::tests::driver;
use crate::engine::worktree::GitTrust;
use crate::engine::Engine;
use brokkr_hands::hands::GitEnvironment;

pub(super) fn touching(marker: &Path) -> Vec<String> {
    let mut command = driver(&json!({"result": "complete"}));
    command[2] = format!("set -e\ntouch '{}'\n{}", marker.display(), command[2]);
    command
}

fn fixture_engine(
    layout: Layout,
    boundary: Boundary,
    marker: &Path,
) -> (Fixture, tempfile::TempDir, Engine) {
    fixture_engine_with(layout.build(), boundary, marker)
}

pub(super) fn engine_for_fixture(
    fixture: &Fixture,
    boundary: Boundary,
    gate: GateAssessment,
    body: SeatBody,
) -> (tempfile::TempDir, Engine) {
    let (dir, mut engine) = engine(body);
    engine.repo = fixture.repo.clone();
    engine.boundary = boundary;
    let seat = engine.bundle.seats.get_mut("work").unwrap();
    seat.gate = gate;
    let work = engine
        .bundle
        .machine
        .rules
        .iter_mut()
        .find(|rule| rule.id == "WORK")
        .unwrap();
    work.next = Some("done".into());
    engine.trees = TreeReads::Git {
        trust: GitTrust::Ownership,
        git: GitEnvironment::from(fixture),
    };
    (dir, engine)
}

fn fixture_engine_with(
    fixture: Fixture,
    boundary: Boundary,
    marker: &Path,
) -> (Fixture, tempfile::TempDir, Engine) {
    let body = single_body(touching(marker));
    let (dir, engine) = engine_for_fixture(
        &fixture,
        boundary,
        GateAssessment::ContainsWork(WorkSite::seat()),
        body,
    );
    (fixture, dir, engine)
}

fn park_on(engine: &mut Engine) -> (Vec<brokkr_core::EventEnvelope>, Value) {
    let run = engine.drive().unwrap().state.run;
    assert_eq!(run.park_reason(), Some(&ParkReason::GateChangedTree));
    let events = engine.store.load(&engine.run_id).unwrap();
    let parked = events
        .iter()
        .find(|event| event.event_type == EventType::RunParked)
        .map(|event| event.payload.clone())
        .expect("a refused arm parks the run");
    (events, parked)
}

fn assert_refused_arm(events: &[brokkr_core::EventEnvelope], parked_payload: &Value) {
    assert_eq!(parked_payload["reason"], "GATE-CHANGED-TREE");
    assert_eq!(parked_payload["cause"]["kind"], "ruled");
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_type == EventType::RunParked)
            .count(),
        1
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| {
                matches!(
                    event.event_type,
                    EventType::EffectStarted
                        | EventType::EffectIndeterminate
                        | EventType::EffectSucceeded
                )
            })
            .count(),
        0,
        "a refused arm journals no start, settlement or success"
    );
}

fn canonical(path: &Path) -> String {
    brokkr_hands::hands::CanonicalPath::of(path)
        .unwrap()
        .as_path()
        .display()
        .to_string()
}

#[test]
fn refusal_layouts_park_before_start_with_their_typed_evidence() {
    for (layout, expected) in [
        (
            Layout::Refusal(Refusal::Entry(brokkr_hands::hands::corpus::Entry::Loop)),
            1,
        ),
        (Layout::Refusal(Refusal::Alias), 2),
        (
            Layout::Refusal(Refusal::Bare(brokkr_hands::hands::corpus::Bare::Root)),
            3,
        ),
        (Layout::Refusal(Refusal::WrongTop), 4),
        (
            Layout::Refusal(Refusal::Main(brokkr_hands::hands::corpus::Main::Inside)),
            5,
        ),
        (Layout::Refusal(Refusal::InnerGitfile), 6),
        (
            Layout::Refusal(Refusal::Variable(
                brokkr_hands::hands::corpus::Variable::GitDir,
            )),
            7,
        ),
        (
            Layout::Refusal(Refusal::Setting(
                brokkr_hands::hands::corpus::Setting::IncludePrefix,
            )),
            8,
        ),
        (Layout::Refusal(Refusal::TruncatedIndex), 10),
        (Layout::Refusal(Refusal::ModuleBudget), 11),
    ] {
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("seat-ran");
        let (_fixture, _dir, mut engine) = fixture_engine(layout, Boundary::Namespace, &marker);
        let (events, parked_payload) = park_on(&mut engine);
        assert_refused_arm(&events, &parked_payload);
        assert_eq!(
            parked_payload["evidence"]["cause"]["refusal"], expected,
            "{layout:?}: {}",
            parked_payload["evidence"]
        );
        if expected == 7 {
            assert!(
                parked_payload["evidence"]["arm_refused"]["variable"].is_string(),
                "{layout:?}: {}",
                parked_payload["evidence"]
            );
        } else {
            assert!(
                parked_payload["evidence"]["arm_refused"].is_string(),
                "{layout:?}: {}",
                parked_payload["evidence"]
            );
        }
        assert!(!marker.exists(), "{layout:?}: no seat body launched");
    }
}

#[test]
fn environment_refusal_names_the_variable_without_a_path_or_fabricated_outcome() {
    use brokkr_hands::hands::corpus::Variable;
    for (case, name) in [
        (Variable::GitDir, "GIT_DIR"),
        (Variable::WorkTree, "GIT_WORK_TREE"),
        (Variable::Template, "GIT_TEMPLATE_DIR"),
        (Variable::Relative, "GIT_CONFIG_GLOBAL"),
        (Variable::Newline, "HOME"),
    ] {
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("seat-ran");
        let (_fixture, _dir, mut engine) = fixture_engine(
            Layout::Refusal(Refusal::Variable(case)),
            Boundary::Namespace,
            &marker,
        );
        let (events, parked_payload) = park_on(&mut engine);
        assert_refused_arm(&events, &parked_payload);
        let evidence = &parked_payload["evidence"];
        assert_eq!(
            evidence["arm_refused"],
            json!({"variable": name}),
            "{case:?}"
        );
        assert_eq!(evidence["cause"], json!({"refusal": 7}), "{case:?}");
        assert!(!marker.exists());
    }
}

#[test]
fn decision_0164_and_the_non_regular_index_project_their_typed_causes() {
    for (layout, kind, path) in [
        (
            Layout::Refusal(Refusal::Sparse { held: false }),
            "worktree-config-enabled",
            "R/.git/modules/lib/config",
        ),
        (
            Layout::Refusal(Refusal::Sparse { held: true }),
            "worktree-config-enabled",
            "R/.git/modules/lib/config",
        ),
        (
            Layout::Refusal(Refusal::NestedExtension),
            "worktree-config-enabled",
            "R/nested/.git/config",
        ),
        (
            Layout::Refusal(Refusal::Masked { linked: false }),
            "worktree-config-enabled",
            "R/.git/config",
        ),
    ] {
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("seat-ran");
        let (fixture, _dir, mut engine) = fixture_engine(layout, Boundary::Namespace, &marker);
        let (events, parked_payload) = park_on(&mut engine);
        assert_refused_arm(&events, &parked_payload);
        assert_eq!(
            parked_payload["evidence"]["arm_refused"],
            json!(canonical(&fixture.root.join(path))),
            "{layout:?}"
        );
        assert_eq!(
            parked_payload["evidence"]["cause"],
            json!({"decision0164": kind}),
            "{layout:?}"
        );
        assert!(!marker.exists());
    }

    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("seat-ran");
    let (fixture, _dir, mut engine) = fixture_engine(
        Layout::Refusal(Refusal::FifoIndex),
        Boundary::Namespace,
        &marker,
    );
    let (events, parked_payload) = park_on(&mut engine);
    assert_refused_arm(&events, &parked_payload);
    assert_eq!(
        parked_payload["evidence"]["arm_refused"],
        json!(canonical(&fixture.root.join("R/.git/index")))
    );
    assert_eq!(
        parked_payload["evidence"]["cause"],
        json!({"refusal": 10, "precondition": "non-regular-index"})
    );
    assert!(!marker.exists());
}

#[test]
fn missing_git_program_refuses_with_a_typed_not_started_question() {
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("seat-ran");
    let (_fixture, _dir, mut engine) = fixture_engine(
        Layout::Refusal(Refusal::MissingGit),
        Boundary::Namespace,
        &marker,
    );
    let (events, parked_payload) = park_on(&mut engine);
    assert_refused_arm(&events, &parked_payload);
    let cause = &parked_payload["evidence"]["cause"];
    assert_eq!(cause["refusal"], 10);
    assert_eq!(cause["question"], "git-dir");
    assert_eq!(cause["outcome"], json!({"not-started": "entity not found"}));
    assert!(cause.get("diagnostic").is_none());
    assert!(!marker.exists());
}

#[test]
fn inactive_and_active_file_includes_refuse_before_any_seat_launch() {
    for bare in [true, false] {
        // Inactive: refusal 8 names the setting file's canonical path.
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("seat-ran");
        let (fixture, _dir, mut engine) = fixture_engine(
            Layout::Refusal(Refusal::FileInclude {
                active: false,
                bare,
            }),
            Boundary::Namespace,
            &marker,
        );
        let (events, parked_payload) = park_on(&mut engine);
        assert_refused_arm(&events, &parked_payload);
        assert_eq!(
            parked_payload["evidence"]["arm_refused"],
            json!(canonical(&fixture.repo.join(".git/config")))
        );
        assert_eq!(parked_payload["evidence"]["cause"]["refusal"], 8);
        assert_eq!(
            parked_payload["evidence"]["cause"].get("question"),
            None,
            "an inactive file include refuses at refusal 8, not a question"
        );
        assert!(!marker.exists());

        // Active: refusal 10 carries the exact first diagnostic line from
        // an independent Git control.
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("seat-ran");
        let (fixture, _dir, mut engine) = fixture_engine(
            Layout::Refusal(Refusal::FileInclude { active: true, bare }),
            Boundary::Namespace,
            &marker,
        );
        let control = fixture.output(&fixture.repo, &["rev-parse", "--git-dir"]);
        assert_eq!(control.status.code(), Some(128));
        let diagnostic = String::from_utf8_lossy(&control.stderr)
            .lines()
            .next()
            .unwrap()
            .to_string();
        let (events, parked_payload) = park_on(&mut engine);
        assert_refused_arm(&events, &parked_payload);
        assert_eq!(
            parked_payload["evidence"]["arm_refused"],
            json!(canonical(&fixture.repo))
        );
        let cause = &parked_payload["evidence"]["cause"];
        assert_eq!(cause["refusal"], 10);
        assert_eq!(cause["question"], "git-dir");
        assert_eq!(cause["outcome"], json!({"failed": {"code": 128}}));
        assert_eq!(cause["diagnostic"], json!(diagnostic));
        assert!(!marker.exists());
    }
}

#[test]
fn a_span_outside_any_repository_arms_unchecked_and_runs() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("seat-ran");
    let (engine_dir, mut engine) = engine(single_body(touching(&marker)));
    let repo = dir.path().join("plain");
    std::fs::create_dir(&repo).unwrap();
    engine.repo = repo;
    let work = engine
        .bundle
        .machine
        .rules
        .iter_mut()
        .find(|rule| rule.id == "WORK")
        .unwrap();
    work.next = Some("done".into());
    let end = engine.drive().unwrap();
    assert_eq!(end.state.run, brokkr_core::fold::Run::Completed);
    assert!(
        marker.exists(),
        "an unchecked span outside a repository runs"
    );
    drop(engine_dir);
}

#[test]
fn a_disabled_worktree_configuration_control_reaches_dispatch() {
    let fixture = Layout::Ordinary(brokkr_hands::hands::corpus::Ordinary::Plain).build();
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("seat-ran");
    let (dir, mut engine) = engine(single_body(touching(&marker)));
    engine.repo = fixture.repo.clone();
    engine.trees = TreeReads::Git {
        trust: GitTrust::Ownership,
        git: GitEnvironment::from(&fixture),
    };
    let work = engine
        .bundle
        .machine
        .rules
        .iter_mut()
        .find(|rule| rule.id == "WORK")
        .unwrap();
    work.next = Some("done".into());
    let end = engine.drive().unwrap();
    assert_eq!(end.state.run, brokkr_core::fold::Run::Completed);
    assert!(marker.exists(), "a non-enabled repository reaches dispatch");
    drop(dir);
}

#[test]
fn cc2_hooks_and_command_pairs_refuse_with_exact_initial_evidence_and_replay() {
    for (layout, variable) in [
        (
            Layout::Refusal(Refusal::Command(
                brokkr_hands::hands::corpus::Encoding::Pairs,
                brokkr_hands::hands::corpus::CommandValue::OptionalHooks,
            )),
            "GIT_CONFIG_KEY_0",
        ),
        (
            Layout::Refusal(Refusal::Command(
                brokkr_hands::hands::corpus::Encoding::Parameters,
                brokkr_hands::hands::corpus::CommandValue::OptionalHooks,
            )),
            "GIT_CONFIG_PARAMETERS",
        ),
    ] {
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("seat-ran");
        let (_fixture, _dir, mut engine) = fixture_engine(layout, Boundary::Namespace, &marker);
        let (events, parked_payload) = park_on(&mut engine);
        assert_refused_arm(&events, &parked_payload);
        assert_eq!(
            parked_payload["evidence"],
            json!({
                "arm_refused": {"variable": variable},
                "cause": {"refusal": 8}
            }),
            "{layout:?}"
        );
        let replay = engine.drive().unwrap();
        assert_eq!(
            replay.state.run.park_reason(),
            Some(&ParkReason::GateChangedTree)
        );
        let after = engine.store.load(&engine.run_id).unwrap();
        assert_eq!(after.len(), events.len(), "replay appends nothing");
        assert!(!marker.exists());
    }

    // The effective empty hooks path fails the directory question first,
    // carrying the independent first diagnostic line.
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("seat-ran");
    let (fixture, _dir, mut engine) = fixture_engine(
        Layout::Refusal(Refusal::Setting(
            brokkr_hands::hands::corpus::Setting::HooksEmpty { effective: true },
        )),
        Boundary::Namespace,
        &marker,
    );
    let control = fixture.output(
        &fixture.repo,
        &["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
    );
    assert_eq!(control.status.code(), Some(128));
    let diagnostic = String::from_utf8_lossy(&control.stderr)
        .lines()
        .next()
        .unwrap()
        .to_string();
    let (events, parked_payload) = park_on(&mut engine);
    assert_refused_arm(&events, &parked_payload);
    assert_eq!(
        parked_payload["evidence"],
        json!({
            "arm_refused": canonical(&fixture.repo),
            "cause": {
                "refusal": 10,
                "question": "hooks-path",
                "outcome": {"failed": {"code": 128}},
                "diagnostic": diagnostic,
            }
        })
    );
    let replay = engine.drive().unwrap();
    assert_eq!(
        replay.state.run.park_reason(),
        Some(&ParkReason::GateChangedTree)
    );
    assert_eq!(
        engine.store.load(&engine.run_id).unwrap().len(),
        events.len()
    );
    assert!(!marker.exists());
}

#[test]
fn hidden_worktree_route_and_visible_store_layouts_refuse_with_refusal_three() {
    use brokkr_hands::hands::corpus::Bare;
    for case in [Bare::Between, Bare::Walked] {
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("seat-ran");
        let (_fixture, _dir, mut engine) = fixture_engine(
            Layout::Refusal(Refusal::Bare(case)),
            Boundary::Namespace,
            &marker,
        );
        let (events, parked_payload) = park_on(&mut engine);
        assert_refused_arm(&events, &parked_payload);
        assert_eq!(
            parked_payload["evidence"]["cause"]["refusal"], 3,
            "{case:?}"
        );
        assert!(!marker.exists());
    }
}

#[test]
fn initial_fifo_ignore_file_hits_the_arm_deadline_under_a_short_test_deadline() {
    use std::time::Duration;
    let fixture = Layout::Ordinary(brokkr_hands::hands::corpus::Ordinary::Plain).build();
    let fifo = fixture.repo.join(".gitignore");
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(made.success(), "mkfifo {}", fifo.display());
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("seat-ran");
    let (_fixture, _dir, mut engine) = fixture_engine_with(fixture, Boundary::Namespace, &marker);
    let (events, parked_payload) =
        brokkr_hands::hands::with_question_deadline(Duration::from_millis(300), || {
            park_on(&mut engine)
        });
    assert_refused_arm(&events, &parked_payload);
    assert_eq!(parked_payload["evidence"]["cause"]["refusal"], 10);
    assert_eq!(parked_payload["evidence"]["cause"]["question"], "ignored");
    assert_eq!(
        parked_payload["evidence"]["cause"]["outcome"],
        json!("deadline")
    );
    assert!(!marker.exists());
}

#[test]
fn sequence_step_arm_refusal_after_start_settles_one_indeterminate_and_parks() {
    use crate::bundle::SeatClass;
    use crate::engine::verdict::tests::driver;
    use std::os::unix::fs::PermissionsExt;

    let mut fixture = Layout::Ordinary(brokkr_hands::hands::corpus::Ordinary::Plain).build();
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("step-one-ran");
    let second = probe.path().join("step-two-ran");
    let wrapper = probe.path().join("git-wrapper");
    let script = format!(
        "#!/bin/sh\nif [ -e '{}' ]; then\n  for arg in \"$@\"; do\n    case \"$arg\" in\n      rev-parse|config|version|for-each-ref) echo 'fatal: refused after marker' >&2; exit 128;;\n    esac\n  done\nfi\nexec git \"$@\"\n",
        marker.display()
    );
    std::fs::write(&wrapper, script).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    fixture.program = wrapper;
    let mut first = driver(&json!({"result": "complete"}));
    first[2] = format!("set -e\ntouch '{}'\n{}", marker.display(), first[2]);
    let mut second_command = driver(&json!({"result": "complete"}));
    second_command[2] = format!(
        "set -e\ntouch '{}'\n{}",
        second.display(),
        second_command[2]
    );
    let steps = vec![
        uncompiled_sequence_step! {
            name: "first".into(),
            class: SeatClass::Work,
            results: vec!["complete".into()],
            body: crate::engine::tests::step_body(first),
        },
        uncompiled_sequence_step! {
            name: "second".into(),
            class: SeatClass::Work,
            results: vec!["complete".into()],
            body: crate::engine::tests::step_body(second_command),
        },
    ];
    let body = crate::bundle::SeatBody::Sequence { steps };
    let (dir, mut engine) = engine(crate::engine::tests::single_body(vec!["unused".into()]));
    engine.repo = fixture.repo.clone();
    engine.boundary = Boundary::Namespace;
    let seat = engine.bundle.seats.get_mut("work").unwrap();
    seat.body = body;
    seat.limits = crate::bundle::Limits::default();
    engine.trees = TreeReads::Git {
        trust: GitTrust::Ownership,
        git: GitEnvironment::from(&fixture),
    };
    let work = engine
        .bundle
        .machine
        .rules
        .iter_mut()
        .find(|rule| rule.id == "WORK")
        .unwrap();
    work.next = Some("done".into());
    let end = engine.drive().unwrap();
    assert_eq!(
        end.state.run.park_reason(),
        Some(&ParkReason::GateChangedTree)
    );
    assert!(marker.exists(), "the first step ran");
    assert!(!second.exists(), "no second step driver launched");
    let events = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_type == EventType::EffectIndeterminate)
            .count(),
        1
    );
    let parked = events
        .iter()
        .find(|event| event.event_type == EventType::RunParked)
        .unwrap();
    assert_eq!(parked.payload["reason"], "GATE-CHANGED-TREE");
    let terminal = events
        .iter()
        .find(|event| event.event_type == EventType::EffectIndeterminate)
        .unwrap();
    assert_eq!(parked.payload["evidence"]["cause"]["refusal"], 10);
    let reason = terminal.payload["reason"].as_str().unwrap();
    let compact = reason.strip_prefix("GATE-CHANGED-TREE ").unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(compact).unwrap(),
        parked.payload["evidence"]
    );
    let replay = engine.drive().unwrap();
    assert_eq!(
        replay.state.run.park_reason(),
        Some(&ParkReason::GateChangedTree)
    );
    assert_eq!(
        engine.store.load(&engine.run_id).unwrap().len(),
        events.len()
    );
    drop(dir);
}
