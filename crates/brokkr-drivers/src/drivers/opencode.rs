//! The provisional opencode driver (decisions 0075, 0150, 0159 and 0160).
use std::time::Duration;

use brokkr_protocol::process::MonoInstant;
use serde_json::Value;

use super::version_check::VersionProbeTarget;
use super::{DriverError, DriverRun, HarnessDriver, LaunchContext};
use crate::adapters::{self, Invocation};
use crate::hands::{SERVER_NAME, TOOL_NAME};
use crate::overrides::Override;
use crate::secret;

pub(crate) mod auth;
pub(crate) mod launch;
use launch::Plan;

/// opencode joins the MCP server and tool with one underscore.
pub(crate) fn workspace_tool() -> String {
    format!("{SERVER_NAME}_{TOOL_NAME}")
}

/// Fixed headroom reserved before the runtime watchdog's kill instant so a
/// halted subcommand (`--version` or `session export`) can finish killing and
/// reaping its direct child, settling stderr (up to 100 ms), writing and
/// flushing the retraction and instance-changed decline checkpoints, and
/// emitting the refusal `Result` line.
///
/// Size: 500 ms = 50 ms stdout poll slice + 100 ms halted stderr settle +
/// 350 ms margin for child reap, `symlink_metadata`, and stdout flush under
/// load. Everything ahead of this reserve belongs to the subcommand.
pub(crate) const WATCHDOG_RESERVE: Duration = Duration::from_millis(500);

/// Decode the engine watchdog's shared absolute `CLOCK_MONOTONIC` deadline
/// from the opencode driver's `Start.input`, subtracting [`WATCHDOG_RESERVE`]
/// without sampling any clock or converting through `std::time::Instant`.
pub(crate) fn attempt_deadline_from_input(input: &Value) -> Option<MonoInstant> {
    let ms = input
        .get(brokkr_protocol::adapter_data::ATTEMPT_DEADLINE_MONO_MS)?
        .as_u64()?;
    Some(usable_deadline(MonoInstant::from_millis(ms)))
}

/// Compute the subcommand cutoff on `CLOCK_MONOTONIC` from the shared watchdog
/// instant, reserving only [`WATCHDOG_RESERVE`] for retraction and checkpoint
/// flush.
pub(crate) fn usable_deadline(watchdog: MonoInstant) -> MonoInstant {
    watchdog.saturating_sub(WATCHDOG_RESERVE)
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
        match Plan::build(ctx, launch::managed_dir()) {
            Ok(plan) => Ok(plan),
            Err(launch::LaunchError::UltraUnboxed) => Err(DriverError::OpencodeUltraUnboxed),
            Err(launch::LaunchError::UltraCredential(error)) => {
                Err(DriverError::OpencodeUltraCredential(error))
            }
            Err(error) => Err(masked(error, &ctx.secrets.current())),
        }
    }

    fn pre_spawn_check(&self, plan: &Plan, ctx: &LaunchContext<'_>) -> Result<(), DriverError> {
        let bindings = ctx.secrets.verified_bindings()?;
        plan.check_isolation()
            .map_err(|error| masked(error, &bindings))?;
        adapters::opencode::check_bindings(&bindings, &plan.env, plan.pin.key())
            .map_err(|error| masked(error, &bindings))
    }

    fn verify_staged(&self, ctx: &LaunchContext<'_>) -> Result<(), DriverError> {
        ctx.secrets
            .verify_staged()
            .map_err(DriverError::OpencodeStagedRefresh)
    }

    fn version_probe_target<'a>(
        &self,
        plan: &'a Plan,
        ctx: &'a LaunchContext<'_>,
    ) -> Option<VersionProbeTarget<'a>> {
        Some(VersionProbeTarget::Clean {
            bin: &plan.argv[0],
            workdir: &plan.directory,
            env: &plan.env,
            args: &launch::INVOCATION_FLAGS,
            attempt_deadline: attempt_deadline_from_input(ctx.input),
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
            attempt_deadline_from_input(ctx.input),
            run.emit,
        )
        .map_err(|error| masked_turn(error, &ctx.secrets.current()))
    }
}

pub(super) fn masked_turn(
    error: adapters::opencode::TurnError,
    bindings: &[secret::BoundSecret],
) -> DriverError {
    match error {
        adapters::opencode::TurnError::ConfigWarning => DriverError::OpencodeConfigWarning,
        adapters::opencode::TurnError::StagedRefresh(error) => {
            DriverError::OpencodeStagedRefresh(error)
        }
        adapters::opencode::TurnError::UltraCredential(error) => {
            DriverError::OpencodeUltraCredential(error)
        }
        other => masked(other, bindings),
    }
}

fn masked(error: impl std::fmt::Display, bindings: &[secret::BoundSecret]) -> DriverError {
    let words = adapters::escapes::without_ansi(&error.to_string());
    DriverError::MaskedOpencode(secret::mask_projected(&words, bindings))
}
