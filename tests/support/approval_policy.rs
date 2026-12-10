use serde_json::{json, Value};

pub(crate) fn approval_policy(first: &str, first_result: &str) -> Value {
    let rule = |id, from, result, next, reason| json!({"id": id, "from": from, "result": result, "next": next, "severity": "normal", "reason": reason});
    json!({
        "schema": "forge.phase-machine/v1",
        "phases": [first, "review", "ship", "done"],
        "initial": first,
        "terminal": ["done"],
        "shippable_from": ["ship"],
        "rules": [
            rule("first-review", first, first_result, "review", "advance"),
            rule("review-ship", "review", "clean", "ship", "reviewed"),
            rule("ship-done", "ship", "shipped", "done", "shipped"),
        ]
    })
}
