//! The `qoder` (Qoder CLI) harness driver implementing [`HarnessDriver`]
//! (decision 0133; `#1178`).

use super::{DriverError, DriverRun, HarnessDriver, LaunchContext, VersionProbeTarget};
use crate::adapters::qoder::{self, Launch};
use crate::adapters::refusal::claude_refusal;
use crate::adapters::row::Row;
use crate::adapters::Invocation;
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
        crate::adapter_data::AdapterKind::Qoder
            .capability_name()
            .to_owned()
    }

    fn provider_name(&self) -> &'static str {
        crate::adapter_data::AdapterKind::Qoder.command_name()
    }

    fn plan_launch(
        &self,
        ctx: &LaunchContext<'_>,
        _probe: bool,
    ) -> Result<Self::Plan, DriverError> {
        let (_staged, launch) =
            qoder::plan_turn(ctx.bin, ctx.seat.raw(), ctx.session.is_some(), ctx.input).map_err(
                |err| {
                    DriverError::MaskedQoder(secret::mask_projected(&err, &ctx.secrets.current()))
                },
            )?;
        Ok(QoderPlan { _staged, launch })
    }

    fn version_probe_target<'a>(
        &self,
        plan: &'a Self::Plan,
        ctx: &'a LaunchContext<'_>,
    ) -> Option<VersionProbeTarget<'a>> {
        Some(VersionProbeTarget::in_workdir(
            &plan.launch.command[0],
            ctx.workdir,
        ))
    }

    fn classify_refusal(&self, event: &Row<'_>) -> Option<PreSessionRefusal> {
        claude_refusal(event).map(qoder::provider_refused)
    }

    fn execute(
        &self,
        plan: Self::Plan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        let mut emit = |data: &crate::adapters::step::Emitted| (run.emit)(data);
        let bindings = ctx.secrets.current();
        Self::finish_turn(
            qoder::invoke(&plan.launch, ctx.prompt, ctx.input, &bindings, &mut emit),
            &bindings,
        )
    }
}

impl QoderDriver {
    pub(super) fn finish_turn(
        result: Result<Invocation, String>,
        bindings: &[secret::BoundSecret],
    ) -> Result<Invocation, DriverError> {
        let invocation = result
            .map_err(|err| DriverError::MaskedQoder(secret::mask_projected(&err, bindings)))?;
        Ok(qoder::words_masked(invocation, bindings))
    }
}

#[cfg(test)]
mod tests;
