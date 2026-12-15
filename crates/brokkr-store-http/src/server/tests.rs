//! Focused checks on the session chosen for a request.

use brokkr_store::ports::SessionPorts;

use super::*;
use crate::op::LogOp;
use crate::tests::{manifest, started, Local};

#[test]
fn fenced_append_errors_preserve_the_underlying_session_fault() {
    let landed = StoreError::FencedAppendLanded {
        envelope: Box::new(started("r", &manifest("landed"))),
        source: Box::new(StoreError::CommitIndeterminate("commit".into())),
    };
    assert!(session::is_session_fault(&landed));
    let rolled_back = |source| StoreError::FencedAppendRolledBack {
        run_id: "r".into(),
        source: Box::new(source),
    };
    assert!(session::is_session_fault(&rolled_back(
        StoreError::LockLost
    )));
    assert!(!session::is_session_fault(&rolled_back(
        StoreError::UnknownHead { seq: 1 }
    )));
}

#[test]
fn a_lock_carrying_only_part_of_the_journal_cannot_be_granted() {
    let local = Local::new();
    let ports = SessionPorts {
        event_log: Some(Box::new(local.ports)),
        projections: None,
        coordination: None,
    };
    let lock = PortLock::with_session(|| {}, || true, ports);
    assert!(matches!(
        lock::appending(Some(lock)),
        Err(StoreError::SplitSessionUnsupported)
    ));
}

#[test]
fn a_fenced_append_binds_both_ports_and_requires_the_second_one() {
    let base = Local::new();
    for complete in [true, false] {
        let log = Local::new();
        let coord = Local::new();
        let mut bound = SessionPorts {
            event_log: Some(Box::new(log.ports)),
            coordination: Some(Box::new(coord.ports)),
            projections: None,
        };
        if !complete {
            bound.coordination = None;
        }
        let run = PortLock::with_session(|| {}, || true, bound);
        let locks = ActiveLocks {
            run_session: Some(&run),
            run_lock: Some(&run),
            dispatch_session: None,
            dispatch_lock: None,
            cooldown_lock: None,
        };
        let work = WorkOp::Log(LogOp::AppendEnvelopes);
        let subjects = RequestSubjects::default();
        let routed = session::route_ports(every_port(&base.ports), &work, &subjects, &locks);
        if !complete {
            assert!(matches!(routed, Err(StoreError::SplitSessionUnsupported)));
            break;
        }
        let (ports, peer) = routed.unwrap();
        assert!(peer.is_none());
        let session = run.session_ports().unwrap();
        assert!(std::ptr::eq(
            ports.event_log,
            session.event_log.as_deref().unwrap()
        ));
        assert!(std::ptr::eq(
            ports.coordination,
            session.coordination.as_deref().unwrap()
        ));
    }
}
