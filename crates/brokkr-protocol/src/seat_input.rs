//! A seat's requested input, and what a driver reads of one site's (#346).
//!
//! [`SeatInput`] is the one document an effect's `input_digest` covers:
//! the engine composes it from the journal, the pinned bundle and the
//! feature, and recovery rebuilds it to the same bytes or parks. It is
//! written once, through this type, so its canonical JSON is the serde
//! form of these fields: an absent fact is skipped where it always was
//! absent, and the two facts the engine always writes (`boundary` and
//! `hands`) stay present as `null` where the site's hands are unknown.
//!
//! [`SiteInput`] is the part of a site's input the driver's run loop reads
//! before it launches: where the seat works, where its result goes and
//! where its prompt is staged. The rest of the input (the prompt's own
//! fields, the bindings and the engine's spawn-time marks) is read by the
//! module that owns each.

use std::collections::BTreeMap;

use brokkr_core::decision::{Decision, PhaseResult};
use brokkr_core::entry::RunEntry;
use brokkr_core::gate_read::GateReadInput;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The input an effect is requested with.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SeatInput {
    pub feature: String,
    pub phase: String,
    pub seat: String,
    pub workdir: String,
    /// The shape the seat's selected body runs in.
    #[serde(flatten)]
    pub body: SeatBody,
    pub allowed_results: Vec<String>,
    pub context: SeatContext,
    /// The boundary standing at the seat's site, or `null` where its hands
    /// are unknown.
    pub boundary: Option<String>,
    /// Whether Brokkr boxes the site's hands, or `null` where they are
    /// unknown.
    pub hands: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scratch_dir: Option<String>,
    /// The sealed secret bindings (decision 0012): present only where the
    /// seat binds a name or runs a Codex driver.
    #[serde(flatten)]
    pub secrets: Option<SecretBinding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub house_rules: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spec_dialect: Option<String>,
    /// Read scope for a gate that opts in (decision 0109).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate_read: Option<GateReadInput>,
}

/// The two journal-safe facts of a seat's sealed secret bindings: the
/// declared names and the store's path, never a value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SecretBinding {
    pub secrets: Vec<String>,
    pub secrets_file: String,
}

/// A seat's body in its input: one site, or a sequence of steps whose
/// order is load-bearing (an array keeps it; an object would sort it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum SeatBody {
    Site(SiteBody),
    Sequence { steps: Vec<StepInput> },
}

/// One invocation's paths: a single driver's, or a panel's members' each
/// under its name, joined by the aggregate's input word.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum SiteBody {
    Single {
        role_path: String,
        result_path: String,
    },
    Panel {
        aggregate: String,
        members: BTreeMap<String, MemberPaths>,
    },
}

/// A panel member's charter and result file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MemberPaths {
    pub role_path: String,
    pub result_path: String,
}

/// One sequence step's entry: its name, its own vocabulary and its body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StepInput {
    pub name: String,
    pub allowed_results: Vec<String>,
    #[serde(flatten)]
    pub body: StepBody,
}

/// A step's body: an invocation, or a dialect step, which runs no
/// charter and so names an empty `role_path`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum StepBody {
    Site(SiteBody),
    Dialect {
        role_path: String,
        result_path: String,
        dialect: StepDialect,
    },
}

/// What a dialect step executes: its argv and the state it carries, `null`
/// where it declares none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct StepDialect {
    pub argv: Vec<String>,
    pub state: Option<Vec<String>>,
}

/// The context a seat reads: its run, how it arrived (withheld from
/// triage, decision 0041 ruling 6) and the results before it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SeatContext {
    pub run_id: String,
    #[serde(flatten)]
    pub arrival: Option<Arrival>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub results: BTreeMap<String, PhaseResult>,
}

/// How a seat other than triage arrived: the decision that brought it,
/// `null` on the first, the run's entry, and on a return the result that
/// sent it back (decision 0022).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Arrival {
    pub last_decision: Option<Decision>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub entry: Option<RunEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub returned_from: Option<ReturnedFrom>,
}

/// The phase a return came from and the result it reported.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ReturnedFrom {
    pub phase: Option<String>,
    pub result: Option<Value>,
}

/// What a driver reads of one site's input before it launches. Each is a
/// path the engine spelled as text; a field of another type refuses the
/// start, and an absent or `null` one is `None`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct SiteInput {
    #[serde(default)]
    pub workdir: Option<String>,
    #[serde(default)]
    pub result_path: Option<String>,
    #[serde(default)]
    pub scratch_dir: Option<String>,
}

#[cfg(test)]
mod tests;
