use std::path::Path;
use std::process::Command;

use crate::bundle::{SeatBody, SeatClass};
use crate::engine::heads::{HeadReads, Span};
use crate::engine::{tests::fixture, Engine};
use brokkr_core::envelope::EventType;
use brokkr_core::findings::Finding;
use brokkr_core::gate_read::{
    DeltaGlob, GateReadPlan, GateReadPolicy, GateReadPolicyMode, GitDiffObservation,
    PatchObservation, WholeReadTrigger,
};
use brokkr_store::Store;
use serde_json::json;

use super::*;

#[path = "../../../tests/support/gate_read_repo.rs"]
mod repo_fixture;
pub(super) use repo_fixture::canonical_tempdir;
use repo_fixture::{commit_file, git, submodule_heads};

use crate::gate_read_invocation_fixture::single_invocation;

fn plan_for_request(
    repo: &Path,
    safe_directory: bool,
    events: &[EventEnvelope],
    phase: &str,
    policy: &GateReadPolicy,
) -> GateReadPlan {
    super::plan_for_request(repo, safe_directory, events, (phase, None), policy)
}

fn observe_git_diff(
    repo: &Path,
    prior_head: Option<&str>,
    safe_directory: bool,
) -> GitDiffObservation {
    let mut objects = objects::ObjectReader::new(repo, safe_directory);
    super::observe_git_diff(repo, prior_head, safe_directory, &mut objects)
}

fn write_patch_summary(
    repo: &Path,
    safe_directory: bool,
    plan: &GateReadPlan,
    path: &Path,
) -> Result<(), GateReadPatchError> {
    super::write_patch_summary(repo, safe_directory, plan, &[], path)
}

fn init_repo_on_main() -> (tempfile::TempDir, PathBuf, String) {
    let dir = canonical_tempdir();
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    std::fs::write(repo.join("base.txt"), "base\n").unwrap();
    git(&repo, &["add", "base.txt"]);
    git(&repo, &["commit", "-q", "-m", "init"]);
    let head = git(&repo, &["rev-parse", "HEAD"]);
    (dir, repo, head)
}

fn gate_event(seq: u64, event_type: EventType, payload: Value) -> brokkr_core::EventEnvelope {
    brokkr_core::EventEnvelope {
        run_id: "r1".into(),
        seq,
        event_id: format!("ev-{seq}"),
        event_schema_version: 1,
        event_type,
        payload,
        causation_id: None,
        correlation_id: "r1".into(),
        attempt_id: None,
        recorded_at: "2026-12-08T00:00:00Z".into(),
        previous_hash: brokkr_core::canonical::ZERO_HASH.into(),
        event_hash: String::new(),
    }
}

fn env_with_prior_verdict(phase: &str, head: &str) -> Vec<brokkr_core::EventEnvelope> {
    vec![
        gate_event(
            1,
            EventType::EffectRequested,
            json!({"effect_id": "e0", "phase": phase, "seat": phase}),
        ),
        gate_event(
            2,
            EventType::EffectSucceeded,
            json!({"effect_id": "e0", "result": {"result": "residual", "checked_head": head, "covered": {"kind": "head", "head": head, "dirty": false}, "findings": [{
                "id": "base", "site": "d".repeat(64), "file": "base.txt", "line": 1,
                "summary": "standing", "severity": "low", "security": false
            }]}}),
        ),
        gate_event(
            3,
            EventType::TransitionDecided,
            json!({"from": phase, "result": "residual", "next": "implement", "rule_id": "R1", "severity": "normal", "inputs": {}}),
        ),
    ]
}

#[test]
fn observe_git_diff_handles_unreadable_head_only_ancestor_lost_and_exact_diff() {
    let empty = canonical_tempdir();
    assert_eq!(
        observe_git_diff(empty.path(), None, false),
        GitDiffObservation::HeadOnly {
            current_head: None,
            worktree_dirty: true,
        }
    );
    let fake_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    assert_eq!(
        observe_git_diff(empty.path(), Some(fake_sha), false),
        GitDiffObservation::Unreadable
    );

    let (_dir, repo, base_head) = init_repo_on_main();
    assert_eq!(
        observe_git_diff(&repo, Some(fake_sha), true),
        GitDiffObservation::AncestorLost {
            current_head: base_head.clone(),
            worktree_dirty: false,
        }
    );

    git(&repo, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(repo.join("feat.rs"), "v1\n").unwrap();
    git(&repo, &["add", "feat.rs"]);
    git(&repo, &["commit", "-q", "-m", "feat v1"]);
    let f1 = git(&repo, &["rev-parse", "HEAD"]);

    // Untracked root .forge/ directory is engine scratch and keeps worktree clean.
    std::fs::create_dir_all(repo.join(".forge/results")).unwrap();
    std::fs::write(repo.join(".forge/results/e1.json"), "{}\n").unwrap();
    assert_eq!(
        observe_git_diff(&repo, Some(&f1), false),
        GitDiffObservation::Delta {
            current_head: f1.clone(),
            changed_files: vec![],
            patch: PatchObservation::Complete,
        }
    );

    std::fs::write(repo.join("feat.rs"), "v2\n").unwrap();
    git(&repo, &["add", "feat.rs"]);
    git(&repo, &["commit", "-q", "-m", "feat v2"]);
    let f2 = git(&repo, &["rev-parse", "HEAD"]);
    assert_eq!(
        observe_git_diff(&repo, Some(&f1), false),
        GitDiffObservation::Delta {
            current_head: f2.clone(),
            changed_files: vec!["feat.rs".to_string()],
            patch: PatchObservation::Complete,
        }
    );

    // Rebase/reset drops f2 from ancestry => AncestorLost
    git(&repo, &["reset", "-q", "--hard", &base_head]);
    std::fs::write(repo.join("alt.rs"), "alt\n").unwrap();
    git(&repo, &["add", "alt.rs"]);
    git(&repo, &["commit", "-q", "-m", "rebased"]);
    let f3 = git(&repo, &["rev-parse", "HEAD"]);
    assert_eq!(
        observe_git_diff(&repo, Some(&f2), false),
        GitDiffObservation::AncestorLost {
            current_head: f3,
            worktree_dirty: false,
        }
    );
}

#[test]
fn git_mv_out_of_protected_dir_emits_source_path_and_triggers_delta_touches() {
    let (_dir, repo, _) = init_repo_on_main();
    std::fs::create_dir_all(repo.join("contracts")).unwrap();
    std::fs::create_dir_all(repo.join("other")).unwrap();
    std::fs::write(
        repo.join("contracts/x.json"),
        "{\"schema\":\"v1\",\"body\":\"identical-for-rename-detection\"}\n",
    )
    .unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "add contract"]);
    let prior_head = git(&repo, &["rev-parse", "HEAD"]);

    git(&repo, &["mv", "contracts/x.json", "other/x.json"]);
    git(&repo, &["commit", "-q", "-m", "move contract"]);
    let head = git(&repo, &["rev-parse", "HEAD"]);

    assert_eq!(
        observe_git_diff(&repo, Some(&prior_head), false),
        GitDiffObservation::Delta {
            current_head: head.clone(),
            changed_files: vec!["contracts/x.json".into(), "other/x.json".into()],
            patch: PatchObservation::Complete,
        }
    );

    let policy = GateReadPolicy {
        mode: GateReadPolicyMode::Delta,
        delta_files_gt: None,
        delta_touches: vec![DeltaGlob::parse("contracts/**").unwrap()],
    };
    let events = env_with_prior_verdict("correctness", &prior_head);
    assert_eq!(
        plan_for_request(&repo, false, &events, "correctness", &policy),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::DeltaTouches,
            since_head: Some(prior_head.clone()),
            current_head: Some(head.clone()),
            worktree_dirty: false,
        }
    );

    // Patch summary must also use --no-renames (shows deletion of contracts/x.json).
    let out_dir = canonical_tempdir();
    let patch_path = patch_summary_path(out_dir.path(), "e-mv");
    write_patch_summary(
        &repo,
        false,
        &GateReadPlan::Delta {
            since_head: prior_head,
            current_head: head,
            changed_files: vec!["contracts/x.json".into(), "other/x.json".into()],
            changed_files_total: 2,
            standing_findings: vec![],
            carried_findings: Vec::new(),
        },
        &patch_path,
    )
    .unwrap();
    let patch = std::fs::read_to_string(&patch_path).unwrap();
    assert!(patch.contains("deleted file mode"), "{patch}");
    assert!(patch.contains("contracts/x.json"), "{patch}");
    assert!(patch.contains("new file mode"), "{patch}");
    assert!(patch.contains("other/x.json"), "{patch}");
}

#[test]
fn moving_or_fast_forwarding_mutable_main_ref_never_drops_commits_from_delta() {
    let (_dir, repo, _) = init_repo_on_main();
    git(&repo, &["checkout", "-q", "-b", "feature"]);
    std::fs::write(repo.join("src_a.rs"), "v1\n").unwrap();
    git(&repo, &["add", "src_a.rs"]);
    git(&repo, &["commit", "-q", "-m", "reviewed A"]);
    let head_a = git(&repo, &["rev-parse", "HEAD"]);

    // Case (a): commit E modifies protected contracts/x.json, then work seat spoofs refs/heads/main -> E.
    std::fs::create_dir_all(repo.join("contracts")).unwrap();
    std::fs::write(repo.join("contracts/x.json"), "{\"spoof\":true}\n").unwrap();
    git(&repo, &["add", "contracts/x.json"]);
    git(&repo, &["commit", "-q", "-m", "touch contract"]);
    let head_e = git(&repo, &["rev-parse", "HEAD"]);
    git(&repo, &["update-ref", "refs/heads/main", &head_e]);

    let policy = GateReadPolicy {
        mode: GateReadPolicyMode::Delta,
        delta_files_gt: None,
        delta_touches: vec![DeltaGlob::parse("contracts/**").unwrap()],
    };
    let events = env_with_prior_verdict("correctness", &head_a);
    assert_eq!(
        observe_git_diff(&repo, Some(&head_a), false),
        GitDiffObservation::Delta {
            current_head: head_e.clone(),
            changed_files: vec!["contracts/x.json".into()],
            patch: PatchObservation::Complete,
        }
    );
    assert_eq!(
        plan_for_request(&repo, false, &events, "correctness", &policy),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::DeltaTouches,
            since_head: Some(head_a),
            current_head: Some(head_e.clone()),
            worktree_dirty: false,
        }
    );

    // Case (b): fast-forwarding local main to B must NOT produce an empty delta for E..B.
    std::fs::write(repo.join("src_a.rs"), "v2\n").unwrap();
    git(&repo, &["add", "src_a.rs"]);
    git(&repo, &["commit", "-q", "-m", "edit B"]);
    let head_b = git(&repo, &["rev-parse", "HEAD"]);
    git(&repo, &["update-ref", "refs/heads/main", &head_b]);
    assert_eq!(
        observe_git_diff(&repo, Some(&head_e), false),
        GitDiffObservation::Delta {
            current_head: head_b,
            changed_files: vec!["src_a.rs".into()],
            patch: PatchObservation::Complete,
        }
    );
}

#[test]
fn dirty_worktree_with_unchanged_head_forces_full_worktree_dirty() {
    let (_dir, repo, _) = init_repo_on_main();
    std::fs::create_dir_all(repo.join("contracts")).unwrap();
    std::fs::write(repo.join("contracts/x.json"), "{\"v\":1}\n").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-q", "-m", "v1"]);
    let head = git(&repo, &["rev-parse", "HEAD"]);

    // Edit tracked protected file without committing (HEAD unchanged).
    std::fs::write(repo.join("contracts/x.json"), "{\"v\":2}\n").unwrap();
    assert_eq!(
        observe_git_diff(&repo, Some(&head), false),
        GitDiffObservation::WorktreeDirty {
            current_head: head.clone(),
        }
    );
    let policy = GateReadPolicy {
        mode: GateReadPolicyMode::Delta,
        delta_files_gt: None,
        delta_touches: vec![DeltaGlob::parse("contracts/**").unwrap()],
    };
    let events = env_with_prior_verdict("correctness", &head);
    assert_eq!(
        plan_for_request(&repo, false, &events, "correctness", &policy),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::WorktreeDirty,
            since_head: Some(head.clone()),
            current_head: Some(head.clone()),
            worktree_dirty: true,
        }
    );

    // Restore tracked file and plant an untracked non-.forge file => still WorktreeDirty.
    git(&repo, &["checkout", "--", "contracts/x.json"]);
    std::fs::write(repo.join("untracked.rs"), "fn rogue() {}\n").unwrap();
    assert_eq!(
        observe_git_diff(&repo, Some(&head), false),
        GitDiffObservation::WorktreeDirty { current_head: head }
    );
}

#[test]
fn literal_pathspec_filenames_and_over_100_files_never_suppress_or_omit_patches() {
    let (_dir, repo, head_a) = init_repo_on_main();
    std::fs::write(repo.join("a.txt"), "real a content\n").unwrap();
    std::fs::write(repo.join("notes.txt"), "real notes content\n").unwrap();
    std::fs::write(repo.join(":(exclude)a.txt"), "tricky exclude name\n").unwrap();
    std::fs::write(repo.join(":(glob)notes.txt"), "tricky glob name\n").unwrap();
    git(&repo, &["add", "--", "."]);
    git(&repo, &["commit", "-q", "-m", "add tricky filenames"]);
    let head_b = git(&repo, &["rev-parse", "HEAD"]);

    let obs = observe_git_diff(&repo, Some(&head_a), false);
    assert_eq!(
        obs,
        GitDiffObservation::Delta {
            current_head: head_b.clone(),
            changed_files: vec![
                ":(exclude)a.txt".into(),
                ":(glob)notes.txt".into(),
                "a.txt".into(),
                "notes.txt".into(),
            ],
            patch: PatchObservation::Complete,
        }
    );

    let out_dir = canonical_tempdir();
    let tricky_patch = patch_summary_path(out_dir.path(), "e-tricky");
    write_patch_summary(
        &repo,
        false,
        &GateReadPlan::Delta {
            since_head: head_a,
            current_head: head_b.clone(),
            changed_files: vec![
                ":(exclude)a.txt".into(),
                ":(glob)notes.txt".into(),
                "a.txt".into(),
                "notes.txt".into(),
            ],
            changed_files_total: 4,
            standing_findings: vec![],
            carried_findings: Vec::new(),
        },
        &tricky_patch,
    )
    .unwrap();
    let text = std::fs::read_to_string(&tricky_patch).unwrap();
    assert!(text.contains("+real a content"), "{text}");
    assert!(text.contains("+real notes content"), "{text}");
    assert!(text.contains("+tricky exclude name"), "{text}");
    assert!(text.contains("+tricky glob name"), "{text}");

    // 101 changed files: file #101 MUST be present in the materialized patch summary.
    for i in 1..=101 {
        std::fs::write(
            repo.join(format!("file_{i:03}.txt")),
            format!("marker_{i:03}\n"),
        )
        .unwrap();
    }
    git(&repo, &["add", "--", "."]);
    git(&repo, &["commit", "-q", "-m", "add 101 files"]);
    let head_c = git(&repo, &["rev-parse", "HEAD"]);

    let policy = GateReadPolicy {
        mode: GateReadPolicyMode::Delta,
        delta_files_gt: None,
        delta_touches: vec![],
    };
    let events = env_with_prior_verdict("correctness", &head_b);
    let plan = plan_for_request(&repo, false, &events, "correctness", &policy);
    match &plan {
        GateReadPlan::Delta {
            changed_files,
            changed_files_total,
            ..
        } => {
            assert_eq!(changed_files.len(), 100);
            assert_eq!(*changed_files_total, 101);
        }
        other => panic!("expected Delta for 101 files without delta_files_gt, got {other:?}"),
    }
    let patch_101 = patch_summary_path(out_dir.path(), "e-101");
    let prior = prior_verdict(&events, "correctness").unwrap();
    super::write_patch_summary(&repo, false, &plan, &prior.findings, &patch_101).unwrap();
    let patch_text = std::fs::read_to_string(&patch_101).unwrap();
    assert!(patch_text.contains("file_101.txt"), "{patch_text}");
    assert!(patch_text.contains("+marker_101"), "{patch_text}");
    assert!(patch_text.contains("+marker_001"), "{patch_text}");
    assert_eq!(head_c.len(), 40);
}

fn patch_fixture() -> (tempfile::TempDir, PathBuf, String, GateReadPlan) {
    let (dir, repo, head_a) = init_repo_on_main();
    let plan = commit_patch_fixture(&repo, &head_a);
    (dir, repo, head_a, plan)
}

fn commit_patch_fixture(repo: &Path, head: &str) -> GateReadPlan {
    let head_b = commit_file(repo, "a.txt", "hello\n", "add a");
    delta_plan(head, &head_b, &["a.txt"])
}

#[test]
fn write_patch_summary_and_bound_patch_text_propagate_errors_fail_closed() {
    let (_dir, repo, head_a, plan) = patch_fixture();

    let out_dir = canonical_tempdir();

    // Full plan is a no-op (writes no file)
    let full_path = patch_summary_path(out_dir.path(), "e-full");
    write_patch_summary(
        &repo,
        false,
        &GateReadPlan::Full {
            trigger: WholeReadTrigger::FirstVisit,
            since_head: None,
            current_head: Some(head_a.clone()),
            worktree_dirty: false,
        },
        &full_path,
    )
    .unwrap();
    assert!(!full_path.exists());

    // Empty delta writes clean empty-delta marker
    let empty_path = patch_summary_path(out_dir.path(), "e-empty");
    write_patch_summary(
        &repo,
        false,
        &delta_plan(&head_a, &head_a, &[]),
        &empty_path,
    )
    .unwrap();
    let empty_text = std::fs::read_to_string(&empty_path).unwrap();
    assert!(empty_text.contains("Empty delta"), "{empty_text}");

    // Populated delta writes real unified diff + stat
    let delta_path = patch_summary_path(out_dir.path(), "e-delta");
    write_patch_summary(&repo, false, &plan, &delta_path).unwrap();
    let delta_text = std::fs::read_to_string(&delta_path).unwrap();
    assert!(delta_text.contains("a.txt"), "{delta_text}");
    assert!(delta_text.contains("+hello"), "{delta_text}");
}

#[test]
fn write_patch_summary_propagates_git_and_create_dir_errors_fail_closed() {
    let (_dir, repo, _, plan) = patch_fixture();
    let out_dir = canonical_tempdir();

    // Unreadable git fails closed with GateReadPatchError::GitDiff
    let bad_path = patch_summary_path(out_dir.path(), "e-bad");
    let git_err = write_patch_summary(out_dir.path(), false, &plan, &bad_path).unwrap_err();
    assert!(
        matches!(git_err, GateReadPatchError::GitDiff { .. }),
        "{git_err}"
    );

    // gate-reads planted as a regular file fails closed with GateReadPatchError::CreateDir
    let blocked_dir = canonical_tempdir();
    std::fs::write(blocked_dir.path().join(GATE_READS_DIR), "not a dir").unwrap();
    let blocked_path = patch_summary_path(blocked_dir.path(), "e-blocked");
    let dir_err = write_patch_summary(&repo, false, &plan, &blocked_path).unwrap_err();
    assert!(
        matches!(dir_err, GateReadPatchError::CreateDir { .. }),
        "{dir_err}"
    );
    assert!(!blocked_path.exists());

    // Patch classification detects oversized, non-UTF-8, and binary notices without truncating.
    assert_eq!(
        classify_patch_bytes(&vec![b'a'; MAX_PATCH_BYTES + 1]),
        PatchObservation::ExceedsMaxBytes
    );
    assert_eq!(
        classify_patch_bytes(&[0xff, 0xfe]),
        PatchObservation::IncompleteBinary
    );
    assert_eq!(
        classify_patch_bytes(b"Binary files a/x and b/x differ\n"),
        PatchObservation::IncompleteBinary
    );
    assert_eq!(
        classify_patch_bytes(b"GIT binary patch\nliteral 4\n"),
        PatchObservation::IncompleteBinary
    );
    assert_eq!(
        classify_patch_bytes(b"+Binary files a/x and b/x differ\n"),
        PatchObservation::Complete
    );
}

#[test]
fn attach_input_renders_prompt_end_to_end_and_existing_effect_fails_closed_on_malformed() {
    let (_dir, repo, head_a) = init_repo_on_main();
    let plan = first_correctness_plan(&repo);
    assert_eq!(
        plan,
        GateReadPlan::Full {
            trigger: WholeReadTrigger::FirstVisit,
            since_head: None,
            current_head: Some(head_a.clone()),
            worktree_dirty: false,
        }
    );

    let mut full_input = json!({
        "phase": "correctness",
        "feature": "demo",
        "workdir": repo.to_string_lossy(),
        "result_path": "/tmp/result.json",
        "allowed_results": ["clean", "residual"],
        "context": {},
        "native_controls": {},
        "role_text": "# Correctness reviewer"
    });
    let patch_path = Path::new("/tmp/e1.patch");
    attach_input(&mut full_input, &plan, patch_path).unwrap();
    let full_prompt = brokkr_drivers::adapters::render_prompt(
        &full_input,
        brokkr_drivers::adapters::AdapterKind::Claude,
    )
    .unwrap();
    assert!(full_prompt.contains("## Gate read"), "{full_prompt}");
    assert!(full_prompt.contains("Mode: full"), "{full_prompt}");
    assert!(
        full_prompt.contains("Trigger: first_visit"),
        "{full_prompt}"
    );
    assert!(
        full_prompt.contains("Perform a full review of the delivery."),
        "{full_prompt}"
    );

    let finding: Finding = serde_json::from_value(json!({
        "site": "1111111111111111111111111111111111111111111111111111111111111111",
        "id": "bug-1",
        "file": "src/lib.rs",
        "line": 7,
        "summary": "missing bounds check",
        "severity": "high",
        "security": false
    }))
    .unwrap();
    let delta_plan = GateReadPlan::Delta {
        since_head: head_a.clone(),
        current_head: head_a.clone(),
        changed_files: vec!["src/lib.rs".into()],
        changed_files_total: 1,
        standing_findings: vec![finding],
        carried_findings: Vec::new(),
    };
    let mut delta_input = full_input.clone();
    attach_input(&mut delta_input, &delta_plan, patch_path).unwrap();
    let delta_prompt = brokkr_drivers::adapters::render_prompt(
        &delta_input,
        brokkr_drivers::adapters::AdapterKind::Claude,
    )
    .unwrap();
    assert!(delta_prompt.contains("## Gate read"), "{delta_prompt}");
    assert!(delta_prompt.contains("Mode: delta"), "{delta_prompt}");
    assert!(
        delta_prompt.contains("bug-1 [high] src/lib.rs:7: missing bounds check"),
        "{delta_prompt}"
    );
    assert!(
        delta_prompt.contains(
            "Review only the delta since Since HEAD and verify whether each standing finding is resolved."
        ),
        "{delta_prompt}"
    );

    // Forward copies gate_read when present, does nothing when absent
    let mut child = json!({});
    forward_input(&mut child, &json!({}));
    assert!(child.get("gate_read").is_none());
    forward_input(&mut child, &full_input);
    assert_eq!(child["gate_read"], full_input["gate_read"]);
}

#[test]
fn a_delta_patch_path_no_text_can_name_is_refused_and_a_full_read_names_none() {
    use std::os::unix::ffi::OsStrExt;
    let unnameable = Path::new(std::ffi::OsStr::from_bytes(
        b"/run-\xff/gate-reads/e1.patch",
    ));
    let head = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let mut input = json!({});
    let refusal = attach_input(&mut input, &delta_plan(head, head, &["a"]), unnameable);
    let expected = Unspelled {
        which: RunPath::GateReadPatch,
        path: unnameable.to_path_buf(),
    };
    assert_eq!(refusal, Err(expected.clone()));
    assert_eq!(input, json!({}));
    assert_eq!(
        expected.to_string(),
        "the gate-read patch summary path '/run-\u{fffd}/gate-reads/e1.patch' is not valid \
         UTF-8, so a seat's input could only name another path; the seat is refused before it \
         is requested (decision 0065 slice two, U9c2)"
    );
    attach_input(&mut input, &first_visit_plan(head), unnameable).unwrap();
    assert_eq!(input["gate_read"]["mode"], "full");
    assert_eq!(input["gate_read"].get("patch_summary_path"), None);
}

#[test]
fn plan_for_existing_effect_reconstructs_and_fails_closed_on_malformed() {
    let (_dir, repo, _) = init_repo_on_main();
    let plan = first_correctness_plan(&repo);

    // Reconstruct from existing EffectRequested event and fail closed on malformed record
    let mut ev = gate_event(
        1,
        EventType::EffectRequested,
        json!({
            "effect_id": "e1",
            "phase": "correctness",
            "seat": "correctness",
            "gate_read": plan.to_record(),
        }),
    );
    ev.event_id = "ev1".into();
    assert_eq!(
        plan_for_existing_effect(std::slice::from_ref(&ev), "correctness", "e1")
            .unwrap()
            .map(|request| request.plan),
        Some(plan)
    );
    assert_eq!(
        plan_for_existing_effect(std::slice::from_ref(&ev), "correctness", "missing")
            .unwrap()
            .map(|request| request.plan),
        None
    );

    let mut bad_ev = ev;
    bad_ev.payload["gate_read"] = json!({"mode": "full", "trigger": "bogus"});
    assert!(plan_for_existing_effect(&[bad_ev], "correctness", "e1").is_err());
}

pub(super) fn ok_out(bytes: &[u8]) -> Option<std::process::Output> {
    use std::os::unix::process::ExitStatusExt;
    Some(std::process::Output {
        status: std::process::ExitStatus::from_raw(0),
        stdout: bytes.to_vec(),
        stderr: Vec::new(),
    })
}

fn fail_out(code: i32) -> Option<std::process::Output> {
    use std::os::unix::process::ExitStatusExt;
    Some(std::process::Output {
        status: std::process::ExitStatus::from_raw(code << 8),
        stdout: Vec::new(),
        stderr: Vec::new(),
    })
}

fn observe_stubbed_git(
    prior_head: &str,
    current_head: &str,
    overrides: &[(&str, Option<Output>)],
) -> GitDiffObservation {
    let run_git = |args: &[&str]| {
        if let Some((_, answer)) = overrides.iter().find(|(arg, _)| args.contains(arg)) {
            return answer.clone();
        }
        let bytes = match args.first().copied() {
            Some("rev-parse") => current_head.as_bytes(),
            _ => b"",
        };
        ok_out(bytes)
    };
    observe_git_diff_with(
        Some(prior_head),
        worktree_state(
            &run_git,
            |_| run_git(&["check-ignore"]),
            true,
            |_| WorktreeState::Clean,
        ),
        run_git,
        |_, _| Ancestry::Proven,
        |args| git_stdout(&run_git, args),
    )
}

#[test]
fn observe_git_diff_with_covers_all_fail_closed_and_status_branches() {
    let head_a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let head_b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    for (arg, reply) in [
        ("rev-parse", None),
        ("status", None),
        ("status", fail_out(1)),
        ("--others", None),
        ("-v", None),
        ("-v", fail_out(1)),
        ("--numstat", fail_out(1)),
        ("--raw", fail_out(1)),
    ] {
        assert_eq!(
            observe_stubbed_git(head_a, head_b, &[(arg, reply)]),
            GitDiffObservation::Unreadable,
            "{arg}"
        );
    }

    let numstat = ("--numstat", ok_out(b"1\t1\tsrc/x.rs\0"));
    assert_eq!(
        observe_stubbed_git(head_a, head_b, &[numstat.clone(), ("--patch", fail_out(1))]),
        GitDiffObservation::Unreadable
    );
    let patch = (
        "--patch",
        ok_out(b"diff --git a/src/x.rs b/src/x.rs\n+ok\n"),
    );
    let untracked = ("--others", ok_out(b".forge/results/x.json\0"));
    assert_eq!(
        observe_stubbed_git(head_a, head_b, &[numstat, patch, untracked]),
        GitDiffObservation::Delta {
            current_head: head_b.into(),
            changed_files: vec!["src/x.rs".into()],
            patch: PatchObservation::Complete,
        }
    );
}

#[test]
fn classify_status_ls_files_and_diff_patch_fail_closed_branches() {
    let index = b"H 100644 x 0\t.gitignore\0H 100644 x 0\tsrc/a.rs\0".as_slice();
    let unasked = |_: &[u8]| -> Option<Output> { panic!("no entry needs check-ignore") };
    let forge = b".forge/\0.forge\0".as_slice();
    assert_eq!(
        untracked_state(forge, index, true, unasked),
        WorktreeState::Clean
    );
    let asked = |stdin: &[u8]| {
        assert_eq!(stdin, b":(top).forge/\0:(top).forge\0");
        ok_out(b".gitignore\x001\x00.forge/\x00:(top).forge/\0\0\0\0:(top).forge\0")
    };
    assert_eq!(
        untracked_state(forge, index, false, asked),
        WorktreeState::Dirty
    );
    let mut exit_one = fail_out(1).unwrap();
    exit_one.stdout = b".gitignore\x001\x00target/\x00:(top)target/\0".to_vec();
    let mut fatal = exit_one.clone();
    fatal.status = fail_out(128).unwrap().status;
    for (reply, state) in [
        (
            ok_out(b".gitignore\x001\x00target/\x00p\0"),
            WorktreeState::Clean,
        ),
        (Some(exit_one), WorktreeState::Clean),
        (
            ok_out(b".gitignore\x003\x00!keep.log\x00p\0"),
            WorktreeState::Dirty,
        ),
        (
            ok_out(b"sub/.gitignore\x001\x00*\x00p\0"),
            WorktreeState::Dirty,
        ),
        (
            ok_out(b".git/info/exclude\x001\x00*\x00p\0"),
            WorktreeState::Dirty,
        ),
        (ok_out(b".gitignore\x001\0"), WorktreeState::Unreadable),
        (
            ok_out(b".gitignore\x001\x00t\x00p\x00more\0"),
            WorktreeState::Unreadable,
        ),
        (
            ok_out(b".gitignore\x001\x00t\x00p"),
            WorktreeState::Unreadable,
        ),
        (Some(fatal), WorktreeState::Unreadable),
        (None, WorktreeState::Unreadable),
    ] {
        let check = |_: &[u8]| reply.clone();
        assert_eq!(
            untracked_state(b"p\0", index, true, check),
            state,
            "{reply:?}"
        );
    }
    for raw in [
        b"h src/assumed.rs\0".as_slice(),
        b"S src/skipped.rs\0".as_slice(),
        b"H?x\0".as_slice(),
        b"x\0".as_slice(),
    ] {
        assert_eq!(classify_ls_files_v_z(raw), WorktreeState::Dirty);
    }
    assert_eq!(
        classify_ls_files_v_z(b"H src/a.rs\0H src/b.rs\0"),
        WorktreeState::Clean
    );
}

#[test]
fn first_visit_observes_dirty_worktree_and_assume_unchanged_skip_worktree_force_dirty() {
    let (_dir, repo, head_a) = init_repo_on_main();

    // Clean first_visit observes worktree_dirty == false.
    assert_eq!(
        observe_git_diff(&repo, None, false),
        GitDiffObservation::HeadOnly {
            current_head: Some(head_a.clone()),
            worktree_dirty: false,
        }
    );

    // Dirty first_visit observes worktree_dirty == true.
    std::fs::write(repo.join("base.txt"), "uncommitted\n").unwrap();
    assert_eq!(
        observe_git_diff(&repo, None, false),
        GitDiffObservation::HeadOnly {
            current_head: Some(head_a.clone()),
            worktree_dirty: true,
        }
    );
    git(&repo, &["checkout", "--", "base.txt"]);
    assert!(is_worktree_clean(&repo, false));

    // assume-unchanged hides edits from `git status`, but our ls-files -v check forces dirty!
    git(&repo, &["update-index", "--assume-unchanged", "base.txt"]);
    std::fs::write(repo.join("base.txt"), "hidden edit\n").unwrap();
    assert!(!is_worktree_clean(&repo, false));
    assert_eq!(
        observe_git_diff(&repo, Some(&head_a), false),
        GitDiffObservation::WorktreeDirty {
            current_head: head_a.clone(),
        }
    );
    git(
        &repo,
        &["update-index", "--no-assume-unchanged", "base.txt"],
    );
    git(&repo, &["checkout", "--", "base.txt"]);
    assert!(is_worktree_clean(&repo, false));

    // skip-worktree also forces WorktreeDirty!
    git(&repo, &["update-index", "--skip-worktree", "base.txt"]);
    assert!(!is_worktree_clean(&repo, false));
    assert_eq!(
        observe_git_diff(&repo, Some(&head_a), false),
        GitDiffObservation::WorktreeDirty {
            current_head: head_a,
        }
    );
}

#[test]
fn submodule_gitlink_visible_under_ignore_submodules_all_and_triggers_delta_touches() {
    let (_dir, repo, _) = init_repo_on_main();
    let sub_dir = canonical_tempdir();
    let sub = sub_dir.path();
    git(sub, &["init", "-q"]);
    git(sub, &["config", "user.email", "t@t"]);
    git(sub, &["config", "user.name", "t"]);
    let (sub1, sub2) = submodule_heads(sub);

    // Repo config tries to hide all submodule diffs!
    std::fs::create_dir_all(repo.join("contracts/dependency")).unwrap();
    git(&repo, &["config", "diff.ignoreSubmodules", "all"]);
    git(
        &repo,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("160000,{sub1},contracts/dependency"),
        ],
    );
    git(&repo, &["commit", "-q", "-m", "add submodule gitlink"]);
    let head_a = git(&repo, &["rev-parse", "HEAD"]);

    git(
        &repo,
        &[
            "update-index",
            "--cacheinfo",
            &format!("160000,{sub2},contracts/dependency"),
        ],
    );
    git(&repo, &["commit", "-q", "-m", "bump submodule gitlink"]);
    let head_b = git(&repo, &["rev-parse", "HEAD"]);

    assert_eq!(
        observe_git_diff(&repo, Some(&head_a), false),
        GitDiffObservation::Delta {
            current_head: head_b.clone(),
            changed_files: vec!["contracts/dependency".into()],
            patch: PatchObservation::IncompleteBinary,
        }
    );
    let events = env_with_prior_verdict("review", &head_a);
    assert_eq!(
        plan_for_request(&repo, false, &events, "review", &delta_policy()),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::DeltaIncomplete,
            since_head: Some(head_a.clone()),
            current_head: Some(head_b.clone()),
            worktree_dirty: false,
        }
    );

    let policy: GateReadPolicy = serde_json::from_value(json!({
        "mode": "delta",
        "delta_touches": ["contracts/**"]
    }))
    .unwrap();
    assert_eq!(
        plan_for_request(&repo, false, &events, "review", &policy),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::DeltaTouches,
            since_head: Some(head_a),
            current_head: Some(head_b),
            worktree_dirty: false,
        }
    );
}

#[test]
fn oversized_diff_and_gitattributes_minus_diff_force_full_and_refuse_patch_write() {
    let (_dir, repo, head_a) = init_repo_on_main();
    let policy: GateReadPolicy = serde_json::from_value(json!({"mode": "delta"})).unwrap();
    let events = env_with_prior_verdict("review", &head_a);

    // 1. Diff > 256 KiB triggers full(delta_bytes_gt), never a truncated delta!
    let big_content = format!("{}\n", "x".repeat(MAX_PATCH_BYTES + 2048));
    std::fs::write(repo.join("big.txt"), &big_content).unwrap();
    git(&repo, &["add", "big.txt"]);
    git(&repo, &["commit", "-q", "-m", "big file"]);
    let head_big = git(&repo, &["rev-parse", "HEAD"]);
    assert_eq!(
        plan_for_request(&repo, false, &events, "review", &policy),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::DeltaBytesGt,
            since_head: Some(head_a.clone()),
            current_head: Some(head_big.clone()),
            worktree_dirty: false,
        }
    );

    // Even if forced through write_patch_summary, oversized diff fails closed (no silent truncation).
    let out_dir = canonical_tempdir();
    let big_patch = patch_summary_path(out_dir.path(), "e-big");
    let big_err = write_patch_summary(
        &repo,
        false,
        &GateReadPlan::Delta {
            since_head: head_a.clone(),
            current_head: head_big,
            changed_files: vec!["big.txt".into()],
            changed_files_total: 1,
            standing_findings: vec![],
            carried_findings: Vec::new(),
        },
        &big_patch,
    )
    .unwrap_err();
    assert!(
        matches!(big_err, GateReadPatchError::IncompleteDelta { .. }),
        "{big_err}"
    );

    // 2. Tracked text file with .gitattributes `-diff` forces full(delta_incomplete)!
    git(&repo, &["reset", "--hard", &head_a]);
    std::fs::write(repo.join(".gitattributes"), "secret.rs -diff\n").unwrap();
    std::fs::write(repo.join("secret.rs"), "fn clean() {}\n").unwrap();
    git(&repo, &["add", ".gitattributes", "secret.rs"]);
    git(&repo, &["commit", "-q", "-m", "add secret with -diff"]);
    let head_attr = git(&repo, &["rev-parse", "HEAD"]);

    std::fs::write(repo.join("secret.rs"), "fn backdoor() {}\n").unwrap();
    git(&repo, &["add", "secret.rs"]);
    git(&repo, &["commit", "-q", "-m", "edit secret"]);
    let head_edit = git(&repo, &["rev-parse", "HEAD"]);

    let attr_events = env_with_prior_verdict("review", &head_attr);
    assert_eq!(
        plan_for_request(&repo, false, &attr_events, "review", &policy),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::DeltaIncomplete,
            since_head: Some(head_attr.clone()),
            current_head: Some(head_edit.clone()),
            worktree_dirty: false,
        }
    );

    let bin_patch = patch_summary_path(out_dir.path(), "e-bin");
    let bin_err = write_patch_summary(
        &repo,
        false,
        &GateReadPlan::Delta {
            since_head: head_attr,
            current_head: head_edit,
            changed_files: vec!["secret.rs".into()],
            changed_files_total: 1,
            standing_findings: vec![],
            carried_findings: Vec::new(),
        },
        &bin_patch,
    )
    .unwrap_err();
    assert!(
        matches!(bin_err, GateReadPatchError::IncompleteDelta { .. }),
        "{bin_err}"
    );
}

#[test]
fn write_patch_summary_refuses_symlinks_and_hardlinks_without_modifying_tracked_target() {
    use std::os::unix::fs::symlink;

    let (_dir, repo, head_a) = init_repo_on_main();
    let tracked = repo.join("base.txt");
    let original_bytes = std::fs::read(&tracked).unwrap();
    let plan = commit_patch_fixture(&repo, &head_a);

    // 1. Symlink planted at patch file path pointing to tracked base.txt -> refused, target untouched!
    let run_local = canonical_tempdir();
    let gr_dir = run_local.path().join(GATE_READS_DIR);
    std::fs::create_dir_all(&gr_dir).unwrap();
    let sym_patch = patch_summary_path(run_local.path(), "e-sym");
    symlink(&tracked, &sym_patch).unwrap();
    let sym_err = write_patch_summary(&repo, false, &plan, &sym_patch).unwrap_err();
    assert!(
        matches!(sym_err, GateReadPatchError::WriteFile { .. }),
        "{sym_err}"
    );
    assert_eq!(std::fs::read(&tracked).unwrap(), original_bytes);

    // 2. Hardlink planted at patch file path pointing to tracked base.txt -> refused, target untouched!
    let hl_patch = patch_summary_path(run_local.path(), "e-hl");
    std::fs::hard_link(&tracked, &hl_patch).unwrap();
    let hl_err = write_patch_summary(&repo, false, &plan, &hl_patch).unwrap_err();
    assert!(
        matches!(hl_err, GateReadPatchError::WriteFile { .. }),
        "{hl_err}"
    );
    assert_eq!(std::fs::read(&tracked).unwrap(), original_bytes);

    // 3. Symlink planted at `gate-reads` directory -> refused fail-closed!
    let sym_dir_root = canonical_tempdir();
    symlink(&repo, sym_dir_root.path().join(GATE_READS_DIR)).unwrap();
    let dir_sym_patch = patch_summary_path(sym_dir_root.path(), "e-dirsym");
    let dir_err = write_patch_summary(&repo, false, &plan, &dir_sym_patch).unwrap_err();
    assert!(
        matches!(dir_err, GateReadPatchError::CreateDir { .. }),
        "{dir_err}"
    );
    assert!(!repo.join("e-dirsym.patch").exists());

    // 4. Honest retry of the exact same regular patch succeeds idempotently;
    // mismatched regular file fails closed.
    let ok_patch = patch_summary_path(run_local.path(), "e-ok");
    write_patch_summary(&repo, false, &plan, &ok_patch).unwrap();
    write_patch_summary(&repo, false, &plan, &ok_patch).unwrap();
    std::fs::write(&ok_patch, "tampered").unwrap();
    let mismatch_err = write_patch_summary(&repo, false, &plan, &ok_patch).unwrap_err();
    assert!(
        matches!(mismatch_err, GateReadPatchError::WriteFile { .. }),
        "{mismatch_err}"
    );
}

#[test]
fn plan_for_existing_effect_reads_last_effect_requested_on_retry() {
    let head_a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let head_b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let events = vec![
        gate_event(
            1,
            EventType::EffectRequested,
            json!({
                "effect_id": "e-dedup",
                "phase": "verify",
                "seat": "verify",
                "gate_read": {
                    "mode": "full",
                    "trigger": "first_visit",
                    "current_head": head_a,
                    "worktree_dirty": false
                }
            }),
        ),
        gate_event(
            2,
            EventType::EffectRequested,
            json!({
                "effect_id": "e-dedup",
                "phase": "verify",
                "seat": "verify",
                "gate_read": {
                    "mode": "delta",
                    "since_head": head_a,
                    "current_head": head_b,
                    "changed_files": ["src/lib.rs"],
                    "changed_files_total": 1,
                    "standing_findings": []
                }
            }),
        ),
    ];
    let plan = plan_for_existing_effect(&events, "verify", "e-dedup")
        .unwrap()
        .expect("latest plan")
        .plan;
    assert_eq!(
        plan,
        GateReadPlan::Delta {
            since_head: head_a.into(),
            current_head: head_b.into(),
            changed_files: vec!["src/lib.rs".into()],
            changed_files_total: 1,
            standing_findings: vec![],
            carried_findings: Vec::new(),
        }
    );
}

fn delta_plan(since: &str, current: &str, changed: &[&str]) -> GateReadPlan {
    GateReadPlan::Delta {
        since_head: since.into(),
        current_head: current.into(),
        changed_files: changed.iter().map(|path| (*path).into()).collect(),
        changed_files_total: changed.len(),
        standing_findings: vec![],
        carried_findings: Vec::new(),
    }
}

fn first_correctness_plan(repo: &Path) -> GateReadPlan {
    let policy = GateReadPolicy {
        mode: GateReadPolicyMode::Delta,
        delta_files_gt: Some(5),
        delta_touches: vec![DeltaGlob::parse("contracts/**").unwrap()],
    };
    plan_for_request(repo, false, &[], "correctness", &policy)
}

fn gate_engine(dir: &Path, repo: &Path, db: &str, feature: &str) -> Engine {
    let body = SeatBody::Invocation(single_invocation(SeatClass::Gate));
    let bundle = fixture::bundle(dir, body);
    let store = Store::open(&dir.join(db)).unwrap();
    Engine::start(store, bundle, feature, Some(repo.to_path_buf())).unwrap()
}

fn first_visit_plan(head: &str) -> GateReadPlan {
    GateReadPlan::Full {
        trigger: WholeReadTrigger::FirstVisit,
        since_head: None,
        current_head: Some(head.into()),
        worktree_dirty: false,
    }
}

#[test]
fn dispatch_and_armed_head_checks_cover_moved_dirty_unreadable_and_step_spans() {
    let (dir, repo, head_a) = init_repo_on_main();
    let head_b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let mut engine = gate_engine(dir.path(), &repo, "armed.db", "armed head checks");
    let full_plan = first_visit_plan(&head_a);
    let delta_plan = delta_plan(&head_a, &head_a, &[]);

    // Full plan bypasses delta dispatch checks.
    engine.verify_delta_dispatch_head(&full_plan).unwrap();

    // Matching clean Delta succeeds.
    engine.heads = HeadReads::scripted(&[&head_a]);
    engine.verify_delta_dispatch_head(&delta_plan).unwrap();

    // Live HEAD moved to another commit -> HeadMoved.
    engine.heads = HeadReads::scripted(&[head_b]);
    let moved = engine.verify_delta_dispatch_head(&delta_plan).unwrap_err();
    assert!(
        matches!(
            &moved,
            GateReadDispatchRefusal::HeadMoved { planned, observed }
                if *planned == head_a && *observed == head_b
        ),
        "{moved}"
    );

    // Live HEAD unreadable (`None`) -> HeadMoved with "<unreadable>".
    engine.heads = HeadReads::Scripted(Box::new(|_| None));
    let unreadable = engine.verify_delta_dispatch_head(&delta_plan).unwrap_err();
    assert!(
        matches!(
            &unreadable,
            GateReadDispatchRefusal::HeadMoved { planned, observed }
                if *planned == head_a && observed == "<unreadable>"
        ),
        "{unreadable}"
    );

    // Worktree dirtied between request and dispatch -> WorktreeDirty.
    engine.heads = HeadReads::scripted(&[&head_a]);
    std::fs::write(repo.join("base.txt"), "dirty\n").unwrap();
    let dirty = engine.verify_delta_dispatch_head(&delta_plan).unwrap_err();
    assert!(
        matches!(
            &dirty,
            GateReadDispatchRefusal::WorktreeDirty { planned } if *planned == head_a
        ),
        "{dirty}"
    );
    git(&repo, &["checkout", "--", "base.txt"]);
}

#[test]
fn armed_delta_head_checks_cover_effect_unreadable_and_sequence_step_spans() {
    let (dir, repo, head_a) = init_repo_on_main();
    let head_b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let mut engine = gate_engine(dir.path(), &repo, "armed2.db", "armed span checks");
    let full_plan = first_visit_plan(&head_a);
    let delta_plan = delta_plan(&head_a, &head_a, &[]);
    // Armed span checks: None / Full / unarmed all pass.
    engine.active_gate_read = None;
    engine.verify_armed_delta_head(Span::Effect).unwrap();
    engine.active_gate_read = Some(ActiveGateRead::from_plan(&full_plan));
    engine.verify_armed_delta_head(Span::Effect).unwrap();
    engine.active_gate_read = Some(ActiveGateRead::from_plan(&delta_plan));
    engine.verify_armed_delta_head(Span::Effect).unwrap();
    engine.verify_armed_delta_head(Span::Step).unwrap();

    // Armed effect span matches planned HEAD -> Ok; moved or unreadable -> ArmedHeadMoved.
    engine.heads = HeadReads::scripted(&[&head_a]);
    engine.begin_effect_span(true, false, false);
    engine.verify_armed_delta_head(Span::Effect).unwrap();

    engine.heads = HeadReads::scripted(&[head_b]);
    engine.begin_effect_span(true, false, false);
    let armed_eff = engine.verify_armed_delta_head(Span::Effect).unwrap_err();
    assert!(
        matches!(
            &armed_eff,
            GateReadDispatchRefusal::ArmedHeadMoved { planned, observed }
                if *planned == head_a && *observed == head_b
        ),
        "{armed_eff}"
    );

    engine.heads = HeadReads::Scripted(Box::new(|_| None));
    engine.begin_effect_span(true, false, false);
    let armed_none = engine.verify_armed_delta_head(Span::Effect).unwrap_err();
    assert!(
        matches!(
            &armed_none,
            GateReadDispatchRefusal::ArmedHeadMoved { planned, observed }
                if *planned == head_a && observed == "<unreadable>"
        ),
        "{armed_none}"
    );

    // Armed sequence gate step span matches -> Ok; moved -> ArmedHeadMoved.
    engine.heads = HeadReads::scripted(&[&head_a]);
    engine.begin_step_span(true, false);
    engine.verify_armed_delta_head(Span::Step).unwrap();

    engine.heads = HeadReads::scripted(&[head_b]);
    engine.begin_step_span(true, false);
    let armed_step = engine.verify_armed_delta_head(Span::Step).unwrap_err();
    assert!(
        matches!(
            &armed_step,
            GateReadDispatchRefusal::ArmedHeadMoved { planned, observed }
                if *planned == head_a && *observed == head_b
        ),
        "{armed_step}"
    );
}

fn delta_policy() -> GateReadPolicy {
    serde_json::from_value(json!({"mode": "delta"})).unwrap()
}

#[test]
fn filter_preflight_precedes_status_on_a_same_size_edit() {
    let (dir, repo, _) = init_repo_on_main();
    std::fs::write(repo.join(".gitattributes"), "base.txt filter=record\n").unwrap();
    git(&repo, &["add", ".gitattributes"]);
    git(&repo, &["commit", "-qm", "declare clean filter"]);
    let head = git(&repo, &["rev-parse", "HEAD"]);
    let marker = dir.path().join("filter-ran");
    let filter = format!(
        "sh -c 'cat >/dev/null; touch \"{}\"; echo base'",
        marker.display()
    );
    git(&repo, &["config", "filter.record.clean", &filter]);
    std::fs::write(repo.join("base.txt"), "edit\n").unwrap();

    let plan = plan_for_request(
        &repo,
        false,
        &env_with_prior_verdict("verify", &head),
        "verify",
        &delta_policy(),
    );
    assert!(
        !marker.exists(),
        "worktree observation executed the clean filter"
    );
    assert_eq!(
        plan,
        GateReadPlan::Full {
            trigger: WholeReadTrigger::UnreadableGit,
            since_head: Some(head),
            current_head: None,
            worktree_dirty: true,
        }
    );
}

#[test]
fn untracked_file_hidden_only_by_info_exclude_still_forces_full() {
    let (_dir, repo, _) = init_repo_on_main();
    std::fs::write(repo.join(".gitignore"), "build.tmp\n").unwrap();
    git(&repo, &["add", ".gitignore"]);
    git(&repo, &["commit", "-qm", "ignore build output"]);
    let head = git(&repo, &["rev-parse", "HEAD"]);
    std::fs::write(repo.join("build.tmp"), "output").unwrap();
    assert!(is_worktree_clean(&repo, false));
    std::fs::write(repo.join(".git/info/exclude"), "source.rs\n").unwrap();
    std::fs::write(repo.join("source.rs"), "source").unwrap();
    assert_eq!(git(&repo, &["status", "--porcelain"]), "");

    assert_eq!(
        plan_for_request(
            &repo,
            false,
            &env_with_prior_verdict("verify", &head),
            "verify",
            &delta_policy(),
        ),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::WorktreeDirty,
            since_head: Some(head.clone()),
            current_head: Some(head),
            worktree_dirty: true,
        }
    );
}

/// Decision 0109 ruling 9, the untracked rule: only a tracked ignore rule
/// hides an untracked path, and never by a negation.
#[test]
fn an_untracked_gitignore_hides_nothing_and_a_tracked_rule_admits() {
    let (_dir, repo, _) = init_repo_on_main();
    std::fs::write(
        repo.join(".gitignore"),
        "target/\n*.log\n!keep.log\nlib/.gitignore\n",
    )
    .unwrap();
    git(&repo, &["add", ".gitignore"]);
    git(&repo, &["commit", "-qm", "tracked ignore rules"]);
    std::fs::create_dir_all(repo.join("target/debug")).unwrap();
    std::fs::write(repo.join("target/debug/out"), "build").unwrap();
    std::fs::write(repo.join("target/.gitignore"), "!*\n").unwrap();
    std::fs::write(repo.join("x.log"), "log").unwrap();
    assert!(is_worktree_clean(&repo, false));
    let hidden: [&[(&str, &str)]; 4] = [
        &[("src/.gitignore", "*\n"), ("src/new.rs", "fn rogue() {}\n")],
        &[
            ("fresh/.gitignore", "*\n"),
            ("fresh/new.rs", "fn rogue() {}\n"),
        ],
        &[("keep.log", "kept")],
        &[
            ("lib/.gitignore", "new.rs\n"),
            ("lib/new.rs", "fn rogue() {}\n"),
        ],
    ];
    for files in hidden {
        for &(rel, content) in files {
            let target = repo.join(rel);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            std::fs::write(&target, content).unwrap();
        }
        assert!(!is_worktree_clean(&repo, false), "{files:?}");
        for &(rel, _) in files {
            std::fs::remove_file(repo.join(rel)).unwrap();
        }
    }
    assert!(is_worktree_clean(&repo, false));
}

#[test]
fn bounded_patch_reader_stops_a_producer_at_the_first_excess_byte() {
    let result = read_bounded_patch(Command::new("head").args([
        "-c",
        &(MAX_PATCH_BYTES * 4).to_string(),
        "/dev/zero",
    ]))
    .unwrap();
    assert_eq!(result.len(), MAX_PATCH_BYTES + 1);
    let error =
        read_bounded_patch(&mut Command::new("/nonexistent-gate-read-program")).unwrap_err();
    assert!(matches!(error, PatchReadError::Io(err) if err.kind() == std::io::ErrorKind::NotFound));
    assert_eq!(
        classify_patch_bytes(&result),
        PatchObservation::ExceedsMaxBytes
    );
}

#[test]
fn submodule_cleanliness_preflights_the_submodule_filters() {
    let (dir, repo, _) = init_repo_on_main();
    let source = dir.path().join("source");
    std::fs::create_dir(&source).unwrap();
    git(&source, &["init", "-q", "-b", "main"]);
    std::fs::write(source.join("sub.txt"), "base\n").unwrap();
    std::fs::write(source.join(".gitattributes"), "sub.txt filter=record\n").unwrap();
    git(&source, &["add", "."]);
    git(&source, &["commit", "-qm", "base"]);
    git(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            source.to_str().unwrap(),
            "dependency",
        ],
    );
    git(&repo, &["commit", "-qm", "track submodule"]);
    let submodule = repo.join("dependency");
    assert!(is_worktree_clean(&repo, false));
    let nested_forge = submodule.join(".forge");
    std::fs::create_dir(&nested_forge).unwrap();
    let source = nested_forge.join("source");
    std::fs::write(&source, "submodule source").unwrap();
    assert!(!is_worktree_clean(&repo, false));
    std::fs::remove_file(source).unwrap();

    std::fs::write(submodule.join("sub.txt"), "edit\n").unwrap();
    assert!(!is_worktree_clean(&repo, false));

    let marker = dir.path().join("filter-ran");
    let clean = format!(
        "sh -c 'cat >/dev/null; touch \"{}\"; echo base'",
        marker.display()
    );
    git(&submodule, &["config", "filter.record.clean", &clean]);
    assert!(!is_worktree_clean(&repo, false));
    assert!(
        !marker.exists(),
        "worktree observation executed the submodule's filter"
    );
}

#[test]
fn gate_read_dispatch_parks_on_a_malformed_journal_delta() {
    use brokkr_core::fold::Cursor;

    use crate::engine::tests::{engine, event, single_body, state};

    let (_dir, mut runtime) = engine(single_body(vec!["missing-driver".into()]));
    let request = event(
        EventType::EffectRequested,
        json!({
            "effect_id": "effect", "input_digest": "irrelevant",
            "gate_read": {"mode": "delta"}
        }),
    );
    let expected = GateReadRecordError::Shape(GateReadRecordError::InvalidDelta.to_string());
    let current = state(Some("work"), Cursor::RequestEffect);
    runtime
        .execute(&[request], &current, "effect", "work")
        .unwrap();

    let events = runtime.store.load(&runtime.run_id).unwrap();
    let refusal = events
        .iter()
        .find(|event| event.event_type == EventType::EffectIndeterminate)
        .unwrap();
    assert_eq!(refusal.payload["reason"], expected.to_string());
}

#[test]
fn numstat_refuses_empty_paths_and_detects_binary_on_either_side() {
    assert_eq!(diff_numstat(&|_| ok_out(b"1\t0\t\0"), "a", "b"), None);
    assert_eq!(
        diff_numstat(&|_| ok_out(b"-\t0\ta\x001\t-\tb\0"), "a", "b"),
        Some((vec!["a".into(), "b".into()], true))
    );
    assert!(!is_git_binary_notice("Binary files without a suffix"));
}

#[test]
fn raw_listing_flags_a_gitlink_on_either_side_and_refuses_malformed_records() {
    let raw = |bytes: &'static [u8]| diff_has_gitlink(&|_| ok_out(bytes), "a", "b");
    assert_eq!(raw(b""), Some(false));
    assert_eq!(raw(b":100644 100644 x y M\0:160000 x\0"), Some(false));
    assert_eq!(raw(b":100644 100644 x y M\0src/a.rs\0"), Some(false));
    assert_eq!(raw(b":000000 160000 x y A\0dep\0"), Some(true));
    assert_eq!(raw(b":160000 000000 x y D\0dep\0"), Some(true));
    assert_eq!(raw(b"100644 100644 x y M\0src/a.rs\0"), None);
    assert_eq!(raw(b":100644\0src/a.rs\0"), None);
    assert_eq!(raw(b":100644 100644 x y M\0"), None);
    assert_eq!(raw(b":100644 100644 x y M\0\0"), None);
    assert_eq!(diff_has_gitlink(&|_| fail_out(1), "a", "b"), None);
}

#[test]
fn submodule_inventory_refuses_unreadable_worktrees() {
    let dir = canonical_tempdir();
    let repo = dir.path();
    assert_eq!(
        observe_submodules(repo, false, &|_| None, vec![b"submodule"]),
        WorktreeState::Unreadable
    );

    let read_root = |_: &[&str]| ok_out(repo.as_os_str().as_bytes());
    let long_component = vec![b'x'; 4096];
    assert_eq!(
        observe_submodules(repo, false, &read_root, vec![&long_component]),
        WorktreeState::Unreadable
    );

    std::fs::create_dir_all(repo.join("submodule/.git")).unwrap();
    assert_eq!(
        observe_submodules(repo, false, &read_root, vec![b"submodule"]),
        WorktreeState::Unreadable
    );
}

#[test]
fn gate_read_abort_propagates_a_journal_refusal() {
    let (dir, repo, _) = init_repo_on_main();
    let mut engine = gate_engine(dir.path(), &repo, "gate-read-abort.db", "abort delta");
    engine.run_id = "missing-run".into();

    let error = engine
        .abort_gate_read_ids("effect", "attempt", "stale delta")
        .unwrap_err();
    assert!(
        matches!(
            &error,
            crate::engine::EngineError::Store(brokkr_store::StoreError::Sqlite(
                rusqlite::Error::SqliteFailure(code, _)
            )) if code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_FOREIGNKEY
        ),
        "{error:?}"
    );
}

fn two_hunk_repo() -> (tempfile::TempDir, PathBuf, String, String) {
    let (dir, repo, _) = init_repo_on_main();
    let lines = (1..=30)
        .map(|line| format!("line {line}\n"))
        .collect::<String>();
    let since = commit_file(&repo, "base.txt", &lines, "long base");
    let edit = lines
        .replace("line 4\n", "first edit\ninserted\n")
        .replace("line 24\n", "second edit\n");
    let head = commit_file(&repo, "base.txt", &edit, "two hunks");
    (dir, repo, since, head)
}

#[test]
fn patch_regeneration_accepts_interleaved_sections_of_a_directory_pathspec() {
    let (dir, repo, since) = init_repo_on_main();
    let order = dir.path().join("diff-order");
    std::fs::write(&order, "base.txt/a\nother.txt\nbase.txt/b\nbase.txt\n").unwrap();
    git(
        &repo,
        &["config", "diff.orderFile", order.to_str().unwrap()],
    );
    std::fs::remove_file(repo.join("base.txt")).unwrap();
    std::fs::create_dir(repo.join("base.txt")).unwrap();
    std::fs::write(repo.join("base.txt/a"), "first\n").unwrap();
    std::fs::write(repo.join("base.txt/b"), "second\n").unwrap();
    std::fs::write(repo.join("other.txt"), "interleaved\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "replace the file"]);
    let head = git(&repo, &["rev-parse", "HEAD"]);
    let events = env_with_prior_verdict("review", &since);
    let plan = plan_for_request(&repo, false, &events, "review", &delta_policy());
    assert!(matches!(
        &plan,
        GateReadPlan::Delta { changed_files_total: 4, standing_findings, .. }
        if standing_findings.len() == 1 && standing_findings[0].line() == Some(1)
    ));
    let published = render_patch_summary(&repo, false, &since, &head, 4).unwrap();
    assert_eq!(
        published
            .lines()
            .filter(|line| line.starts_with("diff --git "))
            .collect::<Vec<_>>(),
        [
            "diff --git a/base.txt/a b/base.txt/a",
            "diff --git a/other.txt b/other.txt",
            "diff --git a/base.txt/b b/base.txt/b",
            "diff --git a/base.txt b/base.txt",
        ]
    );
    let path = dir.path().join("interleaved.patch");
    write_patch_summary(&repo, false, &plan, &path).unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), published);
}

#[test]
fn patch_regeneration_refuses_a_standing_line_dropped_by_git_config() {
    let (dir, repo, since, head) = two_hunk_repo();
    let mut events = env_with_prior_verdict("review", &since);
    events[1].payload["result"]["findings"][0]["line"] = json!(14);
    events[1].payload["result"]["findings"][0]["severity"] = json!("high");

    git(&repo, &["config", "diff.interHunkContext", "15"]);
    let plan = plan_for_request(&repo, false, &events, "review", &delta_policy());
    let GateReadPlan::Delta {
        standing_findings, ..
    } = &plan
    else {
        panic!("joined hunks must cover the standing finding: {plan:?}");
    };
    assert_eq!(
        standing_findings
            .iter()
            .map(Finding::line)
            .collect::<Vec<_>>(),
        [Some(14)]
    );
    let initial = dir.path().join("initial.patch");
    write_patch_summary(&repo, false, &plan, &initial).unwrap();
    let original = std::fs::read_to_string(initial).unwrap();
    assert!(original.lines().any(|line| line == " line 14"));
    let coverage = carry::PatchCoverage::new(&repo, false, &since, &head, "");
    assert!(!carry::covers_standing(&coverage, standing_findings));
    let coverage = carry::PatchCoverage::new(&repo, false, &since, &since, &original);
    assert!(!carry::covers_standing(&coverage, standing_findings));

    git(&repo, &["config", "diff.interHunkContext", "0"]);
    let regenerated = dir.path().join("regenerated.patch");
    let refusal = write_patch_summary(&repo, false, &plan, &regenerated).unwrap_err();
    assert!(matches!(
        refusal,
        GateReadPatchError::IncompleteDelta {
            since_head,
            current_head,
            reason: "generated diff no longer covers a standing finding",
        } if since_head == since && current_head == head
    ));
    assert!(!regenerated.exists());
}

#[test]
fn patch_regeneration_refuses_a_carried_line_covered_by_wider_hunks() {
    let (dir, repo, since, head) = two_hunk_repo();
    let mut events = env_with_prior_verdict("review", &since);
    events[1].payload["result"]["findings"][0]["line"] = json!(14);

    git(&repo, &["config", "diff.interHunkContext", "0"]);
    let plan = plan_for_request(&repo, false, &events, "review", &delta_policy());
    assert!(
        matches!(&plan, GateReadPlan::Delta { standing_findings, carried_findings, .. }
        if standing_findings.is_empty() && carried_findings.len() == 1
        && carried_findings[0].line() == Some(15))
    );
    let prior = prior_verdict(&events, "review").unwrap();
    let original = dir.path().join("initial.patch");
    super::write_patch_summary(&repo, false, &plan, &prior.findings, &original).unwrap();
    assert!(!std::fs::read_to_string(original)
        .unwrap()
        .lines()
        .any(|line| line == " line 14"));

    events[1].payload["result"]["findings"][0]["line"] = json!(13);
    let shifted = prior_verdict(&events, "review").unwrap();
    let wrong_line = dir.path().join("wrong-line.patch");
    assert!(matches!(
        super::write_patch_summary(&repo, false, &plan, &shifted.findings, &wrong_line),
        Err(GateReadPatchError::IncompleteDelta {
            reason: "generated diff no longer preserves a carried finding",
            ..
        })
    ));
    assert!(!wrong_line.exists());

    git(&repo, &["config", "diff.interHunkContext", "15"]);
    let widened = dir.path().join("widened.patch");
    let refusal =
        super::write_patch_summary(&repo, false, &plan, &prior.findings, &widened).unwrap_err();
    assert!(matches!(
        refusal,
        GateReadPatchError::IncompleteDelta {
            since_head,
            current_head,
            reason: "generated diff no longer preserves a carried finding",
        } if since_head == since && current_head == head
    ));
    assert!(!widened.exists());
}

#[test]
fn an_untouched_high_finding_blocks_below_a_critical_return_threshold() {
    let (_dir, repo, _) = init_repo_on_main();
    let since = commit_file(&repo, "other.txt", "critical problem\n", "base for fix");
    let head = commit_file(&repo, "other.txt", "fixed\n", "fix critical problem");
    let mut events = env_with_prior_verdict("review", &since);
    let findings = events[1].payload["result"]["findings"]
        .as_array_mut()
        .unwrap();
    findings[0]["severity"] = json!("high");
    findings.push(json!({
        "id": "critical", "site": "d".repeat(64), "file": "other.txt", "line": 1,
        "summary": "critical problem", "severity": "critical", "security": false,
    }));
    assert_eq!(
        super::plan_for_request(
            &repo,
            false,
            &events,
            ("review", Some(Severity::Critical)),
            &delta_policy()
        ),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::OutsideThreshold,
            since_head: Some(since),
            current_head: Some(head),
            worktree_dirty: false,
        },
    );
}

#[test]
fn recovery_refuses_unknown_or_omitted_carried_findings() {
    let head = "a".repeat(40);
    let mut events = env_with_prior_verdict("review", &head);
    let key = json!({"site": "d".repeat(64), "id": "base"});
    events.push(gate_event(
        4,
        EventType::EffectRequested,
        json!({
            "effect_id": "e1", "phase": "review",
            "gate_read": {
                "mode": "delta", "since_head": head, "current_head": head,
                "changed_files": [], "changed_files_total": 0, "standing_findings": [],
                "carried_findings": [{"key": key, "line": 1}]
            }
        }),
    ));
    let restored = plan_for_existing_effect(&events, "review", "e1")
        .unwrap()
        .unwrap()
        .plan;
    assert!(
        matches!(restored, GateReadPlan::Delta { carried_findings, .. }
        if carried_findings.len() == 1 && carried_findings[0].key() == serde_json::from_value(key.clone()).unwrap())
    );
    for carries in [
        json!([{"key": {"site": "d".repeat(64), "id": "absent"}, "line": 1}]),
        json!([]),
    ] {
        events[3].payload["gate_read"]["carried_findings"] = carries;
        let refusal = plan_for_existing_effect(&events, "review", "e1").unwrap_err();
        assert_eq!(refusal, GateReadRecordError::InvalidFindingPartition);
        assert_eq!(refusal.to_string(),
            "gate_read delta finding references do not partition the prior findings into standing findings and nonblocking carries");
    }
    events[1].payload["result"]["findings"][0]["severity"] = json!("high");
    events[3].payload["gate_read"]["carried_findings"] = json!([{"key": key, "line": 1}]);
    assert_eq!(
        plan_for_existing_effect(&events, "review", "e1").unwrap_err(),
        GateReadRecordError::InvalidFindingPartition
    );
}

#[test]
fn recovery_refuses_a_carried_line_changed_after_the_request() {
    use brokkr_core::canonical::sha256_hex;
    use brokkr_core::fold::Cursor;

    use crate::engine::tests::{engine, single_body, state};

    let (_dir, repo, _) = init_repo_on_main();
    let since = commit_file(&repo, "base.txt", "first\nsecond\n", "two lines");
    let mut events = env_with_prior_verdict("work", &since);
    let (_engine_dir, mut runtime) = engine(single_body(vec!["missing-driver".into()]));
    runtime.repo = repo.clone();
    let current = state(Some("work"), Cursor::RequestEffect);
    let request = GateReadRequest::new(
        plan_for_request(&repo, false, &events, "work", &delta_policy()),
        &events,
        "effect",
        4,
    );
    let input = runtime
        .seat_input_with_gate_read(&current, "work", "effect", Some(&request))
        .unwrap();
    events.push(gate_event(
        4,
        EventType::EffectRequested,
        json!({
            "effect_id": "effect", "phase": "work", "seat": "work",
            "input_digest": sha256_hex(&input), "gate_read": request.plan.to_record()
        }),
    ));
    let recovered = plan_for_existing_effect(&events, "work", "effect")
        .unwrap()
        .unwrap();
    assert_eq!(recovered.plan, request.plan);
    events[3].payload["gate_read"]["carried_findings"][0]["line"] = json!(2);

    runtime
        .execute(&events, &current, "effect", "work")
        .unwrap();
    let journal = runtime.store.load(&runtime.run_id).unwrap();
    let failure = journal
        .iter()
        .find(|event| event.event_type == EventType::EffectFailed)
        .unwrap();
    assert_eq!(failure.payload["error"],
        "rebuilt seat input does not match the digest recorded at request time; refusing to execute a different effect");
    assert!(!request.patch_path(&runtime.run_local(), "effect").exists());
}

#[test]
fn verified_ancestry_refuses_a_mismatched_intermediate_commit() {
    let (_dir, repo, since) = init_repo_on_main();
    let middle = commit_file(&repo, "middle.txt", "middle\n", "middle");
    let head = commit_file(&repo, "head.txt", "head\n", "head");
    let events = env_with_prior_verdict("review", &since);
    let plan = || plan_for_request(&repo, false, &events, "review", &delta_policy());
    assert_eq!(plan().mode(), GateReadMode::Delta);

    let forged = git(
        &repo,
        &[
            "commit-tree",
            "HEAD^{tree}",
            "-p",
            &since,
            "-m",
            "forged middle",
        ],
    );
    let loose = |id: &str| repo.join(".git/objects").join(&id[..2]).join(&id[2..]);
    std::fs::remove_file(loose(&middle)).unwrap();
    std::fs::copy(loose(&forged), loose(&middle)).unwrap();
    assert_eq!(
        git(&repo, &["cat-file", "commit", &middle]),
        git(&repo, &["cat-file", "commit", &forged])
    );
    assert_eq!(
        plan(),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::AncestorLost,
            since_head: Some(since),
            current_head: Some(head),
            worktree_dirty: false,
        }
    );
}

fn commit_with_oversized_message(dir: &Path, repo: &Path) {
    let message = dir.join("message");
    std::fs::write(&message, "x".repeat(17 * 1024 * 1024)).unwrap();
    git(
        repo,
        &[
            "commit",
            "--allow-empty",
            "-q",
            "-F",
            message.to_str().unwrap(),
        ],
    );
}

#[test]
fn protected_path_takes_precedence_over_oversized_ancestry() {
    let (dir, repo, since) = init_repo_on_main();
    std::fs::create_dir(repo.join("contracts")).unwrap();
    std::fs::write(repo.join("contracts/spec.json"), "{}\n").unwrap();
    git(&repo, &["add", "contracts/spec.json"]);
    commit_with_oversized_message(dir.path(), &repo);
    let events = env_with_prior_verdict("review", &since);
    let policy = GateReadPolicy {
        delta_touches: vec![DeltaGlob::parse("contracts/**").unwrap()],
        ..delta_policy()
    };
    assert_eq!(
        plan_for_request(&repo, false, &events, "review", &policy),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::DeltaTouches,
            since_head: Some(since),
            current_head: Some(git(&repo, &["rev-parse", "HEAD"])),
            worktree_dirty: false,
        },
    );
}

#[test]
fn unchanged_finding_blob_can_exhaust_the_object_budget() {
    let (_dir, repo, _) = init_repo_on_main();
    let since = commit_file(
        &repo,
        "base.txt",
        &"line\n".repeat(4 * 1024 * 1024),
        "large base",
    );
    let events = env_with_prior_verdict("review", &since);
    assert_eq!(
        observe_git_diff(&repo, Some(&since), false),
        GitDiffObservation::Delta {
            current_head: since.clone(),
            changed_files: vec![],
            patch: PatchObservation::Complete,
        },
    );
    assert_budget_plan(
        &repo,
        &since,
        &events,
        WholeReadTrigger::DeltaBytesGt,
        false,
    );
}

#[test]
fn oversized_commit_message_requires_a_whole_read() {
    let (dir, repo, since) = init_repo_on_main();
    commit_with_oversized_message(dir.path(), &repo);
    let mut events = env_with_prior_verdict("review", &since);
    assert_budget_plan(
        &repo,
        &since,
        &events,
        WholeReadTrigger::DeltaBytesGt,
        false,
    );
    events[1].payload["result"]["covered"]["dirty"] = json!(true);
    assert_budget_plan(
        &repo,
        &since,
        &events,
        WholeReadTrigger::WorktreeDirty,
        false,
    );
    events[1].payload["result"]["covered"]["dirty"] = json!(false);
    std::fs::write(repo.join("base.txt"), "dirty\n").unwrap();
    assert_budget_plan(
        &repo,
        &since,
        &events,
        WholeReadTrigger::WorktreeDirty,
        true,
    );

    let head = git(&repo, &["rev-parse", "HEAD"]);
    assert_eq!(
        observe_git_diff_with(
            Some(&since),
            WorktreeState::Unreadable,
            |_| ok_out(head.as_bytes()),
            |_, _| Ancestry::BudgetExceeded,
            |_| unreachable!("an unreadable worktree refuses before generating a patch"),
        ),
        GitDiffObservation::Unreadable
    );
}

#[test]
fn old_and_new_finding_blobs_share_one_object_budget() {
    let (_dir, repo, _) = init_repo_on_main();
    commit_file(&repo, "unrelated.txt", "unrelated\n", "unrelated file");
    let text = "stable line\n".repeat(900_000);
    let since = commit_file(&repo, "base.txt", &format!("old\n{text}"), "large base");
    let head = commit_file(&repo, "base.txt", &format!("new\n{text}"), "small patch");
    let mut events = env_with_prior_verdict("review", &since);
    for line in [1, 100] {
        events[1].payload["result"]["findings"][0]["line"] = json!(line);
        assert_budget_plan(
            &repo,
            &since,
            &events,
            WholeReadTrigger::DeltaBytesGt,
            false,
        );
    }
    events[1].payload["result"]["findings"][0]["file"] = json!("unrelated.txt");
    events[1].payload["result"]["findings"][0]["line"] = json!(1);
    assert_budget_plan(
        &repo,
        &since,
        &events,
        WholeReadTrigger::DeltaBytesGt,
        false,
    );

    let prior = prior_verdict(&events, "review").unwrap();
    let changed = vec!["base.txt".to_owned()];
    let candidate = plan_gate_read(
        &delta_policy(),
        Some(&prior),
        GitDiffObservation::Delta {
            current_head: head.clone(),
            changed_files: changed.clone(),
            patch: PatchObservation::Complete,
        },
    );
    let missing = git(&repo, &["rev-parse", "HEAD:base.txt"]);
    let object = repo
        .join(".git/objects")
        .join(&missing[..2])
        .join(&missing[2..]);
    std::fs::remove_file(object).unwrap();
    let mut objects = objects::ObjectReader::new(&repo, false);
    assert_eq!(
        carry::place(candidate, &changed, None, &mut objects),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::UnreadableGit,
            since_head: Some(since),
            current_head: Some(head),
            worktree_dirty: false,
        },
    );
}

#[test]
fn findings_share_the_budget_for_the_same_verified_blobs() {
    let (_dir, repo, _) = init_repo_on_main();
    let text = "stable line\n".repeat(500_000);
    let since = commit_file(&repo, "base.txt", &format!("old\n{text}"), "large base");
    commit_file(&repo, "base.txt", &format!("new\n{text}"), "small patch");
    let mut events = env_with_prior_verdict("review", &since);
    let findings = events[1].payload["result"]["findings"]
        .as_array_mut()
        .unwrap();
    let original = findings.pop().unwrap();
    for line in [100, 200, 300] {
        let mut finding = original.clone();
        finding["id"] = json!(format!("base-{line}"));
        finding["line"] = json!(line);
        findings.push(finding);
    }
    let plan = plan_for_request(&repo, false, &events, "review", &delta_policy());
    let GateReadPlan::Delta {
        standing_findings,
        carried_findings,
        ..
    } = plan
    else {
        panic!("distinct old and new blobs fit the budget: {plan:?}");
    };
    assert_eq!(standing_findings, []);
    assert_eq!(
        carried_findings
            .iter()
            .map(Finding::line)
            .collect::<Vec<_>>(),
        [Some(100), Some(200), Some(300)]
    );
}

fn assert_budget_plan(
    repo: &Path,
    since: &str,
    events: &[EventEnvelope],
    trigger: WholeReadTrigger,
    worktree_dirty: bool,
) {
    assert_eq!(
        plan_for_request(repo, false, events, "review", &delta_policy()),
        GateReadPlan::Full {
            trigger,
            since_head: Some(since.into()),
            current_head: Some(git(repo, &["rev-parse", "HEAD"])),
            worktree_dirty,
        }
    );
}
