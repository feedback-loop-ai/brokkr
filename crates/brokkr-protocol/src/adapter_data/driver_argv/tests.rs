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
fn only_pi_on_the_exact_ultra_route_requires_boxed_hands() {
    let pi = words(&["brokkr", "driver", "pi", "--"]);
    let other = words(&["brokkr", "driver", "codex", "--"]);
    let raw = words(&["pi"]);
    for (argv, pin, boxed) in [
        (&pi, "google-ai-ultra/gemini-4-neon", true),
        (&pi, "google-ai-ultra/custom", true),
        (&pi, "google-ai-ultra-test/gemini-4-neon", false),
        (&pi, "google-ai-ultra", false),
        (&pi, "deepseek/deepseek-flash", false),
        (&other, "google-ai-ultra/gemini-4-neon", false),
        (&raw, "google-ai-ultra/gemini-4-neon", false),
    ] {
        assert_eq!(DriverDispatch::parse(argv).requires_boxed_hands(pin), boxed);
    }
}
