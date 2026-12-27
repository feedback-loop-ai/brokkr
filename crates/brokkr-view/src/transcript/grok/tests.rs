use crate::transcript::{project_snapshot, BlockKind, Role, Snapshot, TranscriptKind, Unavailable};

fn snapshot(text: &str, overflow: bool) -> Snapshot<'_> {
    Snapshot {
        bytes: text.as_bytes(),
        overflow,
        eof: !overflow,
    }
}

#[test]
fn projects_recorded_l2_colour_and_tool_sessions() {
    let colour = include_str!(
        "../../../../../docs/evidence/adapters/grok-build-1-0/session-store-l2-colour/chat_history.jsonl"
    );
    let projected = project_snapshot(TranscriptKind::GrokSession, None, &snapshot(colour, false));
    assert_eq!(projected.unavailable, None);
    assert_eq!(projected.unrecognized_records, 0);
    assert_eq!(projected.skipped_lines, 0);
    let roles: Vec<Role> = projected.turns.iter().map(|t| t.role).collect();
    assert_eq!(
        roles,
        [
            Role::User,
            Role::User,
            Role::User,
            Role::Assistant,
            Role::User,
            Role::Assistant,
        ]
    );
    assert_eq!(
        projected.turns[3].blocks[0].text,
        "grok-4.7-build · reasoning high"
    );
    assert_eq!(
        projected.turns[3].blocks[1].text,
        "Your favourite colour is teal."
    );
    assert_eq!(
        projected.turns[5].blocks[0].text,
        "grok-4.7-build · reasoning high"
    );
    assert_eq!(projected.turns[5].blocks[1].text, "Teal.");

    let tools = include_str!(
        "../../../../../docs/evidence/adapters/grok-build-1-0/session-store-iso-08-09-10/chat_history.jsonl"
    );
    let projected = project_snapshot(TranscriptKind::GrokSession, None, &snapshot(tools, false));
    assert_eq!(projected.unavailable, None);
    assert_eq!(projected.unrecognized_records, 0);
    assert!(projected
        .turns
        .iter()
        .any(|t| t.blocks.iter().any(|b| b.kind == BlockKind::Reasoning)));
    assert!(projected.turns.iter().any(|t| {
        t.role == Role::Assistant
            && t.blocks.iter().any(|b| {
                b.kind == BlockKind::Tool
                    && b.text.starts_with("search_tool (call-")
                    && b.text.contains("sentinel_ping")
            })
    }));
    assert!(projected.turns.iter().any(|t| {
        t.role == Role::Tool
            && t.blocks
                .iter()
                .any(|b| b.kind == BlockKind::ToolResult && b.text.ends_with(": PONG-engine"))
    }));
}

#[test]
fn projects_edge_cases_and_unknown_records() {
    let text = concat!(
        "{\"type\":\"system\",\"content\":\"sys\"}\n",
        "{\"type\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"\"}],\"synthetic_reason\":\"empty\"}\n",
        "{\"type\":\"reasoning\",\"id\":\"r1\",\"encrypted_content\":\"enc\",\"status\":\"completed\",\"summary\":[{\"type\":\"summary_text\",\"text\":\"thinking\"}]}\n",
        "{\"type\":\"assistant\",\"content\":\"\",\"model_id\":\"grok-4.6-build\",\"model_fingerprint\":\"fp\",\"reasoning_effort\":\"medium\",\"tool_calls\":[{\"id\":\"c1\",\"name\":\"list_dir\",\"arguments\":\"\"}]}\n",
        "{\"type\":\"tool_result\",\"tool_call_id\":\"c1\",\"content\":\"\"}\n",
        "{\"type\":\"future_event\",\"payload\":123}\n",
    );
    let projected = project_snapshot(TranscriptKind::GrokSession, None, &snapshot(text, false));
    assert_eq!(projected.unavailable, None);
    assert_eq!(projected.unrecognized_records, 1);
    assert_eq!(projected.turns.len(), 4);
    assert_eq!(projected.turns[0].role, Role::Assistant);
    assert_eq!(projected.turns[0].blocks[0].kind, BlockKind::Reasoning);
    assert_eq!(projected.turns[0].blocks[0].text, "thinking");
    assert_eq!(projected.turns[1].role, Role::Assistant);
    assert_eq!(
        projected.turns[1].blocks[0].text,
        "grok-4.6-build · reasoning medium"
    );
    assert_eq!(projected.turns[1].blocks[1].kind, BlockKind::Tool);
    assert_eq!(projected.turns[1].blocks[1].text, "list_dir (c1)");
    assert_eq!(projected.turns[2].role, Role::Tool);
    assert_eq!(projected.turns[2].blocks[0].kind, BlockKind::ToolResult);
    assert_eq!(projected.turns[2].blocks[0].text, "tool result (c1)");
    assert_eq!(projected.turns[3].role, Role::InvalidRecorded);
    assert_eq!(projected.turns[3].blocks[0].kind, BlockKind::Omitted);
    assert_eq!(projected.turns[3].blocks[0].text, "unknown grok record");
}

#[test]
fn drops_truncated_tail_on_overflow_and_refuses_malformed_or_empty_input() {
    let truncated = concat!(
        "{\"type\":\"assistant\",\"content\":\"done\",\"model_id\":\"grok-4.7-build\",\"model_fingerprint\":\"fp\",\"reasoning_effort\":\"high\"}\n",
        "{\"type\":\"assistant\",\"content\":\"partial",
    );
    let projected = project_snapshot(
        TranscriptKind::GrokSession,
        None,
        &snapshot(truncated, true),
    );
    assert_eq!(projected.unavailable, None);
    assert!(projected.truncated);
    assert_eq!(projected.turns.len(), 1);
    assert_eq!(projected.turns[0].blocks[1].text, "done");

    let no_trailing_nl = r#"{"type":"assistant","content":"final","model_id":"grok-4.7-build","model_fingerprint":"fp","reasoning_effort":"high"}"#;
    let projected = project_snapshot(
        TranscriptKind::GrokSession,
        None,
        &snapshot(no_trailing_nl, false),
    );
    assert_eq!(projected.unavailable, None);
    assert!(!projected.truncated);
    assert_eq!(projected.turns.len(), 1);
    assert_eq!(projected.turns[0].blocks[1].text, "final");

    for bad in [
        "",
        "[]\n",
        "not json\n",
        "{\"type\":\"assistant\",\"content\":\"hi\"}\n",
        "{\"type\":\"assistant\",\"content\":\"hi\",\"model_id\":\"m\",\"model_fingerprint\":\"f\",\"reasoning_effort\":\"high\",\"extra\":1}\n",
    ] {
        let projected = project_snapshot(TranscriptKind::GrokSession, None, &snapshot(bad, false));
        assert_eq!(
            projected.unavailable,
            Some(Unavailable::UnsupportedFormat),
            "expected unsupported-format for {bad:?}"
        );
    }
}
