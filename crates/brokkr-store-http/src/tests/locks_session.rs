//! Lock-session routing, split-port refusal, co-guarding, and touch-only
//! subject resolution tests (decision 0156 ruling 4).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use brokkr_store::ports::{CoordinationStore, EventLog, PortLock, PortLockOutcome};
use brokkr_store::StoreError;

use super::config;
use super::locks::whole;
use super::locks_advisory::{sqlite_session_ports, DeadSessionLog};
use crate::lock_subject::LockSubject;
use crate::Scope;

pub(super) enum CoordFault {
    LockLost(Arc<AtomicBool>),
    ReadErr,
}

pub(super) struct FaultCoord(CoordFault);

impl FaultCoord {
    pub(super) fn lock_lost(alive: Arc<AtomicBool>) -> Self {
        Self(CoordFault::LockLost(alive))
    }

    fn err(&self) -> brokkr_store::StoreError {
        match &self.0 {
            CoordFault::LockLost(alive) => {
                alive.store(false, Ordering::SeqCst);
                brokkr_store::StoreError::LockLost
            }
            CoordFault::ReadErr => {
                brokkr_store::StoreError::Io(std::io::Error::other("transient read fault"))
            }
        }
    }
}

impl CoordinationStore for FaultCoord {
    fn enqueue(
        &self,
        _: &brokkr_store::NewEntry<'_>,
        _: &str,
    ) -> Result<brokkr_store::EntryId, StoreError> {
        Err(self.err())
    }
    fn list_queue(&self) -> Result<Vec<brokkr_store::QueueEntry>, StoreError> {
        Err(self.err())
    }
    fn active_cooldowns(&self, _: &str) -> Result<Vec<brokkr_store::Cooldown>, StoreError> {
        Err(self.err())
    }
    fn claim_next(
        &self,
        _: &brokkr_store::ports::ClaimRequest<'_>,
        _: brokkr_store::ports::Judge<'_>,
    ) -> Result<brokkr_store::ports::ClaimOutcome, StoreError> {
        Err(self.err())
    }
    fn claim_next_checked(
        &self,
        _: &brokkr_store::ports::ClaimRequest<'_>,
        _: brokkr_store::ports::Judge<'_>,
        _: brokkr_store::ports::ClaimCheck<'_>,
    ) -> Result<brokkr_store::ports::ClaimOutcome, StoreError> {
        Err(self.err())
    }
    fn apply_cooldowns(
        &self,
        _: &str,
        _: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<u64, StoreError> {
        Err(self.err())
    }
    fn dispatch_hold(&self, _: u32) -> Result<brokkr_store::Generation, StoreError> {
        Err(self.err())
    }
    fn dispatch_holder(
        &self,
    ) -> Result<Option<(brokkr_store::Generation, u32, String)>, StoreError> {
        Err(self.err())
    }
    fn queue_entry(
        &self,
        _: brokkr_store::EntryId,
    ) -> Result<brokkr_store::QueueEntry, StoreError> {
        Err(self.err())
    }
    fn queue_link_port(
        &self,
        _: brokkr_store::EntryId,
        _: &str,
        _: brokkr_store::Generation,
        _: &str,
        _: &str,
    ) -> Result<(), StoreError> {
        Err(self.err())
    }
    fn queue_reclaim_port(
        &self,
        _: brokkr_store::EntryId,
        _: &str,
        _: brokkr_store::Generation,
        _: &str,
    ) -> Result<(), StoreError> {
        Err(self.err())
    }
    fn claim_lease_stands(
        &self,
        _: brokkr_store::EntryId,
        _: &str,
        _: brokkr_store::Generation,
    ) -> Result<bool, StoreError> {
        Err(self.err())
    }
    fn queue_reconcile_link(
        &self,
        _: brokkr_store::EntryId,
        _: &str,
        _: brokkr_store::Generation,
        _: &str,
        _: &str,
    ) -> Result<(), StoreError> {
        Err(self.err())
    }
    fn queue_reconcile_reclaim(
        &self,
        _: brokkr_store::EntryId,
        _: &str,
        _: brokkr_store::Generation,
        _: &str,
    ) -> Result<(), StoreError> {
        Err(self.err())
    }
    fn queue_fail_port(
        &self,
        _: brokkr_store::EntryId,
        _: &str,
        _: brokkr_store::Generation,
        _: Option<brokkr_store::StartRefusal>,
        _: std::num::NonZeroU32,
        _: &str,
    ) -> Result<brokkr_store::Disposal, StoreError> {
        Err(self.err())
    }
    fn try_lock_run(&self, _: &str) -> Result<PortLockOutcome, StoreError> {
        Err(self.err())
    }
    fn try_lock_dispatch(&self) -> Result<PortLockOutcome, StoreError> {
        Err(self.err())
    }
    fn cooldown_rounds(
        &self,
        _: &str,
        _: u64,
        _: &str,
    ) -> Result<Vec<brokkr_store::Cooldown>, StoreError> {
        Err(self.err())
    }
    fn cooldown_held_rounds(
        &self,
        _: &str,
        _: u64,
        _: &str,
    ) -> Result<std::collections::BTreeMap<u64, brokkr_core::Held>, StoreError> {
        Err(self.err())
    }
    fn effect_lifts(&self, _: &str, _: &str) -> Result<brokkr_store::EffectLifts, StoreError> {
        Err(self.err())
    }
    fn lift_high_water(&self) -> Result<Option<i64>, StoreError> {
        Err(self.err())
    }
    fn append_round(
        &self,
        _: brokkr_store::CooldownRound<'_>,
        _: Option<brokkr_core::Held>,
    ) -> Result<brokkr_store::RoundAppend, StoreError> {
        Err(self.err())
    }
    fn hold_probe(
        &self,
        _: &brokkr_store::ProbeHold<'_>,
        _: Option<&brokkr_store::LiftGrant>,
        _: time::OffsetDateTime,
    ) -> Result<brokkr_store::HeldProbe, StoreError> {
        Err(self.err())
    }
    fn end_probe(
        &self,
        _: Option<brokkr_store::HeldProbe>,
        _: bool,
        _: time::OffsetDateTime,
    ) -> Result<(), StoreError> {
        Err(self.err())
    }
    fn settle_probe_holds(
        &self,
        _: &str,
        _: &[String],
        _: time::OffsetDateTime,
    ) -> Result<(), StoreError> {
        Err(self.err())
    }
    fn append_clear_fenced(
        &self,
        _: &str,
        _: &[(&str, &str)],
        _: time::OffsetDateTime,
        _: brokkr_store::ports::PendingEvents<'_>,
        _: brokkr_store::ports::ClearAppend<'_>,
    ) -> Result<brokkr_core::envelope::EventEnvelope, StoreError> {
        Err(self.err())
    }
    fn queue_latch(
        &self,
        _: brokkr_store::EntryId,
        _: &str,
        _: brokkr_store::Seen,
        _: brokkr_store::Attribution<'_>,
    ) -> Result<(), StoreError> {
        Err(self.err())
    }
    fn queue_repin(
        &self,
        _: brokkr_store::EntryId,
        _: &str,
        _: brokkr_store::Seen,
        _: brokkr_store::Attribution<'_>,
    ) -> Result<(), StoreError> {
        Err(self.err())
    }
    fn queue_entry_claim_generation(
        &self,
        _: brokkr_store::EntryId,
    ) -> Result<Option<brokkr_store::Generation>, StoreError> {
        Err(self.err())
    }
    fn queue_entry_claim_lease(
        &self,
        _: brokkr_store::EntryId,
    ) -> Result<Option<(String, brokkr_store::Generation)>, StoreError> {
        Err(self.err())
    }
    fn queue_adopt_port_pinned(
        &self,
        _: brokkr_store::EntryId,
        _: &str,
        _: brokkr_store::Generation,
        _: &str,
        _: &str,
        _: Option<&brokkr_store::ports::EntryPin>,
    ) -> Result<(), StoreError> {
        match self.0 {
            CoordFault::ReadErr => Ok(()),
            _ => Err(self.err()),
        }
    }
    fn queue_spawn_port_pinned(
        &self,
        _: brokkr_store::EntryId,
        _: &str,
        _: brokkr_store::Generation,
        _: &str,
        _: Option<&brokkr_store::ports::EntryPin>,
    ) -> Result<(), StoreError> {
        match self.0 {
            CoordFault::ReadErr => Ok(()),
            _ => Err(self.err()),
        }
    }
    fn queue_entry_spawned(&self, _: brokkr_store::EntryId) -> Result<bool, StoreError> {
        Err(self.err())
    }
    fn apply_cooldowns_counted(
        &self,
        _: &str,
        _: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<brokkr_store::ports::CooldownApply, StoreError> {
        Err(self.err())
    }
    fn mark_cooldown_pending(&self, _: &str, _: u64) -> Result<(), StoreError> {
        Err(self.err())
    }
    fn mark_cooldown_pending_writer(&self, _: &str, _: u64, _: &str) -> Result<(), StoreError> {
        Err(self.err())
    }
    fn clear_cooldown_pending_writer(&self, _: &str, _: &str) -> Result<(), StoreError> {
        Err(self.err())
    }
    fn lock_cooldown_append(&self) -> Result<Option<PortLock>, StoreError> {
        Err(self.err())
    }
    fn sync_pending_cooldowns(
        &self,
        _: brokkr_store::ports::PendingEvents<'_>,
    ) -> Result<u64, StoreError> {
        match self.0 {
            CoordFault::ReadErr => Ok(0),
            _ => Err(self.err()),
        }
    }
    fn clear_cooldown_pending(&self, _: &str, _: u64) -> Result<(), StoreError> {
        Err(self.err())
    }
    fn pending_cooldown_runs(&self) -> Result<Vec<(String, u64)>, StoreError> {
        Err(self.err())
    }
    fn grant_lifts(
        &self,
        _: &[brokkr_store::NewLiftGrant<'_>],
        _: time::OffsetDateTime,
    ) -> Result<Vec<brokkr_store::LiftId>, StoreError> {
        Err(self.err())
    }
    fn mark_lift_handled(&self, _: &str, _: &str) -> Result<(), StoreError> {
        Err(self.err())
    }
    fn is_lift_handled(&self, _: &str, _: &str) -> Result<bool, StoreError> {
        Err(self.err())
    }
}

struct NestedLockLostProj(Arc<AtomicBool>);

impl brokkr_store::ports::ProjectionStore for NestedLockLostProj {
    fn apply_envelopes(
        &self,
        run_id: &str,
        _: Option<&serde_json::Value>,
        _: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), StoreError> {
        self.0.store(false, Ordering::SeqCst);
        Err(StoreError::ProjectionLag {
            run_id: run_id.to_string(),
            source: Box::new(StoreError::LockLost),
        })
    }
    fn list_runs(&self) -> Result<Vec<(String, String, String)>, StoreError> {
        Ok(vec![])
    }
    fn rebuild_from(&self, _: &dyn EventLog) -> Result<u64, StoreError> {
        Ok(0)
    }
}

struct CommitIndetLog(Arc<AtomicBool>);

impl EventLog for CommitIndetLog {
    fn create_run(&self, _: &str, _: &serde_json::Value) -> Result<(), StoreError> {
        self.0.store(false, Ordering::SeqCst);
        Err(StoreError::CommitIndeterminate(
            "timeout reading COMMIT".into(),
        ))
    }
    fn create_run_with_events(
        &self,
        _: &str,
        _: &serde_json::Value,
        _: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), StoreError> {
        Ok(())
    }
    fn append_envelopes(
        &self,
        _: &str,
        _: (u64, &str),
        _: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), StoreError> {
        Ok(())
    }
    fn import_run_stream(
        &self,
        _: &str,
        _: &serde_json::Value,
        _: &[brokkr_core::envelope::EventEnvelope],
    ) -> Result<(), StoreError> {
        Ok(())
    }
    fn head(&self, _: &str) -> Result<(u64, String), StoreError> {
        Ok((0, String::new()))
    }
    fn read_stream(
        &self,
        _: &str,
        _: u64,
    ) -> Result<Vec<brokkr_core::envelope::EventEnvelope>, StoreError> {
        Ok(vec![])
    }
    fn manifest(&self, _: &str) -> Result<serde_json::Value, StoreError> {
        Ok(serde_json::json!({}))
    }
    fn list_run_ids(&self) -> Result<Vec<String>, StoreError> {
        Ok(vec![])
    }
}

/// High 5 (split SessionPorts refusal), High 6 (CreateRunWithEventsFenced
/// co-guard refusal when session lacks hook), and Medium 4 (typed error
/// dispatch catches nested `ProjectionLag(LockLost)` and `CommitIndeterminate`).
#[test]
fn split_session_ports_refuse_unguarded_writes_and_typed_faults_invalidate_proofs() {
    use brokkr_store::ports::{OwnedSqlitePorts, SessionPorts};

    use super::proof::Request;
    use crate::server::http::Status;
    use crate::server::Server;

    let base_dir = tempfile::tempdir().unwrap();
    let base_path = base_dir.path().join("forge.db");
    let base_ports = OwnedSqlitePorts::new(brokkr_store::Store::open(&base_path).unwrap());
    let server = Server::new(base_ports, config()).unwrap();
    let tok = Some(super::secret(Scope::Worker).into_bytes());

    // Split SessionPorts with coordination only (like colocated=false PG):
    // Log and Projection writes must refuse rather than falling back to base.
    let coord_only = SessionPorts {
        event_log: None,
        projections: None,
        coordination: Some(Box::new(FaultCoord::lock_lost(Arc::new(AtomicBool::new(
            true,
        ))))),
    };
    let (split_proof, _) = server.insert_lock_for_test(
        LockSubject::Run("run-split".into()),
        PortLock::with_session(|| {}, || true, coord_only),
    );
    let (status, _) = whole(
        server.answer_proved(&Request {
            path: "/v1/event-log/create-run".into(),
            token: tok.clone(),
            locks: vec![&split_proof],
            body: serde_json::to_vec(&crate::body::ManifestReq {
                run_id: "run-split".into(),
                manifest: super::manifest("split"),
            })
            .unwrap(),
        }),
    );
    assert_eq!(status, Status::Conflict);
    let (status, _) = whole(
        server.answer_proved(&Request {
            path: "/v1/projection/apply-envelopes".into(),
            token: tok.clone(),
            locks: vec![&split_proof],
            body: serde_json::to_vec(&crate::body::ApplyReq {
                run_id: "run-split".into(),
                manifest: Some(super::manifest("split")),
                envelopes: vec![],
            })
            .unwrap(),
        }),
    );
    assert_eq!(status, Status::Conflict);
    // CreateRunWithEventsFenced on a split session lacking event_log refuses too.
    let (status, _) = whole(
        server.answer_proved(&Request {
            path: "/v1/event-log/create-run-with-events-fenced".into(),
            token: tok.clone(),
            locks: vec![&split_proof],
            body: serde_json::to_vec(&crate::body::FencedCreateReq {
                stream: crate::body::StreamReq {
                    run_id: "run-split".into(),
                    manifest: super::manifest("split"),
                    envelopes: vec![],
                },
                lease: crate::body::LeaseReq {
                    entry: 1,
                    worker: "w1".into(),
                    generation: 1,
                },
            })
            .unwrap(),
        }),
    );
    assert_eq!(status, Status::Conflict);
    assert_projection_rebuild_refuses_split_session(&server, &split_proof);
    // Read ops targeting `run-split` on the split session still reach base (not refused as writes).
    let (status, body) = whole(
        server.answer_proved(&Request {
            path: "/v1/event-log/run-metadata".into(),
            token: tok.clone(),
            locks: vec![&split_proof],
            body: serde_json::to_vec(&crate::body::RunReq {
                run_id: "run-split".into(),
            })
            .unwrap(),
        }),
    );
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<crate::wire::WireError>(&body).unwrap(),
        crate::wire::WireError::from(brokkr_store::StoreError::RunNotFound("run-split".into()))
    );
    let base_ro = OwnedSqlitePorts::new(brokkr_store::Store::open_read_only(&base_path).unwrap());
    assert!(matches!(
        EventLog::head(&base_ro, "run-split"),
        Err(StoreError::RunNotFound(_))
    ));
}

fn assert_projection_rebuild_refuses_split_session(
    server: &crate::server::Server<brokkr_store::ports::OwnedSqlitePorts>,
    proof: &crate::body::LockProof,
) {
    use super::proof::Request;
    use crate::server::http::Status;
    use crate::wire::WireError;

    for (locks, expected) in [
        (
            vec![proof],
            WireError::from(brokkr_store::StoreError::SplitSessionUnsupported),
        ),
        (
            vec![],
            WireError::from(brokkr_store::StoreError::RunLockHeld),
        ),
    ] {
        let (status, body) = whole(server.answer_proved(&Request {
            path: "/v1/projection/rebuild-from".into(),
            token: Some(super::secret(Scope::Admin).into_bytes()),
            locks,
            body: br#"{"shipped":{"runs":[]}}"#.to_vec(),
        }));
        assert_eq!(status, Status::Conflict);
        assert_eq!(serde_json::from_str::<WireError>(&body).unwrap(), expected);
    }
}

/// Split `SessionPorts` lacking `coordination` refuses coordination writes
/// while still permitting coordination read ops.
#[test]
fn split_session_without_coordination_refuses_writes_and_allows_reads() {
    use brokkr_store::ports::{OwnedSqlitePorts, SessionPorts};

    use super::proof::Request;
    use crate::server::http::Status;
    use crate::server::Server;

    let base_dir = tempfile::tempdir().unwrap();
    let server = Server::new(
        OwnedSqlitePorts::new(
            brokkr_store::Store::open(&base_dir.path().join("forge.db")).unwrap(),
        ),
        config(),
    )
    .unwrap();
    let tok = Some(super::secret(Scope::Worker).into_bytes());
    let no_coord = SessionPorts {
        event_log: Some(Box::new(DeadSessionLog(Arc::new(AtomicBool::new(true))))),
        projections: None,
        coordination: None,
    };
    let (no_coord_proof, _) = server.insert_lock_for_test(
        LockSubject::CooldownAppend,
        PortLock::with_session(|| {}, || true, no_coord),
    );
    let (status, _) = whole(
        server.answer_proved(&Request {
            path: "/v1/cooldown/mark-pending".into(),
            token: tok.clone(),
            locks: vec![&no_coord_proof],
            body: serde_json::to_vec(&crate::body::MarkReq {
                run_id: "run-split".into(),
                seq: 1,
            })
            .unwrap(),
        }),
    );
    assert_eq!(status, Status::Conflict);

    // Coordination read op (`effect-lifts`) on a session lacking coordination passes.
    let (no_coord_run_proof, _) = server.insert_lock_for_test(
        LockSubject::Run("run-split".into()),
        PortLock::with_session(
            || {},
            || true,
            SessionPorts {
                event_log: Some(Box::new(DeadSessionLog(Arc::new(AtomicBool::new(true))))),
                projections: None,
                coordination: None,
            },
        ),
    );
    let (status, _) = whole(
        server.answer_proved(&Request {
            path: "/v1/lift/effect-lifts".into(),
            token: tok.clone(),
            locks: vec![&no_coord_run_proof],
            body: serde_json::to_vec(&crate::body::EffectReq {
                run_id: "run-split".into(),
                effect_id: "e1".into(),
            })
            .unwrap(),
        }),
    );
    assert_eq!(status, Status::Ok);
}

/// High 6: `CreateRunWithEventsFenced` routes through a run session when alone
/// and refuses fail-closed when both run and dispatch locks are held without a
/// co-guard hook.
#[test]
fn fenced_create_co_guard_refuses_session_without_hook() {
    use brokkr_store::ports::OwnedSqlitePorts;

    use super::proof::Request;
    use crate::server::http::Status;
    use crate::server::Server;

    let base_dir = tempfile::tempdir().unwrap();
    let base_path = base_dir.path().join("forge.db");
    let server = Server::new(
        OwnedSqlitePorts::new(brokkr_store::Store::open(&base_path).unwrap()),
        config(),
    )
    .unwrap();
    let tok = Some(super::secret(Scope::Worker).into_bytes());

    let run_dir = tempfile::tempdir().unwrap();
    let (run_no_hook, _) = server.insert_lock_for_test(
        LockSubject::Run("run-no-hook".into()),
        PortLock::with_session(|| {}, || true, sqlite_session_ports(&run_dir, "nh", None)),
    );
    // Run-session-only fenced create (peer_probe == None) routes cleanly through run_session.
    let (status, _) = whole(
        server.answer_proved(&Request {
            path: "/v1/event-log/create-run-with-events-fenced".into(),
            token: tok.clone(),
            locks: vec![&run_no_hook],
            body: serde_json::to_vec(&crate::body::FencedCreateReq {
                stream: crate::body::StreamReq {
                    run_id: "run-no-hook".into(),
                    manifest: super::manifest("nh"),
                    envelopes: vec![],
                },
                lease: crate::body::LeaseReq {
                    entry: 1,
                    worker: "w1".into(),
                    generation: 1,
                },
            })
            .unwrap(),
        }),
    );
    assert_eq!(status, Status::Ok);

    // Dispatch-session + checked non-session run lock also requires co-guard hook.
    let disp_dir = tempfile::tempdir().unwrap();
    let (disp_no_hook, _) = server.insert_lock_for_test(
        LockSubject::Dispatch,
        PortLock::with_session(|| {}, || true, sqlite_session_ports(&disp_dir, "dnh", None)),
    );
    let (run_checked_only, _) =
        server.insert_checked_lock_for_test(LockSubject::Run("run-disp-co".into()), || true);
    let (status, _) = whole(
        server.answer_proved(&Request {
            path: "/v1/event-log/create-run-with-events-fenced".into(),
            token: tok.clone(),
            locks: vec![&disp_no_hook, &run_checked_only],
            body: serde_json::to_vec(&crate::body::FencedCreateReq {
                stream: crate::body::StreamReq {
                    run_id: "run-disp-co".into(),
                    manifest: super::manifest("dco"),
                    envelopes: vec![],
                },
                lease: crate::body::LeaseReq {
                    entry: 1,
                    worker: "w1".into(),
                    generation: 1,
                },
            })
            .unwrap(),
        }),
    );
    assert_eq!(status, Status::Conflict);

    let (disp_checked, _) =
        server.insert_checked_dispatch_for_test(Arc::new(AtomicBool::new(true)));
    let (status, _) = whole(
        server.answer_proved(&Request {
            path: "/v1/event-log/create-run-with-events-fenced".into(),
            token: tok.clone(),
            locks: vec![&disp_checked, &run_no_hook],
            body: serde_json::to_vec(&crate::body::FencedCreateReq {
                stream: crate::body::StreamReq {
                    run_id: "run-no-hook".into(),
                    manifest: super::manifest("nh"),
                    envelopes: vec![],
                },
                lease: crate::body::LeaseReq {
                    entry: 1,
                    worker: "w1".into(),
                    generation: 1,
                },
            })
            .unwrap(),
        }),
    );
    assert_eq!(status, Status::Conflict);
}

/// Medium 4: nested `ProjectionLag { source: LockLost }` and
/// `CommitIndeterminate` eagerly invalidate the proof via typed matching.
#[test]
fn typed_nested_lock_lost_and_commit_indeterminate_invalidate_proofs() {
    use brokkr_store::ports::{OwnedSqlitePorts, SessionPorts};

    use super::proof::Request;
    use crate::server::http::Status;
    use crate::server::Server;
    use crate::wire::WireError;

    let base_dir = tempfile::tempdir().unwrap();
    let base_path = base_dir.path().join("forge.db");
    let server = Server::new(
        OwnedSqlitePorts::new(brokkr_store::Store::open(&base_path).unwrap()),
        config(),
    )
    .unwrap();
    let tok = Some(super::secret(Scope::Worker).into_bytes());
    let nested_alive = Arc::new(AtomicBool::new(true));
    let nested_check = Arc::clone(&nested_alive);
    let (nested_proof, nested_closed) = server.insert_lock_for_test(
        LockSubject::Run("run-nested".into()),
        PortLock::with_session(
            || {},
            move || nested_check.load(Ordering::SeqCst),
            SessionPorts {
                event_log: None,
                projections: Some(Box::new(NestedLockLostProj(Arc::clone(&nested_alive)))),
                coordination: None,
            },
        ),
    );
    let (status, _) = whole(
        server.answer_proved(&Request {
            path: "/v1/projection/apply-envelopes".into(),
            token: tok.clone(),
            locks: vec![&nested_proof],
            body: serde_json::to_vec(&crate::body::ApplyReq {
                run_id: "run-nested".into(),
                manifest: None,
                envelopes: vec![],
            })
            .unwrap(),
        }),
    );
    assert_eq!(status, Status::Conflict);
    assert!(nested_closed.load(Ordering::SeqCst));
    assert!(!server.has_active_proof_for_test(&nested_proof));

    let indet_alive = Arc::new(AtomicBool::new(true));
    let indet_check = Arc::clone(&indet_alive);
    let (indet_proof, indet_closed) = server.insert_lock_for_test(
        LockSubject::Run("run-indet".into()),
        PortLock::with_session(
            || {},
            move || indet_check.load(Ordering::SeqCst),
            SessionPorts {
                event_log: Some(Box::new(CommitIndetLog(Arc::clone(&indet_alive)))),
                projections: None,
                coordination: None,
            },
        ),
    );
    let (status, body) = whole(
        server.answer_proved(&Request {
            path: "/v1/event-log/create-run".into(),
            token: tok,
            locks: vec![&indet_proof],
            body: serde_json::to_vec(&crate::body::ManifestReq {
                run_id: "run-indet".into(),
                manifest: super::manifest("indet"),
            })
            .unwrap(),
        }),
    );
    assert_eq!(status, Status::Conflict);
    let wire = serde_json::from_str::<WireError>(&body).unwrap();
    assert_eq!(
        wire,
        WireError::from(brokkr_store::StoreError::CommitIndeterminate(
            "timeout reading COMMIT".into()
        ))
    );
    assert!(matches!(
        wire.into_store("create-run"),
        StoreError::CommitIndeterminate(ref msg) if msg == "timeout reading COMMIT"
    ));
    assert!(indet_closed.load(Ordering::SeqCst));
    assert!(!server.has_active_proof_for_test(&indet_proof));
}

/// High 7: once the server's dispatch guard is lost (or dies), a proofless
/// `DispatchHold` must be refused with `LockLost` and must never fall back to
/// the base coordination port.
#[test]
fn proofless_dispatch_hold_is_refused_once_dispatch_guard_is_lost() {
    use brokkr_store::ports::OwnedSqlitePorts;

    use super::proof::Request;
    use crate::server::http::Status;
    use crate::server::Server;
    use crate::wire::WireError;

    let base_dir = tempfile::tempdir().unwrap();
    let base_path = base_dir.path().join("forge.db");
    let base_ports = OwnedSqlitePorts::new(brokkr_store::Store::open(&base_path).unwrap());
    let checks_left = Arc::new(std::sync::atomic::AtomicUsize::new(2));
    let check = Arc::clone(&checks_left);
    let guard = PortLock::checked(
        || {},
        move || {
            check
                .fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
                .is_ok()
        },
    );
    let tokens = crate::TokenDigests::new(&config().tokens).unwrap();
    let server = Server::for_journal(
        base_ports,
        |p| crate::Ports {
            event_log: p,
            projections: p,
            coordination: p,
        },
        tokens,
        guard,
        |p, run_id| p.try_lock_run(run_id),
    )
    .unwrap();
    let tok = Some(super::secret(Scope::Worker).into_bytes());

    let (status, _) = whole(server.answer_proved(&Request {
        path: "/v1/queue/dispatch-hold".into(),
        token: tok.clone(),
        locks: vec![],
        body: br#"{"pid":10}"#.to_vec(),
    }));
    assert_eq!(status, Status::Ok);

    // The preflight passes. The check made by SQLite at commit loses the guard.
    checks_left.store(1, Ordering::SeqCst);
    for pid in [11u32, 12u32] {
        let (status, body) = whole(server.answer_proved(&Request {
            path: "/v1/queue/dispatch-hold".into(),
            token: tok.clone(),
            locks: vec![],
            body: serde_json::to_vec(&crate::body::PidReq { pid }).unwrap(),
        }));
        assert_eq!(status, Status::Conflict);
        assert_eq!(
            serde_json::from_str::<WireError>(&body).unwrap(),
            WireError::lock_lost()
        );
    }
    let base_ro = OwnedSqlitePorts::new(brokkr_store::Store::open_read_only(&base_path).unwrap());
    assert_eq!(
        CoordinationStore::dispatch_holder(&base_ro)
            .unwrap()
            .map(|(g, pid, _)| (g, pid)),
        Some((brokkr_store::Generation(1), 10)),
        "lost dispatch guard must never write a new holder generation to base"
    );
    let (status, _) = whole(server.answer_proved(&Request {
        path: "/v1/event-log/list-run-ids".into(),
        token: tok,
        locks: vec![],
        body: b"{}".to_vec(),
    }));
    assert_eq!(status, Status::Ok);
}

fn adopt_req_body(entry: i64, generation: i64, expected_lease: &str) -> Vec<u8> {
    serde_json::to_vec(&crate::body::AdoptReq {
        step: crate::body::StepReq {
            lease: crate::body::LeaseReq {
                entry,
                worker: "w2".into(),
                generation,
            },
            reason: "adopt".into(),
        },
        expected_lease: expected_lease.into(),
        pin: None,
    })
    .unwrap()
}

/// High 8 (`resolve_subjects` fails closed on read errors), High 9 (`AdoptPort`
/// scoped by claimed entry's linked run), and Medium 2 (`SyncPending` scoped by
/// actual pending markers).
#[test]
fn adopt_port_sync_pending_and_resolve_subjects_read_errors_enforce_touch_only_scoping() {
    use brokkr_store::ports::{ClaimRequest, Judgement};
    use brokkr_store::NewEntry;

    use super::proof::Request;
    use crate::server::http::Status;
    use crate::server::Server;
    use crate::wire::WireError;

    let local = super::Local::new();
    let gen = local.ports.dispatch_hold(1).unwrap();
    let entry_id = local
        .ports
        .enqueue(
            &NewEntry {
                payload: "p",
                priority: 0,
                waits: &[],
            },
            "2026-12-13T00:00:00Z",
        )
        .unwrap();
    let _ = local
        .ports
        .claim_next_checked(
            &ClaimRequest {
                worker: "w1",
                generation: gen,
                now: "2026-12-13T00:00:00Z",
            },
            &mut |_| Judgement::Admit,
            &mut |_| Ok(()),
        )
        .unwrap();
    local
        .ports
        .create_run("run-a", &super::manifest("a"))
        .unwrap();
    local
        .ports
        .queue_link_port(entry_id, "w1", gen, "run-a", "link")
        .unwrap();
    local
        .ports
        .create_run("run-b", &super::manifest("b"))
        .unwrap();
    local.ports.mark_cooldown_pending("run-b", 1).unwrap();

    let server = Server::new(local.ports, config()).unwrap();
    let tok = Some(super::secret(Scope::Worker).into_bytes());

    let lost_a = server
        .insert_checked_lock_for_test(LockSubject::Run("run-a".into()), || false)
        .0;
    let lost_b = server
        .insert_checked_lock_for_test(LockSubject::Run("run-b".into()), || false)
        .0;
    let lost_cd = server
        .insert_checked_lock_for_test(LockSubject::CooldownAppend, || false)
        .0;

    let expected_lease = brokkr_store::ports::lease_text("w1", gen);
    let adopt_body = |id: i64| adopt_req_body(id, gen.0, &expected_lease);
    let (status, body) = whole(server.answer_proved(&Request {
        path: "/v1/queue/adopt-port".into(),
        token: tok.clone(),
        locks: vec![&lost_a],
        body: adopt_body(entry_id.0),
    }));
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&body).unwrap(),
        WireError::lock_lost()
    );
    let (status, _) = whole(server.answer_proved(&Request {
        path: "/v1/queue/adopt-port".into(),
        token: tok.clone(),
        locks: vec![&lost_b],
        body: adopt_body(entry_id.0),
    }));
    assert_eq!(status, Status::Ok);
    let (status, body) = whole(server.answer_proved(&Request {
        path: "/v1/queue/adopt-port".into(),
        token: tok.clone(),
        locks: vec![&lost_a],
        body: adopt_body(999),
    }));
    assert_eq!(status, Status::Conflict);
    assert_ne!(
        serde_json::from_str::<WireError>(&body).unwrap(),
        WireError::lock_lost(),
        "unknown entry should reach the backend rather than failing as LockLost"
    );

    assert_spawn_refuses_missing_dispatch_session(&server, &tok, entry_id, gen);
    assert_sync_pending_touch_only(&server, &tok, lost_a, lost_b, lost_cd);
}

fn assert_spawn_refuses_missing_dispatch_session(
    server: &crate::server::Server<brokkr_store::ports::OwnedSqlitePorts>,
    tok: &Option<Vec<u8>>,
    entry: brokkr_store::EntryId,
    generation: brokkr_store::Generation,
) {
    use super::proof::Request;
    use crate::server::http::Status;
    use crate::wire::WireError;

    let session_dir = tempfile::tempdir().unwrap();
    let (live_run, _) = server.insert_lock_for_test(
        LockSubject::Run("run-a".into()),
        PortLock::with_session(
            || {},
            || true,
            sqlite_session_ports(&session_dir, "run", None),
        ),
    );
    let (status, body) = whole(
        server.answer_proved(&Request {
            path: "/v1/queue/spawn-port".into(),
            token: tok.clone(),
            locks: vec![&live_run],
            body: serde_json::to_vec(&crate::body::SpawnReq {
                step: crate::body::StepReq {
                    lease: crate::body::LeaseReq {
                        entry: entry.0,
                        worker: "w2".into(),
                        generation: generation.0,
                    },
                    reason: "spawn".into(),
                },
                pin: None,
            })
            .unwrap(),
        }),
    );
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&body).unwrap(),
        WireError::from(brokkr_store::StoreError::SplitSessionUnsupported)
    );
}

fn assert_sync_pending_touch_only(
    server: &crate::server::Server<brokkr_store::ports::OwnedSqlitePorts>,
    tok: &Option<Vec<u8>>,
    lost_a: crate::body::LockProof,
    lost_b: crate::body::LockProof,
    lost_cd: crate::body::LockProof,
) {
    use super::proof::Request;
    use crate::server::http::Status;
    use crate::wire::WireError;
    let sync_all = br#"{"scope":"all"}"#.to_vec();
    for (proof, name) in [(lost_b, "run-b"), (lost_cd, "cooldown")] {
        let (status, body) = whole(server.answer_proved(&Request {
            path: "/v1/cooldown/sync-pending".into(),
            token: tok.clone(),
            locks: vec![&proof],
            body: sync_all.clone(),
        }));
        assert_eq!(status, Status::Conflict, "must refuse lost {name}");
        assert_eq!(
            serde_json::from_str::<WireError>(&body).unwrap(),
            WireError::lock_lost()
        );
    }
    let (status, _) = whole(server.answer_proved(&Request {
        path: "/v1/cooldown/sync-pending".into(),
        token: tok.clone(),
        locks: vec![&lost_a],
        body: sync_all,
    }));
    assert_eq!(status, Status::Ok);
}

/// High 8: read errors in `resolve_subjects` must refuse with a typed error
/// rather than narrowing subjects.
#[test]
fn resolve_subjects_read_errors_fail_closed_with_typed_error() {
    use super::proof::Request;
    use crate::server::http::Status;
    use crate::server::Server;
    use crate::wire::WireError;

    let tok = Some(super::secret(Scope::Worker).into_bytes());
    let adopt_body = |id: i64| adopt_req_body(id, 1, "w1#1");
    let local_err = super::Local::new();
    let err_server = Server::with_ports(
        (local_err.ports, FaultCoord(CoordFault::ReadErr)),
        |(base, bad)| crate::Ports {
            event_log: base,
            projections: base,
            coordination: bad,
        },
        config(),
    )
    .unwrap();
    let lost_err_a = err_server
        .insert_checked_lock_for_test(LockSubject::Run("run-a".into()), || false)
        .0;
    let spawn_body = serde_json::to_vec(&crate::body::SpawnReq {
        step: crate::body::StepReq {
            lease: crate::body::LeaseReq {
                entry: 1,
                worker: "w1".into(),
                generation: 1,
            },
            reason: "spawn".into(),
        },
        pin: None,
    })
    .unwrap();
    for (path, body) in [
        ("/v1/queue/spawn-port", spawn_body),
        ("/v1/queue/adopt-port", adopt_body(1)),
        ("/v1/cooldown/sync-pending", br#"{"scope":"all"}"#.to_vec()),
    ] {
        let (status, resp) = whole(err_server.answer_proved(&Request {
            path: path.into(),
            token: tok.clone(),
            locks: vec![&lost_err_a],
            body,
        }));
        assert_eq!(status, Status::Conflict, "read error must refuse {path}");
        assert!(
            matches!(
                serde_json::from_str::<WireError>(&resp).unwrap().into_store("op"),
                ref err if matches!(super::http_refusal(err), Some(crate::HttpStoreError::Remote { message, .. }) if message.contains("transient read fault"))
            ),
            "unexpected reply for {path}: {resp}"
        );
    }

    let (malformed, _) = whole(err_server.answer_proved(&Request {
        path: "/v1/cooldown/sync-pending".into(),
        token: tok.clone(),
        locks: vec![&lost_err_a],
        body: br#"{"unknown":true}"#.to_vec(),
    }));
    assert_eq!(malformed, Status::BadRequest);

    // Proofless LockLost from backend with subjects == None still returns LockLost cleanly.
    let local_ll = super::Local::new();
    let ll_server = Server::with_ports(
        (
            local_ll.ports,
            FaultCoord::lock_lost(Arc::new(AtomicBool::new(true))),
        ),
        |(base, bad)| crate::Ports {
            event_log: base,
            projections: base,
            coordination: bad,
        },
        config(),
    )
    .unwrap();
    let (status, resp) = whole(ll_server.answer_proved(&Request {
        path: "/v1/queue/dispatch-hold".into(),
        token: tok,
        locks: vec![],
        body: br#"{"pid":1}"#.to_vec(),
    }));
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&resp).unwrap(),
        WireError::lock_lost()
    );
}

#[test]
fn sync_pending_leaves_runs_added_after_subject_resolution() {
    use super::proof::Request;
    use crate::server::http::Status;
    use crate::server::Server;
    use brokkr_store::ports::OwnedSqlitePorts;

    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("forge.db");
    let local = OwnedSqlitePorts::new(brokkr_store::Store::open(&path).unwrap());
    for run in ["existing", "racing"] {
        local.create_run(run, &super::manifest(run)).unwrap();
    }
    local.mark_cooldown_pending("existing", 1).unwrap();
    let server = Server::new(local, config()).unwrap();
    let racing = server
        .insert_checked_lock_for_test(LockSubject::Run("racing".into()), || false)
        .0;
    let writer_path = path.clone();
    let existing = server
        .insert_checked_lock_for_test(LockSubject::Run("existing".into()), move || {
            let writer = OwnedSqlitePorts::new(brokkr_store::Store::open(&writer_path).unwrap());
            writer
                .mark_cooldown_pending_writer("racing", 1, "writer")
                .unwrap();
            true
        })
        .0;
    let (status, body) = whole(server.answer_proved(&Request {
        path: "/v1/cooldown/sync-pending".into(),
        token: Some(super::secret(Scope::Worker).into_bytes()),
        locks: vec![&racing, &existing],
        body: br#"{"scope":"all"}"#.to_vec(),
    }));
    assert_eq!((status, body.as_str()), (Status::Ok, "0"));
    let reader = OwnedSqlitePorts::new(brokkr_store::Store::open(&path).unwrap());
    assert_eq!(
        reader.pending_cooldown_runs().unwrap(),
        vec![("existing".to_string(), 1), ("racing".to_string(), 1)]
    );
}

pub(super) fn claim_launching_on(
    enqueuer: &dyn CoordinationStore,
    claimer: &dyn CoordinationStore,
    gen: brokkr_store::Generation,
    payload: &str,
    ts: &str,
) -> brokkr_store::EntryId {
    use brokkr_store::ports::{ClaimOutcome, ClaimRequest, Judgement};
    let entry = enqueuer
        .enqueue(
            &brokkr_store::NewEntry {
                payload,
                priority: 0,
                waits: &[],
            },
            ts,
        )
        .unwrap();
    let claimed = claimer
        .claim_next(
            &ClaimRequest {
                worker: "w1",
                generation: gen,
                now: ts,
            },
            &mut |_| Judgement::Admit,
        )
        .unwrap();
    assert!(matches!(claimed, ClaimOutcome::Claimed(c) if c.id == entry));
    entry
}

fn claim_launching_sqlite(
    db_path: &std::path::Path,
    gen: brokkr_store::Generation,
    payload: &str,
    ts: &str,
) -> brokkr_store::EntryId {
    let side =
        brokkr_store::ports::OwnedSqlitePorts::new(brokkr_store::Store::open(db_path).unwrap());
    claim_launching_on(&side, &side, gen, payload, ts)
}

#[test]
fn adopt_and_spawn_port_refuse_when_link_port_commits_between_resolution_and_write_sqlite() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use brokkr_store::ports::{CoordinationStore, EventLog, OwnedSqlitePorts};
    use brokkr_store::{QueueRefusal, StoreError};

    use super::proof::Request;
    use crate::server::http::Status;
    use crate::server::Server;
    use crate::wire::WireError;

    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("forge.db");
    let local = OwnedSqlitePorts::new(brokkr_store::Store::open(&db_path).unwrap());
    for run in ["run-a", "run-b"] {
        local.create_run(run, &super::manifest(run)).unwrap();
    }
    let gen1 = local.dispatch_hold(10).unwrap();
    let adopt_entry = claim_launching_sqlite(&db_path, gen1, "adopt-race", "2026-12-14T00:00:00Z");

    let server = Server::new(local, config()).unwrap();
    let (lost_a, _) =
        server.insert_checked_lock_for_test(LockSubject::Run("run-a".into()), || false);
    let (lost_b, _) =
        server.insert_checked_lock_for_test(LockSubject::Run("run-b".into()), || false);
    let link_once = |entry: brokkr_store::EntryId, run: &'static str| {
        let linked = Arc::new(AtomicBool::new(false));
        let linked_cb = Arc::clone(&linked);
        let path = db_path.clone();
        let (proof, _) = server.insert_checked_lock_for_test(LockSubject::Dispatch, move || {
            if !linked_cb.swap(true, Ordering::SeqCst) {
                let side = OwnedSqlitePorts::new(brokkr_store::Store::open(&path).unwrap());
                side.queue_link_port(entry, "w1", gen1, run, "concurrent link")
                    .unwrap();
            }
            true
        });
        (proof, linked)
    };
    let expected = WireError::from(StoreError::Queue(QueueRefusal::Superseded(gen1)));

    let (dispatch_adopt, linked_adopt) = link_once(adopt_entry, "run-a");
    let adopt_body = serde_json::to_vec(&crate::body::AdoptReq {
        step: crate::body::StepReq {
            lease: crate::body::LeaseReq {
                entry: adopt_entry.0,
                worker: "w2".into(),
                generation: gen1.0,
            },
            reason: "adopt".into(),
        },
        expected_lease: format!("{}:w1", gen1.0),
        pin: None,
    })
    .unwrap();
    let (status, body) = whole(server.answer_proved(&Request {
        path: "/v1/queue/adopt-port".into(),
        token: Some(super::secret(Scope::Worker).into_bytes()),
        locks: vec![&dispatch_adopt, &lost_a],
        body: adopt_body,
    }));
    assert_eq!(status, Status::Conflict, "body: {body}");
    assert_eq!(serde_json::from_str::<WireError>(&body).unwrap(), expected);
    assert!(linked_adopt.load(Ordering::SeqCst));
    let reader = OwnedSqlitePorts::new(brokkr_store::Store::open(&db_path).unwrap());
    assert_eq!(
        reader.queue_entry_claim_lease(adopt_entry).unwrap(),
        Some((format!("{}:w1", gen1.0), gen1))
    );

    let spawn_entry = claim_launching_sqlite(&db_path, gen1, "spawn-race", "2026-12-14T00:00:02Z");
    let (dispatch_spawn, linked_spawn) = link_once(spawn_entry, "run-b");
    let spawn_body = serde_json::to_vec(&crate::body::SpawnReq {
        step: crate::body::StepReq {
            lease: crate::body::LeaseReq {
                entry: spawn_entry.0,
                worker: "w1".into(),
                generation: gen1.0,
            },
            reason: "spawn".into(),
        },
        pin: None,
    })
    .unwrap();
    let (status, body) = whole(server.answer_proved(&Request {
        path: "/v1/queue/spawn-port".into(),
        token: Some(super::secret(Scope::Worker).into_bytes()),
        locks: vec![&dispatch_spawn, &lost_b],
        body: spawn_body,
    }));
    assert_eq!(status, Status::Conflict, "body: {body}");
    assert_eq!(serde_json::from_str::<WireError>(&body).unwrap(), expected);
    assert!(linked_spawn.load(Ordering::SeqCst));
    assert!(!reader.queue_entry_spawned(spawn_entry).unwrap());
}

#[test]
fn rebuild_and_sync_distinguish_held_run_lock_and_multiple_run_sessions() {
    use brokkr_store::ports::{CoordinationStore, EventLog, OwnedSqlitePorts, PortLock};

    use super::proof::Request;
    use crate::server::http::Status;
    use crate::server::Server;
    use crate::wire::WireError;

    let base_dir = tempfile::tempdir().unwrap();
    let local = OwnedSqlitePorts::new(
        brokkr_store::Store::open(&base_dir.path().join("forge.db")).unwrap(),
    );
    for run in ["run-a", "run-b"] {
        local.create_run(run, &super::manifest(run)).unwrap();
        local.mark_cooldown_pending(run, 1).unwrap();
    }
    let server = Server::new(local, config()).unwrap();
    let sess_dir = tempfile::tempdir().unwrap();
    let (proof_a, _) = server.insert_lock_for_test(
        LockSubject::Run("run-a".into()),
        PortLock::with_session(|| {}, || true, sqlite_session_ports(&sess_dir, "a", None)),
    );

    // Another client holds run-a -> proofless rebuild refuses with RunLockHeld.
    let (status, body) = whole(server.answer_proved(&Request {
        path: "/v1/projection/rebuild-from".into(),
        token: Some(super::secret(Scope::Admin).into_bytes()),
        locks: vec![],
        body: br#"{"shipped":{"runs":[]}}"#.to_vec(),
    }));
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&body).unwrap(),
        WireError::from(brokkr_store::StoreError::RunLockHeld)
    );

    // Two presented run sessions -> rebuild and SyncPending refuse with MultipleRunSessions.
    let (proof_b, _) = server.insert_lock_for_test(
        LockSubject::Run("run-b".into()),
        PortLock::with_session(|| {}, || true, sqlite_session_ports(&sess_dir, "b", None)),
    );
    for (path, scope, req_body) in [
        (
            "/v1/projection/rebuild-from",
            Scope::Admin,
            br#"{"shipped":{"runs":[]}}"#.as_slice(),
        ),
        (
            "/v1/cooldown/sync-pending",
            Scope::Worker,
            br#"{"scope":"all"}"#.as_slice(),
        ),
    ] {
        let (status, body) = whole(server.answer_proved(&Request {
            path: path.into(),
            token: Some(super::secret(scope).into_bytes()),
            locks: vec![&proof_a, &proof_b],
            body: req_body.to_vec(),
        }));
        assert_eq!(status, Status::Conflict, "path={path} body={body}");
        assert_eq!(
            serde_json::from_str::<WireError>(&body).unwrap(),
            WireError::from(brokkr_store::StoreError::MultipleRunSessions)
        );
    }
}

struct SyncSessionBackend {
    ports: brokkr_store::ports::OwnedSqlitePorts,
    db_path: std::path::PathBuf,
}

fn sync_session_ports(b: &SyncSessionBackend) -> crate::Ports<'_> {
    crate::Ports {
        event_log: &b.ports,
        projections: &b.ports,
        coordination: &b.ports,
    }
}

fn sync_session_run_lock(
    b: &SyncSessionBackend,
    _run_id: &str,
) -> Result<PortLockOutcome, StoreError> {
    use brokkr_store::ports::{OwnedSqlitePorts, SessionPorts};

    let open = || OwnedSqlitePorts::new(brokkr_store::Store::open(&b.db_path).unwrap());
    Ok(PortLockOutcome::Acquired(PortLock::with_session(
        || {},
        || true,
        SessionPorts {
            event_log: Some(Box::new(open())),
            projections: Some(Box::new(open())),
            coordination: Some(Box::new(open())),
        },
    )))
}

fn seed_sync_session_served(
    body_max: usize,
    writer: &str,
) -> (
    tempfile::TempDir,
    std::path::PathBuf,
    super::Served,
    [String; 3],
) {
    use brokkr_store::ports::OwnedSqlitePorts;

    use crate::server::Server;

    // With both proofs, [run_a] is 228 bytes and [run_a, run_b] 236.
    // The 228-byte limit therefore splits into [[run_a], [run_b, run_c]].
    let runs = [
        format!("run-{}", "a".repeat(32)),
        "run-b".to_string(),
        "run-c".to_string(),
    ];
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("forge.db");
    let ports = OwnedSqlitePorts::new(brokkr_store::Store::open(&db_path).unwrap());
    for run in &runs {
        let m = super::manifest(run);
        let ev = super::started(run, &m);
        ports.create_run_with_events(run, &m, &[ev]).unwrap();
        ports.mark_cooldown_pending_writer(run, 1, writer).unwrap();
    }
    let server = Server::with_ports(
        SyncSessionBackend {
            ports,
            db_path: db_path.clone(),
        },
        sync_session_ports,
        config().with_body_max(body_max).unwrap(),
    )
    .unwrap()
    .with_run_lock_for_test(sync_session_run_lock);
    let served = super::Served::from_server(server, db_path.clone());
    (dir, db_path, served, runs)
}

fn assert_session_preflight_blocks_until_second_lock_drops(
    client: &crate::HttpStore,
    db_path: &std::path::Path,
    runs: &[String; 3],
) {
    use brokkr_store::ports::OwnedSqlitePorts;

    let _lock_b = match client.try_lock_run(&runs[1]).unwrap() {
        PortLockOutcome::Acquired(lock) => lock,
        other => panic!("expected lock_b acquired, got {other:?}"),
    };
    let lock_c = match client.try_lock_run(&runs[2]).unwrap() {
        PortLockOutcome::Acquired(lock) => lock,
        other => panic!("expected lock_c acquired, got {other:?}"),
    };

    // Both fresh (first call) and cached-body_max (second call) refuse before
    // chunk 1 [run_a] commits, leaving every pending marker untouched.
    for _ in 0..2 {
        let err = client
            .sync_pending_cooldowns_for(Some(runs), &mut |_, _| Ok(Vec::new()))
            .unwrap_err();
        assert!(matches!(err, StoreError::MultipleRunSessions), "{err:?}");
    }
    let check = OwnedSqlitePorts::new(brokkr_store::Store::open(db_path).unwrap());
    let mut pending = check.pending_cooldown_runs().unwrap();
    pending.sort();
    assert_eq!(
        pending,
        vec![
            (runs[0].clone(), 1),
            (runs[1].clone(), 1),
            (runs[2].clone(), 1),
        ]
    );

    // Releasing lock_c leaves one session covering chunk 2 so both chunks pass
    // preflight and reconcile.
    drop(lock_c);
    assert_eq!(
        client
            .sync_pending_cooldowns_for(Some(runs), &mut |_, _| Ok(Vec::new()))
            .unwrap(),
        0
    );
    assert_eq!(check.pending_cooldown_runs().unwrap(), Vec::new());
}

#[test]
fn sync_pending_check_locks_preflights_session_routing_before_first_chunk_commits() {
    use brokkr_store::ports::{OwnedSqlitePorts, SessionPorts};

    use super::proof::Request;
    use crate::server::http::Status;
    use crate::server::Server;
    use crate::wire::WireError;

    let (_dir, db_path, served, runs) = seed_sync_session_served(228, "dead-sess");
    assert_session_preflight_blocks_until_second_lock_drops(
        &served.client(Scope::Worker),
        &db_path,
        &runs,
    );

    // CheckLocks also catches a session missing its coordination port up front.
    let split_dir = tempfile::tempdir().unwrap();
    let split_local = OwnedSqlitePorts::new(
        brokkr_store::Store::open(&split_dir.path().join("split.db")).unwrap(),
    );
    let split_srv = Server::new(split_local, config()).unwrap();
    let (proof_no_coord, _) = split_srv.insert_lock_for_test(
        LockSubject::Run("run-no-coord".into()),
        PortLock::with_session(
            || {},
            || true,
            SessionPorts {
                event_log: None,
                projections: None,
                coordination: None,
            },
        ),
    );
    let (status, body) = whole(split_srv.answer_proved(&Request {
        path: "/v1/cooldown/sync-pending".into(),
        token: Some(super::secret(Scope::Worker).into_bytes()),
        locks: vec![&proof_no_coord],
        body: br#"{"scope":{"lock":["run-no-coord"]}}"#.to_vec(),
    }));
    assert_eq!(status, Status::Conflict);
    assert_eq!(
        serde_json::from_str::<WireError>(&body).unwrap(),
        WireError::from(StoreError::SplitSessionUnsupported)
    );
}

#[test]
fn sync_pending_relay_preflights_upstream_session_routing_before_first_chunk_commits() {
    use brokkr_store::ports::OwnedSqlitePorts;

    use crate::server::Server;

    // Upstream allows [run_b, run_c] in one request (300B). The relay splits at 228B
    // into [[run_a], [run_b, run_c]].
    let (_dir, db_path, upstream, runs) = seed_sync_session_served(300, "dead-relay-sess");
    let relay_srv = Server::new(
        upstream.client(Scope::Worker),
        config().with_body_max(228).unwrap(),
    )
    .unwrap();
    let relay = super::Served::from_server(relay_srv, db_path.clone());
    let downstream = relay.client(Scope::Worker);

    downstream.preflight_sync_cooldowns(&[]).unwrap();
    assert_session_preflight_blocks_until_second_lock_drops(&downstream, &db_path, &runs);

    // When upstream enforces an even smaller body_max (37B) than the relay (64B),
    // relay preflight chunks [run_b, run_c] upstream on 413 without writing.
    let tight_dir = tempfile::tempdir().unwrap();
    let tight_db = tight_dir.path().join("tight.db");
    let tight_ports = OwnedSqlitePorts::new(brokkr_store::Store::open(&tight_db).unwrap());
    let tight_up = super::Served::from_server(
        Server::new(tight_ports, config().with_body_max(37).unwrap()).unwrap(),
        tight_db.clone(),
    );
    let tight_relay = super::Served::from_server(
        Server::new(
            tight_up.client(Scope::Worker),
            config().with_body_max(64).unwrap(),
        )
        .unwrap(),
        tight_db,
    );
    tight_relay
        .client(Scope::Worker)
        .preflight_sync_cooldowns(&runs[1..])
        .unwrap();
}
