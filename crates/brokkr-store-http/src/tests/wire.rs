//! The wire forms: every typed refusal through JSON and back as itself,
//! and every value a form cannot hold refused at decode.

use brokkr_core::envelope::{ChainError, EventType};
use brokkr_core::fold::Status;
use brokkr_store::ports::Judgement;
use brokkr_store::{
    EntryId, EntryState, Generation, ManifestRefusal, QueueRefusal, RoundAppend, StartRefusal,
    StoreError, UnwrittenHold, Wait,
};

use super::http_refusal;
use crate::wire::{
    Text, WireEntryState, WireError, WireJudgement, WireRoundAppend, WireStartRefusal,
};
use crate::HttpStoreError;

/// `err` sent and read back by `op`'s client.
fn round_trip(err: StoreError) -> StoreError {
    let json = serde_json::to_string(&WireError::from(err)).unwrap();
    serde_json::from_str::<WireError>(&json)
        .unwrap()
        .into_store("op")
}

fn hold() -> Box<UnwrittenHold> {
    Box::new(UnwrittenHold {
        run_id: "r".into(),
        provider: "p".into(),
        route: "q".into(),
    })
}

fn typed_refusals() -> Vec<StoreError> {
    let mut all = vec![
        StoreError::RunNotFound("r".into()),
        StoreError::RunExists("r".into()),
        StoreError::HeadMoved {
            expected_seq: 1,
            found_seq: 2,
        },
        StoreError::Clock { now: "x".into() },
        StoreError::ProjectionLag {
            run_id: "r".into(),
            source: Box::new(StoreError::UnknownHead { seq: 3 }),
        },
        StoreError::FencedAppendRolledBack {
            run_id: "r".into(),
            source: Box::new(StoreError::UnknownHead { seq: 3 }),
        },
        StoreError::FencedAppendLanded {
            envelope: Box::new(
                brokkr_store::ports::NewEvent {
                    event_type: brokkr_core::envelope::EventType::PhaseEntered,
                    payload: serde_json::json!({"phase": "landed"}),
                    causation_id: None,
                    attempt_id: None,
                    ts: "2026-12-10T00:00:01Z",
                }
                .seal(
                    "r",
                    2,
                    "ev-landed".into(),
                    brokkr_core::canonical::ZERO_HASH,
                ),
            ),
            source: Box::new(StoreError::UnknownHead { seq: 3 }),
        },
        StoreError::UnsupportedTopology(brokkr_store::TopologyRefusal::MixedStoreHandles),
        StoreError::UnsupportedTopology(brokkr_store::TopologyRefusal::NestedRouteFence),
        StoreError::UnsupportedTopology(brokkr_store::TopologyRefusal::EventLogMismatch),
        StoreError::UnknownHead { seq: 3 },
        StoreError::RowBeforeChain {
            run_id: "r".into(),
            seq: -1,
        },
        StoreError::AppendConflict { seq: 4 },
        StoreError::DivergentEventLog { run_id: "r".into() },
        StoreError::RunIdTooLong { length: 999 },
        StoreError::RunIdUnnameable("r\\n".into()),
        StoreError::UnsafeRunId("../r".into()),
        StoreError::SchemaMismatch { found: 9 },
        StoreError::AlreadyAcknowledged {
            run_id: "r".into(),
            seq: 5,
        },
    ];
    for status in [
        Status::Running,
        Status::AwaitingOperator,
        Status::Completed,
        Status::Stopped,
    ] {
        all.push(StoreError::AfterTerminal {
            run_id: "r".into(),
            status,
            event_type: EventType::PhaseEntered,
        });
    }
    for chain in [
        ChainError::SeqGap {
            seq: 2,
            expected: 1,
        },
        ChainError::BrokenChain {
            seq: 2,
            prev_seq: 1,
        },
        ChainError::BadHash { seq: 2 },
        ChainError::BadSchemaVersion { seq: 2, found: 9 },
        ChainError::ForeignRun { seq: 2 },
        ChainError::SeqOverflow { after: 2 },
    ] {
        all.push(StoreError::Chain(chain));
    }
    for reason in [
        ManifestRefusal::NotAnObject,
        ManifestRefusal::EngineNotString,
        ManifestRefusal::FeatureNotString,
        ManifestRefusal::BundleNameNotString,
    ] {
        all.push(StoreError::InvalidManifest {
            run_id: "r".into(),
            reason,
        });
    }
    all.extend(queue_refusals().into_iter().map(StoreError::Queue));
    all
}

fn queue_refusals() -> Vec<QueueRefusal> {
    let id = EntryId(7);
    vec![
        QueueRefusal::UnknownEntry(id),
        QueueRefusal::UnknownWait(id),
        QueueRefusal::DuplicateWait(id),
        QueueRefusal::AlreadyHeld(id),
        QueueRefusal::NotHeld(id),
        QueueRefusal::Held(id),
        QueueRefusal::Claimed {
            entry: id,
            run: "r".into(),
        },
        QueueRefusal::Dropped(id),
        QueueRefusal::Unstarted(id),
        QueueRefusal::RunTaken {
            run: "r".into(),
            entry: id,
        },
        QueueRefusal::PinMoved { entry: id },
        QueueRefusal::Unmeasured { entry: id },
        QueueRefusal::Launching(id),
        QueueRefusal::InFlight(id),
        QueueRefusal::BlankWorker,
        QueueRefusal::Reentered,
        QueueRefusal::Superseded(Generation(3)),
        QueueRefusal::Unseen(id),
        QueueRefusal::SchemaMismatch { found: 2 },
        QueueRefusal::StartHeld(hold()),
        QueueRefusal::ProbeHoldUnstorable(hold()),
        QueueRefusal::ProbeHoldContended(hold()),
        QueueRefusal::LiftUnstorable,
        QueueRefusal::LiftAlreadyConsumed { lift: 8 },
    ]
}

#[test]
fn every_typed_refusal_is_read_back_as_itself() {
    for err in typed_refusals() {
        let expected_variant = std::mem::discriminant(&err);
        let expected_queue = match &err {
            StoreError::Queue(queue) => Some(queue.clone()),
            _ => None,
        };
        let text = err.to_string();
        let returned = round_trip(err);
        assert_eq!(std::mem::discriminant(&returned), expected_variant);
        assert_eq!(returned.to_string(), text);
        if let StoreError::Queue(queue) = returned {
            assert_eq!(Some(queue), expected_queue);
        }
    }
}

#[test]
fn a_seat_record_refusal_resolves_each_published_contract_path() {
    let wire = |contract: &str| {
        serde_json::json!({"log": {"seat_record": {
            "seq": 2, "path": "/", "contract": contract, "settled_member": null
        }}})
        .to_string()
    };
    for revision in 1..=9 {
        let path = format!("contracts/seat-record.v{revision}.schema.json");
        let refusal: WireError = serde_json::from_str(&wire(&path)).unwrap();
        assert!(matches!(
            refusal.into_store("append"),
            StoreError::SeatRecord(record) if record.contract == path
        ));
    }
    assert_eq!(
        brokkr_store::SeatRecordVersion::from_contract("contracts/unknown.json"),
        None
    );
    let unknown = serde_json::from_str::<WireError>(&wire("contracts/unknown.json")).unwrap_err();
    assert_eq!(unknown.classify(), serde_json::error::Category::Data);
}

#[test]
fn contention_is_read_back_as_contention_on_the_clients_operation() {
    let err = round_trip(StoreError::Contended {
        operation: "server side",
        waited_ms: u128::MAX,
    });
    assert!(err.is_contention());
    assert!(matches!(
        err,
        StoreError::Contended {
            operation: "op",
            waited_ms
        } if waited_ms == u128::MAX
    ));
}

#[test]
fn a_refusal_with_no_wire_form_is_read_back_as_its_text() {
    for err in [
        StoreError::Io(std::io::Error::other("disk")),
        StoreError::Io(std::io::Error::from(std::io::ErrorKind::BrokenPipe)),
        StoreError::from(HttpStoreError::ShippedLogWrite),
        StoreError::Unparsed {
            run_id: "r".into(),
            seq: 1,
        },
        StoreError::Queue(QueueRefusal::LiftTime { seq: 4 }),
    ] {
        let text = err.to_string();
        let back = round_trip(err);
        assert!(matches!(
            http_refusal(&back),
            Some(HttpStoreError::Remote { op: "op", message }) if *message == text
        ));
        assert_eq!(
            back.to_string(),
            format!("io: the store refused op: {text}")
        );
    }
}

#[test]
fn every_entry_state_refusal_and_judgement_is_read_back_as_itself() {
    let states = [
        EntryState::Queued,
        EntryState::Held,
        EntryState::Launching,
        EntryState::Claimed {
            run: "r".into(),
            merged: true,
        },
        EntryState::Dropped,
    ];
    for state in states {
        let wire: WireEntryState =
            serde_json::from_str(&serde_json::to_string(&WireEntryState::from(&state)).unwrap())
                .unwrap();
        assert_eq!(EntryState::from(wire), state);
    }
    for refusal in [
        StartRefusal::Crossing,
        StartRefusal::Compile,
        StartRefusal::Unboxable,
    ] {
        assert_eq!(StartRefusal::from(WireStartRefusal::from(refusal)), refusal);
    }
    for append in [RoundAppend::Written, RoundAppend::NoTable] {
        assert_eq!(RoundAppend::from(WireRoundAppend::from(append)), append);
    }
    for judgement in [
        Judgement::Admit,
        Judgement::Defer,
        Judgement::Latch("f".into()),
    ] {
        assert_eq!(
            Judgement::from(WireJudgement::from(judgement.clone())),
            judgement
        );
    }
}

#[test]
fn a_value_a_wire_form_cannot_hold_is_refused_at_decode() {
    let wait: Text<Wait> = serde_json::from_str("\"3:completed\"").unwrap();
    assert_eq!(serde_json::to_string(&wait).unwrap(), "\"3:completed\"");
    assert!(serde_json::from_str::<Text<Wait>>("\"3:never\"").is_err_and(|e| e.is_data()));
    let refusal = serde_json::from_str::<crate::body::FenceReq>(
        r#"{"routes": [], "now": 999999999999999999999999999999}"#,
    )
    .unwrap_err();
    assert!(refusal.is_data(), "{refusal}");
    let unknown =
        serde_json::from_str::<crate::body::RunReq>(r#"{"run_id": "r", "more": 1}"#).unwrap_err();
    assert!(
        unknown.to_string().starts_with("unknown field `more`"),
        "{unknown}"
    );
}

#[test]
fn chained_http_refusals_keep_probe_hold_unserved_and_lock_lost_typed() {
    let probe = round_trip(HttpStoreError::ProbeHoldUnserved.into());
    assert!(matches!(
        http_refusal(&probe),
        Some(HttpStoreError::ProbeHoldUnserved)
    ));
    let lost = round_trip(HttpStoreError::LockLost("upstream").into());
    assert!(matches!(
        http_refusal(&lost),
        Some(HttpStoreError::LockLost("op"))
    ));
}
