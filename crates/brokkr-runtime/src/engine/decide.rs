//! A seat's result, decided: checked against its schema, its declared
//! inputs joined to the facts the journal and the repository supply, and
//! the policy table's ruling journaled as the one transition (#288).
//!
//! [`Engine::decide`] parks a result that fails [`schema_problem`], and
//! otherwise journals [`Engine::ruling`] over [`Engine::decision_inputs`],
//! held to the [`VerifiedCandidate`] a passing verification bound.

use std::path::Path;

use brokkr_core::decision::PhaseResult;
use brokkr_core::envelope::EventType;
use brokkr_core::findings::{CheckedHead, ResidualPair};
use brokkr_core::fold::{computed_inputs, RunState};
use brokkr_core::policy::{Outcome, RuleSeverity, CHANGE, CONSECUTIVE_FAILURES, VISIT_PREFIX};
use brokkr_core::realms::{Boundary, LEGACY_REALM_KEY};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use brokkr_hands::hands::{GitPinError, HandsBoundary, Unanswered};

use super::worktree::{
    git_candidate_pinned, git_candidate_scoped, read_tree_with_excludes_under_pinned, GitCandidate,
    GitTrust, PinnedCheckout, TreeReading, Untracked,
};
use super::{artifact_failures, artifact_problem, phase_of, Engine, EngineError};
use crate::bundle::{ExecutableBody, Invocation, Seat, SeatClass, REALM_FACTS};
use crate::phase_name;
use crate::snapshot::pin_unanswered;

/// The engine-owned record a passing verification writes into its
/// decision's inputs, which the protected phase and ship are held to
/// (decision 0122 ruling 1): the name core's input table owns.
pub(super) const VERIFIED_CANDIDATE: &str = "verified_candidate";

/// The refusal wording when an existing repository's `HEAD` or root tree
/// cannot be read while binding or holding a verified candidate (#1570).
const CANDIDATE_TREE_UNREADABLE: &str = "verification candidate HEAD tree is unreadable";
const CANDIDATE_OWNERSHIP_REFUSED: &str =
    "verification candidate Git repository refused ownership check";

/// The immutable Git candidate a verification passed: HEAD and the tree
/// it identifies, read from a worktree with nothing uncommitted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct VerifiedCandidate {
    pub(super) head: String,
    pub(super) tree: String,
}

/// What a ruling owes the verified candidate: a passing verification
/// binds it, the protected phase and ship are held to it, and any other
/// ruling owes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CandidateDuty {
    Bind,
    Hold,
    None,
}

/// Outcome of checking the live worktree candidate against the sibling
/// `verify` phase's journaled witness (decision 0122).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum VerifiedWitnessCheck {
    Satisfied,
    MissingWitness,
    OwnershipRefused,
    Unreadable,
    Unanswered(Unanswered),
    Drift { expected: VerifiedCandidate },
}

/// What the worktree answers for a candidate: [`CandidateReading::Verified`]
/// (a clean commit and tree a verification can bind), [`CandidateReading::Unclean`]
/// (a tree with something uncommitted), [`CandidateReading::Unreadable`] (an
/// existing repository whose `HEAD` or root tree cannot be read, which fails
/// closed), [`CandidateReading::Unanswered`] (one Git gave no answer of, which
/// fails closed with its cause), or [`CandidateReading::NoCommit`] (no repository, an empty/unborn
/// one, or no git), which binds nothing and is held to nothing, as
/// `reviewed_heads` is recorded only where a repository answers.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum CandidateReading {
    Verified(VerifiedCandidate),
    Unclean,
    OwnershipRefused,
    Unreadable,
    Unanswered(Unanswered),
    NoCommit,
}

impl Engine {
    pub(super) fn decide(
        &mut self,
        state: &RunState,
        raw_result: Value,
    ) -> Result<(), EngineError> {
        let phase = phase_of(state, "decide without a phase")?;
        let seat = &self.bundle.seats[&phase];

        // Result schema (decision 0001): an object with a declared result
        // string, and in the protected phase a durable checked head of
        // its own effect, which any covered record projects (decision
        // 0109 ruling 7, fix round 0109a1r3). Violations park with the raw
        // evidence attached — never repaired, coerced, or handed to a
        // model to fix.
        let protected = self.bundle.is_protected_phase(&phase);
        let word = raw_result.get("result").and_then(Value::as_str);
        let checked = protected.then(|| {
            super::verdict::Producer::of(&phase, seat, state, word).and_then(|producer| {
                super::verdict::decided_head(&raw_result, &state.step_records, &producer)
            })
        });
        let observation = checked.as_ref().and_then(|checked| checked.as_ref().err());
        let problem = schema_problem(seat, &raw_result)
            .or_else(|| observation.map(ToString::to_string))
            .or_else(|| word_problem(&phase, seat, state, &raw_result));
        if let Some(problem) = problem {
            let inputs = super::payloads::schema_invalid_inputs(raw_result);
            let payload = super::payloads::into_value(&super::payloads::TransitionDecidedPayload {
                from: &phase,
                result: "__schema-invalid__",
                rule_id: None,
                next: None,
                severity: None,
                inputs: &inputs,
                problem: Some(format!("result failed schema validation: {problem}")),
            });
            self.append(EventType::TransitionDecided, payload, None)?;
            return Ok(());
        }

        let object = raw_result.as_object().expect("checked above");
        let result = object["result"]
            .as_str()
            .expect("checked above")
            .to_string();
        // A protected stop decides on no head (#1221, #1212).
        let checked = checked.and_then(Result::ok).flatten();
        let (inputs, unread) =
            self.decision_inputs(state, (&phase, checked), seat, object, &result)?;
        let mut payload = self.ruling(&phase, &result, &inputs, object);
        // The table rules on a ship's fail-closed facts. An unanswered Git
        // stated none of them, so no transition is taken on them, and a row
        // they missed is no missing row. A rule's own park keeps its reason.
        let ruled = payload["next"].is_null() && !payload["rule_id"].is_null();
        if let Some(error) = unread.filter(|_| !ruled) {
            park(&mut payload, &format!("ship facts were not read: {error}"));
        }
        self.bind_verified_candidate(state, &phase, &mut payload);
        self.record_junction_selection(&mut payload);
        self.append(EventType::TransitionDecided, payload, None)?;
        Ok(())
    }

    /// Record the closed junction arm(s) selected by an advancing non-`stop`
    /// transition (decision 0136, Slice 3). Parked decisions record nothing;
    /// `stop` rules never enter `junction_rules` because `parse_stage_junction`
    /// refuses both `on_ending["stop"]` (`ChainError::JunctionOnStop`) and
    /// `end: "stop"` (`ChainError::JunctionEndStop`), proved by
    /// `bundle::chain::junction::tests::parse_chain_junctions_refuses_every_schema_and_target_violation`
    /// and `junctions::hard_non_stop_junction_rule_records_selection_while_stop_does_not`.
    fn record_junction_selection(&self, payload: &mut Value) {
        if payload["next"].is_null() {
            return;
        }
        let rule_id = payload["rule_id"]
            .as_str()
            .expect("advancing ruling carries a rule_id");
        let Some(selections) = self.bundle.chain_state.junction_rules.get(rule_id) else {
            return;
        };
        let encoded = match selections.as_slice() {
            [single] => serde_json::to_value(single),
            many => serde_json::to_value(many),
        }
        .expect("junction selection serializes");
        payload["inputs"][brokkr_core::policy::JUNCTION_SELECTION] = encoded;
    }

    /// A passing verification binds the immutable Git candidate in the
    /// journal, never a seat-writable sidecar, and the protected phase and
    /// ship are held to it (decision 0122 ruling 1). The table determines
    /// what passes: no verifier result word is assumed.
    fn bind_verified_candidate(&self, state: &RunState, phase: &str, payload: &mut Value) {
        let excludes = self.verified_scratch_excludes();
        match self.candidate_duty(phase, payload) {
            CandidateDuty::Bind if self.boundary == Boundary::MicroVm => {
                park(payload, crate::bundle::MICROVM_GATE);
            }
            CandidateDuty::Bind => {
                apply_bind_reading(self.live_candidate_reading(excludes), payload)
            }
            CandidateDuty::Hold => self.hold_to_verified_candidate(phase, state, payload),
            CandidateDuty::None => {}
        }
    }

    /// A ruling that takes no transition, or a hard stop (`stops_run`: terminal
    /// `"stop"`), admits nothing, so it binds and is held to nothing. A
    /// `severity: "hard"` rule that advances to any non-stop-terminal target
    /// (including a working seat named `"stop"` or a junction arm into a
    /// recovery stage) still owes its candidate duty (decision 0122 ruling 1 as
    /// narrowed by decision 0136 ruling 11). Verify binds when it hands the
    /// candidate to the protected phase, or, where it is itself the protected
    /// phase, to any phase that does not end the run: a ruling that ends it
    /// leaves no judge or ship to hold. A bundle with no verify seat in any
    /// stage has no verification to bind.
    fn candidate_duty(&self, phase: &str, payload: &Value) -> CandidateDuty {
        let local = self.bundle.chain_state.index.local_phase(phase);
        let has_verify = self
            .bundle
            .seats
            .keys()
            .any(|seat| self.bundle.chain_state.index.local_phase(seat) == phase_name::VERIFY);
        let Some(next) = payload["next"].as_str() else {
            return CandidateDuty::None;
        };
        if !has_verify
            || (payload["severity"] == "hard"
                && crate::bundle::sequence::stops_run(&self.bundle.machine, next))
        {
            return CandidateDuty::None;
        }
        let next_is_protected = self.bundle.is_protected_phase(next);
        let phase_is_protected = self.bundle.is_protected_phase(phase);
        let ends = self.bundle.machine.terminal.iter().any(|t| t == next);
        match local {
            phase_name::VERIFY if next_is_protected => CandidateDuty::Bind,
            phase_name::VERIFY if phase_is_protected && !ends => CandidateDuty::Bind,
            phase_name::VERIFY => CandidateDuty::None,
            _ if self.phase_holds_verified_witness(phase) => CandidateDuty::Hold,
            _ => CandidateDuty::None,
        }
    }

    /// Whether `phase` is a post-verify protected or ship phase held to the
    /// sibling `verify` seat's journaled candidate witness (decision 0122).
    /// `verify` itself binds the next witness rather than being held to a prior
    /// visit's witness.
    pub(super) fn phase_holds_verified_witness(&self, phase: &str) -> bool {
        let local = self.bundle.chain_state.index.local_phase(phase);
        local != phase_name::VERIFY
            && (local == phase_name::SHIP || self.bundle.is_protected_phase(phase))
    }

    /// Resolve the verification result whose witness holds the current phase: prefer its
    /// own stage sibling `verify` (preserving intra-stage docs-return under
    /// decision 0041 ruling 5e), and otherwise walk back across protected/ship
    /// decisions to find a cross-stage `verify` that admitted `phase` via a
    /// junction (decision 0136 ruling 11).
    fn verified_result_for<'a>(&self, phase: &str, state: &'a RunState) -> Option<&'a PhaseResult> {
        let sibling = self
            .bundle
            .chain_state
            .index
            .sibling_phase(phase, phase_name::VERIFY);
        if let Some(result) = state.phase_results.get(&sibling) {
            return Some(result);
        }
        let events = self.store.load(&self.run_id).ok()?;
        for event in events.iter().rev() {
            let Some(from) = (event.event_type == EventType::TransitionDecided)
                .then(|| event.payload.get("from").and_then(Value::as_str))
                .flatten()
            else {
                continue;
            };
            let local = self.bundle.chain_state.index.local_phase(from);
            if local == phase_name::VERIFY {
                return state.phase_results.get(from);
            }
            if !self.bundle.is_protected_phase(from) && local != phase_name::SHIP {
                break;
            }
        }
        None
    }

    /// Shared decision 0122 verified-candidate witness check, reused by both
    /// `hold_to_verified_candidate` and the opt-in approval gate
    /// (`engine::approval`, decision 0147).
    pub(super) fn check_verified_witness(
        &self,
        phase: &str,
        state: &RunState,
        read_live: impl FnOnce() -> CandidateReading,
    ) -> VerifiedWitnessCheck {
        let Some(verified) = self.verified_result_for(phase, state) else {
            return VerifiedWitnessCheck::Satisfied;
        };
        let live = read_live();
        let expected = (verified.inputs.as_ref())
            .and_then(|inputs| inputs.get(VERIFIED_CANDIDATE))
            .and_then(|witness| serde_json::from_value::<VerifiedCandidate>(witness.clone()).ok());
        let boundary = self.hands_boundary();
        match (expected, live) {
            (_, CandidateReading::OwnershipRefused) => VerifiedWitnessCheck::OwnershipRefused,
            (_, CandidateReading::Unanswered(cause)) => VerifiedWitnessCheck::Unanswered(cause),
            (None, CandidateReading::NoCommit) => VerifiedWitnessCheck::Satisfied,
            (None, CandidateReading::Unreadable) => VerifiedWitnessCheck::Unreadable,
            (None, _) => VerifiedWitnessCheck::MissingWitness,
            (Some(expected), CandidateReading::Verified(found))
                if found == expected
                    || docs_only_between(&self.repo, &expected.head, &found.head, boundary)
                        == Some(true) =>
            {
                VerifiedWitnessCheck::Satisfied
            }
            (Some(expected), _) => VerifiedWitnessCheck::Drift { expected },
        }
    }

    /// What is judged or shipped is what verification passed, byte for
    /// byte, or that candidate under a delta the engine itself classifies
    /// as the repository's docs class at the verified head: the smith's
    /// docs return re-enters the protected phase without verify (decision
    /// 0041 ruling 5e) on the same classification. A run the table routed
    /// past verify is the table's to route, and so is one whose worktree
    /// names no commit; one verify ruled on in a repository carries a
    /// readable witness, or it parks.
    fn hold_to_verified_candidate(&self, phase: &str, state: &RunState, payload: &mut Value) {
        let check = self.check_verified_witness(phase, state, || {
            let excludes = self.verified_scratch_excludes();
            self.live_candidate_reading(excludes)
        });
        apply_witness_check(check, payload);
    }

    /// The inputs the table rules on: the seat's declared inputs, and
    /// over them the facts the journal computes and the repository
    /// answers, none of which a seat may claim; and the refusal of a Git
    /// that gave no answer for a ship's facts.
    fn decision_inputs(
        &self,
        state: &RunState,
        (phase, checked): (&str, Option<CheckedHead>),
        seat: &Seat,
        object: &Map<String, Value>,
        result: &str,
    ) -> Result<(Map<String, Value>, Option<GitPinError>), EngineError> {
        // Seat-supplied facts: everything the engine owns is dropped, and
        // only the seat's DECLARED inputs survive (decision 0007) — an
        // undeclared claim never reaches the table or the journal record.
        let mut inputs: Map<String, Value> = object
            .get("inputs")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        inputs.retain(|key, _| !crate::bundle::is_engine_owned(key));
        inputs.retain(|key, _| seat.inputs.iter().any(|declared| declared == key));
        // Journal-computed inputs overlay (never accepted from the seat).
        let counter_read = self
            .bundle
            .machine
            .reads_counter(phase, CONSECUTIVE_FAILURES);
        for (key, value) in computed_inputs(state, phase, result, counter_read) {
            inputs.insert(key, value);
        }
        // The phase-visit predicate (decision 0022), supplied for exactly
        // the phases this phase's rules ask about — counted from
        // `phase/entered`, never claimed by a seat.
        for visited in self.bundle.machine.visit_phases(phase) {
            let count = state.visits.get(&visited).copied().unwrap_or(0);
            inputs.insert(format!("{VISIT_PREFIX}{visited}"), Value::from(count));
        }
        let unread = self.repository_inputs(state, (phase, checked), &mut inputs)?;
        Ok((inputs, unread))
    }

    /// The facts the repository answers at decide time: the reviewed
    /// heads and the docs-only shortcut where a phase asks for them, and
    /// a ship's worktree and drift facts. `checked` is the protected
    /// result's journaled checked head. A ship's facts Git gave no answer
    /// for are recorded as their fail-closed ones, and the refusal returned.
    fn repository_inputs(
        &self,
        state: &RunState,
        (phase, checked): (&str, Option<CheckedHead>),
        inputs: &mut Map<String, Value>,
    ) -> Result<Option<GitPinError>, EngineError> {
        let repo = self.repo.as_path();
        // The realm this repository IS, when a map named it
        // (decision 0023): repository facts are recorded under the
        // realm's name — the shape the heritage protocol recorded and
        // the shape multi-realm runs will need. Unmapped, they are
        // recorded exactly as they always were.
        let realm = self
            .world
            .as_ref()
            .map(|world| match self.store.as_sqlite() {
                Some(sqlite) => world.try_realm_for_in(repo, sqlite),
                None => world.try_realm_for(repo),
            })
            .transpose()?
            .flatten()
            .map(|realm| realm.name.clone());
        let key = realm
            .clone()
            .unwrap_or_else(|| LEGACY_REALM_KEY.to_string());
        // The protected phase's reviewed head is the head its effect's
        // check accepted, as its result journaled it, never a fresh read
        // nor process memory (decision 0109 ruling 7): a protected result
        // without one is refused before here, so each protected decision
        // records its own head and no earlier review's stands in for it.
        if let Some(head) = checked {
            let head = head.as_str();
            inputs.insert("reviewed_heads".into(), json!({ key: head }));
            if let Some(docs_only) = self.fixes_docs_only(repo, phase, head) {
                inputs.insert("fixes_docs_only".into(), Value::Bool(docs_only));
            }
        }
        // Decision 0041 ruling 5: the smith owns review findings. Expose
        // the docs-only shortcut only when review sent this implement
        // visit back; verify failures and implement self-loops must still
        // pass through verify even when their delta happens to be prose.
        let local_phase = self.bundle.chain_state.index.local_phase(phase);
        let returned_from_review = local_phase == phase_name::IMPLEMENT
            && state
                .last_decision
                .as_ref()
                .is_some_and(|decision| self.bundle.is_protected_phase(&decision.from));
        if returned_from_review {
            if let Some(head) = self.host_head() {
                if let Some(docs_only) = self.fixes_docs_only(repo, phase, &head) {
                    inputs.insert("fixes_docs_only".into(), Value::Bool(docs_only));
                }
            }
        }
        if local_phase == phase_name::SHIP {
            let (read, unread) = match self.ship_reading() {
                Ok(read) => (read, None),
                Err(error) => ((None, true), Some(error)),
            };
            ship_inputs(state, read, realm.as_deref(), inputs);
            return Ok(unread.filter(|error| pin_unanswered(error).is_some()));
        }
        Ok(None)
    }

    /// The ship's `HEAD`, and whether its worktree is dirty, which is not
    /// asked where the `HEAD` refused.
    fn ship_reading(&self) -> Result<(Option<String>, bool), GitPinError> {
        let head = self.observe_host_head()?;
        let dirty = self.ship_dirty(self.verified_scratch_excludes());
        let dirty = dirty.map_err(|cause| GitPinError::unanswered(&self.repo, cause))?;
        Ok((head, dirty))
    }

    /// Whether the operated worktree is dirty, read through the active
    /// span's arm-time pin; a changed pin or unreadable tree counts as dirty
    /// rather than clean, so a nearer planted `.git` cannot hide an edit.
    fn ship_dirty(&self, excludes: &[String]) -> Result<bool, Unanswered> {
        let untracked = if excludes.is_empty() {
            Untracked::AsConfigured
        } else {
            Untracked::All
        };
        let reading = read_tree_with_excludes_under_pinned(
            &self.repo,
            untracked,
            excludes,
            self.hands_boundary(),
            self.span_pin(),
        );
        reading.map(dirty_reading)
    }

    /// Configured scratch exclusions when the `verify` seat explicitly opts into
    /// deterministic snapshotting; empty otherwise, preserving decision 0122's
    /// strict untracked-file check unchanged.
    pub(super) fn verified_scratch_excludes(&self) -> &[String] {
        crate::snapshot::verify_snapshot(&self.bundle).map_or(&[], |cfg| cfg.ignore.as_slice())
    }

    /// The decision payload: the table's ruling on (`phase`, `result`)
    /// over `inputs`, an advancing ruling held to its artifact gate.
    fn ruling(
        &self,
        phase: &str,
        result: &str,
        inputs: &Map<String, Value>,
        object: &Map<String, Value>,
    ) -> Value {
        let decided = |rule_id, next, severity, problem| {
            super::payloads::into_value(&super::payloads::TransitionDecidedPayload {
                from: phase,
                result,
                rule_id,
                next,
                severity,
                inputs,
                problem,
            })
        };
        match self.bundle.machine.evaluate(phase, result, inputs) {
            Outcome::Ruling {
                rule_id,
                next_phase,
                severity,
                requires_artifacts,
                ..
            } => {
                // Artifact gate: an advancing ruling that names artifacts
                // advances only if each exists as a non-empty regular file
                // in the workdir, probed exactly once, here, at decide
                // time. A miss fails closed through the park path — no
                // seat is asked, no seat attests (decision 0001).
                let failures = artifact_failures(&self.workdir(), &requires_artifacts);
                if failures.is_empty() {
                    let severity = RuleSeverity::named(&severity)
                        .expect("validated phase-machine ruling carries a RuleSeverity");
                    decided(Some(&rule_id), Some(&next_phase), Some(severity), None)
                } else {
                    // Severity is a property of a taken transition; none
                    // is taken. rule_id stays: the rule DID match, and
                    // that identity distinguishes a gate block from
                    // an unmatched pair in the journal.
                    decided(
                        Some(&rule_id),
                        None,
                        None,
                        Some(artifact_problem(&rule_id, &failures)),
                    )
                }
            }
            // A rule-driven park (decision 0022). The v1 event vocabulary
            // already spells it: a decision with a rule_id and no next is
            // exactly "a rule matched and no transition was taken" — the
            // shape the artifact gate writes. `severity` stays null
            // because severity is a property of a taken transition.
            Outcome::Park { rule_id, reason } => decided(
                Some(&rule_id),
                None,
                None,
                Some(park_problem(object, &reason).to_string()),
            ),
            Outcome::Unmatched => decided(None, None, None, Some("no rule matched".to_string())),
            Outcome::Refused { problem } => decided(None, None, None, Some(problem.to_string())),
        }
    }
}

/// A rule-driven park's problem (decision 0092 ruling 3): the parked
/// seat's own non-empty notes, which say what the operator must answer
/// (the escalation's reasoning, the environment that blocked a seat),
/// else the rule's reason. The fold prefixes the rule's id either way.
fn park_problem<'a>(object: &'a Map<String, Value>, reason: &'a str) -> &'a str {
    object
        .get("notes")
        .and_then(Value::as_str)
        .filter(|notes| !notes.is_empty())
        .unwrap_or(reason)
}

/// Why `raw_result` fails the seat's result schema (decision 0001): an
/// object with a declared result string, and a declared `change` input
/// spelled as an identifier. `None` when it passes.
fn schema_problem(seat: &Seat, raw_result: &Value) -> Option<String> {
    match raw_result.as_object() {
        None => Some("seat result is not an object".to_string()),
        Some(object) => match object.get("result").and_then(Value::as_str) {
            None => Some("seat result has no 'result' string".to_string()),
            Some(r) if !seat.results.iter().any(|allowed| allowed == r) => Some(format!(
                "seat result '{r}' is not among declared results {:?}",
                seat.results
            )),
            Some(_) => object
                .get("inputs")
                .and_then(Value::as_object)
                .and_then(|inputs| inputs.get(CHANGE))
                .filter(|_| seat.inputs.iter().any(|input| input == CHANGE))
                .and_then(|value| match value.as_str() {
                    Some(change) if brokkr_core::policy::is_identifier(change) => None,
                    _ => Some(format!(
                        "declared input '{CHANGE}' must match ^[a-z0-9][a-z0-9._-]*$, got {value}"
                    )),
                }),
        },
    }
}

/// Why a schema-valid `raw_result`'s word is refused (decision 0109
/// ruling 2): a gate's word, or the aggregate a panel's engine wrote,
/// bound to its stamped findings and to the residual pair `seat`
/// compiles. The word is never rewritten; a refusal parks as a malformed
/// result. A work seat's word outside a panel is not a verdict.
fn word_problem(phase: &str, seat: &Seat, state: &RunState, raw_result: &Value) -> Option<String> {
    let object = raw_result.as_object().expect("checked above");
    let word = object["result"].as_str().expect("checked above");
    let pair = ResidualPair::declared_in(&seat.inputs);
    (binds_its_word(phase, seat, state))
        .then(|| super::verdict::bind_word(object, word, pair, seat.gate_read.is_some()).err())
        .flatten()
        .map(|refusal| format!("the seat's word was refused: {refusal}"))
}

/// Whether the word `seat` ended `state`'s effect with is one ruling 2
/// binds: a gate's, or a panel's engine-written aggregate, read from the
/// compiled body the effect selected and the step its success named. A
/// body the journal cannot place is bound, never exempted.
fn binds_its_word(phase: &str, seat: &Seat, state: &RunState) -> bool {
    match seat.body.selected(state.strategy_for(phase)) {
        Some((ExecutableBody::Invocation(Invocation::Single { class, .. }), _)) => {
            *class == SeatClass::Gate
        }
        Some((ExecutableBody::Sequence { steps }, _)) => (steps.iter())
            .find(|step| Some(step.name.as_str()) == state.ending_step.as_deref())
            .or(steps.last())
            .is_none_or(super::sequence::binds_its_word),
        Some((ExecutableBody::Invocation(Invocation::Panel { .. }), _)) | None => true,
    }
}

/// A ship's facts: whether its worktrees are dirty, and whether the head
/// drifted from the one the protected phase recorded, keyed by realm in
/// a mapped world. `head` is the ship's own pinned read of `repo`'s HEAD.
fn ship_inputs(
    state: &RunState,
    (head, dirty): (Option<String>, bool),
    realm: Option<&str>,
    inputs: &mut Map<String, Value>,
) {
    inputs.insert("dirty_worktrees".into(), Value::Bool(dirty));
    // Fail-closed: when the protected phase RECORDED heads,
    // ship always answers the drift question. A repo that
    // no longer resolves to a recorded realm, or a realm
    // whose head was never recorded, is indistinct from
    // drift — silence here shipped where the old code
    // re-armed review (this run's own review caught it).
    let drifted = state
        .reviewed_heads
        .as_ref()
        .map(|recorded| match recorded.head_for(realm) {
            Some(reviewed) => head.as_deref() != Some(reviewed),
            None => true,
        });
    if let Some(drifted) = drifted {
        inputs.insert("drift_detected".into(), Value::Bool(drifted));
    }
    // The same facts, keyed by realm — one realm today,
    // several when multi-realm runs arrive. Recorded only in
    // a mapped world, so an unmapped run's decision payload
    // is byte-for-byte the one it always wrote.
    if let Some(realm) = realm {
        let mut facts = Map::new();
        if let Some(head) = &head {
            facts.insert("head".into(), Value::from(head.clone()));
        }
        facts.insert("dirty_worktrees".into(), Value::Bool(dirty));
        if let Some(drifted) = drifted {
            facts.insert("drift_detected".into(), Value::Bool(drifted));
        }
        inputs.insert(REALM_FACTS.into(), json!({ realm: Value::Object(facts) }));
    }
}

/// Whether every path the tree at `to` differs from the tree at `from` in
/// lies in the docs class the repository declared at `from` (decision 0039
/// ruling 3): the one classification the smith's docs return and the
/// verified candidate's hold (decision 0122 ruling 1) both read. `None`
/// when the question has no honest answer: no class at `from`, a diff git
/// cannot take, or an empty one.
pub(super) fn docs_only_between(
    repo: &Path,
    from: &str,
    to: &str,
    boundary: HandsBoundary,
) -> Option<bool> {
    let class = super::docs_class(repo, from, boundary)?;
    let paths = crate::anchor::changed_paths_under(repo, from, to, boundary)?;
    if paths.is_empty() {
        return None;
    }
    Some(
        paths
            .iter()
            .all(|path| class.iter().any(|pattern| pattern.is_match(path))),
    )
}

/// The candidate the worktree holds: HEAD and its tree where a commit
/// answers, verified only if git reads the tree clean counting every
/// untracked file, whatever the repository's own status setting hides. A
/// status git refuses is unclean, and one it gave no answer to is
/// unanswered. Check the commit and tree again after status so that a checkout during the read refuses admission.
pub(super) fn candidate_reading(
    repo: &Path,
    excludes: &[String],
    boundary: HandsBoundary,
    pinned: Option<&PinnedCheckout>,
) -> CandidateReading {
    let trust = GitTrust::for_boundary_and_excludes(boundary, excludes);
    candidate_reading_with(
        || match pinned {
            Some(pinned) => git_candidate_pinned(repo, trust, pinned),
            None => git_candidate_scoped(repo, trust),
        },
        || read_tree_with_excludes_under_pinned(repo, Untracked::All, excludes, boundary, pinned),
    )
}

impl Engine {
    /// The live candidate read through the active span's arm-time checkout
    /// pin: a replaced entry fails closed instead of reading a fresh `.git`.
    pub(in crate::engine) fn live_candidate_reading(
        &self,
        excludes: &[String],
    ) -> CandidateReading {
        candidate_reading(&self.repo, excludes, self.hands_boundary(), self.span_pin())
    }
}

/// The ship decision's reading rule: an unreadable or refused tree reading
/// counts as dirty rather than clean, so a nearer planted `.git` or a refused
/// pin cannot hide an edit.
pub(super) fn dirty_reading(reading: TreeReading) -> bool {
    matches!(
        reading,
        TreeReading::Dirty | TreeReading::Unrun | TreeReading::Refused
    )
}

fn candidate_reading_with(
    mut candidate: impl FnMut() -> GitCandidate,
    status: impl FnOnce() -> Result<TreeReading, Unanswered>,
) -> CandidateReading {
    let before = match candidate() {
        GitCandidate::Present { head, tree } => (head, tree),
        GitCandidate::NoCommit => return CandidateReading::NoCommit,
        GitCandidate::OwnershipRefused => return CandidateReading::OwnershipRefused,
        GitCandidate::UnreadableTree => return CandidateReading::Unreadable,
        GitCandidate::Unanswered(cause) => return CandidateReading::Unanswered(cause),
    };
    match status() {
        Ok(TreeReading::Clean) => {}
        Ok(TreeReading::Dirty | TreeReading::Refused | TreeReading::Unrun) => {
            return CandidateReading::Unclean
        }
        Err(cause) => return CandidateReading::Unanswered(cause),
    }
    match candidate() {
        GitCandidate::Present { head, tree } if (&head, &tree) == (&before.0, &before.1) => {
            CandidateReading::Verified(VerifiedCandidate { head, tree })
        }
        GitCandidate::Unanswered(cause) => CandidateReading::Unanswered(cause),
        GitCandidate::Present { .. }
        | GitCandidate::NoCommit
        | GitCandidate::OwnershipRefused
        | GitCandidate::UnreadableTree => CandidateReading::Unclean,
    }
}

/// The refusal wording of a candidate Git gave no answer of.
fn candidate_unanswered(cause: &Unanswered) -> String {
    format!("verification candidate was not read: {cause}")
}

fn apply_bind_reading(reading: CandidateReading, payload: &mut Value) {
    match reading {
        CandidateReading::Verified(candidate) => {
            payload["inputs"][VERIFIED_CANDIDATE] = json!(candidate);
        }
        CandidateReading::Unclean => park(payload, "verification candidate is dirty"),
        CandidateReading::OwnershipRefused => park(payload, CANDIDATE_OWNERSHIP_REFUSED),
        CandidateReading::Unreadable => park(payload, CANDIDATE_TREE_UNREADABLE),
        CandidateReading::Unanswered(cause) => park(payload, &candidate_unanswered(&cause)),
        CandidateReading::NoCommit => {}
    }
}

fn apply_witness_check(check: VerifiedWitnessCheck, payload: &mut Value) {
    match check {
        VerifiedWitnessCheck::Satisfied => {}
        VerifiedWitnessCheck::OwnershipRefused => park(payload, CANDIDATE_OWNERSHIP_REFUSED),
        VerifiedWitnessCheck::Unreadable => park(payload, CANDIDATE_TREE_UNREADABLE),
        VerifiedWitnessCheck::Unanswered(cause) => park(payload, &candidate_unanswered(&cause)),
        VerifiedWitnessCheck::MissingWitness => park(
            payload,
            "verified candidate witness is missing or unreadable",
        ),
        VerifiedWitnessCheck::Drift { .. } => park(
            payload,
            "candidate differs from the journaled verified HEAD/tree or is dirty",
        ),
    }
}

/// The candidate's refusal: the ruling keeps its rule, takes no
/// transition, and says why, the shape a blocked artifact gate writes.
fn park(payload: &mut Value, problem: &str) {
    payload["next"] = Value::Null;
    payload["severity"] = Value::Null;
    payload["problem"] = Value::String(problem.into());
}

#[cfg(test)]
#[path = "candidate_binding_tests.rs"]
mod candidate_binding_tests;

#[cfg(test)]
#[path = "snapshot_tests.rs"]
pub(in crate::engine) mod snapshot_tests;
