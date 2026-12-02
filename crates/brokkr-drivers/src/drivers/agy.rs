//! The `agy` (Antigravity CLI) harness driver implementing [`HarnessDriver`]
//! (proposed decision 0133; `#1200`, `#1224`, `#1227`).

use super::{DriverError, DriverRun, HarnessDriver, LaunchContext};
use crate::adapter_data::TranscriptKind;
use crate::adapters::agy::{self, Prepared, StartMode};
use crate::adapters::row::Row;
use crate::adapters::{Invocation, EFFORT_NOT_REPORTED, MODEL_NOT_REPORTED};
use crate::overrides::Override;
use crate::PreSessionRefusal;

/// The `agy` driver implementing [`HarnessDriver`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AgyDriver;

/// Prepared Agy launch holding the engine-owned HOME directory and lock alive
/// across execution.
pub(crate) struct AgyPlan {
    prepared: Prepared,
    probe: bool,
}

impl HarnessDriver for AgyDriver {
    type Plan = AgyPlan;

    fn binary_override(&self) -> Override {
        Override::AgyBin
    }

    fn driver_name(&self) -> String {
        "agy-cli".to_string()
    }

    fn provider_name(&self) -> &'static str {
        "agy"
    }

    fn supports_resume(&self) -> bool {
        true
    }

    fn advertises_probe(&self) -> bool {
        false
    }

    fn transcript_kind(&self) -> TranscriptKind {
        // Decision 0133 ruling 5: agy's transcript persistence is governed
        // strictly by its adapter's `record_kinds` (`agy-conversation`).
        TranscriptKind::None
    }

    fn default_sentinels(&self) -> (&'static str, &'static str) {
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED)
    }

    fn plan_launch(&self, ctx: &LaunchContext<'_>, probe: bool) -> Result<Self::Plan, DriverError> {
        let mode = StartMode {
            session: ctx.session,
            probe,
        };
        let prepared = agy::plan_turn(
            ctx.bin,
            ctx.seat.raw(),
            ctx.input,
            mode.is_offered(),
            ctx.bindings,
        )
        .map_err(|ended| DriverError::MaskedAgy(agy::rendered(&ended, ctx.bindings)))?;
        Ok(AgyPlan { prepared, probe })
    }

    fn classify_refusal(&self, _event: &Row<'_>) -> Option<PreSessionRefusal> {
        // Agy classifies refusals through its typed `AgyFold` wire events and
        // unmasked stderr observations (`#1200`), not the shared row table.
        None
    }

    fn is_probe_answer(&self, _event: &Row<'_>) -> bool {
        false
    }

    fn execute(
        &self,
        plan: Self::Plan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        let mode = StartMode {
            session: ctx.session,
            probe: plan.probe,
        };
        let mut emit = |data: &crate::adapters::step::Emitted| (run.emit)(data);
        agy::invoke_prepared(
            &plan.prepared,
            mode,
            ctx.input,
            ctx.prompt,
            ctx.bindings,
            &mut emit,
        )
        .map_err(|ended| DriverError::MaskedAgy(agy::rendered(&ended, ctx.bindings)))
    }
}

#[cfg(test)]
mod tests;
