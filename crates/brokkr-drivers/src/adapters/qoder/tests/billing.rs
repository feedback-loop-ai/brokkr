//! Qoder's credits, billed requests and context usage ratio folded into its
//! turns and its session record (decision 0179).

use super::*;

/// One assistant row of the message `id`, its text `text`, stating `usage`.
fn said(id: &str, text: &str, usage: Value) -> Value {
    json!({"type": "assistant", "message": {"id": id, "model": "fast", "usage": usage,
           "content": [{"type": "text", "text": text}]}})
}

/// A billed request's usage.
fn bill(request: &str, credits: f64) -> Value {
    json!({"request_id": request, "credits": credits, "billable": true})
}

/// A result billing `total` over the `models` it names.
fn billing(total: f64, models: Value) -> Value {
    json!({"type": "result", "num_turns": 1, "total_credits": total, "modelUsage": models})
}

/// `rows` behind the recorded init, folded by a cold launch or, `warm`, by
/// one that rejoined init's own session.
fn folded(rows: &[Value], warm: bool) -> (Vec<Value>, Value) {
    let init = init();
    let session: Value = serde_json::from_str(&init).unwrap();
    let id = session["session_id"].as_str().unwrap();
    let mut fold = QoderFold::new_kept(&pin("Fast"), &Hands::Native, id, warm);
    let (mut told, mut meta) = (Vec::new(), Map::new());
    let mut transcript = Transcript::resolve(TranscriptKind::None).unwrap();
    for line in std::iter::once(init).chain(rows.iter().map(Value::to_string)) {
        let mut emit = |row: &Emitted| told.push(row.row.clone());
        let read = fold.read(line.as_bytes(), &[], &mut meta, &mut transcript, &mut emit);
        assert!(matches!(read, Ok(None)), "{line}");
    }
    (told, Value::Object(meta))
}

/// Each request of a recorded turn is charged on one row, and the session
/// record states what Qoder's own result does.
#[test]
fn a_recorded_tools_turn_charges_each_request_to_one_row_and_sums_them() {
    let folded = fold(TOOLS_TURN, "Fast");
    let charges: Vec<(&Value, &Value)> = folded
        .rows
        .iter()
        .filter(|row| row.get("credits").is_some())
        .map(|row| (&row["turn"], &row["credits"]))
        .collect();
    let recorded: Vec<Value> = TOOLS_TURN
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .filter_map(|row: Value| row.pointer("/message/usage/credits").cloned())
        .collect();
    assert_eq!(recorded.len(), 3);
    assert_eq!(
        json!(charges),
        json!([[1, recorded[0]], [2, recorded[1]], [3, recorded[2]]])
    );
    let meta = &folded.session_meta;
    assert_eq!(meta["total_credits"], 0.08857585714285715);
    assert_eq!(meta["billed_requests"], 3);
    assert_eq!(meta["context_usage_ratio"], 0.03432);
    assert_eq!(
        meta["model_usage"],
        json!({"fast": {"credits": 0.08857585714285715}})
    );
}

/// A row of two tool calls folds to two checkpoints; its one request's
/// charge rides the first alone.
#[test]
fn a_request_is_charged_to_the_first_checkpoint_of_its_row() {
    let call = |id: &str| {
        json!({"type": "tool_use", "id": id, "name": "Read",
                                 "input": {"file_path": "a.rs"}})
    };
    let mut row = said("m1", "", bill("r1", 0.5));
    row["message"]["content"] = json!([call("c1"), call("c2")]);
    let (told, _) = folded(&[row], false);
    let charged: Vec<Option<&Value>> = told.iter().map(|row| row.get("credits")).collect();
    assert_eq!(charged, [Some(&json!(0.5)), None]);
}

/// A request stated twice is charged once, and one without an id each time.
#[test]
fn a_request_is_charged_once_by_its_id() {
    let unnamed = json!({"credits": 0.25, "billable": true});
    let rows = [
        said("m1", "a", bill("r1", 1.0)),
        said("m1", "b", bill("r1", 1.0)),
        said("m2", "c", unnamed.clone()),
        said("m3", "d", unnamed),
    ];
    let (told, meta) = folded(&rows, false);
    let charges: Vec<Option<f64>> = told.iter().map(|row| row["credits"].as_f64()).collect();
    assert_eq!(charges, [Some(1.0), None, Some(0.25), Some(0.25)]);
    assert_eq!(meta["total_credits"], 1.5);
    assert_eq!(meta["billed_requests"], 3);
}

/// A request Qoder did not bill is no spend, whatever it would have cost;
/// one it says nothing of billing keeps its credits and counts as none; and
/// a discount is shown by the price before it.
#[test]
fn what_was_not_billed_is_not_spent() {
    let free = json!({"request_id": "r1", "credits": 0.5, "original_credits": 0.75,
                      "billable": false, "context_usage_ratio": 1.0});
    let unsaid = json!({"request_id": "r2", "credits": 0.25, "context_usage_ratio": 1.5});
    let (told, meta) = folded(&[said("m1", "a", free), said("m2", "b", unsaid)], false);
    let mut first = turn(1, "Fast");
    first["original_credits"] = json!(0.75);
    first["context_usage_ratio"] = json!(1.0);
    let mut second = turn(2, "Fast");
    second["credits"] = json!(0.25);
    assert_eq!(told, [first, second]);
    // A ratio past the whole window is no share of it: the last one stands.
    assert_eq!(
        meta,
        json!({"model": "Fast", "num_turns": 2, "total_credits": 0.25,
               "context_usage_ratio": 1.0, "model_usage": {"fast": {"credits": 0.25}}})
    );
}

/// A billed row with no work in it folds to no turn, and is still spent.
#[test]
fn a_billed_row_without_work_is_spent_and_is_no_turn() {
    let (told, meta) = folded(&[said("m1", " ", bill("r1", 0.5))], false);
    assert_eq!(told, Vec::<Value>::new());
    assert_eq!(
        meta,
        json!({"model": "Fast", "total_credits": 0.5, "billed_requests": 1,
               "model_usage": {"fast": {"credits": 0.5}}})
    );
}

/// A cold session's own total stands where it covers the rows, a request no
/// row was written for included; a rejoined one's is never read, since what
/// it covers is not measured; and a total below the rows' sum is not one.
#[test]
fn a_session_total_stands_only_where_it_covers_this_turn() {
    let models = json!({"fast": {"credits": 1.0}, "qmodel_latest": {"credits": 0.5}});
    let own = json!({"fast": {"credits": 1.0}});
    for (warm, total, spent, by_model) in [
        (false, 1.5, 1.5, &models),
        (true, 1.5, 1.0, &own),
        (false, 0.5, 1.0, &own),
        (false, 0.9999999999, 0.9999999999, &models),
    ] {
        let rows = [
            said("m1", "a", bill("r1", 1.0)),
            billing(total, models.clone()),
        ];
        let (_, meta) = folded(&rows, warm);
        assert_eq!(meta["total_credits"], spent, "{warm} {total}");
        assert_eq!(&meta["model_usage"], by_model, "{warm} {total}");
        assert_eq!(meta["billed_requests"], 1);
    }
}

/// Only a plain code is named, within the contract's sixteen; the credits a
/// breakdown leaves out still stand in the total. A model's other figures
/// stay beside its credits.
#[test]
fn a_breakdown_names_plain_codes_within_its_bound() {
    let mut odd = said("m1", "a", bill("r1", 0.5));
    odd["message"]["model"] = json!("not a code");
    let (_, meta) = folded(&[odd], false);
    assert_eq!(meta["total_credits"], 0.5);
    assert_eq!(meta.get("model_usage"), None);

    let named = |count: usize| {
        let models = (0..count).map(|at| (format!("m{at}"), json!({"credits": 0.5})));
        let mut models: Map<String, Value> = models.collect();
        models.insert("not a code".into(), json!({"credits": 0.5}));
        models.insert("free".into(), json!({"credits": 0}));
        let (_, meta) = folded(&[billing(20.0, Value::Object(models))], false);
        assert_eq!(meta["total_credits"], 20.0);
        let named = meta.get("model_usage").and_then(Value::as_object);
        named.map(Map::len)
    };
    assert_eq!(named(16), Some(16));
    assert_eq!(named(17), None);

    let metered = json!({"fast": {"credits": 0.5, "inputTokens": 7, "outputTokens": 3,
                                  "cacheReadInputTokens": 0, "cacheCreationInputTokens": 0,
                                  "costUSD": 0}});
    let (_, meta) = folded(&[billing(0.5, metered)], false);
    assert_eq!(
        meta["model_usage"],
        json!({"fast": {"credits": 0.5, "input_tokens": 7, "output_tokens": 3}})
    );
}

/// The spend a result carries is the driver's own fold of it: a figure the
/// seat wrote into its result file is replaced, or taken out where the
/// stream reported none.
#[test]
fn a_seat_cannot_write_its_own_spend_into_its_result() {
    let forged = json!({"result": "complete", "total_credits": 9.0, "billed_requests": 9,
                        "context_usage_ratio": 0.9, "model_usage": {"fast": {"credits": 9.0}}});
    let applied = |record: Value| {
        let mut result = forged.as_object().unwrap().clone();
        let record = record.as_object().unwrap();
        super::super::super::result_record::apply(AdapterKind::Qoder, &mut result, record);
        Value::Object(result)
    };
    assert_eq!(applied(json!({})), json!({"result": "complete"}));
    let spent = json!({"total_credits": 0.5, "billed_requests": 1, "context_usage_ratio": 0.1,
                       "model_usage": {"fast": {"credits": 0.5}}});
    let mut carried = spent.clone();
    carried["result"] = json!("complete");
    assert_eq!(applied(spent), carried);
}
