//! Wire schema for boxed serve-visit runtime events read by the ledger.
use serde::Deserialize;

use super::super::{
    require,
    wire::{BatchResult, Details, Usage},
    Artifact, Display, Error, Roster,
};

#[derive(Deserialize)]
pub(in super::super) struct Runtime<'a> {
    pub(super) kind: Option<Kind>,
    pub(super) run_id: Option<String>,
    pub(super) task_id: Option<String>,
    #[serde(borrow)]
    pub(super) event: Option<Event<'a>>,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    SessionStartIntakeV4,
    Task,
    Run,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(super) enum Event<'a> {
    Proposed {
        task_id: String,
        task_kind: String,
    },
    Accepted {
        task_id: String,
    },
    Scheduled {
        task_id: String,
        idempotency_key: String,
    },
    SideEffectIntent {
        task_id: String,
        operation: String,
        policy_decision: String,
        idempotency_key: String,
    },
    Started {
        task_id: Option<String>,
    },
    Status {
        task_id: String,
        details: Option<Details>,
    },
    Output {
        task_id: String,
        chunk: String,
        final_result: bool,
    },
    ToolOutputRef {
        task_id: String,
        output_ref: Artifact,
    },
    Failed {
        task_id: String,
    },
    Completed {
        task_id: String,
    },
    Rejected {
        task_id: String,
        origin: Origin,
        failure_kind: Failure,
    },
    TaskStreamLinked {
        task_id: String,
        execution_mode: Mode,
        #[serde(borrow)]
        display: Option<Display<'a>>,
    },
    ModelRequestConfigured {
        toolset: Toolset,
        #[serde(borrow)]
        reminder_roster: Roster<'a>,
    },
    ModelCompleted {
        usage: Usage,
    },
    AssistantMessageCommitted {
        text: String,
    },
    AssistantToolCallsCommitted {
        tool_calls: Vec<Committed>,
    },
    ToolResultBatchCommitted {
        results: Vec<BatchResult>,
    },
    GoalUsageAttribution {
        record: Attribution,
    },
    MemoryReminderChildSessionLinked {
        task_id: String,
        child_session_id: String,
        reminder_agent_id: String,
        parent_session_id: String,
        parent_run_id: String,
    },
    Terminal {
        terminal: String,
    },
    #[serde(
        rename = "context_block_diagnostic",
        alias = "model_response_created",
        alias = "provider_request_options_configured",
        alias = "model_input_trace_recorded",
        alias = "reasoning_committed",
        alias = "reasoning_summary_committed",
        alias = "reasoning_summary_delta",
        alias = "resource_usage_sampled"
    )]
    Detail,
}

impl Runtime<'_> {
    // Borrow the exact validated leaves from the decoded row so a sibling
    // with the same spelling still goes through the model sweep.
    pub(in super::super) fn policy_models(&self) -> Result<Vec<&str>, Error> {
        let mut fields = Vec::new();
        if let Some(Event::ModelRequestConfigured {
            reminder_roster, ..
        }) = &self.event
        {
            for agent in &reminder_roster.agents {
                require(agent.model == "same-as-main", Error::Hidden)?;
                fields.push(agent.model);
            }
        }
        if let Some(Event::TaskStreamLinked {
            display: Some(display),
            ..
        }) = &self.event
        {
            display.validate()?;
            fields.push(display.model);
        }
        Ok(fields)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Mode {
    Foreground,
    Background,
}

#[derive(Deserialize)]
pub(super) struct Origin {
    pub(super) tool_call_id: String,
}

#[derive(Deserialize)]
pub(super) struct Failure {
    pub(super) kind: String,
    pub(super) bad_args_kind: String,
}

#[derive(Deserialize)]
pub(super) struct Committed {
    pub(super) call_id: String,
    pub(super) name: String,
    pub(super) args: String,
}

#[derive(Deserialize)]
pub(super) struct Toolset {
    pub(super) active_tools: Vec<String>,
}

#[derive(Deserialize)]
pub(super) struct Attribution {
    pub(super) owner: Owner,
    pub(super) quantity: Quantity,
    pub(super) usage_family: Family,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Family {
    Tool,
    Provider,
}

#[derive(Deserialize)]
pub(super) struct Owner {
    pub(super) owner_id: String,
    pub(super) owner_type: OwnerType,
    pub(super) requester_kind: String,
    pub(super) run_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum OwnerType {
    ReminderChild,
    MainRoot,
}

#[derive(Deserialize)]
pub(super) struct Quantity {
    pub(super) reported: bool,
    #[serde(default)]
    pub(super) total_tokens: u64,
    pub(super) main_llm_steps: u64,
    #[serde(flatten)]
    pub(super) tokens: Usage,
}
