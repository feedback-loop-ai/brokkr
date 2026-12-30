//! Recorded schemas for non-call `runtime.session` durable rows
//! (checked in production for required keys and JSON types, ignored by call audit).

use super::{Field::*, Member, RowSpec, Shape, Types, ARRAY_OR_OBJECT, OBJECT_OR_STR};

static BUILD_SHORT: Shape = Shape {
    members: &[
        ign_req!("semver", Types::STR, "Muse binary semver"),
        ign_req!("sha", Types::STR, "Muse build commit hash"),
    ],
};

pub(super) static SESSION_METADATA: Shape = Shape {
    members: &[
        req!("build", Object(&BUILD_SHORT), Types::OBJECT),
        ign_req!("model_id", Types::STR, "session configured model ID"),
        ign_req!("provider_id", Types::STR, "session provider ID"),
        ign_req!("tool_surface_version", Types::STR, "tool schema version"),
        ign_req!("web_search_mode", Types::STR, "web search mode setting"),
        ign_req!(
            "workflow_authoring_profile",
            Types::STR,
            "workflow authoring profile"
        ),
        ign_req!("workspace_root", Types::STR, "session workspace path"),
    ],
};

static AGENT_TREE_INIT: Shape = Shape {
    members: &[
        ign_req!("execution_capacity", Types::INT, "max concurrent agents"),
        ign_req!("root_agent_id", Types::STR, "root agent UUID"),
        ign_req!("root_session_id", Types::STR, "root session UUID"),
        ign_req!("schema_version", Types::INT, "record schema version"),
        ign_req!("writer_protocol", Types::INT, "writer protocol version"),
    ],
};

static ASSISTANT_MESSAGE: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "event discriminator"),
        ign_req!("message_id", Types::STR, "assistant message UUID"),
        ign_opt!("phase", Types::STR, "assistant message phase"),
        ign_req!("provider_item_id", Types::STR, "provider item ID"),
        ign_req!(
            "response_id",
            Types::STR,
            "provider response ID checked by steps"
        ),
        ign_req!("text", Types::STR, "assistant text body"),
    ],
};

static CONTEXT_DIAGNOSTIC: Shape = Shape {
    members: &[
        ign_req!("action", Types::STR, "diagnostic action taken"),
        ign_req!("block_id", Types::STR, "context block ID"),
        ign_req!("kind", Types::STR, "event discriminator"),
        ign_req!("lifecycle", Types::STR, "context block lifecycle"),
        ign_req!("max_bytes", Types::INT, "configured max bytes"),
        ign_req!("message", Types::STR, "diagnostic description"),
        ign_req!("reason", Types::STR, "diagnostic reason code"),
        ign_req!("source", Types::STR, "context block source"),
        ign_req!("text_bytes", Types::INT, "measured text byte size"),
    ],
};

static GOAL_ATTR: Shape = Shape {
    members: &[ign_req!("mode", Types::STR, "goal attribution mode")],
};

static GOAL_OWNER: Shape = Shape {
    members: &[
        ign_req!("owner_id", Types::STR, "usage owner UUID"),
        ign_req!("owner_type", Types::STR, "usage owner kind"),
        ign_req!("requester_kind", Types::STR, "usage requester kind"),
        ign_req!("run_id", Types::STR, "run correlation UUID"),
        ign_req!("session_id", Types::STR, "session UUID"),
    ],
};

static GOAL_QUANTITY: Shape = Shape {
    members: &[
        ign_req!("cached_tokens", Types::INT, "cached prompt tokens"),
        ign_req!("input_tokens", Types::INT, "input token count"),
        ign_req!("main_llm_steps", Types::INT, "main model step count"),
        ign_req!("output_tokens", Types::INT, "output token count"),
        ign_req!("reasoning_tokens", Types::INT, "reasoning token count"),
        ign_req!("reported", Types::BOOL, "provider-reported flag"),
        ign_req!("unit", Types::STR, "usage unit label"),
    ],
};

static GOAL_USAGE_RECORD: Shape = Shape {
    members: &[
        req!("goal_attribution", Object(&GOAL_ATTR), Types::OBJECT),
        req!("owner", Object(&GOAL_OWNER), Types::OBJECT),
        req!("quantity", Object(&GOAL_QUANTITY), Types::OBJECT),
        ign_req!("schema_version", Types::INT, "record schema version"),
        ign_req!("usage_family", Types::STR, "usage family label"),
        ign_req!("usage_id", Types::STR, "usage attribution UUID"),
    ],
};

static GOAL_USAGE: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "event discriminator"),
        req!("record", Object(&GOAL_USAGE_RECORD), Types::OBJECT),
    ],
};

static MODEL_USAGE: Shape = Shape {
    members: &[
        ign_req!("cache_read_tokens", Types::INT, "cache read tokens"),
        ign_req!("cache_write_tokens", Types::INT, "cache write tokens"),
        ign_req!("cached_tokens", Types::INT, "cached tokens"),
        ign_req!("input_tokens", Types::INT, "input tokens"),
        ign_req!("output_tokens", Types::INT, "output tokens"),
        ign_req!("reasoning_tokens", Types::INT, "reasoning tokens"),
    ],
};

static MODEL_COMPLETED: Shape = Shape {
    members: &[
        ign_req!("duration_ms", Types::INT, "step wall-clock duration"),
        ign_req!("estimated_prompt_tokens", Types::INT, "prompt token est"),
        ign_opt!("finish_reason", Types::STR, "provider finish reason"),
        ign_req!("kind", Types::STR, "event discriminator"),
        ign_req!("model", Types::STR, "served model checked by sweep"),
        req!("usage", Object(&MODEL_USAGE), Types::OBJECT),
    ],
};

static TRACE_VALUE: Shape = Shape {
    members: &[
        ign_req!("omitted_bytes", Types::INT, "truncated byte count"),
        ign_req!("value", Types::STR, "trace lane label"),
    ],
};

static TRACE_AGGREGATE: Shape = Shape {
    members: &[
        ign_req!("byte_count", Types::INT, "aggregate byte count"),
        ign_req!("lane_count", Types::INT, "aggregate lane count"),
        req!("logical_lane", Object(&TRACE_VALUE), Types::OBJECT),
        req!(
            "provider_wire_destination",
            Object(&TRACE_VALUE),
            Types::OBJECT
        ),
        req!("source", Object(&TRACE_VALUE), Types::OBJECT),
    ],
};

static TRACE_BOUNDED: Shape = Shape {
    members: &[
        req!("aggregates", List(&TRACE_AGGREGATE), Types::ARRAY),
        ign_req!("current_user_message_bytes", Types::INT, "user msg bytes"),
        ign_req!("current_user_message_count", Types::INT, "user msg count"),
        ign_req!(
            "external_history_present",
            Types::BOOL,
            "external hist flag"
        ),
        req!("head_samples", EmptyList, Types::ARRAY),
        ign_req!(
            "omitted_aggregate_group_count",
            Types::INT,
            "omitted groups"
        ),
        ign_req!("omitted_aggregate_lane_bytes", Types::INT, "omitted bytes"),
        ign_req!("omitted_aggregate_lane_count", Types::INT, "omitted lanes"),
        ign_req!("omitted_sample_lane_count", Types::INT, "omitted samples"),
        ign_req!("request_digest", Types::STR, "model input request digest"),
        req!("tail_samples", EmptyList, Types::ARRAY),
        ign_req!("total_aggregate_group_count", Types::INT, "total groups"),
        ign_req!("total_lane_bytes", Types::INT, "total lane bytes"),
        ign_req!("total_lane_count", Types::INT, "total lane count"),
    ],
};

static MODEL_INPUT_TRACE: Shape = Shape {
    members: &[
        req!("bounded", Object(&TRACE_BOUNDED), Types::OBJECT),
        ign_req!("kind", Types::STR, "event discriminator"),
        ign_req!("model_step", Types::INT, "model step index"),
        ign_req!("provider_family", Types::STR, "provider wire family"),
        ign_req!("request_message_count", Types::INT, "message count"),
        ign_req!("request_prefix_message_count", Types::INT, "prefix count"),
        ign_req!("request_record_id", Types::STR, "request record UUID"),
        ign_req!("schema_version", Types::INT, "trace schema version"),
        ign_req!("scope", Types::STR, "trace scope"),
    ],
};

static ELIDED_TEXT: Shape = Shape {
    members: &[
        ign_req!("chars", Types::INT, "elided character count"),
        ign_req!("elided", Types::STR, "elision policy label"),
        ign_req!("sha256", Types::STR, "elided text digest"),
    ],
};

static ELIDED_DIFF: Shape = Shape {
    members: &[
        ign_req!("chars", Types::INT, "elided character count"),
        opt!("diff", StringList, Types::ARRAY),
        ign_req!("elided", Types::STR, "elision policy label"),
        ign_req!("sha256", Types::STR, "elided text digest"),
    ],
};

static CONTEXT_MESSAGE: Shape = Shape {
    members: &[
        ign_req!("id", Types::STR, "context message ID"),
        ign_req!("lifecycle", Types::STR, "context message lifecycle"),
        ign_req!("order", Types::INT, "context message ordering"),
        ign_req!("role", Types::STR, "message role"),
        ign_req!("source", Types::STR, "context message origin"),
        req!("text", Object(&ELIDED_TEXT), OBJECT_OR_STR),
    ],
};

static DELEGATION_POSTURE: Shape = Shape {
    members: &[ign_req!("state", Types::STR, "delegation posture state")],
};

static REMINDER_ROSTER: Shape = Shape {
    members: &[
        req!("agents", EmptyList, Types::ARRAY),
        ign_req!("source", Types::STR, "reminder roster source"),
    ],
};

static TOOLSET: Shape = Shape {
    members: &[
        req!("active_tools", StringList, Types::ARRAY),
        ign_req!("mode", Types::STR, "toolset selection mode"),
        ign_req!("source", Types::STR, "toolset configuration source"),
    ],
};

static MODEL_REQUEST_CONFIGURED: Shape = Shape {
    members: &[
        req!("base_instructions", Object(&ELIDED_TEXT), OBJECT_OR_STR),
        ign_req!(
            "base_instructions_source",
            Types::STR,
            "instructions origin"
        ),
        req!(
            "delegation_posture",
            Object(&DELEGATION_POSTURE),
            Types::OBJECT
        ),
        ign_req!("instructions_option_key", Types::STR, "provider option key"),
        ign_req!("kind", Types::STR, "event discriminator"),
        req!("reminder_roster", Object(&REMINDER_ROSTER), Types::OBJECT),
        req!(
            "run_context_messages",
            ObjectOrList(&ELIDED_DIFF, &CONTEXT_MESSAGE),
            ARRAY_OR_OBJECT
        ),
        req!("toolset", Object(&TOOLSET), Types::OBJECT),
    ],
};

static MODEL_RESPONSE_CREATED: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "event discriminator"),
        ign_req!(
            "response_id",
            Types::STR,
            "step response ID checked by steps"
        ),
    ],
};

static PROVIDER_REQUEST_OPTIONS: Shape = Shape {
    members: &[
        ign_req!("chat_span_id", Types::STR, "chat span UUID"),
        ign_req!("kind", Types::STR, "event discriminator"),
        ign_req!("model_step", Types::INT, "model step index"),
        ign_req!(
            "prompt_cache_key_option_key",
            Types::STR,
            "cache key option"
        ),
        ign_req!("prompt_cache_key_source", Types::STR, "cache key source"),
        req!("provider_option_keys", StringList, Types::ARRAY),
        ign_req!("request_options_digest", Types::STR, "request options hash"),
    ],
};

static REASONING_PRODUCER: Shape = Shape {
    members: &[ign_req!("provider", Types::STR, "reasoning provider label")],
};

static REASONING_COMMITTED: Shape = Shape {
    members: &[
        ign_req!("encrypted_content", Types::STR, "encrypted reasoning blob"),
        ign_req!("kind", Types::STR, "event discriminator"),
        ign_req!("message_id", Types::STR, "reasoning message UUID"),
        req!("producer", Object(&REASONING_PRODUCER), Types::OBJECT),
        ign_req!("provider_item_id", Types::STR, "provider item ID"),
        ign_req!(
            "response_id",
            Types::STR,
            "provider response ID checked by steps"
        ),
        ign_req!("text", Types::STR, "reasoning text"),
    ],
};

static REASONING_SUMMARY_COMMITTED: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "event discriminator"),
        ign_req!("message_id", Types::STR, "reasoning summary UUID"),
        ign_req!("provider_item_id", Types::STR, "provider item ID"),
        ign_req!(
            "response_id",
            Types::STR,
            "provider response ID checked by steps"
        ),
        ign_req!("text", Types::STR, "reasoning summary text"),
    ],
};

static REASONING_SUMMARY_DELTA: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "event discriminator"),
        ign_req!("message_id", Types::STR, "reasoning summary UUID"),
        ign_req!("summary_index", Types::INT, "summary segment index"),
        ign_req!("text", Types::STR, "summary text chunk"),
    ],
};

static RESOURCE_USAGE_BODY: Shape = Shape {
    members: &[
        ign_req!("cpu_children_ms", Types::INT, "child CPU milliseconds"),
        ign_req!("cpu_self_ms", Types::INT, "self CPU milliseconds"),
        ign_req!("fds_open", Types::INT, "open file descriptors"),
        ign_req!("procs_live", Types::INT, "live child process count"),
        ign_req!("rss_self_bytes", Types::INT, "self RSS bytes"),
        ign_req!("rss_tree_bytes", Types::INT, "tree RSS bytes"),
        ign_req!("unified_exec_live_sessions", Types::INT, "live exec count"),
    ],
};

static RESOURCE_USAGE_SAMPLED: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "event discriminator"),
        req!("usage", Object(&RESOURCE_USAGE_BODY), Types::OBJECT),
    ],
};

static RUN_STARTED_EVENT: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "event discriminator"),
        ign_req!("prompt", Types::STR, "turn prompt text"),
    ],
};

static RUN_TERMINAL_EVENT: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "event discriminator"),
        ign_req!("reason", Types::NULL, "absence of failure reason"),
        ign_req!(
            "terminal",
            Types::STR,
            "terminal outcome label verified by DurableLog"
        ),
        ign_req!("time_to_first_token_ms", Types::INT, "TTFT latency"),
        ign_req!("turn_duration_ms", Types::INT, "total turn latency"),
    ],
};

static SECURITY_MODE: Shape = Shape {
    members: &[
        ign_req!("approval", Types::STR, "approval mode"),
        ign_req!("effective_mode", Types::STR, "effective security mode"),
        ign_req!("sandbox", Types::STR, "sandbox mode"),
        ign_req!("source", Types::STR, "configuration source"),
    ],
};

pub(super) static IGNORED_SESSION_ROWS: &[RowSpec] = &[
    ignored_row!(
        "runtime.session",
        "agent_tree_initialized",
        "",
        &AGENT_TREE_INIT,
        "agent tree initialization carries no tool call",
    ),
    ignored_row!(
        "runtime.session",
        "run",
        "assistant_message_committed",
        &ASSISTANT_MESSAGE,
        "assistant message carries no tool call",
    ),
    ignored_row!(
        "runtime.session",
        "run",
        "context_block_diagnostic",
        &CONTEXT_DIAGNOSTIC,
        "context diagnostic carries no tool call",
    ),
    ignored_row!(
        "runtime.session",
        "run",
        "goal_usage_attribution",
        &GOAL_USAGE,
        "usage attribution carries no tool call",
    ),
    ignored_row!(
        "runtime.session",
        "run",
        "model_completed",
        &MODEL_COMPLETED,
        "model step checked by model sweep and steps",
    ),
    ignored_row!(
        "runtime.session",
        "run",
        "model_input_trace_recorded",
        &MODEL_INPUT_TRACE,
        "input trace diagnostic carries no tool call",
    ),
    ignored_row!(
        "runtime.session",
        "run",
        "model_request_configured",
        &MODEL_REQUEST_CONFIGURED,
        "model request config carries no tool call",
    ),
    ignored_row!(
        "runtime.session",
        "run",
        "model_response_created",
        &MODEL_RESPONSE_CREATED,
        "response creation checked by steps",
    ),
    ignored_row!(
        "runtime.session",
        "run",
        "provider_request_options_configured",
        &PROVIDER_REQUEST_OPTIONS,
        "provider request options carry no tool call",
    ),
    ignored_row!(
        "runtime.session",
        "run",
        "reasoning_committed",
        &REASONING_COMMITTED,
        "reasoning trace carries no tool call",
    ),
    ignored_row!(
        "runtime.session",
        "run",
        "reasoning_summary_committed",
        &REASONING_SUMMARY_COMMITTED,
        "reasoning summary carries no tool call",
    ),
    ignored_row!(
        "runtime.session",
        "run",
        "reasoning_summary_delta",
        &REASONING_SUMMARY_DELTA,
        "reasoning delta carries no tool call",
    ),
    ignored_row!(
        "runtime.session",
        "run",
        "resource_usage_sampled",
        &RESOURCE_USAGE_SAMPLED,
        "resource sample carries no tool call",
    ),
    ignored_row!(
        "runtime.session",
        "run",
        "started",
        &RUN_STARTED_EVENT,
        "run prompt start carries no tool call",
    ),
    ignored_row!(
        "runtime.session",
        "run",
        "terminal",
        &RUN_TERMINAL_EVENT,
        "durable run terminal carries no tool call",
    ),
    ignored_row!(
        "runtime.session",
        "security_mode",
        "",
        &SECURITY_MODE,
        "security mode record carries no tool call",
    ),
];
