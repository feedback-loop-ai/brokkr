use std::fs;
use std::path::Path;

use serde_json::json;

use super::*;
use crate::adapters::escapes::without_ansi;
use crate::adapters::step::Step;
use crate::adapters::tests::{
    assert_masked_text, assert_seat_refusal_guarded, assert_seat_wire_guarded, bound_words,
    drive_seat, Driven,
};

fn drive_muse(
    root: &Path,
    bin: &Path,
    grants: Vec<gate::Grant>,
    secrets: &[(&str, &str)],
) -> (Driven, Vec<secret::BoundSecret>) {
    let extra = strings(&[MODEL_FLAG, PIN, EFFORT_FLAG, "low", gate::GRANTS_FLAG, "ls"]);
    let seat = SeatArgv::parse_for(AdapterKind::Muse, &extra);
    let input = json!({"workdir": root, "scratch_dir": root.join("scratch")});
    drive_seat(AdapterKind::Muse, root, secrets, |prompt, secrets, emit| {
        let mut ctx = launch_ctx(bin.to_str().unwrap(), &seat, root.to_str().unwrap(), &input);
        ctx.prompt = prompt;
        ctx.secrets = secrets.clone();
        let plan = stage_test_plan(&ctx, root, grants);
        let mut probe = ProbeAnswer::new(false);
        let mut stage = |_: &str| unreachable!();
        let mut run = DriverRun::new(&mut probe, emit, &mut stage);
        MuseDriver
            .execute(Launch::Ready(Box::new(plan)), &ctx, &mut run)
            .map_err(|error| error.to_string())
    })
}

#[test]
fn bound_word_muse() {
    let ok_dir = tempfile::tempdir().unwrap();
    let ok_bin = stage_muse_fixture(ok_dir.path());
    let err_dir = tempfile::tempdir().unwrap();
    let err_bin = stage_muse_fixture(err_dir.path());
    fs::write(err_dir.path().join("fail400"), "").unwrap();

    let grant = || vec![gate::Grant::parse("ls").unwrap()];
    let (plain, _) = drive_muse(ok_dir.path(), &ok_bin, grant(), &[]);
    let plain_answer = plain.answer.as_ref().unwrap()["text"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(plain_answer.contains("note.txt"));
    assert_eq!(plain.steps(), [Step::TurnCompleted]);

    let terms = [
        "schema_version",
        "session_id",
        "payload",
        "event",
        "kind",
        "type",
        "configured",
        "completed",
        "failed",
        "terminal",
        "status",
        "usage",
        "details",
        "phase",
        "stream_succeeded",
        "facets",
        "detail",
        "response_id",
        "tool",
        "text",
        "call_id",
        "completed_calls",
        "models",
        "http_status",
        "error",
        "none",
        PIN,
        "note.txt",
    ];
    for word in bound_words(&terms) {
        let (driven, bound) = drive_muse(ok_dir.path(), &ok_bin, grant(), &[("S", word)]);
        assert_seat_wire_guarded(AdapterKind::Muse, &plain, &driven, &bound, word);
        let answer = driven.answer.as_ref().unwrap()["text"].as_str().unwrap();
        assert_masked_text(answer, &without_ansi(&plain_answer), &bound, word);

        let (refused, ref_bound) = drive_muse(err_dir.path(), &err_bin, Vec::new(), &[("S", word)]);
        assert_seat_refusal_guarded(&refused, &ref_bound, RefusalClass::Other, Some(400), word);
    }
}
