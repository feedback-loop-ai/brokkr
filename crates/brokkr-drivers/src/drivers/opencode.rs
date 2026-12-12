//! The provisional opencode driver (decision 0075, level 1).
use super::version_check::VersionProbeTarget;
use super::{DriverError, DriverRun, HarnessDriver, LaunchContext};
use crate::adapters::{self, Invocation};
use crate::overrides::Override;
use crate::secret;

pub(crate) mod launch;
use launch::Plan;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OpencodeDriver;

impl HarnessDriver for OpencodeDriver {
    type Plan = Plan;

    fn binary_override(&self) -> Override {
        Override::OpencodeBin
    }

    fn driver_name(&self) -> String {
        crate::adapter_data::AdapterKind::Opencode
            .capability_name()
            .to_owned()
    }

    fn provider_name(&self) -> &'static str {
        crate::adapter_data::AdapterKind::Opencode.command_name()
    }

    fn plan_launch(&self, ctx: &LaunchContext<'_>, _probe: bool) -> Result<Plan, DriverError> {
        Plan::build(ctx, launch::managed_dir()).map_err(|error| masked(error, ctx.bindings))
    }

    fn pre_spawn_check(&self, plan: &Plan, ctx: &LaunchContext<'_>) -> Result<(), DriverError> {
        adapters::opencode::check_bindings(ctx.bindings, &plan.env, &plan.pin.key)
            .map_err(|error| masked(error, ctx.bindings))
    }

    fn version_probe_target<'a>(
        &self,
        plan: &'a Plan,
        _ctx: &'a LaunchContext<'_>,
    ) -> Option<VersionProbeTarget<'a>> {
        Some(VersionProbeTarget::Clean {
            bin: &plan.argv[0],
            workdir: &plan.directory,
            env: &plan.env,
        })
    }

    fn execute(
        &self,
        plan: Plan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        adapters::opencode::invoke(&plan, ctx, run.emit)
            .map_err(|error| masked(error, ctx.bindings))
    }
}

fn masked(error: impl std::fmt::Display, bindings: &[secret::BoundSecret]) -> DriverError {
    let words = adapters::escapes::without_ansi(&error.to_string());
    DriverError::MaskedOpencode(secret::mask_projected(&words, bindings))
}
