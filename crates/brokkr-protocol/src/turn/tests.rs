use super::*;

fn sample_turn() -> Turn<'static> {
    Turn {
        effect: "eff-1",
        attempt: "att-1",
        site: "implement",
        feature: "feat",
        input_digest: "digest-1",
    }
}

fn valid_reply() -> Reply {
    Reply {
        accepted: Message::new(Body::Accepted {
            effect_id: "eff-1".into(),
            attempt_id: "att-1".into(),
            session_ref: None,
            idempotency_key: None,
        }),
        result: Message::new(Body::Result {
            effect_id: "eff-1".into(),
            attempt_id: "att-1".into(),
            status: ResultStatus::Succeeded,
            result: Some(json!({"result": "done"})),
            error: None,
            refusal: None,
        }),
        patch: None,
        artifacts: Vec::new(),
    }
}

#[test]
fn admit_refuses_mismatched_result_protocol_when_accepted_matches() {
    let turn = sample_turn();
    let mut reply = valid_reply();
    reply.result.proto = "forge-driver/v0".into();
    assert_eq!(turn.admit(reply).unwrap_err(), Fault::Protocol);

    let mut bad_accepted = valid_reply();
    bad_accepted.accepted.proto = "forge-driver/v0".into();
    assert_eq!(turn.admit(bad_accepted).unwrap_err(), Fault::Protocol);

    let returned = turn.admit(valid_reply()).unwrap();
    assert_eq!(returned.result, "done");
}
