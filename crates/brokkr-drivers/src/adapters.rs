//! Built-in driver adapters:
//! `brokkr driver <claude|lanetally|codex|dsh|qoder|agy|exec>`.
//!
//! The Rust port of the retired Python adapters (decision 0009) — same
//! protocol behavior, same prompt composition, same result-file
//! contract, byte-for-byte compatible with the existing charters. The
//! seat writes its typed result to the file named in the input; a
//! missing file ends it with no result (`lost`), and an unparseable one
//! is forwarded so
//! the ENGINE parks with raw evidence (decision 0001). Adapters never
//! repair anything.
//!
//! Env overrides for conformance shims are `overrides::Override`'s, read
//! once per seat by `run_seat`. One that cannot be read refuses the seat.

use std::io::{BufRead, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{json, Map, Value};

mod launch;
use crate::adapter_data::plain_dsh_session_id;
use launch::*;
pub(crate) use launch::{
    delivered_result, originating_harness_version, Confirmation, LaunchHold, LaunchPlan,
    LaunchTerminal, RootSession,
};
mod dsh_fold;
use dsh_fold::*;
mod launch_controls;
use launch_controls::*;
pub(crate) use launch_controls::{
    attached, codex_effort_config, composed_launch, composed_launch_with_controls,
    composed_launch_with_overlay, placed, split_codex_sandbox, split_effort,
};
mod dsh_store;
use dsh_store::*;
mod dsh_plan;
use dsh_plan::*;
pub(crate) use dsh_plan::{dsh_launch_for_driver, DshArgv, DshLaunch};
mod dsh_execution;
use dsh_execution::*;
mod dsh_files;
pub(crate) use dsh_files::DshSeatOverlay;
use dsh_files::*;
mod seat;
use seat::*;
pub(crate) mod agy;
pub mod capability_calls;
pub(crate) mod claude_fold;
pub(crate) mod codex;
pub(crate) mod codex_fold;
mod codex_thread_echo;
pub(crate) use codex_thread_echo::CodexThreadEcho;
mod composite;
mod discovery;
mod dsh_effort;
mod dsh_hands;
pub(crate) mod dsh_pin;
mod hands_prompt;
pub(crate) use dsh_pin::{parse_dsh_model, DshModel};
pub(crate) mod dsh_launch;
pub(crate) use dsh_launch::dsh_child_env;
use dsh_launch::spawn_dsh;
mod dsh_native;
#[cfg(test)]
use dsh_native::resolve_dsh_root;
use dsh_native::DshStoreError;
mod dsh_watch;
#[cfg(test)]
use dsh_watch::DshDisposition;
use dsh_watch::{dsh_baseline_header, DshObservation, DshRootWatch, DshStreamLine};
mod dsh_overlay;
pub(crate) mod dsh_stderr;
pub(crate) mod escapes;
mod final_check;
mod gate_read;
pub(crate) mod lost;
pub(crate) mod mcp;
pub use mcp::host_config_root;
mod dispatch;
pub(crate) mod probe;
mod prompt_stage;
use dispatch::{run_seat, Pinned};
#[cfg(test)]
use prompt_stage::stage_prompt_outside;
#[cfg(test)]
pub(crate) use prompt_stage::{
    stage_prompt_in, stage_prompt_outside_in, stage_prompt_outside_with,
};
pub(crate) mod opencode;
pub(crate) mod qoder;
#[cfg(all(test, target_os = "linux"))]
mod reaper_tests;
pub(crate) mod refusal;
pub(crate) mod vibe;
use refusal::masked_refusal;
mod qualify;
pub(crate) use qualify::qualify;
mod result_artifact;
mod result_record;
pub(crate) use result_record::{insert_positive, insert_subset_positive, subset_admitted};
pub(crate) mod resume_gate;
pub use resume_gate::resume_enabled;
pub(crate) use resume_gate::{resume_assessment, resume_gate, ResumeGate};
#[cfg(test)]
mod agents_md_tests;
#[cfg(test)]
mod round430_tests;
mod route_credential;
mod route_overlay;
#[cfg(test)]
use dsh_overlay::tests::{
    dsh_seat_overlay_in, dsh_seat_overlay_with, dsh_staging_calls, reset_dsh_staging_calls,
};
pub(crate) mod row;
mod serving;
pub(crate) mod spawn;
pub(crate) mod start;
pub(crate) mod stderr;
pub(crate) mod step;
pub(crate) mod stream_turn;
#[cfg(test)]
use step::begins_work;
use step::LiveCheckpoints;
pub(crate) use step::{Emitted, Step};
// Design D6 (b) seals the producer: the seams, the structured
// observation, its error and the one entry point. Every parser, hasher,
// serializer and injected helper stays private to `composite`, so no
// caller can supply an already-computed component or composite value.
pub use composite::{
    dsh_composite, dsh_composite_prepared, CompositeError, DshComposite, DshInvocation, DshNode,
    DshPrepared, DshSeams, DshSelection, DshUnprepared, DshUnselected,
};
pub use final_check::{check_final, Checked};

// The pure data the lower layers and the engine read lives below the
// drivers (decision 0132 ruling 8); the public names a driver's consumer
// reads stay here, and the rest have their one path in `adapter_data`.
#[cfg(test)]
use crate::adapter_data::CLAUDE_SELECTORS_BARE;
pub use crate::adapter_data::{
    split_route, AdapterKind, HandsNotice, StrictCause, ACCESS, AGY_REJOIN_STANDINGS,
};
use crate::adapter_data::{tool_identifier, ServingShape, UnmeasuredResume};
pub use crate::drivers::claude::{claude_command, lanetally_command};
#[cfg(test)]
use crate::drivers::claude::{
    claude_launch, claude_restriction_conflict, claude_selector_conflict,
    CLAUDE_SELECTORS_WITH_VALUE, CLAUDE_SHAPE, CLAUDE_WORK_SITE_SHAPE, LANETALLY_SHAPE,
};
use crate::drivers::claude::{claude_serving, plain_claude_session};
pub use crate::drivers::codex::codex_command;
use crate::drivers::codex::plain_thread_id;
#[cfg(test)]
use crate::drivers::codex::{codex_cold, codex_rejoin};
#[cfg(test)]
use crate::drivers::codex::{
    codex_launch, codex_launch_and_cold, codex_resume_blocker, codex_selector_conflict,
    run_codex_on_hold, CODEX_RESUME_BARE_FLAGS, CODEX_RESUME_VALUE_FLAGS, CODEX_SHAPE,
};
pub use crate::drivers::dsh::dsh_cold_command;
#[cfg(test)]
use crate::drivers::dsh::DSH_SHAPE;
use crate::drivers::dsh::{dsh_argv, dsh_command};
#[cfg(test)]
use crate::drivers::dsh::{
    dsh_argv_prompt, dsh_control_conflict, dsh_launch_command, dsh_stdin_prompt,
};
#[cfg(test)]
use crate::drivers::exec::resolve_exec_part;
use crate::drivers::secret_mask::AttemptSecrets;
use crate::drivers::{Driver, DriverRun, LaunchContext, PromptStageError, SeatArgv};
// The served-home decision's public names, which doctor reads beside the
// driver that serves them.
pub use crate::served_home::{dsh_served, holds_dotenv, DshRefusal, DshServed};
// The route-credential delivery rule is pure data the engine and doctor
// read (decision 0132 ruling 8, #1461); its public path here holds.
pub use crate::adapter_data::{
    route_credential_delivery, NotDeliveredReason, RouteCredentialDelivery, ROUTE_CREDENTIAL,
};

use crate::dsh_sandbox;
use crate::hands::{GitFacts, GitPinError};
use crate::overrides::{Override, OverrideError};
use crate::secret;
use crate::transcript::{dsh_transcript_root_under, Kind as TranscriptKind, Locator, Transcript};
use crate::{Body, Message, PreSessionRefusal, Probe, ResultStatus};
use capability_calls::{onto_row, read_dsh, shown_tool};
#[cfg(test)]
use claude_fold::fold_stream_event;
#[cfg(test)]
use claude_fold::ClaudeFold;
#[cfg(test)]
use codex_fold::fold_codex_row;
use dsh_stderr::redact_dsh_reasoning;
pub(crate) use mcp::served;
#[cfg(test)]
use probe::seat_row;
use probe::ProbeAnswer;
#[cfg(test)]
use refusal::claude_refusal;
#[cfg(test)]
use refusal::dsh_refusal;
use refusal::{bounded_wire_line, REFUSAL_TOKEN_LIMIT};
#[cfg(test)]
use refusal::{codex_refusal, refusal_reason};
pub(crate) use row::CapturedId;
use row::{FoldInput, Ident, Row};
pub(crate) use serving::serving_command;
use spawn::{spawn_fed, spawn_harness, Spawned};
#[cfg(test)]
use start::run_seat_unread;
#[cfg(test)]
use start::serve_io;
use start::{start_prompt, Confine, SeatStart};
use stderr::CapturedStderr;

const ADAPTER_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const MODEL_NOT_REPORTED: &str = "not reported";
pub const MODEL_NOT_APPLICABLE: &str = "not applicable";

/// Decision 0035 ruling 3 reuses decision 0031's two sentinels for the
/// configured effort rather than inventing a second pair, and the
/// distinction between them is the one dsh makes visible: a control that
/// exists but goes unreported (`not reported`) is not a control that
/// does not exist (`not applicable`).
pub const EFFORT_NOT_REPORTED: &str = MODEL_NOT_REPORTED;
pub const EFFORT_NOT_APPLICABLE: &str = MODEL_NOT_APPLICABLE;

/// What an adapter of `kind` honours of the protocol's OPTIONAL vocabulary.
///
/// `resume` is **offer receipt** only (decision 0056 ruling 4): the adapter
/// knows what a handle is, correlates it, and decides whether to resume or
/// decline based on its measured execution shape. Resuming model adapters
/// declare receipt (#226).
/// Only Exec declares no `resume` receipt.
fn supports(kind: AdapterKind) -> Vec<String> {
    if Driver::of(kind).supports_resume() {
        vec!["resume".into()]
    } else {
        Vec::new()
    }
}

fn driver_name(kind: AdapterKind) -> String {
    Driver::of(kind).driver_name()
}

/// The workspace tool the generic boxed paragraph names when no provider
/// declaration applies — the tool `brokkr hands serve` has always served.
pub const DEFAULT_WORKSPACE_TOOL: &str = "mcp__brokkr__workspace";

/// Whether the seat's result reaches the engine through its harness's
/// capture of the final message rather than a file the seat writes
/// (decision 0046 ruling 4; design D23).
fn last_message_door(input: &Value) -> bool {
    input.get("result_delivery").and_then(Value::as_str) == Some("last-message")
}

/// Why a seat refused to start before any provider was invoked (#372).
/// The charter is the office — its result vocabulary, its read-only
/// rules, its floor rules — and the correlation is how the engine
/// attributes the attempt, so neither is ever defaulted to empty.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StartRefusal {
    /// The start message named no `effect_id` or `attempt_id`.
    #[error("seat refused to start: the start names no {0}")]
    MissingCorrelation(&'static str),
    /// The charter at `path` could not be read.
    #[error("seat refused to start: charter '{path}' is unreadable: {error}")]
    UnreadableCharter { path: String, error: String },
    /// The driver's override cannot be read: its value is not UTF-8, or
    /// only its retired spelling is set.
    #[error("seat refused to start: {0}")]
    Override(OverrideError),
    /// The seat input's `gate_read` payload failed typed parsing.
    #[error("seat refused to start: invalid gate_read input: {0}")]
    InvalidGateRead(String),
    /// The start, or its input, is not the shape the driver protocol names.
    #[error("seat refused to start: its {0} is not the shape the driver protocol names")]
    Malformed(&'static str),
}

/// The seat's charter text. A model kind must be able to read it. An exec
/// site is the script it names and has no model to instruct, so its
/// charter is optional: it compiles to an empty `role_path`, and a boxed
/// gate's driver runs inside the namespace, where the bundle that holds a
/// declared charter is not mounted.
fn read_charter(input: &Value, kind: AdapterKind) -> Result<String, StartRefusal> {
    let path = input.get("role_path").and_then(Value::as_str).unwrap_or("");
    match std::fs::read_to_string(path) {
        Ok(charter) => Ok(charter),
        Err(_) if kind == AdapterKind::Exec => Ok(String::new()),
        Err(error) => Err(StartRefusal::UnreadableCharter {
            path: path.to_string(),
            error: error.to_string(),
        }),
    }
}

/// Render the operated repository's `AGENTS.md` section verbatim for every
/// model harness, and suppress it for `AdapterKind::Exec` so untrusted
/// repository content can never inject structured fences into `{prompt_file}`
/// read by host exec scripts (decision 0186 ruling 3).
fn agents_md_section(input: &Value, kind: AdapterKind) -> String {
    match kind {
        AdapterKind::Exec => return String::new(),
        AdapterKind::Claude
        | AdapterKind::Lanetally
        | AdapterKind::Codex
        | AdapterKind::Dsh
        | AdapterKind::Qoder
        | AdapterKind::Opencode
        | AdapterKind::Agy
        | AdapterKind::Pi
        | AdapterKind::Grok
        | AdapterKind::Muse
        | AdapterKind::Vibe => {}
    }
    input
        .get(crate::adapter_data::AGENTS_MD_TEXT)
        .and_then(Value::as_str)
        .map(|text| format!("\n\n## Repository rules (AGENTS.md)\n\n{text}"))
        .unwrap_or_default()
}

/// Render the model-facing prompt from the three independently owned texts in
/// one engine input: charter, optional realm house, and site result contract.
/// A model seat's charter that cannot be read refuses the render (#372).
///
/// `kind` is the driver about to read it (decision 0046; design DD21;
/// decision 0186): the hands paragraph, capability contract, and operated
/// repository `AGENTS.md` section are prose for a model, so they are rendered
/// for model harnesses and never for `exec`, whose host script reads
/// `{prompt_file}` as structured input (for example parsing JSON fences)
/// rather than model instructions. The rest of the prompt is the same for
/// every kind, which is what lets the shipped verify and ship scripts keep
/// reading the result path off it by line.
pub fn render_prompt(input: &Value, kind: AdapterKind) -> Result<String, StartRefusal> {
    let get = |key: &str| input.get(key).and_then(Value::as_str).unwrap_or("");
    // Second council H6: the charter is the text the dispatch door read
    // when it compared the pin, carried here. The path is retained for
    // identity and diagnostics and is NOT reopened — an engine launch
    // that names a role and carries no text is refused before it is
    // served, in `composed_launch`. A driver run by hand over a
    // hand-written input has no such door, and reads the path it was
    // given, refusing a model seat's charter it cannot read (#372).
    //
    // Rebuild unit 18 (design D7): an ENGINE launch — the managed-launch
    // contract, whose input the engine always gives `native_controls` —
    // never reopens a path it names, whatever else it carries.
    // `run_seat_with` refuses such a launch that names a role without its
    // verified text before invoking anything, so the empty charter below
    // is never sent. One that names no role has no path to reopen, and
    // is read as any other: an exec site's charter is optional, and a
    // model seat without one refuses to start (#372).
    let named = input
        .get("role_path")
        .and_then(Value::as_str)
        .is_some_and(|path| !path.is_empty());
    let role = match input.get(crate::native_controls::ROLE_TEXT) {
        Some(Value::String(text)) => text.clone(),
        _ if named && input.get("native_controls").is_some() => String::new(),
        _ => read_charter(input, kind)?,
    };
    let context = serde_json::to_string_pretty(input.get("context").unwrap_or(&json!({})))
        .unwrap_or_default();
    let allowed = input
        .get("allowed_results")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let house = input
        .get("house_rules")
        .and_then(Value::as_str)
        .map(|text| format!("\n\n## House rules\n\n{}", text.trim()))
        .unwrap_or_default();
    let agents_md = agents_md_section(input, kind);
    let dialect = input
        .get("spec_dialect")
        .and_then(Value::as_str)
        .map(|text| format!("\n\n## Spec dialect\n\n{}", text.trim()))
        .unwrap_or_default();
    // Decision 0043: a boxed seat's harness keeps its own shell outside
    // the box, read-only or worse, and the first astra-judged gate wrote
    // its verdict through that shell twice and met no result contract.
    // The contract therefore names the one tool that can write — and,
    // since decision 0046, the boundary the seat stands under. An exec
    // driver reads no paragraph: its script reads the environment.
    // Decision 0065 ruling 5: beside its hands, a model seat is told by
    // capability name what it holds and what it does not, so it never
    // discovers a missing tool by failing to call it — from the same
    // record the launch was composed from.
    let hands = match kind {
        AdapterKind::Exec => String::new(),
        _ => format!(
            "{}{}",
            hands_prompt::paragraph(input, kind),
            discovery::capabilities_contract(input)
        ),
    };
    // Under a `last-message` door (decision 0046 ruling 4) the contract's
    // own line says how the file comes to exist: the harness writes the
    // seat's final message to it. The path stays on its own line, where
    // every reader of this prompt finds it.
    let (asked, only) = if kind != AdapterKind::Exec && last_message_door(input) {
        (
            "your FINAL message must be exactly a JSON object, which your harness writes to \
             exactly this file",
            "The file is the ONLY channel the engine reads; your harness writes your final \
             message there, so a final message that is not the bare object counts as \
             producing no result.",
        )
    } else {
        (
            "write a JSON object to exactly this file",
            "The file is the ONLY channel the engine reads. Printing the JSON instead of \
             writing the file counts as producing no result.",
        )
    };
    let gate_read = gate_read::section(input)?;
    Ok(format!(
        "{role}{house}{agents_md}{dialect}{gate_read}\n\n---\n## Task\n\nFeature: {feature}\nPhase: {phase} (you are this \
         phase's only seat)\nWorking directory: {workdir}\n\nRun context \
         (journal-derived, read-only):\n```json\n{context}\n```\n\n## Result contract \
         — MANDATORY\n\nWhen your work is finished, {asked}:\n\n    {result_path}\n\nwith the shape:\n\n    {{\"result\": \
         \"<one of: {allowed}>\",\n      \"inputs\": {{ ...optional typed facts for \
         the phase machine... }},\n      \"notes\": \"<short human summary of what \
         you did and why>\"}}

{only} The object carries exactly these top-level \
         keys — result, inputs, notes and, from a gate, findings — and nothing else: a typed fact goes INSIDE \
         inputs, and a record with any other top-level key is refused where it is \
         sealed (decision 0034), which loses the whole attempt. A gate lists each finding it reports in findings as {{\"id\": \"<a stable lowercase id matching ^[a-z0-9][a-z0-9._-]*$, at most 64 bytes, the same on every visit>\", \"file\": \"<repository-relative path>\", \"line\": <positive integer>, \"summary\": \"<one line>\", \"severity\": \"<none, info, low, medium, high or critical>\", \"security\": <true or false>}} and writes no site, covered or follow_ups: the engine writes those (decision 0109). You never decide the next phase — the engine's policy table rules \
         on your typed result.{hands}\n",
        role = role,
        house = house,
        agents_md = agents_md,
        dialect = dialect,
        gate_read = gate_read,
        feature = get("feature"),
        phase = get("phase"),
        workdir = get("workdir"),
        context = context,
        result_path = get("result_path"),
        allowed = allowed,
        hands = hands,
    ))
}

pub(crate) struct Invocation {
    pub(crate) exit_code: i32,
    pub(crate) session_meta: Map<String, Value>,
    /// A dialect check's notes, which exec builds from its validator's
    /// masked bytes (`crate::drivers::exec::dialect_notes`). Empty for every
    /// model harness, which has none.
    pub(crate) notes: String,
    /// A model provider's bounded, masked diagnostic for a failed turn,
    /// appended to the failed result's error so distinct provider outcomes
    /// stay distinguishable. Empty when there is none; dialect notes never
    /// travel here (#1199 keeps validator bytes out of a failed reason).
    pub(crate) failure_diagnostic: String,
    pub(crate) stderr: String,
    pub(crate) state: Option<String>,
    /// A provider refusal the harness recorded BEFORE its first turn
    /// (decision 0053), typed where the text is built (decision 0103
    /// ruling 1(a)). `Some(refusal)` is a candidate refusal to start: no
    /// turn had opened when it was classified, so — IF no work began
    /// afterwards — no work exists for a different model to fail to
    /// inherit, and the attempt is reported with `result: failed` and NO
    /// `accepted` so the engine's structural fail-to-start predicate can
    /// advance the chain.
    ///
    /// The "if" is `run_seat`'s to settle, not the fold's: a harness may
    /// report an error and then go on to work, and a session that worked
    /// is not one that refused to start.
    pub(crate) refusal: Option<PreSessionRefusal>,
    /// Separately typed from the Codex rollout’s terminal record after work.
    pub(crate) refusal_after_start: Option<PreSessionRefusal>,
    /// A probe's first answer, and the only one this invocation admits
    /// (decision 0103 ruling 4(a)). `None` on every ordinary attempt and
    /// on a probe that ended without one, but an agy seat's, which carries
    /// the response its fold accepted, masked, and is not read (#1200 J7).
    pub(crate) answer: Option<Value>,
    /// How this invocation ended against the session it was launched for
    /// (proposed decision 0056 ruling 7, design D7). `run_seat` refuses
    /// to accept a successful seat from an unsettled rejoin even when the
    /// child exited clean and wrote a result file.
    pub(crate) launch: LaunchTerminal,
    /// Single observation of whether `result_path` existed right after the
    /// harness exited, carried out of `agy::invoke` before its transcript copy
    /// so `agy::invoke` and `run_seat_with` never observe `result_path` twice
    /// (#1227 Y5). `None` for every other adapter, which observes `result_path`
    /// once in `run_seat_with` as on main.
    pub(crate) result_exists: Option<bool>,
}

/// Provider-reported model ids are journal data, so admit only the
/// identifier alphabet providers use and clamp them before they cross
/// the driver boundary. In particular, no model output or diagnostic
/// prose can become a model label.
fn model_token(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty()
        || raw.chars().count() > 80
        || !raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '/'))
    {
        return None;
    }
    Some(raw.to_string())
}

/// The built-in harnesses have used each of these envelopes for usage
/// reports. This reads only a string in a named model field; it never
/// scans prose or substitutes the configured pin.
fn model_in_json(event: &Row<'_>) -> Option<String> {
    [
        "/model",
        "/message/model",
        "/usage/model",
        "/data/model",
        "/data/usage/model",
        "/data/message/source/model",
        "/message/source/model",
    ]
    .into_iter()
    .find_map(|pointer| event.text(pointer))
    .as_deref()
    .and_then(model_token)
}

/// A configured effort as the journal records it: one bounded word of
/// the vocabulary a harness names its levels with. Clamped for the same
/// reason a model id is — the value crosses the driver boundary into an
/// append-only journal — and tighter, because an effort is a level and
/// never a path, an id, or a sentence.
///
/// The clamp is exactly `seat-record.v2`'s `effort` pattern, leading
/// character included: a level must START with an alphanumeric. A
/// harness echoing `_high` is refused HERE, where the cost is one turn
/// recording no effort, rather than journaled and refused later at
/// export — which would cost the whole run its export.
pub(crate) fn effort_token(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty()
        || raw.chars().count() > 40
        || !raw.starts_with(|c: char| c.is_ascii_alphanumeric())
        || !raw
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    {
        return None;
    }
    Some(raw.to_string())
}

/// The harness's own echo of the effort it applied (decision 0035
/// ruling 3), as it rides a live STREAM: claude puts a top-level
/// `effort` beside every assistant record, and a codex release that
/// closes with a `result` nests the turn context it ran under.
///
/// It does NOT read the codex thread record — that is a different
/// envelope with its own reader ([`effort_in_thread`]), and the two are
/// kept apart so neither one's pointers can quietly stand in for the
/// other's. A single reader spanning both is how the thread record came
/// to be addressed as though a rollout nested each record under its own
/// name, which no rollout has ever done.
///
/// This reads only a string in a named effort field. It never scans
/// prose, and it never substitutes the configured pin: the pin is what a
/// bundle ASKED for, and the whole point of reading the echo is that it
/// is the value that survived every profile and plugin layer.
fn effort_in_json(event: &Row<'_>) -> Option<String> {
    ["/effort", "/turn_context/effort"]
        .into_iter()
        .find_map(|pointer| event.text(pointer))
        .as_deref()
        .and_then(effort_token)
}

/// The codex thread record's own envelope, which is NOT the stream's:
/// every rollout line is `{"type": <record>, "payload": {…}}`, so the
/// fields a record names sit one level under `payload` and never under
/// a key spelled like the record. `turn_context` carries `model` and
/// `effort` there; the once-per-thread `thread_settings_applied` event
/// carries `model` and `reasoning_effort` under `thread_settings`.
///
/// Read as a pair because they come off one file read, and clamped by
/// the same two token rules everything crossing this boundary is: a
/// rollout is codex's file, not ours. Only the two shapes a rollout
/// actually writes are addressed — a pointer for a shape no codex has
/// ever produced is how the reader this replaces came to be wrong.
/// A rollout line worth PARSING, decided on its raw text before any
/// JSON is built: only the two record types above can name a model or an
/// effort, and each spells its own name in the line that carries it.
///
/// The filter is not an optimisation for its own sake. A rollout holds
/// every message payload of the whole thread — thousands of records,
/// megabytes — and the newest record naming either field can sit near
/// its TOP, because a release that applies its thread settings once
/// writes one such record and never another. Parsing each line to find
/// that out parsed essentially the whole file, once per turn, for the
/// whole life of a seat. A false positive here costs one parse the
/// pointers then refuse; a false negative is impossible, because a
/// record cannot be of a type it does not name.
fn names_thread_settings(line: &str) -> bool {
    line.contains("turn_context") || line.contains("thread_settings")
}

/// What one thread record answers for a field, read at the first of
/// `pointers` it names:
/// - `None`: it cannot answer, because the field is absent or the token
///   clamp refused its value, so the walk goes on to an older record;
/// - `Some(None)`: a binding touched the value. The record did answer,
///   with a value the seat may not quote, so the field settles as not
///   reported and is never an older record's (decision 0114 D4);
/// - `Some(Some(value))`: the value, clamped.
fn thread_field(
    line: &Row<'_>,
    pointers: [&str; 2],
    token: fn(&str) -> Option<String>,
) -> Option<Option<String>> {
    let (pointer, text) = pointers
        .into_iter()
        .find_map(|pointer| Some((pointer, line.text(pointer)?)))?;
    if !line.equals(pointer, &text) {
        return Some(None);
    }
    token(&text).map(Some)
}

fn model_in_thread(line: &Row<'_>) -> Option<Option<String>> {
    thread_field(
        line,
        ["/payload/model", "/payload/thread_settings/model"],
        model_token,
    )
}

fn effort_in_thread(line: &Row<'_>) -> Option<Option<String>> {
    thread_field(
        line,
        [
            "/payload/effort",
            "/payload/thread_settings/reasoning_effort",
        ],
        effort_token,
    )
}

/// Codex releases which omit the model from JSONL name it in the
/// driver's own launch/usage header. The anchored `model:` field is the
/// only stderr text read, and it counts only when it is `pin`, the model
/// the engine resolved for this seat: stderr is never journal data
/// (#1199), so any other token, or a seat with no pin, is not reported.
pub(crate) fn model_in_header(stderr: &str, pin: Option<&str>) -> Option<String> {
    let header = stderr
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix("model:").and_then(model_token))?;
    (Some(header.as_str()) == pin).then_some(header)
}

fn io_context<T>(result: std::io::Result<T>, context: &str) -> Result<T, String> {
    match result {
        Ok(value) => Ok(value),
        Err(error) => Err(format!("{context}: {error}")),
    }
}

/// Under #1247 ruling (a), a broken pipe means the exec command declined its
/// input, while the model harness prompt writer in `spawn.rs` refuses delivery
/// unless stopped, absorbed by a stdout refusal/outcome row, or non-zero exit.
pub(crate) fn write_prompt(writer: &mut impl Write, payload: &str) -> Result<(), String> {
    match writer.write_all(payload.as_bytes()) {
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
        result => io_context(result, "could not write the prompt"),
    }
}

/// Why the one harness spawn builder could not build a command: an argv
/// with no program, or the secret injector's own refusal, carried rather
/// than stringified (#896 round 4; decision 0071 ruling 8).
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub(super) enum HarnessCommandRefusal {
    #[error("empty command")]
    Empty,
    #[error(transparent)]
    Secret(#[from] secret::BindError),
}

/// The composition probe's `Result<Invocation, String>` and every harness
/// spawn's existing text boundary print this typed refusal in one place,
/// so neither helper carries text of its own.
impl From<HarnessCommandRefusal> for String {
    fn from(refusal: HarnessCommandRefusal) -> Self {
        refusal.to_string()
    }
}

/// The one builder every harness spawn and the dsh composition probe
/// share (#896 round 3): argv, working directory and extra environment,
/// then the one secret injector, its typed refusal carried, and last the
/// removals of the attempt it serves (U7d; MB4). A spawn adds its stdio
/// and spawns; the probe adds `--dump-config` to the argv and reads the
/// output, so probe and session cannot disagree about the effective
/// environment.
pub(super) fn harness_command(
    command: &[String],
    workdir: &str,
    env: &[(&str, &str)],
    bindings: &[secret::BoundSecret],
) -> Result<Command, HarnessCommandRefusal> {
    let (program, args) = command.split_first().ok_or(HarnessCommandRefusal::Empty)?;
    let mut builder = Command::new(spawn::resolve_program(program, workdir).as_ref());
    builder
        .args(args)
        .current_dir(if workdir.is_empty() { "." } else { workdir })
        .envs(env.iter().copied());
    secret::bind_environment(&mut builder, bindings)?;
    mcp::unbind(&mut builder);
    Ok(builder)
}

/// [`spawn_harness`] with stdin and stdout piped and no extra environment.
fn spawn_piped(
    command: &[String],
    workdir: &str,
    bindings: &[secret::BoundSecret],
) -> Result<Spawned, String> {
    let piped = Stdio::piped;
    spawn_harness(command, workdir, piped(), piped(), &[], bindings)
}

/// End a probe's harness at its first answer and reap it. A harness that
/// ended on its own is reaped just the same, so the answer stands whichever
/// way it ended (decision 0103 ruling 4(a)). Its stderr is not waited for:
/// a descendant that inherited the pipe is ended with the driver's own
/// tree, and waiting here would reintroduce the hang the stop removes.
/// Its one wait failure is typed and converted at the existing text
/// boundary (#430 L3; decision 0071 ruling 8).
pub(crate) fn stop_harness(child: &mut Spawned) -> std::io::Result<std::process::ExitStatus> {
    let _ = child.kill();
    child.wait()
}

pub(crate) fn run_cli(
    command: &[String],
    stdin_payload: Option<&str>,
    workdir: &str,
    bindings: &[secret::BoundSecret],
) -> Result<std::process::Output, String> {
    let mut child = spawn_piped(command, workdir, bindings)?;
    if let Some(payload) = stdin_payload {
        let mut stdin = child.stdin.take().expect("piped");
        write_prompt(&mut stdin, payload)?;
    } else {
        drop(child.stdin.take());
    }
    io_context(child.wait_with_output(), stream_turn::UNCONCLUDED)
}
/// What a claude or codex `result` names on the same terms: the model and
/// effort, and the session id as the transcript locator.
fn fold_result_meta(
    event: &Row<'_>,
    model: Option<String>,
    identity: Option<CapturedId>,
    session_meta: &mut Map<String, Value>,
    transcript: &mut Transcript,
    emit: &mut impl FnMut(&Emitted),
) {
    if let Some(model) = model {
        session_meta.insert("model".into(), Value::String(model));
    }
    if let Some(effort) = effort_in_json(event) {
        session_meta.insert("effort".into(), Value::String(effort));
    }
    if let Some(identity) = identity {
        transcript.record(Locator::Session(identity), session_meta, emit);
    }
}

/// One harness-reported token count folded into the session totals.
/// Usage ACCUMULATES: a plain insert left a multi-turn session's meta
/// holding only its LAST turn's counts, which is the number every cost
/// surface then read as the session's.
fn add_usage(session_meta: &mut Map<String, Value>, key: &str, value: u64) {
    let total = session_meta
        .get(key)
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .saturating_add(value);
    session_meta.insert(key.to_string(), Value::from(total));
}

/// The level the finishing record carries for a non-exec seat.
/// Harness-written values cross the boundary clamp exactly as before —
/// every fold inserts them token-checked, so an echo that fails the
/// shape still reads `not reported`. The one value that never crossed
/// a boundary is the driver's own seed: a source-literal constant
/// (decision 0035 addendum 2026-09-11), matched literally rather than
/// clamped, because the clamp's alphabet has no space and the sentinel
/// does. Matching it by value cannot admit a harness string no fold
/// would have written.
fn applied_harness_effort(session_meta: &Map<String, Value>) -> String {
    match session_meta.get("effort").and_then(Value::as_str) {
        Some(effort) if effort == EFFORT_NOT_APPLICABLE => EFFORT_NOT_APPLICABLE.to_string(),
        Some(effort) => effort_token(effort).unwrap_or_else(|| EFFORT_NOT_REPORTED.to_string()),
        None => EFFORT_NOT_REPORTED.to_string(),
    }
}

fn stage_prompt_with<Create, WritePrompt>(
    prompt: &str,
    create: Create,
    write_prompt: WritePrompt,
) -> Result<tempfile::NamedTempFile, PromptStageError>
where
    Create: FnOnce() -> std::io::Result<tempfile::NamedTempFile>,
    WritePrompt: FnOnce(&mut tempfile::NamedTempFile, &[u8]) -> std::io::Result<()>,
{
    let mut file = create().map_err(PromptStageError::Create)?;
    write_prompt(&mut file, prompt.as_bytes()).map_err(PromptStageError::Write)?;
    Ok(file)
}

#[cfg(test)]
pub(crate) fn stage_prompt(prompt: &str) -> Result<tempfile::NamedTempFile, PromptStageError> {
    stage_prompt_outside(prompt, "")
}

pub(crate) fn stderr_tail_start(stderr: &str) -> usize {
    let mut start = stderr.len().saturating_sub(4000);
    while !stderr.is_char_boundary(start) {
        start -= 1;
    }
    start
}

/// The refused attempt's pointer at its own prose: `<kind>/<locator>`
/// off the transcript row decision 0032 already shapes, or nothing when
/// the harness never announced a session. Neither half is read for
/// anything — it is an address a person types into a drilldown — but the
/// locator is a harness-supplied field like every other one this reason
/// quotes, and decision 0032's own clamp bounds its LENGTH only. It is
/// put through the same wire bound as the token here, so the composed
/// reason is one line whatever a harness announced its session as.
fn transcript_locator(session_meta: &Map<String, Value>) -> Option<String> {
    let transcript = session_meta.get("transcript")?;
    let locator = transcript.get("locator").and_then(Value::as_str)?;
    let locator = bounded_wire_line(locator, REFUSAL_TOKEN_LIMIT);
    if locator.is_empty() {
        return None;
    }
    let kind = bounded_wire_line(
        transcript
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("none"),
        REFUSAL_TOKEN_LIMIT,
    );
    Some(format!("{kind}/{locator}"))
}

/// The longest session handle this adapter will hold. Every provider's
/// own grammar is far narrower — a UUID, a `session-`-prefixed UUID, a
/// codex thread id — and the seat record's own field stops at 80. The
/// bound is here so a malformed offer cannot make the adapter carry an
/// unbounded string before anything has validated it.
const OFFER_LIMIT: usize = 80;

/// One offer, with the attempt it belongs to (proposed decision 0056
/// ruling 4). The correlation is not decoration: `Body::Resume` already
/// carries both ids, and without comparing them a second offer silently
/// overwrites the first, and an offer for one attempt reaches another.
struct PendingOffer {
    effect_id: String,
    attempt_id: String,
    handle: String,
}

/// What the exchange knows about an offer at any moment. `Poisoned` is
/// the arm that matters: an exchange that saw a malformed, duplicated or
/// mismatched offer never launches a provider and is NEVER repaired into
/// a cold execution — a cold run here would be work the engine did not
/// ask for, charged to an attempt whose instructions were already
/// confused.
enum OfferState {
    None,
    Pending(PendingOffer),
    Poisoned(&'static str),
}

/// The adapter main loop over stdio: hello/capabilities, an optional
/// correlated resume offer, start→seat, cancel/shutdown. `extra` are the
/// args after `--` in the bundle's driver command.
///
/// `resume` arrives BEFORE the `start` it belongs to and carries no seat
/// and no input — it is the session handle for the attempt the next
/// `start` describes, and nothing else. It is consumed by that one
/// attempt, ONCE, and only when its effect and attempt match: a second
/// start with no resume in front of it is a cold start, and an offer
/// whose correlation does not match the next start reaches no provider
/// and survives to no later start.
fn serve_with(
    services: &crate::DriverServices,
    kind: AdapterKind,
    extra: &[String],
    input: impl BufRead,
    mut output: impl Write,
    confine: Confine,
) -> std::io::Result<()> {
    let mut send = |body: Body| {
        let line = serde_json::to_string(&Message::new(body))
            .expect("the closed protocol message vocabulary serializes");
        let _ = output.write_all(line.as_bytes());
        let _ = output.write_all(b"\n");
        let _ = output.flush();
    };
    let mut negotiated = false;
    let mut offer = OfferState::None;
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue; // the engine speaks the protocol; ignore noise
        };
        let field = |key: &str| {
            message
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        match message.get("type").and_then(Value::as_str) {
            Some("hello") => {
                negotiated = true;
                send(Body::Capabilities {
                    driver: driver_name(kind),
                    version: ADAPTER_VERSION.to_string(),
                    supports: supports(kind),
                    // Decision 0103 ruling 4(a): an optional field on the
                    // capabilities message, never a `supports` entry.
                    probe: refusal::advertises_probe(kind).then_some(Probe),
                })
            }
            Some("resume") => {
                let handle = message.get("session_ref").and_then(Value::as_str);
                let correlation = (field("effect_id"), field("attempt_id"));
                offer = start::reoffered(kind, &offer, negotiated, correlation, handle);
            }
            Some("start") => {
                // The offer is consumed here whatever happens to it, so
                // a handle can never reach a later start.
                let offered = std::mem::replace(&mut offer, OfferState::None);
                // The start is read once (#346); one that cannot be read
                // launches nothing and says why.
                let seat = match SeatStart::read(&message) {
                    Ok(seat) => seat,
                    Err(unstarted) => {
                        unstarted.refused(&mut send);
                        continue;
                    }
                };
                let (effect_id, attempt_id) = (seat.effect_id.clone(), seat.attempt_id.clone());
                match start::admitted(&message, confine, offered, &effect_id, &attempt_id) {
                    // A start that sent no result ends the driver (`lost`).
                    Ok(session) => {
                        if !run_seat(services, kind, extra, seat, session.as_deref(), &mut send) {
                            return Ok(());
                        }
                    }
                    // A poisoned exchange or an unconfined driver launches no
                    // provider, and says so: determinate under decision 0006.
                    Err(refused) => send(Body::Result {
                        refusal: None,
                        effect_id,
                        attempt_id,
                        status: ResultStatus::Failed,
                        result: None,
                        error: Some(refused.to_string()),
                    }),
                }
            }
            Some("cancel") => {
                send(Body::Cancelled {
                    effect_id: field("effect_id"),
                });
                return Ok(());
            }
            Some("shutdown") => return Ok(()),
            _ => {}
        }
    }
    Ok(())
}

/// Serve without optional provider services. OpenCode Ultra and Vibe OIDC refuse in this mode.
pub fn serve(kind: AdapterKind, extra: Vec<String>, confine: Confine) -> std::io::Result<()> {
    serve_with_services(kind, extra, confine, crate::DriverServices::default())
}

/// The adapter main loop over the process's stdio. On Linux the driver is its
/// harness tree's subreaper, and its reaper starts first (#1133).
pub fn serve_with_services(
    kind: AdapterKind,
    extra: Vec<String>,
    confine: Confine,
    services: crate::DriverServices,
) -> std::io::Result<()> {
    // A hook invocation answers one call and serves no driver protocol.
    if let Some(result) = start::hook(kind, &extra) {
        return result;
    }
    #[cfg(target_os = "linux")]
    crate::process::reaper::start();
    let input = std::io::stdin().lock();
    serve_with(&services, kind, &extra, input, std::io::stdout(), confine)
}

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod probe_tests;

#[cfg(test)]
mod notice_tests;

#[cfg(test)]
mod lost_tests;

#[cfg(test)]
mod dsh_v4_tests;

#[cfg(test)]
mod dsh_effort_tests;

#[cfg(test)]
mod stderr_sentinel_tests;

#[cfg(test)]
mod refusal_tests;

#[cfg(test)]
mod raw_fold_tests;
