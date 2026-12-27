use serde_json::{json, Value};

use super::*;
use crate::adapters::tests::{
    assert_seat_bound_word_outcome, bound_words, drive_seat, BoundWordCheck,
};

fn drive_vibe(
    case: &Case,
    bin: &str,
    secrets: &[(&str, &str)],
) -> (crate::adapters::tests::Driven, Vec<BoundSecret>) {
    let seat = SeatArgv::parse_for(
        AdapterKind::Vibe,
        &strings(&["--model", MODEL, "--thinking", "low"]),
    );
    let input = case.input();
    let work = case.root.join("work");
    drive_seat(
        AdapterKind::Vibe,
        &work,
        secrets,
        |prompt, secrets, emit| {
            let mut ctx = launch_ctx(bin, &seat, work.to_str().unwrap(), &input);
            ctx.prompt = prompt;
            ctx.secrets = secrets.clone();
            let plan = VibeDriver
                .plan_launch(&ctx, false)
                .map_err(|error| error.to_string())?;
            crate::adapters::vibe::invoke(plan, &ctx, None, emit).map_err(|error| error.to_string())
        },
    )
}

fn prepare_vibe_cases() -> ((Case, String), (Case, String)) {
    let (ok_case, ok_bin) = prepared(|_| {});
    fs::write(
        ok_case.root.join("stream.tpl"),
        format!(
            "{}\n{}\n{}\n{}\n",
            row("message", Some("user"), "__SESSION__", "hi"),
            row("reasoning", None, "__SESSION__", "private thought"),
            row("effect", None, "__SESSION__", "call"),
            row(
                "message",
                Some("assistant"),
                "__SESSION__",
                "private answer"
            ),
        ),
    )
    .unwrap();
    marker(&ok_case, "no-result");

    let (err_case, err_bin) = prepared_zero_work(
        "infrastructure_failure",
        json!({"code": "429", "message": "private rate limit"}),
    );
    fs::write(err_case.root.join("exit"), "2").unwrap();
    marker(&err_case, "no-result");
    ((ok_case, ok_bin), (err_case, err_bin))
}

#[test]
fn bound_word_vibe() {
    let ((ok_case, ok_bin), (err_case, err_bin)) = prepare_vibe_cases();
    let _env = ok_case.env();
    let (plain, _) = drive_vibe(&ok_case, &ok_bin, &[]);
    assert_eq!(
        plain.steps(),
        [
            Step::TurnStarted,
            Step::SeatTurn,
            Step::HarnessStarted,
            Step::Transcript,
            Step::TurnCompleted,
        ]
    );
    assert_eq!(plain.answer, Some(Value::String("private answer".into())));
    assert_reported_usage(plain.meta.as_ref().unwrap());

    let terms = [
        "type",
        "message",
        "reasoning",
        "effect",
        "role",
        "user",
        "assistant",
        "sessionId",
        "turnId",
        "content",
        "schema_version",
        "vibe_version",
        "outcome",
        "finished",
        "infrastructure_failure",
        "usage",
        "input_tokens",
        "output_tokens",
        "cached_input_tokens",
        "total_tokens",
        "cost_usd",
        "steps",
        "config",
        "active_model",
        "error",
        "code",
        MODEL,
        "private",
    ];
    let masked_address = TurnError::MaskedAddress.to_string();
    for word in bound_words(&terms) {
        let (driven, bound) = drive_vibe(&ok_case, &ok_bin, &[("S", word)]);
        let (refused, ref_bound) = drive_vibe(&err_case, &err_bin, &[("S", word)]);
        let masked_steps: Option<&[Step]> =
            matches!(word, "step" | "vibe").then_some(&[Step::TurnStarted, Step::SeatTurn][..]);
        assert_seat_bound_word_outcome(&BoundWordCheck {
            kind: AdapterKind::Vibe,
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
