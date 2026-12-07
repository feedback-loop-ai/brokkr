//! The steps of [`parse_sequence`](super::parse_sequence) (#288, slice G):
//! the step list, each step's name, its results vocabulary, its body by its
//! shape (the dialect step's its own), and its class. `parse_sequence` reads
//! as their sequence.

use std::collections::BTreeSet;

use brokkr_core::policy::{Machine, Rule};
use brokkr_hands::hands::HandsSpec;
use serde_json::Value;

use super::charters::parse_role_under;
use super::gate::{self, GateAssessment, WorkSite};
use super::parse::{SeatScope, SiteCompiler};
use super::site_form::{classify, StepShape, STEP};
use super::{
    command_parts, dialect_gate_site, dialect_results, parse_class, parse_command,
    record_inline_tools, refuse_class_without_a_driver, resolve_reference, Aggregate, BodyRefusal,
    CompileError, DialectExecution, Invocation, SeatBody, SeatClass, SelectCase, SequenceStep,
    StepBody,
};
use crate::dialect::{Dialect, DialectPhase};

/// One sequence step as its seat wrote it: the seat's phase, the step's
/// name and `phase:name`, and its declaration.
#[derive(Clone, Copy)]
pub(super) struct StepAt<'s> {
    pub(super) phase: &'s str,
    pub(super) name: &'s str,
    pub(super) what: &'s str,
    pub(super) raw: &'s Value,
}

/// A step's body, the results vocabulary it compiles with, and the hands
/// its agent declared, before its class is judged.
pub(super) struct ParsedStep {
    pub(super) body: StepBody,
    pub(super) results: Vec<String>,
    pub(super) hands: Option<HandsSpec>,
}

/// The words the non-empty-`results` check and the no-vocabulary check
/// share.
const OWN_RESULTS: &str = "needs its own non-empty 'results' vocabulary";

/// Why a seat's sequence, one of its steps' names or results, or a
/// dialect step was refused: one variant per check, in the order the
/// checks run, so a test can tell which fired even where two share their
/// words. It becomes text only in [`refused`].
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum SequenceRefusal<'a> {
    #[error("seat '{phase}' sequence must be an array")]
    NotArray { phase: &'a str },
    #[error(
        "seat '{phase}' sequence needs at least two steps; \
         a one-step sequence is a single seat"
    )]
    TooFew { phase: &'a str },
    #[error("seat '{phase}' sequence step {index} needs a non-empty 'name'")]
    Nameless { phase: &'a str, index: usize },
    #[error(
        "seat '{phase}' sequence has duplicate step name '{name}' \
         (step names are case-insensitive)"
    )]
    Duplicate { phase: &'a str, name: &'a str },
    #[error(
        "sequence step '{what}' is final and receives the seat's results; remove its ignored 'results'"
    )]
    FinalWritesResults { what: &'a str },
    #[error("sequence step '{what}' {text}", text = OWN_RESULTS)]
    EmptyResults { what: &'a str },
    #[error("sequence step '{what}' {text}", text = OWN_RESULTS)]
    NoVocabulary { what: &'a str },
    #[error("sequence step '{what}' dialect must be 'validate' or 'check'")]
    NoOperation { what: &'a str },
    #[error(
        "sequence step '{what}' uses dialect operation '{operation}'; phase '{phase}' needs '{expected}'"
    )]
    WrongOperation {
        what: &'a str,
        operation: &'a str,
        phase: &'a str,
        expected: &'a str,
    },
    #[error("phase '{phase}' needs a realm dialect to resolve step '{name}'")]
    NoDialect { phase: &'a str, name: &'a str },
    #[error(
        "sequence step '{what}' declares 'tools' on a dialect step whose \
         '{operation}' the dialect does not supply; no executable site \
         exists to own the declaration, so it could only be discarded — \
         refused (decision 0065 slice one, design D5)"
    )]
    ToolsWithoutSite { what: &'a str, operation: &'a str },
    #[error("dialect '{dialect}' declares phase '{phase}' {operation} unsupported")]
    Unsupported {
        dialect: &'a str,
        phase: &'a str,
        operation: &'a str,
    },
}

/// What [`step_results`] refuses with: this file's typed refusal, or the
/// aggregate's member-marker refusal carried unchanged.
#[derive(Debug)]
pub(super) enum StepFault<'a> {
    Refused(SequenceRefusal<'a>),
    Compile(CompileError),
}

/// The one place a [`SequenceRefusal`] becomes the operator's text.
fn refused(refusal: SequenceRefusal<'_>) -> CompileError {
    CompileError::Invalid(refusal.to_string())
}

/// A [`StepFault`] at [`parse_sequence`]'s edge: the refusal as its text,
/// the carried error unchanged.
fn step_fault(fault: StepFault<'_>) -> CompileError {
    match fault {
        StepFault::Refused(refusal) => refused(refusal),
        StepFault::Compile(error) => error,
    }
}

/// The seat's `sequence`: an array of at least two steps.
pub(super) fn sequence_steps<'v>(
    phase: &'v str,
    raw: &'v Value,
) -> Result<&'v [Value], SequenceRefusal<'v>> {
    let steps_raw = raw
        .get("sequence")
        .and_then(Value::as_array)
        .ok_or(SequenceRefusal::NotArray { phase })?;
    if steps_raw.len() < 2 {
        return Err(SequenceRefusal::TooFew { phase });
    }
    Ok(steps_raw)
}

/// Step `index`'s non-empty name, unique case-insensitively among the
/// `steps` parsed before it.
pub(super) fn step_name<'v>(
    phase: &'v str,
    index: usize,
    step_raw: &'v Value,
    steps: &[SequenceStep],
) -> Result<&'v str, SequenceRefusal<'v>> {
    let name = step_raw
        .get("name")
        .and_then(Value::as_str)
        .filter(|n| !n.is_empty())
        .ok_or(SequenceRefusal::Nameless { phase, index })?;
    if steps.iter().any(|s| s.name.eq_ignore_ascii_case(name)) {
        return Err(SequenceRefusal::Duplicate { phase, name });
    }
    Ok(name)
}

/// The step's results vocabulary: the final step receives the seat's, and
/// writes none of its own; another step writes its own non-empty
/// `results`, or takes what its declared aggregate requires.
pub(super) fn step_results<'s>(
    at: SeatScope<'_>,
    step: StepAt<'s>,
    final_step: bool,
) -> Result<Vec<String>, StepFault<'s>> {
    let StepAt {
        what,
        raw: step_raw,
        ..
    } = step;
    if final_step && step_raw.get("results").is_some() {
        return Err(StepFault::Refused(SequenceRefusal::FinalWritesResults {
            what,
        }));
    }
    if final_step {
        Ok(at.results.to_vec())
    } else if step_raw.get("results").is_some() {
        let values = step_raw
            .get("results")
            .and_then(Value::as_array)
            .map(|values| {
                values
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .filter(|values| !values.is_empty())
            .ok_or(StepFault::Refused(SequenceRefusal::EmptyResults { what }))?;
        Aggregate::refuse_member_marker(&values, &format!("sequence step '{what}'"))
            .map_err(StepFault::Compile)?;
        Ok(values)
    } else if let Some(aggregate) = step_raw
        .get("aggregate")
        .and_then(Value::as_str)
        .and_then(Aggregate::parse)
    {
        Ok(aggregate
            .required_results()
            .iter()
            .map(|result| (*result).to_string())
            .collect())
    } else {
        Err(StepFault::Refused(SequenceRefusal::NoVocabulary { what }))
    }
}

/// The step's body by its shape, with the `step_results` it compiles with
/// and its agent's hands; `None` for a dialect check its dialect does not
/// supply, which compiles to no step.
pub(super) fn step_body(
    compiler: &mut SiteCompiler<'_>,
    at: SeatScope<'_>,
    step: StepAt<'_>,
    shape: StepShape,
    step_results: Vec<String>,
) -> Result<Option<ParsedStep>, CompileError> {
    let StepAt {
        what,
        raw: step_raw,
        ..
    } = step;
    super::replay::refuse_deduplicates(what, step_raw, super::replay::ReplaySiteContext::Sequence)?;
    let shape = super::crew::bind::check_step_binding(compiler.crew.as_mut(), what, shape)?;
    let mut agent_hands = None;
    let body = match shape {
        StepShape::Dialect => return dialect_step(compiler, at, step),
        StepShape::Agent => {
            let resolved =
                resolve_reference(compiler, at.dir, what, step_raw, at.secrets, STEP.role)?;
            agent_hands = resolved.hands;
            StepBody::Invocation(Invocation::Single {
                role_path: resolved.role_path,
                command: resolved.command,
                candidates: resolved.candidates,
                written: Vec::new(),
                class: (),
            })
        }
        StepShape::Panel => {
            let step_at = SeatScope {
                results: &step_results,
                ..at
            };
            let (members, aggregate) = compiler.parse_panel(step_at, what, step_raw)?;
            StepBody::Invocation(Invocation::Panel { members, aggregate })
        }
        StepShape::Inline => {
            let written = compiler.inline_written(at, what, step_raw, false)?;
            let hb = crate::container::hands_boundary(compiler.boundary);
            let sites = &mut compiler.sites;
            StepBody::Invocation(Invocation::Single {
                role_path: parse_role_under(at.dir, what, step_raw, compiler.charters, sites, hb)?,
                command: parse_command((compiler.engine, at.dir), what, step_raw, at.secrets)?,
                candidates: Vec::new(),
                written,
                class: (),
            })
        }
    };
    Ok(Some(ParsedStep {
        body,
        results: step_results,
        hands: agent_hands,
    }))
}

/// A dialect step's operation and the realm dialect that resolves it: the
/// step writes an operation, the one its phase needs (`check` for a loop
/// phase, `validate` otherwise), and only then is a dialect required.
fn dialect_operation<'a>(
    step: StepAt<'a>,
    dialect: Option<&'a Dialect>,
) -> Result<(&'a str, &'a Dialect), SequenceRefusal<'a>> {
    let StepAt {
        phase,
        name,
        what,
        raw,
    } = step;
    let operation = raw
        .get("dialect")
        .and_then(Value::as_str)
        .ok_or(SequenceRefusal::NoOperation { what })?;
    let expected = if DialectPhase::parse(phase).is_some_and(DialectPhase::is_loop) {
        "check"
    } else {
        "validate"
    };
    if operation != expected {
        return Err(SequenceRefusal::WrongOperation {
            what,
            operation,
            phase,
            expected,
        });
    }
    let dialect = dialect.ok_or(SequenceRefusal::NoDialect { phase, name })?;
    Ok((operation, dialect))
}

/// A dialect step whose operation its dialect does not supply: an
/// unsupplied `check` that writes no `tools` is admitted and compiles to no
/// step; an unsupplied `validate` is refused.
fn unsupplied<'a>(
    step: StepAt<'a>,
    operation: &'a str,
    dialect: &'a Dialect,
) -> Result<(), SequenceRefusal<'a>> {
    if operation == "check" {
        // No executable site is compiled for an unsupported
        // check, so a `tools` declaration here would have no
        // owner and could only be discarded (design D5.2).
        if step.raw.get("tools").is_some() {
            return Err(SequenceRefusal::ToolsWithoutSite {
                what: step.what,
                operation,
            });
        }
        return Ok(());
    }
    Err(SequenceRefusal::Unsupported {
        dialect: &dialect.name,
        phase: step.phase,
        operation,
    })
}

/// A dialect step: the operation its phase needs, resolved by the realm's
/// dialect into an exec-generated check judged as a site; `None` for a
/// `check` the dialect does not supply.
fn dialect_step(
    compiler: &mut SiteCompiler<'_>,
    at: SeatScope<'_>,
    step: StepAt<'_>,
) -> Result<Option<ParsedStep>, CompileError> {
    let StepAt {
        phase,
        what,
        raw: step_raw,
        ..
    } = step;
    let (operation, dialect) = dialect_operation(step, compiler.dialect).map_err(refused)?;
    let Some(command) = dialect.validation(phase) else {
        return unsupplied(step, operation, dialect)
            .map(|()| None)
            .map_err(refused);
    };
    let synthetic = dialect_gate_site(what, compiler.boundary)?;
    // The dialect's validator is an exec-generated check: it can
    // own a checked empty declaration and represents no nonempty
    // local field (design D5.2), judged against the command the
    // validator actually runs.
    record_inline_tools(
        (compiler.engine, at.dir),
        what,
        step_raw,
        false,
        &command_parts(&synthetic),
        Some(compiler.agents.adapters()?),
        &mut compiler.sites,
    )?;
    compiler.judge(at, what, &synthetic, &[], None)?;
    // A final dialect step emits the deterministic adapter's two
    // outcomes, not every result the enclosing seat accepts. Keeping
    // that actual vocabulary on the compiled step lets the engine see
    // an earlier author result which no remaining step can produce
    // (notably `upstream`) and end the sequence at that boundary.
    let step_results = dialect_results(phase)
        .into_iter()
        .map(str::to_string)
        .collect();
    Ok(Some(ParsedStep {
        body: StepBody::Dialect {
            execution: DialectExecution {
                argv: command.argv.clone(),
                state: command.state.clone(),
            },
        },
        results: step_results,
        hands: None,
    }))
}

/// The step's canonical class (GP1): a dialect step's validator
/// judges, so it is a gate; a panel step is one when its members are.
pub(super) fn step_class(
    compiler: &mut SiteCompiler<'_>,
    at: SeatScope<'_>,
    step: StepAt<'_>,
    body: &StepBody,
    agent_hands: Option<HandsSpec>,
) -> Result<SeatClass, CompileError> {
    let StepAt {
        what,
        raw: step_raw,
        ..
    } = step;
    Ok(match body {
        StepBody::Invocation(Invocation::Single { candidates, .. }) => {
            compiler.judge(at, what, step_raw, candidates, agent_hands)?
        }
        StepBody::Invocation(Invocation::Panel { members, .. }) => {
            refuse_class_without_a_driver(what, step_raw)?;
            SeatClass::of(matches!(
                super::gate::panel_assessment(members),
                super::GateAssessment::AllGate
            ))
        }
        StepBody::Dialect { .. } => SeatClass::Gate,
    })
}

/// Parse a sequence body: named steps, each a single driver or a panel,
/// run serially inside one effect. At least two steps (a one-step
/// sequence is a single seat); names unique case-insensitively. Beside them,
/// `has_gate`: every step, a dialect one or an unsupplied check too, WROTE `gate`.
pub(super) fn parse_sequence(
    compiler: &mut SiteCompiler<'_>,
    at: SeatScope<'_>,
    phase: &str,
    raw: &Value,
) -> Result<(Vec<SequenceStep>, GateAssessment), CompileError> {
    let steps_raw = sequence_steps(phase, raw).map_err(refused)?;
    let mut steps: Vec<SequenceStep> = Vec::with_capacity(steps_raw.len());
    let mut whole_gate = GateAssessment::AllGate;
    for (index, step_raw) in steps_raw.iter().enumerate() {
        let name = step_name(phase, index, step_raw, &steps).map_err(refused)?;
        let what = format!("{phase}:{name}");
        let shape = classify(&what, step_raw, &STEP)?;
        let step = StepAt {
            phase,
            name,
            what: &what,
            raw: step_raw,
        };
        let step_results =
            step_results(at, step, index + 1 == steps_raw.len()).map_err(step_fault)?;
        let written = (shape == StepShape::Dialect)
            .then(|| parse_class(&what, step_raw).unwrap_or(SeatClass::Work));
        let parsed = step_body(compiler, at, step, shape, step_results)?;
        if written == Some(SeatClass::Work) {
            whole_gate.first_work(WorkSite {
                path: vec![name.into()],
                compiled: parsed.is_some(),
            });
        }
        let Some(parsed) = parsed else { continue };
        let class = step_class(compiler, at, step, &parsed.body, parsed.hands)?;
        if written.is_none() {
            if let GateAssessment::ContainsWork(site) =
                gate::step_assessment(name, class, &parsed.body)
            {
                whole_gate.first_work(site);
            }
        }
        steps.push(SequenceStep {
            name: name.to_string(),
            class,
            results: parsed.results,
            body: parsed.body,
            ends_on: Vec::new(),
            hard_results: Vec::new(),
            residual: at.residual,
            declares_change: at.declares_change,
        });
    }
    Ok((steps, whole_gate))
}

/// Derive every sequence step's compiled endings, and refuse a table arm
/// whose word no step of the sequence can emit (decision 0050, ruling 7).
/// In the `protected` phase, refuse a pre-gate ending that is no stop.
pub(super) fn stamp_endings(
    machine: &Machine,
    bundle: &str,
    at: (&str, bool),
    seat_results: &[String],
    body: &mut SeatBody,
) -> Result<(), CompileError> {
    let case = &SelectCase::Default;
    stamp_case(machine, bundle, at, seat_results, (case, body))
}

/// [`stamp_endings`] of `body`, read under `case` of its seat's body.
fn stamp_case(
    machine: &Machine,
    bundle: &str,
    (phase, protected): (&str, bool),
    seat_results: &[String],
    (case, body): (&SelectCase, &mut SeatBody),
) -> Result<(), CompileError> {
    match body {
        SeatBody::Invocation(_) => Ok(()),
        SeatBody::Sequence { steps } => {
            stamp_sequence(machine, bundle, phase, seat_results, steps)?;
            match protected {
                true => refuse_pre_gate_ending((phase, case), seat_results, steps),
                false => Ok(()),
            }
        }
        SeatBody::Select { cases, default } => {
            let at = (phase, protected);
            for (word, body) in cases.iter_mut() {
                let case = &SelectCase::Strategy(word.as_str().into());
                stamp_case(machine, bundle, at, seat_results, (case, body))?;
            }
            if let Some(default) = default.as_deref_mut() {
                let case = &SelectCase::Default;
                stamp_case(machine, bundle, at, seat_results, (case, default))?;
            }
            Ok(())
        }
    }
}

/// Refuse a protected sequence whose step before its first gate step may
/// end the sequence on a word the engine can never take there:
/// - a word that is not one of its compiled hard words, which journals no
///   gate record and stops nothing, so decide could only refuse it (#1212
///   L1);
/// - a hard word the seat's results do not declare, which decide refuses
///   as outside the seat's results before it reads the stop (1221a2's
///   review, L1).
///
/// A declared hard word there is a stop, which decide takes; a sequence
/// with no gate step decides on its terminal. The refusal names `case`,
/// the case of the seat's body the sequence was read under.
pub(crate) fn refuse_pre_gate_ending(
    (seat, case): (&str, &SelectCase),
    seat_results: &[String],
    steps: &[SequenceStep],
) -> Result<(), CompileError> {
    for step in before_every_gate(steps).unwrap_or_default() {
        for word in &step.ends_on {
            let hard = step.hard_results.contains(word);
            if hard && seat_results.contains(word) {
                continue;
            }
            let (seat, case) = (seat.to_string(), case.clone());
            let (step, word) = (step.name.clone(), word.clone());
            return Err(CompileError::Body(match hard {
                false => BodyRefusal::PreGateEnding {
                    seat,
                    case,
                    step,
                    word,
                },
                true => BodyRefusal::PreGateUndeclared {
                    seat,
                    case,
                    step,
                    word,
                },
            }));
        }
    }
    Ok(())
}

/// The steps of `steps` before its first gate step, or none when no step
/// is a gate. A work step there, ended on a compiled hard word, is a stop:
/// compile refuses any other ending there and decide takes that stop, so
/// both read this one geometry (#1221, LOW 2).
pub(crate) fn before_every_gate(steps: &[SequenceStep]) -> Option<&[SequenceStep]> {
    let first_gate = steps
        .iter()
        .position(|step| step.class == SeatClass::Gate)?;
    Some(&steps[..first_gate])
}

/// A sequence's compiled endings: each non-final step's ending words, and
/// the arms its phase's table holds that the sequence cannot reach.
fn stamp_sequence(
    machine: &Machine,
    bundle: &str,
    phase: &str,
    seat_results: &[String],
    steps: &mut [SequenceStep],
) -> Result<(), CompileError> {
    let hard = hard_results(machine, phase);
    let last = steps.len().saturating_sub(1);
    let emittables: Vec<BTreeSet<String>> = steps.iter().map(emittable).collect();
    // Endings depend on the endings of the steps after them: whether a
    // later step is reachable at all turns on whether the steps before it
    // have a word that lets the run continue. Compute from the end back.
    let mut endings: Vec<Vec<String>> = vec![Vec::new(); steps.len()];
    let mut passable = vec![false; steps.len()];
    for index in (0..last).rev() {
        let later = reachable_after(&emittables, &passable, index, last);
        let ends = endings_of(&emittables[index], &later, seat_results, &hard);
        passable[index] = emittables[index].iter().any(|word| !ends.contains(word));
        endings[index] = ends;
    }
    // The final step (the schema gives a sequence at least one) ends the
    // sequence by definition, so it holds no endings of its own.
    for (index, step) in steps.iter_mut().enumerate() {
        step.ends_on = std::mem::take(&mut endings[index]);
        step.hard_results = if index == last {
            Vec::new()
        } else {
            emittables[index]
                .iter()
                .filter(|word| hard.contains(*word))
                .cloned()
                .collect()
        };
    }
    refuse_unreachable(machine, bundle, phase, steps)
}

/// The words a step can report to the composed table: a panel step's
/// declared results narrowed to what its aggregate can emit — `pass`/`fail`
/// for `unanimous-pass`, and every declared word for `review-panel`, whose
/// worst member's word is returned verbatim — and every other step's
/// declared results. A panel's `results` is the vocabulary it declares (the
/// seat's own for the final step), which may be wider than the aggregate's
/// required results and, for `unanimous-pass`, wider than what the
/// aggregate emits; `emits` narrows it (decision 0050, ruling 7).
fn emittable(step: &SequenceStep) -> BTreeSet<String> {
    match &step.body {
        StepBody::Invocation(Invocation::Panel { aggregate, .. }) => aggregate
            .emits(&step.results)
            .into_iter()
            .map(str::to_string)
            .collect(),
        StepBody::Invocation(Invocation::Single { .. }) | StepBody::Dialect { .. } => {
            step.results.iter().cloned().collect()
        }
    }
}

/// The words the engine could still report after step `index`: every later
/// step it can reach, up to and including the first step every word of
/// which ends the sequence. A step is reachable while the steps between it
/// and `index` each emit at least one word that does not end them; the
/// impassable step itself runs and ends, so its words count and nothing
/// after it does.
fn reachable_after(
    emittables: &[BTreeSet<String>],
    passable: &[bool],
    index: usize,
    last: usize,
) -> BTreeSet<String> {
    let mut later = BTreeSet::new();
    for step in (index + 1)..=last {
        later.extend(emittables[step].iter().cloned());
        if step == last || !passable[step] {
            break;
        }
    }
    later
}

/// The words `words` holds that end a sequence at a non-final step: the
/// seat's words no reachable later step can emit, and every hard word the
/// step can report even when a later step can emit it too.
fn endings_of(
    words: &BTreeSet<String>,
    later: &BTreeSet<String>,
    seat_results: &[String],
    hard: &BTreeSet<String>,
) -> Vec<String> {
    let mut ends: BTreeSet<String> = words
        .iter()
        .filter(|word| seat_results.contains(*word) && !later.contains(*word))
        .cloned()
        .collect();
    ends.extend(words.iter().filter(|word| hard.contains(*word)).cloned());
    ends.into_iter().collect()
}

/// Whether entering `phase` stops the run: it is terminal AND it is the
/// stopped terminal. This is the engine's own test (`request_or_finish`),
/// named once so the compiler cannot call a hard arm to a phase merely
/// NAMED `stop` a stop. Both callers read it here.
pub(crate) fn stops_run(machine: &Machine, phase: &str) -> bool {
    machine.terminal.iter().any(|terminal| terminal == phase) && phase == "stop"
}

/// Whether this table arm is a hard stop: hard severity AND a destination
/// the engine stops at, because `Machine::evaluate` follows `next` and the
/// engine tells a stopped run from a completed one by the terminal phase,
/// not by severity. A hard arm that advances to `done` ends nothing.
fn is_hard_stop(machine: &Machine, rule: &Rule) -> bool {
    rule.severity == "hard"
        && rule
            .next
            .as_deref()
            .is_some_and(|next| stops_run(machine, next))
}

/// The phase's hard vocabulary: every word whose every arm in the composed
/// table is hard and stops the run, as `stops_run` reads its destination
/// (decision 0050, ruling 7).
pub(super) fn hard_results(machine: &Machine, phase: &str) -> BTreeSet<String> {
    let mut words: std::collections::BTreeMap<&str, bool> = std::collections::BTreeMap::new();
    for rule in machine.rules.iter().filter(|rule| rule.from == phase) {
        words
            .entry(rule.result.as_str())
            .and_modify(|hard| *hard &= is_hard_stop(machine, rule))
            .or_insert_with(|| is_hard_stop(machine, rule));
    }
    words
        .into_iter()
        .filter(|(_, hard)| *hard)
        .map(|(word, _)| word.to_string())
        .collect()
}

/// Refuse a table arm for `phase` whose word no step the sequence can reach
/// can emit, naming the rule and the word (decision 0050, ruling 7). A
/// middle step's word reaches the table only through a compiled ending: its
/// plain checkpoint is context for the later steps, never the effect's
/// result. The walk stops at a step every emittable result of which ends
/// the sequence: no later step runs, so none of their words admits an arm.
fn refuse_unreachable(
    machine: &Machine,
    bundle: &str,
    phase: &str,
    steps: &[SequenceStep],
) -> Result<(), CompileError> {
    let last = steps.len().saturating_sub(1);
    let mut reachable: BTreeSet<String> = BTreeSet::new();
    for (index, step) in steps.iter().enumerate() {
        let words = emittable(step);
        if index == last {
            reachable.extend(words);
            continue;
        }
        reachable.extend(step.ends_on.iter().cloned());
        if words.iter().all(|word| step.ends_on.contains(word)) {
            break;
        }
    }
    for rule in machine.rules.iter().filter(|rule| rule.from == phase) {
        if !reachable.contains(rule.result.as_str()) {
            return Err(CompileError::Invalid(format!(
                "bundle '{bundle}' sequence for phase '{phase}' cannot emit table arm '{}' \
                 result '{}': no step of the sequence can report it",
                rule.id, rule.result
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
