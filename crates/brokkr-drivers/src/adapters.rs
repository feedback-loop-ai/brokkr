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

pub(crate) mod agy;
pub mod capability_calls;
pub(crate) mod claude_fold;
pub(crate) mod codex;
pub(crate) mod codex_fold;
mod composite;
mod discovery;
mod dsh_effort;
mod dsh_hands;
pub(crate) mod dsh_launch;
mod dsh_overlay;
pub(crate) mod dsh_stderr;
pub(crate) mod escapes;
mod final_check;
pub(crate) mod lost;
pub(crate) mod mcp;
pub(crate) mod probe;
pub(crate) mod qoder;
#[cfg(all(test, target_os = "linux"))]
mod reaper_tests;
pub(crate) mod refusal;
pub(crate) mod resume_gate;
pub use resume_gate::resume_enabled;
pub(crate) use resume_gate::{resume_assessment, resume_gate, ResumeGate};
#[cfg(test)]
mod round430_tests;
mod route_credential;
mod route_overlay;
#[cfg(test)]
use dsh_overlay::{
    dsh_seat_overlay_in, dsh_seat_overlay_with, dsh_staging_calls, reset_dsh_staging_calls,
};
pub(crate) mod row;
pub(crate) mod spawn;
pub(crate) mod start;
mod stderr;
pub(crate) mod step;
pub(crate) mod stream_turn;
use step::begins_work;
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
use crate::adapter_data::{dsh_route, tool_identifier, ServingShape};
pub use crate::adapter_data::{
    split_route, AdapterKind, HandsNotice, StrictCause, ACCESS, AGY_REJOIN_STANDINGS,
};
pub use crate::drivers::claude::{claude_command, lanetally_command};
#[cfg(test)]
use crate::drivers::claude::{
    claude_launch, claude_restriction_conflict, claude_selector_conflict,
    CLAUDE_SELECTORS_WITH_VALUE, CLAUDE_SHAPE, LANETALLY_SHAPE,
};
use crate::drivers::claude::{claude_serving, plain_claude_session};
pub use crate::drivers::codex::codex_command;
use crate::drivers::codex::{codex_cold, codex_rejoin, plain_thread_id};
#[cfg(test)]
use crate::drivers::codex::{
    codex_launch, codex_launch_and_cold, codex_resume_blocker, codex_selector_conflict,
    run_codex_on_hold, CODEX_RESUME_BARE_FLAGS, CODEX_RESUME_VALUE_FLAGS, CODEX_SHAPE,
};
pub use crate::drivers::dsh::dsh_cold_command;
use crate::drivers::dsh::{dsh_argv, dsh_command, DSH_SHAPE};
#[cfg(test)]
use crate::drivers::dsh::{dsh_control_conflict, dsh_launch_command};
#[cfg(test)]
use crate::drivers::exec::resolve_exec_part;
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
use crate::hands::GitFacts;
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
use probe::{seat_row, ProbeAnswer};
#[cfg(test)]
use refusal::claude_refusal;
#[cfg(test)]
use refusal::dsh_refusal;
use refusal::{
    bounded_wire_line, codex_thread_refusal, find_codex_thread, thread_header, Now,
    REFUSAL_TOKEN_LIMIT,
};
#[cfg(test)]
use refusal::{codex_refusal, refusal_reason};
pub(crate) use row::CapturedId;
use row::{FoldInput, Ident, Row};
use spawn::{spawn_draining, spawn_fed, spawn_harness, Spawned};
#[cfg(test)]
use start::serve_io;
use start::{start_prompt, Confine};
use stderr::{CapturedStderr, StderrCapture};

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

const USAGE_FIELDS: [&str; 7] = [
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "cache_write_5m_tokens",
    "cache_write_1h_tokens",
    "reasoning_output_tokens",
];

const RESULT_RECORD_FIELDS: [&str; 12] = [
    "num_turns",
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
    "cache_write_5m_tokens",
    "cache_write_1h_tokens",
    "reasoning_output_tokens",
    "total_cost_usd",
    "model_usage",
    "session_id",
    "transcript",
];

/// What an adapter of `kind` honours of the protocol's OPTIONAL vocabulary.
///
/// `resume` is **offer receipt** only (decision 0056 ruling 4): the adapter
/// knows what a handle is, correlates it, and decides whether to resume or
/// decline based on its measured execution shape. All five resuming model
/// adapters (including Agy's `--conversation` rejoin on 1.5.20, #1227, #1492,
/// for `stream-work-site` and `stream-work-site-boxed`) declare receipt
/// (#226); Exec and Qoder (`--no-session-persistence`, #1178) declare none
/// and are never handed a handle.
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

/// The engine-supplied notice for this invocation, when the input carries
/// a valid one. Read only inside the boxed arm of [`hands_paragraph`], so
/// an unboxed seat never consults it. The carrier is written by the engine
/// alone; an absent or malformed one supplies nothing.
fn applicable_notice(input: &Value) -> Option<HandsNotice> {
    input
        .get("hands_notice")
        .and_then(|value| HandsNotice::parse(value).ok())
}

/// The discovery paragraph (decision 0069): which tool is the
/// workspace, how to load it when the harness has deferred it, and that
/// the native writes the box refuses are refused by design.
fn discovery_paragraph(notice: &HandsNotice) -> String {
    format!(
        "\n\nYour workspace tool is `{workspace}`. If it is not listed, use `{discovery}` to \
         load it before doing workspace work. Native shell and apply_patch writes are refused \
         by design; this is not a blocker. Use the workspace tool for all workspace writes, \
         including the result file.",
        workspace = notice.workspace_tool(),
        discovery = notice.discovery_tool(),
    )
}

/// The hands paragraph a model-backed seat reads inside its result
/// contract (decision 0043; decision 0046 rulings 3 and 4). Keyed off
/// the input's `hands` marker and `boundary` word:
///
/// - `hands: boxed` — the workspace tool is the seat's write path into
///   the box, whatever the boxed word is. The tool is the one the
///   provider's notice declares, when one applies, and otherwise the one
///   `brokkr hands serve` has always served; the discovery paragraph
///   follows it when a notice applies;
/// - `boundary: harness` — the harness's own sandbox stands, no
///   workspace tool is served, and the result reaches the engine through
///   the door the input names: a file the seat writes, under whatever its
///   sandbox lets it write, or the seat's final message, which it captures;
/// - `boundary: open` — nothing of Brokkr's stands; the seat writes the
///   file;
/// - neither — no paragraph, as before the box existed.
fn hands_paragraph(input: &Value) -> String {
    let word = input.get("boundary").and_then(Value::as_str);
    if input.get("hands").and_then(Value::as_str) == Some("boxed") {
        let notice = applicable_notice(input);
        let workspace = notice
            .as_ref()
            .map_or(DEFAULT_WORKSPACE_TOOL, HandsNotice::workspace_tool);
        let discovery = notice.as_ref().map(discovery_paragraph).unwrap_or_default();
        return format!(
            "\n\nYour hands are boxed: write the worktree, and this result file, \
         through the `{workspace}` tool. Your \
         harness's own shell runs outside the box and cannot write here — a \
         file written through it never reaches the engine. Write the result \
         file with the workspace tool.{discovery}"
        );
    }
    match word {
        Some("harness") if last_message_door(input) => "\n\nYour hands stand under the \
         `harness` boundary: no workspace tool of Brokkr's is served, and you run under \
         your harness's own read-only sandbox. Your FINAL message must be exactly the \
         result object above and nothing else — the harness writes that message to the \
         result path, so you do not write the file yourself."
            .to_string(),
        Some("harness") => "\n\nYour hands stand under the `harness` boundary: no workspace \
         tool of Brokkr's is served, and you run under your harness's own sandbox, which \
         may let you write more than the result path above. Write that file yourself."
            .to_string(),
        Some("open") => "\n\nYour hands stand under the `open` boundary: nothing of \
         Brokkr's stands between you and the machine, and no workspace tool is served. \
         Write the result file yourself."
            .to_string(),
        _ => String::new(),
    }
}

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

/// Render the model-facing prompt from the three independently owned texts in
/// one engine input: charter, optional realm house, and site result contract.
/// A model seat's charter that cannot be read refuses the render (#372).
///
/// `kind` is the driver about to read it (decision 0046; design DD21): the
/// hands paragraph is prose for a model, so it is rendered for the four
/// model kinds and never for `exec`, whose script reads the composed
/// environment and not a sentence. The rest of the prompt is the same
/// for every kind, which is what lets the shipped verify and ship
/// scripts keep reading the result path off it by line.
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
            hands_paragraph(input),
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
    Ok(format!(
        "{role}{house}{dialect}\n\n---\n## Task\n\nFeature: {feature}\nPhase: {phase} (you are this \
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
        dialect = dialect,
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
    /// masked bytes (`crate::drivers::exec::dialect_notes`); empty for every
    /// model harness, which has none.
    pub(crate) notes: String,
    pub(crate) stderr: String,
    pub(crate) state: Option<String>,
    /// A provider refusal the harness recorded BEFORE its first turn
    /// (decision 0053), typed where the text is built (decision 0103
    /// ruling 1(a)). `Some(refusal)` is a candidate refusal to start: no
    /// turn had opened when it was classified, so — IF no work began
    /// afterwards — no work exists for a different model to fail to
    /// inherit, and the attempt is reported with `result: failed` and NO
    /// `accepted` so the engine's structural fail-to-start predicate can
    /// advance the chain. `None` is every other shape, including a
    /// refusal that arrived after the first turn — that one stays a
    /// mid-session failure under decision 0016.
    ///
    /// The "if" is `run_seat`'s to settle, not the fold's: a harness may
    /// report an error and then go on to work, and a session that worked
    /// is not one that refused to start.
    pub(crate) refusal: Option<PreSessionRefusal>,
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

/// The executable a seat runs, as `run_seat` read it through
/// `overrides::read`, beside the argv its recipe added.
#[derive(Clone, Copy)]
struct Pinned<'a> {
    binary: &'a str,
    extra: &'a [String],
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
    let mut builder = Command::new(program);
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

/// [`stop_harness`] at a text boundary: a stopped route converts its typed
/// wait failure with the one prefix, [`stream_turn::UNCONCLUDED`], here or,
/// for a route that stops through `stream_turn` (agy), in its typed
/// `Unconcluded`, so the operator's words have one home (#430 L3;
/// decision 0071 rulings 5 and 8).
fn conclude_harness(child: &mut Spawned) -> Result<std::process::ExitStatus, String> {
    io_context(stop_harness(child), stream_turn::UNCONCLUDED)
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

// ---------------------------------------------------------------------
// The launch lifecycle (proposed decision 0056 rulings 5, 6, 7 and 8).
//
//   plan -> child spawned -> exact root confirmed -> current work -> end
//
// A launch fact is published at the third arrow and nowhere else. A
// resume flag, a preassigned id, a known old handle, surviving edits,
// replayed transcript rows and an exit status of zero are none of them
// evidence that a rejoin happened, and this is the code that refuses to
// treat them as such.
// ---------------------------------------------------------------------

/// The provider-confirmed root a launch stood on, in seat-record v5's
/// closed vocabulary. Constructed only from an observation of the
/// harness naming its own session, never from what we asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
struct RootSession {
    kind: &'static str,
    id: String,
    harness_version: String,
    wrapper_digest: Option<String>,
    persistent: bool,
}

impl RootSession {
    fn new(kind: &'static str, id: String, harness_version: String, persistent: bool) -> Self {
        Self {
            kind,
            id,
            harness_version,
            wrapper_digest: None,
            persistent,
        }
    }

    fn value(&self) -> Value {
        let mut root = Map::new();
        root.insert("kind".into(), Value::String(self.kind.to_string()));
        root.insert("id".into(), Value::String(self.id.clone()));
        root.insert(
            "harness_version".into(),
            Value::String(self.harness_version.clone()),
        );
        if let Some(digest) = &self.wrapper_digest {
            root.insert("wrapper_digest".into(), Value::String(digest.clone()));
        }
        root.insert("persistent".into(), Value::Bool(self.persistent));
        Value::Object(root)
    }
}

/// The complete provider identifier grammar seat-record v5 admits:
/// 1–80 ASCII characters, alphanumeric first, then alphanumerics,
/// underscores and hyphens. Narrower than any bound a caller might
/// invent and wider than every provider's own spelling, so an id that
/// does not fit is REFUSED rather than truncated into a different
/// valid-looking identifier.
fn recordable_session_id(id: &str) -> bool {
    let mut characters = id.chars();
    matches!(characters.next(), Some(first) if first.is_ascii_alphanumeric())
        && id.len() <= 80
        && characters.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// A harness version as v5 records it: 1–80 ASCII characters,
/// alphanumeric first, then alphanumerics, dots, underscores, plus and
/// hyphen. A version string that does not fit is not recorded, which
/// disables resume rather than recording a version nobody can compare.
fn recordable_version(version: &str) -> bool {
    let mut characters = version.chars();
    matches!(characters.next(), Some(first) if first.is_ascii_alphanumeric())
        && version.len() <= 80
        && characters.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '+' | '-'))
}

/// One invocation's launch plan, settled before the child spawns: the
/// argv, the root this launch intends to rejoin (`None` is a fresh
/// session), why an offer could not be taken, and the facts a confirmed
/// root will be recorded with.
pub(crate) struct LaunchPlan {
    pub(crate) command: Vec<String>,
    /// The exact root this launch was built to rejoin. A confirmation
    /// that names anything else is a mismatch, not a rename.
    pub(crate) rejoining: Option<String>,
    pub(crate) refusal: Option<&'static str>,
    /// Codex's re-imposed sandbox class, in v4's three-word vocabulary.
    pub(crate) sandbox: Option<String>,
    pub(crate) kind: &'static str,
    /// The version OBSERVED by this invocation's probe. `None` where no
    /// probe ran — an unmeasured or unsupported shape — under which no
    /// root is recorded and the next retry gets no offer.
    pub(crate) harness_version: Option<String>,
    pub(crate) wrapper_digest: Option<String>,
    /// Whether the shape this launch used persists its root at all.
    pub(crate) persistent: bool,
    /// Whether this harness's transcript locator IS its provider session
    /// identifier. True for claude and codex, which announce an id;
    /// false for dsh, whose locator is a retained directory — and a
    /// directory is not a provider handle without measured equivalence
    /// (proposed decision 0056 ruling 3).
    pub(crate) confirms_from_locator: bool,
    /// The applied effort this harness's launch row states, where the
    /// launch itself knows it. dsh seeds `not applicable` for a seat on
    /// an effortless route, so the row reads the standing from the first
    /// checkpoint (decision 0035 addendum 2026-09-11); the harnesses
    /// whose rows take it from the fold leave this `None`.
    pub(crate) effort: Option<String>,
}

impl LaunchPlan {
    /// A cold plan carrying only what a cold launch can honestly say.
    /// Its version is deliberately absent: this constructor serves
    /// ruling 8's replacement, and the child it replaces was refused
    /// before it named anything, so there is nothing observed to record.
    pub(crate) fn cold(
        command: Vec<String>,
        kind: &'static str,
        refusal: Option<&'static str>,
    ) -> LaunchPlan {
        LaunchPlan {
            command,
            rejoining: None,
            refusal,
            sandbox: None,
            kind,
            harness_version: None,
            wrapper_digest: None,
            persistent: true,
            confirms_from_locator: true,
            effort: None,
        }
    }
}

/// What an observed root did to a launch that was waiting for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Confirmation {
    /// The provider named the exact root we offered: this is a rejoin.
    Resumed,
    /// A fresh session opened and named itself. Cold — even when the
    /// engine or adapter chose its identifier — and offerable next time.
    Fresh,
    /// The provider named a DIFFERENT root than the one we offered. No
    /// launch fact is published and no replacement is authorized: this
    /// attempt's outcome is whatever the invocation reports, and a
    /// different root is never relabelled as the requested session.
    Mismatch,
}

/// How an invocation ended with respect to the session it was meant to
/// rejoin. This is the fact `run_seat` needs and `Invocation` did not
/// carry: a rejoin that never confirmed — or that confirmed a DIFFERENT
/// root — must not be accepted as a successful seat merely because the
/// process exited clean and wrote a result file. The result came from a
/// session the engine did not offer, and D7 says a missing required
/// exact-root confirmation makes the attempt failed/indeterminate, never
/// a successful guessed rejoin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LaunchTerminal {
    /// No rejoin was attempted: an ordinary cold launch, including one
    /// whose fresh root the provider confirmed.
    Cold,
    /// A rejoin was attempted and provider evidence confirmed the exact
    /// offered root before first work.
    Resumed,
    /// A rejoin was attempted and the provider never named the offered
    /// root at all. The invocation's session is unknown.
    Unconfirmed,
    /// A rejoin was attempted and the provider named a different root.
    /// That root is never relabelled as the requested session.
    Mismatch,
}

impl LaunchTerminal {
    /// Whether the invocation's session is uncertain enough that no
    /// successful seat may be accepted from it.
    fn is_unsettled(self) -> bool {
        matches!(self, LaunchTerminal::Unconfirmed | LaunchTerminal::Mismatch)
    }
}

/// Holds a launch's candidate facts until the provider confirms a root,
/// and publishes exactly one launch row per executing model site.
///
/// The hold is the point of the whole type. Decision 0053 already
/// buffers the pre-session rows inside `run_seat`; this holds one level
/// further in, so that a row saying `resumed` never reaches that buffer
/// before the harness has said which session it is in.
pub(crate) struct LaunchHold {
    harness: &'static str,
    pub(crate) plan: LaunchPlan,
    published: bool,
    /// The root the provider actually named, once it has.
    confirmed: Option<RootSession>,
    /// The transcript address the confirmed root was opened at, for the
    /// launch row itself. A provider whose session identifier IS its
    /// locator (claude, codex) needs none: the root already carries the
    /// whole address. DSH needs both coordinates, so it supplies one.
    address: Option<Value>,
    outcome: Option<Confirmation>,
    /// Whether any row this invocation emitted proved the harness began
    /// work (decision 0053's own predicate). Ruling 8's replacement is
    /// only ever spent on an invocation for which this is false.
    pub(crate) began_work: bool,
}

impl LaunchHold {
    pub(crate) fn new(harness: &'static str, plan: LaunchPlan) -> LaunchHold {
        LaunchHold {
            harness,
            plan,
            published: false,
            confirmed: None,
            address: None,
            outcome: None,
            began_work: false,
        }
    }

    /// The address a root confirmed by this launch can be rejoined at:
    /// the exact transcript object the invocation admitted and recorded,
    /// handed over rather than composed a second time here.
    ///
    /// Design D6 wants the association ATOMIC. The engine reads a
    /// two-coordinate offer — the provider id, the persistence locator
    /// and the persistence home — off ONE checkpoint and never one field
    /// per row (`engine::resume::eligible_offer`), because two rows are
    /// two facts and a locator borrowed from a neighbour addresses a
    /// session nobody established. So the launch row that publishes
    /// `root_session` publishes the address beside it, and a launch that
    /// confirms nothing publishes neither.
    fn address(&mut self, transcript: Value) {
        self.address = Some(transcript);
    }

    /// Latch the session identity confirmation once without publishing yet.
    /// Shared by [`Self::confirm`] and drivers whose `persistent` flag and
    /// transcript address are only settled after the turn finishes keeping
    /// its files (`agy`, #1227).
    fn confirm_deferred(&mut self, id: &Ident) -> Confirmation {
        if let Some(outcome) = self.outcome {
            // The root is latched: a later, different root is a
            // delegated child or a second session, never a correction of
            // the first. Last-write-wins on a session identity is how a
            // subagent's id ends up offered as a seat's own.
            return outcome;
        }
        let outcome = match &self.plan.rejoining {
            Some(offered) if id.is_offered(offered) => Confirmation::Resumed,
            Some(_) => Confirmation::Mismatch,
            None => Confirmation::Fresh,
        };
        self.outcome = Some(outcome);
        outcome
    }

    fn rejoining(&self) -> Option<&str> {
        self.plan.rejoining.as_deref()
    }

    fn harness_version(&self) -> Option<&str> {
        self.plan.harness_version.as_deref()
    }

    fn has_refusal(&self) -> bool {
        self.plan.refusal.is_some()
    }

    /// Publish a launch whose `root_session` and `transcript` address were
    /// settled after the turn finished keeping its state (`agy`, #1227).
    fn publish_settled(
        &mut self,
        root: Option<RootSession>,
        address: Option<Value>,
        emit: &mut impl FnMut(&Emitted),
    ) {
        self.confirmed = root;
        self.address = address;
        self.publish(self.outcome == Some(Confirmation::Resumed), emit);
    }

    /// The harness named its session. This is the ONLY door through
    /// which a launch fact is published.
    fn confirm(
        &mut self,
        id: &Ident,
        display: &str,
        emit: &mut impl FnMut(&Emitted),
    ) -> Confirmation {
        let outcome = self.confirm_deferred(id);
        if self.published || outcome == Confirmation::Mismatch {
            // Nothing is published: either already latched and published, or
            // we do not know which session this invocation is in, and a guess
            // is what ruling 7 forbids.
            return outcome;
        }
        // A root is recorded only when every field v5 requires is a fact
        // this invocation actually observed. A missing or unrecordable
        // version leaves the root absent — the launch is still reported,
        // and the next retry simply gets no offer.
        self.confirmed = match (&self.plan.harness_version, recordable_session_id(display)) {
            (Some(version), true) if recordable_version(version) => Some(RootSession {
                kind: self.plan.kind,
                id: display.to_string(),
                harness_version: version.clone(),
                wrapper_digest: self.plan.wrapper_digest.clone(),
                persistent: self.plan.persistent,
            }),
            _ => None,
        };
        self.publish(outcome == Confirmation::Resumed, emit);
        outcome
    }

    /// The invocation is ending and no root was ever named. A known
    /// fresh path still reports `cold` — that is a fact about what this
    /// adapter did, not a claim about the provider — and supplies no
    /// resumable root. A rejoin that was never confirmed publishes
    /// NOTHING: an unconfirmed resume is uncertain, and neither `cold`
    /// nor `resumed` would be true of it.
    pub(crate) fn finish(&mut self, emit: &mut impl FnMut(&Emitted)) {
        // Every rejoin has already said what it had to say: a confirmed
        // one published on confirmation, and one that was never
        // confirmed — or that named a different root — publishes
        // nothing, because neither word would be true of it. A cold plan
        // falls through, and `publish`'s own once-guard is what keeps a
        // cold launch that already confirmed its fresh root from
        // reporting itself twice.
        if self.plan.rejoining.is_some() {
            return;
        }
        self.publish(false, emit);
    }

    /// Build the exact `harness-started` row [`Self::publish`] emits, shared
    /// with preflight masking checks so the check judges the same row that is
    /// published (decision 0071 ruling 5).
    fn build_launch_row(
        &self,
        resumed: bool,
        root: Option<&RootSession>,
        address: Option<&Value>,
    ) -> Emitted {
        let mut row = Map::new();
        row.insert("harness".into(), Value::String(self.harness.to_string()));
        row.insert(
            "launch".into(),
            Value::String(if resumed { "resumed" } else { "cold" }.into()),
        );
        if let Some(sandbox) = &self.plan.sandbox {
            row.insert("sandbox".into(), Value::String(sandbox.clone()));
        }
        // The pin travels in the manifest, not here: `model` on a seat's
        // checkpoints means what SERVED (decision 0031). `effort` states
        // the applied configuration where the launch already knows it.
        if let Some(effort) = &self.plan.effort {
            row.insert("effort".into(), Value::String(effort.clone()));
        }
        if let Some(root) = root {
            row.insert("root_session".into(), root.value());
            // The address travels with the root it addresses, on this
            // row, or not at all: a confirmed launch whose locator and
            // home sit on a neighbouring row offers a planner that needs
            // all three coordinates nothing it may use, and the next
            // attempt declines an offer this one earned (design D6).
            if let Some(address) = address {
                row.insert("transcript".into(), address.clone());
            }
        }
        // A refusal reason names a declined OFFER, so it appears exactly
        // beside the cold launch that decline produced. No offer, no
        // reason; a resumed launch, no reason.
        if !resumed {
            if let Some(refusal) = self.plan.refusal {
                row.insert("resume_refusal".into(), Value::String(refusal.into()));
            }
        }
        Emitted::new(Step::HarnessStarted, Value::Object(row))
    }

    fn publish(&mut self, resumed: bool, emit: &mut impl FnMut(&Emitted)) {
        if self.published {
            return;
        }
        self.published = true;
        let emitted =
            self.build_launch_row(resumed, self.confirmed.as_ref(), self.address.as_ref());
        emit(&emitted);
    }

    /// Whether this launch tried to rejoin and never got its
    /// confirmation — the one shape that may spend ruling 8's single
    /// pre-work cold replacement, and only on top of the separate
    /// machine evidence that no session opened.
    pub(crate) fn unconfirmed_rejoin(&self) -> bool {
        self.plan.rejoining.is_some() && self.outcome.is_none()
    }

    /// The invocation's session outcome once the child has ended. A
    /// rejoin with no outcome and a rejoin that named a different root
    /// are both unsettled; only an exact match is a confirmed resume.
    pub(crate) fn terminal(&self) -> LaunchTerminal {
        if self.plan.rejoining.is_none() {
            return LaunchTerminal::Cold;
        }
        match self.outcome {
            Some(Confirmation::Resumed) => LaunchTerminal::Resumed,
            Some(Confirmation::Mismatch) => LaunchTerminal::Mismatch,
            // `Fresh` is unreachable for a rejoining plan (a fresh root is
            // only ever observed beside `rejoining: None`); treating it as
            // unconfirmed is the fail-closed reading if that ever changes.
            Some(Confirmation::Fresh) | None => LaunchTerminal::Unconfirmed,
        }
    }
}

/// Ask the selected executable which version it is, once, through the
/// interface that was measured for it (proposed decision 0056 ruling 5).
///
/// Bounded on purpose: one short-lived child, its first line, no shell.
/// It runs ONLY where resume is actually live — an offer is in hand, or
/// the shape is enabled and a confirmed root is worth recording — so a
/// cold invocation of an unmeasured shape spawns exactly what it spawned
/// before this ruling.
fn observed_version(command: &[String]) -> Option<String> {
    spawn::observed_version_in(command, "", &[])
}

/// Strictly decode `stdout` from a harness's `--version` probe and pick the
/// first token of the first non-empty line that begins with an ASCII digit and
/// fits [`recordable_version`]. Shared by every driver that observes its
/// harness's version (decision 0071 ruling 5).
pub(super) fn parse_observed_version(stdout: &[u8]) -> Option<String> {
    // Strictly decoded: output that is not valid UTF-8 is unreadable, and
    // an unreadable answer observes no version even where the bytes also
    // carry one (tasks 5302–5306). A lossy read would substitute and
    // qualify the matching number beside the garbage.
    let text = std::str::from_utf8(stdout).ok()?;
    // The version token, not the banner around it. The installed CLIs put
    // the number in a different place on the line, and the shapes are
    // measured rather than guessed:
    //
    //   codex  --version  →  "codex-cli 0.153.4"
    //   claude --version  →  "2.1.266 (Claude Code)"
    //   dsh    --version  →  "0.1.2-rc.1"
    //   agy    --version  →  "1.5.14"
    //
    // So the rule is the first token of the first non-empty line that
    // BEGINS WITH A DIGIT and fits the record's own grammar. That skips
    // a product name and stops before a parenthesised suffix, and a line
    // with no such token is read as no version at all — which disables
    // resume with `unverified-harness` rather than recording a banner.
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?
        .split_whitespace()
        .find(|token| token.starts_with(|c: char| c.is_ascii_digit()) && recordable_version(token))
        .map(str::to_string)
}

/// What this invocation observed about its own harness, and whether
/// that observation lets it rejoin.
pub(crate) struct Qualification {
    /// The version actually observed, recorded on a confirmed root so a
    /// later invocation has something to compare against. Absent where
    /// no probe ran or the probe answered nothing readable.
    pub(crate) observed: Option<String>,
    /// The bounded reason resume is off for this invocation, or `None`
    /// when it is on.
    pub(crate) refusal: Option<&'static str>,
}

/// Qualify one invocation against its assessment and the installed CLI.
///
/// The probe runs only where the gate is already open, which is what
/// keeps an unmeasured shape's cold invocation spawning exactly what it
/// spawned before this ruling. A version that is missing, unreadable or
/// different from the one the assessment was measured against disables
/// resume; so does a version different from the one the ORIGINATING root
/// was opened under, because a session opened by another CLI is not a
/// session this one measured (proposed decision 0056 ruling 5).
/// Whether an observed harness version matches both the assessment's
/// `applies_to` version and any originating root's recorded version
/// (proposed decision 0056 ruling 5).
fn version_qualifies(observed: &str, applies_to: &str, originating: Option<&str>) -> bool {
    observed == applies_to && originating.is_none_or(|opened_under| opened_under == observed)
}

pub(crate) fn qualify(
    gate: &ResumeGate,
    probe: &[String],
    originating: Option<&str>,
) -> Qualification {
    let applies_to = match gate {
        ResumeGate::Disabled(reason) => {
            return Qualification {
                observed: None,
                refusal: Some(reason),
            }
        }
        ResumeGate::Enabled { applies_to } => applies_to,
    };
    let Some(observed) = observed_version(probe) else {
        return Qualification {
            observed: None,
            refusal: Some("unverified-harness"),
        };
    };
    let drifted = !version_qualifies(&observed, applies_to, originating);
    Qualification {
        observed: Some(observed),
        refusal: drifted.then_some("unverified-harness"),
    }
}

/// Whether this attempt's seat actually delivered a result file.
///
/// The fourth term of ruling 8's replacement predicate, and the one that
/// keeps decision 0053 ruling 7's precedence: where a harness's machine
/// fields and the seat's own delivery disagree, the delivered work wins.
/// A session that exited clean with its result written is never
/// discarded and re-run because something else about the invocation
/// looked like a refusal.
pub(crate) fn delivered_result(input: &Value) -> bool {
    lost::ResultFile::observe(input).delivered()
}

/// The harness version the offered root was opened under, as the engine
/// read it back off the row the offer came from.
pub(crate) fn originating_harness_version(input: &Value) -> Option<&str> {
    input
        .pointer("/resume_context/originating_harness_version")
        .and_then(Value::as_str)
}

/// The composite digest the offered root was opened under, as the engine
/// read it back off the same row the offer came from. A DSH root recorded
/// without one can never be re-offered (task 8.8(d)).
fn originating_wrapper_digest(input: &Value) -> Option<&str> {
    input
        .pointer("/resume_context/originating_wrapper_digest")
        .and_then(Value::as_str)
}

/// A declared composite digest in seat-record v5's grammar: exactly 64
/// lowercase hexadecimal characters. A `supported` DSH shape that declares
/// anything else is refused by the loader, and this is the same check at
/// the point of use.
fn recordable_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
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

/// How deep below `<codex home>/sessions` the thread record may sit.
/// Codex files a rollout under a dated `YYYY/MM/DD` path today; the
/// walk is bounded rather than pinned to that shape so a re-filing does
/// not silently stop reporting effort, and bounded rather than
/// unlimited so a large harness home cannot turn one turn into a full
/// filesystem scan.
const CODEX_THREAD_DEPTH: usize = 6;

/// The codex thread record, followed for the facts codex does NOT put on
/// the stream its adapter folds: the model and effort it applied, and —
/// since decision 0103 ruling 1(a) — the refusal an early exit left in
/// its `task_complete.error` or `error` row.
///
/// Decision 0032 already retains the locator that reaches this file, so
/// decision 0035 needed no new mechanism — only for something to open
/// it. The file is found by the thread id codex itself announced, never
/// by "the newest file" under the home: a concurrent seat's thread must
/// not be able to lend this one its effort.
///
/// TRUST BOUNDARY, weaker than claude's and the same as the dsh tail's.
/// This is an ordinary file in a directory the seat's own agent can write
/// to, and the driver publishes its relative path in the shared
/// transcript locator. An agent with filesystem tools can therefore
/// append lines this reader will believe. Since decision 0103 ruling
/// 1(a) that is not only telemetry: a `task_complete.error` or an `error`
/// row can become this invocation's typed pre-session refusal, whose
/// class can hold the provider's route for the reset it states. A forged
/// row can therefore make Brokkr wait; it executes nothing. The read is
/// correlated to this invocation — by the announced thread id, or by the
/// zero-event fallback's cwd and session start — and a successful
/// completion, a last message, a started turn or an item activity after
/// the error makes it a notice, never a refusal. That is accepted on the
/// same reasoning as dsh: an agent with the working tree is already
/// trusted, every value taken is bounded and nothing executable is
/// derived from any of it. A driver whose harness offers a real stdout
/// stream should use it rather than inherit this.
#[derive(Default)]
pub(crate) struct CodexThreadEcho<'a> {
    bindings: &'a [secret::BoundSecret],
    /// The sessions root and the thread id codex announced, held
    /// together because neither is ever known without the other.
    announced: Option<(std::path::PathBuf, Ident)>,
    path: Option<std::path::PathBuf>,
}

impl<'a> CodexThreadEcho<'a> {
    pub(crate) fn new(bindings: &'a [secret::BoundSecret]) -> Self {
        Self {
            bindings,
            ..Self::default()
        }
    }

    /// Remember the thread codex announced, and try the walk now. The
    /// id is held whether or not the file is there yet, because
    /// announcing a thread and filing its rollout are two writes and
    /// codex does not promise the order.
    pub(crate) fn locate(&mut self, home: &std::path::Path, thread_id: Ident) {
        let Some(thread_id) = Ident::for_rollout(thread_id) else {
            return;
        };
        self.announced = Some((home.join("sessions"), thread_id));
        self.resolve();
    }

    /// The walk, retried while it has not yet succeeded. Codex announces
    /// `thread.started` before it necessarily has the rollout on disk;
    /// resolving once and caching the miss would leave a codex seat
    /// saying `not reported` for its whole life — dsh's sentinel, on a
    /// harness that does echo its effort, which is exactly the
    /// distinction ruling 3 makes load-bearing.
    fn resolve(&mut self) {
        if self.path.is_some() {
            return;
        }
        let Some((sessions, thread_id)) = &self.announced else {
            return;
        };
        self.path = find_codex_thread(sessions, thread_id, CODEX_THREAD_DEPTH);
    }

    /// The model and effort the thread record LAST named, as one pair
    /// off one read. Codex writes a `turn_context` per turn, so
    /// re-reading here is what makes a thread that changed either of
    /// them mid-seat say so turn by turn.
    ///
    /// The model is here for the same reason the effort is: codex's
    /// `exec --json` stream does not carry it (0.153 puts only `usage`
    /// on `turn.completed`), and the value is sitting in the record
    /// decision 0032's locator already names. Reading it is not
    /// substituting our pin — this is codex's own echo of what served,
    /// which is exactly what decision 0031 ruling 1 asks the record to
    /// carry and what ruling 3 refuses to guess.
    pub(crate) fn echo(&mut self) -> (Option<String>, Option<String>) {
        self.resolve();
        let Some(body) = self
            .path
            .as_ref()
            .and_then(|path| std::fs::read_to_string(path).ok())
        else {
            return (None, None);
        };
        // The NEWEST record that names either names both: a rollout's
        // `turn_context` and its `thread_settings_applied` each carry
        // the model beside the effort, and nothing in between carries
        // one alone. Taking the pair off ONE record is what keeps the
        // two from being spliced together out of different turns, and
        // in every rollout codex actually writes that is what happens:
        // the walk stops at the first record it reaches.
        //
        // A field that record cannot ANSWER is the one exception, and it
        // has a single cause: the clamp above refused the value. That
        // clamp is ours, not codex's shape — `_high` is the case its own
        // doc names — so halting there would record `not reported` for a
        // level the thread spells plainly one record up, and would spell
        // it the same way as a harness that echoes nothing at all, which
        // is the distinction ruling 3 makes load-bearing. So a field the
        // anchor leaves empty keeps walking for the newest record that
        // can answer it. The pair still binds every field one record
        // answers; only a refusal splits it. A binding inside a value is
        // not a refusal: that record answered, so the field settles as
        // not reported there (decision 0114 D4).
        let mut model = None;
        let mut effort = None;
        for line in body.lines().rev() {
            if model.is_some() && effort.is_some() {
                break;
            }
            if !names_thread_settings(line) {
                continue;
            }
            let Ok(raw) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            let line = Row::new(&raw, self.bindings);
            if model.is_none() {
                model = model_in_thread(&line);
            }
            if effort.is_none() {
                effort = effort_in_thread(&line);
            }
        }
        (model.flatten(), effort.flatten())
    }

    /// The refusal the thread record's own error states, read on the way
    /// out of a process that ended before its first turn with no refusal
    /// on the stream. It is the same locator and the same bounded read as
    /// [`CodexThreadEcho::echo`]; a file that cannot be read, or that
    /// names no usage- or rate-limit error, answers nothing rather than
    /// guessing (decision 0053's boundary, decision 0103 ruling 1(a)).
    /// Correlation is the same on the announced path as the unannounced
    /// one: the header's own id must be the announced thread, its cwd must
    /// be this seat's, and its session start at or after this
    /// invocation's, so an announced foreign or older record is never
    /// read (decision 0035).
    pub(crate) fn refusal(
        &mut self,
        since_nanos: i128,
        workdir: &str,
        now: Option<&Now>,
    ) -> Option<PreSessionRefusal> {
        self.resolve();
        let path = self.path.as_ref()?;
        // `resolve` sets a path only from an announced thread, so there
        // is one here; a guard would be an unreachable branch.
        let (_, announced) = self
            .announced
            .as_ref()
            .expect("a resolved codex thread path has an announced thread");
        thread_header(path, Some(announced), workdir, since_nanos, self.bindings)?;
        let body = std::fs::read_to_string(path).ok()?;
        codex_thread_refusal(&body, Some(since_nanos), now, self.bindings)
    }

    /// The same read where the CLI never announced its thread, so the
    /// locator is empty. A zero-event exit still leaves its rollout under
    /// `CODEX_HOME/sessions`; exactly one file written since this
    /// invocation began is this invocation's, and more than one is
    /// ambiguous (a concurrent seat's thread), so it answers nothing
    /// rather than borrowing another seat's failure. Every candidate is
    /// correlated by its cwd and its session's start before either count
    /// is taken, so a singleton gets the same check (decision 0035).
    pub(crate) fn unannounced_refusal(
        &mut self,
        home: &std::path::Path,
        since_nanos: i128,
        workdir: &str,
        now: Option<&Now>,
    ) -> Option<PreSessionRefusal> {
        if self.announced.is_some() {
            return None;
        }
        refusal::codex_thread_refusal_since(
            &home.join("sessions"),
            since_nanos,
            workdir,
            now,
            CODEX_THREAD_DEPTH,
            self.bindings,
        )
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

/// The dsh usage keys, as `@deepseek-ai/dsh-llm`'s `TokenUsage` spells
/// them, paired with the journal's own names.
///
/// dsh's own counts are DISJOINT: a cache read is NOT part of
/// `inputTokens`. Verified by arithmetic against 0.1.0-rc.6 — a step
/// whose provider reported `prompt_tokens: 101` with `cached_tokens: 7`
/// was written to the transcript as `inputTokens: 94, cacheReadTokens:
/// 7`, and the next step's 103/21 as 82/21.
///
/// The journal's `input_tokens` is INCLUSIVE, because that is what the
/// key already meant everywhere else: codex reports `input_tokens:
/// 14830` beside `cached_input_tokens: 11264` (codex-cli 0.148.0, one
/// real `codex exec --json` turn), and `brokkr-view::session_tokens`
/// sums `input_tokens` and `output_tokens` *only*, documenting that a
/// cache read arrives inside the input count and adding it again would
/// double-count. So `DSH_INPUT_CACHE_READ` is folded back into the
/// input count below rather than leaving one journal key meaning one
/// thing for codex and another for dsh.
///
/// dsh 0.1.2-rc.1 (re-measured 2026-09-04, one real headless session)
/// adds `totalTokens`, `reasoningTokens` and a zero `cacheReadTokens` to
/// the same object. The total is a sum the journal never stores twice;
/// the reasoning count is decision 0035's `reasoning_output_tokens`, a
/// reported subset of `output_tokens`. Reported zeros stay out of the
/// record as the contract requires.
const DSH_USAGE: [(&str, &str); 4] = [
    (DSH_INPUT, "input_tokens"),
    ("/outputTokens", "output_tokens"),
    (DSH_INPUT_CACHE_READ, "cache_read_tokens"),
    ("/reasoningTokens", "reasoning_output_tokens"),
];

/// The dsh count that is a subset of the journal's `input_tokens` but a
/// sibling of dsh's own `inputTokens`.
const DSH_INPUT_CACHE_READ: &str = "/cacheReadTokens";
const DSH_INPUT: &str = "/inputTokens";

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

/// Whether a dsh row is this invocation's own work: a resumed session's
/// file holds its restored history beside the new work, and only events
/// past the owned pre-followup sequence are this invocation's (design D8;
/// task 9.6). The boundary exists only when a root was rejoined; a cold
/// launch carries none, so its file is read from its first event. The
/// fold and the refusal classifier ask here, so neither can read the
/// other's rows.
fn dsh_row_is_current(event: &Row<'_>, first_seq: Option<u64>) -> bool {
    first_seq.is_none_or(|first_seq| {
        event
            .unsigned_count("/seq")
            .is_none_or(|seq| seq > first_seq)
    })
}

#[derive(Clone, Copy)]
enum DshEvent {
    Session,
    Header,
    Message,
    Tool,
}

/// One dsh session-log line folded into bounded live telemetry.
///
/// dsh 0.1.0-rc.6's headless profile offers no machine-readable stdout
/// stream (unchanged in 0.1.2-rc.1, re-measured 2026-09-04: the same
/// launcher flags, and headless gained only "stream reasoning to
/// stderr", which `redact_dsh_reasoning` keeps out of the journal) —
/// verified against the installed binary: `dsh --help` lists
/// `-V/--profile/--patch/--dump-config/--dump-default-config` and the
/// `web`/`plugin` commands, none of them an output format, and `dsh
/// --profile headless --help` lists `-h` alone under "Answer one task,
/// print the final assistant message, and exit". The live signal is
/// therefore the JSONL transcript
/// `@deepseek-ai/dsh-session-persistence-jsonl` appends as the session
/// runs (observed growing 14 → 45 → 71 → 89 lines while the child was
/// still alive).
///
/// The log's first line is the immutable session header, which names the
/// session; every later line is one `SessionEvent`. One real session,
/// driven end to end through 0.1.0-rc.6 with a tool call in it, wrote:
///
/// ```text
/// session · permission/preset · sandbox/mode · approval/policy
/// agent/inbox/spliced · turn/start · step/start · user/message
/// request/header · request/context · assistant/chunk × 9
/// assistant/message · tool/call · tool/result · step/end
/// step/start · assistant/chunk × 5 · assistant/message · step/end
/// turn/end
/// ```
///
/// So an `assistant/message` is one assembled assistant *step*, not one
/// dsh turn: dsh authors its own coarser `data.turn`, and the two
/// messages above both carry `turn: 1` with `step: 1` and `step: 2`. A
/// headless seat answers one task, so dsh's own turn index never leaves
/// 1 and would report no progress at all. The step is the unit that
/// advances, and it is the same unit the claude fold counts — one
/// assembled assistant message per model response. It carries that
/// step's `usage` when the adapter reported accounting; a `tool/call`
/// names the tool the step asked for.
///
/// Privacy invariant, same as `fold_stream_event`: a turn index, a
/// ≤80-char tool name and token counts only — never message text,
/// reasoning, or tool arguments. dsh's `arguments` is the model's own
/// unparsed JSON string, so no target is derived from it at all.
fn fold_dsh_event(
    event: &Row<'_>,
    effort: &mut dsh_effort::Echo,
    first_seq: Option<u64>,
    turns: &mut u64,
    session_meta: &mut Map<String, Value>,
    emit: &mut impl FnMut(&Emitted),
) {
    if !dsh_row_is_current(event, first_seq) {
        return;
    }
    match event.kind(
        "/type",
        &[
            ("session", DshEvent::Session),
            ("request/header", DshEvent::Header),
            ("assistant/message", DshEvent::Message),
            ("tool/call", DshEvent::Tool),
        ],
    ) {
        // The retained directory is this driver's only locator.
        Some(DshEvent::Session) | None => {}
        Some(DshEvent::Header) => effort.header(event, session_meta),
        Some(DshEvent::Message) => {
            *turns += 1;
            session_meta.insert("num_turns".into(), Value::from(*turns));
            // The served model, from the harness's own record of the
            // response (`data.message.source.model`), never from the pin
            // (decision 0031): the last reported one becomes the seat's
            // served model, and a step that names none says so.
            let model = model_in_json(event);
            if let Some(model) = &model {
                session_meta.insert("model".into(), Value::String(model.clone()));
            }
            let mut checkpoint = Map::new();
            checkpoint.insert("turn".into(), Value::from(*turns));
            checkpoint.insert("harness".into(), Value::String("deepseek".into()));
            checkpoint.insert(
                "model".into(),
                Value::String(model.unwrap_or_else(|| MODEL_NOT_REPORTED.to_string())),
            );
            // The last level the header echoed, on this step as on
            // every other row (decision 0035 ruling 3).
            checkpoint.insert("effort".into(), Value::String(effort.shown(session_meta)));
            let usage = event.at("/data/usage");
            let count = |source: &str| usage.as_ref()?.unsigned_count(source);
            let cache_read = count(DSH_INPUT_CACHE_READ).unwrap_or(0);
            for (source, target) in DSH_USAGE {
                if let Some(mut value) = count(source).filter(|value| *value > 0) {
                    // The one place dsh's disjoint accounting is
                    // reconciled with the journal's inclusive
                    // `input_tokens` — see DSH_USAGE.
                    if source == DSH_INPUT {
                        value = value.saturating_add(cache_read);
                    }
                    checkpoint.insert(target.into(), Value::from(value));
                    add_usage(session_meta, target, value);
                }
            }
            emit(&Emitted::new(Step::SeatTurn, Value::Object(checkpoint)));
        }
        Some(DshEvent::Tool) => {
            let observation = read_dsh(event);
            if shown_tool(&observation).is_none() || *turns == 0 {
                return;
            }
            let model = session_meta
                .get("model")
                .and_then(Value::as_str)
                .unwrap_or(MODEL_NOT_REPORTED);
            let row = onto_row(
                observation,
                json!({
                    "turn": *turns,
                    "harness":"deepseek",
                    "model": model,
                    "effort": effort.shown(session_meta),
                }),
            );
            emit(&Emitted::new(Step::SeatTurn, row));
        }
    }
}

/// The fixed transcript filename the selected JSONL backend writes inside
/// each session-owned directory
/// (`<root>/--<cwd>--/<id>/session.v3.jsonl`).
///
/// The selected `0.1.5-rc.1` core sets `SESSION_FORMAT_VERSION = 3`, so
/// `sessionFormatLogFilename(3)` is `session.v3.jsonl`; the seat overlay
/// disables compression (`compression: none`), which changes only the
/// suffix, so the plaintext artifact keeps that generation name (design
/// D6; task 8.8(d)).
const DSH_TRANSCRIPT: &str = "session.v3.jsonl";

/// The generation name the previously shipped, plugin-free core wrote.
///
/// Admitting version three does NOT retire it. A shipped cold launch —
/// one the qualification gate disabled, or one whose composite did not
/// match the declared identity — still runs whatever core the host has
/// installed, and that core may be the one that writes this name. AS1
/// requires the shipped cold route to keep the telemetry it already had,
/// so discovery reads both generations while the strict warm admission
/// below keeps naming `DSH_TRANSCRIPT` alone.
const DSH_TRANSCRIPT_SHIPPED: &str = "session.jsonl";

/// The generation name a 0.2.0-rc.2 core writes under the overlay's
/// `compression: none` (`sessionFormatLogFilename(4)`). A cold launch on
/// a host whose installed core is that one tails it, so the seat's first
/// turn is journaled while it works rather than only with its finishing
/// row (#678; decision 0086 ruling 5). The strict warm admission
/// keeps naming `DSH_TRANSCRIPT` alone: no pin moves.
const DSH_TRANSCRIPT_V4: &str = "session.v4.jsonl";

/// Every generation, newest first: a session directory holds one of them
/// (or, after a migrating open, an older one beside the newest), so the
/// newest is asked first. A fixed name list, never a directory scan.
const DSH_TRANSCRIPT_NAMES: [&str; 3] = [DSH_TRANSCRIPT_V4, DSH_TRANSCRIPT, DSH_TRANSCRIPT_SHIPPED];

/// The existing transcript locator bound (Rust `chars`, not UTF-8 bytes),
/// repeated here so the DSH planner can validate an OFFERED locator and the
/// locator it plans before the shared `Transcript::record` clamp can turn
/// one address into another (design D6; task 8.8(d)).
const DSH_LOCATOR_LIMIT: usize = 80;

/// Bounded pre-spawn admission IO: one session header line, one stored
/// session file and one retained-root enumeration each have a finite
/// DSH-local budget, so a malformed store cannot force an unbounded
/// allocation before the provider starts (design D6; task 8.8(d)). A
/// truncated or over-budget boundary refuses the offer rather than
/// degrading to a zero or a partial maximum.
const DSH_HEADER_LIMIT: u64 = 4096;
const DSH_SESSION_FILE_LIMIT: u64 = 64 * 1024 * 1024;
const DSH_DIRECTORY_ENTRIES: usize = 4096;

/// The seat's own transcript under a per-seat root. NEVER "the newest
/// file": the root is fresh and belongs to this invocation alone, so no
/// directory scan can lose a race against a concurrent seat.
///
/// One root is not the same claim as one session, though. dsh's session
/// header carries a `delegationDepth`, so a session this seat delegates
/// writes a SECOND transcript under the same root, and `read_dir` yields
/// entries in whatever order the filesystem likes. The seat's own
/// session is therefore chosen by what its header says — depth 0 — and
/// not by which entry happened to come back first.
fn find_dsh_transcript(root: &std::path::Path) -> Option<std::path::PathBuf> {
    for project in std::fs::read_dir(root).ok()?.flatten() {
        for session in std::fs::read_dir(project.path())
            .into_iter()
            .flatten()
            .flatten()
        {
            for name in DSH_TRANSCRIPT_NAMES {
                let candidate = session.path().join(name);
                if names_the_seats_own_session(&candidate) {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

/// Whether a transcript's first line is the header of the session this
/// seat booted, rather than one it delegated.
///
/// A file whose header has not landed yet — dsh creates it before its
/// first append, and a half-written line is not JSON — is not the answer
/// *yet*: the poll loop simply asks again on its next pass, which is the
/// same discipline as a root that does not exist at boot.
fn names_the_seats_own_session(candidate: &std::path::Path) -> bool {
    let Ok(file) = std::fs::File::open(candidate) else {
        return false;
    };
    let mut header = String::new();
    if std::io::BufReader::new(file)
        .read_line(&mut header)
        .is_err()
    {
        return false;
    }
    let Ok(event) = serde_json::from_str::<Value>(&header) else {
        return false;
    };
    let row = Row::new(&event, &[]);
    row.is("/type", "session") && row.unsigned_count("/delegationDepth").unwrap_or(0) == 0
}

/// What the driver has read of the growing transcript so far: the open
/// handle and the bytes after its last complete line.
#[derive(Default)]
struct DshTail {
    file: Option<std::fs::File>,
    pending: Vec<u8>,
    effort: dsh_effort::Echo,
}

/// The dsh transcript fold's per-invocation state as one parameter
/// object: where the transcript is read from, how far it has been read,
/// the turn count and session metadata it fills, the secrets it masks,
/// and the invocation's probe bound (decision 0103 ruling 4(a)).
struct DshFold<'a> {
    tail: &'a mut DshTail,
    root: &'a std::path::Path,
    first_seq: Option<u64>,
    turns: &'a mut u64,
    session_meta: &'a mut Map<String, Value>,
    bindings: &'a [secret::BoundSecret],
    probe: &'a mut ProbeAnswer,
}

impl<'a> DshFold<'a> {
    fn new(
        tail: &'a mut DshTail,
        root: &'a std::path::Path,
        first_seq: Option<u64>,
        turns: &'a mut u64,
        session_meta: &'a mut Map<String, Value>,
        bindings: &'a [secret::BoundSecret],
        probe: &'a mut ProbeAnswer,
    ) -> Self {
        Self {
            tail,
            root,
            first_seq,
            turns,
            session_meta,
            bindings,
            probe,
        }
    }
}

impl DshFold<'_> {
    /// Fold whatever the child has appended since the last pass. Called
    /// while the process still runs, so a partly-written last line stays in
    /// `pending` until its newline arrives; a line that is not JSON is
    /// noise, dropped, never repaired (decision 0001).
    ///
    /// TRUST BOUNDARY, and it is weaker than claude's. Claude's stream-json
    /// arrives on a pipe only the child holds; this is an ordinary file in a
    /// directory the seat's own agent can write to, and the driver publishes
    /// its relative path in the shared transcript locator. An agent with
    /// filesystem tools can therefore append lines this fold will believe —
    /// a forged session header can make it follow the wrong file below that
    /// seat-owned root, and forged `assistant/message` lines can inflate the
    /// turn and token counts. That is accepted, not overlooked: such an
    /// agent is already trusted with the working tree, the fold clamps every
    /// value it takes (≤80-char tool names and u64 counts) and derives
    /// nothing executable from any of them. One thing here is NOT only
    /// telemetry: since decision 0103 ruling 1(a), a `turn/end` error
    /// before the first turn is this invocation's typed pre-session
    /// refusal, and its class can hold the provider's route for the reset
    /// it states, bounded by the declared maximum. A forged row can
    /// therefore make Brokkr wait; it cannot execute anything, and it
    /// still binds to this invocation's sequence and first turn. That is
    /// accepted on the same reasoning — an agent with the working tree is
    /// already trusted — but it is control data, not telemetry. A driver
    /// whose harness offers a real stdout stream should use it rather
    /// than inherit this.
    ///
    /// The probe bound (decision 0103 ruling 4(a)): an `assistant/message`
    /// is dsh's model-output answer, and the first one is admitted while a
    /// later one is not.
    ///
    /// A `turn/end` naming an error before the first `assistant/message`
    /// is dsh's pre-session refusal (decision 0053), typed from the row's
    /// machine fields by `dsh_refusal` and returned to the caller to latch.
    fn drain(&mut self, emit: &mut impl FnMut(&Emitted)) -> Option<PreSessionRefusal> {
        if self.tail.file.is_none() {
            self.tail.file =
                find_dsh_transcript(self.root).and_then(|path| std::fs::File::open(path).ok());
        }
        let file = self.tail.file.as_mut()?;
        let mut chunk = Vec::new();
        let _ = file.read_to_end(&mut chunk);
        self.tail.pending.extend_from_slice(&chunk);
        let mut refusal = None;
        while let Some(index) = self.tail.pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.tail.pending.drain(..=index).collect();
            let Ok(event) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            let row = Row::new(&event, self.bindings);
            let answer_event = self.probe.answers(AdapterKind::Dsh, &row);
            let row_refusal = if *self.turns == 0 && dsh_row_is_current(&row, self.first_seq) {
                Driver::of(AdapterKind::Dsh).classify_refusal(&row)
            } else {
                None
            };
            let mut emitted: Vec<Value> = Vec::new();
            let mut capture = |data: &Emitted| {
                if answer_event {
                    emitted.push(data.row.clone());
                }
                emit(data);
            };
            let input = FoldInput {
                row: &row,
                refusal: row_refusal,
                identity: None,
            };
            let ended = input.fold(|row, _| {
                fold_dsh_event(
                    row,
                    &mut self.tail.effort,
                    self.first_seq,
                    self.turns,
                    self.session_meta,
                    &mut capture,
                );
                None
            });
            refusal = refusal.or(ended);
            self.probe.admit(answer_event, &emitted);
        }
        refusal
    }
}

/// How long the poll loop idles between passes over a running seat's
/// transcript.
const DSH_POLL_IDLE: std::time::Duration = std::time::Duration::from_millis(25);

/// Carry a running seat to its exit code: sample the child's state, then
/// drain whatever it has appended. Exit is sampled BEFORE the drain, so
/// the pass that follows the last one reads a settled file — nothing the
/// child wrote can be missed by the driver losing a race with its own
/// child's exit.
///
/// A `wait` that ERRORS is terminal, never "not finished yet". Folding
/// that error back into the loop is exactly how a seat goes silent
/// forever: a persistent `waitpid` failure — ECHILD, if anything in the
/// process reaps children out from under this one — would spin here at
/// `DSH_POLL_IDLE` with no result, no error and no exit, which is the
/// invisible seat this whole driver change exists to end. The buffered
/// path this loop replaced surfaced such a failure as `agent CLI did not
/// conclude`; so does this one.
/// `drain` returns whether the probe admitted its first answer, in which
/// case the harness is stopped at once and the answer's exit code stands
/// (decision 0103 ruling 4(a)); no later pass can admit a second.
fn poll_until_exit(
    child: &mut Spawned,
    mut wait: impl FnMut(&mut Spawned) -> std::io::Result<Option<i32>>,
    mut drain: impl FnMut() -> bool,
) -> Result<i32, String> {
    loop {
        let finished = io_context(wait(child), stream_turn::UNCONCLUDED)?;
        if drain() {
            return Ok(lost::exit_code(conclude_harness(child)?));
        }
        if let Some(code) = finished {
            return Ok(code);
        }
        std::thread::sleep(DSH_POLL_IDLE);
    }
}

fn stage_prompt_with<Create, WritePrompt>(
    prompt: &str,
    create: Create,
    write_prompt: WritePrompt,
) -> Result<tempfile::NamedTempFile, String>
where
    Create: FnOnce() -> std::io::Result<tempfile::NamedTempFile>,
    WritePrompt: FnOnce(&mut tempfile::NamedTempFile, &[u8]) -> std::io::Result<()>,
{
    let mut file = io_context(create(), "could not stage the prompt")?;
    io_context(
        write_prompt(&mut file, prompt.as_bytes()),
        "could not stage the prompt",
    )?;
    Ok(file)
}

fn stage_prompt(prompt: &str) -> Result<tempfile::NamedTempFile, String> {
    stage_prompt_with(
        prompt,
        || {
            tempfile::Builder::new()
                .prefix("forge-prompt-")
                .suffix(".md")
                .tempfile()
        },
        |file, bytes| file.write_all(bytes),
    )
}

/// `codex exec` takes no effort FLAG: the level is a configuration key
/// (`model_reasoning_effort`, verified against codex-cli 0.153.0, whose
/// own error names the vocabulary), and `-c key=value` is the channel
/// for one. So the adapter data says `effort_flag: "--effort"` — the
/// pinning grammar every provider shares, and decision 0035's own
/// spelling — and this driver is where `--effort <level>` becomes the
/// override codex actually reads. The pair is the analogue of the dsh
/// arm's `--model` → overlay translation, for the same reason.
pub(crate) fn codex_effort_config(effort: &str) -> String {
    format!("model_reasoning_effort=\"{effort}\"")
}

/// The seat's pinned effort, taken out of its own passthrough. Shared,
/// because `--effort <level>` is the pinning grammar every provider's
/// adapter data declares (decision 0035 ruling 5) while only one built-in
/// takes it as a flag under that name: `claude --effort <level>` is
/// native (verified against the installed CLI, which names its levels
/// low, medium, high, xhigh, max), so the claude arm passes the pin
/// straight through and never calls this. The arms whose harness spells
/// it differently split it out here first.
///
/// A flag with nothing after it, or a level that is not one bounded
/// word, stays in the argv, so the harness refuses it loudly rather
/// than this adapter dropping a pin in silence.
pub(crate) fn split_effort(extra: &[String]) -> (Option<String>, Vec<String>) {
    split_effort_as("codex", extra)
}

/// [`split_effort`] under `harness`'s grammar: DSH reads its own.
pub(crate) fn split_effort_as(harness: &str, extra: &[String]) -> (Option<String>, Vec<String>) {
    let (effort, kept) = effort_split_as(harness, extra);
    (effort.map(|(level, _)| level), picked(extra, &kept))
}

/// The seat's argv as its harness's grammar places it (rebuild unit 13;
/// design D6): the ONE parse the selector, extraction and resume readers
/// below share, so a value such as the word `resume` after `--image` is
/// never re-read as an option or a subcommand. `None` where the argv does
/// not parse whole — a by-hand driver's option the grammar does not model,
/// a dangling value or a doubled option — and there no token can be told
/// from a value, so each reader keeps its conservative reading by
/// spelling, which only refuses or declines. An engine launch parses every
/// origin and refuses what does not parse before it composes (decision
/// 0066 ruling 6).
pub(crate) fn placed(
    harness: &str,
    argv: &[String],
) -> Option<crate::native_controls::grammar::Command> {
    crate::native_controls::grammar::parse(harness, argv).and_then(Result::ok)
}

/// Whether `node` carries its value attached to a short option, `-nVALUE`,
/// rather than split or after `=`. The readers before rebuild unit 13 read
/// no attached spelling as a class or an admitted flag, and eligibility
/// stays exactly theirs.
pub(crate) fn attached(argv: &[String], node: &crate::native_controls::grammar::Node) -> bool {
    node.joined && !argv[node.at].starts_with(&format!("{}=", node.spelling))
}

/// [`split_effort`] by position: the level with the index of the part that
/// carried it, and the indices of the parts that pass through, so the
/// final judgment can name the origin of every part it reads (rebuild unit
/// 5d-fix-c2).
fn effort_split(extra: &[String]) -> (Option<(String, usize)>, Vec<usize>) {
    effort_split_as("codex", extra)
}

/// [`effort_split`] under `harness`'s grammar. Where the argv parses, the
/// pin is its one `--effort` node, read as that node's value and never by
/// scanning for the spelling (rebuild unit 13).
fn effort_split_as(harness: &str, extra: &[String]) -> (Option<(String, usize)>, Vec<usize>) {
    if let Some(command) = placed(harness, extra) {
        let pin = command
            .nodes
            .iter()
            .filter(|node| node.name() == "--effort")
            .find_map(|node| effort_token(&node.values[0]).map(|level| (level, node)));
        let taken = pin
            .as_ref()
            .map_or(0..0, |(_, node)| node.at..node.at + node.tokens);
        let kept = (0..extra.len()).filter(|at| !taken.contains(at)).collect();
        return (pin.map(|(level, node)| (level, node.at)), kept);
    }
    let mut effort = None;
    let mut kept = Vec::with_capacity(extra.len());
    let mut at = 0;
    while at < extra.len() {
        let part = &extra[at];
        // `--effort <level>` and `--effort=<level>`: the value is
        // whichever spelling carried it, and a bare `--effort` at the
        // end of the argv carries none. Only a value that arrived as its
        // OWN argv part is a second part; an `--effort=…` spelling
        // carries its level inside its one part.
        let (level, width) = match part.strip_prefix("--effort=") {
            Some(value) => (Some(value.to_string()), 1),
            None if part == "--effort" => match extra.get(at + 1) {
                Some(value) => (Some(value.clone()), 2),
                None => (None, 1),
            },
            None => (None, 1),
        };
        match level.as_deref().and_then(effort_token) {
            Some(level) if effort.is_none() => effort = Some((level, at)),
            _ => kept.extend(at..at + width),
        }
        at += width;
    }
    (effort, kept)
}

/// The parts of `argv` at `kept`, in order.
fn picked(argv: &[String], kept: &[usize]) -> Vec<String> {
    kept.iter().map(|&at| argv[at].clone()).collect()
}

/// The seat's declared sandbox class, taken out of its own passthrough.
/// `codex exec resume` accepts neither `-C/--cd` nor `-s/--sandbox`
/// (verified: `codex exec resume --help`, codex-cli 0.148.0), so the
/// class has to leave the argv here and go back in as
/// `-c sandbox_mode="<class>"`. A flag with nothing after it declares
/// nothing, and the resume refuses itself rather than inventing a class.
pub(crate) fn split_codex_sandbox(extra: &[String]) -> (Option<String>, Vec<String>) {
    let (class, kept) = sandbox_split(extra);
    (class, picked(extra, &kept))
}

/// [`split_codex_sandbox`] by position: the class, and the indices of the
/// parts that pass through (rebuild unit 5d-fix-c2). Where the argv parses,
/// the class is its one `--sandbox` node written `--sandbox CLASS`,
/// `--sandbox=CLASS` or `-s CLASS` (rebuild unit 13); a short `-s=CLASS` or
/// `-sCLASS` stays in the passthrough, as it always has.
fn sandbox_split(extra: &[String]) -> (Option<String>, Vec<usize>) {
    if let Some(command) = placed("codex", extra) {
        let node = command.nodes.iter().find(|node| {
            node.name() == "--sandbox" && (!node.joined || node.spelling.starts_with("--"))
        });
        let taken = node.map_or(0..0, |node| node.at..node.at + node.tokens);
        let kept = (0..extra.len()).filter(|at| !taken.contains(at)).collect();
        return (node.map(|node| node.values[0].clone()), kept);
    }
    let mut class = None;
    let mut kept = Vec::with_capacity(extra.len());
    let mut at = 0;
    while at < extra.len() {
        let part = &extra[at];
        if let Some(value) = part.strip_prefix("--sandbox=") {
            class = Some(value.to_string());
        } else if part == "--sandbox" || part == "-s" {
            match extra.get(at + 1) {
                Some(value) => {
                    class = Some(value.clone());
                    at += 1;
                }
                None => kept.push(at),
            }
        } else {
            kept.push(at);
        }
        at += 1;
    }
    (class, kept)
}

/// What the engine's plan composes one provider's launch into: the seat's
/// argv with every consumed control folded in, and the managed argv that is
/// appended last (decision 0066 rulings 1 to 4). A driver run by hand
/// carries no plan, and its argv is the operator's own, untouched.
///
/// An engine launch is judged part by part: the provenance the engine
/// recorded must reassemble the argv actually handed over; the AUTHORED
/// part may not contend with a managed native control, nor configure a
/// capability server; and the plan must be ready for this provider and
/// carry only representations its launch consumes.
pub(crate) fn composed_launch(
    provider: &str,
    extra: &[String],
    input: &Value,
) -> Result<crate::native_controls::Composed, String> {
    composed_launch_with_overlay(provider, extra, input).map(|(argv, _)| argv)
}

pub(crate) fn composed_launch_with_overlay(
    provider: &str,
    extra: &[String],
    input: &Value,
) -> Result<
    (
        crate::native_controls::Composed,
        Option<crate::native_controls::dsh::Web>,
    ),
    String,
> {
    use crate::native_controls as controls;
    let Some(plan) = controls::managed(input)? else {
        return Ok((
            controls::Composed {
                extra: extra.to_vec(),
                managed: Vec::new(),
            },
            None,
        ));
    };
    controls::verified_role(input)?;
    let (authored, fragment) = controls::launch_arguments(input, extra)?;
    // The authored part is parsed against the harness's grammar before it
    // is judged, at this boundary exactly as at compile: one parser, so a
    // spelling admitted here cannot be one the compiler read differently
    // (decision 0066 ruling 6).
    let conflict = controls::authored_conflict(provider, &authored, &plan.guards)
        .map_err(|refusal| refusal.at_launch(input))?;
    if let Some(conflict) = conflict {
        return Err(controls::conflict_refusal(input, &conflict));
    }
    controls::compose_launch(provider, &authored, &fragment, &plan)
        .map_err(|refusal| refusal.at_launch(input))
}

/// The complete serving command one built-in driver spawns for a composed
/// launch and the engine's serving choices (rebuild unit 13-fix-c, R4),
/// built by the builders the drivers themselves call — [`claude_serving`],
/// [`codex_cold`] and [`codex_rejoin`], [`dsh_command`] and
/// the prompt it ends with — so the command [`check_final`] rebuilds is the
/// command the driver spawns. `Err` is the fixed reason no command is
/// served: a choice the harness's shape has no place for, or the token a
/// rejoin is declined by.
///
/// The harness is its [`ServingShape`], so a harness no driver builds a
/// command for has no value to ask with (operator ruling of 2026-09-30,
/// unit 26c). A claude command is built from the whole composition, its
/// managed part behind its extras as [`check_final`] reads it: the claude
/// composition leaves that part empty, and one that did not would depart
/// from the command the driver spawned.
pub(crate) fn serving_command(
    shape: ServingShape,
    serving: &crate::native_controls::Serving<'_>,
    composed: &crate::native_controls::Composed,
) -> Result<Vec<String>, &'static str> {
    let program = serving.program;
    let dsh_only = serving.overlay.is_some() || serving.stream || serving.prompt.is_some();
    match shape {
        ServingShape::Claude | ServingShape::Codex if dsh_only => Err(
            "a staged overlay, a stream shape or a prompt argument, which only a dsh command \
             carries, while this harness reads its prompt on stdin",
        ),
        ServingShape::Claude => Ok(claude_serving(
            program,
            &[composed.extra.as_slice(), &composed.managed].concat(),
            serving.session,
        )),
        ServingShape::Codex => match serving.session {
            None => Ok(codex_cold(
                program,
                &composed.extra,
                serving.workdir,
                serving.store,
                &composed.managed,
            )),
            Some(session) => codex_rejoin(
                program,
                &composed.extra,
                serving.workdir,
                serving.store,
                &composed.managed,
                session,
            )
            .map(|(command, _)| command)
            .map_err(|token| match token {
                "sandbox-unavailable" => "a rejoin its driver declines, no class to re-impose",
                "unsupported-sandbox" => "a rejoin its driver declines, an unsupported class",
                _ => "a rejoin its driver declines, an argument a rejoin cannot carry",
            }),
        },
        ServingShape::Dsh => {
            let (Some(overlay), Some(prompt)) = (serving.overlay, serving.prompt) else {
                return Err("no staged overlay or no prompt, which every dsh command carries");
            };
            if serving.session.is_some() && !serving.stream {
                return Err("a rejoin without the stream reading a dsh rejoin is spawned under");
            }
            let mut command = dsh_command(program, overlay, serving.stream, serving.session);
            command.push(prompt.to_string());
            Ok(command)
        }
        ServingShape::Qoder => Err("a qoder command, which no modelled grammar reads back"),
        ServingShape::Agy => Err("an agy command, which no modelled grammar reads back"),
    }
}

/// A DSH session id in the grammar the pinned plugin mints
/// (`session-<uuid>`) and seat-record v5 admits. Anything else is refused
/// rather than passed as a `--session` value that could read as a flag.
fn plain_dsh_session_id(id: &str) -> bool {
    recordable_session_id(id)
}

struct DshStoredId {
    ident: Ident,
    #[cfg(test)]
    display: String,
}

type DshCensus = Vec<(DshStoredId, std::path::PathBuf)>;

/// What one stored `session.v3.jsonl`'s first line states. `None` is unsafe
/// evidence — absent, unreadable, truncated, over budget, non-JSON, not a
/// session header at all, or a depth-zero header with no string id — and
/// declines the whole admission rather than being skipped in favour of a
/// convenient match (design D6; task 8.8(d)).
enum DshStoredSession {
    /// A complete header a delegated child wrote under the owned root.
    Delegated,
    /// A complete depth-zero header naming its own session id.
    DepthZero(DshStoredId),
}

/// Classify a transcript's first line. The line must be complete within a
/// finite budget: a prefix cut at the budget, or a valid JSON prefix
/// padded to the budget and followed by further bytes, is not a header
/// (task 8.8(d)).
fn dsh_stored_session(candidate: &std::path::Path) -> Option<DshStoredSession> {
    dsh_stored_session_with(candidate, DSH_HEADER_LIMIT)
}

/// `dsh_stored_session` over an injected line budget, so the admission
/// bound is reachable from a test without a 4 KiB file.
fn dsh_stored_session_with(candidate: &std::path::Path, budget: u64) -> Option<DshStoredSession> {
    let file = std::fs::File::open(candidate).ok()?;
    let mut reader = std::io::BufReader::new(file);
    let mut header = Vec::new();
    let read = reader
        .by_ref()
        .take(budget)
        .read_until(b'\n', &mut header)
        .ok()?;
    // A newline within the budget is the only complete line: `read_until`
    // stops at the budget without it, so a longer or padded row cannot
    // present its prefix as the whole header.
    if read == 0 || header.last() != Some(&b'\n') {
        return None;
    }
    let event = serde_json::from_slice::<Value>(&header).ok()?;
    let row = Row::new(&event, &[]);
    if !row.is("/type", "session") {
        return None;
    }
    // Malformed depth is not a depth-zero header (design D6; task 8.8(d)).
    if row.unsigned_count("/delegationDepth")? != 0 {
        return Some(DshStoredSession::Delegated);
    }
    row.ident("/id").map(|ident| {
        DshStoredSession::DepthZero(DshStoredId {
            ident,
            #[cfg(test)]
            display: row.text("/id").expect("the id was read as a string"),
        })
    })
}

/// The one stored depth-zero session file under a retained root whose
/// header names `expected`, or a refusal. Exactly one candidate is
/// required: a missing or ambiguous set is unreadable rather than resolved
/// to a substitute. Each project/session directory and the selected
/// `session.v3.jsonl` is canonicalized and required to stay inside the
/// retained root, and the whole walk is charged against a finite
/// enumeration budget. A directory, file or header that cannot be admitted
/// fails the whole selection rather than being skipped for a convenient
/// match: an escaping symlink, an unreadable candidate or an
/// invalid/truncated header cannot supply the one valid depth-zero header
/// (design D6; task 8.8(d)).
fn dsh_session_file(root: &std::path::Path, expected: &str) -> Result<std::path::PathBuf, String> {
    dsh_session_file_with(root, expected, DSH_DIRECTORY_ENTRIES)
}

/// One directory's entries as `std::fs::read_dir` yields them, in a shape a
/// test can substitute a failing iterator for. The real reader stays the
/// production read.
type SessionDirEntries = Box<dyn Iterator<Item = std::io::Result<std::fs::DirEntry>>>;

fn read_session_dir(path: &std::path::Path) -> std::io::Result<SessionDirEntries> {
    Ok(Box::new(std::fs::read_dir(path)?))
}

/// `dsh_session_file` over an injected enumeration budget, so the finite
/// bound is reachable from a test with a handful of entries.
fn dsh_session_file_with(
    root: &std::path::Path,
    expected: &str,
    budget: usize,
) -> Result<std::path::PathBuf, String> {
    dsh_session_file_reading(root, expected, budget, &read_session_dir)
}

/// `dsh_session_file_with` over an injected directory reader, so the
/// per-entry iterator error arms are reachable from a test without a
/// filesystem that fails mid-enumeration.
fn dsh_session_file_reading(
    root: &std::path::Path,
    expected: &str,
    budget: usize,
    read_dir: &dyn Fn(&std::path::Path) -> std::io::Result<SessionDirEntries>,
) -> Result<std::path::PathBuf, String> {
    let mut matches: Vec<std::path::PathBuf> =
        dsh_depth_zero_sessions_reading(root, budget, read_dir)?
            .into_iter()
            .filter(|(id, _)| id.ident.is_offered(expected))
            .map(|(_, candidate)| candidate)
            .collect();
    match matches.len() {
        0 => Err("dsh driver: no stored depth-zero session names the offered id".to_string()),
        1 => Ok(matches.remove(0)),
        _ => Err("dsh driver: more than one stored session names the offered id".to_string()),
    }
}

/// Every stored depth-zero session under a retained root, as `(id, file)`
/// pairs in enumeration order.
///
/// This is the one walk: `dsh_session_file_reading` filters it for the
/// offered id, and Pass C's launch confirmation counts its `(id, file)`
/// occurrences against the ones the store held before the child spawned,
/// so a plugin that opened a FRESH sibling session instead of rejoining
/// the offered one is visible as an entry that was not there before —
/// even when it reuses an id the store already held at another address
/// (task 8.8(d); design D6/D7). Every occurrence is reported, repeated ids
/// and repeated canonical addresses included. Every containment, budget and header rule below is the
/// admission's own: a directory, file or header that cannot be admitted
/// fails the whole walk rather than being skipped for a convenient match.
fn dsh_depth_zero_sessions_reading(
    root: &std::path::Path,
    budget: usize,
    read_dir: &dyn Fn(&std::path::Path) -> std::io::Result<SessionDirEntries>,
) -> Result<DshCensus, String> {
    let root = std::fs::canonicalize(root)
        .map_err(|_| "dsh driver: the retained root is unreadable".to_string())?;
    let mut found = Vec::new();
    let mut visited = 0usize;
    let charge = |visited: &mut usize| -> Result<(), String> {
        *visited += 1;
        if *visited > budget {
            return Err("dsh driver: the retained root exceeds its enumeration budget".to_string());
        }
        Ok(())
    };
    let projects =
        read_dir(&root).map_err(|_| "dsh driver: the retained root is unreadable".to_string())?;
    for project in projects {
        let project =
            project.map_err(|_| "dsh driver: the retained root is unreadable".to_string())?;
        charge(&mut visited)?;
        let project_dir = std::fs::canonicalize(project.path())
            .map_err(|_| "dsh driver: a retained project path is unreadable".to_string())?;
        if !project_dir.starts_with(&root) {
            return Err("dsh driver: a retained project path escapes the owned root".to_string());
        }
        if !project_dir.is_dir() {
            return Err("dsh driver: a retained project path is not a directory".to_string());
        }
        let sessions = read_dir(&project_dir)
            .map_err(|_| "dsh driver: the retained root is unreadable".to_string())?;
        for session in sessions {
            let session =
                session.map_err(|_| "dsh driver: the retained root is unreadable".to_string())?;
            charge(&mut visited)?;
            let session_dir = std::fs::canonicalize(session.path())
                .map_err(|_| "dsh driver: a retained session path is unreadable".to_string())?;
            if !session_dir.starts_with(&root) {
                return Err(
                    "dsh driver: a retained session path escapes the owned root".to_string()
                );
            }
            if !session_dir.is_dir() {
                return Err("dsh driver: a retained session path is not a directory".to_string());
            }
            let candidate = std::fs::canonicalize(session_dir.join(DSH_TRANSCRIPT))
                .map_err(|_| "dsh driver: the stored session file is unreadable".to_string())?;
            if !candidate.starts_with(&root) {
                return Err(
                    "dsh driver: the stored session file escapes the owned root".to_string()
                );
            }
            if !candidate.is_file() {
                return Err("dsh driver: the stored session file is not a regular file".to_string());
            }
            match dsh_stored_session(&candidate) {
                None => {
                    return Err("dsh driver: a retained session header is unreadable".to_string())
                }
                Some(DshStoredSession::Delegated) => {}
                Some(DshStoredSession::DepthZero(id)) => found.push((id, candidate)),
            }
        }
    }
    Ok(found)
}

/// Every stored depth-zero session under a retained root, read through
/// production's own directory reader and enumeration budget.
fn dsh_depth_zero_sessions(root: &std::path::Path) -> Result<DshCensus, String> {
    dsh_depth_zero_sessions_reading(root, DSH_DIRECTORY_ENTRIES, &read_session_dir)
}

/// The highest sequence number stored in a session file — the owned
/// pre-followup boundary a warm invocation folds past — or `None` when the
/// file cannot be read inside the finite admission budget. An unreadable,
/// over-budget, truncated or malformed row refuses the offer rather than
/// guessing a baseline; a truncated boundary is never a zero or a
/// partial-prefix maximum (design D8; task 8.8(d)).
///
/// The first row is the header, read inside the header budget; every later
/// row is one whole serialized provider event, so it gets the file-sized
/// event budget instead. A normal user message or tool result serializes
/// into ONE row and easily exceeds a header-sized line while staying far
/// below the file budget, so the event rows must not be cut at the header
/// bound (design D6; task 8.8(d)).
fn dsh_session_last_seq(path: &std::path::Path) -> Option<u64> {
    dsh_session_last_seq_with(path, DSH_SESSION_FILE_LIMIT)
}

/// `dsh_session_last_seq` over an injected event budget, so an over-budget
/// event row is reachable from a test without a 64 MiB file.
fn dsh_session_last_seq_with(path: &std::path::Path, event_budget: u64) -> Option<u64> {
    let file = std::fs::File::open(path).ok()?;
    if file.metadata().ok()?.len() > DSH_SESSION_FILE_LIMIT {
        return None;
    }
    let mut reader = std::io::BufReader::new(file);
    let mut last = 0u64;
    let mut line = Vec::new();
    // The header is the first row and stays inside the header budget;
    // every row after it is a whole event bounded by the file budget.
    let mut budget = DSH_HEADER_LIMIT;
    let mut first = true;
    loop {
        line.clear();
        let read = reader
            .by_ref()
            .take(budget)
            .read_until(b'\n', &mut line)
            .ok()?;
        if read == 0 {
            break;
        }
        // Complete, newline-terminated rows only: a row cut at the budget
        // or a half-written final row is truncated evidence, not a row to
        // skip past while reporting a lower maximum.
        if line.last() != Some(&b'\n') {
            return None;
        }
        let event = serde_json::from_slice::<Value>(&line).ok()?;
        let row = Row::new(&event, &[]);
        if first {
            // The header names the session and carries no `seq`; it is not
            // part of the current-work boundary.
            if !row.is("/type", "session") {
                return None;
            }
            first = false;
            budget = event_budget;
            continue;
        }
        // A complete row that is not an event carrying a non-negative
        // integer sequence is malformed storage, not a row to skip:
        // skipping it would report a lower maximum as if the boundary were
        // complete (design D6; task 8.8(d)).
        let seq = row.unsigned_count("/seq")?;
        last = last.max(seq);
    }
    Some(last)
}

/// Resolve one owned DSH persistence locator beneath the admitted home.
/// The locator is a bounded relative path; an absolute path, a `..`
/// component, a symlink escape or a locator over the 80-character bound is
/// refused, and the resolved directory must hold exactly one depth-zero
/// session header naming the offered id (task 8.8(d)).
///
/// The returned root keeps the caller's admitted-home spelling (rather
/// than the canonical target) so the planned locator can be recomputed
/// from the same address without a lossy conversion: a symlinked spelling
/// of the same canonical home is equivalent, and the canonical containment
/// check is what rejects an escape.
/// The address this launch will RECORD, bounded before anything is
/// staged (task 8.8(d); design D6).
///
/// Held apart from the planner on purpose. In the planner the two paths
/// that reach it cannot breach the bound — an offered root was already
/// bounded by `resolve_dsh_root`, and a fresh root is short and
/// separator-free by construction — so the refusal is a restatement
/// there and no commission could exercise it. The rule is still a rule:
/// what `Transcript::record` will clamp is the RESOLVED root's address,
/// not the offered string, and those are the same only while every
/// producer of a root keeps them so. Stating it once, here, keeps the
/// requirement enforced at the one place the planner reads a locator and
/// leaves it answerable to a test.
fn planned_dsh_locator(transcript: &Transcript, root: &std::path::Path) -> Result<String, String> {
    let locator = transcript.locator_under_home(root)?;
    if locator.is_empty() || locator.chars().count() > DSH_LOCATOR_LIMIT {
        return Err(
            "dsh driver: the planned dsh locator is outside the admitted bound".to_string(),
        );
    }
    Ok(locator)
}

fn resolve_dsh_root(
    home: &std::path::Path,
    locator: &str,
    expected: &str,
) -> Result<std::path::PathBuf, String> {
    if locator.is_empty() {
        return Err("dsh driver: the owned target carries no persistence locator".into());
    }
    if locator.chars().count() > DSH_LOCATOR_LIMIT {
        return Err("dsh driver: the owned persistence locator exceeds the admitted bound".into());
    }
    let relative = std::path::Path::new(locator);
    if relative.is_absolute() {
        return Err(
            "dsh driver: the owned persistence locator is not a bounded relative path".into(),
        );
    }
    for component in relative.components() {
        // `Transcript::locator_under_home` rewrites `\` to `/` for every
        // transcript producer; on Unix a literal backslash is an ordinary
        // filename byte, so a locator whose component carries one would be
        // *recorded* as a different address than the one admitted here.
        // Refuse it rather than let the shared clamp turn one owned address
        // into another (task 8.8(d); design D6).
        match component {
            std::path::Component::Normal(name) if !name.to_string_lossy().contains('\\') => {}
            _ => {
                return Err(
                    "dsh driver: the owned persistence locator is not a bounded, round-tripping \
                     relative path"
                        .into(),
                )
            }
        }
    }
    let canonical_home = std::fs::canonicalize(home)
        .map_err(|_| "dsh driver: the admitted dsh home is unreadable".to_string())?;
    let resolved = std::fs::canonicalize(canonical_home.join(relative))
        .map_err(|_| "dsh driver: the owned persistence locator does not resolve".to_string())?;
    if !resolved.starts_with(&canonical_home) {
        return Err("dsh driver: the owned persistence locator escapes the dsh home".into());
    }
    if !resolved.is_dir() {
        return Err("dsh driver: the owned persistence locator is not a directory".into());
    }
    dsh_session_file(&resolved, expected)?;
    Ok(home.join(relative))
}

/// One DSH invocation's settled plan: the argv (minus the prompt), the
/// root it intends to rejoin, the bounded reason an offer was declined,
/// the version and composite OBSERVED on the enabled path, and the staged
/// seat overlay that must outlive the child.
pub(crate) struct DshLaunch {
    pub(crate) command: Vec<String>,
    pub(crate) rejoining: Option<String>,
    refusal: Option<&'static str>,
    observed: Option<String>,
    wrapper_digest: Option<String>,
    /// Whether this invocation uses the plugin's `--output-format
    /// stream-json` exchange. False on the shipped cold route, where the
    /// driver folds the retained transcript instead.
    pub(crate) stream_json: bool,
    /// Fold only transcript events past this sequence: the owned root's
    /// stored boundary when rejoining, and `None` on a fresh root, whose
    /// file is this invocation's from its first event.
    first_seq: Option<u64>,
    locator: String,
    /// The absolute retained root the transcript fold follows.
    root: std::path::PathBuf,
    /// The working directory the child runs in, kept with the plan so the
    /// invocation that serves it need not restate it.
    workdir: String,
    /// Held for the child's lifetime; dropping it removes the staged file.
    /// Its path is the overlay the final check serves
    /// (`dsh_launch_command`).
    pub(crate) overlay: DshSeatOverlay,
    /// True when the seat pinned no `--effort`, so the absence is the
    /// standing and every row reads `not applicable` (decision 0035
    /// addendum 2026-09-11).
    effortless: bool,
    /// The host's git identity and directories, resolved before the seat
    /// can edit anything (decision 0054).
    facts: GitFacts,
    /// The private git store a linked-worktree seat commits into, held
    /// for the seat's whole life and handed to the promotion afterwards.
    staged: Option<(String, dsh_sandbox::GitScope, dsh_sandbox::SeatGitStore)>,
    /// The one home the plan read and the child is served from (U1c2).
    home: crate::transcript::DshHome,
    /// The dsh sandbox mode a seat whose office declares boxed hands runs
    /// under and the release its one `--version` read named, and `None` for
    /// a seat with no hands. It is the ONE carrier of "this seat has
    /// hands": a scoped runner's overlay row is not a hands selection
    /// (#896 round 3). The release rides beside the mode so the
    /// composed-tree gate never probes the binary a second time (F4).
    hands: Option<dsh_hands::Hands>,
}

impl DshLaunch {
    fn plan(&self) -> LaunchPlan {
        LaunchPlan {
            command: self.command.clone(),
            rejoining: self.rejoining.clone(),
            refusal: self.refusal,
            sandbox: None,
            // The row predates any header echo, so a pinned seat reads
            // `not reported` here and the echo lands on the rows that
            // follow. A seat on an effortless route has no level to
            // echo at all, and says so from this first row.
            effort: Some(if self.effortless {
                EFFORT_NOT_APPLICABLE.to_string()
            } else {
                EFFORT_NOT_REPORTED.to_string()
            }),
            kind: TranscriptKind::DshSession.label(),
            harness_version: self.observed.clone(),
            wrapper_digest: self.wrapper_digest.clone(),
            persistent: true,
            // Confirmation is the stream-json init event, never the
            // retained locator: a directory is not a provider handle
            // (proposed decision 0056 ruling 3). The invocation drives
            // `LaunchHold::confirm` itself on that event.
            confirms_from_locator: false,
        }
    }
}

/// How a DSH seat is launched for this attempt (task 8.8(d)).
///
/// The gate closes before any probe: while the shape is `unmeasured` (or
/// otherwise disabled) the seat runs the shipped cold invocation unchanged,
/// with no version probe, no composite recompute and no `--new`/`--session`.
/// Where the gate is open the driver probes the core version, recomputes
/// the canonical composite through the one Rust producer, and compares both
/// against the declared identity and — on an offer — against the
/// originating root's recorded values. Any mismatch, a `supported` shape
/// without the member, or an originating root with no recorded digest
/// declines as `unverified-harness`, ships the cold route and records no
/// offerable root.
pub(crate) fn dsh_launch(
    bin: &str,
    extra: &[String],
    workdir: &str,
    session: Option<&str>,
    input: &Value,
) -> Result<DshLaunch, String> {
    dsh_launch_resolving(bin, extra, workdir, session, input, |home| {
        DshSeams::resolve_declared(bin, home)
    })
}

/// `dsh_launch` over an injected seam resolver handed the launch's one home,
/// so the unreadable-seams refusal is a plain test without a DSH home. The
/// real resolver stays production's only path into a launch.
fn dsh_launch_resolving(
    bin: &str,
    extra: &[String],
    workdir: &str,
    session: Option<&str>,
    input: &Value,
    resolve: impl FnOnce(&Path) -> Result<DshSeams, CompositeError>,
) -> Result<DshLaunch, String> {
    dsh_launch_with(bin, extra, workdir, session, input, |home| {
        let seams = resolve(home)
            .map_err(|error| format!("dsh driver: the dsh seams are unreadable: {error}"))?;
        dsh_composite(&seams)
            .map_err(|error| format!("dsh driver: the composite identity is unreadable: {error}"))
    })
}

/// What a DSH launch reads from the seat's argv once it is judged: the
/// engine's own model, effort and single route overlay, and the serving
/// the engine's isolation intent admits (U1c2).
pub(crate) struct DshArgv {
    pub(crate) model: Option<String>,
    pub(crate) effort: Option<String>,
    pub(crate) route: Option<String>,
    pub(crate) isolation: mcp::DshIsolation,
    pub(crate) web: crate::native_controls::dsh::Web,
}

/// `dsh_launch` over an injected composite producer, so every drift and
/// mismatch case is a plain test over synthetic homes.
#[expect(clippy::excessive_nesting, reason = "baseline 2026-09, #288")]
fn dsh_launch_with(
    bin: &str,
    extra: &[String],
    workdir: &str,
    session: Option<&str>,
    input: &Value,
    composite: impl FnOnce(&Path) -> Result<DshComposite, String>,
) -> Result<DshLaunch, String> {
    let argv = dsh_argv(extra, input, session.is_some())?;
    let route = route_overlay::claim(input, workdir, argv.model.as_deref(), argv.route.as_deref())?;
    // The one home every read below follows, and the child is served from.
    let served = argv.isolation.home(workdir)?;
    let (transcript, home) = (Transcript::dsh(&served), served.path().to_path_buf());
    let gate = argv.isolation.gate(resume_gate(input, DSH_SHAPE));

    // The dsh harness sandbox confines writes to the session workspace
    // (decision 0054). A linked worktree's git metadata lives outside it,
    // so the driver resolves the two git directories through Git NOW —
    // before the seat can edit anything — and, when the seat's mode
    // confines writes, points dsh's sandbox provider at the scoped
    // runner that can reach them. A seat that cannot commit refuses
    // here, before it spends an implementation.
    let facts = if workdir.is_empty() {
        GitFacts::default()
    } else {
        crate::hands::git_facts(Path::new(workdir))
    };
    // Read before the resume gate so a hands seat's ONE `--version` read
    // serves both the rows it is served and a resume offer's qualification.
    // The private git store is held for the seat's whole life and promoted
    // afterwards; a hands seat runs no native command and stages no store
    // (#896), and the typed choice keeps a runner's row out of the hands.
    let selection = dsh_hands::sandbox(bin, workdir, &facts, input)?;

    let mut observed: Option<String> = None;
    let mut digest: Option<String> = None;
    let mut qualified = false;
    let mut refusal: Option<&'static str> = None;
    match &gate {
        ResumeGate::Disabled(reason) => {
            // A closed gate reports its reason only beside an OFFER it
            // declined; a cold seat that never offered a session carries
            // no refusal token at all.
            if session.is_some() {
                refusal = Some(reason);
            }
        }
        ResumeGate::Enabled { applies_to } => {
            let declared = input
                .pointer("/resume_context/assessment/headless-work/identity/wrapper_digest")
                .and_then(Value::as_str)
                .filter(|value| recordable_digest(value));
            if let Some(declared) = declared {
                if let Some(version) = selection.resume_version(bin) {
                    observed = Some(version.clone());
                    if &version == applies_to {
                        if let Ok(value) = composite(&home) {
                            if value.canonical() == declared {
                                digest = Some(value.canonical().to_string());
                                qualified = true;
                            }
                        }
                    }
                }
            }
            // An offer must be opened under the same version AND the same
            // composite it was recorded with; a root with no recorded
            // digest is not offerable.
            if qualified && session.is_some() {
                qualified = originating_harness_version(input) == observed.as_deref()
                    && originating_wrapper_digest(input) == digest.as_deref();
            }
            if !qualified && session.is_some() {
                refusal = Some("unverified-harness");
            }
        }
    }

    let mut stream_json = qualified;
    let mut rejoining: Option<String> = None;
    let mut first_seq = None;
    let fresh = |home: &std::path::Path| -> Result<std::path::PathBuf, String> {
        dsh_transcript_root_in(|| dsh_transcript_root_under(Some(home.to_path_buf())))
    };
    let root = if qualified {
        match session {
            Some(id) => match owned_dsh_root(&home, input, id, &dsh_session_file) {
                Ok((root, boundary)) => {
                    rejoining = Some(id.to_string());
                    first_seq = Some(boundary);
                    root
                }
                // The token is the check's own: an id outside the grammar
                // is `invalid-session-id`, a recorded home that is not the
                // admitted one is `instance-changed`, and a store the
                // driver cannot verify is `unverified-harness` (LE2). The
                // bounded reason stays out of the row.
                Err((token, _)) => {
                    refusal = Some(token);
                    stream_json = false;
                    fresh(&home)?
                }
            },
            None => fresh(&home)?,
        }
    } else {
        fresh(&home)?
    };

    // The planned locator is validated against the same 80-character
    // bound before the shared `Transcript::record` clamp can shorten it
    // into a different address, and before any overlay is staged
    // (task 8.8(d); design D6). The offered locator was already required
    // to round-trip losslessly by `resolve_dsh_root`; the fresh root is
    // short and separator-free by construction, so this checks its output
    // too.
    let locator = planned_dsh_locator(&transcript, &root)?;
    let overlay = dsh_overlay::stage_launch(&argv, &root, route.as_deref(), &selection)
        .map_err(|refusal| refusal.to_string())?;
    let overlay_path = overlay.path().to_string_lossy();
    let command = dsh_command(bin, &overlay_path, stream_json, rejoining.as_deref());
    // Nothing of the seat's own argv follows: `dsh_control_conflict`
    // above refused every residual part, so the argv is exactly what the
    // engine composed.
    let (staged, hands) = selection.into_launch_parts();
    Ok(DshLaunch {
        command,
        rejoining,
        refusal,
        observed,
        wrapper_digest: digest,
        stream_json,
        first_seq,
        locator,
        root,
        workdir: workdir.to_string(),
        overlay,
        effortless: argv.effort.is_none(),
        facts,
        staged,
        home: served,
        hands,
    })
}

/// The offered root resolved beneath the admitted home, plus the sequence
/// boundary a warm fold starts after. The complete owned target is
/// required: a string provider ID equal to the negotiated ID, a
/// non-empty persistence locator and the recorded persistence home, all
/// read off the SAME confirmed checkpoint. The recorded home is
/// canonicalized and required to equal the current admitted home before
/// any retained store is read, so two homes holding the identical
/// ID/locator never redirect the offer (task 8.8(d); design D6).
///
/// A refusal carries the v5 token the launch row will name beside its
/// bounded reason: `invalid-session-id` for an id outside the grammar,
/// `instance-changed` for a recorded home that is not the admitted one —
/// the one detectable client drift this check can see — and
/// `unverified-harness` for everything the retained store cannot verify.
///
/// The matching depth-zero file is selected twice: once inside
/// `resolve_dsh_root`, which validates containment, and once here, which
/// re-selects before reading the boundary. A store that changes between
/// the two reads must refuse rather than fold a file the first selection
/// never admitted, so the second selection is a real guard, not a
/// formality. `select_file` is that second selection; the production
/// caller supplies `dsh_session_file`, and a test supplies a selector
/// that reproduces drift deterministically (design D10).
fn owned_dsh_root(
    home: &std::path::Path,
    input: &Value,
    id: &str,
    select_file: &dyn Fn(&std::path::Path, &str) -> Result<std::path::PathBuf, String>,
) -> Result<(std::path::PathBuf, u64), (&'static str, String)> {
    let unverified = |why: &str| ("unverified-harness", format!("dsh driver: {why}"));
    if !plain_dsh_session_id(id) {
        return Err((
            "invalid-session-id",
            "dsh driver: the offered session id is outside the admitted grammar".into(),
        ));
    }
    let provider = input
        .pointer("/resume_context/owned_target/provider_id")
        .and_then(Value::as_str)
        .ok_or_else(|| unverified("the owned target carries no provider id"))?;
    if provider != id {
        return Err(unverified("the owned target names a different root"));
    }
    let locator = input
        .pointer("/resume_context/owned_target/persistence_locator")
        .and_then(Value::as_str)
        .filter(|locator| !locator.is_empty())
        .ok_or_else(|| unverified("the owned target carries no persistence locator"))?;
    let recorded_home = input
        .pointer("/resume_context/owned_target/persistence_home")
        .and_then(Value::as_str)
        .filter(|home| !home.is_empty())
        .ok_or_else(|| unverified("the owned target carries no persistence home"))?;
    let canonical_home = std::fs::canonicalize(home)
        .map_err(|_| unverified("the admitted dsh home is unreadable"))?;
    let canonical_recorded = std::fs::canonicalize(recorded_home)
        .map_err(|_| unverified("the recorded persistence home is unreadable"))?;
    if canonical_home != canonical_recorded {
        return Err((
            "instance-changed",
            "dsh driver: the owned target names a different persistence home".into(),
        ));
    }
    let root =
        resolve_dsh_root(home, locator, id).map_err(|error| ("unverified-harness", error))?;
    let file = select_file(&root, id).map_err(|error| ("unverified-harness", error))?;
    let boundary = dsh_session_last_seq(&file)
        .ok_or_else(|| unverified("the stored session sequence is unreadable"))?;
    Ok((root, boundary))
}

/// `invoke_dsh` over an already-settled launch, so the qualified
/// stream-json arm is reachable from a test without a real composite
/// install and its node probe. Production never reaches it: its launches
/// come through `dsh_launch`, which still performs every qualification
/// check, and are served through [`dsh_launch_command`].
///
/// The one question the OS answers — "is the child still running?" — is
/// injectable too, the way `stage_prompt_with` and
/// `dsh_transcript_root_in` make their own syscalls injectable. A real
/// `waitpid` failure cannot be provoked from a test, and the arm that
/// handles it is the difference between a seat that reports a refusal
/// and a seat that spins in silence forever, so it is reachable here.
#[cfg(test)]
fn invoke_dsh_launch(
    mut launch: DshLaunch,
    prompt: &str,
    workdir: &str,
    bindings: &[secret::BoundSecret],
    emit: &mut impl FnMut(&Emitted),
    wait: impl FnMut(&mut Spawned) -> std::io::Result<Option<i32>>,
) -> Result<Invocation, String> {
    let mut command = launch.command.clone();
    command.push(prompt.to_string());
    let mut probe = ProbeAnswer::new(false);
    launch.workdir = workdir.to_string();
    dsh_launch::invoke_dsh_launch_observed(
        launch,
        command,
        bindings,
        &mut probe,
        emit,
        wait,
        &mut |_| {},
    )
}

/// Spawn one dsh child with the given stdout disposition, and drain its
/// stderr on a thread so a chatty session cannot deadlock the fold.
fn spawn_dsh(
    command: &[String],
    workdir: &str,
    stdout: Stdio,
    launch: &DshLaunch,
    bindings: &[secret::BoundSecret],
) -> Result<(Spawned, StderrCapture), String> {
    let env = dsh_child_env(launch);
    spawn_draining(command, workdir, Stdio::null(), stdout, &env, bindings)
}

/// Every dsh child's fixed environment: unsigned commits (CONTRIBUTING),
/// with any numbered git config group the engine inherited closed (#1109),
/// under the host's identity (decision 0043 ruling 6), and an engine-only
/// home (U1c2).
fn dsh_child_env(launch: &DshLaunch) -> Vec<(&str, &str)> {
    use crate::hands::environment::{inherited_git_group_closed, seat_git_environment};
    let mut env = vec![inherited_git_group_closed(), seat_git_environment()];
    env.extend(launch.home.child_home().map(|home| ("DSH_HOME", home)));
    for (key, value) in &launch.facts.identity {
        env.push((key, value));
    }
    env
}

/// The shipped cold route: stdout is `/dev/null` (the headless runner
/// prints only its final answer, which this driver has never journaled),
/// and the surviving signal is the JSONL transcript the persistence
/// plugin appends as the session runs.
fn invoke_dsh_shipped(
    command: &[String],
    launch: &DshLaunch,
    bindings: &[secret::BoundSecret],
    mut wait: impl FnMut(&mut Spawned) -> std::io::Result<Option<i32>>,
    probe: &mut ProbeAnswer,
    session_meta: &mut Map<String, Value>,
    emit: &mut impl FnMut(&Emitted),
) -> Result<DshRun, String> {
    let (mut child, stderr_thread) =
        spawn_dsh(command, &launch.workdir, Stdio::null(), launch, bindings)?;
    let mut turns = 0u64;
    let mut tail = DshTail::default();
    let mut refusal = None;
    let exit_code = poll_until_exit(
        &mut child,
        |child| wait(child),
        || {
            let read = dsh_launch::DshFoldState {
                tail: &mut tail,
                turns: &mut turns,
                session_meta,
                probe,
            }
            .drain(launch, bindings, emit);
            refusal = refusal.take().or(read);
            probe.answered()
        },
    )?;
    let stopped = probe.answered();
    let captured = stderr_thread.take(stopped);
    finish_dsh(
        session_meta,
        exit_code,
        captured,
        refusal,
        probe.take(),
        bindings,
    )
}

/// One line of the plugin's stream-json envelope. The init event names the
/// session the plugin actually opened after `agents.resume`; that is one
/// of the four facts the launch hold waits for, and on its own it is
/// nothing but a value the request asked for. The result envelope carries
/// no per-message boundary, so the transcript fold — not this event —
/// owns usage.
fn fold_dsh_stream_event(
    event: &Row<'_>,
    watch: &mut DshRootWatch,
    hold: &mut LaunchHold,
    session_meta: &mut Map<String, Value>,
    emit: &mut impl FnMut(&Emitted),
) {
    if let Some(identity) =
        CapturedId::init(event).filter(|identity| !identity.ident.is_offered(""))
    {
        session_meta.insert("session_id".into(), Value::String(identity.display.clone()));
        watch.named(&identity.ident, &identity.display, hold, emit);
    }
}

/// Decode one stdout line, hear an init event before the store behind it is
/// observed, and return the reading the settle and drain act on.
fn fold_dsh_line(
    line: String,
    watch: &mut DshRootWatch,
    hold: &mut LaunchHold,
    session_meta: &mut Map<String, Value>,
    bindings: &[secret::BoundSecret],
    emit: &mut impl FnMut(&Emitted),
) -> DshStreamLine {
    let Ok(event) = serde_json::from_str::<Value>(&line) else {
        watch.unread(DshStreamLine::Malformed);
        return DshStreamLine::Malformed;
    };
    fold_dsh_stream_event(&Row::new(&event, bindings), watch, hold, session_meta, emit);
    DshStreamLine::Event
}

/// Which reading of the stream-json child an observation sits behind. The
/// watcher treats a line it could not decode differently on either side of
/// the init event, so the kind travels with the observation it produced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DshStreamLine {
    /// A line that decoded as JSON, init event or not.
    Event,
    /// A line that is not JSON.
    Malformed,
    /// A line the reader could not return at all (non-UTF-8 stdout).
    Unreadable,
    /// A poll between stdout lines (430s4a3 M2).
    Idle,
    /// The settle behind the child's exit.
    End,
}

/// Where one observation left the confirmation (design D7's state table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DshDisposition {
    /// A cold launch: no offer, so nothing to confirm or to contradict.
    Cold,
    /// Readable, consistent evidence that is not yet all four facts.
    Pending,
    /// Permanently refused: this invocation can no longer confirm.
    Refused,
    /// The child named a different root.
    Mismatched,
    /// All four facts agreed and the hold released.
    Confirmed,
}

/// One COMPLETED production observation: the exact census and boundary the
/// watcher consumed, and the disposition it reached from them. The
/// invocation's observer is handed it only after the decision and every
/// read of that snapshot are done, on every outcome, so a child that waits
/// on the observer cannot repair a store the watcher is still reading. A
/// reading the watcher did not take — it had already settled, or the line
/// itself refused — reports no census.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DshObservation {
    line: DshStreamLine,
    #[cfg(test)]
    census: Option<Vec<(String, std::path::PathBuf)>>,
    last_seq: Option<u64>,
    disposition: DshDisposition,
}

/// What the store the plan settled on held BEFORE the child spawned. It is
/// read once and never refreshed: a later census cannot supply history the
/// launch did not start with, and never becomes a new baseline.
struct DshBaseline {
    /// The boundary the prior depth-zero header produced (fact 1).
    first_seq: u64,
    /// The canonical address of the ONE header that named the offer.
    offered_file: std::path::PathBuf,
    /// Every admitted `(header id, canonical file)` occurrence, repeated
    /// ids and repeated addresses included.
    entries: DshCensus,
}

/// The launch-root confirmation a DSH rejoin has to pass before ANYTHING
/// about its session is published (task 8.8(d), Pass C; design D6/D7).
///
/// The plugin's `session_id` is request-derived: it is the value this
/// driver asked for, echoed back, so by itself it confirms nothing. Four
/// mechanically observable facts have to agree before the hold releases:
///
/// 1. a valid prior depth-zero header retained at the resolved locator for
///    the offered id — read BEFORE the spawn (it is what produced
///    `first_seq`) and required to still be exactly one header, at that
///    same address;
/// 2. the pinned plugin's post-`await agents.resume` init event, read from
///    the stream-json child, naming that same root;
/// 3. no fresh depth-zero storage entry in the retained store — an entry
///    the store did not hold before the spawn is the plugin opening a NEW
///    session instead of rejoining the offered one. Entries are counted by
///    `(header id, canonical file)` occurrence and never by distinct id: a
///    second `session-9` at a new address is a new session, whatever it
///    calls itself;
/// 4. new sequence activity past the recorded `firstSeq` in that same
///    root.
///
/// Same-root nonce continuity is 10.7's probe-only model-recall device
/// (design D6): it is never planted in a prompt and never read here.
///
/// Confirmation is a LATCH, not a predicate that may be asked again until
/// it answers yes. Evidence that is readable and consistent but incomplete
/// waits. Evidence that contradicts the offered root — or a required
/// reading that could not be taken — refuses the invocation for good, on
/// either side of the init event: no later store, init event, clean exit
/// or delivered result file reopens it.
///
/// Until all four agree this publishes nothing at all — no transcript
/// locator, no launch row, no `root_session` AND no folded work row — so
/// a missing or different root followed by a clean exit, or by an
/// otherwise valid delivered result file, stays failed or indeterminate
/// under D7 and authorizes no cold replacement by itself.
///
/// The work row is the half the ordering turns on. The fold reads the
/// retained store, which the child is writing as the stream is read, so
/// leaving it ungated would let a child drain its work into the journal
/// while the hold was still closed and then emit the init event behind
/// it — publishing the locator and launch row AFTER their own work rows,
/// and returning a confirmed rejoin built on work that was never
/// confirmed. `may_fold` withholds the fold until the hold releases.
struct DshRootWatch {
    /// The exact root this launch was built to rejoin. `None` is a cold
    /// launch, which has no offer to confirm and publishes as it always
    /// did.
    offered: Option<String>,
    /// The retained root the plan settled on, and the only store this
    /// confirmation reads.
    root: std::path::PathBuf,
    /// The pre-spawn store. Its absence beside an offer — no boundary, a
    /// store this driver could not census, or anything but exactly one
    /// header naming the offer — is missing fact 1, which no later reading
    /// can supply: that launch is refused before it spawns.
    baseline: Option<DshBaseline>,
    /// The locator row, held until confirmation on a rejoin.
    locator: String,
    transcript: Transcript,
    /// Whether the child's init event named the offered root.
    named_offer_display: Option<String>,
    /// Latched once the outcome is settled: a confirmation publishes once,
    /// and a refusal or a mismatch is not revisited by a later reading.
    /// Nothing clears it.
    settled: bool,
    /// Latched only by the settle that released the hold, so `released`
    /// implies `settled`. A rejoin folds its transcript from here and
    /// never before: until this is true the driver cannot say which
    /// session a work row would belong to.
    released: bool,
    /// Whether the settled outcome is the hold's mismatch, which keeps its
    /// own terminal reason.
    mismatched: bool,
}

impl DshRootWatch {
    /// Open the watch over a settled launch, censusing the retained store
    /// BEFORE the child can touch it. A census is taken only where there
    /// is an offer to confirm; a cold launch reads nothing.
    fn new(launch: &DshLaunch, transcript: Transcript) -> DshRootWatch {
        let offered = launch
            .stream_json
            .then(|| launch.rejoining.clone())
            .flatten();
        let baseline = offered.as_deref().and_then(|offered| {
            let first_seq = launch.first_seq?;
            let entries = dsh_depth_zero_sessions(&launch.root).ok()?;
            let offered_file = dsh_only_header(&entries, offered)?.clone();
            Some(DshBaseline {
                first_seq,
                offered_file,
                entries,
            })
        });
        let mut watch = DshRootWatch {
            offered,
            root: launch.root.clone(),
            baseline,
            locator: launch.locator.clone(),
            transcript,
            named_offer_display: None,
            settled: false,
            released: false,
            mismatched: false,
        };
        if watch.confirming() && watch.baseline.is_none() {
            watch.refuse();
        }
        watch
    }

    /// Whether this launch is holding its locator and launch rows for a
    /// confirmation. A cold launch is not, and publishes before the spawn
    /// exactly as it always has.
    fn confirming(&self) -> bool {
        self.offered.is_some()
    }

    /// Whether the retained transcript may be folded into the journal yet.
    /// A cold launch always may. A rejoin may only once its confirmation
    /// released the hold: work published before that would name a session
    /// this driver has not established it is in, and would reach the
    /// journal ahead of the locator and launch rows D7 orders in front of
    /// it.
    fn may_fold(&self) -> bool {
        !self.confirming() || self.released
    }

    /// The ONE absorbing refusal: settled, never released. The hold keeps
    /// no outcome, so the attempt ends `Unconfirmed` — no locator, no
    /// launch row, no `root_session`, and no cold replacement authorized.
    /// Every contradiction and every required reading that could not be
    /// taken arrives here, and nothing leaves.
    fn refuse(&mut self) {
        self.settled = true;
    }

    /// Where the confirmation stands, for the observation that reports it.
    fn disposition(&self) -> DshDisposition {
        match (self.confirming(), self.settled, self.released) {
            (false, ..) => DshDisposition::Cold,
            (true, false, _) => DshDisposition::Pending,
            (true, true, true) => DshDisposition::Confirmed,
            (true, true, false) if self.mismatched => DshDisposition::Mismatched,
            (true, true, false) => DshDisposition::Refused,
        }
    }

    /// Publish the retained locator row, and hand the launch hold the
    /// exact address it recorded. DSH is the one built-in provider whose
    /// session identifier is not its own locator: a root is rejoinable
    /// only through the retained directory it was opened in, so the
    /// launch row that confirms the root carries that address on the same
    /// row (design D6).
    fn record_locator(
        &mut self,
        hold: &mut LaunchHold,
        session_meta: &mut Map<String, Value>,
        emit: &mut impl FnMut(&Emitted),
    ) {
        let locator = self.locator.clone();
        let address = self
            .transcript
            .record(Locator::Retained(&locator), session_meta, emit);
        hold.address(address);
    }

    /// The child named a session. A DIFFERENT one settles at once —
    /// there is nothing left to wait for and nothing to publish, and the
    /// hold latches the mismatch — while the offered one still has to
    /// survive the retained-store reads below. A settled watch hears
    /// nothing: an init event cannot reset a refusal or a mismatch.
    fn named(
        &mut self,
        id: &Ident,
        display: &str,
        hold: &mut LaunchHold,
        emit: &mut impl FnMut(&Emitted),
    ) {
        if self.settled {
            return;
        }
        if self
            .offered
            .as_deref()
            .is_some_and(|offered| id.is_offered(offered))
        {
            self.named_offer_display = Some(display.to_owned());
        } else {
            self.mismatched = hold.confirm(id, display, emit) == Confirmation::Mismatch;
            self.settled = true;
        }
    }

    /// One stream line the driver could not decode, or could not read at
    /// all.
    ///
    /// Before the init event such a line is output this driver could not
    /// read ahead of the confirmation. It may have been anything, and an
    /// unread line is never a satisfied one: it refuses, whether or not
    /// the store has visibly moved, because a store that has not moved YET
    /// says nothing about what the child does behind the line. A line the
    /// reader could not return at all refuses on either side of the init
    /// event — the stream ends there, and the settle behind the child's
    /// exit must not rescue what was never read. After the init event a
    /// malformed line is noise that supplies no fact, and the settle
    /// behind it still reads the store.
    ///
    /// A cold launch has no offer to contradict and keeps its noise
    /// handling exactly as it was.
    fn unread(&mut self, line: DshStreamLine) {
        if self.settled || !self.confirming() {
            return;
        }
        if line == DshStreamLine::Unreadable || self.named_offer_display.is_none() {
            self.refuse();
        }
    }

    /// Take one required-store observation, and release the hold if — and
    /// only if — all four facts agree. Called before every transcript
    /// drain, so the locator and launch rows reach the journal ahead of
    /// the first work row (design D7's order). The observer is told what
    /// the reading consumed once it is complete, on every outcome.
    fn settle(
        &mut self,
        line: DshStreamLine,
        hold: &mut LaunchHold,
        session_meta: &mut Map<String, Value>,
        emit: &mut impl FnMut(&Emitted),
        observer: &mut impl FnMut(&DshObservation),
    ) {
        let mut observation = DshObservation {
            line,
            #[cfg(test)]
            census: None,
            last_seq: None,
            disposition: self.disposition(),
        };
        let reading = match (&self.offered, &self.baseline) {
            (Some(offered), Some(baseline)) if !self.settled => Some((
                offered.clone(),
                dsh_read_offered_store(
                    &self.root,
                    offered,
                    baseline,
                    self.named_offer_display.is_some(),
                    &mut observation,
                ),
            )),
            _ => None,
        };
        if let Some((offered, reading)) = reading {
            match reading {
                DshDisposition::Pending => {}
                DshDisposition::Confirmed => {
                    self.settled = true;
                    self.released = true;
                    // D7's order: the held location fact, then the launch
                    // row, then the first work checkpoint the drain behind
                    // this call emits. The launch row carries that same
                    // address, so the root and the two coordinates a
                    // rejoin needs are one checkpoint (design D6).
                    self.record_locator(hold, session_meta, emit);
                    let display = self
                        .named_offer_display
                        .as_deref()
                        .expect("a confirmed dsh store has a matching init");
                    hold.confirm(&Ident::from_offered(&offered), display, emit);
                }
                _ => self.refuse(),
            }
            observation.disposition = self.disposition();
        }
        observer(&observation);
    }
}

/// The one required-store rule, on either side of the init event.
///
/// Each step is a reading that has to be TAKEN and has to AGREE. One that
/// cannot be taken — a store this driver cannot census, a boundary the
/// reader refuses whole rather than reporting a lower maximum — refuses
/// exactly as a contradiction does. Dropping it would let the child finish
/// the row, put the store back and present a snapshot that agrees, when the
/// snapshot that could have refused is the one already taken.
///
/// 1. The complete admitted census.
/// 2. Exactly one current header naming the offer, at the address the
///    baseline retained for it. Cardinality comes first, so an ambiguous
///    offer is refused as ambiguous and never resolved to its first match.
/// 3. Every current `(id, file)` occurrence consumes one baseline
///    occurrence of its own. A new address, a new identity at an old
///    address or one occurrence too many refuses; an unrelated old sibling
///    that is gone does not, because the rule is containment and not
///    whole-store equality.
/// 4. The offered sequence, read once. Before the init event, activity
///    past the boundary is work no confirmed rejoin produced — the pinned
///    plugin emits its init event immediately after `await agents.resume`,
///    ahead of the session's first current turn — and the init event
///    behind it cannot adopt it. After the init event it is fact 4.
fn dsh_read_offered_store(
    root: &std::path::Path,
    offered: &str,
    baseline: &DshBaseline,
    named_the_offer: bool,
    observation: &mut DshObservation,
) -> DshDisposition {
    let Ok(sessions) = dsh_depth_zero_sessions(root) else {
        return DshDisposition::Refused;
    };
    #[cfg(test)]
    {
        observation.census = Some(tests::dsh_census_display(&sessions));
    }
    let Some(file) = dsh_only_header(&sessions, offered) else {
        return DshDisposition::Refused;
    };
    if *file != baseline.offered_file {
        return DshDisposition::Refused;
    }
    if !dsh_census_within(&sessions, &baseline.entries) {
        return DshDisposition::Refused;
    }
    observation.last_seq = dsh_session_last_seq(file);
    let Some(last) = observation.last_seq else {
        return DshDisposition::Refused;
    };
    match (last > baseline.first_seq, named_the_offer) {
        (false, _) => DshDisposition::Pending,
        (true, true) => DshDisposition::Confirmed,
        (true, false) => DshDisposition::Refused,
    }
}

/// The address of the ONE header in a census that names `id`, or `None`
/// when there is none or more than one. An ambiguous id is never resolved
/// to whichever occurrence the enumeration happened to reach first.
fn dsh_only_header<'a>(census: &'a DshCensus, id: &str) -> Option<&'a std::path::PathBuf> {
    let mut named = census
        .iter()
        .filter(|(header, _)| header.ident.is_offered(id));
    match (named.next(), named.next()) {
        (Some((_, file)), None) => Some(file),
        _ => None,
    }
}

/// Whether every `(header id, canonical file)` occurrence in `current`
/// consumes an occurrence of its own in `baseline`: sub-multiset
/// containment. A set of ids cannot see a repeated id at a new address,
/// and a set of pairs cannot see one pair admitted twice, so each baseline
/// occurrence is spent at most once.
fn dsh_census_within(current: &DshCensus, baseline: &DshCensus) -> bool {
    let mut unspent: Vec<_> = baseline.iter().collect();
    current.iter().all(|(current, file)| {
        let held = unspent
            .iter()
            .position(|(stored, path)| (&stored.ident, path) == (&current.ident, file));
        held.map(|at| unspent.swap_remove(at)).is_some()
    })
}

/// One dsh route's conclusion: the invocation the journal reads, and dsh's
/// startup outcome classified from the RAW stderr before masking (#896 H1;
/// decision 0098 ruling 4).
struct DshRun {
    invocation: Invocation,
    startup: dsh_hands::Startup,
}

/// The common tail of both dsh invocations: the harness and profile the
/// lane always is, the redacted stderr, and the first probe answer when
/// there was one. No pin lands in `session_meta`: `model` there is only
/// ever what the transcript said served (decision 0031). The RAW stderr is
/// what the caller kept on every stopped path, so an answer never erases a
/// startup refusal (fix round 430s4a3 H1; decision 0098 ruling 4).
fn finish_dsh(
    session_meta: &mut Map<String, Value>,
    exit_code: i32,
    captured: CapturedStderr,
    refusal: Option<PreSessionRefusal>,
    answer: Option<Value>,
    bindings: &[secret::BoundSecret],
) -> Result<DshRun, String> {
    session_meta.insert("harness".into(), Value::String("deepseek".into()));
    session_meta.insert("profile".into(), Value::String("headless".into()));
    // Decision 0053: dsh's headless profile puts no refusal on stdout,
    // but its session record's `turn/end` carries the error's machine
    // fields, and the transcript fold reads them (`dsh_refusal`). The
    // stderr prose is never sniffed; a refusal before the first turn
    // with no such row follows decision 0006 unchanged.
    // Classified ONCE, from the child's own bytes, before masking or
    // reasoning redaction can rewrite the marker words the gate reads
    // (#896 H1; decision 0098 ruling 4). The raw text goes no further.
    let startup = dsh_hands::startup_report(&captured);
    let stderr = captured.evidence(|raw| redact_dsh_reasoning(&secret::mask_text(raw, bindings)));
    // The promotion that moves the seat's commits out of the private
    // store happens in `invoke_dsh_launch_observed`, which owns the store
    // for the seat's whole life and is the one place both routes return
    // through.
    Ok(DshRun {
        invocation: Invocation {
            answer,
            exit_code,
            session_meta: session_meta.clone(),
            notes: String::new(),
            stderr,
            state: None,
            refusal,
            launch: LaunchTerminal::Cold,
            result_exists: None,
        },
        startup,
    })
}

/// A driver failure that reaches a seat BEFORE its promotion keeps the
/// private store and names it, exactly as a promotion that cannot happen
/// does: the store holds the only copy of the seat's commits until the
/// promotion moves them. A seat with no scoped store has nothing to lose,
/// so its failure travels unchanged.
fn dsh_failure_before_promotion(
    problem: String,
    staged: Option<(String, dsh_sandbox::GitScope, dsh_sandbox::SeatGitStore)>,
) -> String {
    match staged {
        Some((_, _, staged)) => dsh_sandbox::keep_store(staged, problem).to_string(),
        None => problem,
    }
}

#[expect(clippy::too_many_arguments, reason = "baseline 2026-09, #288")]
fn invoke_with_stager(
    kind: AdapterKind,
    pinned: Pinned<'_>,
    prompt: &str,
    input: &Value,
    session: Option<&str>,
    bindings: &[secret::BoundSecret],
    probe: bool,
    emit: &mut impl FnMut(&Emitted),
    mut stage: impl FnMut(&str) -> Result<tempfile::NamedTempFile, String>,
) -> Result<Invocation, String> {
    let Pinned { binary: bin, extra } = pinned;
    // MB4: every spawn of this attempt, probe and model alike, removes its sealed names.
    let _removing = mcp::Removing::attempt(input);
    let workdir = input
        .get("workdir")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let seat = SeatArgv::parse_for(kind, extra);
    let model_pin = seat.model.clone();
    let ctx = LaunchContext {
        bin,
        seat: &seat,
        prompt,
        workdir: &workdir,
        input,
        session,
        bindings,
    };
    let mut probe = ProbeAnswer::new(probe);
    let mut forward = |data: &Emitted| emit(data);
    let mut typed_stage = |p: &str| stage(p).map_err(PromptStageError);
    let mut run = DriverRun::new(&mut probe, &mut forward, &mut typed_stage);
    let invocation = Driver::of(kind)
        .invoke(&ctx, &mut run)
        .map_err(|e| e.to_string())?;
    // Decision 0103 ruling 1(a): the provider and route are filled from
    // the adapter and the launch facts the driver already resolved. A
    // bare model id on a driver with no default route is a typed
    // absence, never a guess. A route outside the one form the wire reads
    // refuses the refusal before emission, by name, rather than being
    // rewritten or sent unreadable (fix round 430s4a6 L2).
    let route = model_pin
        .as_deref()
        .and_then(|model| kind.served_route(model));
    let mut invocation = invocation;
    if let Some(refusal) = invocation.refusal.take() {
        invocation.refusal = Some(
            refusal
                .attributed(refusal::provider_name(kind), route)
                .map_err(|error| error.to_string())?,
        );
    }
    Ok(invocation)
}

/// One pinned model, as dsh addresses it: a provider route in the
/// profile tree and a model id that route serves. `<id>` alone is the
/// official DeepSeek route ([`served_route`]'s one rule, the compile's
/// pin reading it too); `<provider>/<id>` names another route the
/// profile declares — `dashscope/qwen3.8-max` for Model Studio. The
/// split is on the FIRST slash, exactly as decision 0036 ruling 2 reads
/// a concrete id: the route is the first segment and everything after
/// it is the id the route serves. That id may carry slashes of its own,
/// because an aggregator's catalogue names models as `<vendor>/<name>`
/// — `meta-contributor/meta/muse-spark-1.3-contributor` is the
/// `meta-contributor` route serving OpenRouter's `meta/muse-spark-…` —
/// and the driver has no business reading a vendor's naming as a
/// second route. Every segment is one plain identifier and none is
/// empty, so nothing that reaches the YAML overlay can open a row.
pub(crate) struct DshModel<'a> {
    pub(crate) provider: &'a str,
    pub(crate) model: &'a str,
}

pub(crate) fn parse_dsh_model(pinned: &str) -> Result<DshModel<'_>, String> {
    let plain = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
    };
    let (provider, model) = (dsh_route(pinned), split_route(pinned).1);
    if !plain(provider) || !model.split('/').all(plain) {
        return Err(
            "dsh driver: the pinned model is not `<id>` or `<provider>/<id>` of plain \
             identifiers (the id may carry slashes between plain segments)"
                .to_string(),
        );
    }
    Ok(DshModel { provider, model })
}

/// The pinned-model row of the seat overlay, in the loader-patch
/// grammar dsh composes after every bundle and profile layer, staged
/// over an injected file so the two ways staging can fail — no file, a
/// file that takes no bytes — are reachable from a test without a full
/// disk. The id is written into YAML verbatim, so it is confined to the
/// characters a model id is made of — a model name is data the operator
/// pinned, never a place to smuggle a second row into the tree.
/// The standalone model overlay stage, used by the staging-failure tests:
/// production composes the model row into the one per-seat overlay beside
/// the route rows.
#[cfg(test)]
fn dsh_model_overlay_in(
    model: &str,
    create: impl FnOnce() -> std::io::Result<tempfile::NamedTempFile>,
) -> Result<tempfile::NamedTempFile, String> {
    let body = dsh_model_row(model)?;
    let mut file = io_context(create(), "could not stage the dsh model overlay")?;
    io_context(
        file.write_all(body.as_bytes()),
        "could not write the dsh model overlay",
    )?;
    Ok(file)
}

/// The pinned-model row alone, so the one per-seat overlay can place the
/// validated route rows ahead of it (design D6 mechanism 1; AS3).
fn dsh_model_row(model: &str) -> Result<String, String> {
    let DshModel { provider, model } = parse_dsh_model(model)?;
    Ok(format!(
        "# Written by `brokkr driver dsh` for one seat: the pinned model, as the\n\
         # overlay dsh's launcher composes last. A patch replaces the targeted\n\
         # row's whole config, so the provider is restated beside the model.\n\
         - id: agent-default-model\n\
         \x20 config:\n\
         \x20   provider: {provider}\n\
         \x20   model: {model}\n"
    ))
}

/// A DSH storage refusal: its own fixed category, and the errno text the
/// HOST words the failure with — never the path that was tried.
///
/// The shared `io_context` interpolates the whole `io::Error`, and every
/// place this driver allocates storage allocates it beneath the operator's
/// own layout: the seat overlay and its settings document under `TMPDIR`,
/// the retained transcript root under the admitted DSH home. `tempfile`
/// reports a failed allocation as `<errno> at path "<directory>"`, so
/// passing that error through published the operator's temporary root or
/// harness home into a `Result.error` the seat reads back (AS3;
/// tasks 8.8(d)/8.10).
///
/// The errno arrives from the host's own `std::io::Error` rather than as a
/// literal number: the raw OS error where the host gave one, else the
/// kind's own words, which is what a wrapped error keeps. The categories
/// are unchanged — this replaces only what follows them.
fn dsh_storage_context<T>(result: std::io::Result<T>, context: &str) -> Result<T, String> {
    result.map_err(|error| {
        let errno = match error.raw_os_error() {
            Some(code) => std::io::Error::from_raw_os_error(code),
            None => std::io::Error::from(error.kind()),
        };
        format!("{context}: {errno}")
    })
}

/// The root over an injected creator, so the one way staging can fail
/// is reachable from a test without a full disk — and without a test
/// moving the harness home out from under every other test in the
/// process.
fn dsh_transcript_root_in(
    create: impl FnOnce() -> std::io::Result<std::path::PathBuf>,
) -> Result<std::path::PathBuf, String> {
    dsh_storage_context(create(), "could not stage the dsh session transcript root")
}

/// The overlay row that points dsh's session persistence at this seat's
/// own root, in the encoding an external line reader can follow. The
/// path is written as a single-quoted YAML scalar with its quotes
/// doubled, and a path that could open a line of its own is refused
/// rather than written — same discipline as the model id.
///
/// Accepted by the installed 0.1.0-rc.6 and re-measured on 0.1.2-rc.1
/// (2026-09-04: without `compression: none` that release writes
/// `session.jsonl.zstd`; with this row, the generation-addressed plain
/// file below): `dsh --profile headless --dump-config` composes this row
/// over the `session-persistence-jsonl` id that `@deepseek-ai/dsh-base`
/// already contributes (whose only default is `root:
/// dshHomePath('sessions')`), and a real headless session run with it
/// wrote a plain-text `<root>/--<cwd>--/session-<uuid>/session.v3.jsonl`
/// on the selected `0.1.5-rc.1` core — the layout `find_dsh_transcript`
/// walks and `DSH_TRANSCRIPT` names.
fn dsh_transcript_row(root: &std::path::Path) -> Result<String, String> {
    let root = root.to_string_lossy();
    if root.contains('\n') || root.contains('\r') {
        // The field, never the path: this root is composed beneath the
        // admitted DSH home, so echoing it hands the seat the operator's
        // home name and harness layout in a Result.error it can read
        // (AS3; tasks 8.8(d)/8.10).
        return Err(
            "dsh driver: the seat's transcript root spans more than one line, so it cannot be \
             written as one overlay scalar"
                .to_string(),
        );
    }
    Ok(format!(
        "# Written by `brokkr driver dsh` for one seat: this seat's session\n\
         # transcript, raw and line-readable, under a root only this seat\n\
         # writes — so the driver follows the right session by construction\n\
         # and never by scanning a shared directory for the newest file.\n\
         - id: session-persistence-jsonl\n\
         \x20 config:\n\
         \x20   root: '{}'\n\
         \x20   compression: none\n\
         \x20   packChunks: false\n",
        root.replace('\'', "''")
    ))
}

/// One overlay per seat carrying every row this driver pins: the
/// transcript root always, the model when one is pinned, and — when an
/// effort is pinned beside it — the settings row, pointed at a settings
/// document that is this seat's own. It is ONE patch file because
/// `--patch` is the launcher's only override channel and the seat's
/// argv stays as narrow as it was; the settings document is a second
/// file only because dsh reads a level from its settings layer and from
/// nowhere else.
#[derive(Debug)]
pub(crate) struct DshSeatOverlay {
    patch: tempfile::NamedTempFile,
    /// Held for the child's lifetime, never read back by this driver:
    /// dsh reads the document live, and a path that vanished mid-seat
    /// would be a level that vanished with it.
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "held for its Drop: dsh reads the settings file live while the seat runs"
        )
    )]
    settings: Option<tempfile::NamedTempFile>,
}

impl DshSeatOverlay {
    pub(crate) fn path(&self) -> &std::path::Path {
        self.patch.path()
    }
}

/// The git metadata a dsh `workspace-write` seat cannot reach, resolved
/// by the trusted driver before the seat starts (decision 0054). `None`
/// when the workspace's git directory already sits inside the writable
/// root, when the mode needs no writes, or when the workspace is not a
/// repository. The session cwd — not the repository toplevel — is the
/// provider's writable root, so a git directory outside it is the defect
/// whether the seat's cwd is a linked worktree or a subdirectory.
///
/// A scope this returns is not automatically served: `dsh_sandbox_row_for`
/// asks `scope_refusal` first, because only a linked worktree Git itself
/// created can be bound without widening the boundary (decision 0054
/// ruling 3).
fn dsh_git_runner_scope(
    workdir: &str,
    facts: &GitFacts,
    mode: &str,
) -> Option<dsh_sandbox::GitScope> {
    let common = facts.common_dir.as_ref()?;
    // The git paths are absolute; a relative `--repo .` resolves against
    // the driver's cwd, which is the workspace itself. Both sides are
    // canonicalized so a symlinked or nested spelling agrees with the
    // workspace dsh itself canonicalizes for its profile.
    let workspace = std::path::absolute(workdir).unwrap_or_else(|_| PathBuf::from(workdir));
    let workspace = std::fs::canonicalize(&workspace).unwrap_or(workspace);
    let common = std::fs::canonicalize(common).unwrap_or_else(|_| common.clone());
    if common.starts_with(&workspace) {
        return None;
    }
    if mode == "read-only" || mode == "danger-full-access" {
        return None;
    }
    let git_dir = facts.git_dir.clone().unwrap_or_else(|| common.clone());
    Some(dsh_sandbox::GitScope {
        workspace,
        git_dir: std::fs::canonicalize(&git_dir).unwrap_or(git_dir),
        common_dir: common,
    })
}

/// The scoped-runner row for one seat, the scope it was written for and
/// the host state it names, or `None` when the seat's git metadata
/// already sits inside the writable workspace. A seat whose linked
/// worktree cannot reach its git directory refuses here, before it spends
/// an implementation.
///
/// The caller must hold the staged store for the seat's whole life:
/// dropping it unlinks the private common directory every command in the
/// seat is writing into, and the empty file they mount over `config` and
/// `config.worktree`. It is handed to `promote_seat_commits` afterwards,
/// which is how the seat's branch reaches the shared repository.
fn dsh_sandbox_row_for(
    workdir: &str,
    facts: &GitFacts,
    mode: &str,
) -> Result<Option<(String, dsh_sandbox::GitScope, dsh_sandbox::SeatGitStore)>, String> {
    let Some(scope) = dsh_git_runner_scope(workdir, facts, mode) else {
        return Ok(None);
    };
    // A layout the scoped runner will not serve refuses here, before the
    // seat spends an implementation, rather than at the seat's first
    // commit (decision 0054).
    if let Some(problem) = dsh_sandbox::scope_refusal(&scope) {
        return Err(format!("dsh driver: {problem}"));
    }
    // An override that cannot be read refuses by name before anything is
    // looked up (#355).
    let program = dsh_runner_program().map_err(|refused| format!("dsh driver: {refused}"))?;
    let bwrap = dsh_bwrap()?;
    let staged = dsh_sandbox::stage_seat_store(&scope)?;
    let row = dsh_sandbox::sandbox_row(&program, &bwrap, &staged, &scope)?;
    Ok(Some((row, scope, staged)))
}

/// The bwrap binary the scoped runner needs, or the refusal that names
/// why the seat cannot start. A present-but-unusable bubblewrap is not
/// support: dsh would have fallen back to its Landlock rung, which
/// cannot express an extra writable root either. The path is absolute,
/// so the runner executes exactly this binary rather than searching
/// `PATH` again inside the seat.
#[cfg(target_os = "linux")]
fn dsh_bwrap_on(path: &std::ffi::OsStr) -> Result<PathBuf, String> {
    let bwrap = crate::hands::bwrap_on(path).map_err(|problem| {
        format!(
            "dsh driver: {problem}; a linked worktree's git metadata lies outside the seat's \
             writable workspace and this driver will not run the seat without a scoped runner"
        )
    })?;
    let bwrap = std::fs::canonicalize(&bwrap).unwrap_or(bwrap);
    dsh_sandbox::require_usable_bwrap(&bwrap)?;
    Ok(bwrap)
}

#[cfg(target_os = "linux")]
fn dsh_bwrap() -> Result<PathBuf, String> {
    dsh_bwrap_on(&std::env::var_os("PATH").unwrap_or_default())
}

#[cfg(not(target_os = "linux"))]
fn dsh_bwrap() -> Result<PathBuf, String> {
    Err(format!(
        "dsh driver: this host ({}) has no bubblewrap-compatible runner for a linked \
         worktree's git metadata; use a standalone checkout, or a realm boundary that can \
         write the git directory",
        std::env::consts::OS
    ))
}

/// The runner program the sandbox row names: the override a test or a
/// non-`PATH` installation sets, else this binary, else the name a
/// `PATH` lookup resolves. The `dsh-sandbox-runner` verb is appended by
/// the row, never stored here. The executable arrives as the host's own
/// answer rather than as a rendered error, so the one way it can fail
/// needs no translation step of its own.
fn dsh_runner_program_from(
    override_value: Option<String>,
    executable: std::io::Result<PathBuf>,
) -> String {
    if let Some(program) = override_value {
        return program;
    }
    match executable {
        Ok(path) => path.to_string_lossy().into_owned(),
        Err(_) => Override::DshRunner.fallback().to_string(),
    }
}

/// The runner program, or the refusal of an override that cannot be read
/// (#355): unreadable is never unset, which would run this binary in
/// place of the pin.
fn dsh_runner_program() -> Result<String, OverrideError> {
    Ok(dsh_runner_program_from(
        crate::overrides::read_set(Override::DshRunner)?,
        std::env::current_exe(),
    ))
}

/// This seat's settings document: the pinned model restated as a
/// complete default-model selection with the pinned level on it. dsh
/// 0.1's `agent-default-model` package keeps `reasoningEffort` out of
/// its composition config on purpose and reads it from the settings
/// section instead, where a complete selection wins over the
/// composition row (measured 2026-09-05 on 0.1.2-rc.1). dsh 0.2 reads
/// the composition row instead, so the model row carries the level too
/// (`dsh_effort::model_row`; decision 0035 addendum 2026-10-17). The
/// level is `dsh_effort::pinned_level`'s scalar, as on that row.
fn dsh_effort_settings_in(
    model: &str,
    effort: &str,
    create: impl FnOnce() -> std::io::Result<tempfile::NamedTempFile>,
) -> Result<tempfile::NamedTempFile, String> {
    let DshModel { provider, model } = parse_dsh_model(model)?;
    let effort = dsh_effort::pinned_level(effort)?;
    let mut file = dsh_storage_context(create(), "could not stage the dsh seat settings")?;
    let body = format!(
        "# Written by `brokkr driver dsh` for one seat: the effort pin, in the\n\
         # settings section dsh 0.1 reads over its composition. dsh 0.1's\n\
         # composition row cannot carry a level by its own design, so the\n\
         # selection is restated here whole, with the level on it.\n\
         agent-default-model:\n\
         \x20 provider: {provider}\n\
         \x20 model: {model}\n\
         \x20 reasoningEffort: {effort}\n"
    );
    dsh_storage_context(
        file.write_all(body.as_bytes()),
        "could not write the dsh seat settings",
    )?;
    Ok(file)
}

/// The overlay row that points dsh's settings provider at this seat's
/// own document. The row's whole config is its path (measured on
/// 0.1.2-rc.1: `@deepseek-ai/dsh-settings-file` takes `path`, defaulting
/// to `<harness home>/settings.yaml`), so replacing it restates nothing
/// else. It does mean the seat reads no operator settings document,
/// and that is the point: a seat's level is the seat's, not whatever
/// the operator's own document last said.
fn dsh_settings_row(path: &std::path::Path) -> Result<String, String> {
    let path = path.to_string_lossy();
    if path.contains('\n') || path.contains('\r') {
        // The field, never the path — the transcript row's rule, for the
        // same reason: this document is staged beneath the operator's own
        // temporary root, so echoing its path hands the seat that root's
        // name in a `Result.error` it can read (AS3; tasks 8.8(d)/8.10).
        return Err(
            "dsh driver: the seat's settings path spans more than one line, so it cannot be \
             written as one overlay scalar"
                .to_string(),
        );
    }
    Ok(format!(
        "# Written by `brokkr driver dsh` for one seat: the settings document\n\
         # carrying this seat's effort, as the settings row's whole config.\n\
         - id: settings\n\
         \x20 config:\n\
         \x20   path: '{}'\n",
        path.replace('\'', "''")
    ))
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

/// `session` is the prior session the engine handed back for this seat
/// (decision 0030), or `None` for the cold start every attempt was
/// before it. Claude, Lanetally, Codex, Dsh and Agy pass it to their launch;
/// Exec and Qoder declare no `resume`, and `start::reoffered` refuses theirs.
/// Whether the start sent a result: one that did not ends the driver.
fn run_seat(
    kind: AdapterKind,
    extra: &[String],
    start: &Value,
    session: Option<&str>,
    send: &mut impl FnMut(Body),
) -> bool {
    // The driver's override is read once, here, and the launch runs what
    // was read. A refused read never reaches the closure: `run_seat_with`
    // fails the start before it invokes anything, so the empty default is
    // never launched (`a_current_override_that_is_not_unicode_runs_nothing`).
    let pin = crate::overrides::read(Override::of_driver(kind));
    let gate = pin.clone().map(drop);
    let binary = pin.unwrap_or_default();
    // A malformed marker never reaches here: `run_seat_with` refuses it
    // before it invokes anything, so this is only the present-and-true
    // case.
    let probe = matches!(probe::requested(start), Ok(true));
    lost::answered(send, |mut send| {
        run_seat_with(
            kind,
            gate,
            start,
            &mut send,
            |prompt, input, bound, mut emit| {
                let pinned = Pinned {
                    binary: &binary,
                    extra,
                };
                invoke_with_stager(
                    kind,
                    pinned,
                    prompt,
                    input,
                    session,
                    bound,
                    probe,
                    &mut emit,
                    stage_prompt,
                )
            },
        );
    })
}

/// The one choke point a refusal's evidence passes through before it
/// crosses the driver boundary (decision 0012): every invocation path,
/// ordinary seat and probe alike, reports its refusal through this.
fn masked_refusal(
    refusal: Option<PreSessionRefusal>,
    bindings: &[secret::BoundSecret],
) -> Option<PreSessionRefusal> {
    refusal.map(|refusal| {
        // Masking is the LAST rewrite (decision 0012). A prefix of the
        // masked text holds no substring the whole lacks, so a pure
        // truncation to the reader's bound cannot rebuild a value; any
        // other rewrite after the mask — a whitespace collapse, say —
        // could rejoin a value the mask left split. So the only bound
        // applied after masking is `chars().take`, at a char boundary.
        // Masking replaces a value with its bound NAME, and a name longer
        // than the value can grow the line past the reader's bound, so it
        // must be cut (decision 0103 ruling 1(a), #991 fix round b).
        // Under the bound the masked words cross byte for byte.
        let masked = secret::mask_text(refusal.words().as_bytes(), bindings);
        let words = if masked.chars().count() > crate::REFUSAL_WORDS_LIMIT {
            masked.chars().take(crate::REFUSAL_WORDS_LIMIT).collect()
        } else {
            masked
        };
        // The words were non-empty and masking never empties a line, so
        // the truncation cannot hand the reader an empty `words` to refuse.
        refusal.with_words(words)
    })
}

/// `run_seat` over the ONE thing it delegates: the invocation itself.
/// Everything else a seat's terminal result turns on lives in this body —
/// the prompt and secret bindings, decision 0053's checkpoint buffer, the
/// delivered-file fact and the unsettled-launch guard — so a test that
/// drives a real synthetic child through here meets production's own
/// terminal rule, not a copy of it.
#[expect(clippy::too_many_lines, reason = "baseline 2026-09, #288")]
fn run_seat_with(
    kind: AdapterKind,
    gate: Result<(), OverrideError>,
    start: &Value,
    send: &mut impl FnMut(Body),
    invoke: impl FnOnce(
        &str,
        &Value,
        &[secret::BoundSecret],
        &mut dyn FnMut(&Emitted),
    ) -> Result<Invocation, String>,
) {
    let input = start.get("input").cloned().unwrap_or(json!({}));
    let effect_id = start["effect_id"].as_str().unwrap_or("").to_string();
    let attempt_id = start["attempt_id"].as_str().unwrap_or("").to_string();
    // Decision 0103 ruling 4(a): a start's probe marker is typed here,
    // before anything launches. A present field that is not the marker is
    // refused by name, never read as an ordinary attempt.
    let probe = match probe::requested(start) {
        Ok(probe) => probe,
        Err(refusal) => {
            probe::refused_start(send, effect_id, attempt_id, refusal.to_string());
            return;
        }
    };
    // #372: a start with no correlation, a retired override (#355) or a
    // model seat whose charter cannot be read launches nothing. The refusal
    // is `result: failed` with NO `accepted` and NO checkpoint — decision
    // 0053's failure to start — and it comes before the secret store is
    // opened, so no other refusal can put an `accepted` ahead of it.
    let prompt = match start_prompt(&effect_id, &attempt_id, gate, &input, kind) {
        Ok(prompt) => prompt,
        Err(refusal) => {
            probe::refused_start(send, effect_id, attempt_id, refusal.to_string());
            return;
        }
    };
    // Decision 0053: `accepted` is withheld until a checkpoint proves a
    // turn began. A provider that refuses before its first turn sends
    // `result: failed` with NO `accepted` and NO checkpoint — exactly the
    // engine's structural fail-to-start predicate, so the chain advances
    // as it does for a driver the machine cannot reach at all. Every
    // other path sends `accepted` exactly as it did before, so nothing
    // widens but the refusal decision 0016 already calls a failure to
    // start; a refusal after the first turn is still a mid-session
    // failure under 0016.
    let mut accepted_sent = false;
    // A checkpoint is withheld until one proves work began. The rows a
    // driver writes before the session opens — the transcript locator and
    // the codex/dsh launch row — are buffered, flushed once the attempt
    // crosses the boundary, and dropped when it refused to start.
    let mut began_work = false;
    let mut buffered: Vec<(Step, Value)> = Vec::new();
    let result_path = input
        .get("result_path")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    if let Some(parent) = std::path::Path::new(&result_path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }

    // Sealed secret bindings (decision 0012): every DECLARED name is
    // resolved before spawn — template references are only the optional
    // argv-side spelling. A missing name (or unreadable store) refuses
    // the attempt determinately, naming the secret and the store path,
    // never an empty-string injection.
    let bindings = match route_credential::resolve_attempt_bindings(kind, &input) {
        Ok(bindings) => bindings,
        Err(error) => {
            // A missing secret or unreadable store is a determinate
            // configuration refusal, not a provider's. It keeps the attempt's
            // `accepted` exactly as it always was, so the fail-to-start
            // boundary moves for a provider refusal and for nothing else. The
            // driver has not spawned, so no turn can have begun.
            probe::determinate_failure(send, &effect_id, &attempt_id, error.to_string());
            return;
        }
    };

    // Rebuild unit 18 (design D7): an engine launch that names a charter
    // and carries none of its verified text is refused BEFORE anything is
    // invoked, so no prompt is ever sent around an empty or reread
    // charter: `render_prompt` above reopened no path for it. A
    // determinate refusal like a missing secret's: the driver has not
    // spawned, so no turn can have begun.
    if input.get("native_controls").is_some() {
        if let Err(error) = crate::native_controls::verified_role(&input) {
            probe::determinate_failure(send, &effect_id, &attempt_id, error);
            return;
        }
    }
    // Streamed telemetry: each seat-turn the claude arm folds out of
    // stream-json becomes a live protocol checkpoint on this attempt.
    lost::invoking();
    let invocation = match invoke(&prompt, &input, &bindings, &mut |data: &Emitted| {
        // A probe's rows are not streamed: its one answer is reported
        // after the invocation, as the checkpoint that answer emitted
        // (decision 0103 ruling 4(a)). Streaming a `turn.started` here
        // would make it look like an answer.
        if probe {
            return;
        }
        let starts = begins_work(data.step);
        let row = seat_row(kind, &bindings, &data.row);
        if began_work || starts {
            began_work = true;
            probe::accept_and_flush(
                send,
                &effect_id,
                &attempt_id,
                &mut accepted_sent,
                &mut buffered,
            );
            send(Body::Checkpoint {
                effect_id: effect_id.clone(),
                attempt_id: attempt_id.clone(),
                data: row,
            });
        } else {
            buffered.push((data.step, row));
        }
    }) {
        Ok(invocation) => invocation,
        Err(error) => {
            // A driver that could not be invoked at all never opened a
            // turn, but it is not a CLASSIFIED provider refusal: keep
            // `accepted` exactly as it always was, so only the refusal
            // moves the fail-to-start boundary. A probe admits no
            // `accepted`, so its failure carries none.
            if !accepted_sent && !probe {
                send(Body::Accepted {
                    effect_id: effect_id.clone(),
                    attempt_id: attempt_id.clone(),
                    session_ref: None,
                });
                for (_, row) in buffered.drain(..) {
                    send(Body::Checkpoint {
                        effect_id: effect_id.clone(),
                        attempt_id: attempt_id.clone(),
                        data: row,
                    });
                }
            }
            lost::invocation_failed(send, effect_id, attempt_id, error);
            return;
        }
    };
    // A probe reports its one answer, its typed refusal, or neither. Its
    // refusal travels exactly as an ordinary attempt's does (decision 0103
    // rulings 1(a) and 4(a)).
    if probe {
        let Invocation {
            answer, refusal, ..
        } = invocation;
        probe::report_answer(
            send,
            kind,
            &bindings,
            effect_id,
            attempt_id,
            answer,
            masked_refusal(refusal, &bindings),
        );
        return;
    }
    let Invocation {
        exit_code,
        mut session_meta,
        notes,
        stderr,
        state,
        refusal,
        answer: _,
        launch,
        result_exists,
    } = invocation;
    // The same choke point for what the folds kept aside: the session
    // record and a provider's refusal prose both come from the child's
    // stream and both can reach the journal. stdout, stderr and state
    // were masked on raw bytes where they were captured.
    for value in session_meta.values_mut() {
        secret::mask_json(value, &bindings);
    }
    let refusal = masked_refusal(refusal, &bindings);
    // A provider refusal before the first turn is a determinate failure
    // to start (decision 0053): `result: failed`, no `accepted`, no
    // checkpoint, and the reason is the result's error so the journal
    // keeps the refused attempt and why the chain descends. The buffered
    // pre-session rows are dropped with it — a checkpoint would put the
    // attempt on 0016's other side — so the reason carries the transcript
    // locator instead. That pointer is the evidence #219 was diagnosed
    // from, and a refused attempt that named nowhere to look would make
    // the next such diagnosis start from scratch.
    //
    // Two facts have to agree before an attempt is thrown away as a
    // refusal to start: no work checkpoint, and no delivery. A classifier
    // reads its harness's machine fields, not the seat's own contract, so
    // if a record it read as a refusal is overtaken by a clean exit with
    // the result file written, the delivered work is the fact and the
    // refusal was a notice. No measured CLI both refuses and delivers —
    // `began_work` catches every shape #219 saw — so this is the second
    // wall, and it is the one that keeps the single asserted shape
    // (`rate_limit_event`, which a newer CLI may yet emit as an advisory
    // rather than a rejection) from ever discarding a seat's work.
    //
    // A signal or an unsettled launch is read before any refusal is: either
    // leaves no result, whatever the stream classified (`lost`).
    if let Some(reason) = lost::refusal_to_start(
        refusal,
        began_work,
        || result_exists.unwrap_or_else(|| std::fs::metadata(&result_path).is_ok()),
        exit_code,
        launch,
    ) {
        let stderr_tail_start = stderr_tail_start(&stderr);
        eprint!("{}", &stderr[stderr_tail_start..]);
        let error = match transcript_locator(&session_meta) {
            Some(locator) => format!("{reason} [transcript {locator}]"),
            None => reason.to_string(),
        };
        send(Body::Result {
            refusal: Some(reason),
            effect_id,
            attempt_id,
            status: ResultStatus::Failed,
            result: None,
            error: Some(error),
        });
        return;
    }
    // Every non-refusal path reports `accepted` exactly as it always
    // did, flushing the pre-session rows buffered while the session was
    // opening.
    probe::accept_and_flush(
        send,
        &effect_id,
        &attempt_id,
        &mut accepted_sent,
        &mut buffered,
    );
    // A rejoin that never confirmed the exact offered root — or that
    // named a DIFFERENT one — has an unknown session, whatever the
    // process exited with and whatever it wrote. Design D7: a missing
    // required exact-root confirmation makes the attempt failed, never a
    // successful guessed rejoin, and the adapter spends no cold
    // replacement on it. The delivered file, if any, is left on disk for
    // diagnosis; it is not this attempt's accepted work. The harness ran,
    // so the attempt ends with no result (`lost`).
    if launch.is_unsettled() {
        lost::unsettled(launch);
        return;
    }
    let served_model = if kind == AdapterKind::Exec {
        MODEL_NOT_APPLICABLE.to_string()
    } else {
        session_meta
            .get("model")
            .and_then(Value::as_str)
            .and_then(model_token)
            .unwrap_or_else(|| MODEL_NOT_REPORTED.to_string())
    };
    // The effort the harness echoed, on the same terms and with the same
    // sentinels — the last level a fold read for this seat, or the
    // absence spelled out. Never the pin: a bundle's `--effort` says what
    // was ASKED for, and this field says what a layer of profiles,
    // plugins and provider routes actually applied (decision 0035
    // rulings 3 and 6, which keep the two apart deliberately).
    let applied_effort = if kind == AdapterKind::Exec {
        EFFORT_NOT_APPLICABLE.to_string()
    } else {
        applied_harness_effort(&session_meta)
    };
    let stderr_tail_start = stderr_tail_start(&stderr);
    eprint!("{}", &stderr[stderr_tail_start..]);
    let mut checkpoint = Map::new();
    checkpoint.insert(
        "step".into(),
        Value::String(format!("{}-session-finished", driver_name(kind))),
    );
    checkpoint.insert("exit_code".into(), Value::from(exit_code));
    let result_record = session_meta.clone();
    checkpoint.extend(session_meta);
    // Inserted after driver metadata: this field is always the normalized
    // provider report, never a configured default supplied by the seat.
    checkpoint.insert("model".into(), Value::String(served_model.clone()));
    checkpoint.insert("effort".into(), Value::String(applied_effort.clone()));
    // Ledger-capture marker: a source-literal CONSTANT, never
    // data-derived, inserted AFTER the session_meta extend so
    // last-write-wins guarantees no stream-derived key can ever shadow
    // it. "Priceable in the LaneTally ledger", not "priced" —
    // total_cost_usd above stays the harness-reported list price.
    if kind == AdapterKind::Lanetally {
        checkpoint.insert("capture".into(), Value::String("lanetally".into()));
    }
    send(Body::Checkpoint {
        effect_id: effect_id.clone(),
        attempt_id: attempt_id.clone(),
        data: Value::Object(checkpoint),
    });

    // A signal leaves no result, a dialect step's included (`lost`).
    if lost::by_signal(exit_code) {
        return;
    }
    if let Some(dialect) = input.get("dialect_exec") {
        let success = dialect
            .get("success_result")
            .and_then(Value::as_str)
            .unwrap_or("drafted");
        let failure = dialect
            .get("failure_result")
            .and_then(Value::as_str)
            .unwrap_or("fail");
        let mut result = json!({
            "result": if exit_code == 0 { success } else { failure },
            "inputs": {"change": dialect.get("change").cloned().unwrap_or(Value::Null)},
            "notes": notes,
            "model": served_model,
            "effort": applied_effort,
        });
        if let Some(state) = state {
            result["state"] = Value::String(state);
        }
        send(Body::Result {
            refusal: None,
            effect_id,
            attempt_id,
            status: ResultStatus::Succeeded,
            result: Some(result),
            error: None,
        });
        return;
    }

    if exit_code != 0 {
        send(Body::Result {
            refusal: None,
            effect_id,
            attempt_id,
            status: ResultStatus::Failed,
            result: None,
            error: Some(format!("agent CLI exited {exit_code}")),
        });
        return;
    }
    let Ok(raw) = std::fs::read(&result_path) else {
        lost::no_result_file();
        return;
    };
    // Masking choke point, third surface (decision 0012, layer 5): the
    // child-written result payload rides Body::Result into the
    // append-only journal via EffectSucceeded — a child that echoes
    // $TOKEN into its notes must not put plaintext there. Raw bytes
    // first, string conversion second.
    // Parsed FIRST and masked second: a bound value with a character JSON
    // escapes never appears verbatim in the escaped bytes, so a raw-bytes
    // pass would miss it and the parse would decode it back to plaintext.
    let raw = String::from_utf8_lossy(&raw);
    // Typed-invalid on purpose when unparseable: the engine parks with
    // raw evidence (decision 0001); adapters repair nothing. The parse
    // error is masked too, since it is the one string here that can quote
    // the file.
    let mut seat_result = match serde_json::from_str::<Value>(&raw) {
        Ok(mut result) => {
            secret::mask_json(&mut result, &bindings);
            result
        }
        Err(error) => {
            json!({"__unparseable_result_file__": secret::mask_text(error.to_string().as_bytes(), &bindings)})
        }
    };
    // Result contracts are objects. Enrich the driver's copy with the
    // provider report after masking/parsing so seat-authored content can
    // neither forge nor suppress the model in the final result.
    if let Some(result) = seat_result.as_object_mut() {
        result.insert("model".into(), Value::String(served_model));
        result.insert("effort".into(), Value::String(applied_effort));
        apply_result_record(kind, result, &result_record);
    }
    send(Body::Result {
        refusal: None,
        effect_id,
        attempt_id,
        status: ResultStatus::Succeeded,
        result: Some(seat_result),
        error: None,
    });
}

/// Overlay driver-folded accounting onto the seat's result object. Model
/// harness adapters own [`RESULT_RECORD_FIELDS`] and strip any key absent from
/// `result_record` so seat-authored JSON cannot forge omitted fields; `Exec`
/// scripts carry no harness stream fold, so script-authored fields pass through
/// to the store's `seat-record` validation fence.
fn apply_result_record(
    kind: AdapterKind,
    result: &mut Map<String, Value>,
    result_record: &Map<String, Value>,
) {
    let strip_unreported = match kind {
        AdapterKind::Exec => false,
        AdapterKind::Claude
        | AdapterKind::Lanetally
        | AdapterKind::Codex
        | AdapterKind::Dsh
        | AdapterKind::Qoder
        | AdapterKind::Agy => true,
    };
    for key in RESULT_RECORD_FIELDS {
        match result_record.get(key) {
            Some(value) => {
                result.insert(key.into(), value.clone());
            }
            None if strip_unreported => {
                result.remove(key);
            }
            None => {}
        }
    }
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
                let (effect_id, attempt_id) = (field("effect_id"), field("attempt_id"));
                // The offer is consumed here whatever happens to it, so
                // a handle can never reach a later start.
                let offered = std::mem::replace(&mut offer, OfferState::None);
                match start::admitted(&message, confine, offered, &effect_id, &attempt_id) {
                    // A start that sent no result ends the driver (`lost`).
                    Ok(session) => {
                        if !run_seat(kind, extra, &message, session.as_deref(), &mut send) {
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

/// The adapter main loop over the process's stdio. On Linux the driver is its
/// harness tree's subreaper, and its reaper starts first (#1133).
pub fn serve(kind: AdapterKind, extra: Vec<String>, confine: Confine) -> std::io::Result<()> {
    // The agy driver's gate mode answers one hook call and serves nothing.
    if let Some(listed) = agy::gate_listed(kind, &extra) {
        return agy::gate(listed, std::io::stdin().lock(), std::io::stdout());
    }
    #[cfg(target_os = "linux")]
    crate::process::reaper::start();
    let input = std::io::stdin().lock();
    serve_with(kind, &extra, input, std::io::stdout(), confine)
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
