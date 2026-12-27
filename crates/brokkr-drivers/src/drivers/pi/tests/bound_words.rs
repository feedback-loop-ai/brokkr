use std::fs;
use std::path::Path;

use serde_json::json;

use super::*;
use crate::adapters::step::Step;
use crate::adapters::tests::{
    assert_masked_text, assert_seat_refusal_guarded, assert_seat_wire_guarded, bound_words,
    drive_seat, Driven,
};
use crate::RefusalClass;

fn pi_bound_rows() -> (String, String) {
    let header = json!({
        "type": "session",
        "id": "sess-1",
        "timestamp": "2026-12-01T00:00:00Z",
        "cwd": "/work",
        "version": 3
    });
    let ok = [
        header.clone(),
        json!({"type": "tool_execution_start", "toolCallId": "call-1", "toolName": "read", "args": {"path": "private.rs"}}),
        json!({"type": "tool_execution_end", "toolCallId": "call-1", "toolName": "read", "isError": false}),
        json!({
            "type": "message_end",
            "message": {
                "role": "assistant",
                "provider": "deepseek",
                "model": "deepseek-flash",
                "thinkingLevel": "high",
                "stopReason": "stop",
                "content": [{"type": "text", "text": "private answer"}],
                "usage": {"input": 50, "output": 12, "cacheRead": 5, "cacheWrite": 2}
            }
        }),
        json!({"type": "agent_settled", "aborted": false}),
    ]
    .map(|row| row.to_string())
    .join("\n");
    let err = [
        header,
        json!({
            "type": "message_end",
            "message": {
                "role": "assistant",
                "provider": "deepseek",
                "model": "deepseek-flash",
                "thinkingLevel": "high",
                "stopReason": "error",
                "errorMessage": "429 private rate limit",
                "content": [],
                "usage": {}
            }
        }),
    ]
    .map(|row| row.to_string())
    .join("\n");
    (ok, err)
}

fn drive_pi(
    root: &Path,
    bin: &str,
    secrets: &[(&str, &str)],
) -> (Driven, Vec<secret::BoundSecret>) {
    let extra = strings(&[MODEL_FLAG, FLASH, THINKING_FLAG, "high"]);
    let seat = SeatArgv::parse_for(AdapterKind::Pi, &extra);
    let input = json!({
        "scratch_dir": root.join("scratch"),
        "boundary": "not applicable",
        "hands": "none",
    });
    drive_seat(AdapterKind::Pi, root, secrets, |prompt, secrets, emit| {
        let mut ctx = launch_ctx(bin, &seat, root.to_str().unwrap(), &input);
        ctx.prompt = prompt;
        ctx.secrets = secrets.clone();
        let plan = PiDriver
            .plan_launch(&ctx, false)
            .map_err(|error| error.to_string())?;
        let mut probe = crate::adapters::probe::ProbeAnswer::new(false);
        let mut stage = crate::drivers::tests::helpers::stage_temp_prompt;
        let mut run = DriverRun::new(&mut probe, emit, &mut stage);
        PiDriver
            .execute(plan, &ctx, &mut run)
            .map_err(|error| error.to_string())
    })
}

#[test]
fn bound_word_pi() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let (ok_rows, err_rows) = pi_bound_rows();
    fs::write(root.join("ok.ndjson"), format!("{ok_rows}\n")).unwrap();
    fs::write(root.join("err.ndjson"), format!("{err_rows}\n")).unwrap();
    let ok_bin = executable(
        root,
        "fake-pi-ok",
        "#!/bin/sh\ncat >/dev/null\ncat ok.ndjson\n",
    );
    let err_bin = executable(
        root,
        "fake-pi-err",
        "#!/bin/sh\ncat >/dev/null\ncat err.ndjson\nexit 1\n",
    );

    let (plain, _) = drive_pi(root, &ok_bin, &[]);
    assert_eq!(plain.steps(), [Step::ItemStarted, Step::ItemCompleted]);
    let plain_meta = plain.meta.as_ref().unwrap();
    assert_eq!(plain_meta["num_turns"], 1);
    assert_eq!(plain_meta["input_tokens"], 55);
    assert_eq!(plain.answer, Some(json!({"text": "private answer"})));

    let terms = [
        "type",
        "session",
        "message_end",
        "message",
        "role",
        "assistant",
        "tool_execution_start",
        "tool_execution_end",
        "toolCallId",
        "toolName",
        "isError",
        "args",
        "path",
        "agent_settled",
        "aborted",
        "stopReason",
        "stop",
        "error",
        "errorMessage",
        "provider",
        "model",
        "thinkingLevel",
        "content",
        "text",
        "usage",
        "input",
        "output",
        "cacheRead",
        "cacheWrite",
        "high",
        "none",
        FLASH,
        "private",
    ];
    for word in bound_words(&terms) {
        let (driven, bound) = drive_pi(root, &ok_bin, &[("S", word)]);
        assert_seat_wire_guarded(AdapterKind::Pi, &plain, &driven, &bound, word);
        let answer = driven.answer.as_ref().unwrap()["text"].as_str().unwrap();
        assert_masked_text(answer, "private answer", &bound, word);

        let (refused, ref_bound) = drive_pi(root, &err_bin, &[("S", word)]);
        assert_seat_refusal_guarded(&refused, &ref_bound, RefusalClass::Other, None, word);
    }
}
