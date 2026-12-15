//! The `agy` (Antigravity CLI) harness driver implementing [`HarnessDriver`]
//! (decision 0133; `#1200`, `#1224`, `#1227`).

use super::{DriverError, DriverRun, HarnessDriver, LaunchContext, VersionProbeTarget};
use crate::adapters::agy::{self, Prepared, StartMode};
use crate::adapters::Invocation;
use crate::overrides::Override;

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
        crate::adapter_data::AdapterKind::Agy
            .capability_name()
            .to_owned()
    }

    fn provider_name(&self) -> &'static str {
        crate::adapter_data::AdapterKind::Agy.command_name()
    }

    fn supports_resume(&self) -> bool {
        true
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
            &ctx.secrets.current(),
        )
        .map_err(|ended| DriverError::MaskedAgy(agy::rendered(&ended, &ctx.secrets.current())))?;
        Ok(AgyPlan { prepared, probe })
    }

    fn pre_spawn_check(
        &self,
        plan: &Self::Plan,
        ctx: &LaunchContext<'_>,
    ) -> Result<(), DriverError> {
        agy::check_workspace_unconfigured(&plan.prepared)
            .map_err(|ended| DriverError::MaskedAgy(agy::rendered(&ended, &ctx.secrets.current())))
    }

    fn version_probe_target<'a>(
        &self,
        plan: &'a Self::Plan,
        _ctx: &'a LaunchContext<'_>,
    ) -> Option<VersionProbeTarget<'a>> {
        Some(VersionProbeTarget::Inherited {
            bin: &plan.prepared.launch.command[0],
            workdir: plan.prepared.workdir(),
            env: plan.prepared.owned_env().to_vec(),
            args: &[],
        })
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
            &ctx.secrets.current(),
            &mut emit,
        )
        .map_err(|ended| DriverError::MaskedAgy(agy::rendered(&ended, &ctx.secrets.current())))
    }
}

#[cfg(test)]
pub(crate) mod tests;
