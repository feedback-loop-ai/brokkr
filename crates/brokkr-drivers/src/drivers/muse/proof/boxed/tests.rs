//! Perturb the actual cold projection and its corresponding durable rows.
//! Sequence numbers below are Muse's own session log positions.
use super::*;
use crate::drivers::muse::tests::{recording, PIN};
use msp::tests::projection;
use serde_json::json;

#[test]
fn msp_items_must_close_exactly_the_submitted_calls_and_child() {
    let invalid: [fn(&mut Vec<Value>); 6] = [
        |f| f[20]["params"]["item"]["status"] = json!("inProgress"),
        |f| f[16]["params"]["calls"][0]["callId"] = json!(""),
        |f| f.insert(21, f[20].clone()),
        |f| f.swap(19, 20),
        |f| f[19]["params"]["item"]["status"] = json!("completed"),
        |f| {
            f.remove(20);
        },
    ];
    for change in invalid {
        assert!(matches!(projection(change), Err(Error::Msp)));
    }
    let hidden: [fn(&mut Vec<Value>); 8] = [
        |f| f.retain(|m| m["method"] != "session/tokenUsage"),
        |f| f.insert(29, f[28].clone()),
        |f| f[29]["method"] = json!("item/updated"),
        |f| f[27]["params"]["blockingAgents"] = json!(["other"]),
        |f| f.retain(|m| m["method"] != "turn/modelAttemptStarted"),
        |f| {
            f.drain(28..30);
        },
        |f| f[28]["params"]["item"]["status"] = json!("completed"),
        |f| f[29]["params"]["item"]["taskId"] = json!("another"),
    ];
    for change in hidden {
        assert!(matches!(projection(change), Err(Error::Hidden)));
    }
    assert!(matches!(
        projection(|f| f[11]["params"]["sessionId"] = json!("another")),
        Err(Error::Session)
    ));
    assert!(matches!(
        projection(|f| f[25]["params"]["item"]["messagePhase"] = json!("commentary")),
        Err(Error::EmptyAnswer)
    ));
    assert!(matches!(projection(|f|{
        let item=&mut f[17]["params"]["item"];
        item["status"]=json!("completed");
    }),Err(Error::UnauditedTool(name)) if name=="muse.bash"));
}

fn rows() -> Vec<Value> {
    recording("cap-l3-msp-admitted-untrusted-hostile.session.jsonl")
        .lines()
        .take(92)
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}

fn replay(turn: &Turn, change: impl FnOnce(&mut Vec<Value>)) -> Result<Totals, Error> {
    let mut durable = rows();
    change(&mut durable);
    let mut ledger = Ledger::default();
    let mut log = SessionLog::default();
    for row in &mut durable[1..] {
        observe(row, &mut log, &mut ledger, turn, PIN, None)?;
    }
    ledger.finish(turn)
}

fn row(rows: &mut [Value], seq: u64) -> &mut Value {
    rows.iter_mut().find(|r| r["sequence"] == seq).unwrap()
}

fn changed(turn: &Turn, seq: u64, path: &str, value: Value) -> Result<Totals, Error> {
    replay(turn, |rows| {
        *row(rows, seq).pointer_mut(path).unwrap() = value
    })
}

#[test]
fn msp_durable_tasks_and_calls_are_bound_to_the_stream() {
    let turn = projection(|_| {}).unwrap();
    let rejected = turn.tools.values().find(|tool| tool.unknown()).unwrap();
    for (seq, path, value) in [
        (3, "/stream/kind", json!("task")),
        (5, "/payload_type", json!("runtime.session.task")),
        (24, "/payload/record/command_id", json!("another")),
        (24, "/payload/record/provider_id", json!("other")),
        (41, "/payload/event/task_id", json!("other")),
        (47, "/payload/run_id", json!("other")),
        (45, "/payload/event/task_id", json!("other")),
        (51, "/payload/event/tool_calls/1/args", json!("{}")),
        (
            54,
            "/payload/event/failure_kind/bad_args_kind",
            json!("other"),
        ),
        (61, "/payload/record/call_id", json!(rejected.call.call_id)),
        (61, "/payload/record/task_id", json!("other")),
        (61, "/payload/record/tool_name", json!("muse.bash")),
        (63, "/payload/record/outcome/kind", json!("failed")),
        (65, "/payload/event/kind", json!("failed")),
        (64, "/payload/event/final_result", json!(false)),
        (64, "/payload/event/chunk", json!("other")),
        (68, "/payload/event/results/0/text", json!("other")),
        (78, "/payload/event/text", json!("other")),
        (93, "/payload/record/exit_reason", json!("killed")),
    ] {
        assert!(
            matches!(changed(&turn, seq, path, value), Err(Error::SessionLog)),
            "{seq} {path}"
        );
    }
    let misplaced = replay(&turn, |rows| {
        row(rows, 5)["payload"]["event"] = json!({"kind":"started"})
    });
    assert!(matches!(misplaced, Err(Error::SessionLog)));
    for seq in [24, 30, 34, 37, 51, 92, 93] {
        assert!(
            matches!(
                replay(&turn, |rows| rows.retain(|r| r["sequence"] != seq)),
                Err(Error::SessionLog)
            ),
            "missing {seq}"
        );
    }
    for seq in [24, 37, 87, 93] {
        let result = replay(&turn, |rows| {
            for r in rows.iter_mut().skip(1) {
                r["sequence"] = json!(r["sequence"].as_u64().unwrap() * 2);
            }
            let at = rows.iter().position(|r| r["sequence"] == seq * 2).unwrap();
            let mut duplicate = rows[at].clone();
            duplicate["sequence"] = json!(seq * 2 + 1);
            rows.insert(at + 1, duplicate);
        });
        assert!(
            match seq {
                24 => matches!(result, Err(Error::SessionLog)),
                37 => matches!(result, Err(Error::Admission)),
                87 => matches!(result, Err(Error::Hidden)),
                93 => matches!(result, Err(Error::Continuity)),
                _ => unreachable!(),
            },
            "duplicate {seq}"
        );
    }
}

#[test]
fn msp_checks_the_namespace_and_every_model_owner() {
    let turn = projection(|_| {}).unwrap();
    for (seq, path, value) in [
        (33, "/payload/entries/0/server_name", json!("foreign")),
        (37, "/payload/event/toolset/active_tools", json!([])),
        (
            37,
            "/payload/event/toolset/active_tools",
            json!(["muse.bash"]),
        ),
    ] {
        assert!(matches!(
            changed(&turn, seq, path, value),
            Err(Error::Admission)
        ));
    }
    for (seq, path, value) in [
        (30, "/payload/event/execution_mode", json!("background")),
        (41, "/payload/event/task_kind", json!("mcp.startup")),
        (43, "/payload/event/idempotency_key", json!("other")),
        (
            48,
            "/payload/event/record/owner/requester_kind",
            json!("reviewer"),
        ),
        (48, "/payload/event/record/quantity/reported", json!(false)),
        (49, "/payload/event/usage/input_tokens", json!(300)),
        (66, "/payload/event/record/quantity/reported", json!(true)),
        (66, "/payload/event/record/owner/owner_id", json!("hidden")),
        (
            66,
            "/payload/event/record/owner/requester_kind",
            json!("reviewer"),
        ),
        (
            59,
            "/payload/event/policy_decision",
            json!("allow:llm_judge"),
        ),
        (83, "/payload/event/display/model", json!(PIN)),
        (
            37,
            "/payload/event/reminder_roster/agents/0/model",
            json!(PIN),
        ),
        (83, "/payload/event/display/role", json!("agent")),
        (87, "/payload/event/child_session_id", json!("other")),
        (89, "/payload/event/record/owner/owner_id", json!("other")),
    ] {
        assert!(
            matches!(changed(&turn, seq, path, value), Err(Error::Hidden)),
            "{seq} {path}"
        );
    }
    for key in [
        "input_tokens",
        "output_tokens",
        "cached_tokens",
        "reasoning_tokens",
        "total_tokens",
        "main_llm_steps",
    ] {
        let result = replay(&turn, |rows| {
            row(rows, 66)["payload"]["event"]["record"]["quantity"][key] = json!(1);
        });
        assert!(matches!(result, Err(Error::Hidden)), "{key}");
    }
    for seq in [48, 87, 89] {
        assert!(
            matches!(
                replay(&turn, |rows| rows.retain(|r| r["sequence"] != seq)),
                Err(Error::Hidden)
            ),
            "{seq}"
        );
    }
    for (seq, path) in [(37, "/reminder_roster/agents/0"), (83, "/display")] {
        let result = replay(&turn, |rows| {
            let event = &mut row(rows, seq)["payload"]["event"];
            event.pointer_mut(path).unwrap()["extra"] = json!({"model":"same-as-main"});
        });
        assert!(matches!(result, Err(Error::Model { expected, served })
            if expected == PIN && served == "same-as-main"));
    }
    assert!(matches!(
        changed(&turn, 24, "/payload/record/display_label", json!("wrong")),
        Err(Error::Label { expected, served }) if expected == PIN && served == "wrong"
    ));
    check_task_links(&turn);
}

fn check_task_links(turn: &Turn) {
    for (seq, outcome, provider) in [
        (25, "completed", "meta"),
        (9, "failed", "meta"),
        (9, "completed", "other"),
    ] {
        let result = replay(turn, |rows| {
            let selection = json!({"model_id":PIN,"display_label":PIN,"provider_id":provider});
            let record = row(rows, seq);
            record["payload_type"] = json!("runtime.model_reconfigure.completed");
            record["payload"] = json!({"record":{"apply_outcome":outcome,"previous":selection,"effective":selection}});
        });
        assert!(matches!(result, Err(Error::Continuity)));
    }
    let missing_display = replay(turn, |rows| {
        row(rows, 83)["payload"]["event"]
            .as_object_mut()
            .unwrap()
            .remove("display");
    });
    assert!(matches!(missing_display, Err(Error::Hidden)));
    let orphan = replay(turn, |rows| {
        let mut link = row(rows, 30)["payload"]["event"].clone();
        link["task_id"] = json!("orphan");
        row(rows, 91)["payload"]["event"] = link;
    });
    assert!(matches!(orphan, Err(Error::Hidden)));
    let missing_task = replay(turn, |rows| {
        rows.retain(|r| !matches!(r["sequence"].as_u64(), Some(40..=45 | 47 | 50)))
    });
    assert!(matches!(missing_task, Err(Error::Hidden)));
    let mut plain = projection(|frames| {
        frames[27]["params"]["blockingAgents"] = json!([]);
        frames.drain(28..30);
    })
    .unwrap();
    let totals = replay(&plain, |rows| {
        rows.retain(|r| !matches!(r["sequence"].as_u64(), Some(83..=90)))
    })
    .unwrap();
    assert_eq!(totals.record()["input_tokens"], 200);
    plain.tools.clear();
    let no_surface = replay(&plain, |rows| {
        rows.retain(|r| !matches!(r["sequence"].as_u64(), Some(37 | 51..=68 | 83..=90)))
    });
    assert!(matches!(no_surface, Err(Error::SessionLog)));
}

// Insert task updates in log order without changing their source run ids.
fn after(rows: &mut Vec<Value>, seq: u64, events: Vec<Value>) {
    let index = rows.iter().position(|r| r["sequence"] == seq).unwrap();
    let template = rows[index].clone();
    rows.splice(
        index + 1..index + 1,
        events.into_iter().map(|event| {
            let mut next = template.clone();
            next["payload"]["event"] = event;
            next
        }),
    );
    for (i, record) in rows.iter_mut().enumerate().skip(index + 1) {
        record["sequence"] = json!(i + 2);
    }
}

fn as_startup(record: &mut Value) {
    record["payload_type"] = json!("runtime.session.task");
    record["payload"].as_object_mut().unwrap().remove("run_id");
}

#[test]
fn startup_cannot_report_foreground_stream_success() {
    let turn = projection(|_| {}).unwrap();
    let forged = replay(&turn, |rows| {
        let status = row(rows, 47);
        as_startup(status);
        status["payload"]["event"]["details"] =
            json!({"phase":"stream_succeeded","response_id":"forged"});
    });
    assert!(matches!(forged, Err(Error::SessionLog)));
}

#[test]
fn startup_cannot_supply_a_foreground_tool_chunk() {
    let turn = projection(|_| {}).unwrap();
    let injected = replay(&turn, |rows| {
        let mut output = row(rows, 64)["payload"]["event"].clone();
        output["final_result"] = json!(false);
        output["chunk"] = json!("injected");
        after(rows, 62, vec![output]);
        as_startup(row(rows, 63));
    });
    assert!(matches!(injected, Err(Error::SessionLog)));
}

#[test]
fn retry_needs_a_durable_stream_attempt_without_extra_usage() {
    let turn = projection(|frames| frames.insert(15, frames[14].clone())).unwrap();
    assert!(matches!(replay(&turn, |_| {}), Err(Error::Hidden)));
    let mut unreported = projection(|_| {}).unwrap();
    unreported.usage.pop();
    let missing = replay(&unreported, |rows| {
        rows.retain(|r| r["sequence"] != 80 && r["sequence"] != 81)
    });
    assert!(matches!(missing, Err(Error::Hidden)));
    let ordinary = projection(|_| {}).unwrap();
    for change in ["missing", "failed", "late", "foreign", "surplus"] {
        let result = replay(&ordinary, |rows| {
            let opening = row(rows, 45)["payload"]["event"].clone();
            match change {
                "missing" => rows.retain(|r| r["sequence"] != 47),
                "failed" => {
                    row(rows, 47)["payload"]["event"]["details"]["phase"] = json!("stream_failed")
                }
                "late" => after(rows, 47, vec![opening]),
                "foreign" => {
                    let task = row(rows, 62)["payload"]["task_id"].clone();
                    let mut e = opening;
                    e["task_id"] = task;
                    after(rows, 62, vec![e]);
                }
                "surplus" => rows.retain(|r| r["sequence"] != 45 && r["sequence"] != 47),
                _ => unreachable!(),
            }
        });
        assert!(matches!(result, Err(Error::Hidden)), "{change}");
    }
    for phase in ["stream_failed", "retry_scheduled"] {
        let totals = replay(&turn, |rows| {
            let open = row(rows, 45)["payload"]["event"].clone();
            let mut failure = open.clone();
            failure["details"]["phase"] = json!(phase);
            after(rows, 45, vec![failure, open]);
        })
        .unwrap();
        assert_eq!(totals.record()["input_tokens"], 600);
    }
}

#[test]
fn reasoning_and_live_reminder_updates_preserve_the_accounted_turn() {
    let turn = projection(|frames| {
        let mut update = frames[28].clone();
        update["method"] = json!("item/updated");
        frames.insert(29, update);
        let mut reasoning = frames[23].clone();
        reasoning["params"]["item"]["kind"] = json!("reasoning");
        frames.insert(23, reasoning);
        for i in [17, 21] {
            frames[i]["params"]["item"]["failureReason"] = json!("Unknown tool: muse.bash!");
        }
    })
    .unwrap();
    let totals = replay(&turn, |rows| {
        row(rows, 91)["payload"]["event"] =
            json!({"kind":"reasoning_summary_delta","delta":"thinking"});
    })
    .unwrap();
    assert_eq!(totals.record()["input_tokens"], 600);
    assert!(matches!(
        projection(|frames| {
            frames[28]["method"] = json!("item/updated");
        }),
        Err(Error::Hidden)
    ));
}

fn workspace(records: &mut Vec<Value>) {
    let wire = serde_json::to_string(records)
        .unwrap()
        .replace("sentinel_ping", "workspace");
    *records = serde_json::from_str(&wire).unwrap();
}

fn workspace_call(
    status: &str,
    text: &str,
    change: impl FnOnce(&mut Vec<Value>),
) -> Result<Totals, Error> {
    let turn = projection(|frames| {
        workspace(frames);
        let item = &mut frames[20]["params"]["item"];
        item["status"] = json!(status);
        item["visibleOutput"] = json!(text);
    })?;
    replay(&turn, |rows| {
        workspace(rows);
        if status != "completed" {
            row(rows, 63)["payload"]["record"]["outcome"] =
                json!({"kind":"failed","task_completion":{"kind":"failed"}});
            row(rows, 65)["payload"]["event"]["kind"] = json!("failed");
        }
        row(rows, 64)["payload"]["event"]["chunk"] = json!(text);
        row(rows, 68)["payload"]["event"]["results"][1]["text"] = json!(text);
        change(rows);
    })
}

#[test]
fn tool_failure_must_agree_with_the_effect_and_task() {
    for (status, text) in [
        ("failed", "[exit code: 1]"),
        ("failed", "tool failed: error"),
        ("rejected", "tool failed: bad arguments"),
    ] {
        let totals = workspace_call(status, text, |_| {}).unwrap();
        assert_eq!(totals.record()["input_tokens"], 600);
        for seq in [63, 65] {
            let mismatch = workspace_call(status, text, |records| {
                *row(records, seq) = row(&mut rows(), seq).clone();
            });
            assert!(matches!(mismatch, Err(Error::SessionLog)));
        }
    }
}

#[test]
fn failed_calls_refuse_environment_failure_and_success_text() {
    for text in [
        "tool failed: environment failure: bubblewrap setup failed",
        "tool failed: [exit code: 0]",
        "[exit code: 0]",
        "output\n[exit code: 0]",
        "tool failed: error\n[exit code: 0]",
        "PONG-engine",
    ] {
        assert!(
            matches!(
                workspace_call("failed", text, |_| {}),
                Err(Error::SessionLog)
            ),
            "{text}"
        );
    }
}

#[test]
fn workspace_exit_verdict_survives_trailing_whitespace() {
    for (status, text) in [
        ("failed", "tool failed: [exit code: 0]\n\n"),
        ("failed", "tool failed: [exit code: 0]   "),
        ("failed", "tool failed: error\n\t[exit code: 0]\r\t\n "),
        ("completed", "err\n[exit code: 1]\n\n"),
        ("completed", "ok\n[exit code: 1]  \n"),
        ("completed", "ok\r\n\t[exit code: -1]\t\r\n\r"),
    ] {
        assert!(
            matches!(workspace_call(status, text, |_| {}), Err(Error::SessionLog)),
            "{text:?}"
        );
    }
}

#[test]
fn succeeded_workspace_can_echo_an_environment_failure() {
    let text = "tool failed: environment failure: ok\n[exit code: 0]";
    let totals = workspace_call("completed", text, |_| {}).unwrap();
    assert_eq!(totals.record()["input_tokens"], 600);
}

fn nested(rows: &mut [Value], terminal: Value) {
    row(rows, 63)["payload"]["record"]["outcome"] = json!({
        "kind":"completed","output_ref_count":0,
        "task_completion":{"kind":"terminal","terminal":terminal}
    });
}

#[test]
fn failed_task_terminal_cannot_name_a_call_or_task() {
    for key in ["task_id", "call_id", "unknown"] {
        let result = workspace_call("failed", "tool failed: error", |rows| {
            nested(
                rows,
                json!({"kind":"failed","reason":"error",key:"foreign"}),
            );
        });
        assert!(matches!(result, Err(Error::SessionLog)), "{key}");
    }
}

#[test]
fn direct_task_completion_must_agree_with_any_terminal() {
    for (status, text, opposite) in [
        ("failed", "tool failed: error", "completed"),
        ("completed", "ok", "failed"),
    ] {
        let call = |terminal: Value| {
            workspace_call(status, text, |rows| {
                row(rows, 63)["payload"]["record"]["outcome"]["task_completion"] =
                    json!({"kind":status,"terminal":terminal});
            })
        };
        for terminal in [
            json!({"kind":opposite}),
            json!({}),
            json!({"kind":"other"}),
            json!({"kind":{status:null}}),
            json!({"kind":status,"call_id":"foreign"}),
            json!([status, "error"]),
            json!(null),
        ] {
            assert!(
                matches!(call(terminal.clone()), Err(Error::SessionLog)),
                "{status} {terminal}"
            );
        }
        let totals = call(json!({"kind":status})).unwrap();
        assert_eq!(totals.record()["input_tokens"], 600);
    }
}

#[test]
fn completed_effect_uses_nested_task_terminal() {
    let turn = projection(|_| {}).unwrap();
    let success = replay(&turn, |rows| nested(rows, json!({"kind":"completed"}))).unwrap();
    assert_eq!(success.record()["input_tokens"], 600);
    let failure = workspace_call("failed", "tool failed: error", |rows| {
        nested(rows, json!({"kind":"failed","reason":"error"}));
    })
    .unwrap();
    assert_eq!(failure.record()["input_tokens"], 600);
    let bare = workspace_call("failed", "tool failed: error", |rows| {
        row(rows, 63)["payload"]["record"]["outcome"] = json!({"kind":"failed"});
    })
    .unwrap();
    assert_eq!(bare.record()["input_tokens"], 600);
    let missing = replay(&turn, |rows| {
        row(rows, 63)["payload"]["record"]["outcome"]["task_completion"] =
            json!({"kind":"terminal"});
    });
    assert!(matches!(missing, Err(Error::SessionLog)));
    let conflict = replay(&turn, |rows| {
        nested(rows, json!({"kind":"failed","reason":"error"}));
    });
    assert!(matches!(conflict, Err(Error::SessionLog)));
    let conflict = replay(&turn, |rows| {
        nested(rows, json!({"kind":"completed"}));
        row(rows, 63)["payload"]["record"]["outcome"]["kind"] = json!("failed");
    });
    assert!(matches!(conflict, Err(Error::SessionLog)));
}

#[test]
fn tool_updates_and_stored_outputs_bind_to_one_result() {
    let turn = projection(|frames| {
        frames[19]["params"]["item"]["visibleOutput"] = json!("PONG-engine");
    })
    .unwrap();
    assert!(matches!(
        projection(|frames| {
            frames[19]["params"]["item"]["visibleOutput"] = json!("other");
        }),
        Err(Error::Msp)
    ));
    let tool = turn.tools.values().find(|t| !t.unknown()).unwrap();
    let task = &tool.task;
    let call = &tool.call.call_id;
    let file = format!("{task}/{call}-tool_output.txt");
    let stored = json!({"kind":"tool_output_ref","task_id":task,"availability":"available",
        "output_ref":{"kind":"tool_output","byte_len":11,"digest":null,"media_type":"text/plain",
            "id":format!("tool_output-{task}-{call}"),"uri":format!("tool-output://local/{file}"),
            "path":format!("/session/tool-outputs/{file}")}});
    let stream = |rows: &mut Vec<Value>| {
        row(rows, 63)["payload"]["record"]["outcome"]["output_ref_count"] = json!(1);
        after(rows, 64, vec![stored.clone()]);
        after(
            rows,
            62,
            vec![json!({"kind":"output","task_id":task,"chunk":"PONG","final_result":false})],
        );
    };
    assert_eq!(replay(&turn, stream).unwrap().record()["input_tokens"], 600);
    // Exercise the ledger independently of the artifact schema check.
    let mut durable = rows();
    stream(&mut durable);
    as_startup(row(&mut durable, 66));
    let mut ledger = Ledger::default();
    for record in durable[1..].iter().take_while(|r| r["sequence"] != 66) {
        ledger
            .record(Row::deserialize(record).unwrap(), &turn)
            .unwrap();
    }
    let reference = Row::deserialize(&*row(&mut durable, 66)).unwrap();
    assert!(matches!(
        ledger.record(reference, &turn),
        Err(Error::SessionLog)
    ));
    for mode in ["wrong-id", "wrong-uri", "missing", "late", "early"] {
        let result = replay(&turn, |rows| {
            let mut reference = stored.clone();
            row(rows, 63)["payload"]["record"]["outcome"]["output_ref_count"] = json!(1);
            match mode {
                "wrong-id" => {
                    reference["output_ref"]["id"] = json!(format!("tool_output-other-{call}"))
                }
                "wrong-uri" => {
                    let foreign = format!("other/{call}-tool_output.txt");
                    reference["output_ref"]["uri"] =
                        json!(format!("tool-output://local/{foreign}"));
                    reference["output_ref"]["path"] =
                        json!(format!("/session/tool-outputs/{foreign}"));
                }
                "missing" => return,
                "late" => return after(rows, 65, vec![reference]),
                "early" => {
                    return after(
                        rows,
                        60,
                        vec![
                            json!({"kind":"output","task_id":task,"chunk":"early","final_result":false}),
                        ],
                    )
                }
                _ => unreachable!(),
            }
            after(rows, 64, vec![reference]);
        });
        assert!(
            matches!(result, Err(Error::SessionLog)),
            "{mode}: {result:?}"
        );
    }
}
