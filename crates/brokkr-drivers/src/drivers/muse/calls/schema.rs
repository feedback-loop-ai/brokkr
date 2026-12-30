//! Closed member table for every recorded Muse envelope, wrapper, row,
//! hook input, and gate decision. Production enforces required presence
//! and JSON types from this single table; tests verify it matches the record.

use serde_json::Value;

use super::JsonSource;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) struct Types(u8);

impl Types {
    pub(in super::super) const NULL: Self = Self(1 << 0);
    pub(in super::super) const BOOL: Self = Self(1 << 1);
    pub(in super::super) const INT: Self = Self(1 << 2);
    pub(in super::super) const STR: Self = Self(1 << 3);
    pub(in super::super) const ARRAY: Self = Self(1 << 4);
    pub(in super::super) const OBJECT: Self = Self(1 << 5);

    pub(in super::super) const fn or(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub(in super::super) fn of(value: &Value) -> Self {
        match value {
            Value::Null => Self::NULL,
            Value::Bool(_) => Self::BOOL,
            Value::Number(num) if num.is_i64() => Self::INT,
            Value::Number(_) => Self(0),
            Value::String(_) => Self::STR,
            Value::Array(_) => Self::ARRAY,
            Value::Object(_) => Self::OBJECT,
        }
    }

    pub(in super::super) fn matches(self, value: &Value) -> bool {
        (self.0 & Self::of(value).0) != 0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum OutcomeSite {
    /// `tool.result.correlation_facts.outcome`: `"success"` or `"failure"`.
    Correlation,
    /// `RESULT_TEXT.terminal_status` and `task_completion.terminal.kind`:
    /// `"completed"`.
    Completed,
    /// `tool_batch.effect.terminal.outcome.kind`: `"completed"`. It says that the
    /// effect ran to its end; the `task_completion` beside it, which is required,
    /// says how the task ended.
    Effect,
    /// `tool_batch.effect.terminal.outcome.task_completion.kind`:
    /// `"complete"` or `"terminal"` (whose nested `terminal.kind` carries the outcome).
    TaskCompletion,
}

#[derive(Clone, Copy)]
pub(in super::super) enum Field {
    Id,
    TaskId,
    IdempotencyKey,
    Tool,
    TaskKind,
    Operation,
    PolicyDecision,
    Phase,
    FailureReason,
    Command,
    Path,
    Workdir,
    Artifact,
    ArtifactId,
    ArtifactUri,
    Subject,
    Outcome(OutcomeSite),
    ExitCode,
    Fixed(super::Outcome),
    FixedTask(super::TaskTerminal),
    Args,
    ResultText,
    OutputChunk,
    StringList,
    EmptyList,
    /// A list of `write_todos` items.
    Todos,
    /// Exactly this text.
    Word(&'static str),
    Object(&'static Shape),
    /// An object read by its shape unless its `kind` is `failed`, a body no
    /// capture shows (decision 0173 ruling 9).
    Settled(&'static Shape),
    List(&'static Shape),
    ObjectOrList(&'static Shape, &'static Shape),
    Ignored(&'static str),
}

pub(in super::super) struct Member {
    pub(in super::super) key: &'static str,
    pub(in super::super) role: Field,
    pub(in super::super) types: Types,
    pub(in super::super) required: bool,
}

pub(in super::super) struct Shape {
    pub(in super::super) members: &'static [Member],
}

impl Shape {
    pub(super) fn member(&self, key: &str) -> Option<&'static Member> {
        self.members.iter().find(|member| member.key == key)
    }
}

pub(in super::super) struct RowSpec {
    pub(in super::super) tag: &'static str,
    pub(in super::super) payload_kind: &'static str,
    pub(in super::super) event_kind: &'static str,
    pub(in super::super) shape: &'static Shape,
    pub(in super::super) ignored_reason: Option<&'static str>,
}

macro_rules! row_spec {
    ($tag:expr, $payload_kind:expr, $event_kind:expr, $shape:expr, $reason:expr) => {
        $crate::drivers::muse::calls::schema::RowSpec {
            tag: $tag,
            payload_kind: $payload_kind,
            event_kind: $event_kind,
            shape: $shape,
            ignored_reason: $reason,
        }
    };
}

macro_rules! audited_row {
    ($tag:expr, $payload_kind:expr, $event_kind:expr, $shape:expr $(,)?) => {
        row_spec!($tag, $payload_kind, $event_kind, $shape, None)
    };
}

macro_rules! ignored_row {
    ($tag:expr, $payload_kind:expr, $event_kind:expr, $shape:expr, $reason:expr $(,)?) => {
        row_spec!($tag, $payload_kind, $event_kind, $shape, Some($reason))
    };
}

macro_rules! member {
    ($key:expr, $role:expr, $types:expr, $required:expr) => {
        Member {
            key: $key,
            role: $role,
            types: $types,
            required: $required,
        }
    };
}

macro_rules! req {
    ($key:expr, $role:expr, $types:expr) => {
        member!($key, $role, $types, true)
    };
}

macro_rules! opt {
    ($key:expr, $role:expr, $types:expr) => {
        member!($key, $role, $types, false)
    };
}

macro_rules! ign_req {
    ($key:expr, $types:expr, $reason:expr) => {
        req!(
            $key,
            $crate::drivers::muse::calls::schema::Field::Ignored($reason),
            $types
        )
    };
}

macro_rules! ign_opt {
    ($key:expr, $types:expr, $reason:expr) => {
        opt!(
            $key,
            $crate::drivers::muse::calls::schema::Field::Ignored($reason),
            $types
        )
    };
}

const NULL_OR_STR: Types = Types::NULL.or(Types::STR);
const NULL_OR_OBJECT: Types = Types::NULL.or(Types::OBJECT);
const OBJECT_OR_STR: Types = Types::OBJECT.or(Types::STR);
const ARRAY_OR_OBJECT: Types = Types::ARRAY.or(Types::OBJECT);

mod rows;
mod run_rows;
mod session_rows;
mod todo_rows;

pub(in super::super) use rows::RESULT_TEXT;
use rows::{
    ACCEPTED, ARTIFACT, BATCH, COMMITTED, COMPLETED, DURABLE_LINKED, DURABLE_REJECTED,
    DURABLE_STATUS, EFFECT_END, EFFECT_START, FAILED, HOOK_START, HOOK_TERMINAL, INTENT, OUTPUT,
    PROPOSED, RESULT, SCHEDULED, STARTED, STREAM, STREAM_LINKED, STREAM_REJECTED, STREAM_STATUS,
    TASK_INTENT, TASK_SOURCE, TASK_STARTED, TASK_STREAM,
};
use Field::*;

pub(in super::super) static DECISION: Shape = Shape {
    members: &[
        req!("call", Id, Types::STR),
        req!("command", Command, NULL_OR_STR),
        ign_req!(
            "decision",
            Types::STR,
            "gate allow or deny checked by proof"
        ),
        req!("path", Path, NULL_OR_STR),
        ign_req!(
            "session",
            Types::STR,
            "session UUID checked by proof::read_decisions"
        ),
        req!("tool", Tool, Types::STR),
        opt!("workdir", Workdir, Types::STR),
    ],
};

pub(in super::super) static HOOK_INPUT: Shape = Shape {
    members: &[
        ign_req!(
            "cwd",
            Types::STR,
            "workspace working directory reported to hook"
        ),
        ign_req!(
            "hook_event_name",
            Types::STR,
            "PreToolUse discriminator checked by gate"
        ),
        ign_req!("model", Types::STR, "served model name"),
        ign_req!("model_provider", Types::STR, "model provider name"),
        ign_req!(
            "permission_mode",
            Types::STR,
            "Muse headless permission mode"
        ),
        ign_req!("session_id", Types::STR, "session UUID logged by gate"),
        ign_req!(
            "tool_input",
            Types::OBJECT,
            "tool arguments checked against ADMITTED_TOOLS"
        ),
        req!("tool_name", Tool, Types::STR),
        req!("tool_use_id", Id, Types::STR),
        ign_req!(
            "transcript_path",
            Types::NULL,
            "unassigned transcript path in level 1"
        ),
        ign_req!("turn_id", Types::STR, "turn correlation ID"),
    ],
};

pub(in super::super) static ENVELOPE: Shape = Shape {
    members: &[
        ign_req!("causation_id", NULL_OR_STR, "causal parent envelope ID"),
        ign_req!(
            "durability",
            Types::STR,
            "envelope durability classification"
        ),
        ign_req!("id", Types::STR, "envelope UUID"),
        ign_req!(
            "payload",
            Types::OBJECT,
            "envelope payload decoded by row shape"
        ),
        ign_req!(
            "payload_schema_version",
            Types::INT,
            "payload schema version"
        ),
        ign_req!("payload_type", Types::STR, "row kind discriminator"),
        ign_req!("record_type", Types::STR, "record category"),
        ign_req!("recorded_at", Types::INT, "microsecond recording timestamp"),
        ign_req!("schema_version", Types::INT, "envelope schema version"),
        ign_req!("sequence", Types::INT, "monotonic stream sequence number"),
        req!("stream", Object(&STREAM), Types::OBJECT),
    ],
};

pub(in super::super) static DURABLE_RUN: Shape = Shape {
    members: &[
        ign_req!("event", Types::OBJECT, "durable run event body"),
        ign_req!("kind", Types::STR, "durable run payload category"),
        ign_req!("run_id", Types::STR, "run correlation UUID"),
        ign_req!(
            "source_run_record_id",
            Types::STR,
            "originating run envelope ID"
        ),
        ign_req!(
            "source_run_record_sequence",
            Types::INT,
            "originating run sequence"
        ),
    ],
};

pub(in super::super) static DURABLE_TASK: Shape = Shape {
    members: &[
        ign_req!("event", Types::OBJECT, "durable task event body"),
        ign_req!("kind", Types::STR, "durable task payload category"),
        ign_req!("run_id", Types::STR, "run correlation UUID"),
        req!("task_id", TaskId, Types::STR),
    ],
};

pub(in super::super) static DURABLE_EVENT: Shape = Shape {
    members: &[
        ign_req!("event", Types::OBJECT, "durable session event body"),
        ign_req!("kind", Types::STR, "durable session event category"),
    ],
};

pub(in super::super) static DURABLE_RECORD: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "durable session record category"),
        ign_req!("record", Types::OBJECT, "durable session record body"),
    ],
};

pub(in super::super) static SESSION_TASK: Shape = Shape {
    members: &[
        ign_req!("event", Types::OBJECT, "session task event body"),
        req!("task_id", TaskId, Types::STR),
    ],
};

pub(in super::super) static TASK: Shape = Shape {
    members: &[
        ign_req!("command_id", Types::STR, "run command correlation ID"),
        ign_req!(
            "event",
            Types::OBJECT,
            "inner task event decoded by row shape"
        ),
        ign_req!("kind", Types::STR, "task lifecycle payload category"),
        req!("run_stream", Object(&STREAM), Types::OBJECT),
        req!("task_id", TaskId, Types::STR),
        req!("task_stream", Object(&TASK_STREAM), Types::OBJECT),
    ],
};

pub(in super::super) static EFFECT: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "tool batch effect payload category"),
        ign_req!(
            "record",
            Types::OBJECT,
            "inner effect record decoded by row shape"
        ),
        ign_req!("run_id", Types::STR, "run correlation UUID"),
    ],
};

static BUILD_FULL: Shape = Shape {
    members: &[
        ign_req!("display", Types::STR, "human-readable build label"),
        ign_req!("semver", Types::STR, "Muse binary semver"),
        ign_req!("sha", Types::STR, "Muse build commit hash"),
    ],
};

static EXPORT_DIAGNOSTICS: Shape = Shape {
    members: &[
        ign_req!("duplicate_records", Types::INT, "duplicate record count"),
        ign_req!("gaps", Types::INT, "history gap count"),
        ign_req!("omitted_live_only", Types::INT, "live-only gap count"),
        ign_req!("unknown_payload_kinds", Types::INT, "unknown payload count"),
        ign_req!("unparseable_lines", Types::INT, "unparseable line count"),
    ],
};

static EXPORT_SESSION_END: Shape = Shape {
    members: &[
        ign_req!("exit_reason", Types::STR, "exported session exit reason"),
        ign_req!("uptime_ms", Types::INT, "exported session uptime"),
    ],
};

static EXPORT_SESSION: Shape = Shape {
    members: &[
        req!("accepted_spawns", EmptyList, Types::ARRAY),
        ign_req!("is_copied_context", Types::BOOL, "copied context flag"),
        ign_req!("root_session_id", Types::STR, "root session UUID"),
        ign_req!("saw_history_gap", Types::BOOL, "history gap flag"),
        req!("session_end", Object(&EXPORT_SESSION_END), Types::OBJECT),
        ign_req!("session_id", Types::STR, "exported session UUID"),
        ign_req!("step_count", Types::INT, "exported step count"),
        ign_req!("trajectory_id", Types::STR, "trajectory UUID"),
        ign_req!("turn_count", Types::INT, "turn count"),
    ],
};

pub(in super::super) static EXPORT_DOC: Shape = Shape {
    members: &[
        req!("diagnostics", Object(&EXPORT_DIAGNOSTICS), Types::OBJECT),
        ign_req!("events", Types::ARRAY, "exported event array"),
        ign_req!("export_schema_version", Types::INT, "export schema version"),
        req!("exporter_version", Object(&BUILD_FULL), Types::OBJECT),
        ign_req!("redaction", Types::STR, "export redaction mode"),
        req!("session_build", Object(&BUILD_FULL), Types::OBJECT),
        ign_req!(
            "session_terminated_abnormally",
            Types::BOOL,
            "abnormal end flag"
        ),
        req!("sessions", List(&EXPORT_SESSION), Types::ARRAY),
    ],
};

static DERIVED_MODEL: Shape = Shape {
    members: &[
        ign_req!("model_id", Types::STR, "derived model ID checked by sweep"),
        ign_req!("provider_id", Types::STR, "derived provider ID"),
    ],
};

static DERIVED_RECORD: Shape = Shape {
    members: &[
        ign_req!("decoded", Types::BOOL, "export decoder status flag"),
        opt!("model", Object(&DERIVED_MODEL), Types::OBJECT),
        ign_req!("session_id", Types::STR, "export session UUID"),
        ign_req!("step_id", Types::INT, "export presentation step counter"),
        ign_req!("trajectory_id", Types::STR, "export trajectory UUID"),
        ign_req!("turn_count", Types::INT, "export presentation turn counter"),
    ],
};

static DERIVED_RETAINED: Shape = Shape {
    members: &[ign_req!(
        "decoded",
        Types::BOOL,
        "export decoder status flag"
    )],
};

static OMITTED_RECORD: Shape = Shape {
    members: &[
        ign_req!("durability", Types::STR, "omitted record durability"),
        ign_req!("omission_class", Types::STR, "omitted record class"),
        ign_req!("payload_kind", Types::STR, "omitted payload category"),
        ign_req!(
            "payload_schema_version",
            Types::INT,
            "omitted payload schema ver"
        ),
        ign_req!("payload_type", Types::STR, "omitted payload type"),
        ign_req!("record_type", Types::STR, "omitted record category"),
    ],
};

static GAP_POSITION: Shape = Shape {
    members: &[
        ign_req!("id", Types::STR, "omitted record envelope UUID"),
        ign_req!("sequence", Types::INT, "omitted record sequence"),
    ],
};

static RETAINED_CHILD: Shape = Shape {
    members: &[
        ign_req!(
            "child_index",
            Types::INT,
            "child order inside retained frame"
        ),
        ign_req!("record_json", Types::STR, "serialized child envelope JSON"),
    ],
};

pub(in super::super) static RETAINED_FRAME: Shape = Shape {
    members: &[
        req!("children", List(&RETAINED_CHILD), Types::ARRAY),
        ign_req!(
            "content_sha256",
            Types::STR,
            "retained frame content digest"
        ),
        ign_req!("frame_schema_version", Types::INT, "frame schema version"),
        ign_req!(
            "outer_log_ordinal",
            Types::INT,
            "retained frame log ordinal"
        ),
        ign_req!("retained_frame", Types::STR, "retained frame discriminator"),
        ign_req!("transaction_id", Types::STR, "retained transaction UUID"),
    ],
};

pub(in super::super) static SESSION_GAP: Shape = Shape {
    members: &[
        req!("omitted_record", Object(&OMITTED_RECORD), Types::OBJECT),
        req!("position", Object(&GAP_POSITION), Types::OBJECT),
        ign_req!("retained_marker", Types::STR, "omission marker label"),
        ign_req!("schema_version", Types::INT, "gap marker schema version"),
        req!("stream", Object(&STREAM), Types::OBJECT),
    ],
};

pub(in super::super) static EXPORT_RECORD: Shape = Shape {
    members: &[
        req!("derived", Object(&DERIVED_RECORD), Types::OBJECT),
        ign_req!(
            "envelope",
            Types::OBJECT,
            "exported envelope decoded by row shape"
        ),
        ign_req!("kind", Types::STR, "export event kind"),
        ign_req!("recorded_at", Types::INT, "export envelope timestamp"),
    ],
};

pub(in super::super) static EXPORT_RETAINED: Shape = Shape {
    members: &[
        req!("derived", Object(&DERIVED_RETAINED), Types::OBJECT),
        ign_req!(
            "envelope",
            Types::OBJECT,
            "exported retained frame decoded by RETAINED_FRAME"
        ),
        ign_req!("kind", Types::STR, "export event kind"),
        ign_req!(
            "outer_log_ordinal",
            Types::INT,
            "retained frame log ordinal"
        ),
    ],
};

pub(in super::super) static EXPORT_GAP: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "export gap discriminator"),
        ign_req!("marker", Types::STR, "export gap omission marker"),
        req!("omitted_record", Object(&OMITTED_RECORD), Types::OBJECT),
        req!("stream", Object(&STREAM), Types::OBJECT),
    ],
};

static MCP_STATUS: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "event discriminator"),
        req!(
            "message",
            Word("MCP startup withheld 1 server: workspace is untrusted."),
            Types::STR
        ),
        req!("task_id", TaskId, Types::STR),
    ],
};

static AUDITED_ROWS: &[RowSpec] = &[
    audited_row!("tool.result", "tool_result", "", &RESULT),
    audited_row!(
        "runtime.session",
        "run",
        "assistant_tool_calls_committed",
        &COMMITTED,
    ),
    audited_row!(
        "runtime.session",
        "run",
        "tool_result_batch_committed",
        &BATCH,
    ),
    audited_row!("runtime.session", "run", "hook_run_started", &HOOK_START),
    audited_row!(
        "runtime.session",
        "run",
        "hook_run_terminal",
        &HOOK_TERMINAL,
    ),
    audited_row!(
        "runtime.session",
        "run",
        "task_stream_linked",
        &DURABLE_LINKED,
    ),
    audited_row!("runtime.session", "task", "proposed", &PROPOSED),
    audited_row!("runtime.session.task", "", "proposed", &PROPOSED),
    audited_row!(
        "task.lifecycle.proposed",
        "task_lifecycle",
        "proposed",
        &PROPOSED,
    ),
    audited_row!("runtime.session", "task", "accepted", &ACCEPTED),
    audited_row!("runtime.session.task", "", "accepted", &ACCEPTED),
    audited_row!(
        "task.lifecycle.accepted",
        "task_lifecycle",
        "accepted",
        &ACCEPTED,
    ),
    audited_row!("runtime.session", "task", "started", &STARTED),
    audited_row!("runtime.session.task", "", "started", &TASK_STARTED),
    audited_row!(
        "task.lifecycle.started",
        "task_lifecycle",
        "started",
        &STARTED,
    ),
    audited_row!("runtime.session", "task", "scheduled", &SCHEDULED),
    audited_row!("runtime.session.task", "", "scheduled", &SCHEDULED),
    audited_row!(
        "task.lifecycle.scheduled",
        "task_lifecycle",
        "scheduled",
        &SCHEDULED,
    ),
    audited_row!("runtime.session", "task", "side_effect_intent", &INTENT),
    audited_row!(
        "runtime.session.task",
        "",
        "side_effect_intent",
        &TASK_INTENT,
    ),
    audited_row!(
        "task.lifecycle.side_effect_intent",
        "task_lifecycle",
        "side_effect_intent",
        &INTENT,
    ),
    audited_row!(
        "runtime.session.task_source_committed",
        "",
        "",
        &TASK_SOURCE,
    ),
    audited_row!("runtime.session", "task", "rejected", &DURABLE_REJECTED),
    audited_row!(
        "task.lifecycle.rejected",
        "task_lifecycle",
        "rejected",
        &STREAM_REJECTED,
    ),
    audited_row!("runtime.session", "task", "output", &OUTPUT),
    audited_row!("task.lifecycle.output", "task_lifecycle", "output", &OUTPUT),
    audited_row!("runtime.session", "task", "completed", &COMPLETED),
    audited_row!("runtime.session.task", "", "completed", &COMPLETED),
    audited_row!(
        "task.lifecycle.completed",
        "task_lifecycle",
        "completed",
        &COMPLETED,
    ),
    // Not captured: the durable twin of the stream row below, as each of the
    // other task rows has one (decision 0173 ruling 9).
    audited_row!("runtime.session", "task", "failed", &FAILED),
    audited_row!("task.lifecycle.failed", "task_lifecycle", "failed", &FAILED),
    audited_row!(
        "task.stream.linked",
        "task_stream_linked",
        "",
        &STREAM_LINKED,
    ),
    audited_row!("runtime.session", "task", "status", &DURABLE_STATUS),
    audited_row!("runtime.session.task", "", "status", &MCP_STATUS),
    audited_row!(
        "task.lifecycle.status",
        "task_lifecycle",
        "status",
        &STREAM_STATUS,
    ),
    audited_row!("runtime.session", "task", "tool_output_ref", &ARTIFACT),
    audited_row!(
        "task.lifecycle.tool_output_ref",
        "task_lifecycle",
        "tool_output_ref",
        &ARTIFACT,
    ),
    audited_row!(
        "tool_batch.effect.started",
        "tool_batch_effect",
        "started",
        &EFFECT_START,
    ),
    audited_row!(
        "tool_batch.effect.terminal",
        "tool_batch_effect",
        "terminal",
        &EFFECT_END,
    ),
];

/// The rows `source` is held to. A row known from stdout alone does not close
/// its tag in the durable sources, whose form of it nobody has seen.
pub(in super::super) fn rows(source: JsonSource) -> impl Iterator<Item = &'static RowSpec> {
    let stdout_only = match source {
        JsonSource::Stream => todo_rows::STDOUT_TODO_ROWS,
        JsonSource::SessionLog | JsonSource::Export | JsonSource::Decision => &[],
    };
    AUDITED_ROWS
        .iter()
        .chain(run_rows::IGNORED_RUN_ROWS)
        .chain(session_rows::IGNORED_SESSION_ROWS)
        .chain(stdout_only)
}

pub(super) fn row(
    source: JsonSource,
    tag: &str,
    payload_kind: &str,
    event_kind: &str,
) -> Option<&'static RowSpec> {
    rows(source).find(|spec| {
        spec.tag == tag && spec.payload_kind == payload_kind && spec.event_kind == event_kind
    })
}

/// The row type `row` names, in the schema's own words, or `None` where stdout
/// has no such row.
pub(in super::super) fn known_tag(row: &Value) -> Option<&'static str> {
    rows(JsonSource::Stream)
        .map(|spec| spec.tag)
        .find(|tag| row["payload_type"] == *tag)
}

pub(super) fn has_tag(source: JsonSource, tag: &str) -> bool {
    rows(source).any(|spec| spec.tag == tag)
}

const RAN_KINDS: &[&str] = &[
    "accepted",
    "scheduled",
    "side_effect_intent",
    "started",
    "output",
    "completed",
    "failed",
    "status",
    "tool_output_ref",
];

/// Whether a row kind can appear only on a call that actually ran (never on a
/// hook-denied call).
pub(in super::super) fn is_ran_row(payload: &str, kind: &str) -> bool {
    matches!(
        payload,
        "tool_batch.effect.started" | "tool_batch.effect.terminal"
    ) || RAN_KINDS.contains(&kind)
}
