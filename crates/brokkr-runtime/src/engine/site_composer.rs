//! Cohesive site-composition, serving-record sealing, and site-planning
//! collaborator (`#288`, decision 0135).
//!
//! [`SiteComposer`] owns the per-process network-narrowing probe cache
//! (`network_prefix`, decision 0046 ruling 4) and implements site marking,
//! serving-input sealing, site-plan derivation, and boundary-entry assembly
//! over borrowed bundle and execution context so `Engine` keeps only the
//! drive loop.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use brokkr_core::realms::Boundary;
use brokkr_core::EventEnvelope;
use brokkr_hands::hands::environment::{inherited_git_group_closed, seat_git_environment_for};
use brokkr_hands::hands::{HandsSpec, SEALED_REACH};
use brokkr_protocol::native_controls::{
    SealedBroker, SealedServing, ARTIFACT_ROOT, SERVING_INPUTS,
};
use serde_json::{json, Value};

use super::boxed::{self, artifact_root, ComposeSiteInput};
use super::broker::Authored;
use super::error::{built_boundary, BuiltBoundary};
use super::isolation;
use super::marks::{self, SiteMarks};
use super::payloads;
use super::resume;
use super::route_overlay;
use super::seat_tree::Made;
use super::selection::{
    argv_for, invocation_sites, offer_for_site, pinned_bundle_holds, site_kinds, site_label,
    ChainIndexes, Selection, Site, SitePlan,
};
use super::site_spawn::{expected_state, SiteSpawn, LAUNCH_RECORD};
use crate::agents::Candidate;
use crate::bundle::{Bundle, ExecutableBody, SeatClass, ENGINE_VERSION};

/// Per-attempt site-plan inputs grouped into a parameter object (decision 0071
/// ruling 10).
pub(super) struct SitePlanRequest<'a> {
    pub(super) events: &'a [EventEnvelope],
    pub(super) body: ExecutableBody<'a>,
    pub(super) seat_name: &'a str,
    pub(super) case: Option<&'a str>,
    pub(super) site_name: &'a str,
    pub(super) gate: bool,
    pub(super) selection: &'a Selection,
    pub(super) chains: &'a ChainIndexes,
    pub(super) started: &'a Value,
    pub(super) started_here: bool,
}

/// Borrowed immutable run context used by [`SiteComposer`] when sealing a
/// site's driver input and launch record.
pub(super) struct MarkingContext<'a> {
    pub(super) bundle: &'a Bundle,
    pub(super) boundary: Boundary,
    pub(super) workdir: PathBuf,
    pub(super) run_local: PathBuf,
    pub(super) secrets_store: PathBuf,
    pub(super) reach: &'a Authored,
    pub(super) container: &'a crate::container::ContainerState,
}

/// State-owning site-composition collaborator for [`super::Engine`].
#[derive(Debug, Default)]
pub(super) struct SiteComposer {
    /// Whether the network prefix works on this machine, asked once per
    /// engine process at the first unboxed exec dispatch and remembered
    /// (decision 0046 ruling 4; design DD15). Never journaled.
    pub(super) network_prefix: Option<bool>,
}

impl SiteComposer {
    /// The marks written into a site's driver input, under `boundary`.
    pub(super) fn marks<'a>(bundle: &'a Bundle, boundary: Boundary) -> SiteMarks<'a> {
        SiteMarks { bundle, boundary }
    }

    /// The hands spec this site's canonical family resolved, if any.
    pub(super) fn hands_for(bundle: &Bundle, label: &str) -> Option<HandsSpec> {
        bundle
            .sites
            .get(label)
            .and_then(|facts| facts.hands_spec())
            .cloned()
    }

    /// The boundary that stands at one site: `boundary` for a site with hands,
    /// `None` for a site without (decision 0046 ruling 3).
    pub(super) fn site_boundary(
        bundle: &Bundle,
        boundary: Boundary,
        label: &str,
    ) -> Option<Boundary> {
        Self::marks(bundle, boundary)
            .has_hands(label)
            .then_some(boundary)
    }

    /// Stamp provenance and boundary entries onto an `effect/started` payload.
    pub(super) fn record_sites(
        bundle: &Bundle,
        boundary: Boundary,
        started: &mut Value,
        provenance: Option<Value>,
        body: ExecutableBody<'_>,
        site_name: &str,
        gate: bool,
    ) {
        if let Some(provenance) = provenance {
            started["provenance"] = provenance;
        }
        if let Some(entries) = Self::boundary_entries(bundle, boundary, body, site_name, gate) {
            started["boundary"] = entries;
        }
    }

    /// Which boundary stood at every invocation site of this attempt
    /// (decision 0046 ruling 3; design DD5). `None` when no site declares hands.
    pub(super) fn boundary_entries(
        bundle: &Bundle,
        boundary: Boundary,
        body: ExecutableBody<'_>,
        site_name: &str,
        gate: bool,
    ) -> Option<Value> {
        let step_gate = |tag: &str| -> bool {
            match body {
                ExecutableBody::Sequence { steps } => steps
                    .iter()
                    .find(|step| tag == step.name || tag.starts_with(&format!("{}:", step.name)))
                    .map_or(gate, |step| step.class == SeatClass::Gate),
                _ => gate,
            }
        };
        let mut any_hands = false;
        let entries: Vec<Value> = invocation_sites(body)
            .into_iter()
            .map(|(site, _)| {
                let label = site_label(site_name, &site);
                let site_b = Self::site_boundary(bundle, boundary, &label);
                any_hands |= site_b.is_some();
                payloads::into_value(&payloads::SiteBoundaryEntry {
                    member: site.as_deref(),
                    boundary: Boundary::recorded(site_b),
                    gate: site.as_deref().map_or(gate, step_gate),
                })
            })
            .collect();
        any_hands.then_some(Value::Array(entries))
    }

    /// Stamp capability marks, route credentials, launch record, and sealed
    /// serving inputs onto `input` and `spawn` (decision 0065 rulings 4–5).
    pub(super) fn mark_serving(
        ctx: &MarkingContext<'_>,
        target: (&str, Option<&Candidate>),
        served: (&[SealedBroker], Option<&HandsSpec>),
        sink: (Option<&mut SiteSpawn>, &mut Value),
    ) {
        let (label, link) = target;
        let (brokers, hands) = served;
        let (spawn, input) = sink;
        let facts = ctx.bundle.sites.get(label);
        let outcome = marks::outcome_at(facts, link);
        Self::marks(ctx.bundle, ctx.boundary).capabilities(label, link, input);
        let Some(spawn) = spawn else {
            input["launch_arguments"] = Value::Null;
            return;
        };
        marks::stamp_route_credential(facts, link, &ctx.secrets_store, spawn, input);
        input["launch_arguments"] = spawn.launch_arguments();
        if input.get(LAUNCH_RECORD).is_some() {
            spawn.refusal.get_or_insert_with(|| {
                format!(
                    "dispatch refused: the input arrived carrying a private launch record \
                     ('{LAUNCH_RECORD}') before the engine sealed one; a recipe, a result or a \
                     context cannot supply the record, even one equal to the engine's (decision \
                     0065 slice one, design D5.7)"
                )
            });
        }
        if input.get(SERVING_INPUTS).is_some() {
            spawn.refusal.get_or_insert_with(|| {
                format!(
                    "dispatch refused: the input arrived carrying sealed serving inputs \
                     ('{SERVING_INPUTS}') before the engine sealed any; a recipe, a result or a \
                     context cannot supply them, even ones equal to the engine's (rebuild unit \
                     14a2; design D5.7)"
                )
            });
        }
        crate::container::refuse_unsealed_container_serve(input, &mut spawn.refusal);
        spawn.record = None;
        spawn.serving = None;
        let Some(outcome) = outcome else {
            return;
        };
        let artifacts = artifact_root(&ctx.run_local);
        let launch = spawn.egress.clone();
        let reach = launch
            .as_ref()
            .map(|launch| launch.sealed())
            .or_else(|| hands.and_then(|spec| ctx.reach.sealed(spec)));
        let sealed = expected_state(outcome, link, facts)
            .map_err(|refusal| refusal.to_string())
            .and_then(|expected| {
                let site = (link, facts);
                let boxed = (&ctx.bundle.executable, &*ctx.workdir, &*artifacts, reach);
                let served = isolation::served(
                    spawn,
                    site,
                    ctx.boundary,
                    boxed,
                    (brokers, hands),
                    ctx.container,
                );
                let serving = served.map_err(|unsealed| unsealed.to_string())?;
                spawn
                    .seal(expected)
                    .map_err(|refusal| refusal.to_string())?;
                spawn.serving = Some(serving);
                Ok(())
            });
        match sealed {
            Ok(()) => {
                input["launch_arguments"] = spawn.launch_arguments();
                input[ARTIFACT_ROOT] = json!(artifacts.to_string_lossy());
                input[SEALED_REACH] = serde_json::to_value(reach).unwrap_or_default();
                if let Some(options) = ctx.container.sealed_container(ctx.boundary, &ctx.workdir) {
                    input[brokkr_hands::hands::CONTAINER_SERVE] =
                        serde_json::to_value(&options).unwrap_or_default();
                }
                input[LAUNCH_RECORD] = spawn.launch_record();
                input[SERVING_INPUTS] = spawn
                    .serving
                    .as_ref()
                    .map_or(Value::Null, SealedServing::value);
            }
            Err(reason) => {
                spawn.refusal.get_or_insert(reason);
            }
        }
    }

    /// Derive every executing model site's structural identity, owner identity,
    /// session-rejoin offer, assessment, and route-overlay binding (proposed
    /// decision 0056 rulings 1–2).
    pub(super) fn site_plans(
        bundle: &Bundle,
        boundary: Boundary,
        workdir: &Path,
        req: SitePlanRequest<'_>,
    ) -> BTreeMap<Site, SitePlan> {
        let holds = pinned_bundle_holds(req.events, bundle);
        let marks = Self::marks(bundle, boundary);
        let mut plans = BTreeMap::new();
        for entry in resume::structural_sites(req.body, req.seat_name, req.case, req.gate) {
            let label = site_label(req.site_name, &entry.site);
            let context = resume::SiteContext::new(
                entry.key.digest(),
                resume::InstanceKey::new(
                    req.selection.get(&entry.site),
                    req.chains.get(&entry.site).copied(),
                    argv_for(req.selection, &entry.site, &entry.command),
                    &bundle.manifest,
                    &label,
                    ENGINE_VERSION,
                    entry.class,
                    Self::site_boundary(bundle, boundary, &label),
                )
                .digest(),
                entry.class,
            )
            .of_harness(
                site_kinds(bundle, req.selection, &entry.site, &entry.command),
                marks.standing(&label),
            );
            let offer = offer_for_site(
                req.events,
                &entry.key,
                &context,
                req.seat_name,
                req.started_here,
                holds,
                req.started,
            );
            let originating = offer
                .as_ref()
                .and_then(|_| resume::originating_root(req.events, &context.site_ref));
            let assessment = resume::site_assessment(
                &context.kinds,
                req.selection.get(&entry.site),
                bundle.sites.get(&label),
            );
            let declared = req
                .selection
                .get(&entry.site)
                .and_then(|candidate| candidate.route_overlay.as_ref());
            let route_overlay = route_overlay::route_overlay_binding(
                bundle,
                argv_for(req.selection, &entry.site, &entry.command),
                workdir,
                declared,
            );
            plans.insert(
                entry.site,
                SitePlan {
                    context: context.offered(req.events, &entry.key, offer.as_ref()),
                    offer,
                    assessment,
                    originating,
                    route_overlay,
                },
            );
        }
        plans
    }

    /// Whether the network prefix stands here: asked of the kernel once per
    /// engine process, in the dispatch's environment, and remembered (design
    /// DD15). Linux only; nothing anywhere reports the answer.
    #[cfg(target_os = "linux")]
    pub(super) fn network_narrowing(
        &mut self,
        env: &BTreeMap<String, String>,
        env_os: Option<&BTreeMap<OsString, OsString>>,
        uid: u32,
        gid: u32,
    ) -> bool {
        *self.network_prefix.get_or_insert_with(|| match env_os {
            Some(os_env) => super::seat_tree::probe_network_prefix_os(os_env, uid, gid),
            None => brokkr_hands::hands::probe_network_prefix(env, uid, gid),
        })
    }

    /// Off every other host: no `unshare` to ask, no probe spawned.
    #[cfg(not(target_os = "linux"))]
    pub(super) fn network_narrowing(
        &mut self,
        _env: &BTreeMap<String, String>,
        _env_os: Option<&BTreeMap<OsString, OsString>>,
        _uid: u32,
        _gid: u32,
    ) -> bool {
        false
    }
}

/// Assemble one [`SiteSpawn`] from the site's compiled facts, prepared box
/// root, unboxed scratch tree, and sealed reach (`#288`, decision 0135).
pub(super) struct ComposeInputs<'a> {
    pub(super) label: Option<&'a str>,
    pub(super) gate: bool,
    pub(super) command: Vec<String>,
    pub(super) hands: Option<&'a HandsSpec>,
    pub(super) link: Option<&'a Candidate>,
    pub(super) result_path: &'a str,
    pub(super) made: Made,
    pub(super) unrooted: Option<boxed::Unprepared>,
}

impl SiteComposer {
    pub(super) fn compose(ctx: &MarkingContext<'_>, inputs: ComposeInputs<'_>) -> SiteSpawn {
        let boundary = match inputs.hands {
            None => BuiltBoundary::Open,
            Some(_) => built_boundary(ctx.boundary).expect("the entry fence admitted these hands"),
        };
        let class = if inputs.gate {
            SeatClass::Gate
        } else {
            SeatClass::Work
        };
        let facts = inputs.label.and_then(|label| ctx.bundle.sites.get(label));
        let artifacts = artifact_root(&ctx.run_local);
        let sealed = inputs.hands.and_then(|spec| ctx.reach.sealed(spec));
        let launch = match super::egress::Launch::prepare(
            inputs.hands.filter(|_| inputs.unrooted.is_none()),
            sealed,
        ) {
            Ok(launch) => launch,
            Err(error) => {
                let mut refused = SiteSpawn::inherit(inputs.command);
                refused.refusal = Some(error.to_string());
                inputs.made.apply(inputs.unrooted, &mut refused);
                return refused;
            }
        };
        let sealed = launch.as_ref().map(|launch| launch.sealed()).or(sealed);
        let mut spawn = SiteSpawn {
            charter: facts.and_then(|facts| facts.charter.clone()),
            ..boxed::compose_site_with(ComposeSiteInput {
                facts,
                boundary,
                class,
                command: inputs.command,
                hands: inputs.hands,
                candidate: inputs.link,
                workdir: &ctx.workdir,
                boxed: (&ctx.bundle.executable, &artifacts, sealed),
                roots: &ctx.bundle.roots,
                result_path: inputs.result_path,
                unboxed: inputs.made.unboxed(),
                container: ctx.container,
            })
        };
        inputs.made.apply(inputs.unrooted, &mut spawn);
        if let Some(launch) = launch {
            launch.attach(&mut spawn);
        }
        if ctx.boundary == Boundary::Container {
            let (key, value) = seat_git_environment_for(&ctx.workdir);
            let (count, zero) = inherited_git_group_closed();
            let overrides = [(key.into(), value.into()), (count.into(), zero.into())].into();
            spawn.env = crate::snapshot::overlay_env(&spawn.env, overrides);
        }
        spawn
    }
}

#[cfg(test)]
mod tests;
