//! The engine's kept-session homes (decision 0161). An opted-in site's
//! first recorded start owns its directory in the keyed seat tree.

use std::collections::BTreeMap;
use std::path::Path;

use brokkr_core::fold::{fold, RunState};
use brokkr_core::{EventEnvelope, EventType};
use brokkr_protocol::adapter_data::KEPT_SESSION_HOME;
use serde::Deserialize;
use serde_json::{json, Value};
use uuid::Uuid;

use super::dispatch::Dispatch;
use super::seat_tree::{self, Unready};
use super::selection::{Selection, Site};
use super::{AttemptIds, Engine, SEAT_SCRATCH};

const KEPT_SITES: &str = "kept_session_sites";

#[derive(Debug, thiserror::Error)]
pub(super) enum PreparationError {
    #[error("the input already carries the engine's private {KEPT_SESSION_HOME} key")]
    Supplied,
    #[error("the kept-session history does not fold: {0}")]
    History(#[from] brokkr_core::fold::FoldError),
    #[error("the kept-session start record is malformed: {0}")]
    Started(#[from] serde_json::Error),
    #[error("the kept-session start record names an invalid attempt id: {0}")]
    Attempt(#[from] uuid::Error),
    #[error("the kept-session home is not UTF-8: '{}'", .0.display())]
    Unspelled(std::path::PathBuf),
    #[error(transparent)]
    Tree(#[from] Unready),
}

#[derive(Deserialize)]
struct Started<'a> {
    effect_id: &'a str,
    attempt_id: &'a str,
    kept_session_sites: Vec<&'a str>,
}

#[derive(Clone, Copy)]
pub(crate) struct Owner<'a> {
    pub(crate) attempt: &'a str,
    effect: &'a str,
}

pub(crate) fn owners<'a>(
    events: &'a [EventEnvelope],
    state: &RunState,
) -> Result<BTreeMap<&'a str, Owner<'a>>, serde_json::Error> {
    let mut owners = BTreeMap::new();
    for event in events.iter().filter(|event| {
        event.event_type == EventType::EffectStarted
            && state.applies(event.seq)
            && event.payload.get(KEPT_SITES).is_some()
    }) {
        let start = Started::deserialize(&event.payload)?;
        for site in start.kept_session_sites {
            owners.entry(site).or_insert(Owner {
                attempt: start.attempt_id,
                effect: start.effect_id,
            });
        }
    }
    Ok(owners)
}

fn declared(selection: &Selection) -> impl Iterator<Item = (&Site, &str)> {
    selection.plans.iter().filter_map(|(site, plan)| {
        let context = &plan.context;
        (context.kinds.keeps_sessions_in_engine_tree()
            && context
                .standing
                .is_some_and(|standing| standing.hands == "none"))
        .then_some((site, context.site_ref.as_str()))
    })
}

/// Record declarations before any home is made. The first applied declaration
/// for each structural site owns that site's home throughout this run.
pub(super) fn record_sites(selection: &Selection, start: &mut Value) {
    let sites: Vec<_> = declared(selection).map(|(_, site)| site).collect();
    if !sites.is_empty() {
        start[KEPT_SITES] = json!(sites);
    }
}

#[derive(Debug, Default)]
pub(super) struct Homes(BTreeMap<Site, String>);

impl Homes {
    pub(super) fn stamp(&self, site: &Site, input: &mut Value) {
        if let Some(home) = self.0.get(site) {
            input[KEPT_SESSION_HOME] = json!(home);
        }
    }
}

/// Place only the selected, declared homes. The seat-tree record precedes
/// the protected walk, even when recovering a start interrupted before mkdir.
pub(super) fn prepare(
    engine: &mut Engine,
    at: &Dispatch<'_>,
    selection: &Selection,
    input: &Value,
) -> Result<Homes, PreparationError> {
    if input.get(KEPT_SESSION_HOME).is_some() {
        return Err(PreparationError::Supplied);
    }
    let mut sites = declared(selection).peekable();
    if sites.peek().is_none() {
        return Ok(Homes::default());
    }

    let state = fold(at.events)?;
    let history = owners(at.events, &state)?;
    let current = Owner {
        effect: at.effect_id,
        attempt: at.attempt_id,
    };
    let mut homes = BTreeMap::new();
    for (site, name) in sites {
        let owner = history.get(name).copied().unwrap_or(current);
        homes.insert(site.clone(), place(engine, owner, name)?);
    }
    Ok(Homes(homes))
}

fn place(engine: &mut Engine, owner: Owner<'_>, site: &str) -> Result<String, PreparationError> {
    let attempt = Uuid::parse_str(owner.attempt)?.to_string();
    let ids = AttemptIds::new(owner.effect, &attempt);
    let anchor = seat_tree::recorded_anchor(engine, ids)?;
    let below = Path::new(SEAT_SCRATCH)
        .join(attempt.as_str())
        .join(format!("kept-{site}"));
    let path = anchor.path().join(&below);
    let spelled = path
        .to_str()
        .ok_or(PreparationError::Unspelled(path.clone()))?;
    let held = seat_tree::private_with(seat_tree::kept, ids.attempt, &anchor, &below)?;
    seat_tree::recheck_dir(ids.attempt, &anchor, &below, &held)?;
    Ok(spelled.to_owned())
}

#[cfg(test)]
pub(super) fn install_test_adapters(engine: &mut Engine, folder: &Path) {
    let path = folder.join("kept-adapters");
    std::fs::create_dir(&path).unwrap();
    for (name, data) in [
        (
            "opencode.json",
            include_bytes!("../../../../docs/examples/adapters/opencode.json").as_slice(),
        ),
        (
            "pi.json",
            include_bytes!("../../../../docs/examples/adapters/pi.json").as_slice(),
        ),
    ] {
        std::fs::write(path.join(name), data).unwrap();
    }
    engine.bundle.declared_kinds =
        crate::agents::DeclaredKinds::of(Some(&crate::agents::Adapters::load(&path).unwrap()));
}

#[cfg(test)]
mod tests;
