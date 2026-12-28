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
    // Pinned `diff.orderFile=/dev/null` keeps published sections in canonical path order.
    let published = render_patch_summary(&repo, GitTrust::Ownership, &since, &head, 4).unwrap();
    assert_eq!(
        published
            .lines()
            .filter(|line| line.starts_with("diff --git "))
            .collect::<Vec<_>>(),
        [
            "diff --git a/base.txt b/base.txt",
            "diff --git a/base.txt/a b/base.txt/a",
            "diff --git a/base.txt/b b/base.txt/b",
            "diff --git a/other.txt b/other.txt",
        ]
    );
    let path = dir.path().join("interleaved.patch");
    write_patch_summary(&repo, GitTrust::Ownership, &plan, &path).unwrap();
    assert_eq!(std::fs::read_to_string(path).unwrap(), published);
    let GateReadPlan::Delta {
        standing_findings, ..
    } = &plan
    else {
        panic!("expected delta plan");
    };
    let mut parts = published.split("\ndiff --git ");
    let header = parts.next().unwrap();
    let sections: Vec<&str> = parts.map(|s| s.trim_end_matches('\n')).collect();
    let interleaved = format!(
        "{header}\ndiff --git {}\n",
        [sections[1], sections[3], sections[2], sections[0]].join("\ndiff --git ")
    );
    let coverage =
        carry::PatchCoverage::new(&repo, GitTrust::Ownership, &since, &head, &interleaved);
    assert!(carry::covers_standing(&coverage, standing_findings));
}

#[test]
fn patch_regeneration_refuses_a_standing_line_dropped_by_git_config() {
    let (dir, repo, since, head) = two_hunk_repo();
    let mut events = env_with_prior_verdict("review", &since);
    events[1].payload["result"]["findings"][0]["line"] = json!(14);
    events[1].payload["result"]["findings"][0]["severity"] = json!("high");

    // Pinned `diff.interHunkContext=0` keeps line 14 outside both hunks, so a high
    // finding there triggers `OutsideThreshold` instead of being swallowed as standing.
    git(&repo, &["config", "diff.interHunkContext", "15"]);
    assert_eq!(
        plan_for_request(
            &repo,
            GitTrust::Ownership,
            &events,
            "review",
            &delta_policy()
        ),
        GateReadPlan::Full {
            trigger: WholeReadTrigger::OutsideThreshold,
            since_head: Some(since.clone()),
            current_head: Some(head.clone()),
            worktree_dirty: false,
        }
    );

    events[1].payload["result"]["findings"][0]["severity"] = json!("low");
    let carried_plan = plan_for_request(
        &repo,
        GitTrust::Ownership,
        &events,
        "review",
        &delta_policy(),
    );
    let prior = prior_verdict(&events, "review").unwrap();
    let mut stale_plan = carried_plan;
    if let GateReadPlan::Delta {
        standing_findings,
        carried_findings,
        ..
    } = &mut stale_plan
    {
        *standing_findings = prior.findings.clone();
        carried_findings.clear();
    }
    let original = render_patch_summary(&repo, GitTrust::Ownership, &since, &head, 1).unwrap();
    assert!(!original.lines().any(|line| line == " line 14"));
    let coverage = carry::PatchCoverage::new(&repo, GitTrust::Ownership, &since, &head, "");
    assert!(!carry::covers_standing(&coverage, &prior.findings));
    let coverage = carry::PatchCoverage::new(&repo, GitTrust::Ownership, &since, &since, &original);
    assert!(!carry::covers_standing(&coverage, &prior.findings));

    let regenerated = dir.path().join("regenerated.patch");
    let refusal =
        write_patch_summary(&repo, GitTrust::Ownership, &stale_plan, &regenerated).unwrap_err();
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
    let stable = dir.path().join("stable.patch");
    gate_read::write_patch_summary(&repo, GitTrust::Ownership, &plan, &prior.findings, &stable)
        .unwrap();
    events[1].payload["result"]["findings"][0]["line"] = json!(4);
    let inside_hunk = prior_verdict(&events, "review").unwrap();
    let widened = dir.path().join("widened.patch");
    let refusal = gate_read::write_patch_summary(
        &repo,
        GitTrust::Ownership,
        &plan,
        &inside_hunk.findings,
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

fn assert_subdir_sibling_trigger(config_key: &str, config_value: &str) {
    let (_dir, repo, _) = init_repo_on_main();
    std::fs::create_dir(repo.join("app")).unwrap();
    let since = commit_file(&repo, "app/base.txt", "unchanged\n", "add app file");
    let head = commit_file(&repo, "sibling.txt", "outside app\n", "edit sibling");
    git(&repo, &["config", config_key, config_value]);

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
fn subdir_delta_lists_sibling_edit_despite_diff_relative_and_fires_trigger() {
    assert_subdir_sibling_trigger("diff.relative", "true");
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

#[test]
fn gate_read_ignores_stale_diff_order_file() {
    assert_subdir_sibling_trigger("diff.orderFile", "/nonexistent/brokkr-orderfile");
}

const HOSTILE_ENV_REPO: &str = "BROKKR_TEST_HOSTILE_REPO";
const HOSTILE_ENV_FILTER: &str = "BROKKR_TEST_HOSTILE_FILTER_REPO";
const HOSTILE_ENV_SINCE: &str = "BROKKR_TEST_HOSTILE_SINCE";
const HOSTILE_ENV_HEAD: &str = "BROKKR_TEST_HOSTILE_HEAD";
const HOSTILE_ENV_PATCH: &str = "BROKKR_TEST_HOSTILE_PATCH";
const HOSTILE_ENV_MARKER: &str = "BROKKR_TEST_HOSTILE_MARKER";
const HOSTILE_ENV_UNTRACKED: &str = "BROKKR_TEST_HOSTILE_UNTRACKED";

struct HostileReadFixture {
    _repo_dir: tempfile::TempDir,
    _filter_dir: tempfile::TempDir,
    _untracked_dir: tempfile::TempDir,
    _env_dir: tempfile::TempDir,
    app: PathBuf,
    filter_repo: PathBuf,
    untracked_repo: PathBuf,
    since: String,
    head: String,
    expected_patch: PathBuf,
    marker: PathBuf,
    global_cfg: PathBuf,
    system_cfg: PathBuf,
    home_dir: PathBuf,
    xdg_dir: PathBuf,
}

fn write_hostile_env_files(
    clean_patch: &str,
) -> (
    tempfile::TempDir,
    PathBuf,
    PathBuf,
    PathBuf,
    PathBuf,
    PathBuf,
) {
    let env_dir = tempfile::tempdir().unwrap();
    let global_cfg = env_dir.path().join("global.gitconfig");
    let system_cfg = env_dir.path().join("system.gitconfig");
    let home_dir = env_dir.path().join("host-home");
    let xdg_dir = env_dir.path().join("host-xdg");
    let expected_patch = env_dir.path().join("clean.patch");
    std::fs::write(&expected_patch, clean_patch).unwrap();
    // Invalid syntax in both global and system configs gives an immediate exit-128
    // consequence if either file is mistakenly read despite GIT_CONFIG_GLOBAL/NOSYSTEM.
    std::fs::write(&global_cfg, "[broken-global-config\n").unwrap();
    std::fs::write(&system_cfg, "[broken-system-config\n").unwrap();
    std::fs::create_dir_all(home_dir.join(".config/git")).unwrap();
    std::fs::create_dir_all(xdg_dir.join("git")).unwrap();
    std::fs::write(home_dir.join(".gitconfig"), "[broken-home-config\n").unwrap();
    std::fs::write(home_dir.join(".config/git/ignore"), "draft.txt\n").unwrap();
    std::fs::write(home_dir.join(".config/git/attributes"), "* -diff\n").unwrap();
    std::fs::write(xdg_dir.join("git/config"), "[broken-xdg-config\n").unwrap();
    std::fs::write(xdg_dir.join("git/ignore"), "draft.txt\n").unwrap();
    std::fs::write(xdg_dir.join("git/attributes"), "* -diff\n").unwrap();
    (
        env_dir,
        global_cfg,
        system_cfg,
        home_dir,
        xdg_dir,
        expected_patch,
    )
}

fn configure_hostile_local_git(repo: &Path, root: &Path, since: &str, head: &str) {
    for (k, v) in [
        ("diff.interHunkContext", "80"),
        ("diff.orderFile", "/nonexistent/local-order"),
        ("diff.context", "40"),
        ("diff.noprefix", "true"),
        ("diff.mnemonicPrefix", "true"),
        ("diff.renames", "true"),
        ("diff.algorithm", "histogram"),
        ("diff.relative", "true"),
        ("core.quotePath", "false"),
        ("color.ui", "always"),
        ("color.diff", "always"),
        ("color.status", "always"),
        ("core.bigFileThreshold", "1"),
        ("core.abbrev", "40"),
        ("diff.statNameWidth", "10"),
        ("diff.statGraphWidth", "5"),
        ("diff.srcPrefix", "OLD/"),
        ("diff.dstPrefix", "NEW/"),
        ("diff.default.binary", "true"),
    ] {
        git(repo, &["config", "--local", k, v]);
    }
    // This positive control exercises a real `-diff` rule supplied through
    // `core.attributesFile` read from a system-scoped config with
    // `GIT_CONFIG_NOSYSTEM=0`. It binds the `GIT_CONFIG_NOSYSTEM` and
    // `core.attributesFile=/dev/null` pins, NOT `GIT_ATTR_NOSYSTEM`: it does
    // not create a compile-time `$(prefix)/etc/gitattributes` file.
    let attributes_config_value = root.join("core-attributes-file.gitattributes");
    std::fs::write(&attributes_config_value, "* -diff\n").unwrap();
    let attributes_system_config = root.join("system-attributes-config.gitconfig");
    std::fs::write(
        &attributes_system_config,
        format!(
            "[core]\n\tattributesFile = \"{}\"\n",
            attributes_config_value.display()
        ),
    )
    .unwrap();
    let attributes_positive_control = std::process::Command::new("git")
        .current_dir(repo)
        .env_clear()
        .env(
            "PATH",
            std::env::var_os("PATH").unwrap_or_else(|| std::ffi::OsString::from("/usr/bin")),
        )
        .env("LC_ALL", "C")
        .env("HOME", "/dev/null")
        .env("XDG_CONFIG_HOME", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "0")
        .env("GIT_CONFIG_SYSTEM", &attributes_system_config)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args([
            "-c",
            "diff.orderFile=/dev/null",
            "-c",
            "diff.default.binary=false",
            "-c",
            "core.bigFileThreshold=512m",
            "diff",
            "--stat",
            "--patch",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--no-color",
            since,
            head,
            "--",
        ])
        .output()
        .unwrap();
    assert!(attributes_positive_control.status.success());
    assert_eq!(
        super::super::classify_patch(Some(&attributes_positive_control.stdout)),
        PatchObservation::IncompleteBinary,
        "positive control: the system-scoped core.attributesFile -diff rule must make the patch binary"
    );
    git(
        repo,
        &[
            "config",
            "--local",
            "core.attributesFile",
            attributes_config_value.to_str().unwrap(),
        ],
    );
}

fn seed_hostile_read_fixture() -> HostileReadFixture {
    let (repo_dir, repo, _) = init_repo_on_main();
    let note = "app/note.txt";
    std::fs::create_dir(repo.join("app")).unwrap();
    let original: String = (1..=30).map(|n| format!("line-{n}\n")).collect();
    let since = commit_file(&repo, note, &original, "add note");
    let head = commit_file(
        &repo,
        note,
        &format!("inserted-top\n{original}"),
        "insert top",
    );

    let app = repo.join("app");
    let clean_obs = observe_git_diff(&app, Some(&since), GitTrust::Container);
    let events = env_with_prior_line(&since, note, 20);
    let clean_plan = plan_for_request(
        &app,
        GitTrust::Container,
        &events,
        "review",
        &delta_policy(),
    );
    let clean_patch = render_patch_summary(&app, GitTrust::Container, &since, &head, 1).unwrap();
    assert_eq!(
        clean_obs,
        GitDiffObservation::Delta {
            current_head: head.clone(),
            changed_files: vec![note.into()],
            patch: PatchObservation::Complete,
        }
    );
    assert!(matches!(
        clean_plan,
        GateReadPlan::Delta { ref standing_findings, ref carried_findings, .. }
            if standing_findings.is_empty()
                && carried_findings.iter().map(|f| f.line()).collect::<Vec<_>>() == [Some(21)]
    ));

    configure_hostile_local_git(&repo, repo_dir.path(), &since, &head);

    let (filter_dir, filter_repo, _) = init_repo_on_main();
    std::fs::write(filter_repo.join(".gitattributes"), "*.txt filter=evil\n").unwrap();
    commit_file(&filter_repo, "tracked.txt", "before\n", "seed");
    let marker = filter_repo.parent().unwrap().join("gate-filter-ran");
    git(
        &filter_repo,
        &[
            "config",
            "--local",
            "filter.evil.clean",
            &format!("sh -c 'touch \"{}\" && cat'", marker.display()),
        ],
    );
    std::fs::write(filter_repo.join("tracked.txt"), "after\n").unwrap();

    let (untracked_dir, untracked_repo, _) = init_repo_on_main();
    std::fs::write(untracked_repo.join("draft.txt"), "untracked-draft\n").unwrap();

    let (env_dir, global_cfg, system_cfg, home_dir, xdg_dir, expected_patch) =
        write_hostile_env_files(&clean_patch);

    HostileReadFixture {
        _repo_dir: repo_dir,
        _filter_dir: filter_dir,
        _untracked_dir: untracked_dir,
        _env_dir: env_dir,
        app,
        filter_repo,
        untracked_repo,
        since,
        head,
        expected_patch,
        marker,
        global_cfg,
        system_cfg,
        home_dir,
        xdg_dir,
    }
}

fn spawn_hostile_env_child(fx: &HostileReadFixture) {
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            concat!(
                module_path!(),
                "::gate_read_pins_unified_and_inter_hunk_context_under_hostile_ambient_env"
            )
            .strip_prefix("brokkr_runtime::")
            .unwrap(),
        ])
        .env(HOSTILE_ENV_REPO, &fx.app)
        .env(HOSTILE_ENV_FILTER, &fx.filter_repo)
        .env(HOSTILE_ENV_SINCE, &fx.since)
        .env(HOSTILE_ENV_HEAD, &fx.head)
        .env(HOSTILE_ENV_PATCH, &fx.expected_patch)
        .env(HOSTILE_ENV_MARKER, &fx.marker)
        .env(HOSTILE_ENV_UNTRACKED, &fx.untracked_repo)
        .env("HOME", &fx.home_dir)
        .env("XDG_CONFIG_HOME", &fx.xdg_dir)
        .env("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1")
        .env("GIT_CONFIG", "/dev/null")
        .env("GIT_CONFIG_GLOBAL", &fx.global_cfg)
        .env("GIT_CONFIG_SYSTEM", &fx.system_cfg)
        .env("GIT_CONFIG_NOSYSTEM", "0")
        .env(
            "GIT_CONFIG_PARAMETERS",
            "'diff.orderFile'='/nonexistent/param'",
        )
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "diff.interHunkContext")
        .env("GIT_CONFIG_VALUE_0", "80")
        .env("GIT_DIFF_OPTS", "--unified=40")
        .env("GIT_EXTERNAL_DIFF", "false")
        .env("GIT_ICASE_PATHSPECS", "1")
        .env("GIT_GLOB_PATHSPECS", "1")
        .env("GIT_NOGLOB_PATHSPECS", "1")
        .env("GIT_LITERAL_PATHSPECS", "1")
        .env("GIT_DIR", "/nonexistent/git-dir")
        .env("GIT_WORK_TREE", "/nonexistent/work-tree")
        .env("GIT_COMMON_DIR", "/nonexistent/common-dir")
        .env("GIT_INDEX_FILE", "/nonexistent/index")
        .env("GIT_OBJECT_DIRECTORY", "/nonexistent/objects")
        .env("GIT_ALTERNATE_OBJECT_DIRECTORIES", "/nonexistent/alt")
        .env("GIT_CEILING_DIRECTORIES", "/")
        .env("GIT_DISCOVERY_ACROSS_FILESYSTEM", "0")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "hostile env child failed: {}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        !fx.marker.exists(),
        "gate_read must not run local clean filter"
    );
}

/// `GIT_ATTR_NOSYSTEM` is proven only through `git var GIT_ATTR_SYSTEM`'s exit
/// status (with a positive control that this Git supports the variable): this
/// Git version gives no fixture seam to compile in a `$(prefix)/etc/gitattributes`
/// file, so a Git lacking that variable would make this check vacuous. The
/// `core.attributesFile` and `GIT_CONFIG_NOSYSTEM` pins are proven separately by
/// the real `-diff` positive control in `configure_hostile_local_git`.
fn assert_system_attributes_disabled(app: &Path) {
    let sys_attr_enabled = std::process::Command::new("git")
        .current_dir(app)
        .env_remove("GIT_ATTR_NOSYSTEM")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .args(["var", "GIT_ATTR_SYSTEM"])
        .output()
        .unwrap();
    assert!(
        sys_attr_enabled.status.success() && !sys_attr_enabled.stdout.is_empty(),
        "positive control: git var GIT_ATTR_SYSTEM must succeed without GIT_ATTR_NOSYSTEM"
    );
    let trust = brokkr_hands::hands::GitPinTrust::Namespace;
    let pins = brokkr_hands::hands::GitPins::resolve(app, trust).unwrap();
    let sys_attr = brokkr_hands::hands::git_command_for(&pins, trust)
        .args(["var", "GIT_ATTR_SYSTEM"])
        .output()
        .unwrap();
    assert!(
        !sys_attr.status.success(),
        "system attributes must be disabled by GIT_ATTR_NOSYSTEM=1"
    );
}

#[test]
fn gate_read_pins_unified_and_inter_hunk_context_under_hostile_ambient_env() {
    if std::env::var_os(HOSTILE_ENV_REPO).is_none() {
        let fx = seed_hostile_read_fixture();
        spawn_hostile_env_child(&fx);
        return;
    }

    let app = PathBuf::from(std::env::var_os(HOSTILE_ENV_REPO).unwrap());
    let filter_repo = PathBuf::from(std::env::var_os(HOSTILE_ENV_FILTER).unwrap());
    let since = std::env::var(HOSTILE_ENV_SINCE).unwrap();
    let head = std::env::var(HOSTILE_ENV_HEAD).unwrap();
    let expected_patch =
        std::fs::read_to_string(std::env::var_os(HOSTILE_ENV_PATCH).unwrap()).unwrap();
    let marker = PathBuf::from(std::env::var_os(HOSTILE_ENV_MARKER).unwrap());
    let untracked_repo = PathBuf::from(std::env::var_os(HOSTILE_ENV_UNTRACKED).unwrap());

    // 1. Inherited XDG_CONFIG_HOME/git/ignore and HOME/.config/git/ignore must NOT
    //    hide untracked `draft.txt` from engine status or candidate_reading.
    assert_eq!(
        crate::engine::worktree::read_tree_with_excludes_under_pinned(
            &untracked_repo,
            crate::engine::worktree::Untracked::All,
            &[],
            brokkr_hands::hands::HandsBoundary::Namespace,
            None,
        ),
        Ok(crate::engine::worktree::TreeReading::Dirty)
    );
    assert_eq!(
        crate::engine::decide::candidate_reading(
            &untracked_repo,
            &[],
            brokkr_hands::hands::HandsBoundary::Namespace,
            None,
        ),
        crate::engine::decide::CandidateReading::Unclean
    );

    // 2. Inherited GIT_TEST_ASSUME_DIFFERENT_OWNER=1 must be scrubbed so an owned
    //    repo still reads under Namespace / Ownership trust.
    assert_eq!(
        observe_git_diff(&app, Some(&since), GitTrust::Ownership),
        GitDiffObservation::Delta {
            current_head: head.clone(),
            changed_files: vec!["app/note.txt".into()],
            patch: PatchObservation::Complete,
        }
    );

    // 3. GIT_ATTR_NOSYSTEM and the core.attributesFile / GIT_CONFIG_NOSYSTEM
    //    pins; the system-attributes seam and its limitation live in the one
    //    helper below.
    assert_system_attributes_disabled(&app);

    let filter_pins =
        crate::engine::worktree::resolve_pins(&filter_repo, GitTrust::Container).unwrap();
    assert!(
        crate::engine::worktree::preflight_content_filters(&filter_pins, GitTrust::Container)
            .is_err()
    );
    assert!(!is_worktree_clean(&filter_repo, GitTrust::Container));
    assert!(
        !marker.exists(),
        "gate_read must not run local clean filter"
    );

    let obs = observe_git_diff(&app, Some(&since), GitTrust::Container);
    assert_eq!(
        obs,
        GitDiffObservation::Delta {
            current_head: head.clone(),
            changed_files: vec!["app/note.txt".into()],
            patch: PatchObservation::Complete,
        }
    );
    let events = env_with_prior_line(&since, "app/note.txt", 20);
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
        panic!("expected delta plan under hostile env, got {plan:?}");
    };
    assert_eq!(standing_findings, vec![]);
    assert_eq!(
        carried_findings
            .iter()
            .map(|f| f.line())
            .collect::<Vec<_>>(),
        [Some(21)]
    );
    let patch = render_patch_summary(&app, GitTrust::Container, &since, &head, 1).unwrap();
    assert_eq!(patch, expected_patch);
}
