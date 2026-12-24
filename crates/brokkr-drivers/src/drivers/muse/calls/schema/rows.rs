//! Recorded payload shapes for Muse call, task and hook rows.

use super::super::{Outcome, TaskTerminal};
use super::{Field::*, Member, OutcomeSite, Shape, Types, NULL_OR_STR};

pub(super) static STREAM: Shape = Shape {
    members: &[
        ign_req!("id", Types::STR, "session or run stream routing ID"),
        ign_req!("kind", Types::STR, "stream routing category"),
    ],
};

pub(super) static TASK_STREAM: Shape = Shape {
    members: &[
        req!("id", TaskId, Types::STR),
        ign_req!("kind", Types::STR, "task stream routing category"),
    ],
};

static ORIGIN: Shape = Shape {
    members: &[req!("tool_call_id", Id, Types::STR)],
};

static HELD: Shape = Shape {
    members: &[
        req!("task_id", TaskId, Types::STR),
        req!("tool_call_id", Id, Types::STR),
    ],
};

static BACKGROUND: Shape = Shape {
    members: &[
        ign_req!(
            "background_requested",
            Types::BOOL,
            "background wait request flag"
        ),
        ign_req!(
            "foreground_wait_active",
            Types::BOOL,
            "foreground wait bookkeeping"
        ),
        ign_req!(
            "manual_release_admissible",
            Types::BOOL,
            "manual release bookkeeping"
        ),
        req!("tool_call_id", Id, Types::STR),
    ],
};

static CORRELATION: Shape = Shape {
    members: &[
        req!("outcome", Outcome(OutcomeSite::Correlation), Types::STR),
        req!("tool_name", Tool, Types::STR),
    ],
};

static EDIT: Shape = Shape {
    members: &[
        ign_req!("added", Types::INT, "added line count"),
        req!("path", Path, Types::STR),
        req!("tool_name", Tool, Types::STR),
    ],
};

static PROFILE: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "scheduler profile category"),
        opt!("subject", Subject, Types::STR),
    ],
};

static PATCH: Shape = Shape {
    members: &[
        ign_req!("added", Types::INT, "added line count"),
        ign_req!("files", Types::INT, "modified file count"),
        ign_req!("removed", Types::INT, "removed line count"),
    ],
};

static OUTPUT_REF: Shape = Shape {
    members: &[
        ign_req!("byte_len", Types::INT, "stored artifact byte size"),
        ign_req!("digest", Types::NULL, "optional artifact digest slot"),
        req!("id", ArtifactId, Types::STR),
        ign_req!(
            "kind",
            Types::STR,
            "artifact category checked by extract::check_artifact"
        ),
        ign_req!("media_type", Types::STR, "artifact MIME type"),
        // Required of a patch by extract::check_artifact.
        opt!("patch_summary", Object(&PATCH), Types::OBJECT),
        req!("path", Artifact, Types::STR),
        req!("uri", ArtifactUri, Types::STR),
    ],
};

static TERMINAL: Shape = Shape {
    members: &[req!("kind", Outcome(OutcomeSite::Completed), Types::STR)],
};

static COMPLETION: Shape = Shape {
    members: &[
        req!("kind", Outcome(OutcomeSite::TaskCompletion), Types::STR),
        opt!("terminal", Settled(&TERMINAL), Types::OBJECT),
    ],
};

static EFFECT_OUTCOME: Shape = Shape {
    members: &[
        req!("kind", Outcome(OutcomeSite::Effect), Types::STR),
        ign_req!("output_ref_count", Types::INT, "number of stored artifacts"),
        req!("task_completion", Object(&COMPLETION), Types::OBJECT),
    ],
};

static DISPLAY: Shape = Shape {
    members: &[ign_req!(
        "prompt_preview",
        Types::STR,
        "UI preview of task input"
    )],
};

static BASH_OUTPUT_FIELDS: Shape = Shape {
    members: &[
        ign_req!(
            "produced_bytes",
            Types::STR,
            "bash output produced byte count"
        ),
        ign_req!(
            "retained_bytes",
            Types::STR,
            "bash output retained byte count"
        ),
        ign_req!("truncated", Types::STR, "bash output truncation flag"),
    ],
};

static STREAM_STATS: Shape = Shape {
    members: &[
        ign_req!(
            "bytes_before_first_event",
            Types::INT,
            "wire byte count before first SSE event"
        ),
        ign_req!("bytes_read", Types::INT, "wire bytes read on model stream"),
        ign_req!("eof", Types::BOOL, "model stream EOF flag"),
        ign_req!(
            "eof_buffer_len",
            Types::INT,
            "trailing SSE buffer length at EOF"
        ),
        ign_req!(
            "last_wire_event_type",
            Types::STR,
            "last SSE event type seen"
        ),
        ign_req!("request_gzip", Types::BOOL, "HTTP request compression flag"),
        ign_req!(
            "request_logical_bytes",
            Types::INT,
            "uncompressed request byte size"
        ),
        ign_req!(
            "request_wire_bytes",
            Types::INT,
            "compressed request wire size"
        ),
        ign_req!(
            "time_to_first_event_ms",
            Types::INT,
            "latency to first SSE event"
        ),
        ign_opt!(
            "time_to_first_token_ms",
            Types::INT,
            "latency to first output token"
        ),
        ign_req!("wire_events_seen", Types::INT, "count of wire SSE events"),
    ],
};

macro_rules! facet_detail_shape {
    ($provider:ident $(, $extra:expr)* $(,)?) => {
        Shape {
            members: &[
                $($extra,)*
                ign_req!("kind", Types::STR, "producer detail category"),
                ign_opt!("model", Types::STR, "served model verified by wire::verify_value_models"),
                $provider!("provider", Types::STR, "provider identity"),
                ign_opt!("request_id", Types::STR, "provider HTTP request ID"),
                ign_opt!("response_id", Types::STR, "provider response ID checked by steps"),
                opt!("stream", Object(&STREAM_STATS), Types::OBJECT),
            ],
        }
    };
}

macro_rules! status_facet_shape {
    ($detail:expr $(, $extra:expr)* $(,)?) => {
        Shape {
            members: &[
                ign_opt!("attempt", Types::INT, "external attempt ordinal"),
                opt!("detail", Object($detail), Types::OBJECT),
                ign_opt!("error_kind", Types::STR, "external attempt error category"),
                $($extra,)*
                ign_req!("kind", Types::STR, "status facet discriminator"),
                ign_opt!("max_attempts", Types::INT, "external attempt retry limit"),
                ign_opt!("operation", Types::STR, "external attempt operation name"),
                ign_opt!("system", Types::STR, "external attempt system name"),
            ],
        }
    };
}

static DURABLE_FACET_DETAIL: Shape = facet_detail_shape!(
    ign_opt,
    opt!("fields", Object(&BASH_OUTPUT_FIELDS), Types::OBJECT),
    ign_opt!(
        "producer",
        Types::STR,
        "output accounting producer identity"
    ),
);
static STREAM_FACET_DETAIL: Shape = facet_detail_shape!(ign_req);

static DURABLE_STATUS_FACET: Shape = status_facet_shape!(&DURABLE_FACET_DETAIL);
static STREAM_STATUS_FACET: Shape = status_facet_shape!(
    &STREAM_FACET_DETAIL,
    ign_opt!(
        "http_status",
        Types::INT,
        "external attempt HTTP status read by Fold"
    ),
);

static DURABLE_STATUS_DETAILS: Shape = Shape {
    members: &[
        req!("facets", List(&DURABLE_STATUS_FACET), Types::ARRAY),
        opt!("phase", Phase, Types::STR),
    ],
};

static STREAM_STATUS_DETAILS: Shape = Shape {
    members: &[
        req!("facets", List(&STREAM_STATUS_FACET), Types::ARRAY),
        req!("phase", Phase, Types::STR),
    ],
};

pub(in super::super::super) static RESULT_TEXT: Shape = Shape {
    members: &[
        ign_req!("chunk_id", Types::STR, "output chunk identifier"),
        req!("command", Command, Types::STR),
        ign_req!("description", Types::STR, "model-supplied bash description"),
        req!("exit_code", ExitCode, Types::INT),
        ign_req!("original_output_bytes", Types::INT, "raw output byte count"),
        ign_req!(
            "original_output_tokens",
            Types::INT,
            "raw output token estimate"
        ),
        ign_req!("output", Types::STR, "captured command output text"),
        req!(
            "terminal_status",
            Outcome(OutcomeSite::Completed),
            Types::STR
        ),
        ign_req!("truncated", Types::BOOL, "command output truncation flag"),
    ],
};

static COMMITTED_CALL: Shape = Shape {
    members: &[
        req!("args", Args, Types::STR),
        req!("call_id", Id, Types::STR),
        ign_req!(
            "id",
            Types::STR,
            "provider tool item ID separate from call_id"
        ),
        req!("name", Tool, Types::STR),
    ],
};

static DURABLE_RESULT: Shape = Shape {
    members: &[
        ign_req!(
            "estimated_prompt_tokens",
            Types::INT,
            "prompt token estimate"
        ),
        req!("text", ResultText, Types::STR),
        req!("tool_call_id", Id, Types::STR),
        ign_req!(
            "tool_call_index",
            Types::INT,
            "position inside tool result batch"
        ),
    ],
};

static LAST_PRIMARY: Shape = Shape {
    members: &[
        ign_req!(
            "causation_id",
            Types::NULL,
            "causation pointer on batch anchor"
        ),
        ign_req!("id", Types::STR, "envelope ID of batch last primary row"),
        ign_req!(
            "recorded_at",
            Types::INT,
            "timestamp of batch last primary row"
        ),
        ign_req!(
            "sequence",
            Types::INT,
            "sequence number of batch last primary row"
        ),
        ign_req!(
            "tool_call_index",
            Types::INT,
            "index of batch last primary row"
        ),
    ],
};

pub(super) static RESULT: Shape = Shape {
    members: &[
        req!("call_id", Id, Types::STR),
        ign_req!("command_id", Types::STR, "run command correlation ID"),
        opt!("correlation_facts", Object(&CORRELATION), Types::OBJECT),
        opt!("edit_facts", Object(&EDIT), Types::OBJECT),
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("run_stream", Object(&STREAM), Types::OBJECT),
        req!("text", ResultText, Types::STR),
    ],
};

pub(super) static PROPOSED: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "event discriminator"),
        req!("task_id", TaskId, Types::STR),
        req!("task_kind", TaskKind, Types::STR),
    ],
};

pub(super) static ACCEPTED: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "event discriminator"),
        req!("task_id", TaskId, Types::STR),
    ],
};

pub(super) static STARTED: Shape = Shape {
    members: &[
        opt!("background_target", Object(&BACKGROUND), Types::OBJECT),
        ign_req!("kind", Types::STR, "event discriminator"),
        ign_opt!("span_id", Types::STR, "trace span linkage"),
        req!("task_id", TaskId, Types::STR),
    ],
};

pub(super) static TASK_STARTED: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "event discriminator"),
        req!("task_id", TaskId, Types::STR),
    ],
};

pub(super) static SCHEDULED: Shape = Shape {
    members: &[
        req!("idempotency_key", IdempotencyKey, Types::STR),
        ign_req!("kind", Types::STR, "event discriminator"),
        req!("task_id", TaskId, Types::STR),
    ],
};

macro_rules! intent_shape {
    ($cancel_ty:expr, $cancel_reason:expr) => {
        Shape {
            members: &[
                ign_req!("cancellation_handle", $cancel_ty, $cancel_reason),
                req!("idempotency_key", IdempotencyKey, Types::STR),
                ign_req!("kind", Types::STR, "event discriminator"),
                req!("operation", Operation, Types::STR),
                ign_req!("parent_task_id", Types::NULL, "optional parent task slot"),
                req!("policy_decision", PolicyDecision, Types::STR),
                req!("task_id", TaskId, Types::STR),
            ],
        }
    };
}

pub(super) static INTENT: Shape = intent_shape!(Types::NULL, "optional cancellation token slot");
pub(super) static TASK_INTENT: Shape =
    intent_shape!(Types::STR, "cancellation token for startup task");

pub(super) static TASK_SOURCE: Shape = Shape {
    members: &[
        ign_req!(
            "source_event_id",
            Types::STR,
            "originating event ID for task source"
        ),
        req!("task_id", TaskId, Types::STR),
    ],
};

macro_rules! rejected_shape {
    ($origin:ident) => {
        Shape {
            members: &[
                req!("kind", Fixed(Outcome::Blocked), Types::STR),
                $origin!("origin", Object(&ORIGIN), Types::OBJECT),
                ign_req!("reason", Types::STR, "gate denial explanation"),
                req!("task_id", TaskId, Types::STR),
            ],
        }
    };
}

pub(super) static DURABLE_REJECTED: Shape = rejected_shape!(req);
pub(super) static STREAM_REJECTED: Shape = rejected_shape!(opt);

pub(super) static OUTPUT: Shape = Shape {
    members: &[
        req!("chunk", OutputChunk, Types::STR),
        ign_req!("final_result", Types::BOOL, "output chunk finality flag"),
        ign_req!("kind", Types::STR, "event discriminator"),
        req!("task_id", TaskId, Types::STR),
    ],
};

pub(super) static COMPLETED: Shape = Shape {
    members: &[
        req!("kind", FixedTask(TaskTerminal::Completed), Types::STR),
        req!("task_id", TaskId, Types::STR),
    ],
};

pub(super) static FAILED: Shape = Shape {
    members: &[
        req!("kind", FixedTask(TaskTerminal::Failed), Types::STR),
        req!("reason", FailureReason, Types::STR),
        req!("task_id", TaskId, Types::STR),
    ],
};

pub(super) static DURABLE_LINKED: Shape = Shape {
    members: &[
        opt!("display", Object(&DISPLAY), Types::OBJECT),
        ign_req!(
            "execution_mode",
            Types::STR,
            "foreground or background execution mode"
        ),
        ign_req!("kind", Types::STR, "event discriminator"),
        req!("task_id", TaskId, Types::STR),
        req!("task_stream", Object(&TASK_STREAM), Types::OBJECT),
    ],
};

macro_rules! status_shape {
    ($details_mode:ident, $details_shape:expr) => {
        Shape {
            members: &[
                $details_mode!("details", Object($details_shape), Types::OBJECT),
                ign_req!("kind", Types::STR, "event discriminator"),
                ign_req!("message", Types::STR, "human-readable status text"),
                req!("task_id", TaskId, Types::STR),
            ],
        }
    };
}

pub(super) static STREAM_LINKED: Shape = Shape {
    members: &[
        req!("task_id", TaskId, Types::STR),
        req!("task_stream", Object(&TASK_STREAM), Types::OBJECT),
        req!("run_stream", Object(&STREAM), Types::OBJECT),
        ign_req!("command_id", Types::STR, "run command correlation ID"),
        ign_req!("kind", Types::STR, "event discriminator"),
    ],
};

pub(super) static DURABLE_STATUS: Shape = status_shape!(req, &DURABLE_STATUS_DETAILS);
pub(super) static STREAM_STATUS: Shape = status_shape!(opt, &STREAM_STATUS_DETAILS);

pub(super) static ARTIFACT: Shape = Shape {
    members: &[
        ign_req!("availability", Types::STR, "artifact storage availability"),
        ign_req!("kind", Types::STR, "event discriminator"),
        req!("output_ref", Object(&OUTPUT_REF), Types::OBJECT),
        req!("task_id", TaskId, Types::STR),
    ],
};

pub(super) static COMMITTED: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "event discriminator"),
        ign_req!("message_id", Types::STR, "provider message linkage"),
        ign_req!(
            "response_id",
            Types::STR,
            "model response ID checked by steps"
        ),
        req!("tool_calls", List(&COMMITTED_CALL), Types::ARRAY),
    ],
};

pub(super) static BATCH: Shape = Shape {
    members: &[
        ign_req!("batch_id", Types::STR, "tool result batch identity"),
        ign_req!("kind", Types::STR, "event discriminator"),
        req!("last_primary", Object(&LAST_PRIMARY), Types::OBJECT),
        req!("results", List(&DURABLE_RESULT), Types::ARRAY),
    ],
};

pub(super) static HOOK_START: Shape = Shape {
    members: &[
        ign_req!("display_order", Types::INT, "hook ordering index"),
        ign_req!("event", Types::STR, "hook lifecycle event name"),
        req!("held_call", Object(&HELD), Types::OBJECT),
        ign_req!("hook_key", Types::STR, "hook configuration identity"),
        ign_req!("kind", Types::STR, "event discriminator"),
        ign_req!("run_id", Types::STR, "hook invocation pairing ID"),
    ],
};

pub(super) static HOOK_TERMINAL: Shape = Shape {
    members: &[
        ign_req!("display_order", Types::INT, "hook ordering index"),
        ign_req!("duration_ms", Types::INT, "hook wall-clock duration"),
        opt!("effects", StringList, Types::ARRAY),
        ign_req!(
            "error",
            NULL_OR_STR,
            "hook error checked by proof::classify_hook"
        ),
        ign_req!(
            "event",
            Types::STR,
            "hook lifecycle event checked by proof::fold_durable"
        ),
        ign_req!(
            "exit_code",
            Types::INT,
            "hook exit code checked by proof::classify_hook"
        ),
        ign_req!("hook_key", Types::STR, "hook configuration identity"),
        ign_req!("kind", Types::STR, "event discriminator"),
        ign_req!("run_id", Types::STR, "hook invocation pairing ID"),
        ign_req!(
            "status",
            Types::STR,
            "hook status checked by proof::classify_hook"
        ),
        ign_req!("stderr", Types::STR, "captured hook stderr"),
        ign_req!("stdout", Types::STR, "captured hook stdout"),
    ],
};

macro_rules! effect_shape {
    ($($extra:expr),+ $(,)?) => {
        Shape {
            members: &[
                req!("call_id", Id, Types::STR),
                req!("effect_id", TaskId, Types::STR),
                ign_req!("kind", Types::STR, "effect record discriminator"),
                ign_req!("model_call_index", Types::INT, "batch position index"),
                $($extra,)+
                req!("task_id", TaskId, Types::STR),
                req!("task_stream", Object(&TASK_STREAM), Types::OBJECT),
            ],
        }
    };
}

pub(super) static EFFECT_START: Shape = effect_shape!(
    req!("parallel_profile", Object(&PROFILE), Types::OBJECT),
    req!("tool_name", Tool, Types::STR),
);

pub(super) static EFFECT_END: Shape =
    effect_shape!(req!("outcome", Settled(&EFFECT_OUTCOME), Types::OBJECT),);
