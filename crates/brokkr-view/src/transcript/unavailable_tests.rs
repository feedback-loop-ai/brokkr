use super::unavailable::{explanation_for, reaped_explanation, status_line, Unavailable};

#[test]
fn all_unavailable_variants_round_trip_and_derive_status_lines() {
    let cases = [
        (
            Unavailable::NoReference,
            "no-reference",
            "no transcript reference was recorded",
        ),
        (
            Unavailable::None,
            "none",
            "the recorded reference is explicitly none",
        ),
        (
            Unavailable::UnsupportedKind,
            "unsupported-kind",
            "the recorded transcript kind is not supported",
        ),
        (
            Unavailable::Unannounced,
            "unannounced",
            "the recorded reference has no locator",
        ),
        (
            Unavailable::MissingHome,
            "missing-home",
            "the recorded reference has no home",
        ),
        (
            Unavailable::InvalidReference,
            "invalid-reference",
            "the recorded reference is not valid for its kind",
        ),
        (
            Unavailable::UnsafePath,
            "unsafe-path",
            "no safe unique transcript source exists below the recorded home",
        ),
        (
            Unavailable::NotFound,
            "not-found",
            "no retained transcript file was found",
        ),
        (
            Unavailable::Reaped,
            "reaped",
            "the kept session files for this transcript were reaped",
        ),
        (
            Unavailable::AmbiguousSource,
            "ambiguous-source",
            "more than one safe transcript source matches the reference",
        ),
        (
            Unavailable::DiscoveryLimit,
            "discovery-limit",
            "the transcript lookup exceeded its entry bound",
        ),
        (
            Unavailable::Unreadable,
            "unreadable",
            "the transcript source could not be read",
        ),
        (
            Unavailable::UnsupportedFormat,
            "unsupported-format",
            "DSH transcript format is not supported",
        ),
        (
            Unavailable::TurnNotRetained,
            "turn-not-retained",
            "the requested turn is outside the retained projection",
        ),
    ];

    for (variant, token, expected_explanation) in cases {
        assert_eq!(variant.as_str(), token);
        let wire = serde_json::to_string(&variant).unwrap();
        assert_eq!(wire, format!("\"{token}\""));
        let decoded: Unavailable = serde_json::from_str(&wire).unwrap();
        assert_eq!(decoded, variant);
        assert_eq!(explanation_for(variant), expected_explanation);

        let line = status_line(variant, expected_explanation);
        if variant == Unavailable::Reaped {
            assert_eq!(line, format!("transcript reaped: {expected_explanation}"));
            assert!(!line.contains("unavailable"));
        } else {
            assert_eq!(
                line,
                format!("transcript unavailable: {token}: {expected_explanation}")
            );
        }
    }

    let stamped = reaped_explanation("2026-12-25T21:00:00Z");
    assert_eq!(
        stamped,
        "the kept session files for this transcript were reaped at 2026-12-25T21:00:00Z"
    );
    assert_eq!(
        status_line(Unavailable::Reaped, &stamped),
        "transcript reaped: the kept session files for this transcript were reaped at 2026-12-25T21:00:00Z"
    );
}
