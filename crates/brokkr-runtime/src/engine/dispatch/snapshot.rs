//! The verify snapshot branch of dispatch: consuming the initial effect
//! permit, resyncing the private store, re-arming and checking the delta
//! head before the body runs (design DD11, Q130).

use serde_json::Value;

use super::super::broker::Observed;
use super::super::heads::{ArmedSpan, Span};
use super::super::{Engine, EngineError};
use super::{AttemptPlan, Dispatch, Observation, Provision};

/// Why a verify snapshot could not ready its attempt before the driver
/// started: the snapshot itself, or the private store's resync to it. Both
/// fail the attempt the same way, with the cause's own words.
#[derive(Debug, thiserror::Error)]
enum SnapshotSetup {
    #[error(transparent)]
    Snapshot(#[from] crate::snapshot::SnapshotError),
    #[error(transparent)]
    Resync(#[from] brokkr_hands::hands::StoreError),
}

impl Engine {
    pub(super) fn run_with_snapshot<'a>(
        &mut self,
        plan: AttemptPlan<'a>,
        effect: ArmedSpan<Dispatch<'a>>,
        input: Value,
        observed: Observed,
        provision: Box<Provision<'_>>,
    ) -> Result<(), EngineError> {
        let Observation {
            gate_effect,
            protected,
            container_ro,
        } = plan.observation;
        if let Some(cfg) = &plan.snapshot {
            effect.consume();
            if let Err(err) = self.snapshot_and_resync(cfg) {
                return self.record_attempt_setup_failure(&plan.at, &err);
            }
            let fresh =
                match self.arm_observation(&plan.at.body, gate_effect, protected, container_ro) {
                    Ok(fresh) => fresh,
                    Err(refused) => {
                        let error = refused.into_error();
                        self.settle_refused_arm(
                            plan.at.effect_id,
                            Some(plan.at.attempt_id.to_string()),
                            &error,
                        )?;
                        return Ok(());
                    }
                };
            if let Err(refusal) = self.verify_armed_delta_head(Span::Effect) {
                return self.abort_gate_read_ids(
                    plan.at.effect_id,
                    plan.at.attempt_id,
                    &refusal.to_string(),
                );
            }
            return self.provisioned_body(plan, input, observed, provision, fresh);
        }
        self.provisioned_body(plan, input, observed, provision, effect)
    }

    /// Commit the verify snapshot, then bring a staged private store up to
    /// the commit it made, inside the same directory identities admission
    /// sealed (decision 0139).
    fn snapshot_and_resync(
        &mut self,
        cfg: &crate::snapshot::SnapshotConfig,
    ) -> Result<(), SnapshotSetup> {
        crate::snapshot::run(&self.repo, cfg)?;
        let Some((scope, store)) = self.attempt.private_git.as_mut() else {
            return Ok(());
        };
        Ok(store.resync_from_host(scope)?)
    }
}
