//! Tool calls the live 1.4.28 reviews were reported to make: `write_todos`,
//! and two `read_file` tasks that end before either result row arrives. The
//! report kept no recording, so these turns put the reported calls in the
//! place of the recorded `write_file` call, in every source.

use serde_json::{json, Value};

use super::super::calls::Problem;
use super::super::Error;
use super::round6::{assert_evidence_error, line_with, RecordedTurn, WRITE};
use super::round8::{first_recorded_hook, run_single_hook};
use super::{folded, PIN, UPDATED_SESSION};

pub(super) const TODO_ROW: &str = "todo.snapshot.updated";
const RECEIPT: &str = r#"{"items":2,"ok":true,"revision":1}"#;

const WRITE_TASK: &str = "01a26cb1-90ed-7403-92bc-682e35be4619";
/// The end of the recorded `write_file` hook's run ID.
const WRITE_HOOK: &str = ":def-2cc0ef7bfce5d019:6";

pub(super) struct LiveCall {
    id: &'static str,
    task: &'static str,
    tool: &'static str,
    args: Value,
    text: String,
    /// Whether Muse ran the engine's hook for the call.
    hooked: bool,
}

fn read_call(id: &'static str, task: &'static str, path: &str, line: &str) -> LiveCall {
    LiveCall {
        id,
        task,
        tool: "read_file",
        args: json!({"path": path}),
        text: format!("Read text file `{path}`.\n1|{line}"),
        hooked: true,
    }
}

pub(super) fn two_reads() -> [LiveCall; 2] {
    [
        read_call("call_read_a", "task-read-a", "a.rs", "first"),
        read_call("call_read_b", "task-read-b", "b.rs", "second"),
    ]
}

impl LiveCall {
    /// One recorded row of the `write_file` call, as this call's row.
    fn row(&self, recorded: &Value) -> Value {
        let raw = recorded
            .to_string()
            .replace(WRITE_HOOK, &format!("{WRITE_HOOK}-{}", self.id))
            .replace(WRITE, self.id)
            .replace(WRITE_TASK, self.task)
            .replace("write_file", self.tool);
        let mut row = parsed(&raw);
        let payload = row["payload"].as_object_mut().unwrap();
        payload.remove("edit_facts");
        for (pointer, value) in [
            ("/payload/text", json!(self.text)),
            ("/payload/event/chunk", json!(self.text)),
            // What `seat-hook-gate-updated` records for a call without a file.
            (
                "/payload/record/parallel_profile",
                json!({"kind": "ineligible"}),
            ),
            ("/payload/record/outcome/output_ref_count", json!(0)),
        ] {
            if let Some(member) = row.pointer_mut(pointer) {
                *member = value;
            }
        }
        row
    }

    fn committed(&self) -> Value {
        json!({"args": self.args.to_string(), "call_id": self.id, "id": "fc_live", "name": self.tool})
    }

    fn result(&self, index: usize) -> Value {
        json!({
            "estimated_prompt_tokens": 1, "text": self.text,
            "tool_call_id": self.id, "tool_call_index": index,
        })
    }

    fn decision(&self) -> String {
        json!({
            "session": UPDATED_SESSION, "call": self.id, "tool": self.tool,
            "command": null, "path": self.args.get("path"), "decision": "allow",
        })
        .to_string()
    }
}

/// Put `calls` in the place of the recorded `write_file` call: every task
/// starts, then each ends in turn, and only then do the results arrive.
fn replace_write(rows: Vec<Value>, calls: &[LiveCall]) -> Vec<Value> {
    let (mut before, mut after) = (Vec::new(), Vec::new());
    let (mut starts, mut ends, mut results) = (Vec::new(), Vec::new(), Vec::new());
    for mut row in rows {
        let raw = row.to_string();
        let kind = row["payload"]["event"]["kind"]
            .as_str()
            .unwrap_or("")
            .to_owned();
        let own = [WRITE, WRITE_TASK, WRITE_HOOK]
            .iter()
            .any(|id| raw.contains(id));
        match (own, kind.as_str(), row["payload_type"].as_str()) {
            (false, ..) if starts.is_empty() => before.push(row),
            (false, ..) => after.push(row),
            (_, "tool_output_ref", _) => {}
            (_, "assistant_tool_calls_committed", _) => {
                row["payload"]["event"]["tool_calls"] =
                    calls.iter().map(LiveCall::committed).collect();
                before.push(row);
            }
            (_, "tool_result_batch_committed", _) => {
                row["payload"]["event"]["results"] = calls
                    .iter()
                    .enumerate()
                    .map(|(at, call)| call.result(at))
                    .collect();
                results.push(row);
            }
            (_, _, Some("tool.result")) => results.extend(calls.iter().map(|call| call.row(&row))),
            (_, "output" | "completed", _) | (_, _, Some("tool_batch.effect.terminal")) => {
                ends.push(row);
            }
            _ => starts.push(row),
        }
    }
    let of = |call: &LiveCall, rows: &[Value]| -> Vec<Value> {
        rows.iter()
            .filter(|row| call.hooked || !row.to_string().contains(WRITE_HOOK))
            .map(|row| call.row(row))
            .collect()
    };
    before.extend(calls.iter().flat_map(|call| of(call, &starts)));
    before.extend(calls.iter().flat_map(|call| of(call, &ends)));
    before.extend(results);
    before.extend(after);
    before
}

pub(super) fn live_turn(calls: &[LiveCall]) -> RecordedTurn {
    let mut turn = RecordedTurn::read();
    for raw in [&mut turn.stdout, &mut turn.session] {
        *raw = lines(&replace_write(raw.lines().map(parsed).collect(), calls));
    }
    let own = |event: &Value| event.to_string().contains(WRITE);
    let events = turn.events();
    let first = events.iter().position(own).unwrap();
    let last = events.iter().rposition(own).unwrap();
    let wrapper = events[first].clone();
    let rows = events[first..=last]
        .iter()
        .map(|event| event["envelope"].clone())
        .collect();
    let live = replace_write(rows, calls).into_iter().map(|row| {
        let mut event = wrapper.clone();
        event["envelope"] = row;
        event
    });
    events.splice(first..=last, live);
    let decisions = turn.decisions.lines().filter(|line| !line.contains(WRITE));
    turn.decisions = decisions
        .map(str::to_owned)
        .chain(
            calls
                .iter()
                .filter(|call| call.hooked)
                .map(LiveCall::decision),
        )
        .map(|line| format!("{line}\n"))
        .collect();
    turn
}

/// The reported `write_todos` call. Muse ran it although the gate then denied
/// every tool outside its table, so no hook had judged it.
fn todo_call() -> LiveCall {
    LiveCall {
        id: "call_todo",
        task: "task-todo",
        tool: "write_todos",
        args: json!({"todos": [
            {"status": "in_progress", "text": "Read the diff"},
            {"status": "pending", "text": "Write the verdict"},
        ]}),
        text: RECEIPT.into(),
        hooked: false,
    }
}

/// A turn that makes `call`, with the reported snapshot row before its output.
fn todo_turn(call: LiveCall) -> RecordedTurn {
    let mut turn = live_turn(&[call]);
    let mut rows: Vec<Value> = turn.stdout.lines().map(parsed).collect();
    let output = rows
        .iter()
        .position(|row| is_output(row, "task-todo"))
        .unwrap();
    let mut snapshot = rows[output].clone();
    snapshot["payload_type"] = json!(TODO_ROW);
    snapshot["payload"] = json!({
        "command_id": UPDATED_SESSION,
        "facts": {
            "items": todo_call().args["todos"],
            "revision": 1,
            "source_tool": "write_todos",
        },
        "kind": "todo_snapshot_updated",
        "run_stream": {"id": UPDATED_SESSION, "kind": "run"},
    });
    rows.insert(output, snapshot);
    turn.stdout = lines(&rows);
    turn
}

pub(super) fn reported_todo_rows() -> Vec<Value> {
    todo_turn(todo_call()).stdout.lines().map(parsed).collect()
}

fn parsed(line: &str) -> Value {
    serde_json::from_str(line).unwrap()
}

fn lines(rows: &[Value]) -> String {
    rows.iter().map(|row| format!("{row}\n")).collect()
}

fn is_output(row: &Value, task: &str) -> bool {
    let event = &row["payload"]["event"];
    event["kind"] == "output" && event["task_id"] == task
}

fn is_result(row: &Value, call: &str) -> bool {
    row["payload_type"] == "tool.result" && row["payload"]["call_id"] == call
}

/// Edit the snapshot row of the todo turn and read the stream again.
fn edited_snapshot(edit: impl FnOnce(&mut Value)) -> Error {
    let mut turn = todo_turn(todo_call());
    line_with(
        &mut turn.stdout,
        |row| row["payload_type"] == TODO_ROW,
        |row| {
            edit(&mut row["payload"]);
        },
    );
    turn.audit().unwrap_err()
}

#[test]
fn a_live_todo_call_is_audited_and_the_turn_answers() {
    let turn = todo_turn(todo_call());
    turn.audit().unwrap();
    let fold = folded(&turn.stdout, PIN);
    assert_eq!(fold.ran["call_todo"].text, RECEIPT);
    assert_eq!(fold.ran["call_todo"].command, None);
    let recorded = folded(&RecordedTurn::read().stdout, PIN);
    assert_eq!(
        fold.answer(0, b"").unwrap(),
        recorded.answer(0, b"").unwrap()
    );

    // The gate admits the call where Muse does ask its hook.
    let hooked = LiveCall {
        hooked: true,
        ..todo_call()
    };
    todo_turn(hooked).audit().unwrap();
}

#[test]
fn a_todo_call_that_met_a_hook_or_a_decision_needs_both() {
    let hooked = || {
        todo_turn(LiveCall {
            hooked: true,
            ..todo_call()
        })
    };
    let mut undecided = hooked();
    undecided.decisions = todo_turn(todo_call()).decisions;
    assert!(
        matches!(undecided.audit(), Err(Error::Unaudited(id)) if id == "write_todos (call_todo)")
    );

    let mut unhooked = todo_turn(todo_call());
    unhooked.decisions = hooked().decisions;
    assert!(
        matches!(unhooked.audit(), Err(Error::HookFailed(id)) if id == "write_todos (call_todo)")
    );

    // No other tool may run without its hook.
    let [read, _] = two_reads();
    let unhooked = live_turn(&[LiveCall {
        hooked: false,
        ..read
    }]);
    assert!(
        matches!(unhooked.audit(), Err(Error::HookFailed(id)) if id == "read_file (call_read_a)")
    );
}

#[test]
fn a_todo_receipt_must_be_the_answer_to_its_own_call() {
    let answering = |text: &str| {
        todo_turn(LiveCall {
            text: text.into(),
            ..todo_call()
        })
    };
    // Three items were recorded for the two that were sent.
    assert_evidence_error(
        &answering(r#"{"items":3,"ok":true,"revision":1}"#),
        "stdout",
        "call_todo",
        Problem::ConflictingFacts,
    );
    for text in [
        r#"{"items":2,"ok":false,"revision":1}"#,
        r#"{"items":2,"ok":true}"#,
        r#"{"items":2,"ok":true,"revision":1,"dropped":1}"#,
        r#"[2,true,1]"#,
    ] {
        assert!(
            matches!(answering(text).audit(), Err(Error::Row(_))),
            "{text}"
        );
    }

    let mut revised = todo_turn(todo_call());
    line_with(
        &mut revised.stdout,
        |row| is_output(row, "task-todo"),
        |row| {
            row["payload"]["event"]["chunk"] = json!(RECEIPT.replace(":1}", ":2}"));
        },
    );
    assert_evidence_error(&revised, "stdout", "call_todo", Problem::ConflictingFacts);

    // No other tool answers with a receipt, and no other tool is admitted by one.
    let [read, _] = two_reads();
    let receipt = live_turn(&[LiveCall {
        text: RECEIPT.into(),
        ..read
    }]);
    assert_evidence_error(&receipt, "stdout", "call_read_a", Problem::ConflictingFacts);
    let unrecorded = todo_turn(LiveCall {
        tool: "work_update",
        hooked: true,
        ..todo_call()
    });
    assert!(matches!(unrecorded.audit(), Err(Error::UnauditedTool(tool)) if tool == "work_update"));
}

#[test]
fn a_todo_call_carries_only_the_recorded_argument() {
    let sending = |args: Value| {
        todo_turn(LiveCall {
            args,
            ..todo_call()
        })
    };
    let mut noted = todo_call().args;
    noted["note"] = json!("extra");
    assert_evidence_error(
        &sending(noted),
        "session log",
        "note",
        Problem::UnknownMember,
    );
    for todos in [
        json!([
            ["Read the diff", "pending"],
            ["Write the verdict", "pending"]
        ]),
        json!([{"status": "done", "text": "a"}, {"status": "pending", "text": "b"}]),
        json!([{"status": "pending"}, {"status": "pending", "text": "b"}]),
        json!("two"),
    ] {
        // The hook denies what the audit refuses.
        let mut hook = first_recorded_hook();
        hook["tool_name"] = json!("write_todos");
        hook["tool_input"] = json!({"todos": todos});
        let (reply, _) = run_single_hook(&hook);
        assert_eq!(reply["hookSpecificOutput"]["permissionDecision"], "deny");
        assert_evidence_error(
            &sending(json!({"todos": todos})),
            "stdout",
            "call_todo",
            Problem::ConflictingFacts,
        );
    }
    let mut hook = first_recorded_hook();
    hook["tool_name"] = json!("write_todos");
    hook["tool_input"] = todo_call().args;
    let (reply, _) = run_single_hook(&hook);
    let reply = &reply["hookSpecificOutput"];
    assert_eq!(reply["permissionDecision"], "allow");
    assert_eq!(
        reply["permissionDecisionReason"],
        "brokkr gate: admitted plan tool"
    );
    assert_eq!(reply["updatedInput"], todo_call().args);
}

#[test]
fn a_todo_snapshot_is_read_only_in_its_reported_shape() {
    let refused = [
        edited_snapshot(|payload| payload["facts"]["source_tool"] = json!("bash")),
        edited_snapshot(|payload| payload["facts"]["items"][0]["status"] = json!("done")),
        edited_snapshot(|payload| payload["facts"]["items"][0]["owner"] = json!("me")),
        edited_snapshot(|payload| payload["facts"]["revision"] = json!("1")),
        edited_snapshot(|payload| {
            payload["facts"].as_object_mut().unwrap().remove("revision");
        }),
    ];
    for error in refused {
        assert!(matches!(error, Error::Row(_)), "{error:?}");
    }
    let unknown_member = |error, member: &str| {
        matches!(error, Error::CallEvidence { source_name: "stdout", subject, problem: Problem::UnknownMember }
            if subject == member)
    };
    assert!(unknown_member(
        edited_snapshot(|payload| payload["note"] = json!("x")),
        "note"
    ));
    let unknown_row = |error| {
        matches!(error, Error::CallEvidence { source_name: "stdout", subject, problem: Problem::UnknownRow }
            if subject == TODO_ROW)
    };
    assert!(unknown_row(edited_snapshot(
        |payload| payload["kind"] = json!("todo_cleared")
    )));
    assert!(unknown_row(edited_snapshot(
        |payload| payload["call_id"] = json!("call_todo")
    )));
}

/// Nobody has seen the durable form of the snapshot. Until one is captured it
/// is an unknown row there: passed over, unless it names a call or a task.
#[test]
fn an_unrecorded_durable_todo_snapshot_may_name_no_call() {
    let with_durable = |payload: Value| {
        let mut turn = todo_turn(todo_call());
        let mut rows = turn.session.lines().map(parsed);
        let mut row = rows
            .find(|row| row["payload_type"] == "session.end")
            .unwrap();
        row["payload_type"] = json!(TODO_ROW);
        row["payload"] = payload;
        turn.session.insert_str(0, &format!("{row}\n"));
        turn
    };
    with_durable(json!({"kind": "todo_snapshot", "record": {"revision": 1}}))
        .audit()
        .unwrap();
    assert_evidence_error(
        &with_durable(json!({"kind": "todo_snapshot", "record": {"call_id": "call_todo"}})),
        "session log",
        TODO_ROW,
        Problem::UnknownRow,
    );
}

#[test]
fn live_reads_that_end_before_either_result_are_audited() {
    let turn = live_turn(&two_reads());
    let order: Vec<String> = turn
        .stdout
        .lines()
        .map(parsed)
        .filter_map(|row| {
            let tag = row["payload_type"].as_str()?.rsplit('.').next()?.to_owned();
            let id = row["payload"]["call_id"]
                .as_str()
                .or(row["payload"]["task_id"].as_str())?;
            (id.contains("read") && ["output", "completed", "result"].contains(&tag.as_str()))
                .then(|| format!("{tag} {id}"))
        })
        .collect();
    assert_eq!(
        order,
        [
            "output task-read-a",
            "completed task-read-a",
            "output task-read-b",
            "completed task-read-b",
            "result call_read_a",
            "result call_read_b",
        ]
    );
    turn.audit().unwrap();
    let fold = folded(&turn.stdout, PIN);
    for call in two_reads() {
        assert_eq!(fold.ran[call.id].text, call.text);
    }

    // The results need not arrive in the order the tasks ended in.
    let mut rows: Vec<Value> = turn.stdout.lines().map(parsed).collect();
    let first = rows
        .iter()
        .position(|row| is_result(row, "call_read_a"))
        .unwrap();
    rows.swap(first, first + 1);
    let swapped = RecordedTurn {
        stdout: lines(&rows),
        ..turn
    };
    swapped.audit().unwrap();
}

#[test]
fn every_result_must_match_the_output_of_its_own_task() {
    let other = json!("Read text file `a.rs`.\n1|other");
    let mut stream = live_turn(&two_reads());
    line_with(
        &mut stream.stdout,
        |row| is_output(row, "task-read-a"),
        |row| {
            row["payload"]["event"]["chunk"] = other.clone();
        },
    );
    assert_evidence_error(&stream, "stdout", "call_read_a", Problem::ConflictingFacts);

    let mut session = live_turn(&two_reads());
    line_with(
        &mut session.session,
        |row| is_output(row, "task-read-a"),
        |row| {
            row["payload"]["event"]["chunk"] = other.clone();
        },
    );
    assert_evidence_error(
        &session,
        "session log",
        "call_read_a",
        Problem::ConflictingFacts,
    );

    // Each task reports what the other one read.
    let mut crossed = live_turn(&two_reads());
    let [first, second] = two_reads();
    for (task, text) in [(first.task, &second.text), (second.task, &first.text)] {
        line_with(
            &mut crossed.stdout,
            |row| is_output(row, task),
            |row| {
                row["payload"]["event"]["chunk"] = json!(text);
            },
        );
    }
    assert_evidence_error(&crossed, "stdout", "call_read_a", Problem::ConflictingFacts);
}

#[test]
fn a_result_without_its_task_output_refuses() {
    let without = |dropped: &dyn Fn(&Value) -> bool| {
        let mut turn = live_turn(&two_reads());
        let rows: Vec<Value> = turn.stdout.lines().map(parsed).collect();
        let kept: Vec<Value> = rows.into_iter().filter(|row| !dropped(row)).collect();
        turn.stdout = lines(&kept);
        turn
    };
    let no_output = without(&|row| is_output(row, "task-read-b"));
    let no_task = without(&|row| row["payload"]["task_id"] == "task-read-b");
    for turn in [no_output, no_task] {
        assert_evidence_error(&turn, "stdout", "call_read_b", Problem::UnmatchedResult);
    }
    // The other way round: an output whose result never came.
    let no_result = without(&|row| is_result(row, "call_read_b"));
    assert!(
        matches!(no_result.audit(), Err(Error::Unaudited(id)) if id == "read_file (call_read_b)")
    );
}

#[test]
fn an_unadmitted_tool_beside_an_admitted_one_refuses() {
    let [read, search] = two_reads();
    let search = LiveCall {
        tool: "search",
        ..search
    };
    let refused = live_turn(&[read, search]).audit().unwrap_err();
    assert!(matches!(refused, Error::UnauditedTool(tool) if tool == "search"));
}
