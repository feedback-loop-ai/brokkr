use super::*;

fn words(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_string()).collect()
}

/// Every valid decision 0009 spelling — with or without the single `--`
/// separator behind `<kind>`, with any engine token, and with known or
/// unknown driver kinds — yields its exact `(kind, tail)`.
#[test]
fn parses_valid_decision_0009_spellings_and_strips_at_most_one_separator() {
    let cases: &[(&[&str], &str, &[&str])] = &[
        (&["{brokkr}", "driver", "claude"], "claude", &[]),
        (&["{brokkr}", "driver", "claude", "--"], "claude", &[]),
        (
            &["/abs/brokkr", "driver", "claude", "--", "--model", "opus"],
            "claude",
            &["--model", "opus"],
        ),
        (
            &["brokkr", "driver", "claude", "--model", "opus"],
            "claude",
            &["--model", "opus"],
        ),
        (
            &["brokkr", "driver", "claude", "--", "--", "y"],
            "claude",
            &["--", "y"],
        ),
        (&["brokkr", "driver", "dsh", "--", "--"], "dsh", &["--"]),
        (
            &["brokkr", "driver", "dsh", "--", "--", "--model", "p/m"],
            "dsh",
            &["--", "--model", "p/m"],
        ),
        (
            &["{brokkr}", "driver", "exec", "--", "bash", "script.sh"],
            "exec",
            &["bash", "script.sh"],
        ),
        (
            &["brokkr", "driver", "claude", "--help"],
            "claude",
            &["--help"],
        ),
        (
            &["brokkr", "driver", "unknown", "--", "--flag"],
            "unknown",
            &["--flag"],
        ),
        (
            &["brokkr", "driver", "unknown", "--flag"],
            "unknown",
            &["--flag"],
        ),
    ];
    for (argv, expected_kind, expected_tail) in cases {
        let owned = words(argv);
        let tail = words(expected_tail);
        assert_eq!(
            DriverDispatch::parse(&owned),
            DriverDispatch::Driver {
                kind: expected_kind,
                tail: tail.as_slice(),
            },
            "{argv:?}"
        );
    }
}

/// An escape `--` directly behind `driver` sits in the `<kind>` slot
/// (`Driver { kind: "--", ... }`), matching `brokkr-runtime::argv::Dispatch::of`
/// and `#1549`'s driver-dispatch refusal, while short or non-driver argvs
/// parse as `Raw`.
#[test]
fn reads_positional_kind_slot_and_raw_for_short_or_non_driver_commands() {
    let owned = words(&["{brokkr}", "driver", "--", "claude", "--model", "opus"]);
    assert_eq!(
        DriverDispatch::parse(&owned),
        DriverDispatch::Driver {
            kind: "--",
            tail: &words(&["claude", "--model", "opus"]),
        }
    );

    let raw_cases: &[&[&str]] = &[
        &["brokkr", "driver"],
        &["brokkr", "run", "claude"],
        &["brokkr", "--", "driver", "claude"],
        &["brokkr"],
        &["--verbose"],
        &[],
    ];
    for argv in raw_cases {
        let owned = words(argv);
        assert_eq!(
            DriverDispatch::parse(&owned),
            DriverDispatch::Raw,
            "{argv:?}"
        );
    }
}

#[test]
fn only_pi_and_opencode_on_the_exact_ultra_routes_require_boxed_hands() {
    let pi = words(&["brokkr", "driver", "pi", "--"]);
    let other = words(&["brokkr", "driver", "codex", "--"]);
    let raw = words(&["pi"]);
    let opencode = words(&["brokkr", "driver", "opencode", "--"]);
    for (argv, pin, route) in [
        (
            &pi,
            "google-ai-ultra/gemini-4-neon",
            Some(BoxedRoute::PiUltra),
        ),
        (&pi, "google-ai-ultra/custom", Some(BoxedRoute::PiUltra)),
        (&pi, "google-ai-ultra-test/gemini-4-neon", None),
        (&pi, "google-ai-ultra", None),
        (&pi, "google-ai-plan/gemini-4-neon", None),
        (&pi, "deepseek/deepseek-flash", None),
        (
            &opencode,
            "google-ai-plan/gemini-4-neon",
            Some(BoxedRoute::OpencodeUltra),
        ),
        (
            &opencode,
            "google-ai-plan/gemini-helium",
            Some(BoxedRoute::OpencodeUltra),
        ),
        (&opencode, "google-ai-plan-test/gemini-4-neon", None),
        (&opencode, "google-ai-plan", None),
        (&opencode, "google-ai-ultra/gemini-4-neon", None),
        (&opencode, "deepseek/deepseek-flash", None),
        (&other, "google-ai-ultra/gemini-4-neon", None),
        (&other, "google-ai-plan/gemini-4-neon", None),
        (&raw, "google-ai-ultra/gemini-4-neon", None),
        (&raw, "google-ai-plan/gemini-4-neon", None),
    ] {
        let dispatch = DriverDispatch::parse(argv);
        assert_eq!(dispatch.boxed_hands_route(pin), route);
        assert_eq!(dispatch.requires_boxed_hands(pin), route.is_some());
    }
    assert_eq!(BoxedRoute::PiUltra.refusal(), super::super::PI_ULTRA_BOXING);
    assert_eq!(
        BoxedRoute::OpencodeUltra.refusal(),
        super::super::OPENCODE_ULTRA_BOXING
    );
}

#[test]
fn only_opencode_spells_its_model_pin_on_a_short_flag() {
    let opencode = words(&["brokkr", "driver", "opencode", "--"]);
    let pi = words(&["brokkr", "driver", "pi", "--"]);
    let raw = words(&["opencode"]);
    assert_eq!(
        DriverDispatch::parse(&opencode).model_pin_flag(),
        Some("-m")
    );
    assert_eq!(DriverDispatch::parse(&pi).model_pin_flag(), None);
    assert_eq!(DriverDispatch::parse(&raw).model_pin_flag(), None);
}
