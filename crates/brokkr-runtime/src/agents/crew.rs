//! Typed crew overlay application onto a private clone of a resolved [`Agent`]
//! before candidate composition (decision 0136 ruling 6, `#349` alignment).

use std::collections::BTreeMap;
use std::path::Path;

use brokkr_core::realms::Boundary;

use super::{
    compose, Adapters, Agent, Availability, ChainEntry, Library, LocalTools, Presence, Report,
    ResolveError,
};

/// Typed model and effort overrides supplied by a crew binding for one site.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CrewAgentOverlay {
    pub(crate) models: Option<Vec<String>>,
    pub(crate) efforts: Option<BTreeMap<String, String>>,
    pub(crate) uniform_effort: Option<String>,
}

/// Resolution inputs shared by one site's candidate report (decision 0071
/// ruling 10: parameter object).
#[derive(Clone, Copy)]
pub(crate) struct ReportContext<'a> {
    pub(crate) library: &'a Library,
    pub(crate) adapters: &'a Adapters,
    pub(crate) availability: &'a Availability,
    pub(crate) boundary: Boundary,
    pub(crate) requested: &'a LocalTools,
    pub(crate) workdir: &'a Path,
}

/// Failure when applying a crew overlay and composing a site's report.
#[derive(Debug)]
pub(crate) enum BoundReportError {
    Resolve(ResolveError),
    EffortModelMismatch { model: String, chain: Vec<String> },
}

/// Clone the named library agent and narrow its site-level `LocalTools`.
pub(crate) fn prepare_agent(ctx: ReportContext<'_>, name: &str) -> Result<Agent, ResolveError> {
    let mut agent = ctx
        .library
        .agent(name)
        .ok_or_else(|| ResolveError::UnknownAgent {
            name: name.to_string(),
            known: ctx.library.names().join(", "),
        })?
        .clone();
    let effective = agent
        .local()
        .narrow(ctx.requested)
        .map_err(|(field, cause)| ResolveError::LocalTools {
            agent: agent.name.clone(),
            field,
            cause,
        })?;
    agent.allow = effective.allow;
    agent.sandbox = effective.sandbox;
    Ok(agent)
}

/// Compose a candidate report from an already-prepared `Agent`.
pub(crate) fn compose_report(ctx: ReportContext<'_>, agent: Agent) -> Report {
    let entries: Vec<ChainEntry> = agent
        .models
        .iter()
        .map(|model| {
            compose::entry_for(
                &agent,
                ctx.adapters,
                ctx.availability,
                model,
                ctx.boundary,
                ctx.workdir,
            )
        })
        .collect();
    let chosen = entries
        .iter()
        .position(|entry| entry.provider.is_some() && entry.presence != Presence::Unavailable);
    Report {
        agent,
        entries,
        chosen,
    }
}

/// Compose a site's candidate report from a private clone of the named library
/// agent, applying site-level `LocalTools` narrowing and an optional crew
/// overlay before composing every candidate in the chain.
pub(crate) fn report_bound_in(
    ctx: ReportContext<'_>,
    name: &str,
    overlay: Option<&CrewAgentOverlay>,
) -> Result<Report, BoundReportError> {
    let mut agent = prepare_agent(ctx, name).map_err(BoundReportError::Resolve)?;
    if let Some(overlay) = overlay {
        apply_overlay(&mut agent, overlay)?;
    }
    Ok(compose_report(ctx, agent))
}

/// Apply `overlay` onto a private clone of `agent` (decision 0136 ruling 4).
fn apply_overlay(agent: &mut Agent, overlay: &CrewAgentOverlay) -> Result<(), BoundReportError> {
    if let Some(models) = &overlay.models {
        agent.models = models.clone();
        agent.efforts = resolved_efforts(&agent.models, overlay)?;
        return Ok(());
    }
    if overlay.efforts.is_some() || overlay.uniform_effort.is_some() {
        agent.efforts = resolved_efforts(&agent.models, overlay)?;
    }
    Ok(())
}

/// Derive the effort map for `models` from `overlay`, refusing any effort key
/// that does not appear in `models`.
fn resolved_efforts(
    models: &[String],
    overlay: &CrewAgentOverlay,
) -> Result<BTreeMap<String, String>, BoundReportError> {
    if let Some(efforts) = &overlay.efforts {
        for model in efforts.keys() {
            if !models.contains(model) {
                return Err(BoundReportError::EffortModelMismatch {
                    model: model.clone(),
                    chain: models.to_vec(),
                });
            }
        }
        return Ok(efforts.clone());
    }
    if let Some(level) = &overlay.uniform_effort {
        return Ok(models
            .iter()
            .map(|model| (model.clone(), level.clone()))
            .collect());
    }
    Ok(BTreeMap::new())
}
