use super::*;
use crate::engine::gate_read;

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
    let plan = plan_for_request(
        &repo,
        GitTrust::Ownership,
        &events,
        "review",
        &delta_policy(),
    );
    assert!(matches!(
        &plan,
        GateReadPlan::Delta { changed_files_total: 4, standing_findings, .. }
        if standing_findings.len() == 1 && standing_findings[0].line() == Some(1)
    ));
    let published = render_patch_summary(&repo, GitTrust::Ownership, &since, &head, 4).unwrap();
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
    write_patch_summary(&repo, GitTrust::Ownership, &plan, &path).unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), published);
}

#[test]
fn patch_regeneration_refuses_a_standing_line_dropped_by_git_config() {
    let (dir, repo, since, head) = two_hunk_repo();
    let mut events = env_with_prior_verdict("review", &since);
    events[1].payload["result"]["findings"][0]["line"] = json!(14);
    events[1].payload["result"]["findings"][0]["severity"] = json!("high");

    git(&repo, &["config", "diff.interHunkContext", "15"]);
    let plan = plan_for_request(
        &repo,
        GitTrust::Ownership,
        &events,
        "review",
        &delta_policy(),
    );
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
    write_patch_summary(&repo, GitTrust::Ownership, &plan, &initial).unwrap();
    let original = std::fs::read_to_string(initial).unwrap();
    assert!(original.lines().any(|line| line == " line 14"));
    let coverage = carry::PatchCoverage::new(&repo, GitTrust::Ownership, &since, &head, "");
    assert!(!carry::covers_standing(&coverage, standing_findings));
    let coverage = carry::PatchCoverage::new(&repo, GitTrust::Ownership, &since, &since, &original);
    assert!(!carry::covers_standing(&coverage, standing_findings));

    git(&repo, &["config", "diff.interHunkContext", "0"]);
    let regenerated = dir.path().join("regenerated.patch");
    let refusal = write_patch_summary(&repo, GitTrust::Ownership, &plan, &regenerated).unwrap_err();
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
    let plan = plan_for_request(
        &repo,
        GitTrust::Ownership,
        &events,
        "review",
        &delta_policy(),
    );
    assert!(
        matches!(&plan, GateReadPlan::Delta { standing_findings, carried_findings, .. }
        if standing_findings.is_empty() && carried_findings.len() == 1
        && carried_findings[0].line() == Some(15))
    );
    let prior = prior_verdict(&events, "review").unwrap();
    let original = dir.path().join("initial.patch");
    gate_read::write_patch_summary(
        &repo,
        GitTrust::Ownership,
        &plan,
        &prior.findings,
        &original,
    )
    .unwrap();
    assert!(!std::fs::read_to_string(original)
        .unwrap()
        .lines()
        .any(|line| line == " line 14"));

    events[1].payload["result"]["findings"][0]["line"] = json!(13);
    let shifted = prior_verdict(&events, "review").unwrap();
    let wrong_line = dir.path().join("wrong-line.patch");
    assert!(matches!(
        gate_read::write_patch_summary(
            &repo,
            GitTrust::Ownership,
            &plan,
            &shifted.findings,
            &wrong_line
        ),
        Err(GateReadPatchError::IncompleteDelta {
            reason: "generated diff no longer preserves a carried finding",
            ..
        })
    ));
    assert!(!wrong_line.exists());

    git(&repo, &["config", "diff.interHunkContext", "15"]);
    let widened = dir.path().join("widened.patch");
    let refusal = gate_read::write_patch_summary(
        &repo,
        GitTrust::Ownership,
        &plan,
        &prior.findings,
        &widened,
    )
    .unwrap_err();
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
        gate_read::plan_for_request(
            &repo,
            GitTrust::Ownership,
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
        plan_for_request(&repo, GitTrust::Ownership, &events, "work", &delta_policy()),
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
    let plan = || {
        plan_for_request(
            &repo,
            GitTrust::Ownership,
            &events,
            "review",
            &delta_policy(),
        )
    };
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
        plan_for_request(&repo, GitTrust::Ownership, &events, "review", &policy),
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
        observe_git_diff(&repo, Some(&since), GitTrust::Ownership),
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
    let mut objects = objects::ObjectReader::new(&repo, GitTrust::Ownership);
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
    let plan = plan_for_request(
        &repo,
        GitTrust::Ownership,
        &events,
        "review",
        &delta_policy(),
    );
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
        plan_for_request(repo, GitTrust::Ownership, events, "review", &delta_policy()),
        GateReadPlan::Full {
            trigger,
            since_head: Some(since.into()),
            current_head: Some(git(repo, &["rev-parse", "HEAD"])),
            worktree_dirty,
        }
    );
}

#[test]
fn subdir_delta_partitions_covered_and_uncovered_findings_with_top_relative_pathspec() {
    let (dir, repo, _) = init_repo_on_main();
    let sub = repo.join("packages/app");
    std::fs::create_dir_all(&sub).unwrap();
    let original: String = (1..=20).map(|n| format!("line-{n}\n")).collect();
    let since = commit_file(
        &repo,
        "packages/app/note.txt",
        &original,
        "add 20-line note",
    );
    let updated = format!("inserted-top\n{original}");
    commit_file(
        &repo,
        "packages/app/note.txt",
        &updated,
        "insert line at top",
    );

    let mut events = env_with_prior_verdict("review", &since);
    let site = events[1].payload["result"]["findings"][0]["site"].clone();
    events[1].payload["result"]["findings"] = json!([
        {
            "site": site,
            "id": "covered-low",
            "file": "packages/app/note.txt",
            "line": 1,
            "summary": "covered by top insert",
            "severity": "low",
            "security": false
        },
        {
            "site": site,
            "id": "uncovered-low",
            "file": "packages/app/note.txt",
            "line": 20,
            "summary": "outside top hunk",
            "severity": "low",
            "security": false
        }
    ]);

    let plan = plan_for_request(
        &sub,
        GitTrust::Container,
        &events,
        "review",
        &delta_policy(),
    );
    let GateReadPlan::Delta {
        standing_findings,
        carried_findings,
        ..
    } = &plan
    else {
        panic!("expected Delta plan from subdirectory, got {plan:?}");
    };
    let standing_ids: Vec<String> = standing_findings
        .iter()
        .map(|f| f.key().id().to_string())
        .collect();
    let carried: Vec<(String, Option<u64>)> = carried_findings
        .iter()
        .map(|f| (f.key().id().to_string(), f.line()))
        .collect();
    assert_eq!(standing_ids, vec!["covered-low"]);
    assert_eq!(carried, vec![("uncovered-low".to_string(), Some(21))]);
    let prior: Vec<Finding> =
        serde_json::from_value(events[1].payload["result"]["findings"].clone()).unwrap();
    let patch_path = dir.path().join("subdir.patch");
    super::super::write_patch_summary(&sub, GitTrust::Container, &plan, &prior, &patch_path)
        .unwrap();
    let patch = std::fs::read_to_string(&patch_path).unwrap();
    let head = git(&repo, &["rev-parse", "HEAD"]);
    let coverage = carry::PatchCoverage::new(&sub, GitTrust::Container, &since, &head, &patch);
    assert!(carry::covers_standing(&coverage, standing_findings));
    assert!(carry::preserves_carried(
        &coverage,
        carried_findings,
        &prior
    ));
}

#[test]
fn subdir_delta_lists_sibling_edit_despite_diff_relative_and_fires_trigger() {
    let (_dir, repo, _) = init_repo_on_main();
    std::fs::create_dir(repo.join("app")).unwrap();
    let since = commit_file(&repo, "app/base.txt", "unchanged\n", "add app file");
    let head = commit_file(&repo, "sibling.txt", "outside app\n", "edit sibling");
    git(&repo, &["config", "diff.relative", "true"]);

    let app = repo.join("app");
    assert_eq!(
        observe_git_diff(&app, Some(&since), GitTrust::Container),
        GitDiffObservation::Delta {
            current_head: head.clone(),
            changed_files: vec!["sibling.txt".into()],
            patch: PatchObservation::Complete,
        }
    );

    let events = env_with_prior_line(&since, "app/base.txt", 1);
    let mut policy = delta_policy();
    policy.delta_touches = vec![DeltaGlob::parse("sibling.txt").unwrap()];
    assert_eq!(
        plan_for_request(&app, GitTrust::Container, &events, "review", &policy),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::DeltaTouches,
            since_head: Some(since),
            current_head: Some(head),
            worktree_dirty: false,
        }
    );
}

#[test]
fn delta_carry_keeps_case_distinct_paths_under_icase_pathspecs() {
    if std::env::var("GIT_ICASE_PATHSPECS").as_deref() != Ok("1") {
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                concat!(
                    module_path!(),
                    "::delta_carry_keeps_case_distinct_paths_under_icase_pathspecs"
                )
                .strip_prefix("brokkr_runtime::")
                .unwrap(),
            ])
            .env("GIT_ICASE_PATHSPECS", "1")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert_eq!(out.status.code(), Some(0), "{stdout}");
        assert!(stdout.contains("1 passed"), "{stdout}");
        return;
    }
    let (_dir, repo, _) = init_repo_on_main();
    let note = "app/note.txt";
    let other = "app/Note.txt";
    std::fs::create_dir(repo.join("app")).unwrap();
    let original: String = (1..=20).map(|n| format!("line-{n}\n")).collect();
    commit_file(&repo, note, &original, "add note");
    if repo.join(other).exists() {
        // This fixture needs a filesystem which can check out both names.
        return;
    }
    std::fs::write(repo.join(other), &original).unwrap();
    git(&repo, &["add", "--all"]);
    git(&repo, &["commit", "-q", "-m", "add distinct note"]);
    let since = git(&repo, &["rev-parse", "HEAD"]);
    std::fs::write(repo.join(note), format!("inserted-top\n{original}")).unwrap();
    git(&repo, &["commit", "-qa", "-m", "insert at top"]);
    let edited = original.replace("line-20\n", "changed last line\n");
    std::fs::write(repo.join(other), edited).unwrap();
    git(&repo, &["commit", "-qa", "-m", "edit other note"]);

    let events = env_with_prior_line(&since, note, 20);
    let app = repo.join("app");
    let plan = plan_for_request(
        &app,
        GitTrust::Container,
        &events,
        "review",
        &delta_policy(),
    );
    let GateReadPlan::Delta {
        standing_findings,
        carried_findings,
        ..
    } = plan
    else {
        panic!("expected delta, got {plan:?}");
    };
    assert_eq!(standing_findings, vec![]);
    assert_eq!(
        carried_findings
            .iter()
            .map(|finding| finding.line())
            .collect::<Vec<_>>(),
        [Some(21)]
    );
}

fn env_with_prior_line(since: &str, path: &str, line: u64) -> Vec<EventEnvelope> {
    let mut events = env_with_prior_verdict("review", since);
    let prior = &mut events[1].payload["result"]["findings"][0];
    prior["file"] = json!(path);
    prior["line"] = json!(line);
    events
}
