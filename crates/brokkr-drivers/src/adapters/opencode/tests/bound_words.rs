use std::fs;
use std::path::Path;

use serde_json::json;

use super::*;
use crate::adapters::tests::{
    assert_seat_bound_word_outcome, bound_words, drive_seat, executable, BoundWordCheck, Driven,
};
use crate::drivers::{LaunchContext, SeatArgv};

fn opencode_bound_fixtures() -> (String, String) {
    let rows = [
        json!({"type": "step_start", "sessionID": SESSION}),
        json!({"type": "reasoning", "sessionID": SESSION, "part": {"text": "private thought"}}),
        json!({"type": "tool_use", "sessionID": SESSION, "part": {"tool": "read", "state": {"status": "completed"}}}),
        json!({"type": "text", "sessionID": SESSION, "part": {"text": "private answer"}}),
        json!({
            "type": "step_finish",
            "sessionID": SESSION,
            "part": {
                "reason": "stop",
                "messageID": "msg_1",
                "tokens": {"input": 100.0, "output": 20.0, "reasoning": 5.0, "cache": {"read": 10.0, "write": 2.0}},
                "cost": 0.12
            }
        }),
    ]
    .map(|row| row.to_string())
    .join("\n");
    let err_row = json!({
        "type": "error",
        "sessionID": SESSION,
        "error": {"type": "provider.api", "status": 429, "message": "private limit"},
    })
    .to_string();
    (rows, err_row)
}

fn drive_opencode(
    root: &Path,
    bin: &Path,
    rows_tpl: &str,
    secrets: &[(&str, &str)],
) -> (Driven, Vec<crate::secret::BoundSecret>) {
    let extra = ["-m", QWEN, "--variant", "high"].map(str::to_string);
    let seat = SeatArgv::parse_for(AdapterKind::Opencode, &extra);
    let input = json!({"scratch_dir": root.join("scratch")});
    drive_seat(
        AdapterKind::Opencode,
        root,
        secrets,
        |prompt, secrets, emit| {
            let ctx = LaunchContext {
                bin: bin.to_str().unwrap(),
                seat: &seat,
                prompt,
                workdir: root.to_str().unwrap(),
                input: &input,
                session: None,
                secrets: secrets.clone(),
                idempotency_key: None,
            };
            let plan =
                Plan::build(&ctx, &root.join("managed")).map_err(|error| error.to_string())?;
            fs::write(
                root.join("stream.ndjson"),
                rows_tpl.replace(SESSION, &plan.session),
            )
            .unwrap();
            fs::write(
                root.join("export.json"),
                exported().replace(SESSION, &plan.session),
            )
            .unwrap();
            invoke(plan, &ctx, None, None, emit).map_err(|error| error.to_string())
        },
    )
}

#[test]
fn bound_word_opencode() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let bin = executable(
        root,
        "fake-opencode",
        "#!/bin/sh\nset -eu\nif [ \"$1\" = session ]; then cat export.json; exit 0; fi\ncat stream.ndjson\n",
    );
    let (rows, err_row) = opencode_bound_fixtures();
    let (plain, _) = drive_opencode(root, &bin, &rows, &[]);
    assert_eq!(
        plain.steps(),
        [
            Step::TurnStarted,
            Step::SeatTurn,
            Step::TurnCompleted,
            Step::HarnessStarted,
            Step::Transcript,
        ]
    );
    let plain_meta = plain.meta.as_ref().unwrap();
    assert_eq!(plain_meta["input_tokens"], 110);
    assert_eq!(plain_meta["output_tokens"], 25);
    assert_eq!(plain.answer, Some(json!("private answer")));

    let terms = [
        "type",
        "step_start",
        "text",
        "reasoning",
        "tool_use",
        "step_finish",
        "error",
        "sessionID",
        "part",
        "tool",
        "state",
        "status",
        "completed",
        "reason",
        "stop",
        "messageID",
        "tokens",
        "input",
        "output",
        "cache",
        "read",
        "write",
        "cost",
        "provider.api",
        "high",
        QWEN,
        "private",
    ];
    let masked_address = TurnError::MaskedAddress.to_string();
    for word in bound_words(&terms) {
        let (driven, bound) = drive_opencode(root, &bin, &rows, &[("S", word)]);
        let (refused, ref_bound) = drive_opencode(root, &bin, &err_row, &[("S", word)]);
        let masked_steps: Option<&[Step]> = (word == "step")
            .then_some(&[Step::TurnStarted, Step::SeatTurn, Step::TurnCompleted][..]);
        assert_seat_bound_word_outcome(&BoundWordCheck {
            kind: AdapterKind::Opencode,
            plain: &plain,
            driven: &driven,
            bound: &bound,
            refused: &refused,
            ref_bound: &ref_bound,
            masked_steps,
            masked_address: &masked_address,
            answer: "private answer",
            word,
        });
    }
}
