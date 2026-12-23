//! Partial index specifications and shared SQL predicates for `brokkr_events`
//! (decision 0071 ruling 5).

use brokkr_core::envelope::EventType;
use brokkr_core::fold::TERMINAL_EVENTS;
use brokkr_store::ports::SEAT_CANDIDATE_KINDS;

pub(super) const EVENT_TABLE: &str = "brokkr_events";

pub(super) struct ExtraIndexSpec {
    pub(super) name: &'static str,
    pub(super) create_sql: String,
    pub(super) required_tokens: Vec<String>,
}

pub(super) fn event_log_extra_indexes() -> Vec<ExtraIndexSpec> {
    let seq = "(run_id, seq)";
    vec![
        event_candidate_index("brokkr_events_terminal_idx", terminal_event_names()),
        event_candidate_index(
            "brokkr_events_seat_candidates_idx",
            event_names(SEAT_CANDIDATE_KINDS),
        ),
        event_log_index(
            "brokkr_events_started_idx",
            seq,
            FIRST_STARTED_PREDICATE,
            ["envelope is null", "'run/started'", "event_type"],
        ),
        event_log_index(
            "brokkr_events_checkpoint_attempt_idx",
            &format!("(run_id, ({CHECKPOINT_ATTEMPT_KEY_EXPR}), seq)"),
            CHECKPOINT_PREDICATE,
            [
                "md5(",
                "'effect/checkpointed'",
                "'attempt_id'",
                "envelope is not null",
                "event_type",
            ],
        ),
        event_log_index(
            "brokkr_events_nul_envelope_idx",
            seq,
            "envelope IS NULL",
            ["envelope is null"],
        ),
    ]
}

/// Candidate `run/started` predicate over `brokkr_events` (including
/// `envelope IS NULL` for `\u0000`-bearing rows and both `envelope->>'type'`
/// and `event_type`), shared by `brokkr_events_started_idx` and
/// `event_log::load_first_started` (decision 0071 ruling 5). Callers always
/// parse canonical `envelope_json` to decide event type and payload.
pub(crate) const FIRST_STARTED_PREDICATE: &str =
    "envelope IS NULL OR (envelope->>'type') = 'run/started' OR event_type = 'run/started'";

/// Candidate non-NUL `effect/checkpointed` predicate over `brokkr_events`,
/// shared by `brokkr_events_checkpoint_attempt_idx` and
/// `event_log::load_marked_members` (decision 0071 ruling 5). NUL-bearing rows
/// (`envelope IS NULL`) are indexed separately by
/// `brokkr_events_nul_envelope_idx`, and callers always parse canonical
/// `envelope_json` before recording any checkpoint mark.
pub(crate) const CHECKPOINT_PREDICATE: &str =
    "envelope IS NOT NULL AND ((envelope->>'type') = 'effect/checkpointed' OR event_type = 'effect/checkpointed')";

/// Fixed-width (32-byte MD5) checkpoint `attempt_id` expression over JSONB
/// `brokkr_events.envelope`: avoids PostgreSQL's 2704-byte B-tree tuple
/// ceiling for 16 KiB+ `attempt_id` values without calling `json ->>` on
/// `\u0000`-bearing `envelope_json` (which raises SQLSTATE `22P05`). Shared by
/// `brokkr_events_checkpoint_attempt_idx` and `event_log::load_marked_members`
/// (decision 0071 ruling 5).
pub(crate) const CHECKPOINT_ATTEMPT_KEY_EXPR: &str = "md5(COALESCE(
    CASE WHEN jsonb_typeof(envelope->'payload'->'attempt_id') = 'string'
         THEN envelope->'payload'->>'attempt_id'
    END,
    ''
))";

/// Candidate terminal-event predicate over `brokkr_events` (including
/// `envelope IS NULL` for `\u0000`-bearing rows so PostgreSQL never runs
/// `json ->>` on `\u0000` payloads). Shared by `brokkr_events_terminal_idx`
/// and `event_log::load_terminal_status` (decision 0071 ruling 5). Callers
/// always parse canonical `envelope_json` to confirm terminal status.
pub(crate) fn terminal_predicate() -> String {
    event_candidate_predicate(&terminal_event_names())
}

/// Seat-record candidates, including NUL-bearing rows and either stored
/// representation of the event type. Validation reads the canonical envelope.
pub(crate) fn seat_candidate_predicate() -> String {
    event_candidate_predicate(&event_names(SEAT_CANDIDATE_KINDS))
}

fn terminal_event_names() -> Vec<String> {
    event_names(TERMINAL_EVENTS.map(|(event, _)| event))
}

fn event_names<const N: usize>(events: [EventType; N]) -> Vec<String> {
    events.map(|event| format!("'{}'", event.as_str())).into()
}

fn event_candidate_predicate(names: &[String]) -> String {
    let list = names.join(", ");
    format!("envelope IS NULL OR (envelope->>'type') IN ({list}) OR event_type IN ({list})")
}

fn event_candidate_index(name: &'static str, mut names: Vec<String>) -> ExtraIndexSpec {
    let predicate = event_candidate_predicate(&names);
    names.extend(["envelope is null".into(), "event_type".into()]);
    event_log_index(name, "(run_id, seq)", &predicate, names)
}

fn event_log_index(
    name: &'static str,
    keys: &str,
    predicate: &str,
    tokens: impl IntoIterator<Item = impl Into<String>>,
) -> ExtraIndexSpec {
    ExtraIndexSpec {
        name,
        create_sql: format!(
            "CREATE INDEX IF NOT EXISTS {name} ON {EVENT_TABLE} {keys} WHERE {predicate}"
        ),
        required_tokens: tokens.into_iter().map(Into::into).collect(),
    }
}
