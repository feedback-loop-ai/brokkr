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
    let sent = WireError::from(err);
    let json = serde_json::to_string(&sent).unwrap();
    let received = serde_json::from_str::<WireError>(&json).unwrap();
    assert_eq!(sent, received);
    received.into_store("op")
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
        StoreError::Unparsed {
            run_id: "r".into(),
            seq: 1,
        },
        StoreError::RunNotFound("r".into()),
        StoreError::RunExists("r".into()),
        StoreError::HeadMoved {
            expected_seq: 1,
            found_seq: 2,
        },
        StoreError::Clock { now: "x".into() },
        StoreError::ProjectionLag {
            committed_head: None,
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
    for revision in 1..=10 {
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
fn journal_identity_refusal_preserves_path_bytes() {
    use std::os::unix::ffi::OsStringExt;

    let path = std::path::PathBuf::from(std::ffi::OsString::from_vec(b"journal-\xff.db".to_vec()));
    let damage = brokkr_store::Damage::Envelope {
        run_id: "bad".into(),
        seq: 7,
    };
    let error = StoreError::Damaged {
        journal: path.clone(),
        damage: damage.clone(),
    };
    assert!(matches!(
        round_trip(error),
        StoreError::Damaged { journal, damage: found } if journal == path && found == damage
    ));
    assert!(matches!(
        round_trip(StoreError::JournalIdentityChanged(path.clone())),
        StoreError::JournalIdentityChanged(found) if found == path
    ));
    assert!(matches!(
        round_trip(StoreError::RunLockHeld),
        StoreError::RunLockHeld
    ));
    assert!(StoreError::RunLockHeld.to_string().contains("run lock"));
    assert!(matches!(
        round_trip(StoreError::MultipleRunSessions),
        StoreError::MultipleRunSessions
    ));
    assert!(StoreError::MultipleRunSessions
        .to_string()
        .contains("multiple held run lock sessions"));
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

#[test]
fn body_too_large_is_read_back_as_typed_http_refusal() {
    let err: StoreError = HttpStoreError::BodyTooLarge {
        op: "sync-pending",
        bytes: 73,
        body_max: Some(64),
    }
    .into();
    let wire = serde_json::to_string(&WireError::from(err)).unwrap();
    assert_eq!(wire, r#"{"body_too_large":{"bytes":73,"body_max":64}}"#);
    let back = serde_json::from_str::<WireError>(&wire)
        .unwrap()
        .into_store("op");
    assert!(
        matches!(
            http_refusal(&back),
            Some(HttpStoreError::BodyTooLarge {
                op: "op",
                bytes: 73,
                body_max: Some(64),
            })
        ),
        "{back:?}"
    );
    assert_eq!(
        http_refusal(&back).unwrap().to_string(),
        "the store refused op because the request body (73 bytes) exceeds its body_max bound (64 bytes)"
    );

    let unknown_bound: StoreError = HttpStoreError::BodyTooLarge {
        op: "sync-pending",
        bytes: 73,
        body_max: None,
    }
    .into();
    let wire_unknown = serde_json::to_string(&WireError::from(unknown_bound)).unwrap();
    assert_eq!(wire_unknown, r#"{"body_too_large":{"bytes":73}}"#);
    let back_unknown = serde_json::from_str::<WireError>(&wire_unknown)
        .unwrap()
        .into_store("op");
    assert!(
        matches!(
            http_refusal(&back_unknown),
            Some(HttpStoreError::BodyTooLarge {
                op: "op",
                bytes: 73,
                body_max: None,
            })
        ),
        "{back_unknown:?}"
    );
    assert_eq!(
        http_refusal(&back_unknown).unwrap().to_string(),
        "the store refused op because the request body (73 bytes) exceeds its unadvertised body_max bound"
    );
}

fn pinned_wire_errors() -> Vec<(StoreError, &'static str)> {
    use crate::wire::PortRefusal;

    vec![
        (StoreError::RunExists("r".into()), r#"{"run_exists":"r"}"#),
        (
            StoreError::HeadMoved {
                expected_seq: 1,
                found_seq: 2,
            },
            r#"{"head_moved":{"expected_seq":1,"found_seq":2}}"#,
        ),
        (
            StoreError::AfterTerminal {
                run_id: "r".into(),
                status: Status::Completed,
                event_type: EventType::PhaseEntered,
            },
            r#"{"after_terminal":{"run_id":"r","status":"completed","event_type":"phase/entered"}}"#,
        ),
        (
            StoreError::Contended {
                operation: "op",
                waited_ms: 5,
            },
            r#"{"contended":{"waited_ms":5}}"#,
        ),
        (
            StoreError::Contended {
                operation: "op",
                waited_ms: u128::MAX,
            },
            r#"{"contended":{"waited_ms":340282366920938463463374607431768211455}}"#,
        ),
        (
            StoreError::Clock { now: "x".into() },
            r#"{"clock":{"now":"x"}}"#,
        ),
        (
            StoreError::ProjectionLag {
                committed_head: None,
                run_id: "r".into(),
                source: Box::new(StoreError::RunNotFound("r".into())),
            },
            r#"{"projection_lag":{"run_id":"r","source":{"run_not_found":"r"}}}"#,
        ),
        (
            StoreError::JournalIdentityChanged("j.db".into()),
            r#"{"journal_identity_changed":[106,46,100,98]}"#,
        ),
        (
            PortRefusal::DifferentLog.into_store(),
            r#"{"port":"different_log"}"#,
        ),
        (
            PortRefusal::OfferMoved.into_store(),
            r#"{"port":"offer_moved"}"#,
        ),
        (StoreError::LockLost, r#""lock_lost""#),
        (
            StoreError::SplitSessionUnsupported,
            r#""split_session_unsupported""#,
        ),
        (
            HttpStoreError::PartialSync {
                committed: 2,
                chunks: 1,
                source: Box::new(StoreError::LockLost),
            }
            .into(),
            r#"{"partial_sync":{"committed":2,"chunks":1,"source":"lock_lost"}}"#,
        ),
    ]
}

#[test]
fn wire_error_tags_stay_flat_and_pin_legacy_journal_port_and_partial_sync_shapes() {
    for (err, expected_json) in pinned_wire_errors() {
        let json = serde_json::to_string(&WireError::from(err)).unwrap();
        assert_eq!(json, expected_json);
        let decoded: WireError = serde_json::from_str(expected_json).unwrap();
        assert_eq!(serde_json::to_string(&decoded).unwrap(), expected_json);
        let _ = decoded.into_store("op");
    }

    let partial = serde_json::from_str::<WireError>(
        r#"{"partial_sync":{"committed":2,"chunks":1,"source":"lock_lost"}}"#,
    )
    .unwrap()
    .into_store("sync-pending");
    let refusal = http_refusal(&partial).unwrap();
    assert!(
        matches!(
            refusal,
            HttpStoreError::PartialSync {
                committed: 2,
                chunks: 1,
                source,
            } if matches!(http_refusal(source), Some(HttpStoreError::LockLost("sync-pending")))
        ),
        "{refusal:?}"
    );
    assert_eq!(
        refusal.to_string(),
        "the chunked sync-pending committed 2 event(s) across 1 chunk(s) before failing: io: the store refused sync-pending because this client lost a held lock connection"
    );
}

#[test]
fn wire_error_rejects_malformed_refusals_for_the_right_reason() {
    for (invalid, reason) in [
        (
            r#"{"journal":{"run_exists":"r"}}"#,
            "unknown variant `journal`",
        ),
        (
            r#"{"http":{"port":"different_log"}}"#,
            "unknown variant `http`",
        ),
        (
            r#"{"http":{"body_too_large":{"bytes":73,"body_max":64}}}"#,
            "unknown variant `http`",
        ),
        (r#"{}"#, "invalid length 0"),
        (r#"123"#, "invalid type: integer"),
        (r#"{"run_exists":"r","extra":1}"#, "trailing comma"),
        (
            r#"{"head_moved":{"expected_seq":1,"found_seq":2,"extra":3}}"#,
            "unknown field `extra`",
        ),
        (r#"{"unknown_tag":1}"#, "unknown variant `unknown_tag`"),
        (r#""unknown_unit""#, "unknown variant `unknown_unit`"),
    ] {
        serde_json::from_str::<serde_json::Value>(invalid).unwrap();
        let err = serde_json::from_str::<WireError>(invalid).unwrap_err();
        assert!(
            err.to_string().contains(reason),
            "{invalid} was refused as {err}"
        );
    }
}
