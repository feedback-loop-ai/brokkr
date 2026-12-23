use serde_json::json;

use super::*;
use crate::drivers::secret_mask::{sha256, StagedRead, StagedRefreshError};

fn parse_valid(raw: &[u8]) -> StagedRead {
    match raw
        .strip_prefix(b"VALID:")
        .and_then(|rest| rest.strip_suffix(b":END"))
    {
        Some(secret) => StagedRead::Valid(vec![("STAGED_TOKEN", secret.to_vec())]),
        None => StagedRead::Unparseable,
    }
}

fn watched_gate() -> (
    tempfile::TempDir,
    std::path::PathBuf,
    AttemptSecrets,
    LiveCheckpoints<'static>,
) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("auth.json");
    let initial = b"VALID:initial-secret-tok:END";
    std::fs::write(&path, initial).unwrap();
    let secrets = AttemptSecrets::new(Vec::new());
    secrets.watch_staged(
        path.clone(),
        sha256(initial),
        vec![("STAGED_TOKEN", b"initial-secret-tok".to_vec())],
        parse_valid,
    );
    let gate = LiveCheckpoints::new(AdapterKind::Pi, false, "eff-1", "att-1", None);
    (dir, path, secrets, gate)
}

#[test]
fn the_checkpoint_word_comes_from_its_typed_step() {
    for (step, word) in [
        (Step::Transcript, "transcript"),
        (Step::HarnessStarted, "harness-started"),
        (Step::RootRetracted, "root-retracted"),
        (Step::ExecStarted, "exec-started"),
        (Step::SeatTurn, "seat-turn"),
        (Step::TurnStarted, "turn-started"),
        (Step::ItemStarted, "item-started"),
        (Step::ItemCompleted, "item-completed"),
        (Step::TurnCompleted, "turn-completed"),
    ] {
        let emitted = Emitted::new(step, json!({"step":"wrong","turn":2}));
        assert_eq!(emitted.step, step);
        assert_eq!(emitted.row, json!({"step":word,"turn":2}));
    }
}

#[test]
fn live_checkpoints_hold_during_stale_window_and_flush_masked_in_order() {
    let (_dir, path, secrets, mut gate) = watched_gate();
    let mut sent = Vec::new();

    // Truncated file enters stale window: rows up to MAX_HELD_CHECKPOINT_ROWS are held.
    std::fs::write(&path, b"VALID:refres").unwrap();
    for index in 0..MAX_HELD_CHECKPOINT_ROWS {
        let row = Emitted::new(
            Step::ItemStarted,
            json!({
                "tool_use_id": format!("call-{index}-refreshed-secret-tok"),
                "target": "dir/refreshed-secret-tok"
            }),
        );
        gate.live_checkpoint(&row, &secrets, &mut |body| sent.push(body));
    }
    assert!(sent.is_empty(), "no row may publish while stale: {sent:?}");
    assert!(!gate.began_work());
    assert_eq!(secrets.violation(), None);

    // Valid refresh makes the mask ready; next live row flushes all held rows in order first.
    std::fs::write(&path, b"VALID:refreshed-secret-tok:END").unwrap();
    let after = Emitted::new(
        Step::ItemCompleted,
        json!({"tool_use_id": "call-after-refreshed-secret-tok"}),
    );
    gate.live_checkpoint(&after, &secrets, &mut |body| sent.push(body));
    assert!(gate.began_work());
    assert_eq!(sent.len(), 1 + MAX_HELD_CHECKPOINT_ROWS + 1);
    assert!(matches!(sent[0], Body::Accepted { .. }));
    let wire = serde_json::to_string(&sent).unwrap();
    assert!(!wire.contains("refreshed-secret-tok"), "{wire}");
    for (index, body) in sent[1..=MAX_HELD_CHECKPOINT_ROWS].iter().enumerate() {
        let Body::Checkpoint { data, .. } = body else {
            panic!("expected checkpoint at {index}, got {body:?}");
        };
        assert_eq!(
            data["tool_use_id"],
            format!("call-{index}-[secret:STAGED_TOKEN]")
        );
        assert_eq!(data["target"], "dir/[secret:STAGED_TOKEN]");
    }
    let Body::Checkpoint { data, .. } = sent.last().unwrap() else {
        panic!("expected trailing checkpoint");
    };
    assert_eq!(data["tool_use_id"], "call-after-[secret:STAGED_TOKEN]");
}

#[test]
fn item_start_masks_the_target_key_and_omits_empty_projections() {
    let secrets = AttemptSecrets::new(vec![crate::adapters::tests::binding("FIELD", "target")]);
    let mut gate = LiveCheckpoints::new(AdapterKind::Pi, false, "eff-1", "att-1", None);
    let mut sent = Vec::new();
    for target in ["", "\nnote.txt", "note.txt"] {
        let row = Emitted::new(
            Step::ItemStarted,
            json!({"tool": "write", "target": target}),
        );
        gate.live_checkpoint(&row, &secrets, &mut |body| sent.push(body));
    }
    let checkpoints: Vec<&serde_json::Value> = sent
        .iter()
        .filter_map(|body| match body {
            Body::Checkpoint { data, .. } => Some(data),
            _ => None,
        })
        .collect();
    assert_eq!(checkpoints.len(), 3, "{sent:?}");
    for row in &checkpoints[..2] {
        assert_eq!(row["step"], "item-started");
        assert_eq!(row["tool"], "write");
        assert_eq!(row.get("target"), None, "{row}");
        assert_eq!(row.get("[secret:FIELD]"), None, "{row}");
    }
    let masked = checkpoints[2];
    assert_eq!(masked["step"], "item-started");
    assert_eq!(masked["tool"], "write");
    assert_eq!(masked.get("target"), None, "{masked}");
    assert_eq!(masked["[secret:FIELD]"], "note.txt", "{masked}");
}

#[test]
fn live_checkpoints_passing_hold_limit_latches_refusal_and_drops_held_rows() {
    let (_dir, path, secrets, mut gate) = watched_gate();
    let mut sent = Vec::new();

    std::fs::write(&path, b"VALID:unseen").unwrap();
    for index in 0..=MAX_HELD_CHECKPOINT_ROWS {
        let row = Emitted::new(
            Step::ItemStarted,
            json!({"tool_use_id": format!("call-{index}-unseen-token")}),
        );
        gate.live_checkpoint(&row, &secrets, &mut |body| sent.push(body));
    }
    assert!(sent.is_empty());
    let expected = StagedRefreshError::HoldLimitExceeded {
        path: path.clone(),
        limit: MAX_HELD_CHECKPOINT_ROWS,
    };
    assert_eq!(secrets.violation(), Some(expected.clone()));
    let text = expected.to_string();
    assert!(text.contains(&path.display().to_string()), "{text}");
    assert!(
        text.contains(&MAX_HELD_CHECKPOINT_ROWS.to_string()),
        "{text}"
    );

    // Even after a valid rewrite, the latched violation keeps checkpoints suppressed.
    std::fs::write(&path, b"VALID:unseen-token:END").unwrap();
    let later = Emitted::new(Step::ItemCompleted, json!({"tool_use_id": "call-later"}));
    gate.live_checkpoint(&later, &secrets, &mut |body| sent.push(body));
    assert!(sent.is_empty());
    assert_eq!(secrets.verify_staged(), Err(expected));
}

#[test]
fn flush_held_refreshes_once_and_publishes_only_when_new_version_ends_stale_window() {
    let (_dir, path, secrets, mut gate) = watched_gate();
    let mut sent = Vec::new();
    std::fs::write(&path, b"VALID:rec").unwrap();
    let held_row = Emitted::new(
        Step::ItemStarted,
        json!({"tool_use_id": "call-recovered-tok"}),
    );
    gate.live_checkpoint(&held_row, &secrets, &mut |body| sent.push(body));
    assert!(sent.is_empty());

    // A new valid version written before flush_held ends the stale window and publishes masked.
    std::fs::write(&path, b"VALID:recovered-tok:END").unwrap();
    gate.flush_held(&secrets, &mut |body| sent.push(body));
    assert_eq!(sent.len(), 2);
    assert!(matches!(sent[0], Body::Accepted { .. }));
    let Body::Checkpoint { data, .. } = &sent[1] else {
        panic!("expected masked checkpoint, got {:?}", sent[1]);
    };
    assert_eq!(data["tool_use_id"], "call-[secret:STAGED_TOKEN]");

    // If still stale on flush_held, held rows are dropped without publishing.
    let (_dir2, path2, secrets2, mut gate2) = watched_gate();
    let mut sent2 = Vec::new();
    std::fs::write(&path2, b"VALID:rec").unwrap();
    gate2.live_checkpoint(&held_row, &secrets2, &mut |body| sent2.push(body));
    gate2.flush_held(&secrets2, &mut |body| sent2.push(body));
    assert!(sent2.is_empty());

    // Reverting to the original digest refuses and drops held rows on flush_held.
    let (_dir3, path3, secrets3, mut gate3) = watched_gate();
    let mut sent3 = Vec::new();
    std::fs::write(&path3, b"VALID:rec").unwrap();
    gate3.live_checkpoint(&held_row, &secrets3, &mut |body| sent3.push(body));
    std::fs::write(&path3, b"VALID:initial-secret-tok:END").unwrap();
    gate3.flush_held(&secrets3, &mut |body| sent3.push(body));
    assert!(sent3.is_empty());
    assert_eq!(
        secrets3.violation(),
        Some(StagedRefreshError::Reverted { path: path3 })
    );
}
