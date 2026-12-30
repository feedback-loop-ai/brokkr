//! Post-turn evidence from the private store and the registered export.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::os::fd::BorrowedFd;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use super::calls::{Evidence, Story};
use super::fold::Fold;
use super::gate::{self, CommandField, Decision, Entry, Grant, ShellInput, ToolClass};
use super::keep::{self, Prepared};

mod boxed;
mod history;
pub(super) use boxed::boxed;
#[cfg(test)]
mod kept_tests;
use super::steps::Steps;
use super::wire::{self, Durable, Event, JsonSource, OmittedRecord, Record, ToolArgs, ToolCall};
use super::Error;
use crate::adapters::escapes::without_ansi;
use crate::adapters::spawn::{spawn_fed_clean, FoldDisposition, Hints};
use crate::adapters::stderr::StderrEnd;
use crate::drivers::ArgvBuilder;
use crate::secret;
use history::{History, Prefix};
pub(super) use history::{Receipt, Visit};

#[derive(Deserialize)]
struct Export {
    export_schema_version: u32,
    diagnostics: Diagnostics,
    sessions: Vec<Session>,
    events: Vec<Value>,
}

#[derive(Deserialize)]
struct Diagnostics {
    gaps: u64,
    omitted_live_only: u64,
    duplicate_records: u64,
    unknown_payload_kinds: u64,
    unparseable_lines: u64,
}

#[derive(Deserialize)]
struct Session {
    #[serde(deserialize_with = "super::wire::uuid")]
    session_id: Uuid,
    #[serde(deserialize_with = "super::wire::uuid")]
    root_session_id: Uuid,
    is_copied_context: bool,
    saw_history_gap: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum ExportEventKind {
    Record,
    RetainedFrame,
    Gap,
}

#[derive(Deserialize)]
struct ExportEvent {
    kind: ExportEventKind,
    marker: Option<String>,
    omitted_record: Option<OmittedRecord>,
}

pub(super) fn export(
    prepared: &Prepared<'_>,
    session: Uuid,
    expected_steps: usize,
    bindings: &[secret::BoundSecret],
    login: BorrowedFd<'_>,
) -> Result<SessionLog, Error> {
    let plan = prepared.plan;
    let (path, argv) = export_command(plan, session)?;
    let mut child = spawn_fed_clean(
        &argv,
        "",
        &plan.workdir,
        &prepared.env,
        bindings,
        Hints::Omit,
        Some(login),
    )?;
    let mut stdout = child.take_stdout();
    let read = std::io::copy(&mut stdout, &mut std::io::sink());
    drop(stdout);
    let (status, stderr) = child.conclude(FoldDisposition::of(read.is_err(), true))?;
    export_complete(read.is_err(), status.success(), stderr.take(false).end())?;
    let file = File::open(path).map_err(|_| Error::Export)?;
    verify_turn_export(
        &mut BufReader::new(file),
        session,
        &plan.pin.model,
        expected_steps,
        prepared.prior(),
    )
}

pub(super) fn export_complete(
    read_failed: bool,
    success: bool,
    stderr_end: &StderrEnd,
) -> Result<(), Error> {
    if read_failed || !success || !matches!(stderr_end, StderrEnd::Eof) {
        return Err(Error::Export);
    }
    Ok(())
}

#[cfg(test)]
pub(super) fn verify_export(
    source: &mut dyn BufRead,
    session: Uuid,
    pin: &str,
    expected_steps: usize,
) -> Result<SessionLog, Error> {
    verify_turn_export(source, session, pin, expected_steps, None)
}

fn read_export_document(
    source: &mut dyn BufRead,
    pin: &str,
    has_prior: bool,
) -> Result<Export, Error> {
    let mut bytes = Vec::new();
    source.read_to_end(&mut bytes).map_err(|_| Error::Export)?;
    let mut raw = wire::checked_json(&bytes, JsonSource::Export)?;
    if !has_prior {
        wire::verify_value_models(&raw, pin)?;
    }
    Evidence::export_header(&raw)?;
    let export = Export::deserialize(&raw).map_err(|_| Error::Export)?;
    if has_prior {
        raw["events"] = Value::Null;
        wire::verify_value_models(&raw, pin)?;
    }
    Ok(export)
}

fn finish_export_log(
    log: &SessionLog,
    export: &Export,
    gaps: u64,
    saw_gap: bool,
    expected_steps: usize,
) -> Result<(), Error> {
    if log.evidence.hidden_call {
        return Err(Error::Hidden);
    }
    if !log.durable.run_completed {
        return Err(Error::RunOutcome {
            source_name: JsonSource::Export.name(),
            reported: "missing".into(),
        });
    }
    let count = log.step_count()?;
    if gaps != export.diagnostics.gaps
        || saw_gap != (gaps > 0)
        || count == 0
        || count != expected_steps
    {
        return Err(Error::Export);
    }
    Ok(())
}

fn verify_turn_export(
    source: &mut dyn BufRead,
    session: Uuid,
    pin: &str,
    expected_steps: usize,
    prior: Option<&Receipt>,
) -> Result<SessionLog, Error> {
    let export = read_export_document(source, pin, prior.is_some())?;
    let saw_gap = export.verify_session(session)?;
    let mut log = SessionLog::default();
    let (events, prior_gaps) = Prefix::split(prior, &export.events)?;
    for event in events {
        if prior.is_some() {
            history::verify_models(event, pin, prior)?;
        }
        verify_export_event(event, session, pin, &mut log)?;
    }
    let gaps = prior_gaps.saturating_add(log.gaps);
    log.prefix = Prefix::of(&export.events, gaps)?;
    finish_export_log(&log, &export, gaps, saw_gap, expected_steps)?;
    Ok(log)
}

impl Export {
    fn verify_session(&self, session: Uuid) -> Result<bool, Error> {
        let [only] = self.sessions.as_slice() else {
            return Err(Error::Export);
        };
        if self.export_schema_version != 1
            || only.session_id != session
            || only.root_session_id != only.session_id
            || only.is_copied_context
            || !diagnostics_clean(&self.diagnostics)
        {
            return Err(Error::Export);
        }
        Ok(only.saw_history_gap)
    }
}

fn verify_export_event(
    raw: &Value,
    session: Uuid,
    pin: &str,
    log: &mut SessionLog,
) -> Result<(), Error> {
    Evidence::exported(raw)?;
    let event = ExportEvent::deserialize(raw).map_err(|_| Error::Export)?;
    match event.kind {
        ExportEventKind::Gap => {
            let marker = event.marker.as_deref().ok_or(Error::Export)?;
            let omitted = event.omitted_record.as_ref().ok_or(Error::Export)?;
            if !omitted.is_live_only_tool_gap(marker) {
                return Err(Error::Export);
            }
            log.gap();
            Ok(())
        }
        ExportEventKind::Record | ExportEventKind::RetainedFrame => {
            fold_record(&raw["envelope"], session, pin, log, JsonSource::Export)
        }
    }
}

fn diagnostics_clean(diag: &Diagnostics) -> bool {
    diag.duplicate_records == 0
        && diag.unknown_payload_kinds == 0
        && diag.unparseable_lines == 0
        && diag.gaps == diag.omitted_live_only
}

fn fold_record(
    raw: &Value,
    session: Uuid,
    pin: &str,
    log: &mut SessionLog,
    source: JsonSource,
) -> Result<(), Error> {
    if raw.get("children").is_none() {
        if raw.get("retained_marker").is_some() {
            log.gap();
        }
        log.history.observe(raw, source)?;
    }
    log.evidence.record(raw, source)?;
    log.steps.observe(raw, pin, source)?;
    let record = Record::deserialize(raw).map_err(|_| source.error())?;
    for row in record.envelopes(pin, source, |child| {
        log.history.observe(child, source)?;
        log.evidence.record(child, source)?;
        log.steps.observe(child, pin, source)
    })? {
        if row.schema_version != 1 || row.session != session {
            return Err(source.error());
        }
        fold_session_event(&mut log.durable, row.event, source)?;
    }
    Ok(())
}

pub(super) struct TurnAudit<'a> {
    pub(super) session: Uuid,
    pub(super) pin: &'a str,
    pub(super) fold: &'a Fold,
    pub(super) grants: &'a [Grant],
}

pub(super) fn audit(
    prepared: &Prepared<'_>,
    session: Uuid,
    fold: &Fold,
    exported: &SessionLog,
) -> Result<Option<Receipt>, Error> {
    let plan = prepared.plan;
    let data = Path::new(&prepared.env["XDG_DATA_HOME"]);
    let (locator, bytes) =
        keep::read_data(data, &session.to_string()).map_err(|_| Error::SessionLog)?;
    let prior = prepared.prior();
    let current = match prior {
        Some(prior) => prior.suffix(&locator, &bytes)?,
        None => &bytes,
    };
    let decisions =
        File::open(plan.home.path().join("decisions.jsonl")).map_err(|_| Error::DecisionLog)?;
    let turn = TurnAudit {
        session,
        pin: &plan.pin.model,
        fold,
        grants: &plan.grants,
    };
    let mut log = read_turn_log(&mut &current[..], session, turn.pin, prior)?;
    compare(&log, &mut BufReader::new(decisions), &turn, exported)?;
    if !prepared.kept() {
        return Ok(None);
    }
    if brokkr_core::seat::muse_session_id(&locator) != Some(&session.to_string()) {
        return Err(Error::SessionLog);
    }
    log.prefix = exported.prefix.clone();
    Receipt::new(
        locator,
        plan.workdir.clone(),
        plan.pin.model.clone(),
        &bytes,
        log,
        prior,
        session,
    )
    .map(Some)
}

#[cfg(test)]
pub(super) fn audit_with_export(
    log: &mut dyn BufRead,
    decisions: &mut dyn BufRead,
    turn: &TurnAudit<'_>,
    exported: &SessionLog,
) -> Result<(), Error> {
    let session_log = read_session_log(log, turn.session, turn.pin)?;
    compare(&session_log, decisions, turn, exported)
}

fn compare(
    session_log: &SessionLog,
    decisions: &mut dyn BufRead,
    turn: &TurnAudit<'_>,
    exported: &SessionLog,
) -> Result<(), Error> {
    if !session_log.matches_export(exported) {
        return Err(Error::SessionLog);
    }
    audit_session_log(session_log, decisions, turn, Some(exported))
}

#[derive(Debug, PartialEq, Eq)]
struct CommittedCall {
    name: String,
    args: ToolArgs,
}

fn call_label(name: &str, command: &CommandField, id: &str) -> String {
    match command {
        CommandField::Text(command) => format!("{command} ({id})"),
        CommandField::Absent | CommandField::Invalid => format!("{name} ({id})"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HookStatus {
    Allowed,
    Blocked,
    Other,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct SessionLog {
    durable: DurableLog,
    evidence: Evidence,
    steps: Steps,
    history: History,
    gaps: u64,
    prefix: Prefix,
}

impl SessionLog {
    pub(super) fn step_count(&self) -> Result<usize, Error> {
        self.steps.count()
    }

    fn gap(&mut self) {
        self.history.work_started = true;
        self.gaps = self.gaps.saturating_add(1);
    }

    fn matches_export(&self, other: &Self) -> bool {
        self.gaps == other.gaps
            && self.durable == other.durable
            && self.steps == other.steps
            && self.history == other.history
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct DurableLog {
    calls: BTreeMap<String, CommittedCall>,
    hook_starts: BTreeMap<String, String>,
    hook_ends: BTreeMap<String, HookStatus>,
    rejected: BTreeSet<String>,
    results: BTreeMap<String, String>,
    run_completed: bool,
    ended: bool,
}

impl DurableLog {
    fn hooks_by_call(&self) -> Result<BTreeMap<&str, HookStatus>, Error> {
        let mut by_call = BTreeMap::new();
        for (run_id, call_id) in &self.hook_starts {
            let status = self
                .hook_ends
                .get(run_id)
                .copied()
                .unwrap_or(HookStatus::Other);
            if by_call.insert(call_id.as_str(), status).is_some() {
                return Err(Error::SessionLog);
            }
        }
        Ok(by_call)
    }
}

struct AuditContext<'a> {
    log: &'a DurableLog,
    hooks: &'a BTreeMap<&'a str, HookStatus>,
    entries: &'a BTreeMap<String, Entry>,
    fold: &'a Fold,
    grants: &'a [Grant],
    workspace: Option<&'a str>,
}

pub(super) fn audit_session_log(
    session_log: &SessionLog,
    decisions: &mut dyn BufRead,
    turn: &TurnAudit<'_>,
    exported: Option<&SessionLog>,
) -> Result<(), Error> {
    let entries = read_decisions(decisions, turn.session, turn.pin)?;
    check_session_calls(&session_log.durable, &entries.by_call, turn)?;
    verify_evidence(session_log, &entries.evidence, turn.fold, exported)?;
    if !session_log
        .steps
        .matches_stream(&turn.fold.stream_responses)
    {
        return Err(Error::SessionLog);
    }
    Ok(())
}

fn verify_evidence(
    log: &SessionLog,
    decisions: &Evidence,
    fold: &Fold,
    exported: Option<&SessionLog>,
) -> Result<(), Error> {
    let known = |id: &str| {
        log.durable.calls.contains_key(id)
            && (fold.ran.contains_key(id) || fold.blocked.contains_key(id))
    };
    let blocked = |id: &str| fold.blocked.contains_key(id);
    let mut story = Story::in_workspace(fold.evidence.workspace.as_deref());
    for (id, call) in &log.durable.calls {
        story.commit(id, &call.name, call.args.shell());
    }
    let mut sources = vec![
        (JsonSource::Stream, &fold.evidence),
        (JsonSource::SessionLog, &log.evidence),
        (JsonSource::Decision, decisions),
    ];
    if let Some(exported) = exported {
        sources.push((JsonSource::Export, &exported.evidence));
    }
    super::calls::verify_all(&sources, &known, &blocked, &mut story)?;
    Ok(())
}

fn check_session_calls(
    session_log: &DurableLog,
    entries: &BTreeMap<String, Entry>,
    turn: &TurnAudit<'_>,
) -> Result<(), Error> {
    let hooks = session_log.hooks_by_call()?;
    let ctx = AuditContext {
        log: session_log,
        hooks: &hooks,
        entries,
        fold: turn.fold,
        grants: turn.grants,
        workspace: turn.fold.evidence.workspace.as_deref(),
    };
    for (id, call) in &session_log.calls {
        verify_call(id, call, &ctx)?;
    }
    // Every result, rejection, or stdout observation must belong to a durable
    // committed call in the session log.
    for id in session_log
        .results
        .keys()
        .chain(&session_log.rejected)
        .chain(turn.fold.ran.keys())
        .chain(turn.fold.blocked.keys())
    {
        if !session_log.calls.contains_key(id) {
            return Err(Error::Unaudited(id.clone()));
        }
    }
    Ok(())
}

/// `Fold::tool` refuses duplicate stdout call ids, so `fold.blocked` and
/// `fold.ran` are disjoint (pinned by
/// `audit_matches_both_ways_and_refuses_duplicate_stdout_call_ids`).
fn is_blocked(id: &str, ctx: &AuditContext<'_>) -> bool {
    ctx.log.rejected.contains(id)
        && ctx
            .log
            .results
            .get(id)
            .zip(ctx.fold.blocked.get(id))
            .is_some_and(|(log_text, stdout_text)| {
                log_text.starts_with("tool blocked by hook:")
                    && without_ansi(log_text) == *stdout_text
            })
        && ctx.hooks.get(id) == Some(&HookStatus::Blocked)
}

fn workdir_matches(committed: Option<&str>, seen: Option<&str>, workspace: Option<&str>) -> bool {
    match (committed, seen) {
        (Some(expected), Some(actual)) => expected == actual,
        (Some(_), None) => false,
        (None, Some(actual)) => workspace == Some(actual),
        (None, None) => true,
    }
}

fn entry_matches_input(entry: &Entry, input: &ShellInput, workspace: Option<&str>) -> bool {
    entry.command.as_deref() == input.command.as_str()
        && entry.path == input.path
        && workdir_matches(
            input.workdir.as_deref(),
            entry.workdir.as_deref(),
            workspace,
        )
}

fn verify_call(id: &str, call: &CommittedCall, ctx: &AuditContext<'_>) -> Result<(), Error> {
    if is_blocked(id, ctx) {
        return verify_blocked(id, call, ctx);
    }
    let class =
        gate::classify_tool(&call.name).ok_or_else(|| Error::UnauditedTool(call.name.clone()))?;
    verify_ran(id, call, class, ctx)
}

fn verify_blocked(id: &str, call: &CommittedCall, ctx: &AuditContext<'_>) -> Result<(), Error> {
    let parsed = call.args.shell();
    let denied = ctx.entries.get(id).is_some_and(|entry| {
        entry.decision == Decision::Deny
            && entry.tool == call.name
            && parsed
                .as_ref()
                .is_none_or(|input| entry_matches_input(entry, input, ctx.workspace))
    });
    if !denied {
        return Err(Error::Unaudited(format!("{} ({id})", call.name)));
    }
    Ok(())
}

/// Whether Muse answered a todo call itself, without asking the engine's hook.
/// A hook that did run, or a decision it did record, is held to like any other.
fn runs_unhooked(id: &str, class: ToolClass, ctx: &AuditContext<'_>) -> bool {
    class == ToolClass::Plan && !ctx.hooks.contains_key(id) && !ctx.entries.contains_key(id)
}

fn verify_ran(
    id: &str,
    call: &CommittedCall,
    class: ToolClass,
    ctx: &AuditContext<'_>,
) -> Result<(), Error> {
    let input = call.args.shell().ok_or(Error::ShellResult)?;
    let label = call_label(&call.name, &input.command, id);
    let unhooked = runs_unhooked(id, class, ctx);
    if !unhooked && ctx.hooks.get(id) != Some(&HookStatus::Allowed) {
        return Err(Error::HookFailed(label));
    }
    if ctx.log.rejected.contains(id) {
        return Err(Error::Unaudited(id.into()));
    }
    verify_ran_stdout(id, &call.name, &input, ctx)?;
    let allowed_entry = ctx.entries.get(id).is_some_and(|entry| {
        entry.decision == Decision::Allow
            && entry.tool == call.name
            && entry_matches_input(entry, &input, ctx.workspace)
    });
    if !unhooked && !allowed_entry {
        return Err(Error::Unaudited(label));
    }
    if class == ToolClass::Shell || !matches!(input.command, CommandField::Absent) {
        let permitted = matches!(
            &input.command,
            CommandField::Text(command) if input.plain() && gate::allowed(command, ctx.grants)
        );
        if !permitted {
            return Err(Error::Unaudited(label));
        }
    }
    Ok(())
}

fn verify_ran_stdout(
    id: &str,
    name: &str,
    input: &ShellInput,
    ctx: &AuditContext<'_>,
) -> Result<(), Error> {
    let Some(ran) = ctx.fold.ran.get(id) else {
        return Err(Error::Unaudited(call_label(name, &input.command, id)));
    };
    let Some(log_text) = ctx.log.results.get(id) else {
        return Err(Error::Unaudited(call_label(name, &input.command, id)));
    };
    if ran.tool_name.as_deref() != Some(name)
        || without_ansi(log_text) != ran.text
        || ran
            .command
            .as_deref()
            .is_some_and(|seen| input.command.as_str() != Some(seen))
        || ran
            .path
            .as_deref()
            .is_some_and(|seen| input.path.as_deref() != Some(seen))
    {
        return Err(Error::Unaudited(id.into()));
    }
    Ok(())
}

#[derive(Default)]
struct Decisions {
    by_call: BTreeMap<String, Entry>,
    evidence: Evidence,
}

fn read_decisions(
    decisions: &mut dyn BufRead,
    session: Uuid,
    pin: &str,
) -> Result<Decisions, Error> {
    let mut entries = Decisions::default();
    for line in decisions.lines() {
        let line = line.map_err(|_| Error::DecisionLog)?;
        entries.evidence.decision(line.as_bytes(), pin)?;
        let entry: Entry = serde_json::from_str(&line).map_err(|_| Error::DecisionLog)?;
        if entry.session.parse::<Uuid>().ok() != Some(session)
            || entries.by_call.insert(entry.call.clone(), entry).is_some()
        {
            return Err(Error::DecisionLog);
        }
    }
    Ok(entries)
}

#[cfg(test)]
pub(super) fn read_session_log(
    log: &mut dyn BufRead,
    session: Uuid,
    pin: &str,
) -> Result<SessionLog, Error> {
    read_turn_log(log, session, pin, None)
}

fn read_turn_log(
    log: &mut dyn BufRead,
    session: Uuid,
    pin: &str,
    prior: Option<&Receipt>,
) -> Result<SessionLog, Error> {
    let mut state = SessionLog::default();
    for line in log.lines() {
        let line = line.map_err(|_| Error::SessionLog)?;
        let row = wire::checked_json(line.as_bytes(), JsonSource::SessionLog)?;
        history::verify_models(&row, pin, prior)?;
        fold_record(&row, session, pin, &mut state, JsonSource::SessionLog)?;
    }
    if !state.durable.ended {
        return Err(Error::SessionLog);
    }
    if !state.durable.run_completed {
        return Err(Error::RunOutcome {
            source_name: JsonSource::SessionLog.name(),
            reported: "missing".into(),
        });
    }
    Ok(state)
}

fn fold_session_event(
    state: &mut DurableLog,
    event: Event,
    source: JsonSource,
) -> Result<(), Error> {
    match event {
        Event::SessionEnd => state.ended = true,
        Event::Durable(event) => fold_durable(state, event, source)?,
        _ => {}
    }
    Ok(())
}

fn fold_durable(state: &mut DurableLog, durable: Durable, source: JsonSource) -> Result<(), Error> {
    match durable {
        Durable::AssistantToolCallsCommitted { tool_calls } => {
            record_tool_calls(&mut state.calls, tool_calls, source)?;
        }
        Durable::HookRunStarted {
            event,
            held_call,
            run_id,
        } if event == "PreToolUse" => {
            let call_id = held_call.ok_or(source.error())?.tool_call_id;
            if state.hook_starts.insert(run_id, call_id).is_some() {
                return Err(source.error());
            }
        }
        Durable::HookRunTerminal {
            event,
            run_id,
            status,
            exit_code,
            effects,
            error,
        } if event == "PreToolUse" => {
            let outcome = classify_hook(&status, exit_code, &effects, error.as_deref());
            if state.hook_ends.insert(run_id, outcome).is_some() {
                return Err(source.error());
            }
        }
        Durable::Rejected { origin } => {
            if !state.rejected.insert(origin.tool_call_id) {
                return Err(source.error());
            }
        }
        Durable::ToolResultBatchCommitted { results } => {
            // The closed call table has already refused repeats in this source.
            // See b2_duplicate_durable_result_refuses_in_session_and_export.
            for result in results {
                state.results.insert(result.tool_call_id, result.text);
            }
        }
        Durable::Terminal { terminal } => {
            if terminal != "completed" {
                return Err(Error::RunOutcome {
                    source_name: source.name(),
                    reported: terminal,
                });
            }
            state.run_completed = true;
        }
        Durable::HookRunStarted { .. } | Durable::HookRunTerminal { .. } | Durable::Other => {}
    }
    Ok(())
}

fn classify_hook(
    status: &str,
    exit_code: i32,
    effects: &[String],
    error: Option<&str>,
) -> HookStatus {
    let effects: Vec<&str> = effects.iter().map(String::as_str).collect();
    match (status, exit_code, error, effects.as_slice()) {
        ("completed", 0, None, ["rewrite_selected"]) => HookStatus::Allowed,
        ("blocked", 0, None, ["blocked", "permission_denied"]) => HookStatus::Blocked,
        _ => HookStatus::Other,
    }
}

fn record_tool_calls(
    calls: &mut BTreeMap<String, CommittedCall>,
    tools: Vec<ToolCall>,
    source: JsonSource,
) -> Result<(), Error> {
    for call in tools {
        let committed = CommittedCall {
            name: call.name,
            args: call.args,
        };
        if calls.insert(call.call_id, committed).is_some() {
            return Err(source.error());
        }
    }
    Ok(())
}

fn export_command(
    plan: &super::Plan,
    session: Uuid,
) -> Result<(std::path::PathBuf, Vec<String>), Error> {
    let path = plan.home.path().join("export.json");
    let target = path.to_str().ok_or(Error::Export)?;
    let argv = ArgvBuilder::new(plan.argv[0].as_str())
        .args(["export", "--session", &session.to_string(), "--out", target])
        .build();
    Ok((path, argv))
}
