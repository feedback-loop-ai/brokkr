use serde_json::json;

use crate::ports::{format_canonical_ndjson, NewEvent};

use super::*;

const RUN: &str = "tip-run";

fn event(
    seq: u64,
    previous_hash: &str,
    event_type: EventType,
    payload: serde_json::Value,
) -> EventEnvelope {
    NewEvent {
        event_type,
        payload,
        causation_id: None,
        attempt_id: None,
        ts: "2026-12-06T00:00:00Z",
    }
    .seal(RUN, seq, format!("event-{seq}"), previous_hash)
}

fn line(event: &EventEnvelope) -> String {
    format_canonical_ndjson(std::slice::from_ref(event)).unwrap()
}

#[test]
fn terminal_tip_reference_requires_a_complete_terminal_record() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(EVENTS_FILE);
    let terminal = event(1, ZERO_HASH, EventType::RunCompleted, json!({}));
    let bytes = line(&terminal);
    let term = TipTerminalRef {
        status: TipTerminal::Completed,
        seq: 1,
        offset: 0,
    };
    fs::write(&path, &bytes).unwrap();
    let read = |bound: u64, term| {
        let mut file = File::open(&path).unwrap();
        verify_terminal_line(&mut file, &path, RUN, bound, 2, term).unwrap()
    };
    let end = bytes.len() as u64;
    assert!(read(end, term));
    assert!(!read(end, TipTerminalRef { seq: 2, ..term }));
    assert!(!read(end - 1, term));
    for malformed in [b"".as_slice(), b"\xff\n", b"[]\n"] {
        fs::write(&path, malformed).unwrap();
        assert!(!read(end, term), "accepted {malformed:?}");
    }
}

#[test]
fn legacy_terminal_tip_requires_a_linked_annotation_suffix() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(EVENTS_FILE);
    let terminal = event(
        1,
        ZERO_HASH,
        EventType::RunCompleted,
        json!({"summary": "x".repeat(9000)}),
    );
    let annotation = event(
        2,
        &terminal.event_hash,
        EventType::OperatorCommanded,
        json!({"command_id": "c1", "command": "stop"}),
    );
    let head = event(
        3,
        &annotation.event_hash,
        EventType::OperatorRejected,
        json!({"command_id": "c1"}),
    );
    let prefix = format!("{}{}", line(&terminal), line(&annotation));
    let read = |prefix: &[u8], head| {
        fs::write(&path, prefix).unwrap();
        let mut file = File::open(&path).unwrap();
        find_legacy_terminal(
            &mut file,
            &path,
            head,
            prefix.len() as u64,
            TipTerminal::Completed,
        )
        .unwrap()
    };
    assert_eq!(
        read(prefix.as_bytes(), &head),
        Some(TipTerminalRef {
            status: TipTerminal::Completed,
            seq: 1,
            offset: 0,
        })
    );
    let wrong = event(2, &terminal.event_hash, EventType::PhaseEntered, json!({}));
    let wrong_prefix = format!("{}{}", line(&terminal), line(&wrong));
    assert_eq!(read(wrong_prefix.as_bytes(), &head), None);
    let unlinked = event(3, &wrong.event_hash, head.event_type, head.payload.clone());
    assert_eq!(read(wrong_prefix.as_bytes(), &unlinked), None);
    assert_eq!(read(b"garbage\n", &head), None);
    assert_eq!(read(b"", &head), None);
}

#[test]
fn cached_first_started_and_legacy_terminal_must_match_the_record() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(EVENTS_FILE);
    let started = event(
        1,
        ZERO_HASH,
        EventType::RunStarted,
        json!({"manifest": {"engine": "0.18.0"}}),
    );
    let raw = line(&started);
    let verify = |raw: &str, tip| {
        fs::write(&path, raw).unwrap();
        let mut file = File::open(&path).unwrap();
        verify_nonempty_tip(&mut file, &path, RUN, raw.len() as u64, tip).unwrap()
    };
    let good = TipState::from_stream(&[started], raw.as_bytes());
    assert_eq!(verify(&raw, good.clone()), Some(good.clone()));
    let mut stale = good;
    stale.first_started = TipFirstStarted::None;
    assert_eq!(verify(&raw, stale), None);

    let terminal = event(1, ZERO_HASH, EventType::RunCompleted, json!({}));
    let raw = line(&terminal);
    let current = TipState::from_stream(&[terminal], raw.as_bytes());
    let mut legacy = current.clone();
    legacy.terminal = Some(TipTerminalField::Legacy(TipTerminal::Completed));
    assert_eq!(legacy.terminal_status(), Some(Status::Completed));
    assert_eq!(verify(&raw, legacy), Some(current));
}

#[test]
fn marker_rebuild_merges_two_attempts_and_keeps_corruption_typed() {
    let dir = tempfile::tempdir().unwrap();
    let fd = File::open(dir.path()).unwrap();
    let marked = BTreeMap::from([
        ("first".into(), BTreeSet::from(["added".into()])),
        ("second".into(), BTreeSet::from(["added".into()])),
    ]);
    let previous = BTreeMap::from([
        ("first".into(), BTreeSet::from(["prior".into()])),
        ("second".into(), BTreeSet::from(["prior".into()])),
    ]);
    let markers = dir.path().join(MARKED_DIR);
    fs::create_dir(&markers).unwrap();
    let first = markers.join(attempt_marker_name("first"));
    fs::write(&first, br#"{"version":1,"members":["incomplete"]}"#).unwrap();
    let mut rebuilt = 0;
    persist_marked_members(&fd, dir.path(), &marked, false, || {
        rebuilt += 1;
        Ok(previous.clone())
    })
    .unwrap();
    assert_eq!(rebuilt, 1);
    let stored = read_marked_for(&fd, dir.path(), &BTreeSet::from(["first", "second"])).unwrap();
    let all = BTreeSet::from(["prior".into(), "added".into()]);
    assert_eq!(
        stored,
        Some(BTreeMap::from([
            ("first".into(), all.clone()),
            ("second".into(), all)
        ]))
    );

    fs::write(first, b"wrong").unwrap();
    let result = read_marked_for(&fd, dir.path(), &BTreeSet::from(["first"]));
    assert!(matches!(result, Err(StoreError::Json(error)) if error.is_syntax()));
}

#[test]
fn terminal_tip_propagates_a_terminal_record_read_error() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(EVENTS_FILE);
    let completed = event(1, ZERO_HASH, EventType::RunCompleted, json!({}));
    let annotation = event(
        2,
        &completed.event_hash,
        EventType::OperatorCommanded,
        json!({"command_id": "c1", "command": "stop"}),
    );
    let batch = [completed, annotation];
    let raw = format_canonical_ndjson(&batch).unwrap();
    fs::write(&path, &raw).unwrap();
    let mut write_only = OpenOptions::new().write(true).open(&path).unwrap();
    let mut tip = TipState::from_stream(&batch, raw.as_bytes());

    let result = verify_tip_terminal(&mut write_only, &path, RUN, &batch[1], &mut tip);
    let read_error = (&write_only).read(&mut [0]).unwrap_err();
    assert!(
        matches!(result, Err(StoreError::Io(err)) if err.raw_os_error() == read_error.raw_os_error())
    );
}
