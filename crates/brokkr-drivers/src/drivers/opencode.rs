//! The provisional opencode driver (decisions 0075, 0150, 0159 and 0160).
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
        "opencode-cli".into()
    }

    fn provider_name(&self) -> &'static str {
        "opencode"
    }

    fn supports_resume(&self) -> bool {
        true
    }

    fn plan_launch(&self, ctx: &LaunchContext<'_>, _probe: bool) -> Result<Plan, DriverError> {
        Plan::build(ctx, launch::managed_dir()).map_err(|error| masked(error, ctx.bindings))
    }

    fn execute(
        &self,
        plan: Plan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        adapters::opencode::invoke(plan, ctx, run.emit).map_err(|error| masked(error, ctx.bindings))
    }
}

fn masked(error: impl std::fmt::Display, bindings: &[secret::BoundSecret]) -> DriverError {
    let words = adapters::escapes::without_ansi(&error.to_string());
    DriverError::MaskedOpencode(secret::mask_projected(&words, bindings))
}
