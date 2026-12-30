use super::{reap_settled, OffsetDateTime, ProbeHolds, StoreError};
use brokkr_store::{HeldProbe, LiftGrant, ProbeHold, QueueRefusal, UnsettledHold};

struct HoldsOnly;

impl ProbeHolds for HoldsOnly {
    fn hold_probe(
        &self,
        _: &ProbeHold<'_>,
        _: Option<&LiftGrant>,
        _: OffsetDateTime,
    ) -> Result<HeldProbe, StoreError> {
        unreachable!()
    }

    fn end_probe(
        &self,
        _: Option<HeldProbe>,
        _: bool,
        _: OffsetDateTime,
    ) -> Result<(), StoreError> {
        unreachable!()
    }

    fn check_probe_holds(&self, _: &str, _: &[String]) -> Result<(), StoreError> {
        unreachable!()
    }

    fn settle_probe_holds(
        &self,
        run: &str,
        settled: &[String],
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        assert_eq!(settled, ["first", "second"]);
        assert_eq!(now, OffsetDateTime::UNIX_EPOCH);
        Err(QueueRefusal::ProbeHoldUnsettled(Box::new(UnsettledHold {
            run_id: run.into(),
            attempt_id: settled[1].clone(),
        }))
        .into())
    }
}

#[test]
fn holds_only_reaper_preserves_the_settlement_refusal() {
    reap_settled(&HoldsOnly, "run", &[], || unreachable!()).unwrap();
    let settled = ["first".into(), "second".into()];
    let err = reap_settled(&HoldsOnly, "run", &settled, || OffsetDateTime::UNIX_EPOCH).unwrap_err();
    assert_eq!(err.run, "run");
    assert!(matches!(
        err.source,
        StoreError::Queue(QueueRefusal::ProbeHoldUnsettled(hold))
            if hold.run_id == "run" && hold.attempt_id == "second"
    ));
}
