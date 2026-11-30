//! The unanimous panel invocation shared by terminal and storage tests.
use super::tests::{driver_command, engine, member, panel_input, run_panel, single_body};
use super::*;

/// The bound of a member that must join: room for a loaded, instrumented
/// host, where 2 s once expired before a success joined (#1400). A member
/// that joins returns at once, so a quiet host pays nothing for it.
const JOINS: u64 = 30;

pub(super) fn unanimous(
    engine: &mut Engine,
    at: PanelAt<'_>,
    members: &[PanelMember],
    input: &Value,
    seconds: u64,
) -> Result<(), EngineError> {
    run_panel(
        &mut *engine,
        &at,
        members,
        Aggregate::UnanimousPass,
        input,
        seconds,
        &Selection::new(),
    )
}

#[test]
fn panel_execution_covers_spawn_failure_indeterminate_and_success_joins() {
    crate::engine::tests::own_engine!();
    let (_dir, mut failed) = engine(single_body(vec!["driver".into()]));
    unanimous(
        &mut failed,
        PanelAt::new("failed-effect", "failed-attempt", "work", false),
        &[member("missing", vec!["missing-driver".into()])],
        &panel_input(&["missing"]),
        JOINS,
    )
    .unwrap();
    journal_holds(&failed, |event| {
        event.event_type == EventType::EffectFailed
            && event.payload["error"]
                .as_str()
                .unwrap()
                .contains("did not spawn")
    });

    let indeterminate_command = driver_command(
        "lost-effect",
        "lost-attempt",
        AttemptOutcome::Indeterminate {
            reason: "lost".into(),
        },
    );
    let (_dir, mut lost) = engine(single_body(vec!["driver".into()]));
    // The lost member keeps a short bound: it must be able to expire.
    unanimous(
        &mut lost,
        PanelAt::new("lost-effect", "lost-attempt", "work", false),
        &[member("lost", indeterminate_command)],
        &panel_input(&["lost"]),
        2,
    )
    .unwrap();
    journal_holds(&lost, |event| {
        event.event_type == EventType::EffectIndeterminate
    });

    let success_command = driver_command(
        "ok-effect",
        "ok-attempt",
        AttemptOutcome::Succeeded {
            result: json!({"result":"pass"}),
        },
    );
    let (_dir, mut succeeded) = engine(single_body(vec!["driver".into()]));
    unanimous(
        &mut succeeded,
        PanelAt::new("ok-effect", "ok-attempt", "work", false),
        &[member("ok", success_command)],
        &panel_input(&["ok"]),
        JOINS,
    )
    .unwrap();
    journal_holds(&succeeded, |event| {
        event.event_type == EventType::EffectSucceeded
    });
}

/// Assert that `engine`'s run journaled an event `holds` accepts, and name
/// the event types it held, in order, when it did not.
fn journal_holds(engine: &Engine, holds: impl Fn(&EventEnvelope) -> bool) {
    let events = engine.store.load(&engine.run_id).unwrap();
    let types = events
        .iter()
        .map(|event| event.event_type.as_str())
        .collect::<Vec<_>>();
    assert!(events.iter().any(holds), "the journal held {types:?}");
}

/// Decision 0103 ruling 1(a): a panel drives each member as its own
/// invocation, so each report carries its own typed refusal, with its own
/// provider and route — never one report's refusal standing for the panel.
#[test]
fn a_panels_members_each_carry_their_own_refusal() {
    let (_dir, mut engine) =
        crate::engine::tests::engine(crate::engine::tests::single_body(vec!["unused".into()]));
    let members = [
        crate::engine::tests::member("first", refusal_command("claude", Some("anthropic"))),
        crate::engine::tests::member("second", refusal_command("codex", Some("openai"))),
    ];
    let input = crate::engine::tests::panel_input(&["first", "second"]);
    let runs = engine.member_runs(
        AttemptIds {
            effect: "effect",
            attempt: "attempt",
        },
        "work",
        &members,
        &input["members"],
        &input,
        &input["context"],
        &Selection::new(),
        "",
        false,
    );
    let (reports, _) = engine
        .run_panel(
            "effect",
            "attempt",
            &runs,
            std::time::Duration::from_secs(5),
            "",
        )
        .unwrap();
    assert_eq!(reports.len(), 2, "{reports:?}");
    let refusal = |at: usize| {
        reports[at]
            .1
            .refusal
            .as_ref()
            .unwrap_or_else(|| panic!("member {at} carries no refusal: {reports:?}"))
    };
    assert_eq!(refusal(0).provider(), "claude");
    assert_eq!(refusal(0).route(), Some("anthropic"));
    assert_eq!(refusal(1).provider(), "codex");
    assert_eq!(refusal(1).route(), Some("openai"));
    assert!(reports.iter().all(|(_, report)| !report.accepted));
}

fn refusal_command(provider: &str, route: Option<&str>) -> Vec<String> {
    let capabilities = serde_json::json!({
        "proto": brokkr_protocol::PROTO, "msg_id": "c", "type": "capabilities",
        "driver": "test", "version": "1", "supports": []
    });
    let result = serde_json::json!({
        "proto": brokkr_protocol::PROTO, "msg_id": "r", "type": "result",
        "effect_id": "effect", "attempt_id": "attempt", "status": "failed",
        "refusal": {
            "class": "rate_limit", "provider": provider, "route": route,
            "words": format!("rate_limit: {provider}")
        }
    });
    vec![
        "sh".into(),
        "-c".into(),
        format!(
            "read -r line; printf '%s\\n' '{capabilities}'; read -r line; printf '%s\\n' '{result}'"
        ),
    ]
}
