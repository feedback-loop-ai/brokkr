//! The provisional opencode driver (decisions 0075, 0150, 0159 and 0160).
use super::version_check::VersionProbeTarget;
use super::{DriverError, DriverRun, HarnessDriver, LaunchContext};
use crate::adapters::{self, Invocation};
use crate::hands::{SERVER_NAME, TOOL_NAME};
use crate::overrides::Override;
use crate::secret;

pub(crate) mod launch;
use launch::Plan;

/// opencode joins the MCP server and tool with one underscore.
pub(crate) fn workspace_tool() -> String {
    format!("{SERVER_NAME}_{TOOL_NAME}")
}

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

    fn supports_resume(&self) -> bool {
        true
    }

    fn plan_launch(&self, ctx: &LaunchContext<'_>, _probe: bool) -> Result<Plan, DriverError> {
        Plan::build(ctx, launch::managed_dir()).map_err(|error| masked(error, ctx.bindings))
    }

    fn pre_spawn_check(&self, plan: &Plan, ctx: &LaunchContext<'_>) -> Result<(), DriverError> {
        plan.check_isolation()
            .map_err(|error| masked(error, ctx.bindings))?;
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
            args: &launch::INVOCATION_FLAGS,
            attempt_deadline: None,
        })
    }

    fn qualifies_rejoin(&self, plan: &Plan) -> bool {
        plan.qualify
    }

    fn execute(
        &self,
        plan: Plan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        adapters::opencode::invoke(
            plan,
            ctx,
            run.observed_version.take(),
            run.attempt_deadline,
            run.emit,
        )
        .map_err(|error| masked_turn(error, ctx.bindings))
    }
}

pub(super) fn masked_turn(
    error: adapters::opencode::TurnError,
    bindings: &[secret::BoundSecret],
) -> DriverError {
    match error {
        adapters::opencode::TurnError::ConfigWarning => DriverError::OpencodeConfigWarning,
        other => masked(other, bindings),
    }
}

fn masked(error: impl std::fmt::Display, bindings: &[secret::BoundSecret]) -> DriverError {
    let words = adapters::escapes::without_ansi(&error.to_string());
    DriverError::MaskedOpencode(secret::mask_projected(&words, bindings))
}
