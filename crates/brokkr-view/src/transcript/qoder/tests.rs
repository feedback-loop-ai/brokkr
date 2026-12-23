use super::*;
use crate::transcript::{project, project_reference, Snapshot, TranscriptKind, ValidReference};
use serde_json::json;

fn fold(text: &str, overflow: bool) -> Projection {
    project(
        TranscriptKind::QoderSession,
        &Snapshot {
            bytes: text.as_bytes(),
            overflow,
            eof: !overflow,
        },
    )
}

const UUID: &str = "32786eb8-d649-4c35-9110-c8c87a1cdb7d";

fn line(row: serde_json::Value) -> String {
    format!("{row}\n")
}

#[test]
fn a_qoder_transcript_projects_turns_text_thinking_and_tool_calls() {
    let text = [
        line(json!({"type":"system","subtype":"init","session_id":UUID,"model":"Fast"})),
        line(json!({"type":"user","session_id":UUID,"timestamp":"2026-12-20T00:00:00Z",
                     "message":{"role":"user","content":"question"}})),
        line(json!({"type":"assistant","session_id":UUID,"timestamp":"2026-12-20T00:00:01Z",
            "message":{"role":"assistant","content":[
                {"type":"thinking","thinking":"plan"},
                {"type":"redacted_thinking","thinking":""},
                {"type":"text","text":"answer"},
                {"type":"tool_use","name":"Read","input":{"file_path":"src/lib.rs"}},
                {"type":"tool_use","name":"Bash","input":{"command":"ls"}},
                {"type":"tool_use"},
                {"type":"tool_use","name":"Write","input":{"file_path":""}},
                {"type":"text"},
                {"type":"tool_result","is_error":true,"content":"bad"},
                {"type":"tool_result","is_error":false,"content":[{"type":"text","text":"ok"}]},
                {"type":"tool_result"},
                {"type":"tool_result","is_error":false,"content":[{"type":"text","text":""}]},
                {"type":"image"},
                {"type":"future"}
            ]}})),
        line(json!({"type":"result","subtype":"success","session_id":UUID})),
        line(json!({"type":"summary"})),
        line(json!({"type":"progress","timestamp":"bad"})),
        line(json!({"type":"file-history-snapshot"})),
        line(json!({"type":"queue-operation"})),
        line(json!({"type":"unknown","sessionId":UUID})),
        line(json!({"type":"user","message":{"role":"assistant","content":""}})),
        line(json!({"type":"assistant","message":{"role":"other","content":[{"type":"text","text":""}]}})),
        line(json!({"type":"user","message":{"role":"developer","content":"dev"}})),
        line(json!({"type":"user","message":{"role":"system","content":"sys"}})),
    ]
    .concat();
    let p = fold(&text, false);
    assert_eq!(p.unavailable, None);
    assert_eq!(p.unrecognized_records, 1);
    assert_eq!(p.turns.len(), 5);
    assert_eq!(p.turns[0].role, Role::User);
    assert_eq!(p.turns[0].ts, "2026-12-20T00:00:00Z");
    assert_eq!(p.turns[0].blocks, vec![Block::text("question")]);
    assert_eq!(p.turns[1].role, Role::Assistant);
    assert_eq!(
        p.turns[1].blocks,
        vec![
            Block::reasoning("plan"),
            Block::text("answer"),
            Block::tool("Read · src/lib.rs"),
            Block::tool("Bash"),
            Block::tool("?"),
            Block::tool("Write"),
            Block::tool_result("tool result (error): bad"),
            Block::tool_result("tool result (ok): ok"),
            Block::tool_result("tool result (ok)"),
            Block::tool_result("tool result (ok)"),
            Block::omitted("unknown qoder content"),
        ]
    );
    assert_eq!(p.turns[2].role, Role::InvalidRecorded);
    assert_eq!(
        p.turns[2].blocks,
        vec![Block::omitted("unknown qoder record")]
    );
}

#[test]
fn malformed_or_missing_qoder_files_fail_closed() {
    assert_eq!(
        fold("", false).unavailable,
        Some(Unavailable::UnsupportedFormat)
    );
    assert_eq!(
        fold("junk\n", false).unavailable,
        Some(Unavailable::UnsupportedFormat)
    );
    assert_eq!(
        fold("[]\n", false).unavailable,
        Some(Unavailable::UnsupportedFormat)
    );
    assert_eq!(
        fold("{}\n", false).unavailable,
        Some(Unavailable::UnsupportedFormat)
    );
    assert_eq!(
        fold(
            &format!("{{\"type\":\"user\",\"session_id\":\"{UUID}\"}}\n"),
            false
        )
        .unavailable,
        None
    );
    assert_eq!(fold("{\"type\":\"summary\"}", false).unavailable, None);
    assert_eq!(
        fold("{\"type\":\"summary\"}\n{\"type\":\"user\"", true).unavailable,
        None
    );
    let mismatch = "{\"type\":\"user\",\"session_id\":\"00000000-0000-4000-8000-000000000000\"}\n";
    let reference = ValidReference {
        kind: TranscriptKind::QoderSession,
        locator: format!("projects/slug/{UUID}.jsonl"),
        home: "/tmp/qoder".to_string(),
    };
    let snapshot = Snapshot {
        bytes: mismatch.as_bytes(),
        overflow: false,
        eof: true,
    };
    assert_eq!(
        project_reference(&reference, &snapshot).unavailable,
        Some(Unavailable::InvalidReference)
    );
    let ok_text = format!(
        "{{\"type\":\"user\",\"session_id\":\"{UUID}\"}}\n\
         {{\"type\":\"user\",\"sessionId\":\"{UUID}\"}}\n\
         {{\"type\":\"summary\"}}\n"
    );
    let ok = Snapshot {
        bytes: ok_text.as_bytes(),
        overflow: false,
        eof: true,
    };
    assert_eq!(project_reference(&reference, &ok).unavailable, None);
    let no_locator = Snapshot {
        bytes: ok_text.as_bytes(),
        overflow: false,
        eof: true,
    };
    assert_eq!(
        project(TranscriptKind::QoderSession, &no_locator).unavailable,
        None
    );
    let qoder = ValidReference {
        kind: TranscriptKind::QoderSession,
        locator: format!("projects/slug/{UUID}.jsonl"),
        home: "/retained/qoder".to_string(),
    };
    assert_eq!(super::super::full_session(&qoder, None), None);
}

#[test]
fn qoder_locator_validates_a_relative_uuid_path() {
    for locator in [
        format!("projects/-tmp-work/{UUID}.jsonl"),
        format!("-tmp-work/{UUID}.jsonl"),
        format!("{UUID}.jsonl"),
    ] {
        assert_eq!(
            crate::transcript::validate_common(&crate::Transcript {
                kind: "qoder-session".into(),
                locator,
                home: "/tmp/qoder".into(),
            })
            .unwrap()
            .kind,
            TranscriptKind::QoderSession
        );
    }
    assert_eq!(
        crate::transcript::validate_common(&crate::Transcript {
            kind: "qoder-session".into(),
            locator: "".into(),
            home: "/tmp/qoder".into(),
        }),
        Err(Unavailable::Unannounced)
    );
    for bad in [
        "/abs/x.jsonl",
        "projects/../x.jsonl",
        "projects//x.jsonl",
        "projects/x.jsonl",
        "not-a-uuid.jsonl",
        "projects/x/not-a-uuid.jsonl",
        "projects/x/a\\b.jsonl",
        "projects/x/no-extension",
        "projects/x:y/32786eb8-d649-4c35-9110-c8c87a1cdb7d.jsonl",
        "projects/./32786eb8-d649-4c35-9110-c8c87a1cdb7d.jsonl",
    ] {
        assert_eq!(
            crate::transcript::validate_common(&crate::Transcript {
                kind: "qoder-session".into(),
                locator: bad.into(),
                home: "/tmp/qoder".into(),
            }),
            Err(Unavailable::InvalidReference),
            "{bad:?}"
        );
    }
}

#[test]
fn qoder_contradictory_session_id_spellings_refuse_as_invalid_reference() {
    let reference = ValidReference {
        kind: TranscriptKind::QoderSession,
        locator: format!("projects/slug/{UUID}.jsonl"),
        home: "/tmp/qoder".to_string(),
    };
    let both = format!(
        "{{\"type\":\"user\",\"session_id\":\"{UUID}\",\"sessionId\":\"00000000-0000-4000-8000-000000000000\"}}\n"
    );
    let snapshot = Snapshot {
        bytes: both.as_bytes(),
        overflow: false,
        eof: true,
    };
    assert_eq!(
        project_reference(&reference, &snapshot).unavailable,
        Some(Unavailable::InvalidReference)
    );
}

#[test]
fn qoder_non_string_tool_file_path_refuses_as_unsupported_format() {
    let bad_num = format!(
        "{{\"type\":\"assistant\",\"session_id\":\"{UUID}\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"name\":\"Read\",\"input\":{{\"file_path\":123}}}}]}}}}\n"
    );
    assert_eq!(
        fold(&bad_num, false).unavailable,
        Some(Unavailable::UnsupportedFormat)
    );
    let bad_null = format!(
        "{{\"type\":\"assistant\",\"session_id\":\"{UUID}\",\"message\":{{\"content\":[{{\"type\":\"tool_use\",\"name\":\"Read\",\"input\":{{\"file_path\":null}}}}]}}}}\n"
    );
    assert_eq!(
        fold(&bad_null, false).unavailable,
        Some(Unavailable::UnsupportedFormat)
    );
}

#[test]
fn qoder_positional_array_row_refuses_as_unsupported_format() {
    let array_row = "[\"assistant\",{\"content\":\"hello\"},null,null,null]\n";
    assert_eq!(
        fold(array_row, false).unavailable,
        Some(Unavailable::UnsupportedFormat)
    );
}

#[test]
fn qoder_duplicate_session_id_refuses_as_unsupported_format() {
    let reference = ValidReference {
        kind: TranscriptKind::QoderSession,
        locator: format!("projects/slug/{UUID}.jsonl"),
        home: "/tmp/qoder".to_string(),
    };
    let dup = format!(
        "{{\"type\":\"assistant\",\"session_id\":\"00000000-0000-4000-8000-000000000000\",\"session_id\":\"{UUID}\",\"message\":{{\"content\":\"x\"}}}}\n"
    );
    let snapshot = Snapshot {
        bytes: dup.as_bytes(),
        overflow: false,
        eof: true,
    };
    assert_eq!(
        project_reference(&reference, &snapshot).unavailable,
        Some(Unavailable::UnsupportedFormat)
    );
    let spaced = format!(
        "  {{\"type\":\"assistant\",\"session_id\":\"{UUID}\",\"message\":{{\"content\":\"ok\"}}}}\n"
    );
    let ok = project_reference(
        &reference,
        &Snapshot {
            bytes: spaced.as_bytes(),
            overflow: false,
            eof: true,
        },
    );
    assert_eq!(ok.unavailable, None);
    assert_eq!(ok.turns.len(), 1);
}
