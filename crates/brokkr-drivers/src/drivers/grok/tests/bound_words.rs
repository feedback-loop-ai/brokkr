use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::json;

use super::*;
use crate::adapters::tests::{
    assert_masked_text, assert_seat_refusal_guarded, assert_seat_wire_guarded, bound_words,
    drive_seat, Driven,
};
use crate::RefusalClass;

const GATE_SESSION: &str = "01a26aa7-1c00-7da2-81b0-b1cd4d62fe06";

fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, body).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn drive_grok(
    fixture: &LaunchFixture,
    fake_bin: &Path,
    secrets: &[(&str, &str)],
) -> (Driven, Vec<secret::BoundSecret>) {
    let seat = LaunchFixture::pin_seat();
    let input = json!({"scratch_dir": fixture.root.path().join("scratch")});
    drive_seat(
        AdapterKind::Grok,
        &fixture.workdir,
        secrets,
        |prompt, secrets, emit| {
            let mut ctx = launch_ctx(
                fake_bin.to_str().unwrap(),
                &seat,
                fixture.workdir.to_str().unwrap(),
                &input,
            );
            ctx.prompt = prompt;
            ctx.secrets = secrets.clone();
            let plan = Plan::stage(
                &ctx,
                Some(fixture.operator.as_os_str()),
                Path::new("/engine/brokkr"),
            )
            .map_err(|error| error.to_string())?;
            let mut probe = crate::adapters::probe::ProbeAnswer::new(false);
            let mut stage = |_: &str| unreachable!();
            let mut run = crate::drivers::DriverRun::new(&mut probe, emit, &mut stage);
            GrokDriver
                .execute(plan, &ctx, &mut run)
                .map_err(|error| error.to_string())
        },
    )
}

#[test]
fn bound_word_grok() {
    let fixture = LaunchFixture::new();
    let ok_stream = String::from_utf8(record("seat-hook-gate.ndjson")).unwrap();
    let ok_path = fixture.root.path().join("ok.ndjson");
    fs::write(&ok_path, &ok_stream).unwrap();
    let history_line = assistant_history_line(SERVED);
    let ok_bin = write_script(
        fixture.root.path(),
        "fake-grok-ok",
        &format!(
            "#!/bin/sh\nset -eu\nh=\"$HOME/.grok/sessions/ws/{GATE_SESSION}\"\nmkdir -p \"$h\"\nprintf '%s\\n' '{history_line}' > \"$h/chat_history.jsonl\"\ncat '{}'\n",
            ok_path.display()
        ),
    );
    let init_line = ok_stream.lines().next().unwrap();
    let err_stream = format!(
        "{init_line}\n{}\n",
        json!({
            "type": "error",
            "cwd": "/work",
            "message": r#"Internal error: {"http_status":429,"message":"private quota"}"#
        })
    );
    let err_path = fixture.root.path().join("err.ndjson");
    fs::write(&err_path, &err_stream).unwrap();
    let err_bin = write_script(
        fixture.root.path(),
        "fake-grok-err",
        &format!("#!/bin/sh\nset -eu\ncat '{}'\nexit 1\n", err_path.display()),
    );

    let (plain, _) = drive_grok(&fixture, &ok_bin, &[]);
    let plain_steps = plain.steps();
    assert!(plain_steps.contains(&Step::ItemStarted));
    assert!(plain_steps.contains(&Step::ItemCompleted));
    assert_eq!(plain_steps.last(), Some(&Step::TurnCompleted));
    let plain_answer = plain.answer.as_ref().unwrap().as_str().unwrap().to_owned();
    assert!(plain_answer.contains("KIWI"));
    assert_eq!(plain.meta.as_ref().unwrap()["model"], json!(SERVED));

    let terms = [
        "type",
        "system",
        "init",
        "user",
        "thinking",
        "assistant",
        "tool_call",
        "subtype",
        "started",
        "completed",
        "call_id",
        "result",
        "success",
        "is_error",
        "session_id",
        "usage",
        "error",
        "model",
        "http_status",
        "message",
        "none",
        SERVED,
        "KIWI",
        "private",
    ];
    for word in bound_words(&terms) {
        let (driven, bound) = drive_grok(&fixture, &ok_bin, &[("S", word)]);
        assert_seat_wire_guarded(AdapterKind::Grok, &plain, &driven, &bound, word);
        let answer = driven.answer.as_ref().unwrap().as_str().unwrap();
        assert_masked_text(answer, &plain_answer, &bound, word);

        let (refused, ref_bound) = drive_grok(&fixture, &err_bin, &[("S", word)]);
        assert_seat_refusal_guarded(
            &refused,
            &ref_bound,
            RefusalClass::RateLimit,
            Some(429),
            word,
        );
    }
}
