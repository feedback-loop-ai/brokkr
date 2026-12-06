//! Residual findings as the journal carries them, and the word of the
//! operator annotation that closes one (decision 0047). The engine admits
//! a supersede by this derivation and the view renders it, so a readout
//! change can never move which supersedes the engine accepts (#351).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::chain::StageIndex;
use crate::envelope::{EventEnvelope, EventType};
use crate::findings::ResidualInput;
use crate::policy::Severity;

/// The command word of the operator annotation that closes a residual
/// finding (decision 0047 ruling 1). Deliberately NOT an
/// [`OperatorCommand`](crate::fold::OperatorCommand): those are what a
/// PARKED run admits, and a supersede is only ever written on a terminal
/// one.
pub const SUPERSEDE: &str = "supersede";

/// The phases whose rulings carry residual findings.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ResidualPhase {
    Verify,
    Review,
}

impl ResidualPhase {
    /// The phase a ruling's `from` names, or `None` for a phase that
    /// carries no residuals.
    pub fn named(from: &str) -> Option<ResidualPhase> {
        match from {
            "verify" => Some(ResidualPhase::Verify),
            "review" => Some(ResidualPhase::Review),
            _ => None,
        }
    }

    /// The phase name the table and every surface write for it.
    pub fn as_str(self) -> &'static str {
        match self {
            ResidualPhase::Verify => "verify",
            ResidualPhase::Review => "review",
        }
    }
}

/// What a residual claim states, one variant per evaluator input that
/// can carry one: the severity above `none`, or one of the two flags
/// set true.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Claim {
    MaxSeverity(Severity),
    SecurityResidual,
    HighRiskUncovered,
}

impl Claim {
    /// The claim the evaluator input `key` carries with `value`. A
    /// severity of `none`, a false flag, an unranked severity name and
    /// any key outside the vocabulary all carry no finding.
    fn of(key: &str, value: &Value) -> Option<Claim> {
        const SEVERITY: &str = ResidualInput::MaxResidualSeverity.name();
        const SECURITY: &str = ResidualInput::HasSecurityResidual.name();
        match key {
            SEVERITY => value
                .as_str()
                .and_then(Severity::named)
                .filter(|severity| *severity != Severity::None)
                .map(Claim::MaxSeverity),
            SECURITY => (value.as_bool() == Some(true)).then_some(Claim::SecurityResidual),
            "high_risk_uncovered" => {
                (value.as_bool() == Some(true)).then_some(Claim::HighRiskUncovered)
            }
            _ => None,
        }
    }

    /// The input that carries it, by its exact name in the evaluator's
    /// closed vocabulary.
    pub fn input(self) -> &'static str {
        match self {
            Claim::MaxSeverity(_) => ResidualInput::MaxResidualSeverity.name(),
            Claim::SecurityResidual => ResidualInput::HasSecurityResidual.name(),
            Claim::HighRiskUncovered => "high_risk_uncovered",
        }
    }

    /// Its value as the journal wrote it: the severity's name, or `true`
    /// for a flag.
    pub fn value(self) -> &'static str {
        match self {
            Claim::MaxSeverity(severity) => severity.name(),
            Claim::SecurityResidual | Claim::HighRiskUncovered => "true",
        }
    }

    /// The claim whose [`Claim::input`] and [`Claim::value`] are `input`
    /// and `value`, read back from those words: `None` for a pair no
    /// claim states, a severity of `none` among them.
    pub(crate) fn named(input: &str, value: &str) -> Option<Claim> {
        let claim = match Severity::named(value) {
            Some(severity) => Claim::MaxSeverity(severity),
            None if input == Claim::SecurityResidual.input() => Claim::SecurityResidual,
            None => Claim::HighRiskUncovered,
        };
        let stated = claim.severity() != Some(Severity::None);
        (stated && claim.input() == input && claim.value() == value).then_some(claim)
    }
}

/// One residual claim a ruling carries.
pub struct Residual<'a> {
    /// The `transition/decided` it was read from. Its sequence number is
    /// the citation a reader can go and check.
    pub ruling: &'a EventEnvelope,
    /// The phase that ruled.
    pub phase: ResidualPhase,
    pub claim: Claim,
}

impl Residual<'_> {
    /// The rule its ruling names, where the ruling names one as text: the
    /// one reading of a finding's rule id, which the writer's summary and
    /// every readout of a run's findings make (decision 0071 ruling 5).
    pub(crate) fn rule_id(&self) -> Option<&str> {
        self.ruling.payload.get("rule_id").and_then(Value::as_str)
    }
}

/// Every residual claim in a run's journal, in journal order and then in
/// input-name order: the STRUCTURED rule inputs of every
/// `transition/decided` ruled from `verify` or `review`. Reviewer prose
/// lives in free-text notes and is never re-read here as a typed finding
/// — deriving structure from prose is repair (decision 0001).
pub fn residuals(events: &[EventEnvelope]) -> Vec<Residual<'_>> {
    residuals_of(events.iter())
}

/// [`residuals`] over any sequence of events, so a scan that skips a
/// repaired run's late tail reads the same rule (decision 0108 ruling 4).
pub fn residuals_of<'a>(events: impl IntoIterator<Item = &'a EventEnvelope>) -> Vec<Residual<'a>> {
    let mut stages = StageIndex::default();
    let mut out = Vec::new();
    for event in events {
        if event.event_type == EventType::RunStarted {
            stages = StageIndex::of_started(&event.payload);
            continue;
        }
        collect_residual(event, &stages, &mut out);
    }
    out
}

/// [`residuals_of`] using a pre-derived [`StageIndex`], for incremental account
/// updates over suffixes that do not repeat `run/started`.
pub(crate) fn residuals_with<'a>(
    events: impl IntoIterator<Item = &'a EventEnvelope>,
    stages: &StageIndex,
) -> Vec<Residual<'a>> {
    let mut out = Vec::new();
    for event in events {
        collect_residual(event, stages, &mut out);
    }
    out
}

fn collect_residual<'a>(
    event: &'a EventEnvelope,
    stages: &StageIndex,
    out: &mut Vec<Residual<'a>>,
) {
    if event.event_type != EventType::TransitionDecided {
        return;
    }
    let payload = &event.payload;
    let Some(phase) = payload
        .get("from")
        .and_then(Value::as_str)
        .map(|from| stages.local_phase(from))
        .and_then(ResidualPhase::named)
    else {
        return;
    };
    let Some(inputs) = payload.get("inputs").and_then(Value::as_object) else {
        return;
    };
    for (input, raw) in inputs {
        if let Some(claim) = Claim::of(input, raw) {
            out.push(Residual {
                ruling: event,
                phase,
                claim,
            });
        }
    }
}

/// Where a supersede says a finding is closed: the fact a run's journal
/// carries at `seq`, in `realm` when the annotation named one (decision
/// 0047 ruling 1).
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Citation {
    pub realm: Option<String>,
    pub run_id: String,
    pub seq: u64,
}

/// The operator's word that a residual finding is closed elsewhere, as
/// the journal carries it: the annotation's own seq, what it cites, and
/// who wrote it, when and why, `None` where the annotation says nothing.
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq, Debug)]
#[serde(deny_unknown_fields)]
pub struct Mark {
    pub seq: u64,
    pub by: Citation,
    pub reason: Option<String>,
    pub operator: Option<String>,
    pub recorded_at: String,
}

pub(crate) fn text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// One supersede annotation, read from an `operator/commanded` event:
/// the mark itself and the finding seqs it closes. Any other event, and
/// any annotation whose citation is not there to read, yields nothing — a
/// half-read citation is repair (decision 0001).
pub(crate) fn closing_of(event: &EventEnvelope) -> Option<(Mark, Vec<u64>)> {
    let payload = &event.payload;
    if event.event_type != EventType::OperatorCommanded
        || text(payload, "command") != Some(SUPERSEDE)
    {
        return None;
    }
    let by = payload.pointer("/args/by")?;
    let findings = payload
        .pointer("/args/findings")
        .and_then(Value::as_array)?;
    let mark = Mark {
        seq: event.seq,
        by: Citation {
            realm: text(by, "realm").map(str::to_string),
            run_id: text(by, "run_id")?.to_string(),
            seq: by.get("seq").and_then(Value::as_u64)?,
        },
        reason: payload
            .pointer("/args/reason")
            .and_then(Value::as_str)
            .map(str::to_string),
        operator: text(payload, "operator").map(str::to_string),
        recorded_at: event.recorded_at.clone(),
    };
    Some((mark, findings.iter().filter_map(Value::as_u64).collect()))
}

/// Note what `event` closes in `marks`, by the seq of each ruling it
/// closes; a later annotation of the same finding replaces the earlier.
pub(crate) fn note_closing(marks: &mut BTreeMap<u64, Mark>, event: &EventEnvelope) {
    if let Some((mark, findings)) = closing_of(event) {
        for finding in findings {
            marks.insert(finding, mark.clone());
        }
    }
}

/// Every supersede a run's journal carries, by the seq of the ruling
/// each closes. A finding named by more than one annotation carries the
/// LAST in journal order (decision 0047 ruling 3).
pub fn closings(events: &[EventEnvelope]) -> BTreeMap<u64, Mark> {
    closings_of(events.iter())
}

/// [`closings`] over any sequence of events, so a scan that skips a
/// repaired run's late tail reads the same rule (decision 0108 ruling 4).
pub fn closings_of<'a>(events: impl IntoIterator<Item = &'a EventEnvelope>) -> BTreeMap<u64, Mark> {
    let mut marks = BTreeMap::new();
    for event in events {
        note_closing(&mut marks, event);
    }
    marks
}

/// The highest severity an open finding names, each finding given as the
/// severity it states and whether a supersede closed it: a closed finding
/// is open no longer, a flag states no severity, and `none` is no
/// residual. The one reading of a run's residual cell, which the writer's
/// summary row and the fleet's verdict both make (decision 0089 ruling 2).
pub fn open_severity(
    findings: impl IntoIterator<Item = (Option<Severity>, bool)>,
) -> Option<Severity> {
    findings
        .into_iter()
        .filter(|(_, closed)| !closed)
        .filter_map(|(severity, _)| severity)
        .filter(|severity| *severity > Severity::None)
        .max()
}

impl Claim {
    /// The severity the claim states: a flag states none.
    pub(crate) fn severity(self) -> Option<Severity> {
        match self {
            Claim::MaxSeverity(severity) => Some(severity),
            Claim::SecurityResidual | Claim::HighRiskUncovered => None,
        }
    }
}

#[cfg(test)]
mod tests;
