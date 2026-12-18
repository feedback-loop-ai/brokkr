//! Recorded schemas for non-call run, turn, session, and runtime rows
//! (checked in production for required keys and JSON types, ignored by call audit).

use super::rows::STREAM;
use super::{Field::*, Member, RowSpec, Shape, Types, NULL_OR_OBJECT, NULL_OR_STR};

static EMPTY_OBJECT: Shape = Shape { members: &[] };

static KIND_ONLY: Shape = Shape {
    members: &[ign_req!("kind", Types::STR, "inner discriminator")],
};

static KIND_TEXT: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "content block discriminator"),
        ign_req!("text", Types::STR, "content block text"),
    ],
};

static BUILD_SHORT: Shape = Shape {
    members: &[
        ign_req!("semver", Types::STR, "Muse binary semver"),
        ign_req!("sha", Types::STR, "Muse build commit hash"),
    ],
};

static SESSION_METADATA: Shape = Shape {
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

static RUN_PROMPT: Shape = Shape {
    members: &[
        ign_req!("command_id", Types::STR, "run command correlation ID"),
        ign_req!("kind", Types::STR, "payload discriminator"),
        ign_req!("prompt", Types::STR, "user prompt text"),
        req!("run_stream", Object(&STREAM), Types::OBJECT),
    ],
};

macro_rules! model_configured_shape {
    ($($extra:expr),* $(,)?) => {
        Shape {
            members: &[
                ign_req!("command_id", Types::STR, "run command correlation ID"),
                ign_req!("display_label", Types::STR, "served display label"),
                $($extra,)*
                ign_req!("model_id", Types::STR, "pinned model ID"),
                ign_req!("profile_id", Types::STR, "runtime profile name"),
                ign_req!("provider_id", Types::STR, "model provider ID"),
                req!("run_stream", Object(&STREAM), Types::OBJECT),
                ign_req!("source", Types::STR, "model selection origin"),
            ],
        }
    };
}

macro_rules! run_stream_shape {
    ($($extra:expr),* $(,)?) => {
        Shape {
            members: &[
                ign_req!("command_id", Types::STR, "run command correlation ID"),
                ign_req!("kind", Types::STR, "payload discriminator"),
                req!("run_stream", Object(&STREAM), Types::OBJECT),
                $($extra,)*
            ],
        }
    };
}

static RUN_MODEL_RECORD_BODY: Shape = model_configured_shape!();

static RUN_MODEL_RECORD: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("record", Object(&RUN_MODEL_RECORD_BODY), Types::OBJECT),
    ],
};

static RUN_MODEL_CONFIGURED: Shape =
    model_configured_shape!(ign_req!("kind", Types::STR, "payload discriminator"));

static RUN_OUTPUT_DELTA: Shape = run_stream_shape!(ign_req!(
    "text",
    Types::STR,
    "streamed assistant output chunk"
));

static RUN_TERMINAL_COMPLETED: Shape = Shape {
    members: &[
        ign_req!("command_id", Types::STR, "run command correlation ID"),
        ign_req!("kind", Types::STR, "payload discriminator"),
        ign_req!("reason", Types::NULL, "absence of failure reason"),
        req!("run_stream", Object(&STREAM), Types::OBJECT),
        ign_req!("terminal", Types::STR, "run outcome checked by Fold"),
        ign_req!("text", Types::STR, "final assistant answer"),
    ],
};

static RUN_TERMINAL_FAILED: Shape = Shape {
    members: &[
        ign_req!("command_id", Types::STR, "run command correlation ID"),
        ign_req!("kind", Types::STR, "payload discriminator"),
        ign_req!("reason", Types::STR, "terminal failure explanation"),
        req!("run_stream", Object(&STREAM), Types::OBJECT),
        ign_req!("terminal", Types::STR, "run outcome checked by Fold"),
        ign_req!("text", Types::STR, "terminal error text"),
    ],
};

static ALLOWANCE_WINDOW: Shape = Shape {
    members: &[
        ign_req!("resets_at_ms", Types::INT, "allowance window reset epoch"),
        ign_req!("used_percent", Types::INT, "allowance window utilization"),
    ],
};

static ALLOWANCE: Shape = Shape {
    members: &[
        ign_req!("as_of_ms", Types::INT, "allowance snapshot timestamp"),
        ign_req!("source", Types::STR, "allowance source"),
        ign_req!("tier", NULL_OR_STR, "account quota tier"),
        req!("weekly", Object(&ALLOWANCE_WINDOW), Types::OBJECT),
        req!("window", Object(&ALLOWANCE_WINDOW), Types::OBJECT),
    ],
};

static USAGE_MODEL: Shape = Shape {
    members: &[
        ign_req!("cached_tokens", Types::INT, "cached prompt tokens"),
        ign_req!("calls", Types::INT, "completed model calls"),
        ign_req!("input_tokens", Types::INT, "input token total"),
        ign_req!("model", Types::STR, "served model checked by sweep"),
        ign_req!("output_tokens", Types::INT, "output token total"),
        ign_req!("reasoning_tokens", Types::INT, "reasoning token total"),
    ],
};

static RUN_USAGE: Shape = Shape {
    members: &[
        req!("allowance", Object(&ALLOWANCE), NULL_OR_OBJECT),
        ign_req!("calls", Types::INT, "total model calls"),
        ign_req!("cancelled_calls", Types::INT, "cancelled model calls"),
        ign_req!("children_included", Types::BOOL, "child aggregation flag"),
        ign_req!("command_id", Types::STR, "run command correlation ID"),
        ign_req!("completed_calls", Types::INT, "completed model calls"),
        ign_req!("failed_calls", Types::INT, "failed model calls"),
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("models", List(&USAGE_MODEL), Types::ARRAY),
        req!("run_stream", Object(&STREAM), Types::OBJECT),
    ],
};

static SESSION_END_RESOURCES: Shape = Shape {
    members: &[
        ign_req!("cpu_children_ms", Types::INT, "child CPU milliseconds"),
        ign_req!("cpu_self_ms", Types::INT, "self CPU milliseconds"),
        ign_req!("data_dir_free_bytes", Types::INT, "free data dir bytes"),
        ign_req!("load_avg_1m_hundredths", Types::INT, "host 1m load average"),
        ign_req!("rss_self_peak_bytes", Types::INT, "peak self RSS bytes"),
        ign_req!("rss_tree_peak_bytes", Types::INT, "peak tree RSS bytes"),
        ign_req!("session_log_bytes", Types::INT, "session log file size"),
        ign_req!("threads_live", Types::INT, "live thread count"),
        ign_req!("workspace_free_bytes", Types::INT, "free workspace bytes"),
    ],
};

static SHUTDOWN_STEPS: Shape = Shape {
    members: &[
        ign_req!("drain_ms", Types::INT, "drain phase duration"),
        ign_req!("hooks_ms", Types::INT, "hook shutdown duration"),
        ign_req!("mcp_ms", Types::INT, "MCP shutdown duration"),
        ign_req!(
            "retained_flush_ms",
            Types::INT,
            "retained log flush duration"
        ),
        ign_req!("reviewer_ms", Types::INT, "reviewer shutdown duration"),
    ],
};

static SESSION_END_RECORD: Shape = Shape {
    members: &[
        ign_req!("exit_reason", Types::STR, "session exit reason"),
        req!(
            "resource_usage",
            Object(&SESSION_END_RESOURCES),
            Types::OBJECT
        ),
        ign_req!("schema_version", Types::INT, "record schema version"),
        ign_req!("session_id", Types::STR, "session UUID"),
        req!("shutdown_steps", Object(&SHUTDOWN_STEPS), Types::OBJECT),
        ign_req!("uptime_ms", Types::INT, "session uptime milliseconds"),
    ],
};

static SESSION_END: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("record", Object(&SESSION_END_RECORD), Types::OBJECT),
    ],
};

static SESSION_OPENED_RECORD: Shape = Shape {
    members: &[
        ign_req!("credential_backend", Types::STR, "credential store backend"),
        ign_req!("data_dir_free_bytes", Types::INT, "free data dir bytes"),
        ign_req!(
            "keychain_fallback_reason",
            Types::STR,
            "keychain fallback note"
        ),
        ign_req!("resume", Types::BOOL, "resume flag"),
        ign_req!("schema_version", Types::INT, "record schema version"),
        ign_req!("security_mode", Types::STR, "effective security mode"),
        ign_req!("session_id", Types::STR, "session UUID"),
        ign_req!("workspace_free_bytes", Types::INT, "free workspace bytes"),
        ign_req!(
            "workspace_kind",
            Types::STR,
            "workspace trust classification"
        ),
    ],
};

static SESSION_OPENED: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("record", Object(&SESSION_OPENED_RECORD), Types::OBJECT),
    ],
};

static SESSION_RESUMED_RECORD: Shape = Shape {
    members: &[
        ign_req!("prior_turn_count", Types::INT, "turns before resume"),
        ign_req!("resumed_from_record_id", Types::STR, "prior record UUID"),
        ign_req!("resumed_from_sequence", Types::INT, "prior sequence number"),
        ign_req!("schema_version", Types::INT, "record schema version"),
        ign_req!("session_id", Types::STR, "session UUID"),
    ],
};

static SESSION_RESUMED: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("record", Object(&SESSION_RESUMED_RECORD), Types::OBJECT),
    ],
};

static SESSION_RUN_LINKED: Shape = run_stream_shape!();

static SESSION_STARTED: Shape = Shape {
    members: &[
        ign_req!("background_tasks", Types::STR, "background task mode"),
        ign_req!("command_id", Types::STR, "run command correlation ID"),
        ign_req!("kind", Types::STR, "payload discriminator"),
        ign_req!(
            "previous_session_stream",
            Types::NULL,
            "absent prior session"
        ),
    ],
};

static BRANCH_REF: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "git reference kind"),
        ign_req!("name", Types::STR, "git reference name"),
    ],
};

macro_rules! ws_branch_record_shape {
    ($reason:ident $(, $extra:expr)* $(,)?) => {
        Shape {
            members: &[
                ign_req!("command_id", Types::STR, "run command correlation ID"),
                ign_opt!("commit", Types::STR, "observed HEAD commit hash"),
                $reason!("probe_degraded_reason", Types::STR, "VCS probe degradation"),
                $($extra,)*
                req!("reference", Object(&BRANCH_REF), Types::OBJECT),
                ign_req!("vcs", Types::STR, "VCS kind"),
                ign_req!("workspace_root", Types::STR, "workspace root path"),
            ],
        }
    };
}

static WS_BRANCH_DURABLE_RECORD: Shape = ws_branch_record_shape!(
    ign_opt,
    ign_opt!("probe_ran", Types::BOOL, "whether VCS probe ran")
);

static WS_BRANCH_DURABLE: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("record", Object(&WS_BRANCH_DURABLE_RECORD), Types::OBJECT),
    ],
};

static WS_BRANCH_STREAM_RECORD: Shape = ws_branch_record_shape!(ign_req);

static WS_BRANCH_STREAM: Shape = Shape {
    members: &[
        ign_req!("command_id", Types::STR, "run command correlation ID"),
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("record", Object(&WS_BRANCH_STREAM_RECORD), Types::OBJECT),
    ],
};

static COMMAND_ACCEPTED: Shape = Shape {
    members: &[
        ign_req!("client_id", Types::NULL, "absent interactive client ID"),
        ign_req!("command_id", Types::STR, "run command correlation ID"),
        ign_req!("command_kind", Types::STR, "accepted command kind"),
        ign_req!("kind", Types::STR, "payload discriminator"),
    ],
};

static INTAKE_COMMAND: Shape = Shape {
    members: &[
        ign_req!("background_tasks", Types::STR, "background task mode"),
        ign_req!("kind", Types::STR, "command discriminator"),
        req!("session_metadata", Object(&SESSION_METADATA), Types::OBJECT),
    ],
};

static INTAKE_RECEIVED_RECORD: Shape = Shape {
    members: &[
        req!("command", Object(&INTAKE_COMMAND), Types::OBJECT),
        ign_req!("command_id", Types::STR, "run command correlation ID"),
        ign_req!("kind", Types::STR, "intake record discriminator"),
        req!("session_stream", Object(&STREAM), Types::OBJECT),
    ],
};

static INTAKE_RECEIVED: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("record", Object(&INTAKE_RECEIVED_RECORD), Types::OBJECT),
    ],
};

static INTAKE_SETTLED_RECORD: Shape = Shape {
    members: &[
        ign_req!("command_id", Types::STR, "run command correlation ID"),
        ign_req!("kind", Types::STR, "intake record discriminator"),
        req!("outcome", Object(&KIND_ONLY), Types::OBJECT),
    ],
};

static INTAKE_SETTLED: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("record", Object(&INTAKE_SETTLED_RECORD), Types::OBJECT),
    ],
};

static MCP_SURFACE: Shape = Shape {
    members: &[
        ign_req!("name", Types::STR, "MCP tool surface name"),
        ign_req!("namespace", Types::STR, "MCP tool namespace"),
    ],
};

static MCP_ENTRY: Shape = Shape {
    members: &[
        ign_req!("canonical_id", Types::STR, "canonical tool ID"),
        ign_req!("raw_tool_name", Types::STR, "raw MCP tool name"),
        ign_req!("server_name", Types::STR, "MCP server name"),
        req!("surface", Object(&MCP_SURFACE), Types::OBJECT),
    ],
};

static MCP_CATALOG: Shape = Shape {
    members: &[
        req!("entries", List(&MCP_ENTRY), Types::ARRAY),
        ign_req!("kind", Types::STR, "payload discriminator"),
        ign_req!("schema_version", Types::INT, "catalog schema version"),
    ],
};

static RECONFIG_EFFECTIVE: Shape = Shape {
    members: &[
        ign_req!("display_label", Types::STR, "effective model display label"),
        ign_req!("last_command_id", Types::STR, "reconfigure command ID"),
        ign_req!("model_id", Types::STR, "effective model ID"),
        ign_req!("profile_id", Types::STR, "effective profile ID"),
        ign_req!("provider_id", Types::STR, "effective provider ID"),
        ign_req!("source", Types::STR, "selection source"),
    ],
};

static RECONFIG_PREVIOUS: Shape = Shape {
    members: &[
        ign_req!("display_label", Types::STR, "prior model display label"),
        ign_req!("last_command_id", Types::NULL, "absent prior command ID"),
        ign_req!("model_id", Types::STR, "prior model ID"),
        ign_req!("profile_id", Types::STR, "prior profile ID"),
        ign_req!("provider_id", Types::STR, "prior provider ID"),
        ign_req!("source", Types::STR, "prior selection source"),
    ],
};

static MODEL_RECONFIG_RECORD: Shape = Shape {
    members: &[
        ign_req!("apply_outcome", Types::STR, "reconfigure apply outcome"),
        ign_req!("command_id", Types::STR, "reconfigure command ID"),
        req!("effective", Object(&RECONFIG_EFFECTIVE), Types::OBJECT),
        req!("previous", Object(&RECONFIG_PREVIOUS), Types::OBJECT),
        ign_req!("selection_origin_recorded", Types::BOOL, "origin flag"),
    ],
};

static MODEL_RECONFIG: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("record", Object(&MODEL_RECONFIG_RECORD), Types::OBJECT),
    ],
};

static RETAINED_FACT_RECORD: Shape = Shape {
    members: &[
        req!("payload", Object(&EMPTY_OBJECT), Types::OBJECT),
        ign_req!("payload_schema_version", Types::INT, "fact schema version"),
        ign_req!("payload_type", Types::STR, "retained fact type"),
    ],
};

static RETAINED_FACT: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("record", Object(&RETAINED_FACT_RECORD), Types::OBJECT),
        ign_req!("run_id", Types::STR, "run correlation UUID"),
    ],
};

static CAPTURE_SELECTION: Shape = Shape {
    members: &[
        ign_req!("publication_id", Types::STR, "capture publication UUID"),
        ign_req!("schema_version", Types::INT, "capture schema version"),
        ign_req!("selection", Types::STR, "capture selection mode"),
        req!("session_stream", Object(&STREAM), Types::OBJECT),
    ],
};

static SESSION_META_WRAP: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("record", Object(&SESSION_METADATA), Types::OBJECT),
    ],
};

static PERM_CMD_OUTCOME: Shape = Shape {
    members: &[
        ign_req!("current_snapshot_sha256", Types::STR, "snapshot hash"),
        ign_req!("kind", Types::STR, "settlement outcome kind"),
    ],
};

static PERM_CMD_SETTLED: Shape = Shape {
    members: &[
        ign_req!("command_id", Types::STR, "permission command UUID"),
        ign_req!("command_sequence", Types::INT, "permission command seq"),
        req!("outcome", Object(&PERM_CMD_OUTCOME), Types::OBJECT),
        ign_req!("request_sha256", Types::STR, "request digest"),
        ign_req!("schema_version", Types::INT, "permission schema version"),
        ign_req!("session_id", Types::STR, "session UUID"),
    ],
};

static PERM_FORMAT: Shape = Shape {
    members: &[
        ign_req!("format", Types::STR, "permission snapshot format"),
        ign_req!("schema_version", Types::INT, "format schema version"),
    ],
};

static PERM_ACTOR: Shape = Shape {
    members: &[
        ign_req!("id", Types::NULL, "absent actor ID"),
        ign_req!("kind", Types::STR, "actor kind"),
    ],
};

static PERM_CEILINGS: Shape = Shape {
    members: &[
        req!("approval", StringList, Types::ARRAY),
        req!("filesystem_modes", StringList, Types::ARRAY),
        req!("network_modes", StringList, Types::ARRAY),
        req!("reviewer", StringList, Types::ARRAY),
    ],
};

static PERM_MANAGED: Shape = Shape {
    members: &[
        ign_req!("backend_id", Types::STR, "managed backend ID"),
        req!("component_ceilings", Object(&PERM_CEILINGS), Types::OBJECT),
        ign_req!("constraint_epoch", Types::INT, "constraint epoch"),
        ign_req!("constraint_sha256", Types::STR, "constraint digest"),
        req!("filesystem_rules", EmptyList, Types::ARRAY),
        ign_req!("managed_targets_only", Types::BOOL, "managed targets flag"),
        req!("network_targets", EmptyList, Types::ARRAY),
        ign_req!("platform", Types::STR, "host platform label"),
        ign_req!("schema_version", Types::INT, "managed schema version"),
        req!("unix_sockets", EmptyList, Types::ARRAY),
    ],
};

static PERM_RULE_SUBJECT: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "filesystem rule subject kind"),
        ign_req!("value", Types::STR, "filesystem rule subject path"),
    ],
};

static PERM_FS_RULE: Shape = Shape {
    members: &[
        ign_req!("access", Types::STR, "filesystem access level"),
        req!("subject", Object(&PERM_RULE_SUBJECT), Types::OBJECT),
    ],
};

static PERM_FS: Shape = Shape {
    members: &[
        ign_req!("minimal_runtime_set_version", Types::INT, "runtime set ver"),
        ign_req!("mode", Types::STR, "filesystem mode"),
        ign_req!(
            "protected_metadata",
            Types::BOOL,
            "metadata protection flag"
        ),
        req!("rules", List(&PERM_FS_RULE), Types::ARRAY),
        req!("workspace_roots", EmptyList, Types::ARRAY),
    ],
};

static PERM_NET: Shape = Shape {
    members: &[
        ign_req!("mode", Types::STR, "local command network mode"),
        req!("targets", EmptyList, Types::ARRAY),
        req!("unix_sockets", EmptyList, Types::ARRAY),
    ],
};

static PERM_SNAPSHOT: Shape = Shape {
    members: &[
        ign_req!("approval", Types::STR, "approval posture"),
        req!("filesystem", Object(&PERM_FS), Types::OBJECT),
        req!("local_command_network", Object(&PERM_NET), Types::OBJECT),
        ign_req!("reviewer", Types::STR, "reviewer posture"),
        ign_req!("schema_version", Types::INT, "snapshot schema version"),
    ],
};

static PERM_SOURCE: Shape = Shape {
    members: &[
        ign_req!("display_name", Types::STR, "permission source label"),
        ign_req!("id", Types::NULL, "absent source ID"),
        ign_req!("kind", Types::STR, "permission source kind"),
    ],
};

static PERM_PROFILE: Shape = Shape {
    members: &[
        req!("actor", Object(&PERM_ACTOR), Types::OBJECT),
        ign_req!("cause", Types::STR, "profile commit cause"),
        ign_req!("command", Types::NULL, "absent permission command"),
        ign_req!("definition_sha256", Types::STR, "definition digest"),
        req!("managed_ancestor_sha256", EmptyList, Types::ARRAY),
        req!("managed_enforcement", Object(&PERM_MANAGED), Types::OBJECT),
        req!("pending_action_cancellations", EmptyList, Types::ARRAY),
        ign_req!("permission_epoch", Types::INT, "permission epoch"),
        req!("resolved_snapshot", Object(&PERM_SNAPSHOT), Types::OBJECT),
        ign_req!("resulting_snapshot_sha256", Types::STR, "snapshot digest"),
        ign_req!("schema_version", Types::INT, "profile schema version"),
        req!("source", Object(&PERM_SOURCE), Types::OBJECT),
    ],
};

static ROUTE_FACTS_RECORD: Shape = Shape {
    members: &[
        ign_req!("cwd", Types::STR, "launch working directory"),
        ign_req!("pid", Types::INT, "Muse process ID"),
        ign_req!("terminal_title_identity", Types::STR, "terminal title key"),
    ],
};

static ROUTE_FACTS: Shape = Shape {
    members: &[
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("record", Object(&ROUTE_FACTS_RECORD), Types::OBJECT),
    ],
};

static SESSION_START_PAYLOAD: Shape = Shape {
    members: &[
        ign_req!("activation_source", Types::STR, "session activation origin"),
        ign_req!("background_tasks", Types::STR, "background task mode"),
        ign_req!("schema_version", Types::INT, "intake schema version"),
        req!("session_metadata", Object(&SESSION_METADATA), Types::OBJECT),
        req!("session_stream", Object(&STREAM), Types::OBJECT),
    ],
};

static SESSION_START_INTAKE: Shape = Shape {
    members: &[
        ign_req!("command_id", Types::STR, "run command correlation ID"),
        ign_req!("command_payload_fingerprint", Types::STR, "payload hash"),
        ign_req!("kind", Types::STR, "payload discriminator"),
        req!("payload", Object(&SESSION_START_PAYLOAD), Types::OBJECT),
    ],
};

static USER_MESSAGE: Shape = Shape {
    members: &[req!("content", List(&KIND_TEXT), Types::ARRAY)],
};

static USER_INTENT_ACCEPTED: Shape = Shape {
    members: &[
        req!("bindings", EmptyList, Types::ARRAY),
        ign_req!("delivery_policy", Types::STR, "intent delivery policy"),
        ign_req!("intent_id", Types::STR, "user intent UUID"),
        req!("model_messages", List(&USER_MESSAGE), Types::ARRAY),
        req!("refill_blocks", List(&KIND_TEXT), Types::ARRAY),
        req!("semantic_kind", Object(&KIND_ONLY), Types::OBJECT),
        ign_req!("source_session_id", Types::STR, "source session UUID"),
        ign_req!("surface", Types::STR, "input surface label"),
        ign_req!("wake_policy", Types::STR, "wake policy"),
    ],
};

static INTENT_OUTCOME: Shape = Shape {
    members: &[
        ign_req!("cut_before", Types::STR, "turn cut marker"),
        ign_req!("kind", Types::STR, "materialization outcome kind"),
        ign_req!("run_id", Types::STR, "run correlation UUID"),
        ign_req!("run_started_session_record_id", Types::STR, "start record"),
        ign_req!("run_started_source_record_id", Types::STR, "source record"),
    ],
};

static USER_INTENT_MATERIALIZED: Shape = Shape {
    members: &[
        ign_req!("envelope_record_id", Types::STR, "envelope UUID"),
        ign_req!("envelope_sequence", Types::INT, "envelope sequence"),
        ign_req!("intent_id", Types::STR, "user intent UUID"),
        req!("outcome", Object(&INTENT_OUTCOME), Types::OBJECT),
        ign_req!("source_session_id", Types::STR, "source session UUID"),
    ],
};

pub(super) static IGNORED_RUN_ROWS: &[RowSpec] = &[
    ignored_row!(
        "run.lifecycle.started",
        "run_started",
        "",
        &RUN_PROMPT,
        "run lifecycle start carries no tool call",
    ),
    ignored_row!(
        "run.model.configured",
        "run_model_configured",
        "",
        &RUN_MODEL_CONFIGURED,
        "model configuration checked by model sweep",
    ),
    ignored_row!(
        "run.model.configured",
        "run_model",
        "",
        &RUN_MODEL_RECORD,
        "durable model configuration checked by model sweep",
    ),
    ignored_row!(
        "run.output.delta",
        "run_output_delta",
        "",
        &RUN_OUTPUT_DELTA,
        "streamed assistant text carries no tool call",
    ),
    ignored_row!(
        "run.terminal.completed",
        "run_terminal",
        "",
        &RUN_TERMINAL_COMPLETED,
        "terminal completion folded by Fold",
    ),
    ignored_row!(
        "run.terminal.failed",
        "run_terminal",
        "",
        &RUN_TERMINAL_FAILED,
        "terminal failure folded by Fold",
    ),
    ignored_row!(
        "run.usage",
        "run_usage",
        "",
        &RUN_USAGE,
        "usage totals folded by Fold and model sweep",
    ),
    ignored_row!(
        "turn.input.user",
        "turn_input_user",
        "",
        &RUN_PROMPT,
        "user prompt row carries no tool call",
    ),
    ignored_row!(
        "session.end",
        "session_end",
        "",
        &SESSION_END,
        "session shutdown summary carries no tool call",
    ),
    ignored_row!(
        "session.opened.observed",
        "session_opened",
        "",
        &SESSION_OPENED,
        "session open telemetry carries no tool call",
    ),
    ignored_row!(
        "session.resumed",
        "session_resumed",
        "",
        &SESSION_RESUMED,
        "session resume metadata carries no tool call",
    ),
    ignored_row!(
        "session.run.linked",
        "session_run_linked",
        "",
        &SESSION_RUN_LINKED,
        "session-run link carries no tool call",
    ),
    ignored_row!(
        "session.started",
        "session_started",
        "",
        &SESSION_STARTED,
        "session start carries no tool call",
    ),
    ignored_row!(
        "session.workspace_branch.observed",
        "workspace_branch",
        "",
        &WS_BRANCH_DURABLE,
        "workspace branch metadata carries no tool call",
    ),
    ignored_row!(
        "session.workspace_branch.observed",
        "workspace_branch_observed",
        "",
        &WS_BRANCH_STREAM,
        "stream workspace branch metadata carries no tool call",
    ),
    ignored_row!(
        "runtime.command.accepted",
        "command_accepted",
        "",
        &COMMAND_ACCEPTED,
        "command intake acknowledgement carries no tool call",
    ),
    ignored_row!(
        "runtime.command_intake.received",
        "command_intake",
        "",
        &INTAKE_RECEIVED,
        "command intake receipt carries no tool call",
    ),
    ignored_row!(
        "runtime.command_intake.settled",
        "command_intake",
        "",
        &INTAKE_SETTLED,
        "command intake settlement carries no tool call",
    ),
    ignored_row!(
        "runtime.mcp_tool_identity_catalog",
        "mcp_tool_identity_catalog",
        "",
        &MCP_CATALOG,
        "MCP tool catalog carries no tool call",
    ),
    ignored_row!(
        "runtime.model_reconfigure.completed",
        "model_reconfigure",
        "",
        &MODEL_RECONFIG,
        "model reconfigure checked by model sweep",
    ),
    ignored_row!(
        "runtime.retained_fact",
        "retained_runtime_fact",
        "",
        &RETAINED_FACT,
        "retained runtime marker carries no tool call",
    ),
    ignored_row!(
        "runtime.session.capture_selection",
        "",
        "",
        &CAPTURE_SELECTION,
        "capture selection metadata carries no tool call",
    ),
    ignored_row!(
        "runtime.session.metadata",
        "metadata",
        "",
        &SESSION_META_WRAP,
        "session metadata checked by model sweep",
    ),
    ignored_row!(
        "runtime.session.permission_command_settled",
        "",
        "",
        &PERM_CMD_SETTLED,
        "permission command settlement carries no tool call",
    ),
    ignored_row!(
        "runtime.session.permission_format_declared",
        "",
        "",
        &PERM_FORMAT,
        "permission format declaration carries no tool call",
    ),
    ignored_row!(
        "runtime.session.permission_profile_committed",
        "",
        "",
        &PERM_PROFILE,
        "permission profile snapshot carries no tool call",
    ),
    ignored_row!(
        "runtime.session.route_facts",
        "route_facts",
        "",
        &ROUTE_FACTS,
        "process route telemetry carries no tool call",
    ),
    ignored_row!(
        "runtime.session_start.intake_v3",
        "session_start_intake_v3",
        "",
        &SESSION_START_INTAKE,
        "session start intake carries no tool call",
    ),
    ignored_row!(
        "runtime.user_intent.accepted",
        "",
        "",
        &USER_INTENT_ACCEPTED,
        "user intent acceptance carries no tool call",
    ),
    ignored_row!(
        "runtime.user_intent.materialized",
        "",
        "",
        &USER_INTENT_MATERIALIZED,
        "user intent materialization carries no tool call",
    ),
];
