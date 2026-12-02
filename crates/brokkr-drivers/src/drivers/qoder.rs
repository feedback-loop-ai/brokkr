//! The `qoder` (Qoder CLI) harness driver implementing [`HarnessDriver`]
//! (proposed decision 0133; `#1178`).

use super::{DriverError, DriverRun, HarnessDriver, LaunchContext};
use crate::adapter_data::TranscriptKind;
use crate::adapters::qoder::{self, Launch};
use crate::adapters::refusal::claude_refusal;
use crate::adapters::row::Row;
use crate::adapters::{Invocation, EFFORT_NOT_REPORTED, MODEL_NOT_REPORTED};
use crate::overrides::Override;
use crate::secret;
use crate::PreSessionRefusal;

/// The `qoder` driver implementing [`HarnessDriver`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct QoderDriver;

/// Prepared Qoder launch keeping the staged private MCP directory alive until
/// execution finishes.
pub(crate) struct QoderPlan {
    _staged: tempfile::TempDir,
    pub(crate) launch: Launch,
}

impl HarnessDriver for QoderDriver {
    type Plan = QoderPlan;

    fn binary_override(&self) -> Override {
        Override::QoderBin
    }

    fn driver_name(&self) -> String {
        "qoder-cli".to_string()
    }

    fn provider_name(&self) -> &'static str {
        "qoder"
    }

    fn supports_resume(&self) -> bool {
        false
    }

    fn advertises_probe(&self) -> bool {
        false
    }

    fn transcript_kind(&self) -> TranscriptKind {
        TranscriptKind::None
    }

    fn default_sentinels(&self) -> (&'static str, &'static str) {
        (MODEL_NOT_REPORTED, EFFORT_NOT_REPORTED)
    }

    fn plan_launch(
        &self,
        ctx: &LaunchContext<'_>,
        _probe: bool,
    ) -> Result<Self::Plan, DriverError> {
        let (_staged, launch) =
            qoder::plan_turn(ctx.bin, ctx.seat.raw(), ctx.session.is_some(), ctx.input).map_err(
                |err| DriverError::MaskedQoder(secret::mask_projected(&err, ctx.bindings)),
            )?;
        Ok(QoderPlan { _staged, launch })
    }

    fn classify_refusal(&self, event: &Row<'_>) -> Option<PreSessionRefusal> {
        claude_refusal(event).map(qoder::provider_refused)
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
        let mut emit = |data: &crate::adapters::step::Emitted| (run.emit)(data);
        Self::finish_turn(
            qoder::invoke(&plan.launch, ctx.prompt, ctx.input, ctx.bindings, &mut emit),
            ctx.bindings,
        )
    }
}

impl QoderDriver {
    fn finish_turn(
        result: Result<Invocation, String>,
        bindings: &[secret::BoundSecret],
    ) -> Result<Invocation, DriverError> {
        let invocation = result
            .map_err(|err| DriverError::MaskedQoder(secret::mask_projected(&err, bindings)))?;
        Ok(qoder::words_masked(invocation, bindings))
    }

    #[cfg(test)]
    pub(crate) fn execute_on(
        &self,
        plan: QoderPlan,
        fed: crate::adapters::spawn::FedChild,
        stdout: impl std::io::BufRead,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        let mut emit = |data: &crate::adapters::step::Emitted| (run.emit)(data);
        Self::finish_turn(
            qoder::invoke_on(
                &plan.launch,
                fed,
                stdout,
                ctx.input,
                ctx.bindings,
                &mut emit,
            ),
            ctx.bindings,
        )
    }
}

#[cfg(test)]
mod tests;
