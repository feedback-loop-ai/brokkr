//! A sequence seat's steps, run one after another INSIDE one attempt
//! (decision 0002's serial form), one function per step form (#288).
//!
//! A step runs in its form — a single driver, a panel, or a realm-dialect
//! check — and is then settled in stages, each of which either lets the
//! attempt go on or journals its terminal event and ends it:
//! [`StepVerdict`] is that answer, matched at every stage.

use brokkr_core::envelope::EventType;
use brokkr_core::policy::CHANGE;
use brokkr_core::realms::Boundary;
use brokkr_core::replay::ReplayBasis;
use brokkr_protocol::AttemptOutcome;
use serde_json::{json, Map, Value};

use super::carry::{
    outcome_under,
    record::{settled_members, PanelRecord, PanelSpan},
};
use super::cooldown::{refused_members, RefusedMember};
use super::dispatch::deadline::AttemptBound;
use super::{
    copy_secret_binding_facts, failed_to_start, stamp_boundary, start_failure_fields,
    start_failure_sites, DriverRun, Engine, EngineError, Indeterminate, Selection, Site, Unproven,
};
use crate::bundle::{
    dialect_results, Aggregate, Invocation, PanelJoin, PanelMember, SeatClass, SequenceStep,
    StepBody,
};
use crate::dialect::DialectPhase;

mod compose;
mod contradiction;
mod dialect;
mod record;
mod step_facts;
mod success;

pub(in crate::engine) use compose::StepComposition;
use record::{beyond_worktree_step_payload, stamp_step_payload};
pub(in crate::engine) use step_facts::binds_its_word;
pub(crate) use step_facts::needs_change;
use step_facts::{declares_change, retained_stderr, vocabulary_problem};
pub(super) use step_facts::{
    dialect_attempt_outcome, dialect_step_replay_facts, expand_dialect_argv, nearest_change,
};

/// Where a step leaves its attempt, at each stage of settling it.
pub(super) enum StepVerdict<T> {
    /// The attempt goes on, carrying `T` to the next stage or step.
    Goes(T),
    /// The attempt is over: its terminal event is journaled, so no later
    /// stage or step runs.
    Ended,
}

/// One sequence attempt's identity: the effect, the attempt and the seat
/// its steps run for, passed as a parameter object so the entry point
/// stays within ruling 4's seven parameters.
pub(in crate::engine) struct SequenceAt<'a> {
    effect_id: &'a str,
    attempt_id: &'a str,
    seat_name: &'a str,
}

impl<'a> SequenceAt<'a> {
    pub(in crate::engine) fn new(
        effect_id: &'a str,
        attempt_id: &'a str,
        seat_name: &'a str,
    ) -> Self {
        Self {
            effect_id,
            attempt_id,
            seat_name,
        }
    }
}

/// One sequence attempt's facts, the same for every step.
pub(super) struct SequenceRun<'a> {
    events: &'a [brokkr_core::envelope::EventEnvelope],
    effect_id: &'a str,
    attempt_id: &'a str,
    seat_name: &'a str,
    steps: &'a [SequenceStep],
    /// The requested-time seat input every step's driver input derives from.
    input: &'a Value,
    /// The attempt's deadline for its words, and what provisioning left of
    /// it (`bound.remaining`) for every step's bound.
    bound: AttemptBound<'a>,
    selection: &'a Selection,
    /// Whether the seat declares the `change` input, which a step's
    /// result then names for the steps after it.
    declares_change: bool,
}

/// What one step carries to the steps after it.
pub(super) struct Carried {
    /// Earlier steps' result objects, by step name: `context.prior_results`.
    prior_results: Map<String, Value>,
    /// The change a dialect step's `{change}` expands to.
    nearest_change: Option<String>,
    /// A deterministic dialect check's failing step and result, which
    /// neither an early ending nor the final step may contradict.
    deterministic_failure: Option<(String, String)>,
    /// Site labels of earlier steps (single steps, dialect steps, and panel
    /// members) that ran past acceptance in this attempt, checked for
    /// worktree-only reach if a later step fails or is refused (#434).
    executed_sites: Vec<String>,
    /// True while every executed step in this sequence proved its processes
    /// settled; false once any step leaves an unsettled process.
    all_settled: bool,
    /// True once at least one `SeatClass::Work` step has executed.
    work_ran: bool,
    /// The last changed private HEAD observed after a work step completed.
    /// A later gate may reset the branch to its admission baseline.
    work_head: Option<String>,
}

/// One step, placed in its sequence.
pub(super) struct StepAt<'a> {
    index: usize,
    step: &'a SequenceStep,
    /// `<seat>:<step>`: the driver seat, and the label every site table
    /// keys the step on.
    label: String,
    /// The step's requested-time metadata: role, result and member paths.
    meta: &'a Value,
    /// The seat's context with the earlier steps' results beside it.
    context: Value,
}

/// A step form's outcome, the sites that failed to start should the step
/// be the one that fails the attempt, and the sites whose reports carried
/// a typed rate-limit refusal.
pub(super) struct StepRun {
    record: Option<PanelRecord>,
    outcome: AttemptOutcome,
    /// The chain-advance fact, unchanged from today: a site failed to
    /// start, in declared order.
    start_failures: Vec<Site>,
    /// The wait fact: every site whose report carried a typed rate-limit
    /// refusal, in declared order, whether or not its cleanup made the
    /// step indeterminate (decision 0103 ruling 2(a)).
    refused: Vec<RefusedMember>,
    /// What the step's terminal event carries when its tree is not
    /// proven over (#403).
    unproven: Unproven,
    /// A single or dialect step driver's retained stderr. A panel step
    /// or a driver that never spawned has no single stream to name.
    stderr: Option<String>,
    /// Site labels in this step that ran past acceptance — every single step,
    /// dialect step, or panel member whose driver did not fail to start,
    /// whether it succeeded, failed, or was refused (#434).
    executed_sites: Vec<String>,
    /// Whether any driver in this step exceeded a decision 0079 transport limit.
    transport_limit_exceeded: bool,
}

/// Evidence carried from a step's execution into post-result checks and
/// seat-record refusals: a panel step's record, and any sites that failed to
/// start (#1199).
#[derive(Clone, Copy)]
struct StepEvidence<'a> {
    record: Option<&'a PanelRecord>,
    start_failures: &'a [Site],
}

/// The results a step may report: the seat's own for the final step, which
/// is the seat's boundary, and the step's own for any other (decision 0002:
/// the one rule the attempt and the cool-down probe both read).
pub(super) fn step_allowed_results(seat_input: &Value, index: usize, last: bool) -> Value {
    if last {
        seat_input["allowed_results"].clone()
    } else {
        seat_input["steps"][index]["allowed_results"].clone()
    }
}

/// Which step a driver input is built for: a model step's attempt and its
/// cool-down probe carry the seat's spec dialect, while a dialect step's own
/// invocation predates that prompt and keeps the secret-binding facts alone
/// (decision 0103 slice 4c2b).
#[derive(Clone, Copy)]
pub(super) enum StepInputKind {
    Model,
    Dialect,
}

/// A step driver's input: the fields a single step and a dialect step
/// share, with the step's own metadata and the context its attempt (or its
/// probe) derived. The step's attempt and its cool-down probe both build
/// this one shape, and the tail it carries is decided once by `kind`
/// (decision 0103 slice 4c2b).
pub(super) fn step_driver_input(
    seat_input: &Value,
    index: usize,
    label: &str,
    last: bool,
    role_path: &Value,
    context: &Value,
    kind: StepInputKind,
) -> Value {
    let mut input = json!({
        "feature": seat_input["feature"],
        "phase": seat_input["phase"],
        "seat": label,
        "role_path": role_path,
        "workdir": seat_input["workdir"],
        "result_path": seat_input["steps"][index]["result_path"],
        "allowed_results": step_allowed_results(seat_input, index, last),
        "house_rules": seat_input["house_rules"],
        "context": context,
    });
    // Exhaustive on purpose: a new step kind must decide its own tail.
    let carries_spec_dialect = match kind {
        StepInputKind::Model => true,
        StepInputKind::Dialect => false,
    };
    if carries_spec_dialect && !seat_input["spec_dialect"].is_null() {
        input["spec_dialect"] = seat_input["spec_dialect"].clone();
    }
    super::gate_read::forward_input(&mut input, seat_input);
    copy_secret_binding_facts(&mut input, seat_input);
    if !seat_input["scratch_dir"].is_null() {
        input["scratch_dir"] = seat_input["scratch_dir"].clone();
    }
    input
}

impl SequenceRun<'_> {
    fn is_last(&self, at: &StepAt) -> bool {
        at.index + 1 == self.steps.len()
    }

    fn phase(&self) -> &str {
        self.input["phase"].as_str().unwrap_or("")
    }

    fn step_at<'s>(
        &'s self,
        index: usize,
        step: &'s SequenceStep,
        carried: &Carried,
    ) -> StepAt<'s> {
        let mut context = self.input["context"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        context.insert(
            "prior_results".into(),
            Value::Object(carried.prior_results.clone()),
        );
        StepAt {
            index,
            step,
            label: format!("{}:{}", self.seat_name, step.name),
            meta: &self.input["steps"][index],
            context: Value::Object(context),
        }
    }

    /// A step driver's input, through the one derivation the step's attempt
    /// and its cool-down probe share, with the tail its own step form carries.
    fn driver_input(&self, at: &StepAt, role_path: &Value, kind: StepInputKind) -> Value {
        step_driver_input(
            self.input,
            at.index,
            &at.label,
            self.is_last(at),
            role_path,
            &at.context,
            kind,
        )
    }

    /// The `effect/failed` payload for a step: its problem, and the sites
    /// that failed to start.
    fn failed_payload(&self, at: &StepAt, problem: &str, start_failures: &[Site]) -> Value {
        let error = format!("sequence step '{}': {problem}", at.step.name);
        let mut payload = super::payloads::effect_failed(self.effect_id, self.attempt_id, &error);
        start_failure_fields(&mut payload, self.selection, start_failures.to_vec());
        payload
    }

    /// Why `result`, from a step before the last, ends the sequence, when
    /// it does: `hard-word` for the phase's hard vocabulary, `ends-on` for
    /// a compiled word no later step can emit. The sets are compiled on
    /// the step; nothing here compares vocabularies at run time.
    fn ends_sequence(&self, at: &StepAt, result: &Value) -> Option<&'static str> {
        let word = result.get("result").and_then(Value::as_str)?;
        if !at.step.ends_on.iter().any(|ending| ending == word) {
            return None;
        }
        Some(
            if at.step.hard_results.iter().any(|ending| ending == word) {
                "hard-word"
            } else {
                "ends-on"
            },
        )
    }
}

impl Engine {
    /// Run named steps one after another INSIDE one attempt (decision
    /// 0002's serial form). Per-step driver inputs are derived
    /// deterministically from the requested-time seat input; earlier
    /// steps' result objects reach later steps as
    /// `context.prior_results`. Any step failing fails the WHOLE attempt
    /// (0006-retryable — a retry restarts from step 1); an indeterminate
    /// step parks it. The FINAL step's result object is the effect's
    /// single typed result — decide() validates it exactly as today. Each
    /// step's outcome names the attempt's deadline where it is built, so
    /// only the step that ends the attempt reaches the terminal words.
    pub(super) fn execute_sequence(
        &mut self,
        events: &[brokkr_core::envelope::EventEnvelope],
        at: &SequenceAt<'_>,
        steps: &[SequenceStep],
        seq_input: &Value,
        bound: AttemptBound<'_>,
        selection: &Selection,
    ) -> Result<(), EngineError> {
        let run = SequenceRun {
            events,
            effect_id: at.effect_id,
            attempt_id: at.attempt_id,
            seat_name: at.seat_name,
            steps,
            input: seq_input,
            bound,
            selection,
            declares_change: declares_change(steps),
        };
        let mut carried = Carried {
            prior_results: Map::new(),
            nearest_change: nearest_change(
                &seq_input["context"],
                &self.bundle.chain_state.index,
                run.phase(),
            ),
            deterministic_failure: None,
            executed_sites: Vec::new(),
            all_settled: true,
            work_ran: false,
            work_head: None,
        };
        for (index, step) in steps.iter().enumerate() {
            let at = run.step_at(index, step, &carried);
            match self.sequence_step(&run, &at, &mut carried)? {
                StepVerdict::Goes(()) => {}
                StepVerdict::Ended => break,
            }
        }
        self.settle_leftover_private_git(!carried.all_settled, None);
        Ok(())
    }

    /// Run one step in its form, close its gate span, and settle it.
    fn sequence_step(
        &mut self,
        run: &SequenceRun,
        at: &StepAt,
        carried: &mut Carried,
    ) -> Result<StepVerdict<()>, EngineError> {
        // The gate span inside a sequence is THIS step: armed here,
        // compared and cleared at this step's own end below, before
        // any later step gets to move the tree lawfully (decision
        // 0042 reads an author as a work step). Nothing outer arms
        // for a sequence with a gate step, so its gate steps are the
        // only observations taken, and a later work step spends the
        // step's own observation but not the effect's (heads::Spans).
        // The class is the compiled step's: a dialect check is a gate
        // (bundle::sequence::step_class) whether or not its recipe wrote
        // one, and its span's observation stamps what it produced.
        if at.step.class == SeatClass::Work {
            carried.work_ran = true;
        }
        let is_gate = at.step.class == SeatClass::Gate;
        let step_ro = self.container_step_is_read_only(is_gate, &at.label, &at.step.body);
        let step_permit = match self.begin_step_span(is_gate, step_ro) {
            Ok(permit) => permit,
            Err(refused) => {
                let error = refused.into_error();
                self.settle_refused_arm(run.effect_id, Some(run.attempt_id.to_string()), &error)?;
                return Ok(StepVerdict::Ended);
            }
        };
        if is_gate {
            self.observe_active_gate_read_cleanliness();
            if let Err(refusal) = self.verify_armed_delta_head(super::heads::Span::Step) {
                self.abort_gate_read_ids(run.effect_id, run.attempt_id, &refusal.to_string())?;
                return Ok(StepVerdict::Ended);
            }
        }
        let mut ran = match &at.step.body {
            StepBody::Invocation(Invocation::Single { command, .. }) => {
                step_permit.consume();
                self.single_step(run, at, command)?
            }
            StepBody::Invocation(Invocation::Panel { members, aggregate }) => {
                step_permit.consume();
                match self.panel_step(run, at, members, *aggregate)? {
                    Some(ran) => ran,
                    None => {
                        self.spans.abandon_step();
                        return Ok(StepVerdict::Ended);
                    }
                }
            }
            StepBody::Dialect { execution } => {
                step_permit.consume();
                match self.dialect_step(run, at, execution, carried)? {
                    StepVerdict::Goes(ran) => ran,
                    StepVerdict::Ended => {
                        self.spans.abandon_step();
                        return Ok(StepVerdict::Ended);
                    }
                }
            }
        };
        self.stderr.active = ran.stderr.take();
        let settled = self.settle_step_with_head(run, at, ran, carried);
        self.stderr.active = None;
        settled
    }

    /// A single-driver step: the step's own driver, under its own site.
    fn single_step(
        &mut self,
        run: &SequenceRun,
        at: &StepAt,
        command: &[String],
    ) -> Result<StepRun, EngineError> {
        let site = Some(at.step.name.clone());
        let input = run.driver_input(at, &at.meta["role_path"], StepInputKind::Model);
        let gate = at.step.class == SeatClass::Gate;
        let composition = StepComposition {
            label: &at.label,
            effect_id: run.effect_id,
            attempt_id: run.attempt_id,
            gate,
            command,
            site: &site,
            selection: run.selection,
        };
        let (spawn, input) = self.compose_step(composition, input);
        // A sequence step now HAS such an identity: proposed
        // decision 0056 ruling 1 gives it a structural site
        // key, so a work-class step rejoins its own session
        // and a gate-class step never does. Under decision
        // 0030 alone there was nothing to match a step's
        // session by, and every step started cold.
        let mut driven = self.run_driver(
            run.effect_id,
            run.attempt_id,
            &at.label,
            &spawn,
            input,
            run.bound.remaining,
            Some(&at.step.name),
            run.selection.plan(&site),
        )?;
        run.bound.deadline.name(&mut driven);
        self.usage.step(run.attempt_id, &at.step.name, &driven);
        let stderr = retained_stderr(&driven);
        Ok(match driven {
            DriverRun::SpawnFailed(error) => StepRun {
                record: None,
                outcome: AttemptOutcome::Failed { error },
                start_failures: vec![Some(at.step.name.clone())],
                refused: Vec::new(),
                unproven: Unproven::Proven,
                stderr,
                executed_sites: Vec::new(),
                transport_limit_exceeded: false,
            },
            DriverRun::Ran(report) => {
                let began = !failed_to_start(&report);
                let start_failures = if began {
                    Vec::new()
                } else {
                    vec![Some(at.step.name.clone())]
                };
                let executed_sites = if began {
                    vec![at.label.clone()]
                } else {
                    Vec::new()
                };
                let refused = refused_members(
                    std::slice::from_ref(&(at.step.name.clone(), report.clone())),
                    "",
                );
                let transport_limit_exceeded = report.transport_limit_exceeded;
                StepRun {
                    record: None,
                    start_failures,
                    refused,
                    unproven: Unproven::seat(&report),
                    outcome: report.settled_outcome(),
                    stderr,
                    executed_sites,
                    transport_limit_exceeded,
                }
            }
        })
    }

    /// A panel step: its members run as a seat-level panel's do, tagged
    /// `<step>:<member>`, and joined by the step's declared aggregate.
    fn panel_step(
        &mut self,
        run: &SequenceRun,
        at: &StepAt,
        members: &[PanelMember],
        aggregate: Aggregate,
    ) -> Result<Option<StepRun>, EngineError> {
        let active = self.active_checkout_pin();
        let mut span = PanelSpan::open_under(&self.repo, self.hands_boundary(), active.as_ref());
        let tag_prefix = format!("{}:", at.step.name);
        let mut step_input = run.input.clone();
        step_input["allowed_results"] = step_allowed_results(run.input, at.index, run.is_last(at));
        let runs = self.member_runs(
            crate::engine::AttemptIds::new(run.effect_id, run.attempt_id),
            &at.label,
            members,
            &at.meta["members"],
            &step_input,
            &at.context,
            run.selection,
            &tag_prefix,
            at.step.class == SeatClass::Gate,
        );
        let (effect_id, attempt_id) = (run.effect_id, run.attempt_id);
        // One line, as panel.rs's callsites: the exact-coverage gate reads a
        // multi-line call's `?` edge as its own region.
        let remaining = run.bound.remaining;
        let (reports, stamped) =
            self.run_panel(effect_id, attempt_id, &runs, remaining, &tag_prefix)?;
        self.usage.panel_step(attempt_id, &tag_prefix, &reports);
        self.journal_panel_members(effect_id, attempt_id, &reports, &runs, &tag_prefix)?;
        if !self.check_close_before_host(effect_id, attempt_id)? {
            return Ok(None);
        }
        let active = self.active_checkout_pin();
        span.close_under(&self.repo, self.hands_boundary(), active.as_ref());
        let record = PanelRecord {
            span,
            settled_members: settled_members((&reports, &stamped), Some(&at.step.name)),
        };
        let plan = (at.index == 0)
            .then_some(run.selection.carry.as_ref())
            .flatten();
        let start_failures = start_failure_sites(&reports, &tag_prefix);
        let executed_sites = super::effect_replay::panel_executed_sites(&at.label, &reports);
        let refused = refused_members(&reports, &tag_prefix);
        let unproven = Unproven::panel(&reports);
        let transport_limit_exceeded = reports.iter().any(|(_, r)| r.transport_limit_exceeded);
        let name = run.bound.deadline.panel_namer(&reports);
        let (join, members) = (PanelJoin::of(aggregate, members), (reports, stamped));
        let mut outcome = outcome_under(&join, plan, members, &record.span, run.attempt_id)?;
        name(&mut outcome);
        Ok(Some(StepRun {
            record: Some(record),
            start_failures,
            refused,
            unproven,
            outcome: outcome.outcome(),
            stderr: None,
            executed_sites,
            transport_limit_exceeded,
        }))
    }

    /// Settle a step that ran: its outcome, the checks a step before the
    /// last answers, the change it names, and then the attempt's success
    /// (the last step) or the step's checkpoint (any other).
    pub(super) fn settle_step(
        &mut self,
        run: &SequenceRun,
        at: &StepAt,
        ran: StepRun,
        carried: &mut Carried,
    ) -> Result<StepVerdict<()>, EngineError> {
        // A step's result that names a model carries the step's
        // boundary beside it (design DD19); a panel step's aggregate
        // names none and carries none.
        let boundary = self.site_boundary(&at.label);
        let start_failures = ran.start_failures.clone();
        let record = ran.record.clone();
        let StepVerdict::Goes(result) = self.step_result(run, at, ran, boundary, carried)? else {
            return Ok(StepVerdict::Ended);
        };
        let evidence = StepEvidence {
            record: record.as_ref(),
            start_failures: &start_failures,
        };
        self.settle_result(run, at, result, boundary, carried, evidence)
    }

    /// A step's successful result, through the checks a step before the
    /// last answers and the change it names, to the attempt's success or
    /// the step's checkpoint; `evidence` carries a panel step's record and
    /// any start-failure sites into refusal handling.
    fn settle_result(
        &mut self,
        run: &SequenceRun,
        at: &StepAt,
        result: Value,
        boundary: Option<Boundary>,
        carried: &mut Carried,
        evidence: StepEvidence<'_>,
    ) -> Result<StepVerdict<()>, EngineError> {
        if !run.is_last(at) {
            let StepVerdict::Goes(()) = self.between_steps(run, at, &result, carried, evidence)?
            else {
                return Ok(StepVerdict::Ended);
            };
        }
        let StepVerdict::Goes(()) = self.carry_change(run, at, &result, carried)? else {
            return Ok(StepVerdict::Ended);
        };
        if run.is_last(at) {
            self.finish_sequence_with(run, at, &result, None, carried, evidence)
        } else {
            self.checkpoint_step(run, at, (result, boundary), carried, evidence)
        }
    }

    /// A step's outcome: a success's result, stamped with the step's
    /// boundary, goes on; a failure or an indeterminate ends the attempt,
    /// an indeterminate with what of the step is not proven over.
    fn step_result(
        &mut self,
        run: &SequenceRun,
        at: &StepAt,
        ran: StepRun,
        boundary: Option<Boundary>,
        carried: &mut Carried,
    ) -> Result<StepVerdict<Value>, EngineError> {
        match ran.outcome {
            AttemptOutcome::Succeeded { result } => {
                carried.executed_sites.extend(ran.executed_sites);
                Ok(StepVerdict::Goes(stamp_boundary(result, boundary)))
            }
            AttemptOutcome::Failed { mut error } => {
                self.settle_non_success_sequence_private_git(
                    carried.work_ran,
                    carried.all_settled,
                    &mut error,
                );
                let mut executed = carried.executed_sites.clone();
                executed.extend(ran.executed_sites);
                let manifest = super::effect_replay::pinned_manifest(run.events);
                if let Some((site, gap)) =
                    super::effect_replay::sequence_partial_side_effect_gap(manifest, &executed)
                {
                    let payload = beyond_worktree_step_payload(
                        run,
                        at,
                        &error,
                        (&site, gap),
                        ran.unproven,
                        ran.record.as_ref(),
                    );
                    return self.append_step_indeterminate(run, payload, &ran.refused);
                }
                let basis = if executed.is_empty() {
                    ReplayBasis::PreSessionRefusal
                } else {
                    ReplayBasis::WorktreeOnlyFailure
                };
                let mut payload = run.failed_payload(at, &error, &ran.start_failures);
                stamp_step_payload(&mut payload, &basis, ran.record.as_ref());
                let terminal = self.step_terminal(run.effect_id, payload, &ran.refused, true)?;
                let _ = self.end_failed::<()>(run, terminal.payload)?;
                if let Some(park) = terminal.park {
                    self.park(&park)?;
                }
                Ok(StepVerdict::Ended)
            }
            AttemptOutcome::Indeterminate { ref reason } => {
                let mut reason = reason.clone();
                self.settle_non_success_sequence_private_git(
                    carried.work_ran,
                    carried.all_settled,
                    &mut reason,
                );
                self.conclude_step_indeterminate(run, at, ran, reason)
            }
        }
    }

    /// The checks a step before the last answers: a result in its own
    /// vocabulary, which may end the sequence, and which a deterministic
    /// dialect check's failure is remembered by. `ran` is what the step's
    /// run left beside its result: a panel step's evidence, and `refused`,
    /// the one builder of a failure that names the sites that failed to
    /// start (#1199). A result outside the vocabulary fails the
    /// attempt with that evidence, as a panel step's own failure does, so
    /// a poisoned aggregate's settled members keep their admitted findings
    /// as verdict evidence under each member (fix round 0109a1r7, X5).
    fn between_steps(
        &mut self,
        run: &SequenceRun,
        at: &StepAt,
        result: &Value,
        carried: &mut Carried,
        evidence: StepEvidence<'_>,
    ) -> Result<StepVerdict<()>, EngineError> {
        let gate_read = self
            .bundle
            .seats
            .get(run.phase())
            .is_some_and(|seat| seat.gate_read.is_some());
        if let Some(problem) = vocabulary_problem(at.step, result, gate_read) {
            let vocab = StepEvidence {
                record: evidence.record,
                start_failures: &[],
            };
            return self.end_refused_step(run, at, carried, vocab, problem.to_string());
        }
        // A deterministic dialect check's failure is recorded before any
        // ending is decided, so an early ending passes the same
        // contradiction check the final step does.
        let phase = self.bundle.chain_state.index.local_phase(run.phase());
        if matches!(at.step.body, StepBody::Dialect { .. })
            && matches!(
                DialectPhase::parse(phase).map(DialectPhase::is_loop),
                Some(true)
            )
            && result["result"] == dialect_results(phase)[1]
        {
            carried.deterministic_failure = Some((
                at.step.name.clone(),
                result["result"].as_str().unwrap().to_string(),
            ));
        }
        // The compiled endings settle a non-final step: an `ends_on` word
        // the step may report, or a hard word from the phase's table. The
        // journal names the step and why it ended.
        if let Some(why) = run.ends_sequence(at, result) {
            return self.finish_sequence_with(run, at, result, Some(why), carried, evidence);
        }
        Ok(StepVerdict::Goes(()))
    }

    /// The change a step's result names, when the seat declares one: an
    /// identifier becomes the nearest change, and anything else parks.
    fn carry_change(
        &mut self,
        run: &SequenceRun,
        at: &StepAt,
        result: &Value,
        carried: &mut Carried,
    ) -> Result<StepVerdict<()>, EngineError> {
        if !run.declares_change {
            return Ok(StepVerdict::Goes(()));
        }
        let Some(value) = (result.get("inputs")).and_then(|inputs| inputs.get(CHANGE)) else {
            return Ok(StepVerdict::Goes(()));
        };
        let change = value.as_str();
        if !change.is_some_and(brokkr_core::policy::is_identifier) {
            return self.end_indeterminate(
                run,
                at,
                carried,
                &format!(
                    "declared input '{CHANGE}' must match ^[a-z0-9][a-z0-9._-]*$, got {value}"
                ),
                Unproven::Proven,
            );
        }
        carried.nearest_change = change.map(str::to_string);
        Ok(StepVerdict::Goes(()))
    }

    /// End the sequence at its final step (`why: None`) or on a compiled word
    /// (`why: Some(why)`), naming the step that produced it (fix round
    /// 0109a1r4, K6) under the seat-record fence (decision 0034; amended by
    /// decision 0140). A result contradicting a deterministic dialect
    /// check's failure parks here first.
    fn finish_sequence_with(
        &mut self,
        run: &SequenceRun,
        at: &StepAt,
        result: &Value,
        why: Option<&'static str>,
        carried: &Carried,
        evidence: StepEvidence<'_>,
    ) -> Result<StepVerdict<()>, EngineError> {
        let gate_only = run.steps[..=at.index]
            .iter()
            .all(|step| step.class == SeatClass::Gate);
        if let Err(err) = self.promote_sequence_private_git(gate_only, carried.all_settled) {
            return match err {
                super::private_git::SequencePrivateGitError::GateMovedHead { moved } => {
                    let reason = brokkr_core::gate_moved_head::encode(&moved);
                    self.append_gate_defect(
                        run.effect_id,
                        Some(run.attempt_id.to_string()),
                        &reason,
                    )?;
                    Ok(StepVerdict::Ended)
                }
                super::private_git::SequencePrivateGitError::Promotion(kept) => {
                    self.end_refused_step(run, at, carried, evidence, kept.to_string())
                }
            };
        }
        if let StepVerdict::Ended = self.refuse_contradiction(run, at, result, carried)? {
            return Ok(StepVerdict::Ended);
        }
        if let Err(refusal) = self.record_ending_gate_step(run, at, result)? {
            return self.end_refused_step(run, at, carried, evidence, refusal.to_string());
        }
        let payload = super::payloads::effect_succeeded_step(
            run.effect_id,
            run.attempt_id,
            result,
            &at.step.name,
            why,
        );
        self.active_sites = carried.executed_sites.clone();
        self.append_succeeded_under_fence(payload, run.attempt_id, |engine, refusal| {
            engine
                .end_refused_step(run, at, carried, evidence, refusal.to_string())
                .map(|_: StepVerdict<()>| ())
        })?;
        Ok(StepVerdict::Ended)
    }

    fn conclude_step_indeterminate<T>(
        &mut self,
        run: &SequenceRun,
        at: &StepAt,
        ran: StepRun,
        reason: String,
    ) -> Result<StepVerdict<T>, EngineError> {
        let basis = super::effect_replay::indeterminate_replay_basis(
            &ran.unproven,
            ran.transport_limit_exceeded,
        );
        let mut payload = json!(Indeterminate {
            effect_id: run.effect_id,
            attempt_id: run.attempt_id,
            reason: format!("sequence step '{}': {reason}", at.step.name),
            unproven: ran.unproven,
        });
        stamp_step_payload(&mut payload, &basis, ran.record.as_ref());
        self.append_step_indeterminate(run, payload, &ran.refused)
    }

    fn append_step_indeterminate<T>(
        &mut self,
        run: &SequenceRun,
        payload: Value,
        refused: &[super::cooldown::RefusedMember],
    ) -> Result<StepVerdict<T>, EngineError> {
        let terminal = self.step_terminal(run.effect_id, payload, refused, false)?;
        let attempt = Some(run.attempt_id.to_owned());
        self.append(EventType::EffectIndeterminate, terminal.payload, attempt)?;
        Ok(StepVerdict::Ended)
    }

    /// A step before the last journals its result as a checkpoint, which
    /// the later steps then read; a checkpoint the seat record refuses
    /// fails or parks the attempt under the replay reach gate.
    fn checkpoint_step(
        &mut self,
        run: &SequenceRun,
        at: &StepAt,
        (result, boundary): (Value, Option<Boundary>),
        carried: &mut Carried,
        evidence: StepEvidence<'_>,
    ) -> Result<StepVerdict<()>, EngineError> {
        let result = self.stamp_step_covered(run.effect_id, result);
        if let Err(refusal) = self.journal_step_record(run, at, &result, boundary)? {
            return self.end_refused_step(run, at, carried, evidence, refusal.to_string());
        }
        carried.prior_results.insert(at.step.name.clone(), result);
        Ok(StepVerdict::Goes(()))
    }

    /// Conclude a step whose result or checkpoint was refused after
    /// acceptance: parks `effect/indeterminate` if any executed site sits
    /// beyond its worktree, or journals `effect/failed` with
    /// `worktree_only_failure` when every executed site is proven confined
    /// (decision 0034 ruling 6; decision 0140).
    fn end_refused_step<T>(
        &mut self,
        run: &SequenceRun,
        at: &StepAt,
        carried: &Carried,
        evidence: StepEvidence<'_>,
        mut refusal: String,
    ) -> Result<StepVerdict<T>, EngineError> {
        self.settle_non_success_sequence_private_git(
            carried.work_ran,
            carried.all_settled,
            &mut refusal,
        );
        run.bound.deadline.name_words(&mut refusal);
        let manifest = super::effect_replay::pinned_manifest(run.events);
        if let Some((site, gap)) = super::effect_replay::sequence_partial_side_effect_gap(
            manifest,
            &carried.executed_sites,
        ) {
            let payload = beyond_worktree_step_payload(
                run,
                at,
                &refusal,
                (&site, gap),
                Unproven::Proven,
                evidence.record,
            );
            let attempt = Some(run.attempt_id.to_owned());
            self.append(EventType::EffectIndeterminate, payload, attempt)?;
            return Ok(StepVerdict::Ended);
        }
        let mut payload = run.failed_payload(at, &refusal, evidence.start_failures);
        stamp_step_payload(
            &mut payload,
            &ReplayBasis::WorktreeOnlyFailure,
            evidence.record,
        );
        self.end_failed(run, payload)
    }

    /// Journal the attempt's `effect/failed` and end it.
    fn end_failed<T>(
        &mut self,
        run: &SequenceRun,
        payload: Value,
    ) -> Result<StepVerdict<T>, EngineError> {
        self.append(
            EventType::EffectFailed,
            payload,
            Some(run.attempt_id.to_string()),
        )
        .map(|_| StepVerdict::Ended)
    }

    /// Journal the attempt's `effect/indeterminate`, naming the step and
    /// carrying what of it is not proven over (#403), and end it.
    fn end_indeterminate<T>(
        &mut self,
        run: &SequenceRun,
        at: &StepAt,
        carried: &Carried,
        reason: &str,
        unproven: Unproven,
    ) -> Result<StepVerdict<T>, EngineError> {
        let mut reason = format!("sequence step '{}': {reason}", at.step.name);
        self.settle_non_success_sequence_private_git(
            carried.work_ran,
            carried.all_settled,
            &mut reason,
        );
        run.bound.deadline.name_words(&mut reason);
        self.append(
            EventType::EffectIndeterminate,
            json!(Indeterminate {
                effect_id: run.effect_id,
                attempt_id: run.attempt_id,
                reason,
                unproven,
            }),
            Some(run.attempt_id.to_string()),
        )
        .map(|_| StepVerdict::Ended)
    }
}

#[cfg(test)]
pub(super) mod settlement_tests;
