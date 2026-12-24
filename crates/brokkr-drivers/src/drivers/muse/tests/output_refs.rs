//! Stored outputs (`tool_output_ref`), and what a stdout row the driver cannot
//! read says of itself. The live 1.4.28 report of 2026-12-24 gave the
//! `output_ref` of a large `bash` output and kept no recording, so these turns
//! add it to a recorded or rebuilt call in every source.

use serde_json::{json, Value};

use super::super::calls::Problem;
use super::super::fold::Fold;
use super::super::Error;
use super::live_tools::{live_turn, two_reads};
use super::round6::{assert_evidence_error, line_with, RecordedTurn, WRITE};
use super::{envelope, PIN, UPDATED_SESSION};

const LS1: Ids = Ids {
    call: "call_01a26cb139a3746bb6a143b167ebcf85",
    task: "01a26cb1-3e0b-79e3-8f50-a143f9ae3a2a",
};
const READ_A: Ids = Ids {
    call: "call_read_a",
    task: "task-read-a",
};
const UNREAD: &str = "muse wrote an unreadable stream row: ";
const AT_REF: &str = "task.lifecycle.tool_output_ref: payload.event.output_ref.";

#[derive(Clone, Copy)]
struct Ids {
    call: &'static str,
    task: &'static str,
}

/// The reported `output_ref`: no `patch_summary`, and `kind` in its names.
fn output_ref(kind: &str, Ids { call, task }: Ids) -> Value {
    let file = format!("{task}/{call}-{kind}.txt");
    json!({
        "byte_len": 254_618,
        "digest": null,
        "id": format!("{kind}-{task}-{call}"),
        "kind": kind,
        "media_type": "application/octet-stream",
        "path": format!("/seat/sessions/{UPDATED_SESSION}/tool-outputs/{file}"),
        "uri": format!("tool-output://local/{file}"),
    })
}

/// The row that stores `output`, in the envelope of its task's `completed` row.
fn stored_row(row: &Value, task: &str, output: &Value) -> Option<Value> {
    let event = &row["payload"]["event"];
    if event["kind"] != "completed" || event["task_id"] != task {
        return None;
    }
    let mut stored = row.clone();
    if row["payload_type"] == "task.lifecycle.completed" {
        stored["payload_type"] = json!("task.lifecycle.tool_output_ref");
    }
    stored["payload"]["event"] = json!({
        "availability": "available",
        "kind": "tool_output_ref",
        "output_ref": output,
        "task_id": task,
    });
    Some(stored)
}

/// Store `output` before its task completes, in every source.
fn store(turn: &mut RecordedTurn, task: &str, output: &Value) {
    for raw in [&mut turn.stdout, &mut turn.session] {
        *raw = raw
            .lines()
            .flat_map(|line| {
                let row = serde_json::from_str(line).unwrap();
                let stored = stored_row(&row, task, output);
                [stored.map(|stored| stored.to_string()), Some(line.into())]
            })
            .flatten()
            .map(|line| format!("{line}\n"))
            .collect();
    }
    let events = turn.events();
    let (at, stored) = events
        .iter()
        .enumerate()
        .find_map(|(at, event)| Some((at, stored_row(event.get("envelope")?, task, output)?)))
        .unwrap();
    let mut event = events[at].clone();
    event["envelope"] = stored;
    events.insert(at, event);
}

fn bash_turn(output: &Value) -> RecordedTurn {
    let mut turn = RecordedTurn::read();
    store(&mut turn, LS1.task, output);
    turn
}

fn is_stored(row: &Value) -> bool {
    row["payload"]["event"]["kind"] == "tool_output_ref"
}

/// The rows that store the reported `bash` output, on stdout and in the session
/// log.
pub(super) fn reported_output_rows() -> [String; 2] {
    let turn = bash_turn(&output_ref("bash", LS1));
    [turn.stdout, turn.session].map(|raw| {
        raw.lines()
            .find(|line| is_stored(&serde_json::from_str(line).unwrap()))
            .unwrap()
            .to_owned()
    })
}

/// What the recorded turn is refused with once `edit` is made to the first
/// stdout row `find` picks.
fn edited_row(find: impl Fn(&Value) -> bool, edit: impl FnOnce(&mut Value)) -> String {
    let mut turn = RecordedTurn::read();
    line_with(&mut turn.stdout, find, edit);
    let refused = turn.audit().unwrap_err();
    assert!(matches!(refused, Error::Row(_)), "{refused:?}");
    refused.to_string()
}

fn refusal(row: &str) -> String {
    let refused = Fold::default().read(row.as_bytes(), PIN).unwrap_err();
    assert!(matches!(refused, Error::Row(_)), "{refused:?}");
    refused.to_string()
}

#[test]
fn a_large_output_stored_without_a_patch_summary_is_audited() {
    bash_turn(&output_ref("bash", LS1)).audit().unwrap();
    let mut read = live_turn(&two_reads());
    store(&mut read, READ_A.task, &output_ref("read_file", READ_A));
    read.audit().unwrap();
}

#[test]
fn a_stored_output_must_name_its_own_call_and_file() {
    let with = |key: &str, value: String| {
        let mut output = output_ref("bash", LS1);
        output[key] = json!(value);
        bash_turn(&output)
    };
    let other_id = with("id", format!("bash-{}-{WRITE}", LS1.task));
    assert_evidence_error(&other_id, "stdout", LS1.call, Problem::ConflictingIds);
    let other_file = with("path", "other.txt".into());
    assert_evidence_error(&other_file, "stdout", "other.txt", Problem::ArtifactPath);

    // An artifact that names another call throughout is not this task's.
    let foreign = Ids { call: WRITE, ..LS1 };
    let foreign = bash_turn(&output_ref("bash", foreign));
    assert_evidence_error(&foreign, "stdout", LS1.task, Problem::ConflictingIds);
}

#[test]
fn a_stored_output_is_read_only_in_its_measured_shape() {
    let refused = [
        ("byte_len", json!("254618"), "byte_len: wrong JSON type"),
        ("digest", json!("sha256:aa"), "digest: wrong JSON type"),
        ("kind", json!(7), "kind: wrong JSON type"),
        ("media_type", json!(null), "media_type: wrong JSON type"),
        ("path", json!(["x"]), "path: wrong JSON type"),
        ("uri", json!("file:///x"), "uri: not a measured value"),
        ("id", json!("bash-secret"), "id: not a measured value"),
        // The ID opens with the artifact's own kind.
        ("kind", json!("read_file"), "id: not a measured value"),
        ("kind", json!("bas"), "id: not a measured value"),
        (
            "patch_summary",
            json!(null),
            "patch_summary: wrong JSON type",
        ),
        (
            "patch_summary",
            json!({"added": "1", "files": 1, "removed": 0}),
            "patch_summary.added: wrong JSON type",
        ),
        (
            "patch_summary",
            json!({"added": 1, "files": 1}),
            "patch_summary.removed: missing",
        ),
    ];
    for (key, value, fault) in refused {
        let mut output = output_ref("bash", LS1);
        output[key] = value;
        let error = bash_turn(&output).audit().unwrap_err();
        assert_eq!(error.to_string(), format!("{UNREAD}{AT_REF}{fault}"));
    }

    // An artifact of no kind names nothing.
    let error = bash_turn(&output_ref("", LS1)).audit().unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("{UNREAD}{AT_REF}id: not a measured value")
    );

    let mut unknown = output_ref("bash", LS1);
    unknown["preview"] = json!("text");
    assert_evidence_error(
        &bash_turn(&unknown),
        "stdout",
        "preview",
        Problem::UnknownMember,
    );

    // Every recorded patch counts its lines, so one that does not is refused.
    for (key, patch) in [
        ("byte_len", output_ref("bash", LS1)),
        ("patch_summary", output_ref("tool_patch", LS1)),
    ] {
        let mut output = patch;
        output.as_object_mut().unwrap().remove(key);
        let error = bash_turn(&output).audit().unwrap_err();
        assert_eq!(error.to_string(), format!("{UNREAD}{AT_REF}{key}: missing"));
    }
}

#[test]
fn a_stored_output_is_held_to_its_shape_in_the_durable_sources() {
    let good = || bash_turn(&output_ref("bash", LS1));
    let mut output = output_ref("bash", LS1);
    output["byte_len"] = json!("254618");
    let bad = bash_turn(&output);

    let mut session = good();
    session.session.clone_from(&bad.session);
    assert!(matches!(session.audit(), Err(Error::SessionLog)));
    let mut export = good();
    export.export = bad.export;
    assert!(matches!(export.audit(), Err(Error::Export)));
}

#[test]
fn an_unreadable_row_names_its_type_and_member_and_no_value() {
    let is = |tag: &'static str| move |row: &Value| row["payload_type"] == tag;
    let said = [
        (
            edited_row(is("run.usage"), |row| {
                row["payload"].as_object_mut().unwrap().remove("models");
            }),
            "run.usage: payload.models: missing",
        ),
        (
            // The schema admits any integer; the typed row does not.
            edited_row(is("run.usage"), |row| {
                row["payload"]["models"][0]["input_tokens"] = json!(-7);
            }),
            "run.usage: does not decode",
        ),
        (
            edited_row(is("task.lifecycle.accepted"), |row| {
                row["payload"]["run_stream"]["kind"] = json!(["secret"]);
            }),
            "task.lifecycle.accepted: payload.run_stream.kind: wrong JSON type",
        ),
        (
            edited_row(
                |row| row["payload_type"] == "tool.result" && row["payload"]["call_id"] == WRITE,
                |row| row["payload"]["text"] = json!("secret"),
            ),
            "tool.result: payload.text: not one JSON object",
        ),
        (
            edited_row(is("tool.result"), |row| {
                row["payload"]["call_id"] = json!("");
            }),
            "tool.result: payload.call_id: not a measured value",
        ),
        (
            refusal(r#"{"payload_type":["secret"]}"#),
            "unlisted payload_type: payload_type: wrong JSON type",
        ),
        (
            refusal(r#"{"secret":1}"#),
            "unlisted payload_type: payload_type: missing",
        ),
        (
            refusal(&envelope(
                UPDATED_SESSION.parse().unwrap(),
                "secret.row",
                json!("secret"),
            )),
            "unlisted payload_type: payload: wrong JSON type",
        ),
        (refusal("secret"), "not one JSON object"),
    ];
    for (words, fault) in said {
        assert_eq!(words, format!("{UNREAD}{fault}"));
    }
}

#[test]
fn a_repeated_or_missing_row_fact_names_itself() {
    let recorded = RecordedTurn::read().stdout;
    let twice = |tag: &str| {
        let wanted = format!("\"payload_type\":\"{tag}\"");
        let line = recorded
            .lines()
            .find(|line| line.contains(&wanted))
            .unwrap();
        let mut turn = RecordedTurn::read();
        turn.stdout.push_str(line);
        turn.audit().unwrap_err().to_string()
    };
    assert_eq!(
        twice("task.lifecycle.output"),
        format!("{UNREAD}task.lifecycle.output: payload.event.chunk: given more than once")
    );
    let response = "task.lifecycle.status: payload.event.details.facets.detail.response_id";
    let is_done = |row: &Value| row["payload"]["event"]["details"]["phase"] == "stream_succeeded";
    let no_facet = edited_row(is_done, |row| {
        row["payload"]["event"]["details"]["facets"] = json!([]);
    });
    assert_eq!(no_facet, format!("{UNREAD}{response}: missing"));
    let no_id = edited_row(is_done, |row| {
        row["payload"]["event"]["details"]["facets"] = json!([{"kind": "producer"}]);
    });
    assert_eq!(no_id, no_facet);
    let done = recorded
        .lines()
        .find(|line| is_done(&serde_json::from_str(line).unwrap()))
        .unwrap();
    let mut again = RecordedTurn::read();
    again.stdout.push_str(done);
    assert_eq!(
        again.audit().unwrap_err().to_string(),
        format!("{UNREAD}{response}: given more than once")
    );
}
