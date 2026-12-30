use super::{events::History, Error, Turn};
use crate::drivers::muse::tests::{recording, PIN};
use serde_json::{json, Value};

pub(in super::super) fn projection(change: impl FnOnce(&mut Vec<Value>)) -> Result<Turn, Error> {
    let mut frames: Vec<Value> = recording("cap-l3-msp-admitted-untrusted-hostile-cold.wire.jsonl")
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap()["msg"].take())
        .collect();
    let command = &frames[8]["params"];
    let session = command["sessionId"].as_str().unwrap().parse().unwrap();
    let id = command["commandId"].as_str().unwrap().to_string();
    change(&mut frames);
    let mut stream = frames.into_iter().skip(11);
    Turn::read(
        || {
            Ok(stream
                .next()
                .ok_or(Error::MissingTerminal)?
                .to_string()
                .into_bytes())
        },
        session,
        id,
        PIN,
    )
}

#[test]
fn inline_history_preserves_first_appearance_across_revisions() {
    let visit = projection(|_| {}).unwrap().visit(None);
    let warm = recording("cap-l3-msp-admitted-untrusted-hostile-rejoin.wire.jsonl");
    let reply: Value = serde_json::from_str(warm.lines().nth(5).unwrap()).unwrap();
    let mut history = reply["msg"]["result"]["history"].clone();
    let verify = |value: &Value| {
        let history: History = serde_json::from_value(value.clone()).unwrap();
        history.verify(&visit, 1)
    };
    verify(&history).unwrap();
    history["items"].as_array_mut().unwrap().swap(0, 3);
    assert!(matches!(verify(&history), Err(Error::Continuity)));
}

#[test]
fn boxed_notices_distinguish_bad_calls_children_pins_and_failed_turns() {
    assert!(matches!(
        projection(|f| f[18]["params"]["item"]["tool"] = json!("muse.bash")),
        Err(Error::Msp)
    ));
    assert!(matches!(
        projection(|f| f[28]["params"]["item"]["reminderAgentId"] = json!("other")),
        Err(Error::Hidden)
    ));
    assert!(matches!(
        projection(|f| f[15]["params"]["modelId"] = json!("different")),
        Err(Error::Model { expected, served }) if expected == PIN && served == "different"
    ));
    for method in ["turn/failed", "turn/cancelled"] {
        assert!(matches!(
            projection(|f| f[31]["method"] = json!(method)),
            Err(Error::TurnFailed)
        ));
    }
}
