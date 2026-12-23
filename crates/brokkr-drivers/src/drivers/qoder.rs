//! The `qoder` (Qoder CLI) harness driver implementing [`HarnessDriver`]
//! (decision 0133; `#1178`).

use super::kept_rejoin::track_launch;
use super::{DriverError, DriverRun, HarnessDriver, LaunchContext, VersionProbeTarget};
use crate::adapters::qoder::{self, KeptTurn, Launch, REJOIN};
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
    pub(crate) kept: Option<KeptTurn>,
    fallback: Launch,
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

    fn supports_resume(&self) -> bool {
        true
    }

    fn qualifies_rejoin(&self, plan: &Self::Plan) -> bool {
        plan.kept.as_ref().is_some_and(|kept| kept.qualify)
    }

    fn plan_launch(&self, ctx: &LaunchContext<'_>, probe: bool) -> Result<Self::Plan, DriverError> {
        let (_staged, planned) = qoder::plan_turn(
            ctx.bin,
            ctx.seat.raw(),
            ctx.session,
            probe,
            ctx.input,
            qoder::operator_dir().as_deref(),
        )
        .map_err(|err| {
            DriverError::MaskedQoder(secret::mask_projected(&err, &ctx.secrets.current()))
        })?;
        ctx.secrets.add_staged(planned.auth_secrets);
        let fallback = planned.fallback.unwrap_or_else(|| planned.launch.clone());
        Ok(QoderPlan {
            _staged,
            launch: planned.launch,
            kept: planned.kept,
            fallback,
        })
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
        qoder::exhausted(event).or_else(|| claude_refusal(event).map(qoder::provider_refused))
    }

    fn execute(
        &self,
        mut plan: Self::Plan,
        ctx: &LaunchContext<'_>,
        run: &mut DriverRun<'_>,
    ) -> Result<Invocation, DriverError> {
        let observed = run.observed_version.take();
        let mut replaced = false;
        if let Some(kept) = plan.kept.as_mut().filter(|kept| kept.qualify) {
            match REJOIN.observed(true, observed) {
                Ok(version) => kept.record_version(version),
                Err(reason) if kept.is_warm() => {
                    kept.switch_cold(reason);
                    replaced = true;
                }
                Err(_) => {}
            }
        }
        if replaced {
            plan.launch = plan.fallback.clone();
        }
        let decline = plan.kept.as_ref().and_then(KeptTurn::decline_token);
        let bindings = ctx.secrets.current();
        let (outcome, started) = track_launch(run.emit, |emit| {
            let result = match plan.kept.take() {
                Some(kept) => {
                    qoder::invoke_kept(&plan.launch, kept, ctx.prompt, ctx.input, &bindings, emit)
                        .map_err(|error| error.to_string())
                }
                None => qoder::invoke(&plan.launch, ctx.prompt, ctx.input, &bindings, emit),
            };
            Self::finish_turn(result, &bindings)
        });
        if !started {
            qoder::publish_decline(decline, &bindings, &mut *run.emit).map_err(|error| {
                DriverError::MaskedQoder(secret::mask_projected(&error.to_string(), &bindings))
            })?;
        }
        outcome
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
