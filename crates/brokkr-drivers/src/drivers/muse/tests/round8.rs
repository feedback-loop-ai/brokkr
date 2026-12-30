use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;

use serde_json::{json, Value};
use uuid::Uuid;

use super::super::calls::schema::{self, Field, Shape, Types};
use super::super::calls::{verify_all, Evidence, Problem, Story};
use super::super::fold::Fold;
use super::super::gate::{self, ArgType, ToolSpec, ADMITTED_TOOLS};
use super::super::proof;
use super::super::wire::{self, JsonSource, PreWorkRow};
use super::super::Error;
use super::corpus::{CorpusKind, Disposition, EQUALITY_CORPUS};
use super::live_tools::{reported_todo_rows, TODO_ROW};
use super::output_refs::reported_output_rows;
use super::round6::{assert_evidence_error, line_with, RecordedTurn};
use super::synth::synth_ran_task;
use super::{envelope, folded, recording, PIN, UPDATED_SESSION};

const LS1_CALL: &str = "call_01a26cb139a3746bb6a143b167ebcf85";
const LS1_TASK: &str = "01a26cb1-3e0b-79e3-8f50-a143f9ae3a2a";
const LS1_SECOND_CALL: &str = "call_01a26cb16dff729da162beb14cbec6ea";
const LS1_SECOND_TASK: &str = "01a26cb1-7069-77f3-810c-c233911f3497";

#[derive(Default)]
struct ObservedObject {
    instances: usize,
    types: BTreeMap<String, Types>,
    counts: BTreeMap<String, usize>,
    nested: BTreeMap<String, ObservedObject>,
    list_items: BTreeMap<String, ObservedObject>,
    list_scalar_types: BTreeMap<String, Types>,
}

impl ObservedObject {
    fn observe(&mut self, value: &Value) {
        let object = value.as_object().expect("observed node must be an object");
        self.instances += 1;
        for (key, val) in object {
            let kind = Types::of(val);
            assert_ne!(
                kind,
                Types::of(&json!(1.5)),
                "unrecorded float at key {key}"
            );
            self.types
                .entry(key.clone())
                .and_modify(|seen| *seen = seen.or(kind))
                .or_insert(kind);
            *self.counts.entry(key.clone()).or_insert(0) += 1;
            match val {
                Value::Object(_) => self.nested.entry(key.clone()).or_default().observe(val),
                Value::Array(items) => self.observe_list(key, items),
                _ => {}
            }
        }
    }

    fn observe_list(&mut self, key: &str, items: &[Value]) {
        for item in items {
            if item.is_object() {
                self.list_items
                    .entry(key.to_owned())
                    .or_default()
                    .observe(item);
                continue;
            }
            let scalar = Types::of(item);
            self.list_scalar_types
                .entry(key.to_owned())
                .and_modify(|seen| *seen = seen.or(scalar))
                .or_insert(scalar);
        }
    }

    fn assert_matches_shape(&self, shape: &Shape, context: &str, skip_body: Option<&str>) {
        assert!(self.instances > 0, "{context}: no recorded instances");
        let observed_keys: BTreeSet<&str> = self.types.keys().map(String::as_str).collect();
        let shape_keys: BTreeSet<&str> = shape.members.iter().map(|m| m.key).collect();
        assert_eq!(
            shape_keys, observed_keys,
            "{context}: schema keys must equal recorded keys in both directions"
        );
        for member in shape.members {
            let key = member.key;
            let seen_types = self.types[key];
            let always_present = self.counts[key] == self.instances;
            assert_eq!(
                member.types, seen_types,
                "{context}.{key}: schema types must equal recorded types"
            );
            assert_eq!(
                member.required, always_present,
                "{context}.{key}: schema required must equal recorded presence ({}/{})",
                self.counts[key], self.instances
            );
            if let Field::Ignored(reason) = member.role {
                assert!(
                    !reason.is_empty(),
                    "{context}.{key}: ignored member must carry a recorded reason"
                );
            }
            if skip_body == Some(key) {
                continue;
            }
            match member.role {
                Field::Object(child) | Field::Settled(child) => {
                    let sub = self
                        .nested
                        .get(key)
                        .unwrap_or_else(|| panic!("{context}.{key}: expected nested object"));
                    sub.assert_matches_shape(child, &format!("{context}.{key}"), None);
                }
                Field::List(child) => {
                    let sub = self
                        .list_items
                        .get(key)
                        .unwrap_or_else(|| panic!("{context}.{key}: expected list of objects"));
                    sub.assert_matches_shape(child, &format!("{context}.{key}[]"), None);
                }
                Field::ObjectOrList(obj_child, list_child) => {
                    let sub = self
                        .nested
                        .get(key)
                        .unwrap_or_else(|| panic!("{context}.{key}: expected nested object"));
                    sub.assert_matches_shape(obj_child, &format!("{context}.{key}"), None);
                    let items = self
                        .list_items
                        .get(key)
                        .unwrap_or_else(|| panic!("{context}.{key}: expected list of objects"));
                    items.assert_matches_shape(list_child, &format!("{context}.{key}[]"), None);
                }
                Field::StringList => {
                    assert_eq!(
                        self.list_scalar_types.get(key).copied(),
                        Some(Types::STR),
                        "{context}.{key}[]: expected string array"
                    );
                }
                Field::Todos => {
                    // `gate::todo_count` reads the items; the tool schema holds it.
                    let items = &self.list_items[key].types;
                    assert!(items.keys().eq(["status", "text"]), "{context}.{key}[]");
                }
                Field::EmptyList => {
                    assert!(
                        !self.list_items.contains_key(key)
                            && !self.list_scalar_types.contains_key(key),
                        "{context}.{key}[]: expected empty array in recordings"
                    );
                }
                _ => {
                    assert!(
                        !self.nested.contains_key(key) || key == "tool_input",
                        "{context}.{key}: nested object must have an explicit Field::Object shape"
                    );
                    assert!(
                        !self.list_items.contains_key(key),
                        "{context}.{key}: list of objects must have an explicit Field::List shape"
                    );
                    assert!(
                        !self.list_scalar_types.contains_key(key),
                        "{context}.{key}: scalar array must have an explicit Field::StringList shape"
                    );
                }
            }
        }
    }
}

fn envelope_row_parts(env: &Value) -> (&str, &str, &str, &Value) {
    let tag = env["payload_type"].as_str().unwrap_or_default();
    let payload = &env["payload"];
    let pk = payload.get("kind").and_then(Value::as_str).unwrap_or("");
    let wrapped = match tag {
        "runtime.session" => match pk {
            "run" | "task" | "security_mode" => Some("event"),
            "agent_tree_initialized" => Some("record"),
            _ => None,
        },
        "runtime.session.task" => Some("event"),
        "tool_batch.effect.started" | "tool_batch.effect.terminal" => Some("record"),
        _ if tag.starts_with("task.lifecycle.") => Some("event"),
        _ => None,
    };
    match wrapped {
        Some(key) => {
            let body = &payload[key];
            let ek = body.get("kind").and_then(Value::as_str).unwrap_or("");
            (tag, pk, ek, body)
        }
        None => (tag, pk, "", payload),
    }
}

fn collect_result_texts(env: &Value, observed: &mut ObservedObject) {
    let tag = env["payload_type"].as_str().unwrap_or_default();
    let payload = &env["payload"];
    let mut texts: Vec<&str> = Vec::new();
    if tag == "tool.result" {
        if let Some(text) = payload["text"].as_str() {
            texts.push(text);
        }
    } else if tag == "runtime.session" {
        let ev = &payload["event"];
        match ev["kind"].as_str() {
            Some("tool_result_batch_committed") => {
                for item in ev["results"].as_array().into_iter().flatten() {
                    if let Some(text) = item["text"].as_str() {
                        texts.push(text);
                    }
                }
            }
            Some("output") => {
                if let Some(text) = ev["chunk"].as_str() {
                    texts.push(text);
                }
            }
            _ => {}
        }
    } else if tag == "task.lifecycle.output" {
        if let Some(text) = payload["event"]["chunk"].as_str() {
            texts.push(text);
        }
    }
    for text in texts {
        if text.trim_start().starts_with('{') {
            let parsed: Value = serde_json::from_str(text).unwrap();
            observed.observe(&parsed);
        }
    }
}

fn iter_ndjson_rows(raw: &str) -> Vec<Value> {
    raw.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[derive(Default)]
struct ObservedCorpus {
    env: ObservedObject,
    durable_run: ObservedObject,
    durable_task: ObservedObject,
    durable_event: ObservedObject,
    durable_record: ObservedObject,
    session_task: ObservedObject,
    task: ObservedObject,
    effect: ObservedObject,
    retained_frame: ObservedObject,
    session_gap: ObservedObject,
    export_doc: ObservedObject,
    export_record: ObservedObject,
    export_retained: ObservedObject,
    export_gap: ObservedObject,
    rows: BTreeMap<(String, String, String), ObservedObject>,
    result_text: ObservedObject,
}

impl ObservedCorpus {
    fn observe_envelope(&mut self, env: &Value, ev_check: &mut Evidence, source: JsonSource) {
        ev_check
            .record(env, source)
            .unwrap_or_else(|err| panic!("recorded row failed Evidence::record: {err}: {env}"));
        self.env.observe(env);
        let tag = env["payload_type"].as_str().unwrap_or_default();
        let payload = &env["payload"];
        let pk = payload.get("kind").and_then(Value::as_str).unwrap_or("");
        match (tag, pk) {
            ("runtime.session", "run") => self.durable_run.observe(payload),
            ("runtime.session", "task") => self.durable_task.observe(payload),
            ("runtime.session", "security_mode") => self.durable_event.observe(payload),
            ("runtime.session", "agent_tree_initialized") => self.durable_record.observe(payload),
            ("runtime.session.task", _) => self.session_task.observe(payload),
            ("tool_batch.effect.started" | "tool_batch.effect.terminal", _) => {
                self.effect.observe(payload);
            }
            _ if tag.starts_with("task.lifecycle.") => self.task.observe(payload),
            _ => {}
        }
        let (row_tag, row_pk, row_ek, body) = envelope_row_parts(env);
        self.rows
            .entry((row_tag.into(), row_pk.into(), row_ek.into()))
            .or_default()
            .observe(body);
        collect_result_texts(env, &mut self.result_text);
    }

    fn observe_rows(&mut self, rows: &[Value], source: JsonSource) {
        let mut ev_check = Evidence::default();
        for row in rows {
            if row.get("payload_type").is_some() {
                self.observe_envelope(row, &mut ev_check, source);
                continue;
            }
            ev_check.record(row, source).unwrap_or_else(|err| {
                panic!("recorded non-envelope row failed Evidence::record: {err}: {row}")
            });
            if row.get("retained_frame").is_some() {
                self.retained_frame.observe(row);
                for child in row["children"].as_array().unwrap() {
                    let inner: Value =
                        serde_json::from_str(child["record_json"].as_str().unwrap()).unwrap();
                    self.observe_envelope(&inner, &mut ev_check, source);
                }
            } else if row.get("retained_marker").is_some() {
                self.session_gap.observe(row);
            } else {
                panic!("unrecognized non-envelope row in recording: {row}");
            }
        }
    }
}

fn generate_real_decisions(hooks_raw: &str) -> String {
    let temp = tempfile::NamedTempFile::new().unwrap();
    let grants = vec!["ls".to_string()];
    for line in hooks_raw.lines().filter(|l| !l.trim().is_empty()) {
        let mut out = Vec::new();
        gate::run(temp.path(), &grants, &mut Cursor::new(line), &mut out).unwrap();
        let reply: Value = serde_json::from_slice(&out).unwrap();
        assert_eq!(reply["hookSpecificOutput"]["hookEventName"], "PreToolUse");
    }
    std::fs::read_to_string(temp.path()).unwrap()
}

fn recorded_decisions_from_session(gate_name: &str, session_name: &str) -> String {
    let session_raw = recording(session_name);
    let mut call_to_run: BTreeMap<String, String> = BTreeMap::new();
    let mut run_to_status: BTreeMap<String, String> = BTreeMap::new();
    for line in session_raw.lines().filter(|l| !l.trim().is_empty()) {
        let row: Value = serde_json::from_str(line).unwrap();
        if row["payload_type"] != "runtime.session" {
            continue;
        }
        let ev = &row["payload"]["event"];
        match ev["kind"].as_str() {
            Some("hook_run_started") => {
                let call_id = ev["held_call"]["tool_call_id"]
                    .as_str()
                    .or_else(|| ev["held_call"]["call_id"].as_str());
                if let Some(call_id) = call_id {
                    call_to_run.insert(call_id.into(), ev["run_id"].as_str().unwrap().into());
                }
            }
            Some("hook_run_terminal") => {
                run_to_status.insert(
                    ev["run_id"].as_str().unwrap().into(),
                    ev["status"].as_str().unwrap().into(),
                );
            }
            _ => {}
        }
    }
    let hooks_raw = recording(gate_name);
    hooks_raw
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|line| {
            let event: Value = serde_json::from_str(line).unwrap();
            let call = event["tool_use_id"].as_str().unwrap();
            let status = run_to_status[&call_to_run[call]].as_str();
            let decision = match status {
                "completed" | "failed" => "allow",
                "blocked" => "deny",
                other => panic!("unexpected recorded hook status {other} in {session_name}"),
            };
            let tool_input = &event["tool_input"];
            let mut row = json!({
                "session": event["session_id"],
                "call": call,
                "tool": event["tool_name"],
                "command": tool_input.get("command").and_then(Value::as_str),
                "path": tool_input.get("path").and_then(Value::as_str),
                "decision": decision,
            });
            if let Some(dir) = tool_input.get("workdir").and_then(Value::as_str) {
                row["workdir"] = json!(dir);
            }
            row.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn is_ran_tool_text(text: &str) -> bool {
    !text.starts_with("tool blocked by hook:") && !text.starts_with("tool denied:")
}

fn index_tool_names(rows: &[Value]) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut task_tools = BTreeMap::new();
    let mut committed = BTreeMap::new();
    for row in rows {
        let tag = row["payload_type"].as_str().unwrap_or("");
        let event = &row["payload"]["event"];
        match (tag, event["kind"].as_str()) {
            ("task.lifecycle.proposed", _) | ("runtime.session", Some("proposed")) => {
                if let (Some(tid), Some(tk)) = (
                    event["task_id"].as_str(),
                    event["task_kind"]
                        .as_str()
                        .and_then(|s| s.strip_prefix("tool.")),
                ) {
                    task_tools.insert(tid.into(), tk.into());
                }
            }
            ("runtime.session", Some("assistant_tool_calls_committed")) => {
                for call in event["tool_calls"].as_array().into_iter().flatten() {
                    if let (Some(cid), Some(name)) =
                        (call["call_id"].as_str(), call["name"].as_str())
                    {
                        committed.insert(cid.into(), name.into());
                    }
                }
            }
            _ => {}
        }
    }
    (task_tools, committed)
}

fn collect_running_tools_from_rows(rows: &[Value], out: &mut BTreeSet<String>) {
    let (task_tools, committed) = index_tool_names(rows);
    for row in rows {
        let tag = row["payload_type"].as_str().unwrap_or("");
        let payload = &row["payload"];
        let event = &payload["event"];
        match (tag, event["kind"].as_str()) {
            ("tool.result", _) if is_ran_tool_text(payload["text"].as_str().unwrap_or("")) => {
                if let Some(name) = payload["correlation_facts"]["tool_name"].as_str() {
                    out.insert(name.into());
                }
            }
            ("task.lifecycle.output", _) | ("runtime.session", Some("output")) => {
                if let Some(name) = event["task_id"]
                    .as_str()
                    .and_then(|tid| task_tools.get(tid))
                {
                    out.insert(name.clone());
                }
            }
            ("runtime.session", Some("tool_result_batch_committed")) => {
                for res in event["results"].as_array().into_iter().flatten() {
                    let ran = is_ran_tool_text(res["text"].as_str().unwrap_or(""));
                    if let Some(name) = ran
                        .then(|| res["tool_call_id"].as_str())
                        .flatten()
                        .and_then(|cid| committed.get(cid))
                    {
                        out.insert(name.clone());
                    }
                }
            }
            _ => {}
        }
    }
}

fn observed_running_tools_in_corpus() -> BTreeSet<String> {
    let mut ran = BTreeSet::new();
    for entry in EQUALITY_CORPUS {
        match entry.disposition {
            Disposition::Include(CorpusKind::Stream | CorpusKind::SessionLog) => {
                let rows = iter_ndjson_rows(&recording(entry.file));
                collect_running_tools_from_rows(&rows, &mut ran);
            }
            Disposition::Include(CorpusKind::Export) => {
                let doc: Value = serde_json::from_str(&recording(entry.file)).unwrap();
                let rows: Vec<Value> = doc["events"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|ev| ev.get("envelope").cloned())
                    .collect();
                collect_running_tools_from_rows(&rows, &mut ran);
            }
            Disposition::Include(CorpusKind::Gate | CorpusKind::RequestWitness)
            | Disposition::Exclude => {}
        }
    }
    ran
}

fn recorded_ran_commands(stream_rows: &[Value]) -> Result<BTreeMap<String, String>, String> {
    let mut ran = BTreeMap::new();
    for row in stream_rows
        .iter()
        .filter(|row| row["payload_type"] == "tool.result")
    {
        let text = row["payload"]["text"].as_str().unwrap_or("");
        if row["payload"]["correlation_facts"]["outcome"] != "success" || !is_ran_tool_text(text) {
            continue;
        }
        let call_id = row["payload"]["call_id"]
            .as_str()
            .ok_or_else(|| "successful tool.result has no call_id".to_owned())?;
        let parsed: Value = serde_json::from_str(text)
            .map_err(|_| format!("successful tool.result {call_id} is not JSON"))?;
        let command = parsed["command"]
            .as_str()
            .ok_or_else(|| format!("successful tool.result {call_id} names no command"))?;
        ran.insert(call_id.to_owned(), command.to_owned());
    }
    if ran.is_empty() {
        return Err("recorded stream has no successful ran tool call".to_owned());
    }
    Ok(ran)
}

pub(super) fn bind_witness_aliases(
    stream_rows: &[Value],
    witness: &Value,
) -> Result<BTreeSet<String>, String> {
    let ran_commands = recorded_ran_commands(stream_rows)?;
    let inputs = witness["body"]["input"]
        .as_array()
        .ok_or_else(|| "RequestWitness body.input must be an array".to_owned())?;
    let ran_outputs: BTreeSet<&str> = inputs
        .iter()
        .filter(|item| {
            item["type"] == "function_call_output"
                && is_ran_tool_text(item["output"].as_str().unwrap_or(""))
        })
        .filter_map(|item| item["call_id"].as_str())
        .collect();
    let mut aliases = BTreeSet::new();
    for item in inputs {
        if item["type"] != "function_call" {
            continue;
        }
        let Some(call_id) = item["call_id"].as_str() else {
            continue;
        };
        let Some(wire_name) = item["name"].as_str() else {
            continue;
        };
        let Some(stream_command) = ran_commands.get(call_id) else {
            continue;
        };
        if !ran_outputs.contains(call_id) {
            continue;
        }
        let arguments = item["arguments"]
            .as_str()
            .ok_or_else(|| format!("witness call {call_id} has no arguments string"))?;
        let parsed: Value = serde_json::from_str(arguments)
            .map_err(|_| format!("witness call {call_id} arguments are not JSON"))?;
        let command = parsed["command"]
            .as_str()
            .ok_or_else(|| format!("witness call {call_id} arguments name no command"))?;
        if command != stream_command {
            return Err(format!(
                "witness call {call_id} arguments command {command:?} differs from recorded stream command {stream_command:?}"
            ));
        }
        aliases.insert(wire_name.to_owned());
    }
    Ok(aliases)
}

pub(super) fn observed_running_wire_aliases_in_corpus() -> BTreeSet<String> {
    let mut aliases = BTreeSet::new();
    let witnesses: Vec<_> = EQUALITY_CORPUS
        .iter()
        .filter(|entry| entry.disposition == Disposition::Include(CorpusKind::RequestWitness))
        .collect();
    assert!(
        !witnesses.is_empty(),
        "EQUALITY_CORPUS must explicitly classify at least one RequestWitness entry"
    );
    for witness in witnesses {
        let (prefix, _) = witness
            .file
            .split_once(".requests/")
            .expect("RequestWitness path must live under <capture>.requests/");
        let stream_file = format!("{prefix}.ndjson");
        let paired = EQUALITY_CORPUS
            .iter()
            .find(|entry| entry.file == stream_file)
            .unwrap_or_else(|| {
                panic!(
                    "{stream_file} paired with {} must be listed in EQUALITY_CORPUS",
                    witness.file
                )
            });
        assert_eq!(
            paired.disposition,
            Disposition::Include(CorpusKind::Stream),
            "{stream_file} paired with {} must be an included corpus stream",
            witness.file
        );
        let stream_rows = iter_ndjson_rows(&recording(&stream_file));
        let doc: Value = serde_json::from_str(&recording(witness.file)).unwrap();
        let bound = bind_witness_aliases(&stream_rows, &doc)
            .unwrap_or_else(|error| panic!("{}: {error}", witness.file));
        assert!(
            !bound.is_empty(),
            "{} must bind at least one recorded wire alias",
            witness.file
        );
        aliases.extend(bound);
    }
    aliases
}

/// The one array argument the gate reads, as `gate::todo_count` types it.
fn recorded_todos_schema() -> Value {
    json!({
        "items": {
            "additionalProperties": false,
            "properties": {
                "status": {
                    "enum": ["pending", "in_progress", "completed", "cancelled"],
                    "type": "string",
                },
                "text": {"description": "Todo item text.", "type": "string"},
            },
            "required": ["text", "status"],
            "type": "object",
        },
        "type": "array",
    })
}

pub(super) fn check_tools_table_equals_recorded_schema(
    admitted: &[ToolSpec],
) -> Result<(), String> {
    let mut observed_running = observed_running_tools_in_corpus();
    let mut reported = BTreeSet::new();
    collect_running_tools_from_rows(&reported_todo_rows(), &mut reported);
    assert!(
        reported.contains("write_todos") && !observed_running.contains("write_todos"),
        "a recording now shows write_todos running: drop the reported call"
    );
    observed_running.insert("write_todos".into());
    let observed_aliases = observed_running_wire_aliases_in_corpus();
    assert!(
        !observed_aliases.is_empty(),
        "corpus request recordings must bind at least one executed wire alias"
    );
    let mut expected_names = observed_running.clone();
    expected_names.extend(observed_aliases);

    let admitted_canonical: BTreeSet<String> = admitted
        .iter()
        .map(|spec| spec.name.strip_prefix("muse.").unwrap_or(spec.name).into())
        .collect();
    if admitted_canonical != observed_running {
        return Err(format!(
            "canonical ADMITTED_TOOLS {admitted_canonical:?} must equal corpus running tools {observed_running:?}"
        ));
    }
    let admitted_names: BTreeSet<String> = admitted.iter().map(|spec| spec.name.into()).collect();
    if admitted_names != expected_names {
        return Err(format!(
            "ADMITTED_TOOLS {admitted_names:?} must equal recorded running tools {expected_names:?}"
        ));
    }

    let tools_doc: Value = serde_json::from_str(&recording("requests-shared/tools.json")).unwrap();
    let tool_list = tools_doc[0]["tools"].as_array().unwrap();
    for spec in admitted {
        let schema_name = spec.name.strip_prefix("muse.").unwrap_or(spec.name);
        let entry = tool_list
            .iter()
            .find(|item| item["name"] == schema_name)
            .ok_or_else(|| format!("missing tool {schema_name} in tools.json"))?;
        let params = &entry["parameters"];
        let props = params["properties"].as_object().unwrap();
        let required: BTreeSet<&str> = params["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect();
        let recorded_names: BTreeSet<&str> = props.keys().map(String::as_str).collect();
        let table_names: BTreeSet<&str> = spec.arguments.iter().map(|a| a.name).collect();
        if table_names != recorded_names {
            return Err(format!(
                "ADMITTED_TOOLS arguments for {} ({table_names:?}) must equal requests-shared/tools.json ({recorded_names:?})",
                spec.name
            ));
        }
        for arg in spec.arguments {
            let expected_type = match props[arg.name]["type"].as_str().unwrap() {
                "string" => ArgType::String,
                "integer" => ArgType::Integer,
                "boolean" => ArgType::Boolean,
                "array" if props[arg.name] == recorded_todos_schema() => ArgType::Todos,
                other => {
                    return Err(format!(
                        "unexpected JSON schema type {other} for {}.{}",
                        spec.name, arg.name
                    ));
                }
            };
            if arg.kind != expected_type || arg.nullable != !required.contains(arg.name) {
                return Err(format!(
                    "arg schema mismatch for {}.{}",
                    spec.name, arg.name
                ));
            }
        }
    }
    Ok(())
}

fn assert_tools_table_equals_recorded_schema() {
    check_tools_table_equals_recorded_schema(&ADMITTED_TOOLS).unwrap();
}

fn is_first_model_answer_row(row: &Value) -> bool {
    let tag = row["payload_type"].as_str().unwrap_or("");
    let phase = row["payload"]["event"]["details"]["phase"].as_str();
    phase == Some("stream_succeeded")
        || matches!(
            tag,
            "run.output.delta" | "tool.result" | "run.terminal.completed"
        )
}

fn assert_pre_work_table_equals_recordings() {
    let mut observed: BTreeSet<PreWorkRow> = BTreeSet::new();
    for entry in EQUALITY_CORPUS {
        if entry.disposition != Disposition::Include(CorpusKind::Stream) {
            continue;
        }
        let rows = iter_ndjson_rows(&recording(entry.file));
        let mut state = wire::PreWorkState::default();
        let mut answered = false;
        for (idx, row) in rows.iter().enumerate() {
            let tag = row["payload_type"].as_str().unwrap();
            let payload = &row["payload"];
            if !answered && is_first_model_answer_row(row) {
                answered = true;
            }
            if !answered {
                let matched = wire::pre_work_match(tag, payload, &mut state).unwrap_or_else(|| {
                    panic!(
                        "{}:{}: recorded pre-work row {tag} is missing from PRE_WORK_ROWS",
                        entry.file,
                        idx + 1
                    )
                });
                observed.insert(matched);
            } else {
                assert!(
                    wire::pre_work_match(tag, payload, &mut state).is_none(),
                    "{}:{}: post-answer row {tag} must not match PRE_WORK_ROWS",
                    entry.file,
                    idx + 1
                );
            }
        }
    }
    let table: BTreeSet<PreWorkRow> = wire::PRE_WORK_ROWS.iter().copied().collect();
    assert_eq!(
        table, observed,
        "wire::PRE_WORK_ROWS must equal recorded pre-work rows in both directions"
    );
}

/// A1 + A9: compute the observed key/type/presence tree across every recorded
/// source (stdout, session log, export, gate inputs, decision log, tool schema)
/// and assert E1's member table, the gate's argument table, and decoders equal
/// that tree in both directions.
fn assert_corpus_accounts_for_every_recording_on_disk() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/evidence/adapters/muse-code-1-4");
    let on_disk: BTreeSet<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| {
            name.ends_with(".ndjson")
                || name.ends_with(".stdout")
                || name.ends_with(".jsonl")
                || name.ends_with("export.json")
                || name.ends_with(".gate.txt")
        })
        .collect();
    let mut listed_top = BTreeSet::new();
    let mut listed_all = BTreeSet::new();
    for entry in EQUALITY_CORPUS {
        assert!(
            !entry.reason.trim().is_empty(),
            "{}: corpus entry must carry a one-line reason",
            entry.file
        );
        assert!(
            listed_all.insert(entry.file.to_owned()),
            "{}: duplicate corpus entry",
            entry.file
        );
        if entry.disposition == Disposition::Include(CorpusKind::RequestWitness) {
            assert!(
                dir.join(entry.file).is_file(),
                "{}: RequestWitness file must exist on disk",
                entry.file
            );
        } else {
            listed_top.insert(entry.file.to_owned());
        }
    }
    assert_eq!(
        listed_top, on_disk,
        "EQUALITY_CORPUS must list every top-level recording under docs/evidence/adapters/muse-code-1-4"
    );
    let echo = EQUALITY_CORPUS
        .iter()
        .find(|entry| entry.file == "echo-l2-export.json")
        .unwrap();
    assert_eq!(echo.disposition, Disposition::Exclude);
}

fn observe_recorded_sources(corpus: &mut ObservedCorpus) {
    assert_corpus_accounts_for_every_recording_on_disk();
    for entry in EQUALITY_CORPUS {
        let name = entry.file;
        match entry.disposition {
            Disposition::Include(CorpusKind::Stream) => {
                let raw = recording(name);
                let rows = iter_ndjson_rows(&raw);
                let pin = rows
                    .iter()
                    .find_map(|env| {
                        (env["payload_type"] == "run.model.configured")
                            .then(|| env["payload"]["model_id"].as_str())
                            .flatten()
                    })
                    .unwrap_or(PIN);
                let mut fold = Fold::default();
                for line in raw.lines().filter(|l| !l.trim().is_empty()) {
                    fold.read(line.as_bytes(), pin)
                        .unwrap_or_else(|err| panic!("{name}: Fold::read failed: {err}"));
                }
                corpus.observe_rows(&rows, JsonSource::Stream);
            }
            Disposition::Include(CorpusKind::SessionLog) => {
                let raw = recording(name);
                let rows = iter_ndjson_rows(&raw);
                let session: Uuid = rows
                    .iter()
                    .find_map(|r| r["stream"]["id"].as_str())
                    .unwrap()
                    .parse()
                    .unwrap();
                // A retained log spans visits, but each proof covers one turn.
                let mut lines = raw.split_inclusive('\n');
                let mut turn = String::new();
                for row in &rows {
                    turn.push_str(lines.next().unwrap());
                    if row["payload_type"] == "session.end" {
                        proof::read_session_log(&mut Cursor::new(&turn), session, PIN)
                            .unwrap_or_else(|err| panic!("{name}: read_session_log failed: {err}"));
                        turn.clear();
                    }
                }
                assert!(turn.is_empty(), "{name}: unfinished turn");
                corpus.observe_rows(&rows, JsonSource::SessionLog);
            }
            Disposition::Include(CorpusKind::Export) => observe_export_recording(name, corpus),
            Disposition::Include(CorpusKind::Gate | CorpusKind::RequestWitness)
            | Disposition::Exclude => {}
        }
    }
}

fn observe_export_recording(name: &str, corpus: &mut ObservedCorpus) {
    let raw = recording(name);
    let doc: Value = serde_json::from_str(&raw).unwrap();
    if name == "seat-hook-gate-updated.export.json" {
        let session: Uuid = UPDATED_SESSION.parse().unwrap();
        proof::verify_export(&mut Cursor::new(&raw), session, PIN, 7).unwrap();
    }
    Evidence::export_header(&doc)
        .unwrap_or_else(|err| panic!("{name}: export_header failed: {err}"));
    corpus.export_doc.observe(&doc);
    let mut rows = Vec::new();
    for ev in doc["events"].as_array().unwrap() {
        Evidence::exported(ev).unwrap_or_else(|err| panic!("{name}: exported failed: {err}: {ev}"));
        match ev["kind"].as_str() {
            Some("record") => {
                corpus.export_record.observe(ev);
                rows.push(ev["envelope"].clone());
            }
            Some("retained_frame") => {
                corpus.export_retained.observe(ev);
                rows.push(ev["envelope"].clone());
            }
            Some("gap") => corpus.export_gap.observe(ev),
            other => panic!("{name}: unexpected export event kind {other:?}"),
        }
    }
    corpus.observe_rows(&rows, JsonSource::Export);
}

/// The one admitted row no recording shows: the durable twin of a recorded
/// `task.lifecycle.failed`, in the envelope of a recorded durable task row
/// (decision 0173 ruling 9). The first capture of it must replace this row.
fn observe_ruled_task_failure(corpus: &mut ObservedCorpus) {
    let key = ("runtime.session".into(), "task".into(), "failed".into());
    assert!(
        !corpus.rows.contains_key(&key),
        "a recording now shows the durable task failure: drop the ruled row"
    );
    let failure = iter_ndjson_rows(&recording("cap-perm-readonly.ndjson"))
        .into_iter()
        .find(|row| row["payload_type"] == "task.lifecycle.failed")
        .unwrap();
    let mut durable = iter_ndjson_rows(&recording("seat-hook-gate-updated.session.jsonl"))
        .into_iter()
        .find(|row| {
            row["payload_type"] == "runtime.session"
                && row["payload"]["kind"] == "task"
                && row["payload"]["event"]["kind"] == "completed"
        })
        .unwrap();
    durable["payload"]["task_id"] = failure["payload"]["task_id"].clone();
    durable["payload"]["event"] = failure["payload"]["event"].clone();
    corpus.observe_rows(&[durable], JsonSource::SessionLog);
}

/// The one stdout row that is reported and not recorded (decision 0173 ruling
/// 11). The first capture of it must replace this row.
fn observe_reported_todo_snapshot(corpus: &mut ObservedCorpus) {
    assert!(
        !corpus.rows.keys().any(|(tag, ..)| tag == TODO_ROW),
        "a recording now shows the todo snapshot: drop the reported row"
    );
    let rows: Vec<Value> = reported_todo_rows()
        .into_iter()
        .filter(|row| row["payload_type"] == TODO_ROW)
        .collect();
    corpus.observe_rows(&rows, JsonSource::Stream);
}

/// The reported `output_ref` of a large `bash` output, on stdout and in its
/// ruled durable twin (decision 0173 ruling 14). It alone has no
/// `patch_summary`: the first capture of one must replace these rows.
fn observe_reported_output_refs(corpus: &mut ObservedCorpus) {
    let [stream, session] = reported_output_rows();
    for (raw, source) in [
        (stream, JsonSource::Stream),
        (session, JsonSource::SessionLog),
    ] {
        let rows = iter_ndjson_rows(&raw);
        let spec = envelope_row_parts(&rows[0]);
        let recorded = &corpus.rows[&(spec.0.into(), spec.1.into(), spec.2.into())];
        let refs = &recorded.nested["output_ref"];
        assert_eq!(
            refs.counts["patch_summary"], refs.instances,
            "a recording now shows an output without a patch summary: drop the reported rows"
        );
        corpus.observe_rows(&rows, source);
    }
}

fn assert_gate_and_decisions_equal_record() {
    let mut obs_hook = ObservedObject::default();
    let mut obs_decisions = ObservedObject::default();
    let mut dec_ev = Evidence::default();
    let gate_files: Vec<&str> = EQUALITY_CORPUS
        .iter()
        .filter(|entry| entry.disposition == Disposition::Include(CorpusKind::Gate))
        .map(|entry| entry.file)
        .collect();
    assert_eq!(
        gate_files,
        ["seat-hook-gate-updated.gate.txt", "seat-hook-gate.gate.txt"]
    );
    for gate_name in gate_files {
        let session_name = gate_name.replace(".gate.txt", ".session.jsonl");
        let session_name = session_name.as_str();
        let raw = recording(gate_name);
        for line in raw.lines().filter(|l| !l.trim().is_empty()) {
            let input: Value = serde_json::from_str(line).unwrap();
            obs_hook.observe(&input);
            let tool = input["tool_name"].as_str().unwrap();
            let spec = gate::tool_spec(tool).unwrap();
            for (arg_k, arg_v) in input["tool_input"].as_object().unwrap() {
                let arg = spec
                    .argument(arg_k)
                    .unwrap_or_else(|| panic!("{gate_name}: unrecorded arg {tool}.{arg_k}"));
                assert!(
                    arg.matches(arg_v),
                    "{gate_name}: arg mismatch on {tool}.{arg_k}"
                );
            }
        }
        let recorded = recorded_decisions_from_session(gate_name, session_name);
        let generated = generate_real_decisions(&raw);
        let recorded_vals: Vec<Value> = recorded
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let generated_vals: Vec<Value> = generated
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(
            generated_vals, recorded_vals,
            "{gate_name}: gate::run output must equal the recorded decision log"
        );
        for line in recorded.lines().filter(|l| !l.trim().is_empty()) {
            dec_ev.decision(line.as_bytes(), PIN).unwrap();
            let entry: Value = serde_json::from_str(line).unwrap();
            obs_decisions.observe(&entry);
        }
    }
    obs_hook.assert_matches_shape(&schema::HOOK_INPUT, "HOOK_INPUT", Some("tool_input"));
    obs_decisions.assert_matches_shape(&schema::DECISION, "DECISION", None);
    assert_tools_table_equals_recorded_schema();
}

#[test]
fn muse_tables_equal_the_record() {
    let mut corpus = ObservedCorpus::default();
    observe_recorded_sources(&mut corpus);
    observe_ruled_task_failure(&mut corpus);
    observe_reported_todo_snapshot(&mut corpus);
    observe_reported_output_refs(&mut corpus);

    corpus
        .env
        .assert_matches_shape(&schema::ENVELOPE, "ENVELOPE", Some("payload"));
    corpus
        .durable_run
        .assert_matches_shape(&schema::DURABLE_RUN, "DURABLE_RUN", Some("event"));
    corpus
        .durable_task
        .assert_matches_shape(&schema::DURABLE_TASK, "DURABLE_TASK", Some("event"));
    corpus.durable_event.assert_matches_shape(
        &schema::DURABLE_EVENT,
        "DURABLE_EVENT",
        Some("event"),
    );
    corpus.durable_record.assert_matches_shape(
        &schema::DURABLE_RECORD,
        "DURABLE_RECORD",
        Some("record"),
    );
    corpus
        .session_task
        .assert_matches_shape(&schema::SESSION_TASK, "SESSION_TASK", Some("event"));
    corpus
        .task
        .assert_matches_shape(&schema::TASK, "TASK", Some("event"));
    corpus
        .effect
        .assert_matches_shape(&schema::EFFECT, "EFFECT", Some("record"));
    corpus
        .retained_frame
        .assert_matches_shape(&schema::RETAINED_FRAME, "RETAINED_FRAME", None);
    corpus
        .session_gap
        .assert_matches_shape(&schema::SESSION_GAP, "SESSION_GAP", None);
    corpus
        .export_doc
        .assert_matches_shape(&schema::EXPORT_DOC, "EXPORT_DOC", Some("events"));
    corpus.export_record.assert_matches_shape(
        &schema::EXPORT_RECORD,
        "EXPORT_RECORD",
        Some("envelope"),
    );
    corpus.export_retained.assert_matches_shape(
        &schema::EXPORT_RETAINED,
        "EXPORT_RETAINED",
        Some("envelope"),
    );
    corpus
        .export_gap
        .assert_matches_shape(&schema::EXPORT_GAP, "EXPORT_GAP", None);
    corpus
        .result_text
        .assert_matches_shape(&schema::RESULT_TEXT, "RESULT_TEXT", None);

    let table_kinds: BTreeSet<(String, String, String)> = schema::rows(JsonSource::Stream)
        .map(|spec| {
            (
                spec.tag.into(),
                spec.payload_kind.into(),
                spec.event_kind.into(),
            )
        })
        .collect();
    let observed_kinds: BTreeSet<(String, String, String)> = corpus.rows.keys().cloned().collect();
    assert_eq!(
        table_kinds, observed_kinds,
        "stdout row kinds must equal every recorded or ruled row kind in both directions"
    );
    for spec in schema::rows(JsonSource::Stream) {
        if let Some(reason) = spec.ignored_reason {
            assert!(!reason.is_empty(), "ignored row {} needs reason", spec.tag);
        }
        let key = (
            spec.tag.into(),
            spec.payload_kind.into(),
            spec.event_kind.into(),
        );
        let obs = &corpus.rows[&key];
        obs.assert_matches_shape(
            spec.shape,
            &format!(
                "ROW({}/{}/{})",
                spec.tag, spec.payload_kind, spec.event_kind
            ),
            None,
        );
    }

    assert_gate_and_decisions_equal_record();
    assert_pre_work_table_equals_recordings();

    // Gate Hook decoder rejects an unknown field added to a recorded hook input.
    let mut extra_hook = first_recorded_hook();
    extra_hook["unrecorded_field"] = json!("nope");
    let (reply, _) = run_single_hook(&extra_hook);
    assert_eq!(reply["hookSpecificOutput"]["permissionDecision"], "deny");

    RecordedTurn::read().audit().unwrap();
}

pub(super) fn first_recorded_hook() -> Value {
    serde_json::from_str(
        recording("seat-hook-gate-updated.gate.txt")
            .lines()
            .next()
            .unwrap(),
    )
    .unwrap()
}

pub(super) fn run_single_hook(hook: &Value) -> (Value, String) {
    let temp = tempfile::NamedTempFile::new().unwrap();
    let mut out = Vec::new();
    gate::run(
        temp.path(),
        &["ls".to_string()],
        &mut Cursor::new(hook.to_string()),
        &mut out,
    )
    .unwrap();
    let reply: Value = serde_json::from_slice(&out).unwrap();
    let log = std::fs::read_to_string(temp.path()).unwrap();
    (reply, log)
}

fn parse_env(session: Uuid, tag: &str, payload: Value) -> Value {
    serde_json::from_str(&envelope(session, tag, payload)).unwrap()
}

#[test]
fn round8_a1_opening_stream_status_with_task_kind_refuses() {
    let mut stdout_turn = RecordedTurn::read();
    line_with(
        &mut stdout_turn.stdout,
        |row| {
            row["payload_type"] == "task.lifecycle.status"
                && row["payload"]["event"]["details"]["phase"] == "opening_stream"
        },
        |row| {
            row["payload"]["event"]["task_kind"] = json!("tool.monitor");
        },
    );
    assert_evidence_error(&stdout_turn, "stdout", "task_kind", Problem::UnknownMember);

    let mut session_turn = RecordedTurn::read();
    line_with(
        &mut session_turn.session,
        |row| {
            row["payload_type"] == "runtime.session"
                && row["payload"]["event"]["kind"] == "status"
                && row["payload"]["event"]["details"]["phase"] == "opening_stream"
        },
        |row| {
            row["payload"]["event"]["task_kind"] = json!("tool.monitor");
        },
    );
    assert_evidence_error(
        &session_turn,
        "session log",
        "task_kind",
        Problem::UnknownMember,
    );

    let mut export_turn = RecordedTurn::read();
    let row = export_turn
        .events()
        .iter_mut()
        .filter_map(|ev| ev.get_mut("envelope"))
        .find(|env| {
            env["payload_type"] == "runtime.session"
                && env["payload"]["event"]["kind"] == "status"
                && env["payload"]["event"]["details"]["phase"] == "opening_stream"
        })
        .unwrap();
    row["payload"]["event"]["task_kind"] = json!("tool.monitor");
    assert_evidence_error(&export_turn, "export", "task_kind", Problem::UnknownMember);
}

#[test]
fn round8_a1_task_failed_named_only_through_task_stream_id_refuses() {
    let mut turn = RecordedTurn::read();
    let mut rewritten = false;
    turn.stdout = turn
        .stdout
        .lines()
        .map(|line| {
            let mut row: Value = serde_json::from_str(line).unwrap();
            if !rewritten
                && row["payload_type"] == "task.lifecycle.completed"
                && row["payload"]["task_id"] == LS1_TASK
            {
                rewritten = true;
                row["payload_type"] = json!("task.lifecycle.failed");
                let payload = row["payload"].as_object_mut().unwrap();
                payload.remove("task_id");
                assert_eq!(payload["task_stream"]["id"], LS1_TASK);
                payload.insert(
                    "event".into(),
                    json!({"kind": "failed", "reason": "task failed via stream id only"}),
                );
            }
            row.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(rewritten);
    assert!(
        matches!(turn.audit(), Err(Error::Row(_))),
        "missing required task_id refuses at production schema edge"
    );
    // An unknown row naming a task only through task_stream.id still hits has_task.
    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    let mut ev = Evidence::default();
    let stream_only = parse_env(
        session,
        "future.task.event",
        json!({"task_stream": {"id": LS1_TASK, "kind": "task"}}),
    );
    assert!(matches!(
        ev.record(&stream_only, JsonSource::Stream),
        Err(Error::CallEvidence {
            problem: Problem::UnknownRow,
            ..
        })
    ));
}

#[test]
fn round8_a1_hook_terminal_nonzero_exit_code_refuses() {
    let mut turn = RecordedTurn::read();
    let set_exit_one = |row: &mut Value| {
        row["payload"]["event"]["exit_code"] = json!(1);
    };
    let is_first_allowed_hook = first_allowed_hook;
    line_with(&mut turn.session, is_first_allowed_hook, set_exit_one);
    let export_row = turn
        .events()
        .iter_mut()
        .filter_map(|ev| ev.get_mut("envelope"))
        .find(|env| is_first_allowed_hook(env))
        .unwrap();
    set_exit_one(export_row);
    assert!(matches!(turn.audit(), Err(Error::HookFailed(_))));

    // A blocked hook terminal with nonzero exit_code also refuses.
    let mut blocked_turn = RecordedTurn::read();
    let is_first_blocked_hook = |row: &Value| {
        row["payload_type"] == "runtime.session"
            && row["payload"]["event"]["kind"] == "hook_run_terminal"
            && row["payload"]["event"]["status"] == "blocked"
    };
    line_with(
        &mut blocked_turn.session,
        is_first_blocked_hook,
        set_exit_one,
    );
    let export_row = blocked_turn
        .events()
        .iter_mut()
        .filter_map(|ev| ev.get_mut("envelope"))
        .find(|env| is_first_blocked_hook(env))
        .unwrap();
    set_exit_one(export_row);
    assert!(matches!(blocked_turn.audit(), Err(Error::HookFailed(_))));
}

#[test]
fn round8_a1_read_file_limit_as_string_denied_by_gate_and_audit() {
    let base = first_recorded_hook();
    let run_gate = |tool_input: Value| {
        let mut hook = base.clone();
        hook["tool_name"] = json!("read_file");
        hook["tool_input"] = tool_input;
        run_single_hook(&hook)
    };

    let (denied, log) = run_gate(json!({"path": "README.md", "limit": "10"}));
    assert_eq!(denied["hookSpecificOutput"]["permissionDecision"], "deny");
    assert!(denied["hookSpecificOutput"]["permissionDecisionReason"]
        .as_str()
        .unwrap()
        .contains("limit"));
    assert!(log.contains("\"decision\":\"deny\""));

    let (allowed_int, _) = run_gate(json!({"path": "README.md", "limit": 10}));
    assert_eq!(
        allowed_int["hookSpecificOutput"]["permissionDecision"],
        "allow"
    );

    let (allowed_null, _) = run_gate(json!({"path": "README.md", "limit": null}));
    assert_eq!(
        allowed_null["hookSpecificOutput"]["permissionDecision"],
        "allow"
    );

    // Audit also refuses a ran read_file call whose committed limit is a string.
    let mut ev = Evidence::default();
    let committed = serde_json::from_str::<Value>(&envelope(
        UPDATED_SESSION.parse().unwrap(),
        "runtime.session",
        json!({
            "kind": "run",
            "run_id": UPDATED_SESSION,
            "source_run_record_id": UPDATED_SESSION,
            "source_run_record_sequence": 1,
            "event": {
                "kind": "assistant_tool_calls_committed",
                "message_id": "m1",
                "response_id": "r1",
                "tool_calls": [{
                    "id": "t1",
                    "call_id": "call_read",
                    "name": "read_file",
                    "args": json!({"path": "README.md", "limit": "10"}).to_string()
                }]
            }
        }),
    ))
    .unwrap();
    ev.record(&committed, JsonSource::SessionLog).unwrap();
    let mut story = Story::default();
    assert!(matches!(
        verify_all(&[(JsonSource::SessionLog, &ev)], &|_| true, &|_| false, &mut story),
        Err(Error::CallEvidence {
            problem: Problem::UnknownMember,
            subject,
            ..
        }) if subject == "limit"
    ));
}

#[test]
fn round8_a2_swapped_ls1_task_identities_across_stdout_refuse() {
    let mut turn = RecordedTurn::read();
    let tmp = "__SWAP_TASK_PLACEHOLDER__";
    assert!(turn.stdout.contains(LS1_CALL) && turn.stdout.contains(LS1_SECOND_CALL));
    turn.stdout = turn
        .stdout
        .replace(LS1_TASK, tmp)
        .replace(LS1_SECOND_TASK, LS1_TASK)
        .replace(tmp, LS1_SECOND_TASK);
    assert!(matches!(
        turn.audit(),
        Err(Error::CallEvidence {
            source_name: "session log",
            problem: Problem::ConflictingIds,
            ..
        })
    ));
}

#[test]
fn round8_a3_exchanged_stream_succeeded_response_ids_refuse() {
    let mut turn = RecordedTurn::read();
    let fold = folded(&turn.stdout, PIN);
    let first = fold.stream_responses[0].clone();
    let second = fold.stream_responses[1].clone();
    let tmp = "__SWAP_RESP_PLACEHOLDER__";
    turn.stdout = turn
        .stdout
        .replace(&first, tmp)
        .replace(&second, &first)
        .replace(tmp, &second);
    assert!(matches!(turn.audit(), Err(Error::SessionLog)));
}

#[test]
fn round8_a6_consistent_nonzero_exit_answers_and_mismatch_refuses() {
    let set_exit = |code: i64, correlation: Option<&str>, turn: &mut RecordedTurn| {
        rewrite_ls1_result_in_turn(turn, correlation, |parsed| {
            parsed["exit_code"] = json!(code)
        });
    };

    // C2 / A6 real case: exit 1 everywhere with correlation `failure` and task
    // `completed` answers cleanly.
    let mut consistent = RecordedTurn::read();
    set_exit(1, Some("failure"), &mut consistent);
    let fold = folded(&consistent.stdout, PIN);
    assert!(fold.ran[LS1_CALL].text.contains("\"exit_code\":1"));
    consistent.audit().unwrap();

    // C2: exit 1 everywhere with correlation `success` refuses.
    let mut exit1_success = RecordedTurn::read();
    set_exit(1, Some("success"), &mut exit1_success);
    assert_evidence_error(
        &exit1_success,
        "stdout",
        LS1_CALL,
        Problem::ConflictingFacts,
    );

    // C2: exit 0 everywhere with correlation `failure` refuses as ConflictingFacts.
    let mut exit0_failure = RecordedTurn::read();
    line_with(
        &mut exit0_failure.stdout,
        |row| row["payload_type"] == "tool.result" && row["payload"]["call_id"] == LS1_CALL,
        |row| row["payload"]["correlation_facts"]["outcome"] = json!("failure"),
    );
    assert_evidence_error(
        &exit0_failure,
        "stdout",
        LS1_CALL,
        Problem::ConflictingFacts,
    );

    // Exit 1 in stdout vs exit 0 in session log/export refuses.
    let mut inconsistent = RecordedTurn::read();
    rewrite_ls1_result_in_ndjson(&mut inconsistent.stdout, Some("failure"), |p| {
        p["exit_code"] = json!(1);
    });
    assert!(matches!(
        inconsistent.audit(),
        Err(Error::Unaudited(cid)) if cid == LS1_CALL
    ));

    // Exit 1 in tool.result vs exit 0 in output chunk refuses.
    let mut intra_mismatch = RecordedTurn::read();
    line_with(
        &mut intra_mismatch.stdout,
        |row| row["payload_type"] == "tool.result" && row["payload"]["call_id"] == LS1_CALL,
        |row| {
            rewrite_ls1_result_in_row(row, None, &|p| p["exit_code"] = json!(1));
        },
    );
    assert!(matches!(
        intra_mismatch.audit(),
        Err(Error::Unaudited(cid)) if cid == LS1_CALL
    ));

    // Outcome::Failure agrees with exit_code 1 and refuses exit_code 0.
    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    for (code, should_pass) in [(1_i64, true), (0_i64, false)] {
        let mut ev = Evidence::default();
        let text = json!({
            "chunk_id": "ch1",
            "command": "ls -1",
            "description": "list",
            "exit_code": code,
            "original_output_bytes": 0,
            "original_output_tokens": 0,
            "output": "",
            "terminal_status": "completed",
            "truncated": false
        })
        .to_string();
        let result = envelope(
            session,
            "tool.result",
            json!({
                "call_id": LS1_CALL,
                "command_id": UPDATED_SESSION,
                "kind": "tool_result",
                "run_stream": {"id": UPDATED_SESSION, "kind": "run"},
                "correlation_facts": {"tool_name": "bash", "outcome": "failure"},
                "text": text
            }),
        );
        for raw in synth_ran_task(LS1_CALL, LS1_TASK, &text)
            .iter()
            .chain([&result])
        {
            let row: Value = serde_json::from_str(raw).unwrap();
            ev.record(&row, JsonSource::Stream).unwrap();
        }
        let mut story = Story::default();
        let res = verify_all(
            &[(JsonSource::Stream, &ev)],
            &|_| true,
            &|_| false,
            &mut story,
        );
        assert_eq!(res.is_ok(), should_pass, "exit_code={code}: {res:?}");
    }
}

#[test]
fn round8_a8_malformed_json_and_decoder_error_branches_bind() {
    let session: Uuid = UPDATED_SESSION.parse().unwrap();

    // 1. Malformed JSON in checked_json (decision log, committed args, result text).
    let mut ev = Evidence::default();
    assert!(matches!(
        ev.decision(b"{bad json", PIN),
        Err(Error::DecisionLog)
    ));
    let bad_args = serde_json::from_str::<Value>(&envelope(
        session,
        "runtime.session",
        json!({
            "kind": "run",
            "run_id": UPDATED_SESSION,
            "source_run_record_id": UPDATED_SESSION,
            "source_run_record_sequence": 1,
            "event": {
                "kind": "assistant_tool_calls_committed",
                "message_id": "m1",
                "response_id": "r1",
                "tool_calls": [{"id": "t1", "call_id": LS1_CALL, "name": "bash", "args": "{bad"}]
            }
        }),
    ))
    .unwrap();
    assert!(matches!(
        ev.record(&bad_args, JsonSource::SessionLog),
        Err(Error::SessionLog)
    ));
    let bad_text = serde_json::from_str::<Value>(&envelope(
        session,
        "tool.result",
        json!({
            "call_id": LS1_CALL,
            "command_id": UPDATED_SESSION,
            "kind": "tool_result",
            "run_stream": {"id": UPDATED_SESSION, "kind": "run"},
            "text": "{bad"
        }),
    ))
    .unwrap();
    assert!(matches!(
        ev.record(&bad_text, JsonSource::Stream),
        Err(Error::Row(_))
    ));
}

#[test]
fn round8_a8_string_list_invalid_fields_and_float_refuse() {
    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    let task_wrap = |event: Value| {
        json!({
            "command_id": UPDATED_SESSION,
            "kind": "task_lifecycle",
            "run_stream": {"id": UPDATED_SESSION, "kind": "run"},
            "task_id": LS1_TASK,
            "task_stream": {"id": LS1_TASK, "kind": "task"},
            "event": event
        })
    };
    for (tag, payload) in [
        (
            "runtime.session",
            json!({
                "kind": "run",
                "run_id": UPDATED_SESSION,
                "source_run_record_id": UPDATED_SESSION,
                "source_run_record_sequence": 1,
                "event": {
                    "display_order": 0,
                    "duration_ms": 1,
                    "effects": [123],
                    "error": null,
                    "event": "pre_tool_use",
                    "exit_code": 0,
                    "hook_key": "user:0",
                    "kind": "hook_run_terminal",
                    "run_id": "h1",
                    "status": "completed",
                    "stderr": "",
                    "stdout": ""
                }
            }),
        ),
        (
            "task.lifecycle.scheduled",
            task_wrap(
                json!({"kind": "scheduled", "task_id": LS1_TASK, "idempotency_key": "tool:"}),
            ),
        ),
        (
            "task.lifecycle.scheduled",
            task_wrap(
                json!({"kind": "scheduled", "task_id": LS1_TASK, "idempotency_key": "mystery:1"}),
            ),
        ),
        (
            "task.lifecycle.side_effect_intent",
            task_wrap(json!({
                "cancellation_handle": null,
                "idempotency_key": "model:1",
                "kind": "side_effect_intent",
                "operation": "mystery.op",
                "parent_task_id": null,
                "policy_decision": "allow",
                "task_id": LS1_TASK
            })),
        ),
        (
            "task.lifecycle.status",
            task_wrap(json!({
                "details": {"facets": [], "phase": "bogus_phase"},
                "kind": "status",
                "message": "opening",
                "task_id": LS1_TASK
            })),
        ),
        (
            "task.lifecycle.accepted",
            task_wrap(json!({"kind": "accepted", "task_id": 1.5})),
        ),
    ] {
        let row = parse_env(session, tag, payload);
        let mut bad = Evidence::default();
        assert!(
            matches!(bad.record(&row, JsonSource::Stream), Err(Error::Row(_))),
            "{row}"
        );
    }
}

#[test]
fn round8_a8_binding_graph_and_wrapper_type_branches_bind() {
    let session: Uuid = UPDATED_SESSION.parse().unwrap();

    // 1. Non-object JSON and root-level duplicate key hit RawMapVisitor branches.
    let mut ev = Evidence::default();
    assert!(matches!(ev.decision(b"[]", PIN), Err(Error::DecisionLog)));
    assert!(matches!(
        ev.decision(br#"{"a":1,"a":2}"#, PIN),
        Err(Error::DuplicateKey(key)) if key == "a"
    ));

    // 2. tool.result missing call_id (and no task_id) hits requires_call in requires_row.
    let no_id_result = serde_json::from_str::<Value>(&envelope(
        session,
        "tool.result",
        json!({
            "command_id": UPDATED_SESSION,
            "kind": "tool_result",
            "run_stream": {"id": UPDATED_SESSION, "kind": "run"},
            "text": "ok"
        }),
    ))
    .unwrap();
    assert!(matches!(
        ev.record(&no_id_result, JsonSource::Stream),
        Err(Error::CallEvidence {
            problem: Problem::MissingId,
            ..
        })
    ));

    // 3. Wrong wrapper type (sequence as string on envelope) hits check_wrapper_member type check.
    let mut bad_wrapper = serde_json::from_str::<Value>(&envelope(
        session,
        "task.lifecycle.accepted",
        json!({"kind": "task_lifecycle", "task_id": LS1_TASK, "event": {"kind": "accepted", "task_id": LS1_TASK}}),
    ))
    .unwrap();
    bad_wrapper["sequence"] = json!("not-an-int");
    assert!(matches!(
        ev.record(&bad_wrapper, JsonSource::Stream),
        Err(Error::Row(_))
    ));

    // 4. Artifact URI hidden inside an ignored metadata field hits mentions_call("uri").
    let mut hidden_uri = serde_json::from_str::<Value>(&envelope(
        session,
        "tool.result",
        json!({
            "call_id": LS1_CALL,
            "command_id": UPDATED_SESSION,
            "kind": "tool_result",
            "run_stream": {"id": UPDATED_SESSION, "kind": "run"},
            "text": "ok"
        }),
    ))
    .unwrap();
    hidden_uri["payload"]["command_id"] =
        json!({"uri": format!("tool-output://local/{LS1_TASK}/{LS1_CALL}-tool_patch.json")});
    assert!(matches!(
        ev.record(&hidden_uri, JsonSource::Stream),
        Err(Error::CallEvidence {
            subject,
            problem: Problem::UnknownMember,
            ..
        }) if subject == "command_id"
    ));

    // 5. Same idempotency_key bound to two different tasks within one source refuses.
    let mut dup_idemp = Evidence::default();
    let sched_a = scheduled_task_row(session, LS1_TASK, "model:same");
    let sched_b = scheduled_task_row(session, LS1_SECOND_TASK, "model:same");
    dup_idemp.record(&sched_a, JsonSource::Stream).unwrap();
    assert!(matches!(
        dup_idemp.record(&sched_b, JsonSource::Stream),
        Err(Error::CallEvidence {
            problem: Problem::ConflictingIds,
            ..
        })
    ));

    // 6. Non-tool idempotency_key and operation with no task_id (only task_stream without id) refuse.
    for (kind, event) in [
        (
            "task.lifecycle.scheduled",
            json!({"kind": "scheduled", "idempotency_key": "model:1"}),
        ),
        (
            "task.lifecycle.side_effect_intent",
            json!({"kind": "side_effect_intent", "operation": "model.meta.response"}),
        ),
        (
            "task.lifecycle.status",
            json!({"kind": "status", "details": {"facets": [], "phase": "opening_stream"}}),
        ),
    ] {
        let row = parse_env(
            session,
            kind,
            json!({"kind": "task_lifecycle", "task_stream": {"kind": "task"}, "event": event}),
        );
        let mut bad = Evidence::default();
        assert!(
            matches!(bad.record(&row, JsonSource::Stream), Err(Error::Row(_))),
            "{row}"
        );
    }
}

fn scheduled_task_row(session: Uuid, tid: &str, key: &str) -> Value {
    parse_env(
        session,
        "task.lifecycle.scheduled",
        json!({
            "command_id": UPDATED_SESSION,
            "kind": "task_lifecycle",
            "run_stream": {"id": UPDATED_SESSION, "kind": "run"},
            "task_id": tid,
            "task_stream": {"id": tid, "kind": "task"},
            "event": {"kind": "scheduled", "task_id": tid, "idempotency_key": key}
        }),
    )
}

#[test]
fn round8_a8_cross_source_story_binding_conflicts_bind() {
    let session: Uuid = UPDATED_SESSION.parse().unwrap();
    let sched_a = scheduled_task_row(session, LS1_TASK, "model:same");
    let sched_b = scheduled_task_row(session, LS1_SECOND_TASK, "model:same");

    // Cross-source Story binding graph conflicts:
    //    (a) one call bound to two tasks across sources (call_to_task)
    //    (b) one idempotency_key bound to two tasks across sources (idempotency_to_task)
    //    (c) a task bound to a call in source A and marked non-tool in source B (note_non_tool_task)
    let assert_pair_conflicts = |first: &Value, second: &Value| {
        let mut a = Evidence::default();
        let mut b = Evidence::default();
        a.record(first, JsonSource::Stream).unwrap();
        b.record(second, JsonSource::SessionLog).unwrap();
        let mut story = Story::default();
        verify_all(
            &[(JsonSource::Stream, &a)],
            &|_| true,
            &|_| false,
            &mut story,
        )
        .unwrap();
        assert!(matches!(
            verify_all(
                &[(JsonSource::SessionLog, &b)],
                &|_| true,
                &|_| false,
                &mut story
            ),
            Err(Error::CallEvidence {
                problem: Problem::ConflictingIds,
                ..
            })
        ));
    };
    let bind_a = scheduled_task_row(session, LS1_TASK, &format!("tool:{LS1_CALL}"));
    let bind_b_call = scheduled_task_row(session, LS1_SECOND_TASK, &format!("tool:{LS1_CALL}"));
    assert_pair_conflicts(&bind_a, &bind_b_call);
    assert_pair_conflicts(&sched_a, &sched_b);
    let mut src_a = Evidence::default();
    src_a.record(&bind_a, JsonSource::Stream).unwrap();

    let mut src_b_nontool = Evidence::default();
    let non_tool = serde_json::from_str::<Value>(&envelope(
        session,
        "task.lifecycle.proposed",
        json!({
            "command_id": UPDATED_SESSION,
            "kind": "task_lifecycle",
            "run_stream": {"id": UPDATED_SESSION, "kind": "run"},
            "task_id": LS1_TASK,
            "task_stream": {"id": LS1_TASK, "kind": "task"},
            "event": {"kind": "proposed", "task_id": LS1_TASK, "task_kind": "model.meta.response"}
        }),
    ))
    .unwrap();
    src_b_nontool
        .record(&non_tool, JsonSource::SessionLog)
        .unwrap();
    let mut story_nt = Story::default();
    verify_all(
        &[(JsonSource::Stream, &src_a)],
        &|_| true,
        &|_| false,
        &mut story_nt,
    )
    .unwrap();
    assert!(matches!(
        verify_all(
            &[(JsonSource::SessionLog, &src_b_nontool)],
            &|_| true,
            &|_| false,
            &mut story_nt
        ),
        Err(Error::CallEvidence {
            problem: Problem::ConflictingFacts,
            ..
        })
    ));

    let mut story_nt_rev = Story::default();
    verify_all(
        &[(JsonSource::SessionLog, &src_b_nontool)],
        &|_| true,
        &|_| false,
        &mut story_nt_rev,
    )
    .unwrap();
    assert!(matches!(
        verify_all(
            &[(JsonSource::Stream, &src_a)],
            &|_| true,
            &|_| false,
            &mut story_nt_rev
        ),
        Err(Error::CallEvidence {
            problem: Problem::ConflictingFacts,
            ..
        })
    ));
}

pub(super) fn first_allowed_hook(row: &Value) -> bool {
    row["payload_type"] == "runtime.session"
        && row["payload"]["event"]["kind"] == "hook_run_terminal"
        && row["payload"]["event"]["status"] == "completed"
}

pub(super) fn rewrite_ls1_result_in_row(
    row: &mut Value,
    correlation: Option<&str>,
    edit: &dyn Fn(&mut Value),
) {
    let mutate = |text: &str| {
        let mut parsed: Value = serde_json::from_str(text).unwrap();
        edit(&mut parsed);
        parsed.to_string()
    };
    let tag = row["payload_type"].as_str().unwrap_or_default();
    if tag == "tool.result" && row["payload"]["call_id"] == LS1_CALL {
        row["payload"]["text"] = json!(mutate(row["payload"]["text"].as_str().unwrap()));
        if let Some(outcome) = correlation {
            row["payload"]["correlation_facts"]["outcome"] = json!(outcome);
        }
    } else if tag == "task.lifecycle.output" && row["payload"]["task_id"] == LS1_TASK {
        let updated = mutate(row["payload"]["event"]["chunk"].as_str().unwrap());
        row["payload"]["event"]["chunk"] = json!(updated);
    } else if tag == "runtime.session" {
        let Some(ev) = row["payload"].get_mut("event") else {
            return;
        };
        if ev["kind"] == "output" && ev["task_id"] == LS1_TASK {
            ev["chunk"] = json!(mutate(ev["chunk"].as_str().unwrap()));
        } else if ev["kind"] == "tool_result_batch_committed" {
            for item in ev["results"].as_array_mut().into_iter().flatten() {
                if item["tool_call_id"] == LS1_CALL {
                    item["text"] = json!(mutate(item["text"].as_str().unwrap()));
                }
            }
        }
    }
}

pub(super) fn rewrite_ls1_result_in_ndjson(
    raw: &mut String,
    correlation: Option<&str>,
    edit: impl Fn(&mut Value),
) {
    *raw = raw
        .lines()
        .map(|line| {
            let mut row: Value = serde_json::from_str(line).unwrap();
            rewrite_ls1_result_in_row(&mut row, correlation, &edit);
            row.to_string()
        })
        .collect::<Vec<_>>()
        .join("\n");
}

pub(super) fn rewrite_ls1_result_in_turn(
    turn: &mut RecordedTurn,
    correlation: Option<&str>,
    edit: impl Fn(&mut Value),
) {
    turn.edit_rows(|row| rewrite_ls1_result_in_row(row, correlation, &edit));
}
