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

/// Every non-driver command, missing kind, empty kind, option token in the
/// kind slot, and the `#1481` divergence case where `--` precedes `<kind>`
/// parses as `Raw`.
#[test]
fn refuses_escape_before_kind_missing_kind_options_and_non_driver_commands() {
    let raw_cases: &[&[&str]] = &[
        // The #1481 divergence cases: `--` precedes `<kind>`.
        &["{brokkr}", "driver", "--", "claude", "--model", "opus"],
        &["brokkr", "driver", "--", "claude", "--", "--model", "opus"],
        &["brokkr", "driver", "--", "exec", "true"],
        &["brokkr", "driver", "--", "unknown"],
        &["brokkr", "driver", "--"],
        // Option tokens in the `<kind>` slot.
        &["brokkr", "driver", "--help"],
        &["brokkr", "driver", "-h"],
        &["brokkr", "driver", "--help", "claude"],
        &["brokkr", "driver", "--foo", "claude"],
        &["brokkr", "driver", "-x"],
        &["brokkr", "driver", "-"],
        // Empty string in the `<kind>` slot.
        &["brokkr", "driver", ""],
        // Missing `<kind>` and non-driver commands.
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
