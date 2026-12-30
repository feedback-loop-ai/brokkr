//! The durable engine loop. Every external effect is requested durably
//! before execution and completed, failed, cancelled, or marked
//! indeterminate by a later event (decision 0003). The loop derives its
//! next action purely from `fold(journal)` + the pinned bundle; nothing
//! in here decides a transition — only the policy does.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;

use brokkr_core::dispatch::DispatchEnvelopeV2;
#[cfg(test)]
use brokkr_core::dispatch::DispatchError;
use brokkr_core::envelope::EventType;
use brokkr_core::fold::{Run, RunState};
use brokkr_core::park::Park;
use brokkr_core::realms::Boundary;
use brokkr_core::EventEnvelope;
use brokkr_hands::hands::HandsSpec;
use brokkr_protocol::native_controls::SealedBroker;
use brokkr_store::Store;
#[cfg(test)]
use brokkr_store::StoreError;
use serde_json::Value;

use crate::agents::Candidate;
use crate::bundle::{Bundle, ExecutableBody};
// The test modules reach these through `use super::*`.
#[cfg(test)]
use crate::agents::Lowering;
#[cfg(test)]
use crate::bundle::{
    Aggregate, HandsState, Invocation, PanelMember, SeatClass, SequenceStep, SiteFacts, StepBody,
};
#[cfg(test)]
use crate::bundle::{SeatBody, ENGINE_VERSION};
#[cfg(test)]
use brokkr_core::fold::{Cursor, OperatorCommand};
#[cfg(test)]
use brokkr_protocol::native_controls::{
    flatten, AllowIntent, Application, HandsIntent, LaunchRecord, Origin, SandboxIntent,
    SealedServing, Segment, TemplateExpectation, SERVING_INPUTS,
};
#[cfg(test)]
use brokkr_protocol::process::SpawnEnv;
#[cfg(test)]
use brokkr_protocol::AttemptOutcome;
#[cfg(test)]
use brokkr_protocol::{AttemptReport, Cleanup};
#[cfg(test)]
use error::unbuilt_slice;
#[cfg(test)]
use selection::offer_for_site;
#[cfg(test)]
use serde_json::json;
#[cfg(test)]
use serde_json::Map;
#[cfg(test)]
use std::path::Path;
#[cfg(test)]
use std::process::Command;

mod agents_md;
mod approval;
pub mod artifacts;
pub(crate) mod boxed;
mod broker;
use boxed::artifact_root;
pub use broker::evidence;
// The test modules compare a box's argv through `use super::*`.
#[cfg(test)]
use boxed::hands_command;
mod attempt_stderr;
mod capability_calls;
mod carry;
mod checkpoints;
mod contention;
pub(crate) mod cooldown;
mod cursor;
mod decide;
mod dispatch;
mod drive_end;
pub(crate) use dispatch::{spawn_site, Door};
pub use drive_end::DriveEnd;
mod effect_replay;
mod egress;
mod fence;
mod gate_read;
pub(crate) mod heads;
mod input;
pub(crate) mod launch_refusal;
use capability_calls::Calls;
use checkpoints::Checkpoints;
pub use launch_refusal::{
    ExpectedStateRefusal, InlineCodexDoorRefusal, SealRefusal, VerifyRecordRefusal,
    VerifyServingRefusal,
};
mod isolation;
pub(crate) mod journal;
pub(crate) mod kept_sessions;
pub use isolation::{sealed_isolation, serving_inputs};
pub use journal::EngineStore;
use journal::JournalFence;
mod manifest_diff;
mod marks;
use manifest_diff::manifest_diff;
mod non_execution;
#[doc(hidden)]
pub use marks::SiteMarks;
mod operator;
mod panel;
#[cfg(test)]
mod panel_tests;
mod payloads;
mod private_git;
pub(crate) mod worktree;
pub use worktree::git_head;
mod replay;
mod route_overlay;
pub(crate) mod seat_tree;
pub(crate) mod sequence;
pub(in crate::engine) use seat_tree::AttemptIds;
pub(crate) mod start;
pub(crate) use start::verify_dispatch_bundle_bounds;
mod usage;
mod verdict;
use operator::operator_stop_reason;
#[cfg(test)]
use panel::panel_outcome;
#[cfg(test)]
use panel::start_failure_sites;
#[cfg(test)]
use panel::PanelAt;
// The test modules build a member's run through `use super::*`.
#[cfg(test)]
use panel::MemberRun;
// The test modules reach the racing twins, the fold, and the vocabulary
// they command and refuse in, through `use super::*`.
#[cfg(test)]
use brokkr_core::fold::{
    fold,
    OperatorCommand::{Retry, Stop},
    ParkReason, Refusal,
};
pub use carry::CarryRefusal;
pub use operator::{
    apply_fenced_operator_command, conclude, conclude_in_journal, named_cause, operator_approve,
    operator_classify, operator_classify_in_journal, operator_command, operator_command_in_journal,
    operator_reject, operator_repair, operator_repair_in_journal, operator_settle, operator_stop,
    operator_stop_in_journal, operator_supersede, operator_supersede_in_journal, ApprovalOpRefusal,
    ApproveAsk, Cause, CauseRefusal, CitedStore, CommandWord, ConcludeRefusal, FencedCommand,
    FencedCommandOutcome, Flag, MemberRetryOutcome, Named, RejectAsk, Repair, Settle, Supersede,
    Verb,
};
#[cfg(test)]
use operator::{
    apply_fenced_racing, conclude_as, conclude_racing_as, operator_command_racing,
    operator_supersede_racing, riding_attempt, stop_as, stop_racing_as, FENCE_ATTEMPTS,
};

mod error;
mod phase_guard;
mod refusal_after_start;
mod selection;
mod single_seat;
mod site_composer;
mod site_spawn;
use site_composer::{ComposeInputs, MarkingContext, SiteComposer, SitePlanRequest};

pub(crate) use error::built_boundary;
use error::{charter_moved, refuse_moved_charter, refuse_unbuilt, Indeterminate, Unproven};
pub use error::{
    BuiltBoundary, Conflict, EngineError, HeldWait, Live, SettleRefusal, Unadmitted, Unknown,
    UnprovenWhy, Unrooted, Unroutable,
};
use phase_guard::{
    arms_effect_gate_head, artifact_failures, artifact_problem, copy_secret_binding_facts,
    docs_class, gate_evidence, is_commit_id, moved_capability_input, operated_repo, tag_member,
    PhaseGuard,
};
pub(crate) use phase_guard::{RESULTS, SEAT_SCRATCH};
pub use private_git::PrivateGitError;
use selection::{
    argv_for, chain_index, failed_to_start, invocation_sites, received, select_candidates,
    site_kinds, site_label, start_failure_fields, DriverRun, Selection, Site, SitePlan,
};
#[cfg(test)]
use site_spawn::exec_segments;
use site_spawn::{behind, compose_segments, script_directory, supplied, Composing};
pub use site_spawn::{
    compose_site, compose_site_at, expected_state, result_door, verify_record, SiteSpawn, Unboxed,
    LAUNCH_RECORD,
};
pub(crate) use site_spawn::{composed, is_exec_dispatch, network_prefix_if, stamp_boundary};

/// The phase a running cursor stands in, or the breach worded as `site`.
fn phase_of(state: &RunState, site: &'static str) -> Result<String, EngineError> {
    let missing = || EngineError::Invariant("cursor has phase", site.into());
    state.phase.clone().ok_or_else(missing)
}

/// Mutable resources for one dispatch or recovery, through its last
/// settlement attempt under contention. Retry identity is rebuilt from
/// the journal. Nothing here is an input to the next turn.
#[derive(Default)]
struct AttemptState {
    approved: Option<approval::ApprovedTarget>,
    /// What this retry will journal and the routes its waits refused.
    answers: Vec<brokkr_core::ProbeAnswer>,
    refused: Vec<(String, String)>,
    /// The running effect's checked spans and their observations (`heads.rs`).
    /// Each armed span checks the head and tracked tree, keeps a match as an
    /// observation, or journals a mismatch as evidence on the resulting park.
    /// An `Err` with no terminal event abandons the span before the next effect.
    spans: heads::Spans,
    /// What the dispatched gate effect's success records as `covered`
    /// (decision 0109 ruling 7), spent by its terminal event.
    covering: Option<verdict::Covering>,
    /// Active opt-in gate-read state for the dispatched attempt (decision 0109;
    /// decision 0154), spent by its terminal event alongside `covering`.
    active_gate_read: Option<gate_read::ActiveGateRead>,
    active_idempotency_key: Option<String>,
    /// Site labels that ran past acceptance in the composite attempt currently
    /// landing (sequence steps or panel members), moved into [`contention::HeldOutcome`] if
    /// journal contention holds the terminal back. Never journaled.
    active_sites: Vec<String>,
    /// The attempt's terminal event a peer's lock kept out, carried to
    /// the lawful end (#394). Never journaled as such.
    held_outcome: Option<contention::HeldOutcome>,
    usage: usage::Pending,
    /// The writer lease the attempt in flight was admitted under (U8a2a).
    held: Option<broker::Held>,
    /// The reach its admission sealed, which its every box is built from.
    reach: broker::Authored,
    /// Staged private Git common directory for a boxed attempt in a linked
    /// worktree, promoted at attempt end (decision 0138 ruling 7).
    private_git: Option<(
        brokkr_hands::hands::GitScope,
        brokkr_hands::hands::SeatGitStore,
    )>,
    stderr: attempt_stderr::AttemptStderr,
}

impl AttemptState {
    /// A committed terminal spends the executed sites and transfers
    /// any diagnostic to the drive, even when the projection lagged.
    fn landed(
        &mut self,
        event: EventType,
        attempt_id: Option<&str>,
        ready: &mut attempt_stderr::Ready,
    ) {
        self.active_sites.clear();
        ready.landed(event, attempt_id, self.stderr.active.take());
    }
}

pub struct Engine {
    entry: Option<brokkr_core::entry::RunEntry>,
    pub store: EngineStore,
    pub bundle: Bundle,
    pub run_id: String,
    pub feature: String,
    /// The operated repository, resolved once by `operated_repo`: the
    /// tree seats work in and every git fact reads.
    pub repo: PathBuf,
    /// The world this run was invoked into (decision 0023), when a map was in effect. It is
    /// pinned into the run manifest at start, so this field is the run's *live* copy of a fact
    /// the journal already answers for; the facts a decision records are keyed by the realm the
    /// repository is, when the map names one.
    pub world: Option<crate::realms::World>,
    /// Operator-side secrets store override (decision 0012). Defaults to `secrets.env` in the
    /// run-local directory. The engine only ever threads this PATH (plus declared names) into the
    /// driver start input — values are resolved by the exec driver at spawn time; no store read
    /// exists anywhere in brokkr-runtime.
    pub secrets_file: Option<PathBuf>,
    /// The store's place, resolved from its configured spelling once and
    /// kept for the run (U8h, ruling 18): [`Self::kept_store`].
    store_place: std::sync::OnceLock<boxed::KeptStore>,
    /// The folder's `state/` the run's results, scratch and secrets stand
    /// in (decision 0083), handed by the launch; `None` is `<workdir>/.forge`.
    pub(crate) state: Option<PathBuf>,
    /// The cool-down seam: the host file the launch found, the clock and
    /// sleep the wait reads, and waits carried across turns (decisions 0071 and 0103).
    pub(crate) cooldown: cooldown::Seam,
    approvals: approval::ApprovalDispatch,
    /// Every HEAD read the engine takes (decision 0109 ruling 7).
    heads: heads::HeadReads,
    trees: heads::TreeReads,
    /// The boundary every site with hands is composed from (decision
    /// 0046 ruling 1): the compiled bundle's word, set once at entry and
    /// never re-read from a map, so the pinned word and the world the run
    /// was started with cannot disagree (design DD3).
    pub boundary: Boundary,
    executor: Option<Box<dyn brokkr_hands::turn::TurnExecutor>>,
    pub(crate) container: crate::container::ContainerState,
    site_composer: SiteComposer,
    replay: replay::Replay,
    attempt: AttemptState,
    /// Causal link and optimistic head fence (decision 0029; `#288`).
    fence: JournalFence,
    /// The run's lock while this process drives it (decision 0108 ruling
    /// 1), taken before the first append and let go as the engine is.
    run_lock: Option<crate::run_lock::RunLock>,
    stderr: attempt_stderr::Ready,
    told: Box<dyn std::io::Write + Send>,
}

/// The fields every constructor leaves at its start: no world, no pending
/// cause, no secrets, no state, and the real cool-down clock. A constructor
/// sets the fields that are its own after it.
fn shell(
    store: EngineStore,
    bundle: Bundle,
    run_id: String,
    feature: String,
    repo: PathBuf,
) -> Engine {
    let heads = heads::HeadReads::for_bundle(&bundle);
    let trees = heads::TreeReads::for_bundle(&bundle);
    Engine {
        entry: None,
        store,
        boundary: bundle.boundary,
        executor: None,
        container: Default::default(),
        bundle,
        run_id,
        feature,
        repo,
        store_place: Default::default(),
        world: None,
        secrets_file: None,
        state: None,
        cooldown: Default::default(),
        approvals: Default::default(),
        heads,
        trees,
        site_composer: Default::default(),
        replay: Default::default(),
        attempt: AttemptState::default(),
        fence: Default::default(),
        run_lock: None,
        stderr: Default::default(),
        told: Box::new(std::io::stderr()),
    }
}

impl Engine {
    /// The store, after letting this process's run lock go, as a test
    /// handing the journal to the next process does.
    #[cfg(test)]
    pub(crate) fn into_store(mut self) -> Store {
        self.run_lock = None;
        self.store.into_sqlite().expect("sqlite test store")
    }

    /// Let the run lock go, as a test that simulates this driver ending
    /// does. Production never calls it: a live engine holds its run.
    #[cfg(test)]
    pub(crate) fn release_run_lock(&mut self) {
        self.run_lock = None;
    }

    pub(crate) fn release_run_lock_for_handoff(&mut self) {
        self.run_lock = None;
    }

    /// The journaled run-level entry, when the operator named one.
    pub fn entry(&self) -> Option<&brokkr_core::entry::RunEntry> {
        self.entry.as_ref()
    }

    fn fixes_docs_only(&self, repo: &std::path::Path, phase: &str, head: &str) -> Option<bool> {
        let events = self.store.load(&self.run_id).ok()?;
        PhaseGuard::fixes_docs_only(&events, repo, phase, head, self.hands_boundary())
    }

    fn enter_phase(&mut self, phase: &str, state: &RunState) -> Result<(), EngineError> {
        let seat = self.bundle.seats.get(phase);
        if let Some(seat) = seat {
            if seat.body.selected(state.strategy_for(phase)).is_none() {
                let reason = format!(
                    "SELECT-NO-DEFAULT: seat '{phase}' selects on strategy, but the journal carries no matching triage result and the seat has no default"
                );
                self.park(&Park::ruled(reason))?;
                return Ok(());
            }
        }
        let payload = PhaseGuard {
            bundle: &self.bundle,
            heads: &self.heads,
            repo: &self.repo,
        }
        .phase_entered_payload(phase, state);
        self.append(EventType::PhaseEntered, payload, None)?;
        Ok(())
    }

    pub fn start(
        store: Store,
        bundle: Bundle,
        feature: &str,
        repo: Option<PathBuf>,
    ) -> Result<Engine, EngineError> {
        Engine::start_in_world(store, bundle, feature, repo, None, None)
    }

    /// Start a run inside a world (decision 0023). The map is pinned by
    /// content hash AND embedded verbatim into the run manifest — which
    /// rides inside `run/started` — so "what world did this run believe
    /// in?" is answerable from the journal alone, forever, whatever
    /// later became of the file. With no map the manifest is byte-for-
    /// byte the one this engine has always written.
    pub fn start_in_world(
        store: Store,
        bundle: Bundle,
        feature: &str,
        repo: Option<PathBuf>,
        world: Option<crate::realms::World>,
        entry: Option<brokkr_core::entry::RunEntry>,
    ) -> Result<Engine, EngineError> {
        Self::start_in_store(
            EngineStore::sqlite(store),
            bundle,
            feature,
            repo,
            (world, entry),
            (None, None, None),
        )
    }

    pub(crate) fn start_in_store(
        store: EngineStore,
        bundle: Bundle,
        feature: &str,
        repo: Option<PathBuf>,
        context: start::StartContext,
        started: start::StartArgs<'_>,
    ) -> Result<Engine, EngineError> {
        Self::start_with_executor(store, bundle, feature, repo, context, started, None)
    }

    /// Start a Looper-bound run under the exact wire run id and immutable
    /// dispatch envelope. The ordinary bundle manifest remains recoverable
    /// for resume compatibility, while the stored/exported manifest is v2.
    pub fn start_with_dispatch(
        store: Store,
        bundle: Bundle,
        feature: &str,
        repo: Option<PathBuf>,
        dispatch: DispatchEnvelopeV2,
        secrets_store: Option<&str>,
    ) -> Result<Engine, EngineError> {
        Self::start_with_dispatch_in_store(
            EngineStore::sqlite(store),
            bundle,
            feature,
            repo,
            dispatch,
            secrets_store,
        )
    }

    pub(crate) fn start_with_dispatch_in_store(
        mut store: EngineStore,
        bundle: Bundle,
        feature: &str,
        repo: Option<PathBuf>,
        dispatch: DispatchEnvelopeV2,
        secrets_store: Option<&str>,
    ) -> Result<Engine, EngineError> {
        let (run_id, lock) =
            start::dispatched(&mut store, &bundle, feature, dispatch, secrets_store)?;
        let mut engine = shell(
            store,
            bundle,
            run_id,
            feature.to_string(),
            operated_repo(repo),
        );
        engine.run_lock = lock;
        Ok(engine)
    }

    /// Supply an explicit host file path for deterministic cooldown testing
    /// without mutating process environment variables (decision 0071 ruling 9).
    #[doc(hidden)]
    pub fn with_cooldown_host(mut self, host: PathBuf) -> Self {
        self.cooldown.host = Some(host);
        self
    }

    /// Closure seam over [`Engine::drive`] (decision 0071 ruling 2, decision
    /// 0147) invoking optional one-shot hooks immediately before
    /// atomic approval consumption and immediately before driver handoff
    /// candidate re-verification.
    #[doc(hidden)]
    pub fn drive_with_before_consume(
        &mut self,
        hook: impl FnOnce() + Send + 'static,
    ) -> Result<DriveEnd, EngineError> {
        self.approvals.seams.before_consume = Some(Box::new(hook));
        let outcome = self.drive();
        self.approvals.seams = approval::ApprovalSeams::default();
        outcome
    }

    #[doc(hidden)]
    pub fn drive_with_before_handoff(
        &mut self,
        hook: impl FnOnce(&std::path::Path) + Send + 'static,
    ) -> Result<DriveEnd, EngineError> {
        self.approvals.seams.before_handoff = Some(Box::new(hook));
        let outcome = self.drive();
        self.approvals.seams = approval::ApprovalSeams::default();
        outcome
    }

    /// Drive the run until it parks, completes, or stops.
    ///
    /// A peer can also hold the shared journal lock beyond the store's
    /// patience. The drive reports the contention when it cannot journal
    /// a lawful park.
    pub fn drive(&mut self) -> Result<DriveEnd, EngineError> {
        self.drive_racing(|_| {})
    }

    /// [`Engine::drive`] with the lawful end's window held open:
    /// `before_lawful_end` sees each error a turn ends on, before the
    /// lawful end is tried. Production passes a no-op; a test passes the
    /// peer that lets go of its lock there, so a terminal event the lock
    /// outlasted can only land by the lawful end.
    fn drive_racing(
        &mut self,
        before_lawful_end: impl FnMut(&EngineError),
    ) -> Result<DriveEnd, EngineError> {
        // A drive that returns stops driving: let the run go so an operator
        // can conclude it while a view still paints (decision 0108 ruling
        // 1). A second drive here takes it again, as a new driver.
        let ended = (|| {
            if self.run_lock.is_none() {
                self.run_lock = Some(crate::run_lock::take_for_store(&self.store, &self.run_id)?);
            }
            self.drive_locked(before_lawful_end)
        })();
        self.run_lock = None;
        self.stderr.tell(&mut self.told);
        ended
    }

    /// [`Engine::drive_racing`]'s loop, with the run held. When the lawful end
    /// lands a held outcome, the next turn writes any park it owes at the
    /// cursor. Where no park is due, the tail is told before a wait or retry.
    /// A drive returning with a tail queued tells it after releasing the run.
    fn drive_locked(
        &mut self,
        mut before_lawful_end: impl FnMut(&EngineError),
    ) -> Result<DriveEnd, EngineError> {
        // An authenticated entry must fail closed if its first turn cannot
        // read the pinned head. The contention fallback reads the run anew.
        let mut first = if self.replay.pinned {
            Some(self.read_turn()?)
        } else {
            None
        };
        loop {
            if let Some(end) = self.drive_once_racing(first.take(), &mut before_lawful_end)? {
                return Ok(end);
            }
        }
    }

    #[cfg(test)]
    fn drive_once(&mut self) -> Result<Option<DriveEnd>, EngineError> {
        self.drive_once_racing(None, |_| {})
    }

    /// A turn dispatches or recovers at most one attempt. A contended
    /// terminal still belongs to that attempt until the lawful end has
    /// tried to land it. Reset as a unit before any return or retry.
    fn drive_once_racing(
        &mut self,
        first: Option<(replay::Replay, RunState)>,
        mut before_lawful_end: impl FnMut(&EngineError),
    ) -> Result<Option<DriveEnd>, EngineError> {
        let turn = match first {
            Some((replay, state)) => self.advance(replay, state),
            None => self.advance_turn(),
        };
        let result = turn.or_else(|error| {
            before_lawful_end(&error);
            self.lawful_end_under_contention(error)
        });
        self.attempt = AttemptState::default();
        result
    }

    fn lawful_end_under_contention(
        &mut self,
        error: EngineError,
    ) -> Result<Option<DriveEnd>, EngineError> {
        contention::Contention::recover(self, error)
    }

    /// One turn of the loop: `Some(end)` when the run has reached its
    /// conclusion, `None` when there is more to do.
    fn advance_turn(&mut self) -> Result<Option<DriveEnd>, EngineError> {
        let (replay, state) = self.read_turn()?;
        self.advance(replay, state)
    }

    fn read_turn(&mut self) -> Result<(replay::Replay, RunState), EngineError> {
        // Lent to the turn, and handed back only by a turn that ends well.
        let mut replay = std::mem::take(&mut self.replay);
        let state = replay.caught_up(&mut self.store, &self.run_id)?;
        Ok((replay, state))
    }

    // The turn hands its replay back only when it ends well.
    fn advance(
        &mut self,
        mut replay: replay::Replay,
        state: RunState,
    ) -> Result<Option<DriveEnd>, EngineError> {
        self.fence.arm_from(&replay.events);
        match &state.run {
            Run::Completed | Run::Stopped | Run::AwaitingOperator { .. } => {
                return Ok(Some(DriveEnd::anchored(self, state)));
            }
            Run::Running(cursor) => self.advance_running(&replay.events, cursor.clone(), state)?,
        }
        let end = self.held_drive_end(&mut replay)?;
        self.replay = replay;
        if end.is_some() {
            return Ok(end);
        }
        self.finish_turn()?;
        Ok(None)
    }

    fn append(
        &mut self,
        event_type: EventType,
        payload: Value,
        attempt_id: Option<String>,
    ) -> Result<EventEnvelope, EngineError> {
        // Decision 0106 ruling 1: every `run/parked` states its cause, and
        // [`Engine::park`] is the one writer that takes a
        // [`brokkr_core::park::Park`], so a writer without a cause does not
        // compile and a raw payload is refused here.
        if event_type == EventType::RunParked {
            return Err(EngineError::Invariant(
                "append",
                "a run/parked is written by Engine::park, which states its cause".into(),
            ));
        }
        if matches!(
            event_type,
            EventType::EffectSucceeded | EventType::EffectFailed | EventType::EffectIndeterminate
        ) {
            let effect_id = payload
                .get("effect_id")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let span = heads::Span::Effect;
            if let Some(moved) = self.finish_gate_head_check(span, effect_id, attempt_id.clone())? {
                return Ok(moved);
            }
        }
        let mut payload = self.stamp_covered(event_type, payload);
        self.attempt.stderr.name(event_type, &mut payload)?;
        self.append_settled(event_type, payload, attempt_id)
    }

    fn request_or_finish(
        &mut self,
        events: &[EventEnvelope],
        state: &RunState,
    ) -> Result<(), EngineError> {
        let phase = phase_of(state, "RequestEffect with no phase")?;
        if let Some((event_type, payload)) =
            phase_guard::terminal_event_for_phase(&self.bundle, &phase, state)
        {
            self.append(event_type, payload, None)?;
            return Ok(());
        }
        let seat = self.bundle.seats.get(&phase);
        let seat_body = seat.map(|s| &s.body);
        let (effect_id, idempotency_key) =
            effect_replay::next_effect_identity(events, &self.run_id, state, &phase, seat_body);
        let gate_read = seat.and_then(|s| s.gate_read.as_ref()).map(|policy| {
            let plan = gate_read::plan_for_request(
                &self.repo,
                gate_read::GitTrust::for_bundle(&self.bundle),
                events,
                (&phase, self.bundle.machine.gate_return_threshold(&phase)),
                policy,
            );
            gate_read::GateReadRequest::new(plan, events, &effect_id, state.seq + 1)
        });
        let input =
            self.seat_input_with_gate_read(state, &phase, &effect_id, gate_read.as_ref())?;
        let req = phase_guard::effect_request_payload(
            &effect_id,
            &phase,
            idempotency_key,
            &input,
            gate_read.as_ref().map(|request| request.plan.to_record()),
        );
        self.append(EventType::EffectRequested, req, None)?;
        Ok(())
    }

    /// The repository this run drives, always spelled absolutely. Seat
    /// input is composed from it — `result_path` above all — and every
    /// seat script reads its result path by matching an absolute
    /// `/*.json` line, so `--repo .` in a recipe library, whose results
    /// stand under the operated repository, would compose
    /// `./.forge/results/<effect>.json` and the seat would refuse its own
    /// result path in a fraction of a second, before running a gate,
    /// with no transcript to say why. Symlinks stay as the host
    /// spells them; a path that cannot be resolved at all is threaded as
    /// written, which is what the driver would have received anyway.
    pub(crate) fn workdir(&self) -> PathBuf {
        std::path::absolute(&self.repo).unwrap_or_else(|_| self.repo.clone())
    }

    /// The directory a run's results, scratch and secrets stand in
    /// (decision 0083 ruling 3): the folder's state, or `<workdir>/.forge`.
    pub(crate) fn run_local(&self) -> PathBuf {
        crate::places::run_local(self.state.as_deref(), &self.workdir())
    }

    /// The attempt's `started` payload gains the selection's provenance,
    /// where there is one, and which boundary stood at every site of this
    /// attempt (decision 0046 ruling 3), beside the provenance and built
    /// from the same walk, present exactly when a site of the attempt
    /// Stamp provenance and boundary entries onto `started`.
    fn record_sites(
        &self,
        started: &mut Value,
        provenance: Option<Value>,
        body: ExecutableBody<'_>,
        site_name: &str,
        gate: bool,
    ) {
        SiteComposer::record_sites(
            &self.bundle,
            self.boundary,
            started,
            provenance,
            body,
            site_name,
            gate,
        );
    }

    /// The hands and boundary markers (see [`SiteMarks`]).
    fn mark_hands(&self, label: &str, input: &mut Value) {
        self.marks().hands(label, input);
    }

    /// Decision 0065 rulings 4 and 5: mark capabilities, native controls,
    /// launch arguments, private launch record, and sealed serving inputs
    /// onto `input` and `spawn` (delegating to [`SiteComposer`]).
    pub fn mark_capabilities(
        &self,
        label: &str,
        link: Option<&Candidate>,
        spawn: Option<&mut SiteSpawn>,
        input: &mut Value,
    ) {
        self.mark_serving(
            label,
            link,
            (&[], self.runtime_hands(label).as_ref()),
            spawn,
            input,
        );
    }

    /// [`Engine::mark_capabilities`] with the attempt's sealed brokers and hands.
    fn mark_serving(
        &self,
        label: &str,
        link: Option<&Candidate>,
        (brokers, hands): (&[SealedBroker], Option<&HandsSpec>),
        spawn: Option<&mut SiteSpawn>,
        input: &mut Value,
    ) {
        SiteComposer::mark_serving(
            &self.marking_context(),
            (label, link),
            (brokers, hands),
            (spawn, input),
        );
    }

    fn marking_context(&self) -> MarkingContext<'_> {
        MarkingContext {
            bundle: &self.bundle,
            boundary: self.boundary,
            workdir: self.workdir(),
            run_local: self.run_local(),
            secrets_store: self.secrets_store_path(),
            reach: &self.attempt.reach,
            container: &self.container,
        }
    }

    /// The marks this engine writes into a site's driver input.
    fn marks(&self) -> SiteMarks<'_> {
        SiteComposer::marks(&self.bundle, self.boundary)
    }

    /// The hands spec this site's canonical family resolved, if any.
    fn hands_for(&self, label: &str) -> Option<brokkr_hands::hands::HandsSpec> {
        SiteComposer::hands_for(&self.bundle, label)
    }

    /// Every executing model site's plan for this attempt (proposed decision 0056).
    fn site_plans(&self, req: SitePlanRequest<'_>) -> BTreeMap<Site, SitePlan> {
        let workdir = self.workdir();
        SiteComposer::site_plans(&self.bundle, self.boundary, &workdir, req)
    }

    #[cfg(test)]
    fn boundary_entries(
        &self,
        body: ExecutableBody<'_>,
        site_name: &str,
        gate: bool,
    ) -> Option<Value> {
        SiteComposer::boundary_entries(&self.bundle, self.boundary, body, site_name, gate)
    }

    #[cfg(test)]
    fn phase_entered_payload(&self, phase: &str, state: &RunState) -> Value {
        PhaseGuard {
            bundle: &self.bundle,
            heads: &self.heads,
            repo: &self.repo,
        }
        .phase_entered_payload(phase, state)
    }

    /// The boundary that stands at one site (decision 0046 ruling 3).
    fn site_boundary(&self, label: &str) -> Option<Boundary> {
        SiteComposer::site_boundary(&self.bundle, self.boundary, label)
    }

    /// Compose one site's spawn from the boundary this run stands under
    /// (decision 0046 ruling 4; design DD18).
    #[expect(clippy::too_many_arguments, reason = "decision 0065 slice one, #288")]
    fn compose_at(
        &mut self,
        label: Option<&str>,
        ids: AttemptIds<'_>,
        gate: bool,
        command: Vec<String>,
        hands: Option<&HandsSpec>,
        link: Option<&Candidate>,
        result_path: &str,
    ) -> SiteSpawn {
        let made = seat_tree::made(self, ids, hands, &command);
        let ctx = self.marking_context();
        let artifacts = artifact_root(&ctx.run_local);
        let boxed = matches!(
            built_boundary(self.boundary),
            Ok(BuiltBoundary::Namespace | BuiltBoundary::Container)
        );
        let unrooted = self.prepared(&artifacts, hands.filter(|_| boxed), &command);
        SiteComposer::compose(
            &ctx,
            ComposeInputs {
                label,
                gate,
                command,
                hands,
                link,
                result_path,
                made,
                unrooted,
            },
        )
    }

    /// Whether the network prefix stands here (delegated to [`SiteComposer`]).
    fn network_narrowing(
        &mut self,
        env: &BTreeMap<String, String>,
        env_os: Option<&BTreeMap<OsString, OsString>>,
        uid: u32,
        gid: u32,
    ) -> bool {
        self.site_composer.network_narrowing(env, env_os, uid, gid)
    }

    /// Spawn one driver and run one attempt, journaling its live
    /// checkpoints as they stream — member-tagged when `member_tag`
    /// names a sequence step. `plan` is this site's resume plan: the
    /// session it may rejoin, offered to a driver that declares it can
    /// receive one (decision 0030, proposed 0056 ruling 4), and the two
    /// engine stamps every checkpoint of a planned site carries. Every
    /// structural site of a body is planned — an exec single or member
    /// included, whose rows name `not applicable` as their model and are
    /// stamped like any other and never offered anything, since no root
    /// is ever confirmed on them. `None` only for a dialect step, which
    /// spawns no driver and is stamped with neither. Appends NO terminal
    /// effect event: the caller owns the attempt's conclusion.
    #[expect(clippy::too_many_arguments, reason = "baseline 2026-09, #288")]
    fn run_driver(
        &mut self,
        effect_id: &str,
        attempt_id: &str,
        driver_seat: &str,
        spawn: &SiteSpawn,
        input: Value,
        deadline: std::time::Duration,
        member_tag: Option<&str>,
        plan: Option<&SitePlan>,
    ) -> Result<DriverRun, EngineError> {
        let (workdir, begun) = (self.workdir(), self.begun(spawn)?);
        let runner = single_seat::DriverRunner::new(self, driver_seat, &workdir, begun.as_ref());
        let call = single_seat::DriverCall {
            effect_id,
            attempt_id,
            driver_seat,
            spawn,
            input,
            deadline,
            member_tag,
            plan,
        };
        let result = runner.run(call);
        let denied = spawn.shutdown_egress();
        let result = result?;
        self.finish_egress([effect_id, attempt_id, driver_seat], denied)?;
        let (report, stamp) = match result {
            single_seat::RawDriverRun::SpawnFailed(msg) => return Ok(DriverRun::SpawnFailed(msg)),
            single_seat::RawDriverRun::Ran { report, stamp } => (*report, stamp.map(|s| *s)),
        };
        let report = self.folded([effect_id, attempt_id, driver_seat], spawn, begun, report)?;
        let judged = verdict::judged(report, stamp.as_ref(), driver_seat);
        Ok(DriverRun::Ran(judged.journaled()))
    }
}

/// The rule id the engine cites when the operator's command — not the
/// policy table — is what takes a run to stop. All-caps hyphenated, the
/// same vocabulary the table's own rule ids use (`WORK`, `SHIP-COMPLETE`),
/// so a reader of `run/stopped` can tell the two causes apart at a glance
/// and grep for either.
pub const OPERATOR_STOP_RULE: &str = "OPERATOR-STOP";

pub(crate) mod resume;

#[cfg(test)]
mod agent_tests;
#[cfg(test)]
mod arm_refusal_tests;
#[cfg(test)]
mod artifact_gate_tests;
#[cfg(test)]
mod boundary_tests;
#[cfg(test)]
mod capability_tests;
#[cfg(test)]
mod cleanup_tests;
#[cfg(test)]
mod conclude_tests;
#[cfg(test)]
mod contention_tests;
#[cfg(test)]
mod gate_head_tests;
#[cfg(test)]
mod host_secrets_tests;
#[cfg(test)]
mod kinds_tests;
#[cfg(test)]
mod notice_tests;
#[cfg(test)]
mod operator_tests;
#[cfg(test)]
mod resume_tests;
#[cfg(test)]
mod run_lock_tests;
#[cfg(test)]
mod secret_threading_tests;
#[cfg(test)]
pub(crate) mod tests;
