//! Decision 0186. One remote driver turn, with host-only publication and
//! journal authority. No local driver composition or workspace fallback.
use std::time::{Duration, Instant};

use brokkr_core::envelope::EventType;
use brokkr_hands::turn;
use brokkr_protocol::turn::{Fault, Turn};
use brokkr_protocol::{AttemptOutcome, AttemptReport, Cleanup};
use serde::Serialize;
use serde_json::json;
use thiserror::Error;

use super::{Dispatch, Engine, EngineError, ExecutableBody, Invocation, Selection};
use crate::engine::{artifacts, boxed, broker::admission, payloads, DriverRun};

#[derive(Debug, Error)]
enum Refusal {
    #[error(transparent)]
    Publication(#[from] artifacts::Unpublished),
    #[error(transparent)]
    Executor(#[from] Fault),
    #[error("microvm verdict outside the site's declared results")]
    Verdict,
    #[error("microvm attempt budget exhausted before boot")]
    Exhausted,
}

#[derive(Serialize)]
#[serde(rename_all = "UPPERCASE")]
enum Teardown {
    Verified,
    Unverified,
}

impl Engine {
    pub(super) fn remote_turn(
        &mut self,
        at: &Dispatch<'_>,
        (phase, protected): (&str, bool),
        selection: &Selection,
        digest: &str,
        timed: (Instant, Duration),
    ) -> Result<(), EngineError> {
        // The guest receives no Git candidate. Discard local spans and their
        // observations even if a previous attempt left one behind.
        self.attempt.spans = Default::default();
        self.attempt.covering = None;
        if protected
            || self.bundle.chain_state.index.local_phase(phase) == crate::phase_name::VERIFY
        {
            return self.record_attempt_setup_failure(at, crate::bundle::MICROVM_GATE);
        }
        let ExecutableBody::Invocation(Invocation::Single { class, .. }) = at.body else {
            return self.record_attempt_setup_failure(at, "microvm requires a single driver turn");
        };
        if at.gate || *class == crate::bundle::SeatClass::Gate {
            return self.record_attempt_setup_failure(at, crate::bundle::MICROVM_GATE);
        }
        if !self.verify_approved_target_before_launch(at)? {
            return Ok(());
        }
        self.run_remote_driver(at, selection, digest, timed)
    }

    fn run_remote_driver(
        &mut self,
        at: &Dispatch<'_>,
        selection: &Selection,
        digest: &str,
        (began, budget): (Instant, Duration),
    ) -> Result<(), EngineError> {
        let root = artifacts::artifact_root(&self.run_local());
        let sealed = boxed::make_root(&root).and_then(|()| admission::identity(&root));
        let identity = match sealed {
            Ok(id) => id,
            Err(error) => return self.record_unready(at, &error),
        };
        let executor = self
            .executor
            .as_deref_mut()
            .ok_or(turn::Unavailable::Unconfigured)?;
        let turn = Turn {
            effect: at.effect_id,
            attempt: at.attempt_id,
            site: at.site_name,
            feature: &self.feature,
            input_digest: digest,
        };
        let remaining = budget.saturating_sub(began.elapsed());
        if remaining.is_zero() {
            return self.remote_indeterminate(at, Refusal::Exhausted);
        }
        let returned = turn::dispatch(executor, &turn, remaining);
        let cleanup = match &returned {
            Err(Fault::Cleanup) => Teardown::Unverified,
            Ok(_) | Err(Fault::Transport | Fault::Protocol | Fault::Result) => Teardown::Verified,
        };
        let output = returned.map_err(Refusal::from).and_then(|output| {
            if !self.bundle.seats[at.seat_name]
                .results
                .contains(&output.result)
            {
                return Err(Refusal::Verdict);
            }
            let published = artifacts::publish_returned(&(root, identity), &output)?;
            Ok((output.result, published))
        });
        let evidence = json!({
            "cleanup": cleanup, "snapshot":"SKIPPED", "suspend":"SKIPPED",
            "published":output.as_ref().ok().map(|(_, published)| published)
        });
        let mut payload =
            payloads::effect_checkpointed(at.effect_id, at.attempt_id, &json!({"step":"microvm"}));
        payload["microvm"] = evidence;
        self.append(
            EventType::EffectCheckpointed,
            payload,
            Some(at.attempt_id.into()),
        )?;
        match output {
            Ok((result, _)) => self.conclude_single_run(at, verified(result), selection),
            Err(error) => self.remote_indeterminate(at, error),
        }
    }

    fn remote_indeterminate(
        &mut self,
        at: &Dispatch<'_>,
        error: Refusal,
    ) -> Result<(), EngineError> {
        let payload =
            payloads::effect_indeterminate(at.effect_id, at.attempt_id, &error.to_string());
        self.append(
            EventType::EffectIndeterminate,
            payload,
            Some(at.attempt_id.into()),
        )
        .map(drop)
    }
}

fn verified(result: String) -> DriverRun {
    DriverRun::Ran(AttemptReport {
        outcome: AttemptOutcome::Succeeded {
            result: json!({"result": result}),
        },
        accepted: true,
        cleanup: Cleanup::Settled,
        session_ref: None,
        checkpoints: Vec::new(),
        stderr: String::new(),
        refused: None,
        refusal: None,
        accepted_idempotency_key: None,
        transport_limit_exceeded: false,
        deadline_killed: false,
        usage: None,
    })
}

#[cfg(test)]
mod tests;
