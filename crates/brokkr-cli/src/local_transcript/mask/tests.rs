//! Pinned-store transcript masking proofs (decision 0012 proposed 2026-11-30
//! addendum, #1461 item 5, R8).

use std::os::unix::fs::PermissionsExt;

use brokkr_core::envelope::EventType;
use brokkr_protocol::secret::store_set;
use brokkr_store::Store;
use brokkr_view::transcript::{Block, BlockKind, TranscriptKind, TranscriptRead, Turn};
use serde_json::json;

use super::*;

fn empty_read() -> TranscriptRead {
    TranscriptRead::readable(
        None,
        false,
        TranscriptKind::DshSession,
        None,
        Vec::new(),
        false,
        0,
        0,
    )
}

fn sample_read(text: &str) -> TranscriptRead {
    let mut read = empty_read();
    read.turns.push(Turn {
        role: "assistant".into(),
        ts: "2026-11-30T12:00:00Z".into(),
        blocks: vec![Block {
            kind: BlockKind::Text,
            text: text.into(),
        }],
    });
    read
}

#[test]
fn pinned_host_store_masks_values_held_there_and_names_each_store() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let journal = root.join("state/forge.db");
    let beside = root.join("state/secrets.env");
    let host = root.join("xdg/brokkr/secrets.env");
    std::fs::create_dir_all(journal.parent().unwrap()).unwrap();
    std::fs::create_dir_all(host.parent().unwrap()).unwrap();

    let host_val = "fake-host-only-secret-1461b";
    let local_val = "fake-journal-beside-secret-1461b";
    store_set(&host, "DASHSCOPE_API_KEY", host_val).unwrap();

    // 1. Value held ONLY in the pinned host store -> masked, notice names host store
    let read = mask_run_secrets(
        sample_read(&format!("leaked {host_val}")),
        Some(&host),
        &journal,
    );
    assert_eq!(
        read.turns[0].blocks[0].text,
        "leaked [secret:DASHSCOPE_API_KEY]"
    );
    assert_eq!(read.notices.len(), 1);
    assert!(
        read.notices[0].contains(&host.display().to_string())
            && read.notices[0].contains("DASHSCOPE_API_KEY"),
        "{:?}",
        read.notices
    );

    // 2. Values in BOTH host store AND store beside journal -> superset masked, notice names EACH
    store_set(&beside, "GH_TOKEN", local_val).unwrap();
    let read = mask_run_secrets(
        sample_read(&format!("host={host_val} local={local_val}")),
        Some(&host),
        &journal,
    );
    assert_eq!(
        read.turns[0].blocks[0].text,
        "host=[secret:DASHSCOPE_API_KEY] local=[secret:GH_TOKEN]"
    );
    assert_eq!(read.notices.len(), 1);
    assert!(
        read.notices[0].contains(&host.display().to_string())
            && read.notices[0].contains(&beside.display().to_string())
            && read.notices[0].contains("DASHSCOPE_API_KEY")
            && read.notices[0].contains("GH_TOKEN"),
        "{:?}",
        read.notices
    );

    // 3. Pinned to the same store as beside the journal -> store named once
    let read = mask_run_secrets(
        sample_read(&format!("local={local_val}")),
        Some(&beside),
        &journal,
    );
    assert_eq!(read.turns[0].blocks[0].text, "local=[secret:GH_TOKEN]");
    assert_eq!(
        read.notices[0]
            .matches(&beside.display().to_string())
            .count(),
        1,
        "{:?}",
        read.notices
    );
}

#[test]
fn unpinned_run_keeps_todays_behaviour_and_pinned_errors_and_empty_stores_report_cleanly() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let journal = root.join("state/forge.db");
    let beside = root.join("state/secrets.env");
    let host = root.join("xdg/brokkr/secrets.env");
    std::fs::create_dir_all(journal.parent().unwrap()).unwrap();
    std::fs::create_dir_all(host.parent().unwrap()).unwrap();

    let local_val = "fake-unpinned-local-1461b";
    store_set(&beside, "GH_TOKEN", local_val).unwrap();

    // Unpinned run matches mask_secrets verbatim
    let unpinned = mask_run_secrets(sample_read(&format!("val={local_val}")), None, &journal);
    let direct =
        crate::local_transcript::mask_secrets(sample_read(&format!("val={local_val}")), &beside);
    assert_eq!(unpinned, direct);

    // Empty turns returns unchanged
    let empty_read = mask_run_secrets(empty_read(), Some(&host), &journal);
    assert!(empty_read.notices.is_empty());

    // Neither store has values -> notice names both stores
    let missing_journal = root.join("empty/forge.db");
    let missing_beside = root.join("empty/secrets.env");
    let read = mask_run_secrets(sample_read("plain"), Some(&host), &missing_journal);
    assert_eq!(read.notices.len(), 1);
    assert!(
        read.notices[0].contains(&host.display().to_string())
            && read.notices[0].contains(&missing_beside.display().to_string()),
        "{:?}",
        read.notices
    );

    // Broad-mode host store beside readable journal store -> journal store still masks + error notice
    store_set(&host, "DASHSCOPE_API_KEY", "fake-broad-host-1461b").unwrap();
    std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o644)).unwrap();
    let read = mask_run_secrets(
        sample_read(&format!("val={local_val}")),
        Some(&host),
        &journal,
    );
    assert_eq!(read.turns[0].blocks[0].text, "val=[secret:GH_TOKEN]");
    assert_eq!(read.notices.len(), 2, "{:?}", read.notices);
    assert!(
        read.notices[0].contains(&beside.display().to_string()),
        "{:?}",
        read.notices
    );
    assert!(
        read.notices[1].contains("broader than 0600"),
        "{:?}",
        read.notices
    );

    // Single broad-mode pinned store (same as beside) -> only error notice, no empty-stores notice
    std::fs::set_permissions(&beside, std::fs::Permissions::from_mode(0o644)).unwrap();
    let err_only = mask_run_secrets(sample_read("plain"), Some(&beside), &journal);
    assert_eq!(err_only.notices.len(), 1, "{:?}", err_only.notices);
    assert!(
        err_only.notices[0].contains("broader than 0600"),
        "{:?}",
        err_only.notices
    );
    std::fs::set_permissions(&beside, std::fs::Permissions::from_mode(0o600)).unwrap();

    // Duplicate variable name across both stores appears once in the notice
    std::fs::set_permissions(&host, std::fs::Permissions::from_mode(0o600)).unwrap();
    store_set(&host, "GH_TOKEN", "fake-host-gh-token-1461b").unwrap();
    let read = mask_run_secrets(
        sample_read(&format!("val={local_val}")),
        Some(&host),
        &journal,
    );
    assert_eq!(
        read.notices[0].matches("GH_TOKEN").count(),
        1,
        "{:?}",
        read.notices
    );
}

#[test]
fn pinned_store_reads_run_started_secrets_store_from_journal() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let mut store = Store::open(&db).unwrap();
    store
        .create_run("pinned-run", "b", "d", &json!({}))
        .unwrap();
    store
        .append_next(
            "pinned-run",
            EventType::RunStarted,
            json!({"feature": "f", "secrets_store": "/opt/host/secrets.env"}),
            None,
            None,
        )
        .unwrap();
    assert_eq!(
        pinned_store(&store, "pinned-run"),
        Some(PathBuf::from("/opt/host/secrets.env"))
    );

    store
        .create_run("legacy-run", "b", "d", &json!({}))
        .unwrap();
    store
        .append_next(
            "legacy-run",
            EventType::RunStarted,
            json!({"feature": "f"}),
            None,
            None,
        )
        .unwrap();
    assert_eq!(pinned_store(&store, "legacy-run"), None);
}
