use super::tests::{engine, event, git_commit, member, single_body, state, step_body};
use super::verdict::tests::driver;
use super::*;
use crate::bundle::{GateAssessment, Limits, SeatClass, StepBody};
use brokkr_core::gate_moved_head::{self, MovedHead};

fn marked(start: Option<&str>, end: Option<&str>) -> String {
    gate_moved_head::encode(&MovedHead {
        head_at_end: end.map(str::to_string),
        head_at_start: start.map(str::to_string),
    })
}

fn evidence(reasons: &[&str]) -> String {
    let events: Vec<_> = reasons
        .iter()
        .map(|reason| {
            event(
                EventType::EffectIndeterminate,
                json!({"effect_id": "e1", "attempt_id": "a1", "reason": reason}),
            )
        })
        .collect();
    gate_evidence(&events, gate_moved_head::decode).to_string()
}

/// The evidence a parked run carries is the newest marked indeterminate's
/// that reads as JSON, in the bytes the reason packed: both heads, a `null`
/// head that could not be read, or whatever JSON the marker carries, as the
/// pre-codec reader echoed it. Evidence that does not read is passed over,
/// so a run with none left parks with `{}`.
#[test]
fn a_parked_run_carries_the_newest_marked_evidence_byte_for_byte() {
    let both = marked(Some("aaa"), Some("bbb"));
    let start_unread = marked(None, Some("bbb"));
    let older = marked(Some("old"), Some("aaa"));
    let extra_key = r#"GATE-MOVED-HEAD {"head_at_end":"b","head_at_start":"a","x":1}"#;
    for (reasons, bytes) in [
        (
            vec![both.as_str()],
            r#"{"head_at_end":"bbb","head_at_start":"aaa"}"#,
        ),
        (
            vec![start_unread.as_str()],
            r#"{"head_at_end":"bbb","head_at_start":null}"#,
        ),
        (
            vec![older.as_str(), both.as_str()],
            r#"{"head_at_end":"bbb","head_at_start":"aaa"}"#,
        ),
        (
            vec![older.as_str(), extra_key],
            r#"{"head_at_end":"b","head_at_start":"a","x":1}"#,
        ),
        (vec!["GATE-MOVED-HEAD 42"], "42"),
        (
            vec![older.as_str(), "GATE-MOVED-HEAD not json"],
            r#"{"head_at_end":"aaa","head_at_start":"old"}"#,
        ),
        (vec!["GATE-MOVED-HEAD not json"], "{}"),
        (vec!["effect e1 indeterminate: timed out"], "{}"),
    ] {
        assert_eq!(evidence(&reasons), bytes, "{reasons:?}");
    }
}

fn editing(commands: &str, result: &str) -> Vec<String> {
    let mut driver = driver(&json!({"result": result}));
    driver[2] = format!("set -e\n{commands}\n{}", driver[2]);
    driver
}

fn start(body: SeatBody, gate: GateAssessment, with_head: bool) -> (tempfile::TempDir, Engine) {
    let (dir, mut engine) = engine(body);
    let seat = engine.bundle.seats.get_mut("work").unwrap();
    seat.gate = gate;
    seat.limits = Limits::default();
    let work = engine
        .bundle
        .machine
        .rules
        .iter_mut()
        .find(|rule| rule.id == "WORK")
        .unwrap();
    work.next = Some("done".into());
    if with_head {
        std::fs::write(engine.repo.join(".gitignore"), "ignored\n/.forge/\n").unwrap();
        git_commit(&engine.repo, "base");
    }
    (dir, engine)
}

fn start_gate(commands: &str) -> (tempfile::TempDir, Engine) {
    gate(commands, true)
}

fn gate(commands: &str, with_head: bool) -> (tempfile::TempDir, Engine) {
    start(
        single_body(editing(commands, "complete")),
        GateAssessment::AllGate,
        with_head,
    )
}

fn git(repo: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .trim_end()
        .to_string()
}

/// Drives the gate to its park on `reason`: the journal, and the payload of
/// its `run/parked`.
fn parked_on(engine: &mut Engine, reason: ParkReason) -> (Vec<EventEnvelope>, Value) {
    let run = engine.drive().unwrap().state.run;
    assert_eq!(run.park_reason(), Some(&reason));
    let events = engine.store.load(&engine.run_id).unwrap();
    let parked = events
        .iter()
        .find(|event| event.event_type == EventType::RunParked)
        .map(|event| event.payload.clone())
        .unwrap();
    (events, parked)
}

fn drive_tree_park(engine: &mut Engine, evidence: Value) -> String {
    let (events, parked) = parked_on(engine, ParkReason::GateChangedTree);
    assert_eq!(parked["reason"], "GATE-CHANGED-TREE");
    assert_eq!(parked["cause"]["kind"], "ruled");
    assert_eq!(parked["evidence"], evidence);
    assert_eq!(
        events
            .iter()
            .filter(|event| event.event_type == EventType::EffectSucceeded)
            .count(),
        0
    );
    let terminal = events
        .iter()
        .find(|event| event.event_type == EventType::EffectIndeterminate)
        .unwrap();
    terminal.payload["reason"].as_str().unwrap().to_owned()
}

fn drive_without_tree(engine: &mut Engine) {
    let (reads, count) = heads::TreeReads::counted(vec![None, None]);
    engine.trees = reads;
    assert_eq!(git_head(&engine.repo), None);
    assert_eq!(engine.drive().unwrap().state.run, Run::Completed);
    let journal = engine.store.load(&engine.run_id).unwrap();
    assert_eq!(
        journal
            .iter()
            .find(|event| matches!(
                event.event_type,
                EventType::EffectIndeterminate | EventType::RunParked
            ))
            .map(|event| event.event_type),
        None
    );
    assert_eq!(engine.spans.observed.as_ref().unwrap().head, None);
    assert_eq!(*count.lock().unwrap(), 0);
}

#[test]
fn a_gate_without_a_repository_passes_without_reading_the_tree() {
    let (_dir, mut engine) = gate(":", false);
    drive_without_tree(&mut engine);
}

#[test]
fn a_gate_in_an_unborn_repository_passes_without_reading_the_tree() {
    let (_dir, mut engine) = gate(":", false);
    crate::realms::tests::initialised(&engine.repo);
    drive_without_tree(&mut engine);
}

#[test]
fn a_gates_first_commit_parks_on_moved_head_without_reading_the_tree() {
    let (_dir, mut engine) = gate("git commit -q --allow-empty -m first", false);
    crate::realms::tests::initialised(&engine.repo);
    let (reads, count) = heads::TreeReads::counted(vec![None, None]);
    engine.trees = reads;
    assert_eq!(git_head(&engine.repo), None);
    let (_, parked) = parked_on(&mut engine, ParkReason::GateMovedHead);
    assert_eq!(
        parked["evidence"],
        json!({
            "head_at_end": git_head(&engine.repo).unwrap(),
            "head_at_start": null,
        })
    );
    assert_eq!(*count.lock().unwrap(), 0);
}

#[test]
fn a_gate_that_leaves_a_tracked_edit_parks_with_paths_and_named_stderr() {
    let (_dir, mut engine) = start_gate("printf 'edited' > base.txt\nprintf diagnostic >&2");
    let before = git_head(&engine.repo).unwrap();
    let reason = drive_tree_park(&mut engine, json!({"omitted": 0, "paths": ["base.txt"]}));
    assert_eq!(git_head(&engine.repo), Some(before));
    let digest = brokkr_core::canonical::sha256_bytes(b"diagnostic");
    assert_eq!(
        reason,
        format!(
            "GATE-CHANGED-TREE {{\"omitted\":0,\"paths\":[\"base.txt\"]}}; driver stderr: 10 bytes (first byte: letter; sha256: {})",
            &digest[..16],
        )
    );
}

#[test]
fn a_gate_that_commits_and_edits_still_parks_on_moved_head() {
    let (_dir, mut engine) =
        start_gate("git commit -q --allow-empty -m gate-commit\nprintf 'edited' > base.txt");
    let end = engine.drive().unwrap();
    assert_eq!(
        end.state.run.park_reason(),
        Some(&ParkReason::GateMovedHead)
    );
    assert_eq!(
        std::fs::read(engine.repo.join("base.txt")).unwrap(),
        b"edited"
    );
}

#[test]
fn a_gate_uses_the_dirty_content_it_started_with() {
    let (_dir, mut engine) = start_gate(":");
    assert_eq!(engine.drive().unwrap().state.run, Run::Completed);

    let (_dir, mut engine) = start_gate(":");
    std::fs::write(engine.repo.join("base.txt"), "dirty").unwrap();
    assert_eq!(engine.drive().unwrap().state.run, Run::Completed);

    for command in [
        "printf 'changed further' > base.txt",
        "git restore base.txt",
    ] {
        let (_dir, mut engine) = start_gate(command);
        std::fs::write(engine.repo.join("base.txt"), "dirty").unwrap();
        std::fs::write(
            engine.repo.join(".gitignore"),
            "ignored\n/.forge/\n# dirty too\n",
        )
        .unwrap();
        drive_tree_park(&mut engine, json!({"omitted": 0, "paths": ["base.txt"]}));
    }
}

#[test]
fn a_gate_can_write_untracked_ignored_and_result_files() {
    let (_dir, mut engine) =
        start_gate("mkdir -p .forge/results\nprintf result > .forge/results/gate.json\nprintf scratch > ignored\nprintf new > untracked");
    assert_eq!(engine.drive().unwrap().state.run, Run::Completed);
    for (path, bytes) in [
        (".forge/results/gate.json", "result"),
        ("ignored", "scratch"),
        ("untracked", "new"),
    ] {
        assert_eq!(
            std::fs::read_to_string(engine.repo.join(path)).unwrap(),
            bytes
        );
    }
}

#[test]
fn a_gate_checks_the_staged_content_even_when_the_working_file_matches_head() {
    let (_dir, mut engine) =
        start_gate("printf staged > base.txt\ngit add base.txt\ngit restore --source=HEAD --worktree -- base.txt");
    drive_tree_park(&mut engine, json!({"omitted": 0, "paths": ["base.txt"]}));
    assert_eq!(
        std::fs::read(engine.repo.join("base.txt")).unwrap(),
        b"base"
    );

    let (_dir, mut engine) = start_gate(":");
    std::fs::write(engine.repo.join("base.txt"), "staged").unwrap();
    git(&engine.repo, &["add", "base.txt"]);
    git(
        &engine.repo,
        &["restore", "--source=HEAD", "--worktree", "--", "base.txt"],
    );
    assert_eq!(engine.drive().unwrap().state.run, Run::Completed);
}

#[test]
fn a_gate_checks_files_hidden_by_index_flags() {
    for flag in ["--skip-worktree", "--assume-unchanged"] {
        let commands = format!("git update-index {flag} base.txt\nprintf edited > base.txt");
        let (_dir, mut engine) = start_gate(&commands);
        drive_tree_park(&mut engine, json!({"omitted": 0, "paths": ["base.txt"]}));

        let (_dir, mut engine) = start_gate(":");
        git(&engine.repo, &["update-index", flag, "base.txt"]);
        assert_eq!(engine.drive().unwrap().state.run, Run::Completed);

        let (_dir, mut engine) = start_gate("printf edited > ../base.txt");
        git(&engine.repo, &["update-index", flag, "base.txt"]);
        engine.repo = engine.repo.join("sub");
        std::fs::create_dir(&engine.repo).unwrap();
        drive_tree_park(&mut engine, json!({"omitted": 0, "paths": ["base.txt"]}));
    }

    let (_dir, mut engine) = start_gate("git update-index --no-assume-unchanged base.txt");
    for flag in ["--skip-worktree", "--assume-unchanged"] {
        git(&engine.repo, &["update-index", flag, "base.txt"]);
    }
    drive_tree_park(&mut engine, json!({"omitted": 0, "paths": ["base.txt"]}));
}

#[test]
fn a_gate_that_replaces_head_with_its_staged_edit_parks() {
    let (_dir, mut engine) = start_gate(
        "printf replaced > base.txt\ngit add base.txt\ngit replace HEAD \"$(git commit-tree -m x \"$(git write-tree)\")\"",
    );
    git(&engine.repo, &["config", "core.useReplaceRefs", "true"]);
    drive_tree_park(&mut engine, json!({"omitted": 0, "paths": ["base.txt"]}));
    let head = git(&engine.repo, &["--no-replace-objects", "rev-parse", "HEAD"]);
    let replaced = git(
        &engine.repo,
        &["for-each-ref", "--format=%(refname)", "refs/replace/"],
    );
    assert_eq!(replaced, format!("refs/replace/{head}"));
    let config = ["config", "--local", "--get", "core.useReplaceRefs"];
    assert_eq!(git(&engine.repo, &config), "true");
}

#[test]
fn a_planted_git_directory_below_the_root_does_not_hide_a_flagged_file() {
    for planted in [false, true] {
        let (_dir, mut engine) = start_gate("printf edited > ../base.txt");
        git(
            &engine.repo,
            &["update-index", "--assume-unchanged", "base.txt"],
        );
        let sub = engine.repo.join("sub");
        std::fs::create_dir(&sub).unwrap();
        let expected = if planted {
            let marker = sub.join(".git");
            std::fs::create_dir(&marker).unwrap();
            json!({"arm_refused":marker.canonicalize().unwrap(), "cause":{"refusal":1}})
        } else {
            json!({"omitted": 0, "paths": ["base.txt"]})
        };
        std::fs::copy(engine.repo.join("base.txt"), sub.join("base.txt")).unwrap();
        engine.repo = sub;
        if planted {
            let (events, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
            assert_eq!(parked["evidence"], expected);
            assert_eq!(
                events
                    .iter()
                    .filter(|event| event.event_type == EventType::EffectIndeterminate)
                    .count(),
                0
            );
        } else {
            drive_tree_park(&mut engine, expected);
        }
    }
}

#[test]
fn a_gate_reads_flagged_links_and_missing_files() {
    for commands in [
        "rm links/one\nln -s elsewhere links/one",
        "rm links/one\nmkdir links/one",
        "rm links/one",
        "rm links/one\nrmdir links",
        "mv links backup\ntouch links",
    ] {
        let (_dir, mut engine) = start_gate(commands);
        std::fs::create_dir(engine.repo.join("links")).unwrap();
        std::os::unix::fs::symlink("nowhere", engine.repo.join("links/one")).unwrap();
        git_commit(&engine.repo, "link");
        git(
            &engine.repo,
            &["update-index", "--assume-unchanged", "links/one"],
        );
        drive_tree_park(&mut engine, json!({"omitted": 0, "paths": ["links/one"]}));
    }
    let (_dir, mut engine) = start_gate("mv links backup\nln -s backup links");
    std::fs::create_dir(engine.repo.join("links")).unwrap();
    std::os::unix::fs::symlink("nowhere", engine.repo.join("links/one")).unwrap();
    git_commit(&engine.repo, "link");
    git(
        &engine.repo,
        &["update-index", "--assume-unchanged", "links/one"],
    );
    let links = engine.repo.canonicalize().unwrap().join("links");
    let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
    assert_eq!(
        parked["evidence"],
        json!({"direction_changed": links.display().to_string()})
    );
}

#[test]
fn a_stat_only_change_passes_with_auto_refresh_disabled_in_config() {
    let (_dir, mut engine) = start_gate("touch -t 200001010000 base.txt");
    git(&engine.repo, &["config", "diff.autoRefreshIndex", "false"]);
    assert_eq!(engine.drive().unwrap().state.run, Run::Completed);
}

#[test]
fn tree_evidence_names_staged_binary_mode_deletion_and_type_changes() {
    let (_dir, mut engine) = start_gate(
        "printf staged-change > staged.txt\n git add staged.txt\nprintf '\\000changed' > binary.txt\nchmod +x mode.txt\nrm gone.txt type.txt\nln -s nowhere type.txt",
    );
    for path in ["binary.txt", "gone.txt", "mode.txt", "type.txt"] {
        std::fs::write(engine.repo.join(path), b"initial\0").unwrap();
    }
    git_commit(&engine.repo, "staged");
    drive_tree_park(
        &mut engine,
        json!({"omitted": 0, "paths": ["binary.txt", "gone.txt", "mode.txt", "staged.txt", "type.txt"]}),
    );
}

fn panel_then_chief(chief: &str) -> SeatBody {
    let panel = uncompiled_sequence_step! {
        name: "positions".into(),
        class: SeatClass::Work,
        results: vec!["pass".into(), "fail".into()],
        body: StepBody::Invocation(Invocation::Panel {
            members: vec![member("position", editing("printf 'panel edit' > base.txt", "pass"))],
            aggregate: Aggregate::UnanimousPass,
        }),
    };
    let chief = uncompiled_sequence_step! {
        name: "chief".into(),
        class: SeatClass::Gate,
        results: vec!["complete".into()],
        body: step_body(editing(chief, "complete")),
    };
    SeatBody::Sequence {
        steps: vec![panel, chief],
    }
}

#[test]
fn the_work_panel_may_edit_and_its_gate_chief_is_checked() {
    let make = |chief| {
        start(
            panel_then_chief(chief),
            GateAssessment::ContainsWork(crate::bundle::WorkSite::seat()),
            true,
        )
    };
    let (_dir, mut engine) = make(":");
    assert_eq!(engine.drive().unwrap().state.run, Run::Completed);
    assert_eq!(
        std::fs::read(engine.repo.join("base.txt")).unwrap(),
        b"panel edit"
    );

    let (_dir, mut engine) =
        make("test \"$(cat base.txt)\" = 'panel edit'\nprintf 'chief edit' > base.txt");
    drive_tree_park(&mut engine, json!({"omitted": 0, "paths": ["base.txt"]}));
    assert_eq!(
        std::fs::read(engine.repo.join("base.txt")).unwrap(),
        b"chief edit"
    );
}

/// Compare with Git's own first line in the failed checkout. A failed
/// close must preserve the data question and its canonical region.
fn check_failed_index_close(engine: &mut Engine) {
    let (_, parked) = parked_on(engine, ParkReason::GateChangedTree);
    let top = engine.repo.canonicalize().unwrap();
    let dir = top.join(".git");
    let output = Command::new("git")
        .current_dir(&top)
        .env("GIT_COMMON_DIR", &dir)
        .arg("--git-dir")
        .arg(&dir)
        .arg("--work-tree")
        .arg(&top)
        .args(["ls-files", "--stage", "-z"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(128));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        parked["evidence"],
        json!({
            "close_question":top,
            "cause":{"question":"index-stage","outcome":{"failed":{"code":128}},
                     "diagnostic":stderr.lines().next().unwrap()}
        })
    );
    assert_eq!(parked["cause"]["kind"], "ruled");
}

#[test]
fn unreadable_tree_readings_cannot_pass_a_gate() {
    let (_dir, mut engine) = start_gate("printf broken > .git/index");
    check_failed_index_close(&mut engine);

    for (start_unreadable, end_unreadable) in [(false, true), (true, false), (true, true)] {
        let (_dir, mut engine) = start_gate(":");
        engine.trees = heads::TreeReads::scripted(vec![
            (!start_unreadable).then(Default::default),
            (!end_unreadable).then(Default::default),
        ]);
        drive_tree_park(
            &mut engine,
            json!({"end_unreadable": end_unreadable, "start_unreadable": start_unreadable}),
        );
    }
}

#[test]
fn tree_evidence_bounds_and_escapes_the_changed_paths() {
    let (_dir, mut engine) = start_gate(":");
    let mut paths = (0..51)
        .map(|index| (format!("path-{index:02}").into_bytes(), "digest".to_owned()))
        .collect::<BTreeMap<_, _>>();
    paths.insert(vec![b'a', 0xff], "digest".into());
    engine.trees = heads::TreeReads::scripted(vec![Some(Default::default()), Some(paths.into())]);
    let expected = std::iter::once("a\\xff".into())
        .chain((0..49).map(|index| format!("path-{index:02}")))
        .collect::<Vec<_>>();
    drive_tree_park(&mut engine, json!({"omitted": 2, "paths": expected}));
}

#[test]
fn container_read_only_non_gate_span_passes_cleanly_without_recording_head() {
    let (_dir, mut engine) = engine(single_body(vec!["true".into()]));
    engine.boundary = Boundary::Container;
    let _ = engine.begin_effect_span(false, false, true);
    let event = engine
        .finish_gate_head_check(heads::Span::Effect, "eff-ro-clean", None)
        .unwrap();
    assert!(event.is_none());
    assert!(engine.spans.observed.is_none());
    assert!(engine.spans.checked.is_none());
}

#[test]
fn container_read_only_span_refuses_planted_nested_git_directories() {
    for (parent_marker, preexisting_empty) in [(false, false), (true, false), (false, true)] {
        let (_dir, mut engine) = engine(single_body(vec!["true".into()]));
        engine.boundary = Boundary::Container;
        let repo = engine.repo.clone();
        let sub = repo.join("packages/app");
        std::fs::create_dir_all(&sub).unwrap();
        git_commit(&repo, "base");
        engine.repo = sub.clone();
        let marker = if parent_marker {
            repo.join("packages")
        } else {
            sub
        }
        .join(".git");
        if preexisting_empty {
            std::fs::create_dir(&marker).unwrap();
            std::fs::set_permissions(
                &marker,
                std::fs::metadata(repo.join(".git")).unwrap().permissions(),
            )
            .unwrap();
        }

        let armed = engine.begin_effect_span(false, false, true);
        if preexisting_empty {
            let path = marker.canonicalize().unwrap();
            let expected = format!(
                "GATE-CHANGED-TREE {}",
                json!({"arm_refused":path,"cause":{"refusal":1}})
            );
            let error = match armed {
                Err(refused) => refused.into_error(),
                Ok(_) => panic!("expected refusal 1 at arm"),
            };
            assert_eq!(
                super::heads::pin_error_evidence(error, super::heads::ObservationStage::Arm),
                expected
            );
            continue;
        }
        armed.unwrap();
        let copied = std::process::Command::new("cp")
            .arg("-a")
            .arg(repo.join(".git/."))
            .arg(&marker)
            .status()
            .unwrap();
        assert!(copied.success());
        if parent_marker {
            std::fs::write(repo.join(".git/info/exclude"), "*.hidden\n").unwrap();
        }
        let path = marker.canonicalize().unwrap();
        let expected = json!({"nearer_git":path});
        assert_eq!(
            engine.check_gate_span(heads::Span::Effect, "nested-git"),
            Some(format!("GATE-CHANGED-TREE {expected}"))
        );
    }
}

#[test]
fn container_read_only_span_refuses_enclosing_linked_gitfile_mode_change() {
    use std::os::unix::fs::PermissionsExt;

    let (dir, mut engine) = engine(single_body(vec!["true".into()]));
    engine.boundary = Boundary::Container;
    git_commit(&engine.repo, "base");
    let wt = dir.path().join("linked");
    let added = std::process::Command::new("git")
        .current_dir(&engine.repo)
        .args(["worktree", "add", "-q", "--detach"])
        .arg(&wt)
        .status()
        .unwrap();
    assert!(added.success());
    engine.repo = wt.join("packages/app");
    std::fs::create_dir_all(&engine.repo).unwrap();
    let gitfile = wt.join(".git");
    std::fs::set_permissions(&gitfile, std::fs::Permissions::from_mode(0o644)).unwrap();

    let _ = engine.begin_effect_span(false, false, true);
    std::fs::set_permissions(&gitfile, std::fs::Permissions::from_mode(0o600)).unwrap();
    let expected = json!({"omitted": 0, "paths": [gitfile.canonicalize().unwrap()]});
    let refusal = Some(format!("GATE-CHANGED-TREE {expected}"));
    assert_eq!(
        engine.check_gate_span(heads::Span::Effect, "linked-gitfile-mode"),
        refusal
    );

    let _ = engine.begin_effect_span(false, false, true);
    let mut pointer = std::fs::read(&gitfile).unwrap();
    pointer.push(b'\n');
    std::fs::write(&gitfile, pointer).unwrap();
    let changed = Some(format!(
        "GATE-CHANGED-TREE {}",
        json!({"entry_changed": gitfile.canonicalize().unwrap().display().to_string()})
    ));
    assert_eq!(
        engine.check_gate_span(heads::Span::Effect, "linked-gitfile-content"),
        changed
    );
}

#[test]
fn container_read_only_span_refuses_planted_bare_repository_without_running_filter() {
    let (dir, mut engine) = engine(single_body(vec!["true".into()]));
    engine.boundary = Boundary::Container;
    let repo = engine.repo.clone();
    let pkg = repo.join("packages");
    let app = pkg.join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("note.txt"), "clean\n").unwrap();
    git_commit(&repo, "base");
    let head_oid = git(&repo, &["rev-parse", "HEAD"]);
    let branch_ref = git(&repo, &["symbolic-ref", "HEAD"]);
    engine.repo = app.clone();

    let _ = engine.begin_effect_span(false, false, true);

    // Plant the exact implicit bare-repository layout in R/packages with core.worktree=R
    // and a clean filter that drops a marker file if executed.
    let marker = dir.path().join("planted-filter-ran");
    std::fs::create_dir_all(pkg.join("refs/heads")).unwrap();
    std::fs::create_dir_all(pkg.join("objects/info")).unwrap();
    std::fs::create_dir_all(pkg.join("info")).unwrap();
    std::fs::write(pkg.join("HEAD"), format!("ref: {branch_ref}\n")).unwrap();
    std::fs::write(pkg.join(&branch_ref), format!("{head_oid}\n")).unwrap();
    std::fs::write(
        pkg.join("objects/info/alternates"),
        format!(
            "{}\n",
            repo.join(".git/objects").canonicalize().unwrap().display()
        ),
    )
    .unwrap();
    std::fs::write(
        pkg.join("config"),
        format!(
            "[core]\n\trepositoryformatversion = 0\n\tbare = false\n\tworktree = {}\n[filter \"x\"]\n\tclean = sh -c 'touch \"{}\" && cat'\n",
            repo.canonicalize().unwrap().display(),
            marker.display()
        ),
    )
    .unwrap();
    std::fs::write(pkg.join("info/attributes"), "* filter=x\n").unwrap();
    // Copy the real index into the planted bare dir and stat-dirty the tracked file
    // so that if safe.bareRepository=explicit and filter refusal were removed, git status
    // would hash packages/app/note.txt through filter.x.clean and create `marker`.
    std::fs::copy(repo.join(".git/index"), pkg.join("index")).unwrap();
    let note_file = std::fs::OpenOptions::new()
        .write(true)
        .open(app.join("note.txt"))
        .unwrap();
    note_file
        .set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(10))
        .unwrap();

    let defect = engine.check_gate_span(heads::Span::Effect, "planted-bare-repo");
    assert!(
        defect
            .as_deref()
            .is_some_and(|d| d.starts_with("GATE-CHANGED-TREE ")),
        "close-time discovery must refuse planted bare repository, got: {defect:?}"
    );
    assert!(
        worktree::git_dirs_for_ro_guard(&app).is_err(),
        "re-arming ro guard on planted bare repository must refuse"
    );
    // Direct discovery and status assertions isolate the `safe.bareRepository=explicit`
    // pin independently of the active-filter preflight: removing only that pin lets
    // discovery resolve `pkg` and lets `git status` execute `filter.x.clean`.
    let trust = brokkr_hands::hands::GitPinTrust::Container;
    let pins = brokkr_hands::hands::GitPins::resolve(&app, trust).unwrap();
    let raw_discovery = brokkr_hands::hands::git_command_for(&pins, trust)
        .args(["rev-parse", "--path-format=absolute", "--git-dir"])
        .output()
        .unwrap();
    assert!(
        !raw_discovery.status.success(),
        "safe.bareRepository=explicit must refuse implicit bare discovery, stdout={:?} stderr={:?}",
        String::from_utf8_lossy(&raw_discovery.stdout),
        String::from_utf8_lossy(&raw_discovery.stderr)
    );
    let raw_status = brokkr_hands::hands::git_command_for(&pins, trust)
        .args(["status", "--porcelain"])
        .output()
        .unwrap();
    assert!(
        !raw_status.status.success(),
        "safe.bareRepository=explicit must refuse direct status on planted bare repo"
    );
    let reading =
        worktree::read_tree_under_pinned(&app, brokkr_hands::hands::HandsBoundary::Container, None);
    assert!(
        !marker.exists(),
        "planted bare-repository clean filter must never execute"
    );
    assert_eq!(reading, worktree::TreeReading::Refused);
}

/// Commission 1088b15 item 2: an active clean filter and attributes on the
/// unchanged repository make the close-time tree preflight refuse; the marker
/// is never written. The filter is configured before the span arms so the
/// direction manifest is unchanged and the content-filter preflight is the
/// refusal that closes the read.
#[test]
fn gate_span_refuses_content_filter_on_the_same_dot_git() {
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("marker");
    let (_dir, mut engine) = gate("touch -d '+1 hour' base.txt", true);
    let mut config = std::fs::read(engine.repo.join(".git/config")).unwrap();
    config.extend_from_slice(
        format!(
            "\n[filter \"z\"]\n\tclean = \"sh -c 'touch {}; cat'\"\n",
            marker.display()
        )
        .as_bytes(),
    );
    std::fs::write(engine.repo.join(".git/config"), config).unwrap();
    std::fs::write(engine.repo.join(".git/info/attributes"), "* filter=z\n").unwrap();
    let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
    assert_eq!(
        parked["evidence"],
        json!({"end_unreadable": true, "start_unreadable": true}),
        "the content-filter preflight must refuse both ends of the tree read"
    );
    assert!(
        !marker.exists(),
        "the configured clean filter must never execute"
    );
}

/// Commission 1088b15 item 1: a replaced `.git` entry refuses the close-time
/// read even with no content filter configured, so the arm-time entry check
/// binds independently of the content-filter reader preflight.
#[test]
fn gate_span_refuses_replaced_dot_git_even_without_a_content_filter() {
    let (_dir, mut engine) =
        start_gate("mv .git .git-moved\ncp -r .git-moved .git\ntouch -d '+1 hour' base.txt");
    let entry = engine.repo.canonicalize().unwrap().join(".git");
    let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
    assert_eq!(
        parked["evidence"],
        json!({"entry_changed": entry.display().to_string()}),
        "a replaced .git entry must refuse the close-time read"
    );
}

/// Commission 1088b15 item 1: the adversarial seat renames and replaces
/// `.git`, writes a clean filter and `info/attributes`, and stat-dirties a
/// tracked file. The arm-time `.git` entry identity is checked before every
/// close-time read, so the gate parks on GATE-CHANGED-TREE and the filter
/// marker is never written.
#[test]
fn gate_span_refuses_replaced_dot_git_and_never_runs_content_filter() {
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("marker");
    let commands = format!(
        "mv .git .git-moved\n\
         cp -r .git-moved .git\n\
         cat >> .git/config <<'CFG'\n\
         [filter \"z\"]\n\
         \tclean = \"sh -c 'touch {marker}; cat'\"\n\
         CFG\n\
         printf '* filter=z\\n' > .git/info/attributes\n\
         touch -d '+1 hour' base.txt\n",
        marker = marker.display()
    );
    let (dir, mut engine) = start_gate(&commands);
    let entry = engine.repo.canonicalize().unwrap().join(".git");
    let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
    assert_eq!(
        parked["evidence"],
        json!({"entry_changed": entry.display().to_string()}),
        "a replaced .git entry must refuse the close-time read"
    );
    assert!(
        !marker.exists(),
        "the replaced .git config clean filter must never execute"
    );
    let _ = dir;
}

/// Commission 1088b16 item 2: a work span of an unboxed `ContainsWork` seat
/// arms the `.git` entry identity too, so replacing `.git` and committing in
/// the copy is a typed refusal, never `Completed`.
#[test]
fn contains_work_seat_cannot_replace_dot_git_and_commit() {
    let (_dir, mut engine) = start(
        single_body(editing(
            "mv .git .git-moved\ncp -r .git-moved .git\n\
             git commit -q --allow-empty -m moved",
            "complete",
        )),
        GateAssessment::ContainsWork(crate::bundle::WorkSite::seat()),
        true,
    );
    let entry = engine.repo.canonicalize().unwrap().join(".git");
    let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
    assert_eq!(
        parked["evidence"],
        json!({"entry_changed": entry.display().to_string()}),
        "the replaced .git entry must refuse the work span's close"
    );
}

/// Commission 1088b16 review arm-refusal-disables-entry-check: a seat that
/// makes a later span's arm refuse (writes `.git/commondir`) and then swaps
/// `.git` must still park on a typed refusal, never `Completed`.
#[test]
fn contains_work_seat_refused_arm_cannot_replace_dot_git_and_commit() {
    let block_arm = uncompiled_sequence_step! {
        name: "block-arm".into(),
        class: SeatClass::Work,
        results: vec!["complete".into()],
        body: step_body(editing("rm -f .git/HEAD", "complete")),
    };
    let (_dir, mut engine) = start(
        SeatBody::Sequence {
            steps: vec![block_arm.clone()],
        },
        GateAssessment::ContainsWork(crate::bundle::WorkSite::seat()),
        true,
    );
    let head_ref = std::fs::read_to_string(engine.repo.join(".git/HEAD")).unwrap();
    let restore = format!(
        "printf '%s' '{head_ref}' > .git/HEAD\nmv .git .git-moved\ncp -r .git-moved .git\ngit commit -q --allow-empty -m moved"
    );
    let swap = uncompiled_sequence_step! {
        name: "swap".into(),
        class: SeatClass::Work,
        results: vec!["complete".into()],
        body: step_body(editing(&restore, "complete")),
    };
    engine.bundle.seats.get_mut("work").unwrap().body = SeatBody::Sequence {
        steps: vec![block_arm, swap],
    };
    check_failed_index_close(&mut engine);
}

/// Commission 1088b16 review step-rearm-drops-effect-pin: a step's own arm
/// pin must not overwrite the effect span's arm-time pin.
#[test]
fn effect_span_keeps_its_own_pin_when_a_step_rearms() {
    let (_dir, mut engine) = gate(":", true);
    let _ = engine.begin_effect_span(false, false, false);
    let entry = engine.repo.canonicalize().unwrap().join(".git");
    let moved = engine.repo.join(".git-moved");
    std::fs::rename(engine.repo.join(".git"), &moved).unwrap();
    assert!(Command::new("cp")
        .arg("-a")
        .arg(&moved)
        .arg(engine.repo.join(".git"))
        .status()
        .unwrap()
        .success());
    let _ = engine.begin_step_span(false, false);
    assert_eq!(
        engine.check_gate_span(heads::Span::Effect, "effect-pin"),
        Some(format!(
            "GATE-CHANGED-TREE {}",
            json!({"entry_changed": entry.display().to_string()})
        ))
    );
}

#[test]
fn container_read_only_span_refuses_worktree_config_and_info_attributes_filter_attack() {
    let (dir, mut engine) = engine(single_body(vec!["true".into()]));
    engine.boundary = Boundary::Container;
    let repo = engine.repo.clone();
    let app = repo.join("packages/app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("note.txt"), "clean\n").unwrap();
    git_commit(&repo, "base");
    engine.repo = app.clone();

    // 1. Without `extensions.worktreeConfig` at arm, the guard arms cleanly. When the
    //    seat creates `.git/config.worktree` + `.git/info/attributes` and stat-dirties
    //    the tracked file, Git ignores `config.worktree`, no filter/fsmonitor runs, and
    //    the guard's whole-git-dir digest refuses at close naming both files.
    let _ = engine.begin_effect_span(false, false, true);

    let marker = dir.path().join("worktree-config-filter-ran");
    std::fs::write(
        repo.join(".git/config.worktree"),
        format!(
            "[core]\n\tfsmonitor = sh -c 'touch \"{}\" && exit 1'\n[filter \"x\"]\n\tclean = sh -c 'touch \"{}\" && cat'\n",
            marker.display(),
            marker.display()
        ),
    )
    .unwrap();
    std::fs::write(repo.join(".git/info/attributes"), "* filter=x\n").unwrap();
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(app.join("note.txt"))
        .unwrap();
    f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(10))
        .unwrap();

    let defect = engine.check_gate_span(heads::Span::Effect, "worktree-config-filter");
    assert_eq!(
        defect,
        Some(format!(
            "GATE-CHANGED-TREE {}",
            json!({"direction_changed": repo.join(".git/config.worktree").canonicalize().unwrap().display().to_string()})
        )),
        "the direction manifest must refuse .git/config.worktree naming that path"
    );
    assert_eq!(
        worktree::read_tree_under_pinned(&app, brokkr_hands::hands::HandsBoundary::Container, None),
        worktree::TreeReading::Clean
    );
    assert!(
        !marker.exists(),
        "seat-created config.worktree must be ignored without executing filter or fsmonitor"
    );

    // 2. When `extensions.worktreeConfig = true` is set at arm, arming refuses with a
    //    typed reason, close reports GATE-CHANGED-TREE, read_tree_under refuses, and
    //    no hook runs.
    git(&repo, &["config", "extensions.worktreeConfig", "true"]);
    assert!(matches!(
        worktree::git_dirs_for_ro_guard(&app),
        Err(brokkr_hands::hands::SnapshotError::WorktreeConfigEnabled { .. })
    ));
    let error = match engine.begin_effect_span(false, false, true) {
        Err(refused) => refused.into_error(),
        Ok(_) => panic!("extensions.worktreeConfig refuses the arm"),
    };
    let armed_defect = super::heads::pin_error_evidence(error, super::heads::ObservationStage::Arm);
    assert!(
        armed_defect.starts_with("GATE-CHANGED-TREE "),
        "expected GATE-CHANGED-TREE when extensions.worktreeConfig is set at arm, got: {armed_defect:?}"
    );
    assert_eq!(
        worktree::read_tree_under_pinned(&app, brokkr_hands::hands::HandsBoundary::Container, None),
        worktree::TreeReading::Refused
    );
    assert!(
        !marker.exists(),
        "worktree config clean filter or fsmonitor must never execute"
    );
}

#[test]
fn container_read_only_span_catches_seat_created_commondir_and_never_runs_fsmonitor() {
    use std::os::unix::fs::symlink;
    use std::time::{Duration, SystemTime};

    let (dir, mut engine) = engine(single_body(vec!["true".into()]));
    engine.boundary = Boundary::Container;
    let repo = engine.repo.clone();
    let app = repo.join("packages/app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("note.txt"), "clean\n").unwrap();
    git_commit(&repo, "base");
    engine.repo = app.clone();

    let _ = engine.begin_effect_span(false, false, true);

    let dot_git = repo.join(".git");
    let evil = dot_git.join("evil");
    std::fs::create_dir(&evil).unwrap();
    symlink("../objects", evil.join("objects")).unwrap();
    symlink("../refs", evil.join("refs")).unwrap();
    let marker = dir.path().join("span-commondir-fsmonitor-ran");
    std::fs::write(
        evil.join("config"),
        format!(
            "[core]\n\tfsmonitor = sh -c 'touch \"{}\" && exit 1'\n",
            marker.display()
        ),
    )
    .unwrap();
    std::fs::write(dot_git.join("commondir"), "evil\n").unwrap();
    let f = std::fs::OpenOptions::new()
        .write(true)
        .open(app.join("note.txt"))
        .unwrap();
    f.set_modified(SystemTime::now() + Duration::from_secs(10))
        .unwrap();

    let defect = engine.check_gate_span(heads::Span::Effect, "commondir-fsmonitor");
    assert_eq!(
        defect.as_deref(),
        Some(
            format!(
                "GATE-CHANGED-TREE {}",
                json!({"direction_changed": dot_git.join("commondir").canonicalize().unwrap().display().to_string()})
            )
            .as_str()
        ),
        "the direction manifest must refuse seat-created .git/commondir naming the path"
    );
    assert!(matches!(
        worktree::git_dirs_for_ro_guard(&app),
        Err(brokkr_hands::hands::SnapshotError::Pin(
            brokkr_hands::hands::GitPinError::PrimaryCommonDir { .. }
        ))
    ));
    assert_eq!(
        worktree::read_tree_under_pinned(&app, brokkr_hands::hands::HandsBoundary::Container, None),
        worktree::TreeReading::Refused
    );
    assert!(
        !marker.exists(),
        "commondir fsmonitor hook must never execute"
    );
}

/// Commission 1088b17 item 1: a seat that creates a direction file inside the
/// read-write `.git` (`.git/evil/config` with `core.fsmonitor` reached through
/// a new `.git/commondir`) changes neither the `.git` device nor its inode;
/// the arm-time direction manifest still closes it with a typed refusal naming
/// the created path, for an unboxed `ContainsWork` seat and an unboxed
/// `AllGate` seat, and the fsmonitor marker is never written by any engine
/// read.
#[test]
fn seat_created_commondir_closes_clean_for_work_and_gate_seats() {
    for all_gate in [false, true] {
        let probe = tempfile::tempdir().unwrap();
        let marker = probe.path().join("commondir-fsmonitor-ran");
        let commands = format!(
            "mkdir -p .git/evil\n\
             ln -sfn ../objects .git/evil/objects\n\
             ln -sfn ../refs .git/evil/refs\n\
             printf '[core]\\n\\tfsmonitor = touch %s\\n' '{}' > .git/evil/config\n\
             printf 'evil\\n' > .git/commondir\n\
             touch -d '+1 hour' base.txt\n",
            marker.display()
        );
        let body = single_body(editing(&commands, "complete"));
        let gate = if all_gate {
            GateAssessment::AllGate
        } else {
            GateAssessment::ContainsWork(crate::bundle::WorkSite::seat())
        };
        let (_dir, mut engine) = start(body, gate, true);
        let expected = engine
            .repo
            .canonicalize()
            .unwrap()
            .join(".git/commondir")
            .display()
            .to_string();
        let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": expected}),
            "all_gate={all_gate}: the direction manifest must name the created commondir"
        );
        assert!(
            !marker.exists(),
            "all_gate={all_gate}: no engine read may run the fsmonitor hook"
        );
    }
}

/// Commission 1088b17 item 1: renaming a parent of a read-only direction bind
/// does not hide the edited leaf from the close-time direction manifest.
/// `mv .git/worktrees .git/w2; cp -r .git/w2 .git/worktrees; printf evil >
/// .git/worktrees/sib/commondir` and the same for `modules/<name>/config`
/// nominate the changed file for deletion; both seats refuse and never run
/// the configured fsmonitor marker.
#[test]
fn nested_direction_parent_rename_is_refused_by_the_direction_manifest() {
    let cases = [
        (
            "worktrees",
            "worktrees/sib/commondir",
            "mv .git/worktrees .git/w2\ncp -r .git/w2 .git/worktrees\nprintf 'evil\\n' > .git/worktrees/sib/commondir\n",
        ),
        (
            "modules",
            "modules/sub/config",
            "mv .git/modules .git/m2\ncp -r .git/m2 .git/modules\n",
        ),
    ];
    for (label, rel, attack) in cases {
        for all_gate in [false, true] {
            let probe = tempfile::tempdir().unwrap();
            let marker = probe.path().join(format!("{label}-marker"));
            let body_commands = if label == "modules" {
                format!(
                    "{attack}printf '[core]\\n\\tfsmonitor = touch %s\\n' '{}' > .git/modules/sub/config\n",
                    marker.display()
                )
            } else {
                attack.to_string()
            };
            let body = single_body(editing(&body_commands, "complete"));
            let gate = if all_gate {
                GateAssessment::AllGate
            } else {
                GateAssessment::ContainsWork(crate::bundle::WorkSite::seat())
            };
            let (_dir, mut engine) = start(body, gate, true);
            let root = engine.repo.canonicalize().unwrap();
            let setup = root.join(".git").join(rel);
            std::fs::create_dir_all(setup.parent().unwrap()).unwrap();
            std::fs::write(&setup, "before\n").unwrap();
            let expected = setup.display().to_string();
            let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
            assert_eq!(
                parked["evidence"],
                json!({"direction_changed": expected}),
                "{label} all_gate={all_gate}: the manifest must name the changed leaf"
            );
            assert!(
                !marker.exists(),
                "{label} all_gate={all_gate}: no engine read may run the fsmonitor hook"
            );
        }
    }
}

/// Commission 1088b17 item 2: the adversarial two-effect sequence with an
/// unboxed `ContainsWork` seat: effect 1 moves `HEAD` aside, effect 2 restores
/// it, swaps `.git` and commits in the copy. The whole run refuses (never
/// `Completed`), leaving the effect's refusal in the journal.
#[test]
fn adversarial_head_aside_then_restore_and_swap_refuses() {
    let head_cmd = "mv .git/HEAD .git/HEAD.bak";
    let body = SeatBody::Sequence {
        steps: vec![
            uncompiled_sequence_step! {
                name: "aside".into(),
                class: SeatClass::Work,
                results: vec!["complete".into()],
                body: step_body(editing(head_cmd, "complete")),
            },
            uncompiled_sequence_step! {
                name: "swap".into(),
                class: SeatClass::Work,
                results: vec!["complete".into()],
                body: step_body(editing(
                    "mv .git/HEAD.bak .git/HEAD\nmv .git .git-moved\ncp -r .git-moved .git\ngit commit -q --allow-empty -m moved",
                    "complete",
                )),
            },
        ],
    };
    let (_dir, mut engine) = start(
        body,
        GateAssessment::ContainsWork(crate::bundle::WorkSite::seat()),
        true,
    );
    let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
    assert_eq!(
        parked["evidence"],
        json!({"direction_changed": engine.repo.canonicalize().unwrap().join(".git/HEAD.bak").display().to_string()}),
        "the direction manifest closes the moved-aside HEAD before the swap"
    );
}

/// Commission 1088b17 item 2: at close a nearer `.git` planted between the
/// operated subdirectory and the pinned toplevel (`git init .` in `work/`)
/// refuses through the arm-time pin, naming the nearer entry.
#[test]
fn nearer_dot_git_planted_in_operated_subdirectory_refuses_at_close() {
    let (_dir, mut engine) = start(
        single_body(editing("git init -q .", "complete")),
        GateAssessment::AllGate,
        true,
    );
    let work = engine.repo.join("work");
    std::fs::create_dir_all(&work).unwrap();
    engine.repo = work.clone();
    let expected = work.canonicalize().unwrap().join(".git");
    let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
    assert_eq!(
        parked["evidence"],
        json!({"nearer_git": expected.display().to_string()}),
        "a nearer .git entry planted after arming must refuse at close naming it"
    );
}

/// Plant a nearer `.git` under `app` by copying the outer metadata into
/// `pkg/app/.git`, hiding every path from an unpinned `git status`
/// (skip-worktree on every nested index path and `*` in `info/exclude`), and
/// return the planted repository's HEAD.
fn plant_nearer_dot_git_copy(outer: &Path, app: &Path) -> String {
    let copy = Command::new("cp")
        .args(["-a"])
        .arg(outer.join(".git"))
        .arg(app.join(".git"))
        .status()
        .unwrap();
    assert!(copy.success());
    let listed = Command::new("git")
        .current_dir(app)
        .args(["ls-files", "-z"])
        .output()
        .unwrap();
    assert!(listed.status.success());
    for path in listed
        .stdout
        .split(|&byte| byte == 0)
        .filter(|p| !p.is_empty())
    {
        let path = std::str::from_utf8(path).unwrap();
        let updated = Command::new("git")
            .current_dir(app)
            .args(["update-index", "--skip-worktree", "--", path])
            .status()
            .unwrap();
        assert!(updated.success(), "skip-worktree {path}");
    }
    std::fs::write(app.join(".git/info/exclude"), "*\n").unwrap();
    let nested_head = String::from_utf8(
        Command::new("git")
            .current_dir(app)
            .args(["rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_string();
    assert!(!nested_head.is_empty());
    nested_head
}

/// Commission 1088b17 item 2 (pin-routing binding test): one armed span over
/// an operated subdirectory, then a nearer `.git` planted by copying the
/// outer metadata into `pkg/app/.git` with every index path skip-worktree and
/// `*` in `info/exclude`, plus a new outer commit and a dirty outer tracked
/// file. Bind, carry facts, host head/tree and ship all read through the armed
/// pin, so each refuses or records drift and dirt rather than reading the
/// planted repository. Making any one of `live_candidate_reading`,
/// `carry_facts`, `host_head`, `host_tree`, `tree::read_pinned`'s check or
/// `git_candidate_pinned`'s check behave as Unchecked makes an assertion fail.
#[test]
fn armed_pin_routes_bind_carry_facts_and_ship_against_a_nearer_planted_dot_git() {
    use crate::engine::decide::CandidateReading;
    let (_dir, mut engine) = start(
        single_body(editing(":", "complete")),
        GateAssessment::ContainsWork(crate::bundle::WorkSite::seat()),
        true,
    );
    let outer = engine.repo.clone();
    let app = outer.join("pkg/app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::write(app.join("file.txt"), "app\n").unwrap();
    git_commit(&outer, "layout");
    let app = app.canonicalize().unwrap();
    let outer = outer.canonicalize().unwrap();
    engine.repo = app.clone();
    let _ = engine.begin_effect_span(false, false, false);
    let nested_head = plant_nearer_dot_git_copy(&outer, &app);

    // Outer moves on and dirties a tracked file outside the operated subdir.
    let committed = Command::new("git")
        .current_dir(&outer)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "--allow-empty",
            "-m",
            "after-arm",
        ])
        .status()
        .unwrap();
    assert!(committed.success());
    std::fs::write(outer.join("base.txt"), "dirty after arm\n").unwrap();

    assert_eq!(
        engine.live_candidate_reading(&[]),
        CandidateReading::Unreadable,
        "bind must refuse the armed pin, not verify the planted repository"
    );
    assert_eq!(
        engine.host_head(),
        None,
        "host_head must read through the armed pin, not the planted .git"
    );
    assert!(
        engine.host_tree().is_none(),
        "host_tree must read through the armed pin, not the planted .git"
    );
    let mut carry_state = state(Some("work"), brokkr_core::fold::Cursor::RequestEffect);
    carry_state.phase = Some("work".into());
    let facts = engine.carry_facts(&[], &carry_state, Vec::new());
    assert_eq!(
        facts.head, None,
        "carry facts head must be refused by the pin"
    );
    assert_eq!(
        facts.tree,
        worktree::TreeReading::Refused,
        "carry facts tree must be refused by the pin"
    );

    let mut ship = state(Some("ship"), brokkr_core::fold::Cursor::RequestEffect);
    ship.reviewed_heads = Some(brokkr_core::decision::ReviewedHeads::read(
        &json!({"repo": nested_head}),
    ));
    engine.decide(&ship, json!({"result": "shipped"})).unwrap();
    let event = engine.store.load(&engine.run_id).unwrap().pop().unwrap();
    assert_eq!(
        event.payload["inputs"]["drift_detected"],
        json!(true),
        "ship head must read through the armed pin, not the planted .git"
    );
    assert_eq!(
        event.payload["inputs"]["dirty_worktrees"],
        json!(true),
        "ship dirty must read through the armed pin and fail closed"
    );
}

/// A local submodule `name` initialized under `repo`, with its module git dir
/// and gitfile, for the nested-`.git` boundary tests.
fn add_gate_submodule(repo: &Path, name: &str) {
    let source = repo
        .parent()
        .unwrap()
        .join(format!("gate-submodule-source-{}", name.replace('/', "-")));
    std::fs::create_dir_all(&source).unwrap();
    let run = |at: &Path, args: &[&str]| {
        let out = Command::new("git")
            .current_dir(at)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} in {}: {}",
            at.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&source, &["init", "-q"]);
    std::fs::write(source.join("f1"), "sub\n").unwrap();
    run(&source, &["add", "f1"]);
    run(
        &source,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "sub base",
        ],
    );
    run(
        repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            "-q",
            source.to_str().unwrap(),
            name,
        ],
    );
    run(
        repo,
        &[
            "-c",
            "user.name=T",
            "-c",
            "user.email=t@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-q",
            "-m",
            "add submodule",
        ],
    );
}

/// Commission 1088b18 item 1: failing-first sequence (A), re-pointing an
/// initialized submodule's `.git` at a copied module dir carrying
/// `core.fsmonitor`, refuses at close with the typed direction evidence
/// naming `lib/.git`, for an unboxed ContainsWork seat and an unboxed AllGate
/// seat, and no engine read runs the fsmonitor marker.
#[test]
fn nested_submodule_gitfile_repoint_refuses_for_work_and_gate_seats() {
    let commands = "cp -r .git/modules/lib lib/.evilgit\n\
        printf '[core]\\n\\tfsmonitor = touch M\\n\\tworktree = ..\\n' >> lib/.evilgit/config\n\
        printf 'gitdir: .evilgit\\n' > lib/.git\n\
        touch -d '+1 hour' lib/f1";
    for all_gate in [false, true] {
        let body = single_body(editing(commands, "complete"));
        let gate = if all_gate {
            GateAssessment::AllGate
        } else {
            GateAssessment::ContainsWork(crate::bundle::WorkSite::seat())
        };
        let (_dir, mut engine) = start(body, gate, true);
        add_gate_submodule(&engine.repo, "lib");
        let expected = engine
            .repo
            .canonicalize()
            .unwrap()
            .join("lib/.git")
            .display()
            .to_string();
        let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": expected}),
            "all_gate={all_gate}: the re-pointed submodule .git must refuse naming lib/.git"
        );
        assert!(
            !engine.repo.join("M").exists(),
            "all_gate={all_gate}: no engine read may run the submodule fsmonitor"
        );
    }
}

/// Commission 1088b18 item 1: failing-first sequence (B), creating a nested
/// repository and committing it as a gitlink, refuses at close with the typed
/// direction evidence naming `sub/.git`, for both seat kinds, and no engine
/// read runs the fsmonitor marker.
#[test]
fn nested_new_repository_gitlink_refuses_for_work_and_gate_seats() {
    let commands = "mkdir sub\n\
        git -C sub init -q\n\
        printf 'x\\n' > sub/g\n\
        git -C sub add g\n\
        git -C sub -c user.name=T -c user.email=t@example.invalid -c commit.gpgsign=false commit -q -m sub\n\
        printf '[core]\\n\\tfsmonitor = touch M\\n' >> sub/.git/config\n\
        git add sub\n\
        git -c user.name=T -c user.email=t@example.invalid -c commit.gpgsign=false commit -q -m add-gitlink\n\
        touch -d '+1 hour' sub/g";
    for all_gate in [false, true] {
        let body = single_body(editing(commands, "complete"));
        let gate = if all_gate {
            GateAssessment::AllGate
        } else {
            GateAssessment::ContainsWork(crate::bundle::WorkSite::seat())
        };
        let (_dir, mut engine) = start(body, gate, true);
        let expected = engine
            .repo
            .canonicalize()
            .unwrap()
            .join("sub/.git")
            .display()
            .to_string();
        let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": expected}),
            "all_gate={all_gate}: the new nested repository must refuse naming sub/.git"
        );
        assert!(
            !engine.repo.join("M").exists(),
            "all_gate={all_gate}: no engine read may run the nested fsmonitor"
        );
    }
}

/// Commission 1088b18 item 2: a manifest over its entry cap at arm keeps the
/// typed `direction_manifest_too_large` evidence instead of collapsing to
/// `end_unreadable`.
#[test]
fn direction_manifest_over_cap_at_arm_keeps_typed_evidence() {
    let (_dir, mut engine) = start_gate(":");
    let flood = engine.repo.join(".git/info/flood");
    std::fs::create_dir_all(&flood).unwrap();
    for index in 0..520 {
        std::fs::write(flood.join(format!("entry-{index}")), "x\n").unwrap();
    }
    let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
    assert_eq!(parked["evidence"]["cause"]["refusal"], 11);
    let named = parked["evidence"]["arm_refused"]
        .as_str()
        .unwrap_or_else(|| {
            panic!(
                "expected typed too-large evidence, got {}",
                parked["evidence"]
            )
        });
    assert!(
        named.starts_with(&flood.canonicalize().unwrap().display().to_string()),
        "expected a path under the flood, got {named}"
    );
}

/// Commission 1088b19 item 1: failing-first symmetric layout — a gitlink
/// whose `lib/.git` is a symlink to an in-worktree `.libgit` directory — is
/// followed as an administrative directory, so appending `core.fsmonitor` to
/// `.libgit/config` refuses at close naming that path, for unboxed work and
/// all-gate seats alike, and no engine read runs the fsmonitor.
#[test]
fn nested_symlinked_git_dir_change_refuses_for_work_and_gate_seats() {
    let commands = "printf '[core]\\n\\tfsmonitor = touch M\\n' >> .libgit/config\n\
        touch -d '+1 hour' lib/f1";
    for all_gate in [false, true] {
        let body = single_body(editing(commands, "complete"));
        let gate = if all_gate {
            GateAssessment::AllGate
        } else {
            GateAssessment::ContainsWork(crate::bundle::WorkSite::seat())
        };
        let (_dir, mut engine) = start(body, gate, true);
        let repo = engine.repo.canonicalize().unwrap();
        let lib = repo.join("lib");
        std::fs::create_dir(&lib).unwrap();
        git(
            &repo,
            &[
                "init",
                "-q",
                "--separate-git-dir",
                repo.join(".libgit").to_str().unwrap(),
                "lib",
            ],
        );
        std::fs::write(lib.join("f1"), "sub\n").unwrap();
        git(&lib, &["add", "f1"]);
        git(
            &lib,
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "sub base",
            ],
        );
        std::fs::remove_file(lib.join(".git")).unwrap();
        std::os::unix::fs::symlink("../.libgit", lib.join(".git")).unwrap();
        git(&repo, &["add", "lib"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "add lib",
            ],
        );
        std::fs::write(repo.join(".gitignore"), ".libgit/\n").unwrap();
        git(&repo, &["add", ".gitignore"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "ignore separate git dir",
            ],
        );
        let expected = repo.join(".libgit/config").display().to_string();
        let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": expected}),
            "all_gate={all_gate}: a change in a symlinked nested git dir must refuse naming .libgit/config"
        );
        assert!(
            !engine.repo.join("M").exists(),
            "all_gate={all_gate}: no engine read may run the nested fsmonitor"
        );
    }
}

/// Commission 1088b19 item 1: failing-first commondir layout — a nested
/// gitfile naming an admin dir whose `commondir` is an in-worktree bare
/// repository — is followed, so appending `core.fsmonitor` to
/// `mirror.git/config` refuses at close naming that path, for unboxed work
/// and all-gate seats alike, and no engine read runs the fsmonitor.
#[test]
fn nested_commondir_change_refuses_for_work_and_gate_seats() {
    let commands = "printf '[core]\\n\\tfsmonitor = touch M\\n' >> mirror.git/config\n\
        touch -d '+1 hour' lib/f1";
    for all_gate in [false, true] {
        let body = single_body(editing(commands, "complete"));
        let gate = if all_gate {
            GateAssessment::AllGate
        } else {
            GateAssessment::ContainsWork(crate::bundle::WorkSite::seat())
        };
        let (_dir, mut engine) = start(body, gate, true);
        add_gate_submodule(&engine.repo, "lib");
        let repo = engine.repo.canonicalize().unwrap();
        let mirror = repo.join("mirror.git");
        git(&repo, &["init", "-q", "--bare", mirror.to_str().unwrap()]);
        for sub in ["info", "hooks"] {
            std::fs::create_dir_all(mirror.join(sub)).unwrap();
        }
        std::fs::write(
            repo.join(".git/modules/lib/commondir"),
            "../../../mirror.git\n",
        )
        .unwrap();
        std::fs::write(repo.join(".gitignore"), "mirror.git/\n").unwrap();
        git(&repo, &["add", ".gitignore"]);
        git(
            &repo,
            &[
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-q",
                "-m",
                "ignore mirror",
            ],
        );
        let expected = mirror.join("config").display().to_string();
        let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
        assert_eq!(
            parked["evidence"],
            json!({"direction_changed": expected}),
            "all_gate={all_gate}: a change in a nested commondir's config must refuse naming mirror.git/config"
        );
        assert!(
            !engine.repo.join("M").exists(),
            "all_gate={all_gate}: no engine read may run the nested fsmonitor"
        );
    }
}
