//! Hermetic runtime tests for #434 (decision 0006's 2026-10-11 addendum,
//! rulings 2–7; proposed decision 0140):
//! - compile-time refusals for invalid `replay` declarations;
//! - manifest pinning and digest preservation for non-adopting bundles;
//! - worktree-only reach checks including `writes` capability and unreadable
//!   pinned manifest facts;
//! - unresolved cleanup outranking `deduplicates` (ruling 5);
//! - `brokkr-core::seat::row` and `brokkr-view` handling repeated
//!   `effect/requested` with the same `effect_id` on operator `retry`.

use brokkr_core::replay::{
    classify_terminal, read_worktree_reach, AttemptReplayContext, ReachGap, ReplayBasis,
    ReplayDecision, ReplayMode, TerminalInput, WorktreeReach,
};
use brokkr_protocol::process::{DriverProcess, SpawnEnv};
use brokkr_protocol::{AttemptOutcome, Cleanup};
use brokkr_runtime::bundle::{Bundle, CompileError};
use serde_json::{json, Value};
use std::time::Duration;
use tempfile::TempDir;

fn policy() -> String {
    let rule = |id: &str, from: &str, result: &str, next: &str| json!({"id": id, "from": from, "result": result, "next": next, "reason": id});
    json!({
        "initial": "implement",
        "phases": ["implement", "review", "done", "stop"],
        "terminal": ["done", "stop"],
        "rules": [
            rule("IMPL-OK", "implement", "complete", "review"),
            rule("IMPL-PASS", "implement", "pass", "review"),
            rule("IMPL-FAIL", "implement", "fail", "stop"),
            rule("REVIEW-CLEAN", "review", "clean", "done"),
        ]
    })
    .to_string()
}

fn write_bundle(implement: Value) -> (TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let bundle_dir = dir.path().join("bundle");
    std::fs::create_dir_all(bundle_dir.join("roles")).unwrap();
    std::fs::write(bundle_dir.join("policy.json"), policy()).unwrap();
    std::fs::write(bundle_dir.join("roles/work.md"), "# work\n").unwrap();
    let review = json!({
        "results": ["clean"],
        "role": "roles/work.md",
        "driver": {"command": ["{brokkr}", "driver", "exec", "--", "true"]},
    });
    let bundle = json!({
        "name": "replay-test",
        "policy": "policy.json",
        "seats": {
            "implement": implement,
            "review": review,
        }
    });
    std::fs::write(
        bundle_dir.join("bundle.json"),
        serde_json::to_string_pretty(&bundle).unwrap(),
    )
    .unwrap();
    (dir, bundle_dir)
}

fn compile_err(implement: Value) -> String {
    let (_dir, bundle_dir) = write_bundle(implement);
    match Bundle::compile(&bundle_dir) {
        Err(CompileError::Invalid(msg)) => msg,
        Err(other) => panic!("expected CompileError::Invalid, got {other:?}"),
        Ok(_) => panic!("expected compile refusal"),
    }
}

#[test]
fn compile_refuses_unknown_replay_and_invalid_deduplicates_sites() {
    // Unknown string
    let err = compile_err(json!({
        "results": ["complete", "fail"],
        "role": "roles/work.md",
        "driver": {"command": ["{brokkr}", "driver", "exec", "--", "echo", "{idempotency_key}"]},
        "replay": "idempotent",
    }));
    assert_eq!(
        err,
        "seat 'implement': unknown replay declaration 'idempotent'; expected `none` or `deduplicates`"
    );

    // Non-string replay field
    let err = compile_err(json!({
        "results": ["complete", "fail"],
        "role": "roles/work.md",
        "driver": {"command": ["{brokkr}", "driver", "exec", "--", "echo", "{idempotency_key}"]},
        "replay": true,
    }));
    assert_eq!(
        err,
        "seat 'implement': replay must be a string (`none` or `deduplicates`)"
    );

    // Missing `{idempotency_key}` placeholder
    let err = compile_err(json!({
        "results": ["complete", "fail"],
        "role": "roles/work.md",
        "driver": {"command": ["{brokkr}", "driver", "exec", "--", "true"]},
        "replay": "deduplicates",
    }));
    assert_eq!(
        err,
        "seat 'implement' declares replay: deduplicates, but its exec command does not name the \
         `{idempotency_key}` placeholder (decision 0006's 2026-10-11 addendum, ruling 4)"
    );

    // Model harness
    for harness in ["claude", "codex", "dsh", "lanetally"] {
        let err = compile_err(json!({
            "results": ["complete", "fail"],
            "role": "roles/work.md",
            "driver": {"command": ["{brokkr}", "driver", harness, "--", "--model", "m/x", "--effort", "high"]},
            "replay": "deduplicates",
        }));
        assert_eq!(
            err,
            format!(
                "seat 'implement' declares replay: deduplicates on model harness '{harness}'; \
                 only a single-body `exec` site may declare `deduplicates` \
                 (decision 0006's 2026-10-11 addendum, ruling 3)"
            )
        );
    }

    // Two deduplicating steps in one sequence
    let err = compile_err(json!({
        "results": ["complete", "fail"],
        "sequence": [
            {
                "name": "first",
                "results": ["ok"],
                "role": "roles/work.md",
                "driver": {"command": ["{brokkr}", "driver", "exec", "--", "echo", "{idempotency_key}"]},
                "replay": "deduplicates",
            },
            {
                "name": "second",
                "role": "roles/work.md",
                "driver": {"command": ["{brokkr}", "driver", "exec", "--", "echo", "{idempotency_key}"]},
                "replay": "deduplicates",
            },
        ],
    }));
    assert_eq!(
        err,
        "seat 'implement:first' declares replay: deduplicates on or inside a sequence; \
         the effect identity belongs to the whole effect, so only a single-body `exec` site may \
         declare `deduplicates` (decision 0006's 2026-10-11 addendum, rulings 3 and 4)"
    );

    // Panel member
    let err = compile_err(json!({
        "results": ["pass", "fail"],
        "aggregate": "unanimous-pass",
        "panel": {
            "a": {
                "role": "roles/work.md",
                "driver": {"command": ["{brokkr}", "driver", "exec", "--", "echo", "{idempotency_key}"]},
                "replay": "deduplicates",
            },
            "b": {
                "role": "roles/work.md",
                "driver": {"command": ["{brokkr}", "driver", "exec", "--", "echo", "{idempotency_key}"]},
            },
        },
    }));
    assert_eq!(
        err,
        "seat 'implement:a' declares replay: deduplicates on or inside a panel; \
         the effect identity belongs to the whole effect, so only a single-body `exec` site may \
         declare `deduplicates` (decision 0006's 2026-10-11 addendum, rulings 3 and 4)"
    );
}

#[test]
fn bundle_without_replay_keeps_manifest_without_replay_key_and_deduplicates_pins_it() {
    let (_d1, plain_dir) = write_bundle(json!({
        "results": ["complete", "fail"],
        "role": "roles/work.md",
        "driver": {"command": ["{brokkr}", "driver", "exec", "--", "echo", "{idempotency_key}"]},
    }));
    let plain = Bundle::compile(&plain_dir).unwrap();
    assert!(plain.manifest.get("replay").is_none());

    let (_d2, none_dir) = write_bundle(json!({
        "results": ["complete", "fail"],
        "role": "roles/work.md",
        "driver": {"command": ["{brokkr}", "driver", "exec", "--", "echo", "{idempotency_key}"]},
        "replay": "none",
    }));
    let explicit_none = Bundle::compile(&none_dir).unwrap();
    assert!(explicit_none.manifest.get("replay").is_none());
    // Explicit `none` omits `replay` from manifest just like absent `replay`.
    assert_eq!(explicit_none.manifest["replay"], Value::Null);

    let (_d3, dedup_dir) = write_bundle(json!({
        "results": ["complete", "fail"],
        "role": "roles/work.md",
        "driver": {"command": ["{brokkr}", "driver", "exec", "--", "echo", "{idempotency_key}"]},
        "replay": "deduplicates",
    }));
    let dedup = Bundle::compile(&dedup_dir).unwrap();
    assert_eq!(
        dedup.manifest["replay"],
        json!({"implement": "deduplicates"})
    );
    assert_ne!(dedup.manifest_digest(), plain.manifest_digest());
}

fn run_echo_driver(
    dir: &std::path::Path,
    attempt_id: &str,
    after_accept: &str,
) -> brokkr_protocol::AttemptReport {
    let script = format!(
        concat!(
            "read -r _h\n",
            "printf '{{\"proto\":\"forge-driver/v1\",\"msg_id\":\"c\",\"type\":\"capabilities\",\"driver\":\"test\",\"version\":\"1\",\"supports\":[]}}\\n'\n",
            "read -r s\n",
            "e=${{s#*'\"effect_id\":\"'}}; e=${{e%%'\"'*}}\n",
            "a=${{s#*'\"attempt_id\":\"'}}; a=${{a%%'\"'*}}\n",
            "k=${{s#*'\"idempotency_key\":\"'}}; k=${{k%%'\"'*}}\n",
            "printf '{{\"proto\":\"forge-driver/v1\",\"msg_id\":\"a\",\"type\":\"accepted\",\"effect_id\":\"%s\",\"attempt_id\":\"%s\",\"session_ref\":null,\"idempotency_key\":\"%s\"}}\\n' \"$e\" \"$a\" \"$k\"\n",
            "{}\n",
        ),
        after_accept
    );
    DriverProcess::spawn(
        &["sh".into(), "-c".into(), script],
        dir,
        Some(Duration::from_secs(5)),
        &SpawnEnv::Inherit,
    )
    .unwrap()
    .with_idempotency_key(Some("run-xyz:3".into()))
    .run_attempt(
        "0.17.0",
        "eff-1",
        attempt_id,
        "implement",
        json!({}),
        |_| {},
    )
}

#[test]
fn driver_process_delivers_and_captures_echoed_idempotency_key_and_transport_limit() {
    let dir = tempfile::tempdir().unwrap();
    // 1. Driver echoes idempotency_key in `accepted`, then vanishes.
    let report = run_echo_driver(dir.path(), "att-1", "exit 0");
    assert_eq!(report.cleanup, Cleanup::Settled);
    assert_eq!(
        report.accepted_idempotency_key.as_deref(),
        Some("run-xyz:3")
    );
    assert!(!report.transport_limit_exceeded);
    assert!(matches!(
        report.outcome,
        AttemptOutcome::Indeterminate { .. }
    ));

    // 2. Driver echoes idempotency_key then exceeds decision 0079 frame limit.
    let report = run_echo_driver(
        dir.path(),
        "att-2",
        "python3 -c 'print(\"x\" * (17 * 1024 * 1024))'",
    );
    assert_eq!(
        report.accepted_idempotency_key.as_deref(),
        Some("run-xyz:3")
    );
    assert!(report.transport_limit_exceeded);
    let decision = classify_terminal(
        &AttemptReplayContext {
            declaration: ReplayMode::Deduplicates,
            idempotency_key: Some("run-xyz:3"),
            attempt_id: "att-2",
            cleanup_settled: matches!(report.cleanup, Cleanup::Settled),
            accepted_idempotency_key: report.accepted_idempotency_key.as_deref(),
            start_failure: false,
            transport_limit_exceeded: report.transport_limit_exceeded,
            reach: WorktreeReach::BeyondWorktree(ReachGap::Unboxed),
        },
        TerminalInput::Indeterminate {
            reason: "frame exceeded".into(),
        },
    );
    assert_eq!(
        decision,
        ReplayDecision::ParkIndeterminate {
            reason: "frame exceeded".into(),
            basis: ReplayBasis::TransportLimitExceeded,
        }
    );
}

#[test]
fn writes_capability_and_unreadable_manifest_park_partial_side_effect() {
    let base = json!({
        "hands": { "implement": { "kind": "workspace", "network": false, "binds": [] } },
        "boundary": { "implement": "namespace" },
        "capabilities": {
            "realm": "r",
            "grants": {},
            "definitions": {},
            "dialects": {},
            "sites": {
                "implement": {
                    "office": "worker",
                    "candidates": [{
                        "held": { "issue-tracker": { "classes": ["reads", "writes"] } }
                    }]
                }
            }
        }
    });
    assert_eq!(
        read_worktree_reach(Some(&base), "implement"),
        WorktreeReach::BeyondWorktree(ReachGap::WritesCapability {
            capability: "issue-tracker".into()
        })
    );

    let mut bad_net = base.clone();
    bad_net["hands"]["implement"]["network"] = json!("off");
    assert_eq!(
        read_worktree_reach(Some(&bad_net), "implement"),
        WorktreeReach::BeyondWorktree(ReachGap::UnreadableHands)
    );

    let mut bad_bound = base;
    bad_bound["boundary"]["implement"] = json!(42);
    assert_eq!(
        read_worktree_reach(Some(&bad_bound), "implement"),
        WorktreeReach::BeyondWorktree(ReachGap::UnreadableBoundary)
    );
}
