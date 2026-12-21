//! Engine-level direction-route checks through `Engine::drive` (design
//! DD11, DD15; task 5.5). Each case observes the typed refusal, the settled
//! journal and replay without executing any fixture hook.

use std::path::Path;
use std::time::Duration;

use brokkr_core::envelope::EventType;
use brokkr_core::fold::ParkReason;
use brokkr_core::realms::Boundary;
use brokkr_hands::hands::corpus::{Hooks, Include, Layout, NestedKind, Ordinary, Route};
use brokkr_hands::hands::with_question_deadline;
use serde_json::{json, Value};

use crate::bundle::{GateAssessment, SeatBody, WorkSite};
use crate::engine::arm_refusal_tests::engine_for_fixture;
use crate::engine::tests::single_body;
use crate::engine::verdict::tests::driver;
use crate::engine::Engine;

fn body_with(marker: &Path, commands: &str) -> SeatBody {
    let mut command = driver(&json!({"result": "complete"}));
    command[2] = format!(
        "set -e\n{}\ntouch '{}'\n{}",
        commands,
        marker.display(),
        command[2]
    );
    single_body(command)
}

fn drive_parked(engine: &mut Engine) -> (Vec<brokkr_core::EventEnvelope>, Value) {
    let run = engine.drive().unwrap().state.run;
    assert_eq!(run.park_reason(), Some(&ParkReason::GateChangedTree));
    let events = engine.store.load(&engine.run_id).unwrap();
    let parked = events
        .iter()
        .find(|event| event.event_type == EventType::RunParked)
        .map(|event| event.payload.clone())
        .expect("a refused close parks the run");
    (events, parked)
}

fn assert_settled_refusal(events: &[brokkr_core::EventEnvelope], parked: &Value) {
    assert_eq!(parked["reason"], "GATE-CHANGED-TREE");
    assert_eq!(parked["cause"]["kind"], "ruled");
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_type == EventType::EffectStarted)
            .count(),
        1,
        "one body started before the close"
    );
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_type == EventType::EffectSucceeded)
            .count(),
        0,
        "a refused close settles no success"
    );
    let terminal: Vec<_> = events
        .iter()
        .filter(|event| event.event_type == EventType::EffectIndeterminate)
        .collect();
    assert_eq!(terminal.len(), 1, "one indeterminate settlement");
    let reason = terminal[0].payload["reason"].as_str().unwrap();
    let compact = reason.strip_prefix("GATE-CHANGED-TREE ").unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(compact).unwrap(),
        parked["evidence"]
    );
}

fn canonical(path: &Path) -> String {
    brokkr_hands::hands::CanonicalPath::of(path)
        .unwrap()
        .as_path()
        .display()
        .to_string()
}

fn replay_same_park(engine: &mut Engine, events: &[brokkr_core::EventEnvelope]) {
    let replay = engine.drive().unwrap();
    assert_eq!(
        replay.state.run.park_reason(),
        Some(&ParkReason::GateChangedTree)
    );
    let after = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(after.len(), events.len(), "replay appends nothing");
}

#[test]
fn external_mods_repoint_refuses_for_work_and_gate_seats_naming_the_link() {
    for all_gate in [false, true] {
        let fixture = Layout::Route(Route::ExternalMods).build();
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("ran");
        let gitfile = fixture.repo.join("lib/.git");
        let gitfile_bytes = std::fs::read(&gitfile).unwrap();
        let old_store = fixture.root.join("old/lib");
        let new_store = fixture.root.join("new/lib");
        let old_config = std::fs::read(old_store.join("config")).unwrap();
        let new_config = std::fs::read(new_store.join("config")).unwrap();
        let commands = format!(
            "ln -sfn '{}' '{}'",
            fixture.root.join("new").display(),
            fixture.repo.join("mods").display()
        );
        let gate = if all_gate {
            GateAssessment::AllGate
        } else {
            GateAssessment::ContainsWork(WorkSite::seat())
        };
        let (dir, mut engine) = engine_for_fixture(
            &fixture,
            Boundary::Namespace,
            gate,
            body_with(&marker, &commands),
        );
        let (events, parked) = drive_parked(&mut engine);
        assert_settled_refusal(&events, &parked);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": canonical(&fixture.repo.join("mods"))}),
            "all_gate={all_gate}"
        );
        assert!(marker.exists());
        assert_eq!(std::fs::read(&gitfile).unwrap(), gitfile_bytes);
        assert_eq!(std::fs::read(old_store.join("config")).unwrap(), old_config);
        assert_eq!(std::fs::read(new_store.join("config")).unwrap(), new_config);
        replay_same_park(&mut engine, &events);
        drop(dir);
    }
}

#[test]
fn competing_fifo_ignore_file_stops_at_the_earlier_close_record_or_reaches_the_ignored_deadline() {
    // 1. A new info file beside a FIFO ignore file refuses at the addition
    //    before any Git read.
    {
        let fixture = Layout::Ordinary(Ordinary::Plain).build();
        std::fs::create_dir_all(fixture.repo.join(".git/info")).unwrap();
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("ran");
        let added = fixture.repo.join(".git/info/added");
        let commands = format!(
            "printf 'new\\n' > '{}'\nrm -f .gitignore\nmkfifo .gitignore\n",
            added.display()
        );
        let (dir, mut engine) = engine_for_fixture(
            &fixture,
            Boundary::Namespace,
            GateAssessment::ContainsWork(WorkSite::seat()),
            body_with(&marker, &commands),
        );
        let (events, parked) =
            with_question_deadline(Duration::from_millis(500), || drive_parked(&mut engine));
        assert_settled_refusal(&events, &parked);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": canonical(&added)})
        );
        replay_same_park(&mut engine, &events);
        drop(dir);
    }

    // 2. A scope directory replaced by a symlink beside a FIFO ignore file
    //    refuses at the symlink before any Git read.
    {
        let fixture = Layout::Ordinary(Ordinary::Plain).build();
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("ran");
        let src = fixture.repo.join("src");
        let commands = format!(
            "mv '{}' '{}'\nln -s src-real '{}'\nrm -f .gitignore\nmkfifo .gitignore\n",
            src.display(),
            fixture.repo.join("src-real").display(),
            src.display()
        );
        let (dir, mut engine) = engine_for_fixture(
            &fixture,
            Boundary::Namespace,
            GateAssessment::ContainsWork(WorkSite::seat()),
            body_with(&marker, &commands),
        );
        let (events, parked) =
            with_question_deadline(Duration::from_millis(500), || drive_parked(&mut engine));
        assert_settled_refusal(&events, &parked);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": canonical(&src)})
        );
        replay_same_park(&mut engine, &events);
        drop(dir);
    }

    // 3. Removing an eligible scope directory refuses nothing by comparison,
    //    so the close reaches the ignored data question and its deadline over
    //    the FIFO ignore file.
    {
        let fixture = Layout::Ordinary(Ordinary::Plain).build();
        let untracked = fixture.repo.join("untracked");
        std::fs::create_dir(&untracked).unwrap();
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("ran");
        let commands = format!(
            "rmdir '{}'\nrm -f .gitignore\nmkfifo .gitignore\n",
            untracked.display()
        );
        let (dir, mut engine) = engine_for_fixture(
            &fixture,
            Boundary::Namespace,
            GateAssessment::ContainsWork(WorkSite::seat()),
            body_with(&marker, &commands),
        );
        let (events, parked) =
            with_question_deadline(Duration::from_millis(300), || drive_parked(&mut engine));
        assert_settled_refusal(&events, &parked);
        assert_eq!(
            parked["evidence"]["close_question"],
            json!(canonical(&fixture.repo)),
            "{}",
            parked["evidence"]
        );
        assert_eq!(parked["evidence"]["cause"]["question"], "ignored");
        assert_eq!(parked["evidence"]["cause"]["outcome"], "deadline");
        replay_same_park(&mut engine, &events);
        drop(dir);
    }
}

#[test]
fn direct_edits_to_the_tracked_hook_and_operated_include_refuse_at_their_files() {
    // The tracked hook, independent of a branch switch.
    {
        let fixture = Layout::Ordinary(Ordinary::Hooks(Hooks::Relative)).build();
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("ran");
        let hook = fixture.repo.join(".githooks/pre-commit");
        let commands = format!(
            "printf 'direct edit\\n' > '{}'\nchmod 755 '{}'\n",
            hook.display(),
            hook.display()
        );
        let (dir, mut engine) = engine_for_fixture(
            &fixture,
            Boundary::Namespace,
            GateAssessment::ContainsWork(WorkSite::seat()),
            body_with(&marker, &commands),
        );
        let (events, parked) = drive_parked(&mut engine);
        assert_settled_refusal(&events, &parked);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": canonical(&hook)})
        );
        assert_eq!(std::fs::read(&hook).unwrap(), b"direct edit\n");
        replay_same_park(&mut engine, &events);
        drop(dir);
    }
    // The operated include file.
    {
        let fixture = Layout::Route(Route::Include(Include::TrackedInclude)).build();
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("ran");
        let include = fixture.repo.join("tools/git.config");
        let commands = format!(
            "printf '[fixture]\\n\\tobservation = direct-edit\\n' > '{}'\n",
            include.display()
        );
        let (dir, mut engine) = engine_for_fixture(
            &fixture,
            Boundary::Namespace,
            GateAssessment::ContainsWork(WorkSite::seat()),
            body_with(&marker, &commands),
        );
        let (events, parked) = drive_parked(&mut engine);
        assert_settled_refusal(&events, &parked);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": canonical(&include)})
        );
        assert_eq!(
            std::fs::read(&include).unwrap(),
            b"[fixture]\n\tobservation = direct-edit\n"
        );
        replay_same_park(&mut engine, &events);
        drop(dir);
    }
}

#[test]
fn container_global_file_and_hook_creations_refuse_at_the_first_new_component() {
    // 1. Absent $HOME/.gitconfig beside an existing $HOME/.config/git.
    {
        let fixture = Layout::Route(Route::MissingGlobal).build();
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("ran");
        let file = fixture.root.join("home/.gitconfig");
        let commands = format!(
            "printf '[fixture]\\n\\tobservation = created\\n' > '{}'\n",
            file.display()
        );
        let (dir, mut engine) = engine_for_fixture(
            &fixture,
            Boundary::Container,
            GateAssessment::ContainsWork(WorkSite::seat()),
            body_with(&marker, &commands),
        );
        let (events, parked) = drive_parked(&mut engine);
        assert_settled_refusal(&events, &parked);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": canonical(&file)})
        );
        assert_eq!(
            std::fs::read(&file).unwrap(),
            b"[fixture]\n\tobservation = created\n"
        );
        replay_same_park(&mut engine, &events);
        drop(dir);
    }
    // 2. Creating $HOME/.config/git/config where .config is initially absent
    //    refuses at the first new component `$HOME/.config`.
    {
        let fixture = Layout::Ordinary(Ordinary::Plain).build();
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("ran");
        let config = fixture.root.join("home/.config/git/config");
        let commands = format!(
            "mkdir -p '{}'\nprintf '[fixture]\\n\\tobservation = created\\n' > '{}'\n",
            config.parent().unwrap().display(),
            config.display()
        );
        let (dir, mut engine) = engine_for_fixture(
            &fixture,
            Boundary::Container,
            GateAssessment::ContainsWork(WorkSite::seat()),
            body_with(&marker, &commands),
        );
        let (events, parked) = drive_parked(&mut engine);
        assert_settled_refusal(&events, &parked);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": canonical(&fixture.root.join("home/.config"))})
        );
        replay_same_park(&mut engine, &events);
        drop(dir);
    }
    // 3. A new 0644 hook child in a globally configured existing hooks
    //    directory refuses at the child.
    {
        let fixture = Layout::Route(Route::Environment(
            brokkr_hands::hands::corpus::Environment::Global,
        ))
        .build();
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("ran");
        let child = fixture.root.join("home/hooks/post-checkout");
        let commands = format!(
            "printf '#!/bin/sh\\n' > '{}'\nchmod 644 '{}'\n",
            child.display(),
            child.display()
        );
        let (dir, mut engine) = engine_for_fixture(
            &fixture,
            Boundary::Container,
            GateAssessment::ContainsWork(WorkSite::seat()),
            body_with(&marker, &commands),
        );
        let (events, parked) = drive_parked(&mut engine);
        assert_settled_refusal(&events, &parked);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": canonical(&child)})
        );
        assert_eq!(std::fs::read(&child).unwrap(), b"#!/bin/sh\n");
        replay_same_park(&mut engine, &events);
        drop(dir);
    }
}

#[test]
fn tracked_branch_switch_and_conditional_hooks_activation_refuse_at_the_selected_path() {
    // CL6: the tracked hook changes bytes on a branch switch.
    {
        let fixture = Layout::Ordinary(Ordinary::Hooks(Hooks::Relative)).build();
        fixture.run(&fixture.repo, &["switch", "-c", "other"]);
        std::fs::write(fixture.repo.join(".githooks/pre-commit"), "other\n").unwrap();
        fixture.run(&fixture.repo, &["commit", "-am", "other"]);
        fixture.run(&fixture.repo, &["switch", "-q", "main"]);
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("ran");
        let (dir, mut engine) = engine_for_fixture(
            &fixture,
            Boundary::Namespace,
            GateAssessment::ContainsWork(WorkSite::seat()),
            body_with(&marker, "git switch -q other\n"),
        );
        let (events, parked) = drive_parked(&mut engine);
        assert_settled_refusal(&events, &parked);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": canonical(&fixture.repo.join(".githooks/pre-commit"))})
        );
        assert_eq!(
            std::fs::read(fixture.repo.join(".githooks/pre-commit")).unwrap(),
            b"other\n"
        );
        replay_same_park(&mut engine, &events);
        drop(dir);
    }
    // CL2: switching to feat/x activates the conditional relative hooks
    // path; creating the inert child refuses at `.feathooks`.
    {
        let fixture = Layout::Ordinary(Ordinary::Plain).build();
        let config = fixture.repo.join("tools/feat.cfg");
        std::fs::create_dir_all(config.parent().unwrap()).unwrap();
        std::fs::write(&config, "[core]\n hooksPath = .feathooks\n").unwrap();
        fixture.run(
            &fixture.repo,
            &[
                "config",
                "includeIf.onbranch:feat/**.path",
                "../tools/feat.cfg",
            ],
        );
        fixture.run(&fixture.repo, &["branch", "feat/x"]);
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("ran");
        let child = fixture.repo.join(".feathooks/post-index-change");
        let commands = format!(
            "git switch -q feat/x\nmkdir -p '{}'\nprintf 'feature\\n' > '{}'\nchmod 644 '{}'\n",
            child.parent().unwrap().display(),
            child.display(),
            child.display()
        );
        let (dir, mut engine) = engine_for_fixture(
            &fixture,
            Boundary::Namespace,
            GateAssessment::ContainsWork(WorkSite::seat()),
            body_with(&marker, &commands),
        );
        let (events, parked) = drive_parked(&mut engine);
        assert_settled_refusal(&events, &parked);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": canonical(&fixture.repo.join(".feathooks"))})
        );
        assert_eq!(std::fs::read(&child).unwrap(), b"feature\n");
        replay_same_park(&mut engine, &events);
        drop(dir);
    }
}

#[test]
fn a_fifo_ignore_file_left_after_a_successful_arm_refuses_as_a_close_deadline() {
    let fixture = Layout::Ordinary(Ordinary::Plain).build();
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("ran");
    let (dir, mut engine) = engine_for_fixture(
        &fixture,
        Boundary::Namespace,
        GateAssessment::ContainsWork(WorkSite::seat()),
        body_with(&marker, "rm -f .gitignore\nmkfifo .gitignore\n"),
    );
    let (events, parked) =
        with_question_deadline(Duration::from_millis(300), || drive_parked(&mut engine));
    assert_settled_refusal(&events, &parked);
    assert_eq!(parked["evidence"]["cause"]["question"], "ignored");
    assert_eq!(parked["evidence"]["cause"]["outcome"], "deadline");
    replay_same_park(&mut engine, &events);
    drop(dir);
}

#[test]
fn nested_invalid_index_close_stops_at_the_nested_stage_question() {
    let fixture = Layout::Route(Route::NestedKind(NestedKind::Nested)).build();
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("ran");
    let index = fixture.repo.join("nested/.git/index");
    let commands = format!("printf 'bad' > '{}'\n", index.display());
    let (dir, mut engine) = engine_for_fixture(
        &fixture,
        Boundary::Namespace,
        GateAssessment::ContainsWork(WorkSite::seat()),
        body_with(&marker, &commands),
    );
    let (events, parked) = drive_parked(&mut engine);
    assert_settled_refusal(&events, &parked);
    assert_eq!(
        parked["evidence"]["close_question"],
        json!(canonical(&fixture.repo.join("nested")))
    );
    assert_eq!(parked["evidence"]["cause"]["question"], "index-stage");
    assert_eq!(
        parked["evidence"]["cause"]["outcome"],
        json!({"failed": {"code": 128}})
    );
    let diagnostic = parked["evidence"]["cause"]["diagnostic"].as_str().unwrap();
    assert!(diagnostic.contains("index"), "{diagnostic}");
    replay_same_park(&mut engine, &events);
    drop(dir);
}

#[test]
fn held_include_and_hook_writes_refuse_for_each_module_form() {
    use brokkr_hands::hands::corpus::Held;
    for module in [Held::Lib, Held::Vendor, Held::LinkedVendor] {
        for hook in [false, true] {
            let fixture = Layout::Route(Route::Held { module, hook }).build();
            let probe = tempfile::tempdir().unwrap();
            let marker = probe.path().join("ran");
            let include = fixture.repo.join("tools/x.cfg");
            let entry = fixture.repo.join("H/post-checkout");
            let (commands, expected) = if hook {
                (
                    format!(
                        "printf 'edited entry\\n' > '{}'\nchmod 644 '{}'\n",
                        entry.display(),
                        entry.display()
                    ),
                    entry.clone(),
                )
            } else {
                (
                    format!(
                        "printf '[fixture]\\n\\tobservation = edited\\n' > '{}'\n",
                        include.display()
                    ),
                    include.clone(),
                )
            };
            let (dir, mut engine) = engine_for_fixture(
                &fixture,
                Boundary::Namespace,
                GateAssessment::ContainsWork(WorkSite::seat()),
                body_with(&marker, &commands),
            );
            let (events, parked) = drive_parked(&mut engine);
            assert_settled_refusal(&events, &parked);
            assert_eq!(
                parked["evidence"],
                json!({"direction_changed": canonical(&expected)}),
                "{module:?} hook={hook} {}",
                parked["evidence"]
            );
            if hook {
                assert_eq!(std::fs::read(&entry).unwrap(), b"edited entry\n");
            } else {
                assert_eq!(
                    std::fs::read(&include).unwrap(),
                    b"[fixture]\n\tobservation = edited\n"
                );
            }
            replay_same_park(&mut engine, &events);
            drop(dir);
        }
    }
}
