use super::*;
use serde_json::json;

fn probe() -> Option<Probe> {
    Some(Probe)
}

/// One of each engine message, with every optional field present.
fn engine_messages() -> Vec<EngineMessage> {
    vec![
        EngineMessage::Hello {
            engine_version: "0.1.0".into(),
        },
        EngineMessage::Start {
            effect_id: "effect".into(),
            attempt_id: "attempt".into(),
            seat: "seat".into(),
            input: json!({"prompt": "go"}),
            probe: probe(),
            idempotency_key: None,
        },
        EngineMessage::Resume {
            effect_id: "effect".into(),
            attempt_id: "attempt".into(),
            session_ref: "session".into(),
            idempotency_key: None,
        },
        EngineMessage::Cancel {
            effect_id: "effect".into(),
        },
        EngineMessage::Shutdown,
    ]
}

/// One of each driver message, with every optional field present.
fn driver_messages() -> Vec<DriverMessage> {
    vec![
        DriverMessage::Capabilities {
            driver: "test".into(),
            version: "1".into(),
            supports: vec!["resume".into(), "cancel".into()],
            probe: probe(),
        },
        DriverMessage::Accepted {
            effect_id: "effect".into(),
            attempt_id: "attempt".into(),
            session_ref: Some("session".into()),
            idempotency_key: None,
        },
        DriverMessage::Checkpoint {
            effect_id: "effect".into(),
            attempt_id: "attempt".into(),
            data: json!({"step": 1}),
        },
        DriverMessage::Result {
            effect_id: "effect".into(),
            attempt_id: "attempt".into(),
            status: ResultStatus::Failed,
            result: Some(json!({"partial": true})),
            error: Some("it failed".into()),
            refusal: None,
        },
        DriverMessage::Cancelled {
            effect_id: "effect".into(),
        },
    ]
}

fn wire_of(value: &impl Serialize) -> Value {
    serde_json::to_value(value).unwrap()
}

/// `message` writes the line its `Body` twin writes, and that line reads
/// back as the half and as the `Body`, byte for byte.
fn assert_twin<M>(message: &M)
where
    M: Serialize + serde::de::DeserializeOwned + Clone,
    Body: From<M>,
{
    let line = wire_of(message);
    assert_eq!(line, wire_of(&Body::from(message.clone())), "{line}");
    let read: M = serde_json::from_value(line.clone()).unwrap();
    assert_eq!(wire_of(&read), line);
    let body: Body = serde_json::from_value(line.clone()).unwrap();
    assert_eq!(wire_of(&body), line);
}

#[test]
fn every_engine_message_is_the_line_its_body_twin_writes() {
    engine_messages().iter().for_each(assert_twin);
}

#[test]
fn every_driver_message_is_the_line_its_body_twin_writes() {
    driver_messages().iter().for_each(assert_twin);
}

#[test]
fn the_types_the_halves_carry_are_the_contract_s_ten() {
    let contract: Value = serde_json::from_str(include_str!(
        "../../../../contracts/driver-protocol.v1.schema.json"
    ))
    .unwrap();
    let mut named: Vec<String> = contract["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .map(|reference| {
            let at = reference["$ref"].as_str().unwrap();
            at.trim_start_matches("#/definitions/").to_string()
        })
        .collect();
    let mut carried: Vec<String> = engine_messages()
        .iter()
        .map(wire_of)
        .chain(driver_messages().iter().map(wire_of))
        .map(|line| line["type"].as_str().unwrap().to_string())
        .collect();
    named.sort();
    carried.sort();
    assert_eq!(carried, named);
}

#[test]
fn a_message_of_the_other_direction_is_unknown_to_each_half() {
    for message in driver_messages() {
        let error = serde_json::from_value::<EngineMessage>(wire_of(&message)).unwrap_err();
        assert!(
            error.to_string().starts_with("unknown variant `"),
            "{error}"
        );
        assert!(error
            .to_string()
            .contains("expected one of `hello`, `start`, `resume`, `cancel`, `shutdown`"));
    }
    for message in engine_messages() {
        let error = serde_json::from_value::<DriverMessage>(wire_of(&message)).unwrap_err();
        assert!(
            error.to_string().starts_with("unknown variant `"),
            "{error}"
        );
        assert!(error.to_string().contains(
            "expected one of `capabilities`, `accepted`, `checkpoint`, `result`, `cancelled`"
        ));
    }
}

#[test]
fn a_driver_message_is_admitted_from_its_body_and_an_engine_message_is_handed_back() {
    for message in driver_messages() {
        let admitted = DriverMessage::try_from(Body::from(message.clone())).unwrap();
        assert_eq!(wire_of(&admitted), wire_of(&message));
    }
    for message in engine_messages() {
        let handed_back = DriverMessage::try_from(Body::from(message.clone())).unwrap_err();
        assert_eq!(wire_of(&handed_back), wire_of(&message));
    }
}

#[test]
fn an_accepted_without_a_session_ref_and_a_cancel_stay_on_the_wire() {
    // The operator's ruling of 2026-09-27 on #348: neither is removed.
    let accepted = json!({"type": "accepted", "effect_id": "e", "attempt_id": "a"});
    let read: DriverMessage = serde_json::from_value(accepted).unwrap();
    assert!(matches!(
        read,
        DriverMessage::Accepted {
            session_ref: None,
            ..
        }
    ));
    let cancel: EngineMessage =
        serde_json::from_value(json!({"type": "cancel", "effect_id": "e"})).unwrap();
    assert!(matches!(cancel, EngineMessage::Cancel { .. }));
}

#[test]
fn a_present_refusal_that_cannot_be_read_is_refused_by_name_in_both_readers() {
    let line = json!({
        "type": "result", "effect_id": "e", "attempt_id": "a",
        "status": "failed", "refusal": null
    });
    let half = serde_json::from_value::<DriverMessage>(line.clone()).unwrap_err();
    let body = serde_json::from_value::<Body>(line).unwrap_err();
    assert_eq!(half.to_string(), "driver refusal is not an object");
    assert_eq!(body.to_string(), half.to_string());
}
