//! The run view and its derivation from the applied journal.

use super::*;

#[derive(Serialize)]
pub struct RunView {
    pub entry: Option<EntryView>,
    pub view_version: u32,
    /// `None` when the journal does not fold — never a guessed state.
    pub summary: Option<Summary>,
    pub ruling: Option<Ruling>,
    pub participants: Vec<Participant>,
    pub live: Vec<LiveLine>,
    pub phases: Vec<Phase>,
    /// Run-level facts every surface shows (decision 0016): optional
    /// capability gaps recorded at compile time, and fallbacks that
    /// actually happened.
    pub notices: Vec<RunNotice>,
    /// The run-level boundary fact every run header prints (decision
    /// 0046 ruling 3), derived once.
    pub boundary: RunBoundary,
    pub journal: Vec<JournalRow>,
    /// Every event, unfiltered: the console's `full journal · N events`.
    pub event_count: usize,
    /// The path, the last ruling and the last seats' notes (#503).
    pub dashboard: Dashboard,
    /// What each phase scope and each seat scope keeps, decided by the
    /// terminal's rule (#351), so the browser paints it. Only a surface
    /// that serves the view decides it, by [`RunView::with_scopes`]: the
    /// terminal asks the predicates instead and never pays for it (#624).
    pub scopes: Option<Scopes>,
    /// The four commands, each admitted or refused (#568); empty when the
    /// journal does not fold.
    pub commands: Vec<Offered>,
    /// The actions a console shows disabled, with their reasons (#568).
    pub unavailable: Vec<Disabled>,
    /// The open questions of a run parked by clarify's ruling (#568).
    pub clarify: Option<Clarify>,
    /// The working tree the run was started in, when its pin names one.
    pub worktree: Option<String>,
    /// The recipe the run started under, as its start recorded it (#568).
    pub recipe: Option<String>,
    /// The launch crew bound at start, when present (decision 0136).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crew: Option<CrewView>,
    /// The ordered chain composition pinned at start, when present (decision 0136, Slice 2).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chain: Option<ChainView>,
    /// Digest-bound, single-use operator approvals recorded on this run (decision 0147).
    #[serde(default, skip_serializing_if = "ApprovalsView::is_empty")]
    pub approvals: ApprovalsView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_reads: Option<GateReadSummary>,
    /// Counts from the host proxy on opted-in attempts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub egress: Option<EgressSummary>,
    pub waits: Waits,
}

// ------------------------------------------------------------ entrypoint

/// The whole readout for one run: one derivation, every surface.
pub fn run_view(events: &[EventEnvelope], state: Option<&RunState>) -> RunView {
    let waits = Waits::of(&WaitFact::applied(events, state), &[]);
    RunView::from_events(events, state, waits)
}

/// What a run view reads beside its trail: the live block, the journal's
/// rows, the event count and the dashboard, read whole or by a page.
pub(crate) struct Read {
    pub(crate) live: Vec<LiveLine>,
    pub(crate) journal: Vec<JournalRow>,
    pub(crate) event_count: usize,
    pub(crate) dashboard: Dashboard,
    pub(crate) egress: Option<EgressSummary>,
}

/// The run view of the run whose trail `events` holds: its participants
/// as `scan` read them, its effects as `buckets` holds them, its
/// supersedes as `marks`, and the rest as `read`.
pub(super) fn viewed(
    events: &[EventEnvelope],
    scan: &Scan,
    buckets: &Buckets,
    marks: &BTreeMap<u64, Superseded>,
    read: Read,
    state: Option<&RunState>,
    waits: Waits,
) -> RunView {
    // The ruling the summary carries is the LAST one ruled, so that is
    // the seq an annotation must name for the header line to be marked
    // (decision 0047 ruling 3). Every other ruling's mark reaches the
    // reader through the trail row it was ruled on.
    let last_ruled = events
        .iter()
        .rev()
        .find(|event| event.event_type == EventType::TransitionDecided)
        .and_then(|event| marks.get(&event.seq))
        .cloned();
    let clarify = state.and_then(|state| clarify(events, state));
    RunView {
        view_version: VIEW_VERSION,
        summary: state.map(|state| run_summary::summary_with_waits(state, events, &waits)),
        ruling: ruling_of(
            state.and_then(|state| state.last_decision.as_ref()),
            last_ruled,
        ),
        participants: participants(events, scan),
        live: read.live,
        phases: rail::phase_rail(events, scan, buckets, state),
        notices: run_notices(events),
        boundary: run_boundary(events),
        journal: read.journal,
        event_count: read.event_count,
        dashboard: read.dashboard,
        scopes: None,
        commands: state.map_or_else(Vec::new, commands),
        unavailable: state.map_or_else(Vec::new, |state| {
            // A late supersede in a repaired tail closes no finding the
            // commands show, and a late ruling states none: the same
            // reading the findings list takes (decision 0108 ruling 4).
            let residuals = residual_findings_at(&state.run_id, events, Some(state));
            unavailable(state, &residuals, clarify.as_ref())
        }),
        clarify,
        worktree: worktree(events),
        recipe: brokkr_core::summary::aggregate(events, None).recipe,
        crew: crew::of_events(events),
        chain: chain::of_events(events),
        gate_reads: gate_reads::summarize_run(events),
        egress: read.egress,
        entry: entry::of_events(events),
        approvals: approvals::approvals_of(events, None),
        waits,
    }
}
