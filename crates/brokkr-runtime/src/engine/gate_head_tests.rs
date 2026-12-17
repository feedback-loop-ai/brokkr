use super::tests::{engine, event, git_commit, member, single_body, step_body};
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
        "git config core.useReplaceRefs true\nprintf replaced > base.txt\ngit add base.txt\ngit replace HEAD \"$(git commit-tree -m x \"$(git write-tree)\")\"",
    );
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
    let (_dir, mut engine) = start_gate("printf edited > ../base.txt");
    git(
        &engine.repo,
        &["update-index", "--assume-unchanged", "base.txt"],
    );
    let sub = engine.repo.join("sub");
    std::fs::create_dir_all(sub.join(".git")).unwrap();
    std::fs::copy(engine.repo.join("base.txt"), sub.join("base.txt")).unwrap();
    engine.repo = sub;
    drive_tree_park(&mut engine, json!({"omitted": 0, "paths": ["base.txt"]}));
}

#[test]
fn a_gate_reads_flagged_links_and_missing_files() {
    for commands in [
        "rm links/one\nln -s elsewhere links/one",
        "rm links/one\nmkdir links/one",
        "rm links/one",
        "rm links/one\nrmdir links",
        "mv links backup\ntouch links",
        "mv links backup\nln -s backup links",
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

#[test]
fn unreadable_tree_readings_cannot_pass_a_gate() {
    let (_dir, mut engine) = start_gate("printf broken > .git/index");
    drive_tree_park(
        &mut engine,
        json!({"end_unreadable": true, "start_unreadable": false}),
    );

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
    engine.begin_effect_span(false, false, true);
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

        engine.begin_effect_span(false, false, true);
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
        let mut paths = vec![marker.canonicalize().unwrap()];
        if parent_marker {
            paths.push("[git-worktree]/info/exclude".into());
        }
        let expected = json!({"omitted": 0, "paths": paths});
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

    engine.begin_effect_span(false, false, true);
    std::fs::set_permissions(&gitfile, std::fs::Permissions::from_mode(0o600)).unwrap();
    let expected = json!({"omitted": 0, "paths": [gitfile.canonicalize().unwrap()]});
    let refusal = Some(format!("GATE-CHANGED-TREE {expected}"));
    assert_eq!(
        engine.check_gate_span(heads::Span::Effect, "linked-gitfile-mode"),
        refusal
    );

    engine.begin_effect_span(false, false, true);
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

    engine.begin_effect_span(false, false, true);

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
    let reading = worktree::read_tree_under(&app, brokkr_hands::hands::HandsBoundary::Container);
    assert!(
        !marker.exists(),
        "planted bare-repository clean filter must never execute"
    );
    assert_eq!(reading, worktree::TreeReading::Refused);
}

/// Commission 1088b15 item 2: a gate seat that writes an active clean
/// filter and attributes into the unchanged repository makes the close-time
/// tree preflight refuse; the marker is never written.
#[test]
fn gate_span_refuses_content_filter_on_the_same_dot_git() {
    let probe = tempfile::tempdir().unwrap();
    let marker = probe.path().join("marker");
    let commands = format!(
        "cat >> .git/config <<'CFG'\n\
         [filter \"z\"]\n\
         \tclean = \"sh -c 'touch {marker}; cat'\"\n\
         CFG\n\
         printf '* filter=z\\n' > .git/info/attributes\n\
         touch -d '+1 hour' base.txt\n",
        marker = marker.display()
    );
    let (_dir, mut engine) = start_gate(&commands);
    let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
    assert_eq!(
        parked["evidence"],
        json!({"end_unreadable": true, "start_unreadable": false}),
        "the content-filter preflight must refuse the close-time tree read"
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
        body: step_body(editing("printf 'evil\\n' > .git/commondir", "complete")),
    };
    let swap = uncompiled_sequence_step! {
        name: "swap".into(),
        class: SeatClass::Work,
        results: vec!["complete".into()],
        body: step_body(editing(
            "rm -f .git/commondir\nmv .git .git-moved\ncp -r .git-moved .git\n\
             git commit -q --allow-empty -m moved",
            "complete",
        )),
    };
    let (_dir, mut engine) = start(
        SeatBody::Sequence {
            steps: vec![block_arm, swap],
        },
        GateAssessment::ContainsWork(crate::bundle::WorkSite::seat()),
        true,
    );
    let (_, parked) = parked_on(&mut engine, ParkReason::GateChangedTree);
    assert_eq!(
        parked["evidence"],
        json!({"end_unreadable": true, "start_unreadable": false}),
        "a refused span arm must refuse the close, never close unchecked"
    );
}

/// Commission 1088b16 review step-rearm-drops-effect-pin: a step's own arm
/// pin must not overwrite the effect span's arm-time pin.
#[test]
fn effect_span_keeps_its_own_pin_when_a_step_rearms() {
    let (_dir, mut engine) = gate(":", true);
    engine.begin_effect_span(false, false, false);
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
    engine.begin_step_span(false, false);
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
    engine.begin_effect_span(false, false, true);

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
    assert!(
        defect
            .as_deref()
            .is_some_and(|d| d.starts_with("GATE-CHANGED-TREE ")
                && d.contains("config.worktree")
                && d.contains("info/attributes")),
        "ro guard must refuse .git/config.worktree and .git/info/attributes edits, got: {defect:?}"
    );
    assert_eq!(
        worktree::read_tree_under(&app, brokkr_hands::hands::HandsBoundary::Container),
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
    engine.begin_effect_span(false, false, true);
    let armed_defect = engine.check_gate_span(heads::Span::Effect, "worktree-config-armed");
    assert!(
        armed_defect
            .as_deref()
            .is_some_and(|d| d.starts_with("GATE-CHANGED-TREE ")),
        "expected GATE-CHANGED-TREE when extensions.worktreeConfig is set at arm, got: {armed_defect:?}"
    );
    assert_eq!(
        worktree::read_tree_under(&app, brokkr_hands::hands::HandsBoundary::Container),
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

    engine.begin_effect_span(false, false, true);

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
        Some("GATE-CHANGED-TREE {\"end_unreadable\":true,\"start_unreadable\":false}"),
        "ro guard must refuse seat-created .git/commondir redirecting common dir"
    );
    assert!(matches!(
        worktree::git_dirs_for_ro_guard(&app),
        Err(brokkr_hands::hands::SnapshotError::Pin(
            brokkr_hands::hands::GitPinError::PrimaryCommonDir { .. }
        ))
    ));
    assert_eq!(
        worktree::read_tree_under(&app, brokkr_hands::hands::HandsBoundary::Container),
        worktree::TreeReading::Refused
    );
    assert!(
        !marker.exists(),
        "commondir fsmonitor hook must never execute"
    );
}
