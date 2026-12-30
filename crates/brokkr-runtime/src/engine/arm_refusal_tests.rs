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
use crate::engine::tests::{engine, own_engine, single_body, FIFO_QUESTION_DEADLINE};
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
    own_engine!();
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
        let expected = if layout == Layout::Refusal(Refusal::Alias)
            && _fixture.repo.join("z/.git").symlink_metadata().is_ok()
        {
            1
        } else {
            expected
        };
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
    own_engine!();
    use brokkr_hands::hands::corpus::Variable;
    for (case, name) in [
        (Variable::GitDir, "GIT_DIR"),
        (Variable::EmptyDir, "GIT_DIR"),
        (Variable::WorkTree, "GIT_WORK_TREE"),
        (Variable::CommonDir, "GIT_COMMON_DIR"),
        (Variable::Objects, "GIT_OBJECT_DIRECTORY"),
        (Variable::Alternates, "GIT_ALTERNATE_OBJECT_DIRECTORIES"),
        (Variable::Template, "GIT_TEMPLATE_DIR"),
        (Variable::Relative, "GIT_CONFIG_GLOBAL"),
        (Variable::Dot, "HOME"),
        (Variable::Parent, "HOME"),
        (Variable::Newline, "HOME"),
        (Variable::Both, "GIT_DIR"),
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
    own_engine!();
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
    own_engine!();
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
    own_engine!();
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
    own_engine!();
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
    own_engine!();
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
    own_engine!();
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
    own_engine!();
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
    own_engine!();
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
        brokkr_hands::hands::with_question_deadline(FIFO_QUESTION_DEADLINE, || {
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
    own_engine!();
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

pub(super) fn request_tail(argv: &[String]) -> Vec<String> {
    let first = argv
        .iter()
        .position(|arg| {
            matches!(
                arg.as_str(),
                "rev-parse"
                    | "config"
                    | "ls-files"
                    | "diff"
                    | "count-objects"
                    | "worktree"
                    | "version"
                    | "var"
            )
        })
        .unwrap_or(argv.len());
    argv[first..].to_vec()
}

pub(super) fn assert_attempts_started(
    attempts: &[brokkr_hands::hands::LaunchAttempt],
    starts: &[brokkr_hands::hands::corpus::LaunchStart],
) {
    let mut at = 0usize;
    for attempt in attempts {
        let argv: Vec<String> = attempt
            .argv
            .iter()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        let found = starts[at..].iter().position(|start| {
            start.program == attempt.program
                && start.argv_strings() == argv
                && attempt.cwd.as_ref().is_none_or(|cwd| start.cwd == *cwd)
        });
        let index = found.unwrap_or_else(|| {
            panic!(
                "attempt {:?} {:?} has no matching start among {:?}",
                attempt.program,
                request_tail(&argv),
                starts[at..]
                    .iter()
                    .map(|start| request_tail(&start.argv_strings()))
                    .collect::<Vec<_>>()
            )
        });
        at += index + 1;
    }
}

#[test]
fn launch_recorder_clean_control_records_attempts_starts_and_gate_reads() {
    own_engine!();
    use brokkr_hands::hands::corpus::{Launcher, Ordinary};
    use brokkr_hands::hands::with_launch_attempts;

    let mut fixture = Layout::Ordinary(Ordinary::Plain).build();
    let launcher = Launcher::install(&mut fixture);
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("seat-ran");
    let (_dir, mut engine) = engine_for_fixture(
        &fixture,
        Boundary::Namespace,
        GateAssessment::AllGate,
        single_body(touching(&marker)),
    );
    let (end, attempts) = with_launch_attempts(|| engine.drive());
    assert_eq!(end.unwrap().state.run, brokkr_core::fold::Run::Completed);
    assert!(marker.exists(), "the clean control ran its seat");
    let starts = launcher.decode().unwrap();
    assert!(!attempts.is_empty(), "the arm asked its route questions");
    assert_attempts_started(&attempts, &starts);

    let tails: Vec<Vec<String>> = starts
        .iter()
        .map(|s| request_tail(&s.argv_strings()))
        .collect();
    let heads = tails
        .iter()
        .filter(|tail| tail.as_slice() == ["rev-parse", "HEAD"])
        .count();
    assert!(heads >= 2, "gate HEAD reads at start and end: {tails:?}");
    let diffs = tails
        .iter()
        .filter(|tail| {
            tail.len() > 1
                && tail[0] == "diff"
                && tail.contains(&"--raw".to_string())
                && tail.contains(&"--binary".to_string())
        })
        .count();
    assert!(diffs >= 2, "host tree diff reads: {tails:?}");
    let cached = tails
        .iter()
        .filter(|tail| {
            tail.len() > 1 && tail[0] == "diff" && tail.contains(&"--cached".to_string())
        })
        .count();
    assert!(cached >= 2, "host tree cached diff reads: {tails:?}");
    let flags = tails
        .iter()
        .filter(|tail| tail.starts_with(&["ls-files".to_string(), "-v".to_string()]))
        .count();
    assert!(flags >= 2, "host tree flag reads: {tails:?}");
    let gate_read = starts
        .iter()
        .find(|start| request_tail(&start.argv_strings()) == ["rev-parse", "HEAD"])
        .unwrap();
    assert_eq!(
        gate_read.pinned.get("GIT_COMMON_DIR").unwrap(),
        &fixture.repo.join(".git").into_os_string()
    );
    let argv = gate_read.argv_strings();
    assert!(argv.contains(&"--git-dir".to_string()));
    assert!(argv.contains(&"--work-tree".to_string()));
}

#[test]
fn launch_recorder_rejects_missing_truncated_and_corrupt_traces() {
    own_engine!();
    use brokkr_hands::hands::corpus::{LaunchLogError, Launcher, Ordinary};
    let mut fixture = Layout::Ordinary(Ordinary::Plain).build();
    let launcher = Launcher::install(&mut fixture);
    assert!(matches!(launcher.decode(), Err(LaunchLogError::Missing(_))));
    std::fs::write(&launcher.log, b"3:foo").unwrap();
    assert!(matches!(
        launcher.decode(),
        Err(LaunchLogError::UnknownMagic { .. })
    ));
    std::fs::write(&launcher.log, b"20:forge-git-launch-v1").unwrap();
    assert!(matches!(
        launcher.decode(),
        Err(LaunchLogError::Truncated { .. })
    ));
}

#[test]
fn missing_git_records_one_attempt_no_start_and_typed_not_started() {
    own_engine!();
    use brokkr_hands::hands::with_launch_attempts;
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("seat-ran");
    let (_fixture, _dir, mut engine) = fixture_engine(
        Layout::Refusal(Refusal::MissingGit),
        Boundary::Namespace,
        &marker,
    );
    let ((events, parked_payload), attempts) = with_launch_attempts(|| park_on(&mut engine));
    assert_refused_arm(&events, &parked_payload);
    assert_eq!(attempts.len(), 1, "one attempted route question");
    assert_eq!(
        parked_payload["evidence"]["cause"]["outcome"],
        json!({"not-started": "entity not found"})
    );
    assert!(!marker.exists());
}

#[derive(Clone, Copy)]
enum RefusalWant {
    Number(u8),
    Decision(&'static str),
}

fn refusal_want(case: brokkr_hands::hands::corpus::Refusal) -> RefusalWant {
    use brokkr_hands::hands::corpus::{Bare, CommandValue, Main, Refusal as Case, Setting};
    use RefusalWant::*;
    match case {
        Case::Entry(_) => Number(1),
        Case::Alias | Case::Bare(Bare::Competing) => Number(2),
        Case::Bare(Bare::Root)
        | Case::Bare(Bare::Below)
        | Case::Bare(Bare::Between)
        | Case::Bare(Bare::Walked)
        | Case::WalkedLink
        | Case::WalkedCommon => Number(3),
        Case::WrongTop => Number(4),
        Case::Main(Main::Inside) | Case::Main(Main::Separate) | Case::Main(Main::Configured) => {
            Number(5)
        }
        Case::InnerGitfile | Case::InnerCommon => Number(6),
        Case::Variable(_) => Number(7),
        Case::Setting(Setting::IncludeUser)
        | Case::Setting(Setting::IncludeMissingHome)
        | Case::Setting(Setting::HooksUser)
        | Case::Setting(Setting::HooksEmpty { effective: true }) => Number(10),
        Case::Setting(_) | Case::Template(_) => Number(8),
        Case::Command(_, CommandValue::OptionalHooks) => Number(8),
        Case::Command(_, CommandValue::RelativeInclude { active: false }) => Number(8),
        Case::Command(_, CommandValue::RelativeInclude { active: true }) => Number(10),
        Case::FileInclude { active: false, .. } => Number(8),
        Case::FileInclude { active: true, .. } => Number(10),
        Case::Special(_) | Case::TruncatedIndex | Case::UnknownExtension | Case::MissingGit => {
            Number(10)
        }
        Case::FifoIndex => Number(10),
        Case::ModuleBudget => Number(11),
        Case::Sparse { .. } | Case::NestedExtension | Case::Masked { .. } => {
            Decision("worktree-config-enabled")
        }
    }
}

fn spawn_fifo_config_writer(fixture: &brokkr_hands::hands::corpus::Fixture) {
    use std::os::unix::fs::PermissionsExt;
    let fifo = fixture.repo.join(".git/config");
    std::fs::set_permissions(&fifo, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::thread::spawn(move || loop {
        use std::io::Write;
        match std::fs::OpenOptions::new().write(true).open(&fifo) {
            Ok(mut file) => {
                let _ = file.write_all(b"[broken\n");
            }
            Err(_) => break,
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    });
}

fn assert_refusal_evidence(case: brokkr_hands::hands::corpus::Refusal, parked_payload: &Value) {
    use brokkr_hands::hands::corpus::{CommandValue, Refusal as Case};
    let cause = &parked_payload["evidence"]["cause"];
    let apfs_alias = matches!(
        case,
        Case::Alias | Case::Bare(brokkr_hands::hands::corpus::Bare::Competing)
    ) && cause["refusal"] == 1
        && parked_payload["evidence"]["arm_refused"]
            .as_str()
            .is_some_and(|p| p.ends_with("/z/.git"));
    match refusal_want(case) {
        RefusalWant::Number(_) if apfs_alias => {}
        RefusalWant::Number(expected) => assert_eq!(
            cause["refusal"], expected,
            "{case:?}: {}",
            parked_payload["evidence"]
        ),
        RefusalWant::Decision(kind) => assert_eq!(
            cause,
            &json!({"decision0164": kind}),
            "{case:?}: {}",
            parked_payload["evidence"]
        ),
    }
    let arm_refused = &parked_payload["evidence"]["arm_refused"];
    if matches!(case, Case::Variable(_)) {
        assert_eq!(cause, &json!({"refusal": 7}), "{case:?}");
        assert!(
            arm_refused["variable"].is_string(),
            "{case:?}: {}",
            parked_payload["evidence"]
        );
        assert!(cause.get("question").is_none(), "{case:?}");
        assert!(cause.get("outcome").is_none(), "{case:?}");
    } else if matches!(
        case,
        Case::Command(_, CommandValue::OptionalHooks)
            | Case::Command(_, CommandValue::RelativeInclude { active: false })
    ) {
        assert!(
            arm_refused["variable"].is_string(),
            "{case:?}: {}",
            parked_payload["evidence"]
        );
    } else {
        assert!(
            arm_refused.is_string(),
            "{case:?}: {}",
            parked_payload["evidence"]
        );
    }
}

fn check_refusal_layout(case: brokkr_hands::hands::corpus::Refusal) {
    use brokkr_hands::hands::corpus::{Refusal as Case, Special};
    let layout = Layout::Refusal(case);
    let fixture = layout.build();
    if case == Case::Special(Special::Fifo) {
        spawn_fifo_config_writer(&fixture);
    }
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("seat-ran");
    let (_dir, mut engine) = engine_for_fixture(
        &fixture,
        Boundary::Namespace,
        GateAssessment::ContainsWork(WorkSite::seat()),
        single_body(touching(&marker)),
    );
    let ((events, parked_payload), attempts) =
        brokkr_hands::hands::with_launch_attempts(|| park_on(&mut engine));
    assert_refused_arm(&events, &parked_payload);
    assert_refusal_evidence(case, &parked_payload);
    if case == Case::MissingGit {
        assert_eq!(attempts.len(), 1, "one attempted route question");
    }
    assert!(!marker.exists(), "{case:?}: no seat body launched");
}

#[test]
fn every_refusal_layout_parks_before_start_with_its_typed_cause() {
    own_engine!();
    let mut seen = 0usize;
    for &layout in Layout::ALL {
        let Layout::Refusal(case) = layout else {
            continue;
        };
        seen += 1;
        check_refusal_layout(case);
    }
    assert_eq!(
        seen,
        Layout::ALL
            .iter()
            .filter(|layout| matches!(layout, Layout::Refusal(_)))
            .count()
    );
}

#[test]
fn a_git_directory_removed_between_the_arms_two_route_questions_refuses_typed() {
    own_engine!();
    use brokkr_hands::hands::GitEnvironment;
    use std::os::unix::fs::PermissionsExt;
    let mut fixture = Layout::Ordinary(brokkr_hands::hands::corpus::Ordinary::Plain).build();
    let real = std::process::Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    let real = String::from_utf8(real.stdout).unwrap().trim().to_string();
    let script = fixture.root.join("remove-dot-git");
    let dot_git = fixture.repo.join(".git");
    let text = format!(
        "#!/bin/sh\ncase \" $* \" in\n  *\" --absolute-git-dir \"*)\n    '{real}' \"$@\"; rc=$?\n    /bin/rm -rf '{}'\n    exit $rc;;\n  *) exec '{real}' \"$@\";;\nesac\n",
        dot_git.display()
    );
    std::fs::write(&script, text).unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    fixture.program = script;
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("seat-ran");
    let (_dir, mut engine) = engine_for_fixture(
        &fixture,
        Boundary::Namespace,
        GateAssessment::ContainsWork(WorkSite::seat()),
        single_body(touching(&marker)),
    );
    let (events, parked_payload) = park_on(&mut engine);
    assert_refused_arm(&events, &parked_payload);
    let cause = &parked_payload["evidence"]["cause"];
    assert_eq!(cause["refusal"], 10);
    assert_eq!(cause["question"], "common-dir");
    assert_eq!(cause["outcome"], json!({"failed": {"code": 128}}));
    assert_eq!(
        parked_payload["evidence"]["arm_refused"],
        canonical(&fixture.repo)
    );
    assert!(!fixture.repo.join(".git").exists());
    assert!(!marker.exists());
    let _ = GitEnvironment::capture();
}

fn second_arm_wrapper(
    fixture: &mut brokkr_hands::hands::corpus::Fixture,
    probe: &Path,
    refuse: i32,
) {
    use std::os::unix::fs::PermissionsExt;
    let real = std::process::Command::new("sh")
        .args(["-c", "command -v git"])
        .output()
        .unwrap();
    let real = String::from_utf8(real.stdout).unwrap().trim().to_string();
    let ref_path = fixture.repo.join(".git/refs/heads/main");
    let initial_ref = std::fs::read_to_string(&ref_path).unwrap_or_default();
    let wrapper = probe.join("git-second-arm");
    let script = format!(
        "#!/bin/sh\ncase \" $* \" in\n  *\" --absolute-git-dir \"*)\n    current=\"\"\n    if [ -f '{}' ]; then read current < '{}'; fi\n    if [ {refuse} -gt 0 ] && [ \"$current\" != '{}' ]; then\n      echo 'fatal: second arm refused' >&2\n      exit 128\n    fi;;\nesac\nexec '{}' \"$@\"\n",
        ref_path.display(),
        ref_path.display(),
        initial_ref.trim(),
        real
    );
    std::fs::write(&wrapper, script).unwrap();
    std::fs::set_permissions(&wrapper, std::fs::Permissions::from_mode(0o755)).unwrap();
    fixture.program = wrapper;
}

fn assert_refused_verify_snapshot(engine: &mut Engine, marker: &Path) {
    assert!(!marker.exists(), "a refused second arm launches no body");
    let events = engine.store.load(&engine.run_id).unwrap();
    let count = |kind: EventType| {
        events
            .iter()
            .filter(|event| event.event_type == kind)
            .count()
    };
    assert_eq!(
        count(EventType::EffectStarted),
        1,
        "one durable attempt start"
    );
    assert_eq!(count(EventType::EffectIndeterminate), 1, "one settlement");
    assert_eq!(count(EventType::EffectSucceeded), 0, "no success");
    assert_eq!(count(EventType::RunParked), 1, "one ruled park");
    let terminal = events
        .iter()
        .find(|event| event.event_type == EventType::EffectIndeterminate)
        .unwrap();
    let parked = events
        .iter()
        .find(|event| event.event_type == EventType::RunParked)
        .unwrap();
    assert_eq!(parked.payload["reason"], "GATE-CHANGED-TREE");
    let reason = terminal.payload["reason"].as_str().unwrap();
    let compact = reason.strip_prefix("GATE-CHANGED-TREE ").unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(compact).unwrap(),
        parked.payload["evidence"]
    );
    assert_eq!(
        parked.payload["evidence"]["cause"],
        json!({
            "refusal": 10,
            "question": "git-dir",
            "outcome": {"failed": {"code": 128}},
            "diagnostic": "fatal: second arm refused",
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
}

fn verify_snapshot_setup(
    refuse_second: bool,
) -> (
    Fixture,
    tempfile::TempDir,
    std::path::PathBuf,
    std::path::PathBuf,
    Engine,
) {
    use brokkr_hands::hands::GitEnvironment;
    let refuse = if refuse_second { 1 } else { 0 };
    let mut fixture = Layout::Ordinary(brokkr_hands::hands::corpus::Ordinary::Plain).build();
    let probe = tempfile::tempdir().unwrap();
    let db = probe.path().join("forge.db");
    let marker = probe.path().join("verify-body-ran");
    std::fs::write(fixture.repo.join("src/one"), b"delivered\n").unwrap();
    second_arm_wrapper(&mut fixture, probe.path(), refuse);
    let bundle_dir = probe.path().join("bundle");
    std::fs::create_dir_all(&bundle_dir).unwrap();
    let verify_body = format!("printf x >> '{}'", marker.display());
    let bundle = crate::engine::decide::snapshot_tests::compile_verify_bundle(
        &bundle_dir,
        &verify_body,
        Some(json!({"ignore": []})),
    );
    let mut engine =
        crate::engine::decide::snapshot_tests::start_engine(bundle, &db, &fixture.repo);
    engine.trees = TreeReads::Git {
        trust: GitTrust::Ownership,
        git: GitEnvironment::from(&fixture),
    };
    (fixture, probe, db, marker, engine)
}

fn verify_snapshot_case(refuse_second: bool) {
    let (_fixture, _probe, _db, marker, mut engine) = verify_snapshot_setup(refuse_second);
    let (end, attempts) = brokkr_hands::hands::with_launch_attempts(|| engine.drive());
    let end = end.unwrap();
    let arms = attempts
        .iter()
        .filter(|attempt| {
            attempt
                .argv
                .last()
                .is_some_and(|arg| arg == "--absolute-git-dir")
        })
        .count();
    if !refuse_second {
        assert!(arms >= 2, "the successful control re-armed");
        assert_eq!(
            std::fs::read(&marker).unwrap(),
            b"x",
            "verify body ran once"
        );
        return;
    }
    assert_eq!(arms, 2, "the refused attempt armed exactly twice");
    assert_refused_verify_snapshot(&mut engine, &marker);
    assert_eq!(
        end.state.run.park_reason(),
        Some(&ParkReason::GateChangedTree)
    );
}

#[test]
fn verify_snapshot_rearms_and_settles_a_refused_second_arm_once() {
    own_engine!();
    verify_snapshot_case(true);
    verify_snapshot_case(false);
}

#[test]
fn verify_snapshot_second_arm_settlement_store_failure_propagates() {
    own_engine!();
    let (_fixture, _probe, db, marker, mut engine) = verify_snapshot_setup(true);
    crate::engine::tests::fail_event(&db, "effect/indeterminate");
    let err = engine.drive().unwrap_err();
    assert!(
        matches!(err, crate::engine::EngineError::Store(_)),
        "{err:?}"
    );
    assert!(!marker.exists(), "a refused second arm launches no body");
    let events = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(events.last().unwrap().event_type, EventType::EffectStarted);
}

#[test]
fn over_budget_converging_includes_refuse_at_arm_with_refusal_eleven() {
    own_engine!();
    use brokkr_hands::hands::corpus::{Route, Route as Case};
    for layout in [
        Layout::Route(Route::Converging { overflow: true }),
        Layout::Route(Route::ConvergingLate { overflow: true }),
    ] {
        let fixture = layout.build();
        let expected = canonical(&fixture.root.join("z/b.cfg"));
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("seat-ran");
        let (_dir, mut engine) = engine_for_fixture(
            &fixture,
            Boundary::Namespace,
            GateAssessment::ContainsWork(WorkSite::seat()),
            single_body(touching(&marker)),
        );
        let (events, parked_payload) = park_on(&mut engine);
        assert_refused_arm(&events, &parked_payload);
        assert_eq!(
            parked_payload["evidence"],
            json!({"arm_refused": expected, "cause": {"refusal": 11}}),
            "{layout:?}"
        );
        assert!(!marker.exists(), "{layout:?}: no seat body launched");
        let _ = Case::Converging { overflow: false };
    }
}

#[test]
fn arm_refused_evidence_keeps_a_budget_refusal_typed_without_json_roundtrip() {
    let dir = tempfile::tempdir().unwrap();
    let loop_path = dir.path().join("loop");
    std::os::unix::fs::symlink("loop", &loop_path).unwrap();
    let path = loop_path.join("x");
    let error = brokkr_hands::hands::GitPinError::DirectionManifestTooLarge {
        path: path.clone(),
        limit: 512,
    };
    let evidence = super::heads::arm_refused_evidence(&error);
    assert_eq!(
        evidence,
        json!({"arm_refused": path.display().to_string(), "cause": {"refusal": 11}})
    );
    assert!(evidence.get("end_unreadable").is_none());

    let canonical = dir.path().join("plain");
    let error = brokkr_hands::hands::GitPinError::DirectionEntryTooLarge {
        path: canonical.clone(),
        limit: 1024 * 1024,
    };
    let evidence = super::heads::arm_refused_evidence(&error);
    let reason = super::heads::pin_error_evidence(error, super::heads::ObservationStage::Arm);
    let compact = reason.strip_prefix("GATE-CHANGED-TREE ").unwrap();
    assert_eq!(evidence, serde_json::from_str::<Value>(compact).unwrap());
}
