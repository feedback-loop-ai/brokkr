//! A seat-record checkpoint, typed once (#346): every field the published
//! seat-record contracts let a checkpoint carry, from `seat-record/v1` to
//! `seat-record/v10`, `effort` and `reasoning_output_tokens` among them.
//!
//! A reader that forwards a checkpoint past the journal destructures this
//! type whole, so a field added here is a compile error at every such
//! reader until it says what the field does there: forwarded, digested or
//! withheld by name. No reader can drop a new field without saying so.
//!
//! The append fence holds a checkpoint to its contract's closed shape
//! (`brokkr-store`'s seat-record validation); this type reads the rows the
//! fence admitted and the rows a journal holds from before it, whose extra
//! keys are not read here and so never leave through a reader of it. A
//! closed vocabulary is an enum: a word outside it refuses the whole
//! record, so a reader withholds it rather than guessing.

use std::collections::BTreeMap;

use brokkr_core::realms::{recorded_boundary, Boundary};
use brokkr_core::seat::Transcript;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// One checkpoint row's `data`, as `effect/checkpointed` journals it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Checkpoint {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub member: Option<String>,
    /// The served model the harness reported, or decision 0031's sentinel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary: Option<StampedBoundary>,
    /// The effort the harness echoed back, or decision 0031's sentinel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub num_turns: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_5m_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_1h_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_cost_usd: Option<f64>,
    /// What one turn was billed in the harness's own credits, after its
    /// discounts (`seat-record/v10`); `original_credits` is before them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_credits: Option<f64>,
    /// The credits of every request the invocation was billed for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_credits: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub billed_requests: Option<u64>,
    /// The share of the model's context window in use, above 0 to 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_usage_ratio: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_usage: Option<BTreeMap<String, ModelUsage>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript: Option<Transcript>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_session: Option<RootSession>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_ref: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capability: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialect: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call_state: Option<CallState>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<Capture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch: Option<Launch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_refusal: Option<ResumeRefusal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<Sandbox>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<Outcome>,
    /// Read whenever the key is present, `null` included: a driver that
    /// held no session still names the field.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub session_ref: Option<SessionRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inner_checkpoints: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub authored: Option<Authored>,
    /// A step's own result object, whatever its seat's vocabulary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Map<String, Value>>,
}

/// A present field, whatever it holds: `null` is a value here, never an
/// absence (the same rule `wire`'s `refusal` reader keeps).
fn present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

/// The boundary the engine stamped at the checkpoint's site: a boundary's
/// word, or decision 0031's sentinel for a site without hands (`None`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StampedBoundary(#[serde(with = "recorded_boundary")] pub Option<Boundary>);

/// The session handle a driver named, or `null` where it held none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionRef(pub Option<String>);

/// One model's share of a session's accounting (`seat-record/v9`; its
/// `credits` are v10's).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelUsage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<f64>,
    /// A subset of `output_tokens`, as `cache_read_tokens` is of
    /// `input_tokens`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<u64>,
}

/// The provider-confirmed root session a launch stands on (`seat-record/v5`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RootSession {
    pub kind: String,
    pub id: String,
    pub harness_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wrapper_digest: Option<String>,
    pub persistent: bool,
}

/// A call's state (`seat-record/v6`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CallState {
    Observed,
    Succeeded,
    Failed,
    Refused,
    Interrupted,
}

/// Which capture wrote the row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Capture {
    Lanetally,
}

/// How the attempt's session opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Launch {
    Cold,
    Resumed,
}

/// Why an offered session could not be taken (`seat-record/v4`, grown by v5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResumeRefusal {
    InvalidSessionId,
    SandboxUnavailable,
    UnsupportedSandbox,
    IncompatibleArgv,
    HarnessRefused,
    UnsupportedResume,
    UnverifiedHarness,
    RestrictionsUnavailable,
    InstanceChanged,
    NonpersistentSession,
}

/// The sandbox class a Codex launch ran under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Sandbox {
    ReadOnly,
    WorkspaceWrite,
    DangerFullAccess,
}

/// How the attempt ended, on its finishing row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Outcome {
    Succeeded,
    Failed,
    Indeterminate,
}

/// The engine's mark on a row it wrote itself (`seat-record/v7`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Authored {
    Engine,
}

#[cfg(test)]
mod tests;
