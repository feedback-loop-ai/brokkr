//! Audit a single serve visit. The export must reproduce each durable
//! envelope in log order, so the two sources need only one semantic fold.
use std::{os::fd::BorrowedFd, path::Path};

use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use super::super::{
    msp::{self, require, Turn},
    wire::{self, JsonSource, Totals},
    Error,
};
use super::{export_command, keep, Evidence, Export, Prefix, Prepared, Receipt, SessionLog};
use crate::secret::BoundSecret;

mod ledger;
use ledger::Ledger;

pub(in super::super) fn boxed(
    prepared: &Prepared<'_>,
    turn: &Turn,
    bindings: &[BoundSecret],
    login: BorrowedFd<'_>,
) -> Result<(Option<Receipt>, Totals), Error> {
    let plan = prepared.plan;
    let (path, argv) = export_command(plan, turn.session)?;
    msp::stdio::run(
        prepared,
        &argv,
        bindings,
        login,
        msp::stdio::Shutdown::Export,
        |_| Ok(()),
    )?;
    let pin = &plan.pin.model;
    let export = read_boxed_export(&path, turn.session, pin)?;
    let (locator, bytes) = read_session_bytes(prepared, turn.session)?;
    let prior = prepared.prior();
    let current = match prior {
        Some(receipt) => receipt.suffix(&locator, &bytes)?,
        None => bytes.as_slice(),
    };
    let (events, _) = Prefix::split(prior, &export.events)?;
    let (mut log, usage) = audit(current, events, turn, pin, prior)?;
    log.prefix = Prefix::of(&export.events, 0)?;
    let mut receipt = Receipt::new(
        locator,
        plan.workdir.clone(),
        pin.clone(),
        &bytes,
        log,
        prior,
        turn.session,
    )?;
    receipt.boxed = Some(turn.visit(prior.and_then(|old| old.boxed.as_ref())));
    Ok((prepared.kept().then_some(receipt), usage))
}

fn read_boxed_export(path: &Path, session: Uuid, pin: &str) -> Result<Export, Error> {
    let bytes = std::fs::read(path).map_err(|_| Error::Export)?;
    let raw = wire::checked_json(&bytes, JsonSource::Export)?;
    Evidence::export_header(&raw)?;
    let export = Export::deserialize(&raw).map_err(|_| Error::Export)?;
    verify_wrapper(&raw, "events", pin)?;
    require(
        !export.verify_session(session)?
            && export.diagnostics.gaps == 0
            && raw["session_terminated_abnormally"] == false,
        Error::Export,
    )?;
    Ok(export)
}

fn read_session_bytes(prepared: &Prepared<'_>, session: Uuid) -> Result<(String, Vec<u8>), Error> {
    let data = Path::new(&prepared.env["XDG_DATA_HOME"]);
    let id = session.to_string();
    let (locator, bytes) = keep::read_data(data, &id).map_err(|_| Error::SessionLog)?;
    require(
        brokkr_core::seat::muse_session_id(&locator) == Some(&id),
        Error::SessionLog,
    )?;
    Ok((locator, bytes))
}

fn verify_wrapper(value: &Value, body: &str, pin: &str) -> Result<(), Error> {
    let nested = value.get(body).ok_or(Error::Export)?;
    wire::verify_except(value, pin, &|v| std::ptr::eq(v, nested))?;
    Ok(())
}

struct AuditContext<'a> {
    log: SessionLog,
    ledger: Ledger,
    turn: &'a Turn,
    pin: &'a str,
    prior: Option<&'a Receipt>,
}

impl AuditContext<'_> {
    fn audit_event(&mut self, event: &Value, line: Option<&str>) -> Result<(), Error> {
        Evidence::exported(event)?;
        verify_wrapper(event, "envelope", self.pin)?;
        let line = line.ok_or(Error::SessionLog)?;
        let row = wire::checked_json(line.as_bytes(), JsonSource::SessionLog)?;
        require(row == event["envelope"], Error::Export)?;
        if row.get("children").is_some() || row.get("retained_frame").is_some() {
            self.observe_frame(&row)
        } else {
            self.observe_row(&row)
        }
    }

    fn observe_frame(&mut self, row: &Value) -> Result<(), Error> {
        wire::verify_value_models(row, self.pin)?;
        let frame = Frame::deserialize(row).map_err(|_| Error::SessionLog)?;
        require(
            frame.retained_frame == "session_permission_transaction"
                && frame.frame_schema_version == 1
                && !frame.children.is_empty(),
            Error::SessionLog,
        )?;
        for (index, child) in frame.children.into_iter().enumerate() {
            require(child.child_index == index, Error::SessionLog)?;
            let raw = child.record_json.as_bytes();
            let nested = wire::checked_json(raw, JsonSource::SessionLog)?;
            self.observe_row(&nested)?;
        }
        Ok(())
    }

    fn observe_row(&mut self, row: &Value) -> Result<(), Error> {
        observe(
            row,
            &mut self.log,
            &mut self.ledger,
            self.turn,
            self.pin,
            self.prior,
        )
    }
}

fn audit(
    bytes: &[u8],
    events: &[Value],
    turn: &Turn,
    pin: &str,
    prior: Option<&Receipt>,
) -> Result<(SessionLog, Totals), Error> {
    let mut ctx = AuditContext {
        log: SessionLog::default(),
        ledger: Ledger::new(prior.map_or(0, Receipt::floor)),
        turn,
        pin,
        prior,
    };
    let mut lines = std::str::from_utf8(bytes)
        .map_err(|_| Error::SessionLog)?
        .lines();
    for event in events {
        ctx.audit_event(event, lines.next())?;
    }
    require(
        lines.next().is_none() && ctx.log.step_count()? == turn.usage.len(),
        Error::SessionLog,
    )?;
    let totals = ctx.ledger.finish(turn)?;
    Ok((ctx.log, totals))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    retained_frame: String,
    frame_schema_version: u32,
    #[serde(rename = "outer_log_ordinal")]
    _ordinal: u64,
    #[serde(rename = "transaction_id")]
    _transaction: String,
    #[serde(rename = "content_sha256")]
    _digest: String,
    children: Vec<Child>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Child {
    child_index: usize,
    record_json: String,
}

#[derive(Deserialize)]
struct Artifact {
    kind: String,
    id: String,
    uri: String,
}

#[derive(Deserialize)]
struct Display<'a> {
    model: &'a str,
    label: String,
    role: String,
}

#[derive(Deserialize)]
struct Roster<'a> {
    #[serde(borrow)]
    agents: Vec<Agent<'a>>,
}

#[derive(Deserialize)]
struct Agent<'a> {
    model: &'a str,
}

impl Display<'_> {
    fn validate(&self) -> Result<(), Error> {
        require(
            (self.role.as_str(), self.model, self.label.as_str())
                == ("reminder", "same-as-main", "goal-reminder reminder"),
            Error::Hidden,
        )
    }
}

fn valid_result(text: &str, failed: bool) -> bool {
    use wire::ToolFailure;
    let failure = ToolFailure::read(text);
    // A failed call can carry the verdict as its entire failure reason.
    // On success the command may have printed a failure prefix itself.
    let output = if failed {
        if failure == Some(ToolFailure::Environment) {
            return false;
        }
        text.strip_prefix(ToolFailure::PREFIX).unwrap_or(text)
    } else {
        text
    };
    // Workspace output ends with the command verdict (Executed::render).
    let exit = output
        .lines()
        .rev()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .and_then(|line| line.strip_prefix("[exit code: "))
        .and_then(|code| code.strip_suffix(']'))
        .and_then(|code| code.parse::<i32>().ok());
    match exit {
        Some(code) => failed == (code != 0),
        None => failed == failure.is_some(),
    }
}

fn verify_row_models(
    row: &Value,
    body: &Body<'_>,
    pin: &str,
    prior: Option<&Receipt>,
) -> Result<(), Error> {
    // Only the typed roster and reminder display have a model policy
    // instead of a served pin. Sweep all their siblings as usual.
    let exempt = match body {
        Body::Runtime(runtime) => runtime.policy_models()?,
        _ => Vec::new(),
    };
    if exempt.is_empty() {
        super::history::verify_models(row, pin, prior)
    } else {
        wire::verify_except(row, pin, &|v| {
            v.as_str()
                .is_some_and(|model| exempt.iter().any(|field| std::ptr::eq(model, *field)))
        })?;
        Ok(())
    }
}

fn observe(
    row: &Value,
    log: &mut SessionLog,
    ledger: &mut Ledger,
    turn: &Turn,
    pin: &str,
    prior: Option<&Receipt>,
) -> Result<(), Error> {
    let source = JsonSource::SessionLog;
    require(
        (
            row["schema_version"].as_u64(),
            row["stream"]["kind"].as_str(),
            row["stream"]["id"].as_str(),
        ) == (
            Some(1),
            Some("session"),
            Some(turn.session.to_string().as_str()),
        ),
        Error::SessionLog,
    )?;
    let record = Row::deserialize(row).map_err(|_| Error::SessionLog)?;
    let event = &row["payload"]["event"];
    verify_row_models(row, &record.body, pin, prior)?;
    if event["kind"] == "tool_output_ref" {
        Evidence::default().record(row, source)?;
    }
    // MSP restores the root metadata immediately before session.resumed.
    if row["payload_type"] != "runtime.session.metadata" {
        log.history.observe(row, source)?;
    }
    if event["kind"] != "status" || event.get("details").is_some() {
        log.steps.observe(row, pin, source)?;
    }
    ledger.record(record, turn)
}

#[derive(Deserialize)]
struct Row<'a> {
    sequence: u64,
    #[serde(flatten, borrow)]
    body: Body<'a>,
}

#[derive(Deserialize)]
#[serde(tag = "payload_type", content = "payload")]
enum Body<'a> {
    #[serde(rename = "runtime.session")]
    Runtime(#[serde(borrow)] ledger::Runtime<'a>),
    #[serde(rename = "runtime.session.task")]
    Startup(#[serde(borrow)] ledger::Runtime<'a>),
    #[serde(rename = "runtime.mcp_tool_identity_catalog")]
    Catalog { entries: Vec<Identity> },
    #[serde(rename = "runtime.model_reconfigure.completed")]
    Reconfigured { record: Reconfigured },
    #[serde(rename = "run.model.configured")]
    Model { record: Model },
    #[serde(
        rename = "tool_batch.effect.started",
        alias = "tool_batch.effect.terminal"
    )]
    Effect { record: Effect, run_id: String },
    #[serde(rename = "session.end")]
    End { record: End },
    #[serde(
        rename = "runtime.session.permission_format_declared",
        alias = "runtime.session.permission_profile_committed",
        alias = "runtime.session.capture_selection",
        alias = "runtime.command_intake.received",
        alias = "session.started",
        alias = "runtime.approval_reconfigure",
        alias = "session.workspace_branch.observed",
        alias = "runtime.session.metadata",
        alias = "session.opened.observed",
        alias = "runtime.command_intake.settled",
        alias = "runtime.session.task_source_committed",
        alias = "runtime.retained_fact",
        alias = "runtime.user_intent.accepted",
        alias = "runtime.user_intent.materialized",
        alias = "runtime.session_start.intake_v3",
        alias = "session.resumed"
    )]
    Metadata(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
struct Identity {
    canonical_id: String,
    server_name: String,
    raw_tool_name: String,
}
#[derive(Deserialize)]
struct Model {
    command_id: String,
    // Required here, checked against the pin by the common model sweep.
    #[serde(rename = "model_id")]
    _model_id: String,
    #[serde(rename = "display_label")]
    _display_label: String,
    provider_id: String,
}
#[derive(Deserialize)]
struct Reconfigured {
    apply_outcome: String,
    previous: Selection,
    effective: Selection,
}

#[derive(Deserialize)]
struct Selection {
    model_id: String,
    display_label: String,
    provider_id: String,
}

#[derive(Deserialize)]
struct Effect {
    call_id: String,
    task_id: String,
    tool_name: Option<String>,
    #[serde(flatten)]
    kind: EffectKind,
}
#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum EffectKind {
    Started,
    Terminal {
        #[serde(deserialize_with = "crate::object::one")]
        outcome: Outcome,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Outcome {
    #[serde(deserialize_with = "super::history::word")]
    kind: ResultKind,
    #[serde(rename = "reason")]
    _reason: Option<String>,
    #[serde(default, deserialize_with = "present_object")]
    task_completion: Option<Completion>,
    #[serde(default)]
    output_ref_count: usize,
}

impl Outcome {
    fn result(&self) -> Result<ResultKind, Error> {
        // A completed effect can deliver a failed task. A failed effect
        // cannot deliver a successful task.
        let result = match &self.task_completion {
            None => self.kind,
            Some(task) => task.result()?,
        };
        require(
            self.kind != ResultKind::Failed || result == ResultKind::Failed,
            Error::SessionLog,
        )?;
        Ok(result)
    }
}

// Missing is allowed, but an explicit null or positional record is not.
fn present_object<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    crate::object::one(input).map(Some)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Completion {
    kind: CompletionKind,
    #[serde(default, deserialize_with = "present_object")]
    terminal: Option<TaskResult>,
    #[serde(rename = "reason")]
    _reason: Option<String>,
}

impl Completion {
    fn result(&self) -> Result<ResultKind, Error> {
        let terminal = self.terminal.as_ref().map(|task| task.kind);
        match self.kind {
            CompletionKind::Terminal => terminal.ok_or(Error::SessionLog),
            CompletionKind::Verdict(kind) => {
                require(
                    terminal.is_none_or(|nested| nested == kind),
                    Error::SessionLog,
                )?;
                Ok(kind)
            }
        }
    }
}

enum CompletionKind {
    Terminal,
    Verdict(ResultKind),
}

impl<'de> Deserialize<'de> for CompletionKind {
    fn deserialize<D: serde::Deserializer<'de>>(input: D) -> Result<Self, D::Error> {
        use serde::de::IntoDeserializer;
        let kind = String::deserialize(input)?;
        if kind == "terminal" {
            Ok(Self::Terminal)
        } else {
            ResultKind::deserialize(kind.into_deserializer()).map(Self::Verdict)
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TaskResult {
    #[serde(deserialize_with = "super::history::word")]
    kind: ResultKind,
    #[serde(rename = "reason")]
    _reason: Option<String>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ResultKind {
    #[serde(alias = "completed", alias = "complete")]
    Succeeded,
    Failed,
}

#[derive(Deserialize)]
struct End {
    exit_reason: String,
    session_id: String,
}

#[cfg(test)]
mod tests;
