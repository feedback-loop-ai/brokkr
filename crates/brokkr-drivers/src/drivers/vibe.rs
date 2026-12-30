//! The provisional Mistral Vibe driver (decision 0075, levels 1 to 3).

use crate::adapters::escapes::without_ansi;
use crate::adapters::vibe::TurnError;
use crate::adapters::Invocation;
use crate::secret;

use super::version_check::VersionProbeTarget;
use super::{DriverError, DriverRun, HarnessDriver, LaunchContext};
use crate::adapter_data::AdapterKind;
use crate::adapters::spawn::refuse_declared_bindings;
use crate::overrides::Override;

pub(crate) mod launch;
mod models;
mod session;
pub(crate) mod stage;

#[cfg(test)]
pub(crate) mod tests;

pub(crate) const PROVIDER: &str = "vibe";
pub(crate) const VERSION: &str = "3.2.9";
pub(crate) const STORE_PREFIX: &str = "vibe-home-";

pub(crate) fn new_session_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct VibeDriver;

impl HarnessDriver for VibeDriver {
    type Plan = launch::Plan;

    fn binary_override(&self) -> Override {
        Override::VibeBin
    }

    fn driver_name(&self) -> String {
        AdapterKind::Vibe.capability_name().to_owned()
    }

    fn provider_name(&self) -> &'static str {
        PROVIDER
    }

    fn supports_resume(&self) -> bool {
        true
    }

    fn plan_launch(&self, ctx: &LaunchContext<'_>, probe: bool) -> Result<Self::Plan, DriverError> {
        launch::Plan::build(ctx, probe).map_err(|error| masked(error, ctx))
    }

    fn pre_spawn_check(
        &self,
        plan: &Self::Plan,
        ctx: &LaunchContext<'_>,
    ) -> Result<(), DriverError> {
        refuse_declared_bindings("vibe", &ctx.secrets, &plan.env, &["VIBE_"])
            .map_err(|error| masked(error, ctx))
    }

    fn verify_staged(&self, ctx: &LaunchContext<'_>) -> Result<(), DriverError> {
        ctx.secrets
            .verify_staged()
            .map_err(|error| map_turn(TurnError::Staged(error), &ctx.secrets.bindings()))
    }

    fn version_probe_target<'a>(
        &self,
        plan: &'a Self::Plan,
        _ctx: &'a LaunchContext<'_>,
    ) -> Option<VersionProbeTarget<'a>> {
        Some(VersionProbeTarget::isolated_env(
            &plan.argv[0],
            &plan.directory,
            &plan.env,
        ))
    }

    fn qualifies_rejoin(&self, plan: &Self::Plan) -> bool {
        plan.qualify
    }

    fn execute(
        &self,
        plan: Self::Plan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        if run.probe.requested() {
            return Err(DriverError::ProbeUnsupported);
        }
        let observed = run.observed_version.take();
        crate::adapters::vibe::invoke(plan, ctx, observed, &mut *run.emit)
            .map_err(|error| map_turn(error, &ctx.secrets.current()))
    }
}

fn masked(error: impl std::fmt::Display, ctx: &LaunchContext<'_>) -> DriverError {
    let words = without_ansi(&error.to_string());
    DriverError::MaskedVibe(secret::mask_projected(&words, &ctx.secrets.current()))
}

fn map_turn(error: TurnError, bindings: &[secret::BoundSecret]) -> DriverError {
    match error {
        TurnError::Spawn(error) => DriverError::Unstarted(error),
        other => {
            let words = without_ansi(&other.to_string());
            DriverError::MaskedVibe(secret::mask_projected(&words, bindings))
        }
    }
}
