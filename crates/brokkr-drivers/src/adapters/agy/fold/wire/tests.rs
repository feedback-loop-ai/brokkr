use super::*;

#[test]
fn outer_row_arrays_with_object_payloads_are_rejected() {
    let usage = r#"{"input_tokens":1,"output_tokens":2,"thinking_tokens":3,"cache_read_tokens":4}"#;
    let init_row_arr = r#"[{"model":"gemini-3-flash"}]"#;
    assert!(
        Event::typed_init(init_row_arr).is_none(),
        "init-row-arr (typed_init)"
    );

    let cold_step_row_arr = r#"[{"step_type":"agent_response","state":"DONE"}]"#;
    let step_row_arr =
        format!(r#"[{{"step_type":"agent_response","state":"DONE","usage":{usage}}}]"#);
    let result_row_arr = format!(
        r#"[{{"status":"SUCCESS","response":"OK","usage":{usage},"num_turns":1,"denied_actions":[{{"action":"run_command"}}],"error":null}}]"#
    );

    let cases: [(&str, Event, bool, &str); 5] = [
        ("init-row-arr", Event::Init, false, init_row_arr),
        (
            "cold-step-row-arr",
            Event::StepUpdate,
            false,
            cold_step_row_arr,
        ),
        ("step-row-arr", Event::StepUpdate, true, &step_row_arr),
        ("result-row-arr-cold", Event::Result, false, &result_row_arr),
        (
            "result-row-arr-rejoin",
            Event::Result,
            true,
            &result_row_arr,
        ),
    ];
    for (label, event, rejoined, text) in cases {
        assert!(event.typed(text, rejoined).is_none(), "{label}");
    }
}

#[test]
fn tool_step_wire_enforces_k1_and_treats_unmeasured_call_id_sides_as_none() {
    let cid = "748dd25c-0bb4-4139-8382-5ca1f2c1991c";
    let rejected = [
        (
            "tool-info-array",
            format!(
                r#"{{"event":"step_update","step_update":{{"step_type":"tool","state":"DONE","conversation_id":"{cid}","step_index":2,"tool_name":"search_web","tool_info":["bad"]}}}}"#
            ),
        ),
        (
            "tool-info-null",
            format!(
                r#"{{"event":"step_update","step_update":{{"step_type":"tool","state":"DONE","conversation_id":"{cid}","step_index":2,"tool_name":"search_web","tool_info":null}}}}"#
            ),
        ),
        (
            "tool-info-dup",
            r#"{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","tool_name":"search_web","tool_info":{},"tool_info":{}}}"#.to_string(),
        ),
        (
            "tool-info-error-dup",
            r#"{"event":"step_update","step_update":{"step_type":"tool","state":"ERROR","tool_name":"search_web","tool_info":{"error":{},"error":{}}}}"#.to_string(),
        ),
        (
            "tool-name-dup",
            r#"{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","tool_name":"a","tool_name":"b"}}"#.to_string(),
        ),
        (
            "tool-name-non-str",
            r#"{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","tool_name":123}}"#.to_string(),
        ),
        (
            "cid-dup",
            format!(
                r#"{{"event":"step_update","step_update":{{"step_type":"tool","state":"DONE","conversation_id":"{cid}","conversation_id":"{cid}","step_index":2,"tool_name":"search_web"}}}}"#
            ),
        ),
        (
            "step-index-dup",
            format!(
                r#"{{"event":"step_update","step_update":{{"step_type":"tool","state":"DONE","conversation_id":"{cid}","step_index":2,"step_index":3,"tool_name":"search_web"}}}}"#
            ),
        ),
    ];
    for rejoined in [false, true] {
        for (label, text) in &rejected {
            assert!(
                Event::StepUpdate.typed(text, rejoined).is_none(),
                "{label} rejoined={rejoined}"
            );
        }
    }

    let unmeasured = [
        (
            "cid-int",
            r#"{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","conversation_id":123,"step_index":2,"tool_name":"search_web"}}"#,
            None,
            Some(2),
        ),
        (
            "idx-neg",
            r#"{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","conversation_id":"748dd25c-0bb4-4139-8382-5ca1f2c1991c","step_index":-1,"tool_name":"search_web"}}"#,
            Some(cid),
            None,
        ),
        (
            "idx-str",
            r#"{"event":"step_update","step_update":{"step_type":"tool","state":"ERROR","conversation_id":"748dd25c-0bb4-4139-8382-5ca1f2c1991c","step_index":"2","tool_name":"search_web","tool_info":{"error":{"message":"denied"},"parameters":{"query":"secret"}}}}"#,
            Some(cid),
            None,
        ),
        (
            "both-absent",
            r#"{"event":"step_update","step_update":{"step_type":"tool","state":"DONE","tool_name":"search_web","tool_info":{"error":null}}}"#,
            None,
            None,
        ),
    ];
    for rejoined in [false, true] {
        for (label, text, want_cid, want_idx) in unmeasured {
            let Some(Row::Step(step)) = Event::StepUpdate.typed(text, rejoined) else {
                panic!("{label} rejoined={rejoined}: expected Step");
            };
            assert_eq!(step.conversation_id.as_deref(), want_cid, "{label}");
            assert_eq!(step.step_index, want_idx, "{label}");
        }
    }
}
