//! Candidate selection, session-resume site plans, and start-failure
//! provenance extracted from `engine.rs` (`#288`, decision 0135).

use std::collections::{BTreeMap, BTreeSet};

use brokkr_core::dispatch::bundle_manifest_from_run;
use brokkr_core::envelope::EventType;
use brokkr_core::EventEnvelope;
use brokkr_protocol::native_controls::SealedBroker;
use brokkr_protocol::{AttemptOutcome, AttemptReport, PreSessionRefusal};
use serde_json::Value;

use super::{carry, payloads, refusal_after_start, resume};
use crate::agents::kinds::SeatKinds;
use crate::agents::Candidate;
use crate::bundle::{Bundle, ExecutableBody, StepBody};

/// A driver invocation that got as far as running, or one that never
/// spawned. Spawn failures carry no stderr, and their terminal error
/// names no stderr evidence — the distinction keeps event payloads exactly
/// as they were before this enum existed.
pub(crate) enum DriverRun {
    SpawnFailed(String),
    Ran(AttemptReport),
}

/// A driver's report as the engine receives it from its process, the one
/// point a single seat's and a panel member's report both pass: as it
/// came. Under test alone, a report its fake driver marked is received
/// with its cleanup unresolved (`super::kinds_tests::unresolved_where_marked`;
/// the controller's ruling R17 of 2026-11-22).
pub(super) fn received(report: AttemptReport) -> AttemptReport {
    #[cfg(test)]
    let report = super::kinds_tests::unresolved_where_marked(report);
    report
}

/// The invocation-site tag an agent-resolved site is journaled under:
/// `None` for a single seat, `<member>` for a panel member, `<step>` for
/// a sequence step, `<step>:<member>` for a member inside a step panel —
/// exactly the tags the engine already uses for checkpoints.
pub(super) type Site = Option<String>;

/// The label the site `site` of the seat `site_name` is composed and
/// marked under: the seat's own, or `<seat>:<tag>`.
pub(super) fn site_label(site_name: &str, site: &Site) -> String {
    site.as_ref()
        .map_or_else(|| site_name.to_string(), |tag| format!("{site_name}:{tag}"))
}

/// The candidate chosen for each agent-resolved invocation site of this
/// attempt, derived from journaled facts BEFORE anything spawns. Inline
/// sites are absent from this map, which is what keeps their execute
/// path exactly as it was.
/// Everything this attempt decided per site before anything spawned: the
/// candidate each agent-resolved site runs, and — for each structural
/// site the body walk yields — the resume plan proposed decision 0056
/// gives it.
///
/// One value rather than two because they are one decision, taken at one
/// moment from one journal, and every composite dispatch that needs the
/// candidate needs the plan beside it. Inline sites are absent from
/// `candidates`, which is what keeps their execute path exactly as it
/// was. Only dialect steps are absent from `plans`: they spawn no driver
/// and so carry no stamp and receive no offer. An exec single or member
/// IS planned — its rows name `not applicable` as their model and are
/// stamped like a model site's — and is never offered anything, because
/// no exec row ever carries a confirmed root.
#[derive(Debug, Default)]
pub(super) struct Selection {
    pub(super) carry: Option<carry::CarryPlan>,
    pub(super) candidates: BTreeMap<Site, Candidate>,
    pub(super) plans: BTreeMap<Site, SitePlan>,
    pub(super) kept_sessions: super::kept_sessions::Homes,
    /// The brokers provisioning sealed, by site label (U7d2).
    pub(super) brokers: BTreeMap<String, Vec<SealedBroker>>,
}

impl Selection {
    pub(super) fn new() -> Selection {
        Selection::default()
    }

    pub(super) fn get(&self, site: &Site) -> Option<&Candidate> {
        self.candidates.get(site)
    }

    pub(super) fn insert(&mut self, site: Site, candidate: Candidate) {
        self.candidates.insert(site, candidate);
    }

    pub(super) fn contains_key(&self, site: &Site) -> bool {
        self.candidates.contains_key(site)
    }

    /// This site's resume plan, or `None` for a site that has no model
    /// turn to plan for.
    pub(super) fn plan(&self, site: &Site) -> Option<&SitePlan> {
        self.plans.get(site)
    }
}

/// How far along its chain each agent-resolved site walked for this
/// attempt, beside the candidate that choice produced. Part of the
/// site's owner identity: a chain fallback is a different instance, and
/// the session the first candidate opened is not the second's to rejoin.
pub(super) type ChainIndexes = BTreeMap<Site, usize>;

/// One executing model site's resume plan, decided before anything
/// spawns: its two engine stamps, the session it may rejoin, and the
/// harness version that session was opened under.
#[derive(Debug)]
pub(super) struct SitePlan {
    pub(super) context: resume::SiteContext,
    /// The eligible session as an owned target: the provider ID that
    /// crosses `Body::Resume` plus the persistence locator recorded on
    /// the same confirmed checkpoint (design D6).
    pub(super) offer: Option<resume::ResumeTarget>,
    /// The selected adapter's typed resume assessment for this site
    /// (design D5), carried into the driver's private start context.
    /// `Value::Null` where no adapter answers for the site — an inline
    /// command whose driver no declaration names — which the adapter
    /// reads as unmeasured, never as implicit support. An inline
    /// built-in model driver carries the assessment its adapter
    /// declares, so the preserved shipping Codex work seat is judged
    /// exactly as an agent-resolved one.
    pub(super) assessment: Value,
    /// The harness facts (version and optional wrapper digest) the offered
    /// root was opened under, read off the same row the offer came from so
    /// the adapter can refuse a rejoin whose CLI or composite has moved
    /// underneath it (proposed decision 0056 ruling 5). Absent when no
    /// offer is made.
    pub(super) originating: Option<resume::OriginatingRoot>,
    /// The engine's binding of this site's single `--patch` value to the
    /// compiled leaf layer (design D6 mechanism 1; AS3). `None` when the
    /// argv carries no `--patch` or the value does not bind; the adapter
    /// refuses a present `--patch` beside an absent binding.
    pub(super) route_overlay: Option<resume::RouteOverlay>,
}

/// Every invocation site of a seat body, with the site's fallback chain.
/// Inline sites carry an empty chain.
pub(super) fn invocation_sites(body: ExecutableBody<'_>) -> Vec<(Site, &[Candidate])> {
    match body {
        ExecutableBody::Invocation(invocation) => invocation.chains(None),
        ExecutableBody::Sequence { steps } => steps
            .iter()
            .flat_map(|step| match &step.body {
                StepBody::Invocation(invocation) => invocation.chains(Some(&step.name)),
                StepBody::Dialect { .. } => {
                    vec![(Some(step.name.clone()), &[] as &[Candidate])]
                }
            })
            .collect(),
    }
}

/// Candidate-ending terminal facts for one effect, rebuilt from its journal.
#[derive(Default)]
pub(super) struct ChainFailures(BTreeMap<Site, usize>);

impl ChainFailures {
    pub(super) fn read(
        events: &[EventEnvelope],
        effect_id: &str,
    ) -> Result<Self, refusal_after_start::Unreadable> {
        let mut failures = Self::default();
        for event in events.iter().filter(|event| {
            event.event_type == EventType::EffectFailed
                && event.payload.get("effect_id").and_then(Value::as_str) == Some(effect_id)
        }) {
            let sites: BTreeSet<_> = start_failure_tags(event)
                .chain(
                    refusal_after_start::read(event)?
                        .into_iter()
                        .map(|entry| entry.member),
                )
                .collect();
            for site in sites {
                *failures.0.entry(site).or_default() += 1;
            }
        }
        Ok(failures)
    }
}

fn start_failure_tags(event: &EventEnvelope) -> impl Iterator<Item = Site> + '_ {
    event
        .payload
        .get("start_failure_sites")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            if entry.is_null() {
                Some(None)
            } else {
                entry.as_str().map(|tag| Some(tag.to_owned()))
            }
        })
}

/// Each earlier failed attempt can advance this site once, up to its last link.
pub(super) fn chain_index(failures: &ChainFailures, site: &Site, chain: usize) -> usize {
    failures
        .0
        .get(site)
        .copied()
        .unwrap_or_default()
        .min(chain.saturating_sub(1))
}

/// The per-site selection for this attempt, plus the provenance list the
/// `effect/started` payload carries. `None` when no site is
/// agent-resolved: a non-adopting run's journal gains no field at all.
pub(super) fn select_candidates(
    failures: &ChainFailures,
    body: ExecutableBody<'_>,
) -> (Selection, Option<Value>, ChainIndexes) {
    let mut selection = Selection::new();
    let mut chains = ChainIndexes::new();
    let mut provenance = Vec::new();
    for (site, chain) in invocation_sites(body) {
        if chain.is_empty() {
            continue;
        }
        let index = chain_index(failures, &site, chain.len());
        let candidate = chain[index].clone();
        provenance.push(payloads::into_value(&payloads::SiteProvenanceEntry {
            member: site.as_deref(),
            agent: &candidate.agent,
            model: &candidate.model,
            // The other half of the hire, journaled beside the model it
            // was pinned with (decision 0035 ruling 5). Additive, like
            // `model` before it: a candidate an effortless provider
            // serves carries `null`, and a run journaled before this
            // decision carries no key at all — which is exactly what
            // ruling 6 wants the view to show as absent.
            effort: candidate.effort.as_deref(),
            provider: &candidate.provider,
            chain_index: index,
        }));
        chains.insert(site.clone(), index);
        selection.insert(site, candidate);
    }
    let provenance = (!provenance.is_empty()).then_some(Value::Array(provenance));
    (selection, provenance, chains)
}

/// Is the bundle this attempt runs under the one the run pinned at its
/// first event? The pin carries the engine version, every bundle file's
/// digest, each referenced charter and agent definition, and the adapter
/// declaration digest that authorised each driver — so this single
/// comparison is decision 0030 ruling 4's "an adapter edit, or an engine
/// upgrade between attempts spawns cold", asked of the journal rather
/// than argued from `Engine::resume` refusing the same thing one layer
/// out. Two doors, one answer, and this one is on the path that hands
/// over a session handle.
pub(super) fn pinned_bundle_holds(events: &[EventEnvelope], bundle: &Bundle) -> bool {
    events
        .iter()
        .find(|event| event.event_type == EventType::RunStarted)
        .and_then(|event| event.payload.get("manifest"))
        .and_then(|manifest| bundle_manifest_from_run(manifest).ok())
        .is_some_and(|pinned| pinned == bundle.manifest)
}

/// The session one site may rejoin, from this run's durable evidence.
///
/// A free function rather than a method because it reads nothing but its
/// arguments: the same journal, the same key and the same origin answer
/// the same way in any process, which is what makes an operator's retry
/// after a park derive the offer its predecessor would have (proposed
/// decision 0056 ruling 2). `admitted` is the engine's two gross checks
/// — the run started on this installation and the pinned bundle still
/// holds — passed in already answered because only the engine can ask
/// them.
///
/// The legacy comparison it hands down is decision 0030's own: a
/// checkpoint with no engine stamp predates proposed 0056, so the only
/// ownership evidence it has is the `driver` label and the `provenance`
/// of the attempt that wrote it. New evidence uses `instance_ref`
/// instead, which a SIBLING member's chain movement does not disturb.
pub(super) fn offer_for_site(
    events: &[EventEnvelope],
    key: &resume::SiteKey,
    context: &resume::SiteContext,
    seat: &str,
    started_here: bool,
    pinned_bundle_holds: bool,
    started: &Value,
) -> Option<resume::ResumeTarget> {
    resume::eligible_offer(
        events,
        key,
        context,
        seat,
        started_here,
        pinned_bundle_holds,
        |event: &EventEnvelope| {
            event
                .attempt_id
                .as_deref()
                .and_then(|attempt| {
                    events
                        .iter()
                        .rev()
                        .filter(|e| e.event_type == EventType::EffectStarted)
                        .find(|e| e.attempt_id.as_deref() == Some(attempt))
                })
                .is_some_and(|opened| resume::legacy_instance_holds(&opened.payload, started))
        },
    )
}

/// The harness `bundle` resolves for `site` under `chosen` (decision 0075
/// ruling 2): its candidate's provider and argv, or its `inline` command's.
pub(super) fn site_kinds(
    bundle: &Bundle,
    chosen: &Selection,
    site: &Site,
    inline: &[String],
) -> SeatKinds {
    let provider = chosen.get(site).map(|link| link.provider.as_str());
    (bundle.declared_kinds).seat(provider, argv_for(chosen, site, inline))
}

/// The argv to spawn for one invocation site: the selected candidate's,
/// or the compiled command when the site is inline.
pub(super) fn argv_for<'a>(
    selection: &'a Selection,
    site: &Site,
    inline: &'a [String],
) -> &'a [String] {
    match selection.get(site) {
        Some(candidate) => &candidate.argv,
        None => inline,
    }
}

/// Whether the attempt never crossed the session-acceptance boundary:
/// neither `accepted` nor any checkpoint was observed.
pub(super) fn before_session(report: &AttemptReport) -> bool {
    !report.accepted && report.checkpoints.is_empty()
}

/// The STRUCTURAL fail-to-start predicate (decision 0016): `Failed`, and
/// no `Accepted` ever received, and no checkpoint emitted. No stderr
/// sniffing and no "model not found" regex — the engine pattern-matching
/// a provider's prose to make a control decision is the control-plane
/// repair decision 0001 forbids.
///
/// Once `Accepted` arrives, the attempt can only qualify for the
/// separate provider-refusal rule after start (decision 0170).
///
/// The fourth fact is the engine's own (decision 0053 ruling 5): an
/// attempt this watchdog KILLED is `Failed` because the kill made
/// non-completion determinate, not because anything refused to start.
///
/// Decision 0106 ruling 4's proof that an attempt never executed is this
/// predicate's `start_failure` field AND the events beside it, derived once
/// in [`non_execution`]: the field alone is not the proof.
///
/// The driver died with no chance to say which side of the boundary it
/// was on, so the ambiguity decision 0003 parks on holds — and without
/// this term a vendor that hangs a first turn would walk the chain down
/// every link, each one hanging for a full deadline, and journal
/// per-model start failures for one vendor-wide stall.
///
/// It reads the settled outcome (#403): an attempt whose tree is not
/// proven over is indeterminate, and no fallback starts beside it.
pub(super) fn failed_to_start(report: &AttemptReport) -> bool {
    matches!(report.settled_outcome(), AttemptOutcome::Failed { .. })
        && before_session(report)
        && !report.deadline_killed
        && report.refused.is_none()
}

/// A settled failure carrying a typed provider refusal on the started
/// side of the same acceptance boundary.
pub(super) fn refused_after_start(report: &AttemptReport) -> Option<&PreSessionRefusal> {
    if matches!(report.settled_outcome(), AttemptOutcome::Failed { .. })
        && !before_session(report)
        && !report.deadline_killed
        && report.refused.is_none()
    {
        report.refusal.as_deref()
    } else {
        None
    }
}

/// The fail-to-start fields for a terminal `effect/failed` payload —
/// absent entirely when no agent-resolved site failed to start, so an
/// inline seat's journal is byte-identical to what it always was.
pub(super) fn start_failure_fields(payload: &mut Value, selection: &Selection, sites: Vec<Site>) {
    let journaled: Vec<Value> = sites
        .into_iter()
        .filter(|site| selection.contains_key(site))
        .map(|site| match site {
            None => Value::Null,
            Some(tag) => Value::String(tag),
        })
        .collect();
    if journaled.is_empty() {
        return;
    }
    payload["start_failure"] = Value::Bool(true);
    payload["start_failure_sites"] = Value::Array(journaled);
}
