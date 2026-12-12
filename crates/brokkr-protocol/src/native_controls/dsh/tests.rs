use serde_json::json;

use super::*;

// The DSH plan fixtures, shared with the drivers' suites.
#[path = "../../../../../tests/support/dsh_plan.rs"]
mod plans;
pub(crate) use plans::denied;

#[test]
fn only_a_complete_consistent_dsh_overlay_composes() {
    use crate::native_controls::compose_for_provider;

    for overlay in [
        vec![],
        vec![Overlay::DshWebSearch(false); 2],
        vec![Overlay::DshWebFetch(true), Overlay::DshWebSearch(false)],
    ] {
        let controls = Controls {
            overlay,
            ..denied()
        };
        assert_eq!(
            compose_for_provider("dsh", &[], &[], &controls),
            Err(unanswered())
        );
    }
    assert_eq!(
        compose_for_provider("exec", &[], &[], &denied()),
        Err(unconsumed("exec", "a DSH overlay"))
    );
}

#[test]
fn an_overlay_with_an_unknown_key_is_refused_at_the_plan_edge() {
    let raw = json!([{"web-search-deepseek": true}]);
    assert_eq!(
        decode(Some(&raw)).unwrap_err().classify(),
        serde_json::error::Category::Data
    );
}

#[test]
fn dsh_native_json_final_serving_shapes_parse_and_refuse_malformed_tails() {
    use super::super::grammar;

    let lead = ["--profile", "headless", "--patch", "/o.yml", "--json"];
    let join = |tail: &[&str]| {
        lead.iter()
            .chain(tail.iter())
            .map(|part| (*part).to_string())
            .collect::<Vec<_>>()
    };
    for (tail, expected_session) in [
        (&["--approval-policy", "never", "fix it"][..], None),
        (
            &[
                "--session-id",
                "session-1",
                "--approval-policy",
                "never",
                "fix it",
            ][..],
            Some("session-1"),
        ),
        (
            &[
                "--session-id",
                "session_test",
                "--approval-policy",
                "never",
                "fix it",
            ][..],
            Some("session_test"),
        ),
    ] {
        let parsed = grammar::parse_final("dsh", &join(tail))
            .expect("a modelled harness")
            .expect("native dsh serving command parses");
        assert_eq!(parsed.overlay.as_deref(), Some("/o.yml"), "{tail:?}");
        assert_eq!(parsed.session.as_deref(), expected_session, "{tail:?}");
        assert_eq!(parsed.prompt.as_deref(), Some("fix it"), "{tail:?}");
    }
    for bad in [
        &["fix it"][..],
        &["--approval-policy", "ask", "fix it"][..],
        &["--approval-mode", "never", "fix it"][..],
        &[
            "--session-id",
            "session!",
            "--approval-policy",
            "never",
            "fix it",
        ][..],
        &[
            "--permission-mode",
            "workspace-write",
            "--approval-policy",
            "never",
            "fix it",
        ][..],
        &[
            "--permission-mode",
            "danger-full-access",
            "--approval-policy",
            "never",
            "fix it",
        ][..],
        &[
            "--session-id",
            "--bad",
            "--approval-policy",
            "never",
            "fix it",
        ][..],
        &[
            "--session-id",
            "_bad",
            "--approval-policy",
            "never",
            "fix it",
        ][..],
    ] {
        let err = grammar::parse_final("dsh", &join(bad))
            .expect("a modelled harness")
            .expect_err("malformed native dsh argv must refuse");
        assert!(
            err.to_string().contains("stands after '--json'"),
            "{bad:?}: {err}"
        );
    }
}

#[test]
fn dsh_final_places_cold_and_legacy_arguments() {
    use super::super::grammar;

    let parse = |words: &[&str]| {
        grammar::parse_final(
            "dsh",
            &words
                .iter()
                .map(|word| (*word).to_string())
                .collect::<Vec<_>>(),
        )
        .unwrap()
    };
    let lead = ["--profile", "headless", "--patch", "/o.yml"];
    let command = |tail: &[&'static str]| [lead.as_slice(), tail].concat();

    for (tail, session) in [
        (&["fix it"][..], None),
        (
            &["--output-format", "stream-json", "--new", "fix it"][..],
            None,
        ),
        (
            &[
                "--output-format",
                "stream-json",
                "--session",
                "session-1",
                "fix it",
            ][..],
            Some("session-1"),
        ),
    ] {
        let placed = parse(&command(tail)).unwrap();
        assert_eq!(
            (
                placed.overlay.as_deref(),
                placed.session.as_deref(),
                placed.prompt.as_deref()
            ),
            (Some("/o.yml"), session, Some("fix it"))
        );
    }

    for (argv, position, token) in [
        (vec!["--wrong"], 0, "--wrong"),
        (vec!["--profile", "headless", "--patch", ""], 3, ""),
        (
            vec!["--profile", "headless", "--patch", "--wrong"],
            3,
            "--wrong",
        ),
        (lead.to_vec(), 4, ""),
        (command(&["--jsonx", "fix it"]), 4, "--jsonx"),
        (command(&["--output-format", "json", "fix it"]), 5, "json"),
        (
            command(&["--output-format", "stream-json", "--wrong", "fix it"]),
            6,
            "--wrong",
        ),
        (
            command(&[
                "--output-format",
                "stream-json",
                "--wrong",
                "session-1",
                "fix it",
            ]),
            6,
            "--wrong",
        ),
        (
            command(&[
                "--output-format",
                "stream-json",
                "--session",
                "session!",
                "fix it",
            ]),
            6,
            "--session",
        ),
    ] {
        let error = parse(&argv).unwrap_err();
        assert_eq!(
            (error.at, error.token.as_str()),
            (position, token),
            "{argv:?}"
        );
    }
}
