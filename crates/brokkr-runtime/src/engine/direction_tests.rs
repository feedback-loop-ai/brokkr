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
        let mut fixture = Layout::Route(Route::ExternalMods).build();
        let launcher = brokkr_hands::hands::corpus::Launcher::install(&mut fixture);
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
        let starts = launcher.decode().unwrap();
        let tails: Vec<_> = starts
            .iter()
            .map(|start| crate::engine::arm_refusal_tests::request_tail(&start.argv_strings()))
            .collect();
        let heads = tails
            .iter()
            .filter(|tail| tail.as_slice() == ["rev-parse", "HEAD"])
            .count();
        assert_eq!(
            heads,
            if all_gate { 1 } else { 0 },
            "all_gate={all_gate}: zero close gate HEAD reads: {tails:?}"
        );
        let expected_reads = if all_gate { 1 } else { 0 };
        let raw = tails
            .iter()
            .filter(|tail| {
                tail.first().is_some_and(|verb| verb == "diff")
                    && tail.contains(&"--raw".to_string())
                    && !tail.contains(&"--cached".to_string())
            })
            .count();
        assert_eq!(
            raw, expected_reads,
            "all_gate={all_gate}: only the arm-time tree read set: {tails:?}"
        );
        let cached = tails
            .iter()
            .filter(|tail| {
                tail.first().is_some_and(|verb| verb == "diff")
                    && tail.contains(&"--cached".to_string())
            })
            .count();
        assert_eq!(
            cached, expected_reads,
            "all_gate={all_gate}: only the arm-time cached tree read: {tails:?}"
        );
        let flags = tails
            .iter()
            .filter(|tail| tail.starts_with(&["ls-files".to_string(), "-v".to_string()]))
            .count();
        assert_eq!(
            flags, expected_reads,
            "all_gate={all_gate}: only the arm-time flag read: {tails:?}"
        );
        let before_replay = starts.len();
        replay_same_park(&mut engine, &events);
        assert_eq!(
            launcher.decode().unwrap().len(),
            before_replay,
            "replay runs no Git"
        );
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

#[test]
fn ignored_nested_git_and_common_changes_refuse_with_early_stop_and_replay() {
    use crate::engine::arm_refusal_tests::{assert_attempts_started, request_tail};
    use brokkr_hands::hands::corpus::{Launcher, NestedKind as Nested};
    use brokkr_hands::hands::with_launch_attempts;

    for kind in [Nested::IgnoredLink, Nested::IgnoredCommon] {
        for all_gate in [false, true] {
            let mut fixture = Layout::Route(Route::NestedKind(kind)).build();
            let launcher = Launcher::install(&mut fixture);
            let config = fixture.repo.join("hidden/config");
            let before = std::fs::read(&config).unwrap();
            let probe = tempfile::tempdir().unwrap();
            let marker = probe.path().join("ran");
            let commands = format!(
                "printf '\\n[fixture]\\n\\tobservation = edited\\n' >> '{}'",
                config.display()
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
            let ((events, parked), attempts) = with_launch_attempts(|| drive_parked(&mut engine));
            assert_settled_refusal(&events, &parked);
            assert_eq!(
                parked["evidence"],
                json!({"direction_changed": canonical(&config)}),
                "{kind:?} all_gate={all_gate}"
            );
            let mut expected = before.clone();
            expected.extend_from_slice(b"\n[fixture]\n\tobservation = edited\n");
            assert_eq!(std::fs::read(&config).unwrap(), expected);
            let starts = launcher.decode().unwrap();
            assert_attempts_started(&attempts, &starts);
            let heads = starts
                .iter()
                .filter(|start| request_tail(&start.argv_strings()) == ["rev-parse", "HEAD"])
                .count();
            assert_eq!(
                heads,
                if all_gate { 1 } else { 0 },
                "{kind:?} all_gate={all_gate}: no close gate HEAD read"
            );
            let replay_calls = starts.len();
            replay_same_park(&mut engine, &events);
            assert_eq!(
                launcher.decode().unwrap().len(),
                replay_calls,
                "{kind:?} all_gate={all_gate}: replay runs no Git"
            );
            drop(dir);
        }
    }
}

fn copy_directory(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        let kind = entry.file_type().unwrap();
        if kind.is_dir() {
            copy_directory(&entry.path(), &target);
        } else if kind.is_symlink() {
            let link = std::fs::read_link(entry.path()).unwrap();
            std::os::unix::fs::symlink(link, target).unwrap();
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

#[test]
fn container_external_commondir_symlink_repoint_refuses_with_early_stop() {
    use crate::engine::arm_refusal_tests::assert_attempts_started;
    use brokkr_hands::hands::corpus::Launcher;
    use brokkr_hands::hands::with_launch_attempts;

    let mut fixture = Layout::Ordinary(brokkr_hands::hands::corpus::Ordinary::Module).build();
    let launcher = Launcher::install(&mut fixture);
    let outside = fixture.root.join("outside");
    std::fs::create_dir(&outside).unwrap();
    let link = outside.join("link");
    let module_git = {
        let gitfile = fixture.repo.join("lib/.git");
        let text = std::fs::read_to_string(&gitfile).unwrap();
        fixture
            .repo
            .join("lib")
            .join(text.trim().strip_prefix("gitdir:").unwrap().trim())
            .canonicalize()
            .unwrap()
    };
    let old = module_git.clone();
    let copy = outside.join("copy");
    copy_directory(&old, &copy);
    for (path, value) in [(&old, "old"), (&copy, "new")] {
        let config = path.join("config");
        let mut text = std::fs::read_to_string(&config).unwrap();
        text.push_str(&format!("\n[fixture]\n\tobservation = {value}\n"));
        std::fs::write(&config, text).unwrap();
    }
    let commondir = module_git.join("commondir");
    std::fs::write(&commondir, "../../../../outside/link\n").unwrap();
    std::os::unix::fs::symlink(&old, &link).unwrap();
    let control_before = fixture.output(
        &fixture.repo.join("lib"),
        &["config", "--get", "fixture.observation"],
    );
    assert_eq!(control_before.stdout, b"old\n");

    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("ran");
    let commands = format!("ln -sfn '{}' '{}'", copy.display(), link.display());
    let (dir, mut engine) = engine_for_fixture(
        &fixture,
        Boundary::Container,
        GateAssessment::ContainsWork(WorkSite::seat()),
        body_with(&marker, &commands),
    );
    let (end, attempts) = with_launch_attempts(|| engine.drive());
    let end = end.unwrap();
    let events = engine.store.load(&engine.run_id).unwrap();
    let parked = events
        .iter()
        .find(|event| event.event_type == EventType::RunParked)
        .map(|event| event.payload.clone())
        .unwrap_or(Value::Null);
    assert_eq!(
        end.state.run.park_reason(),
        Some(&ParkReason::GateChangedTree),
        "state={:?} marker={} parked={} events={:?}",
        end.state.run,
        marker.exists(),
        parked,
        events
            .iter()
            .map(|e| e.event_type.as_str())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        parked["evidence"],
        json!({"direction_changed": canonical(&link)}),
        "{}",
        parked["evidence"]
    );
    assert_settled_refusal(&events, &parked);
    assert_eq!(std::fs::read_link(&link).unwrap(), copy);
    assert!(marker.exists());
    let starts = launcher.decode().unwrap();
    assert_attempts_started(&attempts, &starts);
    let replay_calls = starts.len();
    replay_same_park(&mut engine, &events);
    assert_eq!(launcher.decode().unwrap().len(), replay_calls);

    let control_after = fixture.output(
        &fixture.repo.join("lib"),
        &["config", "--get", "fixture.observation"],
    );
    assert_eq!(control_after.stdout, b"new\n");
    let common = fixture.output(
        &fixture.repo.join("lib"),
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    assert_eq!(
        String::from_utf8(common.stdout).unwrap().trim_end(),
        canonical(&copy)
    );
    drop(dir);
}

#[test]
fn container_boundary_settles_a_setsid_child_before_drive_returns() {
    use std::os::unix::fs::PermissionsExt;

    let fixture = Layout::Ordinary(Ordinary::Plain).build();
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("ran");
    let pid_file = probe.path().join("child.pid");
    let started = probe.path().join("child.started");
    let sentinel = fixture.repo.join(".githooks/late-child");
    std::fs::create_dir(fixture.repo.join(".githooks")).unwrap();
    let child = probe.path().join("spawn-child.sh");
    let script = format!(
        "#!/bin/sh\n\
         if command -v setsid >/dev/null 2>&1; then\n\
           exec setsid sh -c 'echo $$ > \"$1\"; touch \"$2\"; sleep 1; printf x > \"$3\"' _ '{}' '{}' '{}' </dev/null >/dev/null 2>&1\n\
         else\n\
           exec perl -MPOSIX -e 'POSIX::setsid(); open my $f, \">\", $ARGV[0]; print $f $$; close $f; open my $s, \">\", $ARGV[1]; close $s; sleep 1; open my $o, \">\", $ARGV[2]; print $o \"x\"; close $o;' '{}' '{}' '{}'\n\
         fi\n",
        pid_file.display(),
        started.display(),
        sentinel.display(),
        pid_file.display(),
        started.display(),
        sentinel.display()
    );
    std::fs::write(&child, script).unwrap();
    std::fs::set_permissions(&child, std::fs::Permissions::from_mode(0o755)).unwrap();
    let commands = format!(
        "sh '{}' & \nwhile [ ! -f '{}' ]; do sleep 0.01; done\n",
        child.display(),
        started.display()
    );
    let (dir, mut engine) = engine_for_fixture(
        &fixture,
        Boundary::Container,
        GateAssessment::ContainsWork(WorkSite::seat()),
        body_with(&marker, &commands),
    );
    let end = engine.drive().unwrap();
    assert_eq!(
        end.state.run.park_reason(),
        None,
        "the clean control completes"
    );
    assert!(started.exists(), "the setsid child started");
    let pid: i32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    assert!(!sentinel.exists(), "no sentinel at settlement");
    let alive = std::process::Command::new("/bin/kill")
        .args(["-0", &pid.to_string()])
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap()
        .success();
    assert!(!alive, "the setsid child is gone when drive returns");
    std::thread::sleep(Duration::from_millis(1300));
    assert!(
        !sentinel.exists(),
        "the child wrote nothing after settlement"
    );
    drop(dir);
}

#[test]
fn lfs_extra_file_refuses_for_both_starting_states() {
    use brokkr_hands::hands::corpus::Ordinary as Case;
    for seeded in [false, true] {
        let fixture = Layout::Ordinary(Case::Lfs { seeded }).build();
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("ran");
        let extra = fixture.repo.join(".git/lfs/extra");
        let commands = "mkdir -p .git/lfs/objects/aa/bb\nprintf 'data\\n' > .git/lfs/objects/aa/bb/object\nprintf 'x\\n' > .git/lfs/extra\n";
        let (dir, mut engine) = engine_for_fixture(
            &fixture,
            Boundary::Namespace,
            GateAssessment::ContainsWork(WorkSite::seat()),
            body_with(&marker, commands),
        );
        let (events, parked) = drive_parked(&mut engine);
        assert_settled_refusal(&events, &parked);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": canonical(&extra)}),
            "seeded={seeded}"
        );
        assert_eq!(std::fs::read(&extra).unwrap(), b"x\n");
        replay_same_park(&mut engine, &events);
        drop(dir);
    }
}

#[test]
fn initialized_module_invalid_index_close_stops_at_the_module_question() {
    let fixture = Layout::Ordinary(Ordinary::Module).build();
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("ran");
    let module_store = fixture.repo.join(".git/modules/lib");
    let module_top = fixture.repo.join("lib");
    let index = module_store.join("index");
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
        json!(canonical(&module_top)),
        "{}",
        parked["evidence"]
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

fn data_question_starts(starts: &[brokkr_hands::hands::corpus::LaunchStart]) -> usize {
    starts
        .iter()
        .filter(|start| {
            let argv = start.argv_strings();
            argv.iter().any(|arg| arg == "ls-files")
                && argv
                    .iter()
                    .any(|arg| arg == "--stage" || arg == "--ignored")
        })
        .count()
}

fn flood_commands(change_config: bool) -> String {
    let mut commands = String::new();
    if change_config {
        commands.push_str("git config fixture.observation other\n");
    }
    commands.push_str(
        "mkdir .git/info/flood\ni=0\nwhile [ \"$i\" -lt 520 ]; do n=$(printf '%03d' \"$i\"); printf x > \".git/info/flood/entry-$n\"; i=$((i+1)); done\n",
    );
    commands
}

#[test]
fn cc9_post_arm_floods_refuse_before_close_data_questions_and_config_change_wins() {
    use brokkr_hands::hands::corpus::Launcher;
    for (change_config, expected) in [(false, "budget"), (true, "config")] {
        // Clean control: arm over the same 510 entries, no body writes.
        let mut clean = Layout::Ordinary(Ordinary::Plain).build();
        clean.prepare_flood();
        let clean_launcher = Launcher::install(&mut clean);
        let clean_probe = tempfile::tempdir().unwrap();
        let clean_marker = clean_probe.path().join("ran");
        let (clean_dir, mut clean_engine) = engine_for_fixture(
            &clean,
            Boundary::Namespace,
            GateAssessment::ContainsWork(WorkSite::seat()),
            body_with(&clean_marker, ":"),
        );
        let clean_end = clean_engine.drive().unwrap();
        assert_eq!(clean_end.state.run.park_reason(), None);
        let clean_starts = clean_launcher.decode().unwrap();

        let mut fixture = Layout::Ordinary(Ordinary::Plain).build();
        fixture.prepare_flood();
        let launcher = Launcher::install(&mut fixture);
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("ran");
        let (dir, mut engine) = engine_for_fixture(
            &fixture,
            Boundary::Namespace,
            GateAssessment::ContainsWork(WorkSite::seat()),
            body_with(&marker, &flood_commands(change_config)),
        );
        let (events, parked) = drive_parked(&mut engine);
        assert_settled_refusal(&events, &parked);
        let expected_evidence = if expected == "config" {
            json!({"direction_changed": canonical(&fixture.repo.join(".git/config"))})
        } else {
            json!({"direction_manifest_too_large": canonical(&fixture.repo.join(".git/info/flood/entry-001"))})
        };
        assert_eq!(
            parked["evidence"], expected_evidence,
            "change_config={change_config}"
        );
        assert!(marker.exists());
        let starts = launcher.decode().unwrap();
        assert_eq!(
            data_question_starts(&starts),
            2,
            "change_config={change_config}: only the arm's IndexStage and Ignored questions"
        );
        assert_eq!(
            data_question_starts(&clean_starts),
            6,
            "the matched clean control exercises the close data questions"
        );
        let before_replay = starts.len();
        replay_same_park(&mut engine, &events);
        assert_eq!(launcher.decode().unwrap().len(), before_replay);
        drop(dir);
        drop(clean_dir);
    }
}

#[test]
fn combined_shared_and_held_hook_edits_name_the_first_path_for_each_state() {
    use brokkr_hands::hands::corpus::{Held, Launcher};
    for (existing_hook, first) in [(false, "shared"), (true, "hook")] {
        let mut fixture = Layout::Route(Route::Held {
            module: Held::Lib,
            hook: existing_hook,
        })
        .build();
        let shared = fixture.root.join("home/.gitconfig");
        std::fs::write(&shared, "[fixture]\n\tobservation = shared\n").unwrap();
        let launcher = Launcher::install(&mut fixture);
        let hook = fixture.repo.join("H/post-checkout");
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("ran");
        let commands = format!(
            "printf '#!/bin/sh\\n' > '{}'\nchmod 644 '{}'\nprintf '[fixture]\\n\\tobservation = edited-shared\\n' > '{}'\n",
            hook.display(),
            hook.display(),
            shared.display()
        );
        let (dir, mut engine) = engine_for_fixture(
            &fixture,
            Boundary::Namespace,
            GateAssessment::ContainsWork(WorkSite::seat()),
            body_with(&marker, &commands),
        );
        let (events, parked) = drive_parked(&mut engine);
        assert_settled_refusal(&events, &parked);
        let expected = if first == "shared" {
            canonical(&shared)
        } else {
            canonical(&hook)
        };
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": expected}),
            "existing_hook={existing_hook}"
        );
        assert_eq!(std::fs::read(&hook).unwrap(), b"#!/bin/sh\n");
        assert_eq!(
            std::fs::read(&shared).unwrap(),
            b"[fixture]\n\tobservation = edited-shared\n"
        );
        let starts = launcher.decode().unwrap();
        let replay_calls = starts.len();
        replay_same_park(&mut engine, &events);
        assert_eq!(launcher.decode().unwrap().len(), replay_calls);
        drop(dir);
    }
}
