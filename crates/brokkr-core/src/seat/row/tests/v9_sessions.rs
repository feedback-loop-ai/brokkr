use super::*;

#[test]
fn an_opener_without_an_id_advances_the_session_without_erasing_its_id() {
    let (asked, request, _) = asks("");
    let events = journals::journal(vec![
        (asked, request),
        journals::checkpoint(
            "fx",
            "a",
            json!({"step": "session-started", "session_id": "session-1"}),
        ),
        journals::checkpoint("fx", "a", json!({"step": "session-started"})),
    ]);
    let account = Account::whole("run", &events);
    let session = account.seats().iter().find_map(|row| row.session.as_ref());
    assert_eq!(
        session.map(|(seq, state)| (*seq, state.id.as_deref())),
        Some((3, Some("session-1")))
    );
}

fn panel_reopen(provenance: serde_json::Value, sited: bool) -> Account {
    let turn = || {
        journals::checkpoint(
            "fx",
            "a",
            json!({"member": "reviewer", "step": "seat-turn", "turn": 1, "input_tokens": 13}),
        )
    };
    let (asked, request, _) = asks("");
    let mut events = journals::journal(vec![
        (asked, request),
        (
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a",
            "provenance": [{"member": "reviewer", "provider": "anthropic"}]}),
        ),
        turn(),
        (
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a",
            "provenance": [provenance]}),
        ),
        turn(),
    ]);
    if !sited {
        events[3].recorded_at = "missing stamp".into();
    }
    Account::whole("run", &events)
}

#[test]
fn a_panel_reopen_separates_existing_members_without_a_new_site() {
    for (sited, member, provider, reviewer_site, other_sites) in [
        (false, "reviewer", Some("anthropic"), false, vec![]),
        (true, "reviewer", None, false, vec![]),
        (true, "other", Some("anthropic"), false, vec![Some(1)]),
        (true, "reviewer", Some("anthropic"), true, vec![]),
    ] {
        let account = panel_reopen(json!({"member": member, "provider": provider}), sited);
        let rows = account.seats();
        let reviewer: Vec<_> = rows
            .iter()
            .filter(|row| row.member == named("reviewer"))
            .collect();
        let openings: Vec<_> = reviewer
            .iter()
            .map(|row| (row.site, row.opening.is_some()))
            .collect();
        let second = if reviewer_site {
            (Some(1), false)
        } else {
            (None, true)
        };
        assert_eq!(
            openings,
            [(Some(0), false), second],
            "sited={sited}, {member}, {provider:?}"
        );
        for row in reviewer {
            assert_eq!(
                row.metered
                    .as_deref()
                    .and_then(Meter::usage)
                    .and_then(|usage| usage.input_tokens),
                Some(13)
            );
        }
        let other: Vec<_> = rows
            .iter()
            .filter(|row| row.member == named("other"))
            .map(|row| row.site)
            .collect();
        assert_eq!(other, other_sites);
    }
}
