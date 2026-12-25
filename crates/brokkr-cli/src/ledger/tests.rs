use std::process::Command;

use super::*;
use crate::tests::envelope_builder::EnvelopeBuilder;
use brokkr_hands::hands::corpus::{fifo, stalled};
use brokkr_hands::hands::{GitPinTrust, HandsBoundary};
use brokkr_store::Store;
use serde_json::json;

fn git_at(repo: &Path, boundary: HandsBoundary, args: &[&str]) -> Option<String> {
    Readout::of(repo, GitPinTrust::from(boundary)).ask(args)
}

fn event(seq: u64, event_type: EventType, payload: Value) -> EventEnvelope {
    EnvelopeBuilder::new(event_type, payload)
        .run("known-run")
        .seq(seq)
        .event_id(format!("e{seq}"))
        .at("2026-09-04T00:00:00Z")
        .build()
}

#[test]
fn a_known_journal_renders_a_known_ledger() {
    let events = vec![
        event(1, EventType::RunStarted, json!({"feature": "boxed seats"})),
        event(
            2,
            EventType::EffectRequested,
            json!({"effect_id": "verify-effect", "phase": "verify", "seat": "work"}),
        ),
        event(
            3,
            EventType::EffectSucceeded,
            json!({"effect_id": "verify-effect", "result": {
                "result": "pass", "notes": "12 tests passed"
            }}),
        ),
        event(
            4,
            EventType::EffectRequested,
            json!({"effect_id": "review-effect", "phase": "review"}),
        ),
        event(
            5,
            EventType::EffectSucceeded,
            json!({"effect_id": "review-effect", "result": {
                "result": "residual", "notes": "one low documentation debt"
            }}),
        ),
        event(
            6,
            EventType::EffectRequested,
            json!({"effect_id": "design-effect", "phase": "design"}),
        ),
        event(
            7,
            EventType::EffectSucceeded,
            json!({"effect_id": "design-effect", "result": {
                "result": "fail", "notes": "design asked for another pass"
            }}),
        ),
    ];
    let rendered = render("known-run", events.clone(), Path::new("/not/a/repository")).unwrap();
    assert_eq!(
        rendered,
        "# Delivery ledger — known-run\n\n## Delivered\n\nboxed seats\n\n\
Repository head: `unavailable`\n\n## Commits\n\n\
Git records no commits since the run began, and the journal records no explicit implementation commit IDs.\n\n\
## Verify evidence\n\n- **pass** — 12 tests passed\n\n\
## Review residuals\n\n- **residual** — one low documentation debt\n\n\
## Operator next\n\nReview the commits and evidence above, then push and merge under the repository's protected workflow.\n"
    );
}

/// A journal of one verify and one review result, each with `notes` (or
/// none, where `None`), rendered against no repository.
fn rendered_with(verify: Option<Value>, review: Option<Value>) -> String {
    let result = |word: &str, notes: Option<Value>| {
        let mut result = json!({"result": word});
        if let Some(notes) = notes {
            result["notes"] = notes;
        }
        result
    };
    let events = vec![
        event(1, EventType::RunStarted, json!({"feature": "boxed seats"})),
        event(
            2,
            EventType::EffectRequested,
            json!({"effect_id": "verify-effect", "phase": "verify"}),
        ),
        event(
            3,
            EventType::EffectSucceeded,
            json!({"effect_id": "verify-effect", "result": result("pass", verify)}),
        ),
        event(
            4,
            EventType::EffectRequested,
            json!({"effect_id": "review-effect", "phase": "review"}),
        ),
        event(
            5,
            EventType::EffectSucceeded,
            json!({"effect_id": "review-effect", "result": result("residual", review)}),
        ),
    ];
    render("known-run", events, Path::new("/not/a/repository")).unwrap()
}

/// The ledger's evidence sections, the text between `## Verify evidence`
/// and `## Operator next`.
fn evidence(rendered: &str) -> &str {
    let start = rendered.find("## Verify evidence").unwrap();
    let end = rendered.find("## Operator next").unwrap();
    &rendered[start..end]
}

/// #1202: a review panel's notes list each member's verdict and note, a
/// nested bullet per member under the result word, never "no notes
/// recorded".
#[test]
fn a_review_panels_residual_lists_each_members_verdict_and_note() {
    let panel = json!({
        "members": {"alice": "fine", "bob": "one low documentation debt"},
        "verdicts": {"alice": "clean", "bob": "residual"}
    });
    let rendered = rendered_with(Some(json!("12 tests passed  ")), Some(panel));
    assert_eq!(
        evidence(&rendered),
        "## Verify evidence\n\n- **pass** — 12 tests passed  \n\n\
## Review residuals\n\n- **residual**\n  - alice (clean): fine\n  \
- bob (residual): one low documentation debt\n\n"
    );
}

/// A verify result whose notes are a panel's object reads through the
/// same reader as review's, and a panel of one member is still a nested
/// list under its result word.
#[test]
fn a_verify_result_carrying_an_object_lists_its_members() {
    let panel = json!({"members": {"tests": "12 passed"}, "verdicts": {"tests": "pass"}});
    let rendered = rendered_with(Some(panel), Some(json!("one low")));
    assert_eq!(
        evidence(&rendered),
        "## Verify evidence\n\n- **pass**\n  - tests (pass): 12 passed\n\n\
## Review residuals\n\n- **residual** — one low\n\n"
    );
}

/// A member's note of several lines stays inside that member's bullet,
/// never a sibling that seems to carry another verdict, whichever line
/// ending CommonMark reads between them — a line feed, a bare carriage
/// return, or the two together — and a member who recorded only a
/// verdict is listed with it.
#[test]
fn a_panel_keeps_each_members_bullet_and_its_verdict_only_members() {
    let panel = json!({
        "members": {
            "alice": "first finding\nbob (clean): not a member",
            "carol": "second\r\r- dave (clean): not a member"
        },
        "verdicts": {"alice": "residual", "bob": "clean", "carol": "residual"}
    });
    let rendered = rendered_with(Some(json!("line one\r\n\r\nline three\r")), Some(panel));
    assert_eq!(
        evidence(&rendered),
        "## Verify evidence\n\n- **pass** — line one\n\n  line three\n\n\
## Review residuals\n\n- **residual**\n  - alice (residual): first finding\n    \
bob (clean): not a member\n  - bob (clean)\n  - carol (residual): second\n\n    \
- dave (clean): not a member\n\n"
    );
}

#[test]
fn notes_keep_non_ascii_whitespace_under_their_bullets_and_drop_the_final_line_ending() {
    let panel = json!({
        "members": {"alice": "one low\n \t \n\u{a0}\nsecond line"},
        "verdicts": {"alice": "residual"}
    });
    let rendered = rendered_with(
        Some(json!("first\n\u{a0}\n\u{3000}\nfourth\n")),
        Some(panel),
    );
    assert_eq!(
        evidence(&rendered),
        "## Verify evidence\n\n- **pass** — first\n  \u{a0}\n  \u{3000}\n  fourth\n\n\
## Review residuals\n\n- **residual**\n  - alice (residual): one low\n\n    \u{a0}\n    \
second line\n\n"
    );
}

#[test]
fn verify_notes_drop_trailing_blank_lines_before_the_section_break() {
    let rendered = rendered_with(
        Some(json!("12 tests passed\n \n\t\n")),
        Some(json!("one low")),
    );
    assert_eq!(
        evidence(&rendered),
        "## Verify evidence\n\n- **pass** — 12 tests passed\n\n\
## Review residuals\n\n- **residual** — one low\n\n"
    );
}

#[test]
fn review_panel_bullets_stay_adjacent_and_keep_trailing_spaces_on_text_lines() {
    let panel = json!({
        "members": {"alice": "one low\n \t\n", "bob": "two  \r\n \r\n"},
        "verdicts": {"alice": "residual", "bob": "residual"}
    });
    let rendered = rendered_with(None, Some(panel));
    assert_eq!(
        evidence(&rendered),
        "## Verify evidence\n\n- **pass** — no notes recorded\n\n\
## Review residuals\n\n- **residual**\n  - alice (residual): one low\n  \
- bob (residual): two\x20\x20\n\n"
    );
}

/// Notes of an unknown shape print as the journal wrote them, and only
/// absent notes are "no notes recorded".
#[test]
fn notes_of_an_unknown_shape_print_as_written() {
    let rendered = rendered_with(Some(json!(["a", "b"])), Some(json!({"why": 1})));
    assert_eq!(
        evidence(&rendered),
        "## Verify evidence\n\n- **pass** — a,b\n\n\
## Review residuals\n\n- **residual** — {\"why\":1}\n\n"
    );
}

/// The absent case renders exactly as before #1202, whole.
#[test]
fn absent_notes_render_the_known_ledger() {
    assert_eq!(
        rendered_with(None, None),
        "# Delivery ledger — known-run\n\n## Delivered\n\nboxed seats\n\n\
Repository head: `unavailable`\n\n## Commits\n\n\
Git records no commits since the run began, and the journal records no explicit implementation commit IDs.\n\n\
## Verify evidence\n\n- **pass** — no notes recorded\n\n\
## Review residuals\n\n- **residual** — no notes recorded\n\n\
## Operator next\n\nReview the commits and evidence above, then push and merge under the repository's protected workflow.\n"
    );
}

/// A recipe library's root at `dir`, so a ledger written anywhere under
/// it has the library's `.forge/` (decision 0083 ruling 3).
fn library_root(dir: &std::path::Path) {
    std::fs::create_dir(dir.join(".git")).unwrap();
    crate::folder::folder_tests::plant_library(dir);
}

fn init_committed_repo(dir: &Path) -> String {
    for args in [
        ["init", "-q"].as_slice(),
        ["config", "user.email", "test@example.invalid"].as_slice(),
        ["config", "user.name", "Test"].as_slice(),
    ] {
        assert!(Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap()
            .success());
    }
    std::fs::write(dir.join("delivered.txt"), "delivered\n").unwrap();
    for args in [
        ["add", "delivered.txt"].as_slice(),
        [
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "boxed delivery",
        ]
        .as_slice(),
    ] {
        assert!(Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .unwrap()
            .success());
    }
    git_at(dir, HandsBoundary::Namespace, &["rev-parse", "HEAD"]).unwrap()
}

#[test]
fn commits_absent_evidence_and_the_file_writer_are_all_literal() {
    let dir = tempfile::tempdir().unwrap();
    let head = init_committed_repo(dir.path());
    let events = vec![
        event(1, EventType::RunStarted, json!({})),
        event(
            2,
            EventType::EffectSucceeded,
            json!({"result": {
                "result": "complete",
                "inputs": {
                    "commit": head,
                    "commits": [
                        "absent-commit",
                        "absent-commit",
                        "x",
                        "--output=.git/hooks/pre-commit",
                        7
                    ]
                }
            }}),
        ),
        event(
            3,
            EventType::EffectSucceeded,
            json!({"result": {"result": "complete", "inputs": {}}}),
        ),
    ];

    let rendered = render("known-run", events.clone(), dir.path()).unwrap();
    assert!(rendered.contains("boxed delivery"), "{rendered}");
    assert!(
        rendered.contains("absent-commit (not a valid commit id)"),
        "{rendered}"
    );
    assert!(
        rendered.contains("--output=.git/hooks/pre-commit (not a valid commit id)"),
        "{rendered}"
    );
    assert!(
        !dir.path().join(".git/hooks/pre-commit").exists(),
        "journal text must never become a git option"
    );
    assert!(
        rendered.contains("No verify result is recorded."),
        "{rendered}"
    );
    assert!(
        rendered.contains("No review result is recorded."),
        "{rendered}"
    );
    assert!(
        rendered.contains("no delivery description recorded"),
        "{rendered}"
    );

    crate::folder::folder_tests::plant_library(dir.path());
    let path = write("known-run", events.clone(), dir.path()).unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), rendered);

    let ordinary_directory = tempfile::tempdir().unwrap();
    assert_eq!(
        git_at(
            ordinary_directory.path(),
            HandsBoundary::Namespace,
            &["rev-parse", "HEAD"]
        ),
        None
    );
    let empty = render("empty-run", Vec::new(), ordinary_directory.path()).unwrap();
    assert!(empty.contains("no delivery description recorded"));

    library_root(ordinary_directory.path());
    let repo_file = ordinary_directory.path().join("not-a-directory");
    std::fs::write(&repo_file, "x").unwrap();
    let error = write("known-run", events.clone(), &repo_file).unwrap_err();
    assert!(error.to_string().contains("creating ledger directory"));

    let obstructed = ordinary_directory.path().join("obstructed");
    std::fs::create_dir_all(obstructed.join(".forge/ledger/known-run.md")).unwrap();
    let error = write("known-run", events.clone(), &obstructed).unwrap_err();
    assert!(error.to_string().contains("writing ledger"));
}

/// M3: the ledger derives its commits and results from the applied events,
/// so a repaired late pass and its notes never reach the document. The
/// repaired journal renders byte for byte as its terminal cut does.
#[test]
fn a_repaired_ledgers_late_evidence_is_never_delivered() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("ledger.db");
    let mut store = Store::open(&db).unwrap();
    store
        .create_run("known-run", "boxed seats", "bundle", &json!({}))
        .unwrap();
    for (event_type, payload) in [
        (
            EventType::RunStarted,
            json!({"feature": "boxed seats", "manifest": {}}),
        ),
        (EventType::PhaseEntered, json!({"phase": "work"})),
        (
            EventType::EffectRequested,
            json!({"effect_id": "verify-effect", "phase": "verify", "seat": "work"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "verify-effect", "attempt_id": "a1"}),
        ),
        (
            EventType::EffectSucceeded,
            json!({"effect_id": "verify-effect",
                   "result": {"result": "pass", "notes": "12 tests passed"}}),
        ),
        (EventType::RunStopped, json!({"reason": "concluded"})),
    ] {
        store
            .append_next("known-run", event_type, payload, None, None)
            .unwrap();
    }
    let cut = store.load("known-run").unwrap();
    let head = cut.last().unwrap().clone();
    drop(store);
    let connection = rusqlite::Connection::open(&db).unwrap();
    brokkr_store::test_support::plant_chained(
        &connection,
        "known-run",
        &head,
        &[
            (
                EventType::EffectRequested,
                json!({"effect_id": "late-effect", "phase": "verify", "seat": "work"}),
            ),
            (
                EventType::EffectStarted,
                json!({"effect_id": "late-effect", "attempt_id": "late"}),
            ),
            (
                EventType::EffectSucceeded,
                json!({"effect_id": "late-effect",
                       "result": {"result": "pass", "notes": "late notes"}}),
            ),
            (
                EventType::OperatorCommanded,
                json!({"command_id": "c-repair", "command": "repair", "operator": "operator",
                       "args": {"first_seq": 7, "last_seq": 9, "terminal_seq": 6,
                                "event_types": ["effect/requested", "effect/started",
                                                "effect/succeeded"],
                                "reason": "kept"}}),
            ),
        ],
    )
    .unwrap();
    drop(connection);
    let store = Store::open(&db).unwrap();
    let repaired_events = store.load("known-run").unwrap();

    let repaired = render("known-run", repaired_events, Path::new("/not/a/repository")).unwrap();
    let terminal = render("known-run", cut, Path::new("/not/a/repository")).unwrap();
    assert_eq!(repaired, terminal, "the ledger is the terminal cut's");
    assert!(!repaired.contains("late notes"), "{repaired}");
}

fn ledger_events_with_stages(
    chain_record: Option<&brokkr_core::chain::ChainManifestRecord>,
    phases: (&str, &str, &str, &str),
) -> Vec<EventEnvelope> {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    store
        .create_run("run-1", "chained delivery", "bundle", &json!({}))
        .unwrap();
    let mut manifest = json!({"bundle_name": "demo"});
    if let Some(chain) = chain_record {
        manifest["chain"] = json!(chain);
    }
    let rows = [
        (
            EventType::RunStarted,
            json!({"feature": "chained delivery", "manifest": manifest}),
        ),
        (
            EventType::EffectRequested,
            json!({"effect_id": "e1", "phase": phases.0, "seat": phases.0}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "e1", "attempt_id": "a1"}),
        ),
        (
            EventType::EffectSucceeded,
            json!({"effect_id": "e1", "result": {"result": "pass", "notes": "stage a green"}}),
        ),
        (
            EventType::EffectRequested,
            json!({"effect_id": "e2", "phase": phases.1, "seat": phases.1}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "e2", "attempt_id": "a2"}),
        ),
        (
            EventType::EffectSucceeded,
            json!({"effect_id": "e2", "result": {"result": "clean", "notes": "stage a ok"}}),
        ),
        (
            EventType::EffectRequested,
            json!({"effect_id": "e3", "phase": phases.2, "seat": phases.2}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "e3", "attempt_id": "a3"}),
        ),
        (
            EventType::EffectSucceeded,
            json!({"effect_id": "e3", "result": {"result": "fail", "notes": "stage b red"}}),
        ),
        (
            EventType::EffectRequested,
            json!({"effect_id": "e4", "phase": phases.3, "seat": phases.3}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "e4", "attempt_id": "a4"}),
        ),
        (
            EventType::EffectSucceeded,
            json!({"effect_id": "e4", "result": {"result": "residual", "notes": "stage b finding"}}),
        ),
        (EventType::RunCompleted, json!({"terminal_phase": "done"})),
    ];
    for (kind, payload) in rows {
        store
            .append_next("run-1", kind, payload, None, None)
            .unwrap();
    }
    store.load("run-1").unwrap()
}

#[test]
fn ledger_collects_stage_local_verify_and_review_results_for_chains_only() {
    let chain_record: brokkr_core::chain::ChainManifestRecord = serde_json::from_value(json!({
        "stages": [
            {"id": "a", "recipe": "r1", "base_recipe_digest": "a".repeat(64), "stage_digest": "b".repeat(64),
             "continue_on": "done", "phases": ["a__verify", "a__review"], "protected_phases": ["a__review"]},
            {"id": "b", "recipe": "r2", "base_recipe_digest": "c".repeat(64), "stage_digest": "d".repeat(64),
             "phases": ["b__verify", "b__review"], "protected_phases": ["b__review"]}
        ],
        "outline": {}
    }))
    .unwrap();
    let phases = ("a__verify", "a__review", "b__verify", "b__review");

    let chained = render(
        "run-1",
        ledger_events_with_stages(Some(&chain_record), phases),
        Path::new("/not/a/repository"),
    )
    .unwrap();
    assert!(chained.contains("- **pass** — stage a green"), "{chained}");
    assert!(chained.contains("- **fail** — stage b red"), "{chained}");
    assert!(chained.contains("- **clean** — stage a ok"), "{chained}");
    assert!(
        chained.contains("- **residual** — stage b finding"),
        "{chained}"
    );

    let standalone = render(
        "run-1",
        ledger_events_with_stages(None, phases),
        Path::new("/not/a/repository"),
    )
    .unwrap();
    assert!(
        standalone.contains("No verify result is recorded."),
        "{standalone}"
    );
    assert!(
        standalone.contains("No review result is recorded."),
        "{standalone}"
    );
}

#[test]
fn ledger_run_boundary_scopes_safe_directory_only_to_container_runs() {
    let ns_events = vec![event(
        1,
        EventType::RunStarted,
        json!({"manifest": {"boundary": {"work": "namespace"}}}),
    )];
    let ct_events = vec![event(
        1,
        EventType::RunStarted,
        json!({"manifest": {"boundary": {"work": "container"}}}),
    )];
    assert_eq!(
        brokkr_runtime::container::manifest_boundary(&ns_events),
        HandsBoundary::Namespace
    );
    assert_eq!(
        brokkr_runtime::container::manifest_boundary(&ct_events),
        HandsBoundary::Container
    );
}

/// Commission 1088b13 finding 1: the ledger readout (`log --format=%H --since`
/// and `show -s`) must never execute the redirected `gpg.program` from a
/// seat-written `.git/commondir`; it refuses the repository and renders the
/// unavailable head with no commits.
#[test]
fn ledger_refuses_poisoned_commondir_and_never_runs_gpg_program() {
    let dir = tempfile::tempdir().unwrap();
    let fx = crate::git_pin_fixture::plant(dir.path());
    assert_eq!(fx.signed_commit.len(), 40);
    let events = vec![event(
        1,
        EventType::RunStarted,
        json!({"feature": "poisoned repository"}),
    )];
    let rendered = render("known-run", events, &fx.repo).unwrap();
    assert!(
        !fx.marker.exists(),
        "ledger readout must never run the redirected gpg.program"
    );
    assert!(
        rendered.contains("Repository head: `unavailable`"),
        "expected pinned refusal to render unavailable head, got:\n{rendered}"
    );
    let expected = fx.repo.canonicalize().unwrap().join(".git/commondir");
    let refusal = format!(
        "Git readout refused: primary git directory carries a commondir file at '{}'",
        expected.display()
    );
    assert!(
        rendered.contains(&refusal),
        "expected the pin refusal by name, got:\n{rendered}"
    );
    assert!(
        !rendered.contains("Git records no commits since the run began"),
        "a refused readout must not claim no commits, got:\n{rendered}"
    );
}

/// Commission 1088b15 item 4: when the repository readout is refused, the
/// refusal is printed even when the journal cites a commit, and a cited
/// commit is never falsely called absent from a repository never read.
#[test]
fn ledger_prints_pin_refusal_when_journal_cites_a_commit() {
    let dir = tempfile::tempdir().unwrap();
    let fx = crate::git_pin_fixture::plant(dir.path());
    let events = vec![
        event(
            1,
            EventType::RunStarted,
            json!({"feature": "poisoned repository"}),
        ),
        event(
            2,
            EventType::EffectSucceeded,
            json!({"result": {
                "result": "complete",
                "inputs": {"commit": fx.signed_commit}
            }}),
        ),
    ];
    let rendered = render("known-run", events, &fx.repo).unwrap();
    assert!(
        !fx.marker.exists(),
        "ledger readout must never run the redirected gpg.program"
    );
    let expected = fx.repo.canonicalize().unwrap().join(".git/commondir");
    let refusal = format!(
        "Git readout refused: primary git directory carries a commondir file at '{}'",
        expected.display()
    );
    assert!(
        rendered.contains(&refusal),
        "expected the pin refusal by name, got:\n{rendered}"
    );
    assert!(
        !rendered.contains("not present in this repository"),
        "a refused readout must not call a cited commit absent, got:\n{rendered}"
    );
    assert!(
        rendered.contains(&format!(
            "{} (presence unverified: repository readout refused)",
            fx.signed_commit
        )),
        "expected the cited commit marked unverified, got:\n{rendered}"
    );
}

/// A repository Git gives no answer of is asked once: its refusal is stated,
/// a commit read before it keeps its line, and none is called absent. A
/// repository already stalled at the pins says the same. Mutation: `ask` going
/// on past a refusal, or `summary` calling the stalled commit absent.
#[test]
fn a_ledger_over_a_stalled_repository_waits_once_and_says_so() {
    if !brokkr_protocol::process::in_its_own_engine(
        "ledger::tests::a_ledger_over_a_stalled_repository_waits_once_and_says_so",
    ) {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().canonicalize().unwrap();
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    git(&["init", "-q"]);
    git(&["commit", "-q", "--allow-empty", "-m", "first"]);
    git(&["commit", "-q", "--allow-empty", "-m", "second"]);
    let [first, second] = ["HEAD~1", "HEAD"].map(|name| git(&["rev-parse", name]));
    let refused = format!(
        "Git readout refused: git gave no answer at '{}': git question reached its deadline",
        repo.display()
    );
    let unverified =
        |commit: &str| format!("- {commit} (presence unverified: repository readout refused)\n");
    stall_object(&repo, &second);
    let trust = GitPinTrust::from(HandsBoundary::Namespace);
    let (told, waited) = stalled(|| {
        let readout = Readout::of(&repo, trust);
        let lines = [&first, &second, &first].map(|commit| readout.summary(commit));
        let refusal = readout.refusal.get().unwrap().to_string();
        (lines, format!("Git readout refused: {refusal}"))
    });
    let lines = [
        format!("{} first", &first[..7]),
        unverified(&second)[2..].trim_end().to_string(),
        unverified(&first)[2..].trim_end().to_string(),
    ];
    assert_eq!((told, waited), ((lines, refused.clone()), 1));

    let events = vec![
        event(1, EventType::RunStarted, json!({"feature": "stalled"})),
        event(
            2,
            EventType::EffectSucceeded,
            json!({"result": {"result": "complete", "inputs": {"commit": first}}}),
        ),
    ];
    let (rendered, waited) = stalled(|| render("known-run", events, &repo).unwrap());
    let head = format!("Repository head: `{second}`");
    let told = format!("## Commits\n\n{refused}\n{}", unverified(&first));
    assert!(rendered.contains(&head), "{rendered}");
    assert!(rendered.contains(&told), "{rendered}");
    assert_eq!(waited, 1);
}

/// Put a FIFO where the loose object `id` stands.
fn stall_object(repo: &Path, id: &str) {
    let object = repo.join(".git/objects").join(&id[..2]).join(&id[2..]);
    std::fs::remove_file(&object).unwrap();
    fifo(&object, 0o600);
}

/// Commission 1088b14 finding 1: the ledger readout (`show -s` for a cited
/// commit) must never let a partial clone lazily fetch the missing object
/// through a repository-configured transport program; it reports the commit
/// absent and leaves no marker.
#[test]
fn ledger_never_lazy_fetches_through_repository_transport() {
    for (name, variant) in [
        ("ext", crate::git_lazy_fetch_fixture::LazyFetchVariant::Ext),
        (
            "helper",
            crate::git_lazy_fetch_fixture::LazyFetchVariant::RemoteHelperAlias,
        ),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let fx = crate::git_lazy_fetch_fixture::plant(dir.path(), name, variant);
        let events = vec![
            event(
                1,
                EventType::RunStarted,
                json!({"feature": "partial clone"}),
            ),
            event(
                2,
                EventType::EffectSucceeded,
                json!({"result": {
                    "result": "complete",
                    "inputs": {"commit": fx.deleted_commit}
                }}),
            ),
        ];
        let rendered = render("known-run", events, &fx.repo).unwrap();
        assert!(
            !fx.marker.exists(),
            "{variant:?}: ledger must never run the promised transport"
        );
        assert!(
            rendered.contains(&format!(
                "{} (not present in this repository)",
                fx.deleted_commit
            )),
            "{variant:?}: expected absent commit, got:\n{rendered}"
        );
    }
}
