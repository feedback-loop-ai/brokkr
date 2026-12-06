//! A message of the engine's direction on a driver's stdout is out of
//! turn, named by its wire type alone (decision 0132 ruling 2): the
//! engine's reader admits a `DriverMessage`, and each engine message is
//! refused as the type it is.

use super::*;

#[test]
fn an_engine_message_after_start_is_out_of_turn_by_its_wire_type() {
    let cases = [
        (
            Body::Hello {
                engine_version: "1".into(),
            },
            "hello",
        ),
        (
            Body::Start {
                effect_id: "effect".into(),
                attempt_id: "attempt".into(),
                seat: "seat".into(),
                input: serde_json::json!({}),
                probe: None,
                idempotency_key: None,
            },
            "start",
        ),
        (
            Body::Resume {
                effect_id: "effect".into(),
                attempt_id: "attempt".into(),
                session_ref: "session".into(),
                idempotency_key: None,
            },
            "resume",
        ),
        (
            Body::Cancel {
                effect_id: "effect".into(),
            },
            "cancel",
        ),
        (Body::Shutdown, "shutdown"),
    ];
    for (body, name) in cases {
        let script = format!(
            "read -r line; printf '%s\\n' '{}'; read -r line; printf '%s\\n' '{}'",
            capabilities(),
            wire(body)
        );
        assert_eq!(
            run(&script).outcome,
            lost_after_start(&format!("unexpected driver message of type `{name}`")),
            "{name}"
        );
    }
}

#[test]
fn a_second_capabilities_after_start_is_out_of_turn_by_its_wire_type() {
    let script = format!(
        "read -r line; printf '%s\\n' '{0}'; read -r line; printf '%s\\n' '{0}'",
        capabilities()
    );
    assert_eq!(
        run(&script).outcome,
        lost_after_start("unexpected driver message of type `capabilities`")
    );
}
