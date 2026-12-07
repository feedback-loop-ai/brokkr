//! Unit tests for harness version token parsing and semantic major-version
//! comparison (#1240).

use super::{
    compare_harness_version, parse_observed_version, recordable_version, VersionCompatibility,
};

#[test]
fn ordering_ranks_same_below_compatible_below_cannot_compare_below_incompatible() {
    assert!(VersionCompatibility::Same < VersionCompatibility::Compatible);
    assert!(VersionCompatibility::Compatible < VersionCompatibility::CannotCompare);
    assert!(VersionCompatibility::CannotCompare < VersionCompatibility::Incompatible);
}

#[test]
fn comparison_answers_all_four_outcomes_and_edges() {
    let cases = [
        // Same: equal comparable tokens (with and without suffix)
        ("2.1.287", "2.1.287", VersionCompatibility::Same),
        ("0.2.1-rc.2", "0.2.1-rc.2", VersionCompatibility::Same),
        ("1.0.0+build.1", "1.0.0+build.1", VersionCompatibility::Same),
        // Same: equal non-empty tokens that are not comparable
        (
            "unpublished: launcher over claude 2.1.287",
            "unpublished: launcher over claude 2.1.287",
            VersionCompatibility::Same,
        ),
        ("1.2.3.4", "1.2.3.4", VersionCompatibility::Same),
        ("v1.2.3", "v1.2.3", VersionCompatibility::Same),
        // Compatible: same major > 0, different minor/patch/suffix
        ("2.1.251", "2.1.287", VersionCompatibility::Compatible),
        ("2.9.0", "2.1.287", VersionCompatibility::Compatible),
        // Compatible: major 0 follows the same rule (no special 0.x rule)
        ("0.164.0", "0.166.0", VersionCompatibility::Compatible),
        ("0.1.5-rc.2", "0.1.5-rc.1", VersionCompatibility::Compatible),
        ("0.1.5-rc.2", "0.2.1-rc.2", VersionCompatibility::Compatible),
        // Compatible: suffix on one side only (equality is whole token)
        ("0.2.1-rc.2", "0.2.1", VersionCompatibility::Compatible),
        ("0.2.1", "0.2.1-rc.2", VersionCompatibility::Compatible),
        ("1.0.0+build.1", "1.0.0", VersionCompatibility::Compatible),
        ("1.0.0", "1.0.0+build.1", VersionCompatibility::Compatible),
        // Incompatible: different major (including 0 vs non-0 and suffixes)
        ("3.0.0", "2.1.287", VersionCompatibility::Incompatible),
        ("1.0.0", "0.164.0", VersionCompatibility::Incompatible),
        ("0.1.0", "1.0.0", VersionCompatibility::Incompatible),
        ("1.0.0-alpha.1", "2.0.0", VersionCompatibility::Incompatible),
        (
            "1.0.0-rc.1",
            "2.0.0-rc.1",
            VersionCompatibility::Incompatible,
        ),
        // CannotCompare: banners (contain whitespace, never comparable directly)
        (
            "2.1.251 (Claude Code)",
            "2.1.287",
            VersionCompatibility::CannotCompare,
        ),
        (
            "codex-cli 0.159.0",
            "0.164.0",
            VersionCompatibility::CannotCompare,
        ),
        // CannotCompare: free text (e.g. lanetally)
        (
            "2.1.287",
            "unpublished: launcher sha256 deadbeef over claude 2.1.287",
            VersionCompatibility::CannotCompare,
        ),
        ("1.0.0", "synthetic", VersionCompatibility::CannotCompare),
        // CannotCompare: empty strings
        ("", "1.0.0", VersionCompatibility::CannotCompare),
        ("1.0.0", "", VersionCompatibility::CannotCompare),
        ("", "", VersionCompatibility::CannotCompare),
        // CannotCompare: non-ASCII digits
        ("١.٢.٣", "1.2.3", VersionCompatibility::CannotCompare),
        ("２.１.０", "2.1.0", VersionCompatibility::CannotCompare),
        ("1.2.3", "١.٢.٣", VersionCompatibility::CannotCompare),
        // CannotCompare: fourth dot-separated component
        ("1.2.3.4", "1.2.3", VersionCompatibility::CannotCompare),
        ("1.2.3", "1.2.3.4", VersionCompatibility::CannotCompare),
        ("1.2.3.4", "2.0.0", VersionCompatibility::CannotCompare),
        // CannotCompare: leading `v`
        ("v1.2.3", "1.2.3", VersionCompatibility::CannotCompare),
        ("1.2.3", "v1.2.3", VersionCompatibility::CannotCompare),
        ("v1.2.3", "2.0.0", VersionCompatibility::CannotCompare),
        // CannotCompare: fewer than three numeric components or empty parts
        ("1", "1.0.0", VersionCompatibility::CannotCompare),
        ("1.2", "1.2.0", VersionCompatibility::CannotCompare),
        ("1..3", "1.0.3", VersionCompatibility::CannotCompare),
        ("1.x.3", "1.0.3", VersionCompatibility::CannotCompare),
        ("1.2.", "1.2.0", VersionCompatibility::CannotCompare),
        ("1.2.x", "1.2.0", VersionCompatibility::CannotCompare),
        // CannotCompare: bare `-`/`+` or unseparated suffix
        ("1.2.3-", "1.2.3", VersionCompatibility::CannotCompare),
        ("1.2.3+", "1.2.3", VersionCompatibility::CannotCompare),
        ("1.2.3rc1", "1.2.3", VersionCompatibility::CannotCompare),
        // CannotCompare: major overflowing u64
        (
            "99999999999999999999999999999.0.0",
            "1.0.0",
            VersionCompatibility::CannotCompare,
        ),
    ];

    for (observed, measured, expected) in cases {
        assert_eq!(
            compare_harness_version(observed, measured),
            expected,
            "observed={observed:?}, measured={measured:?}"
        );
    }
}

#[test]
fn parse_observed_version_strips_banners_and_rejects_unreadable_or_tokenless_lines() {
    assert_eq!(
        parse_observed_version(b"2.1.251 (Claude Code)\n"),
        Some("2.1.251".to_string())
    );
    assert_eq!(
        parse_observed_version(b"codex-cli 0.159.0\n"),
        Some("0.159.0".to_string())
    );
    assert_eq!(
        parse_observed_version(b"\n  0.2.1-rc.2  \n"),
        Some("0.2.1-rc.2".to_string())
    );
    assert_eq!(parse_observed_version(b""), None);
    assert_eq!(parse_observed_version(b"POSIX shell\n"), None);
    assert_eq!(parse_observed_version(b"v1.2.3\n"), None);
    assert_eq!(parse_observed_version(b"2.1.251 \xff"), None);

    // A leading banner never reaches comparison after token extraction.
    let token = parse_observed_version(b"codex-cli 0.164.0").expect("token");
    assert_eq!(
        compare_harness_version(&token, "0.164.0"),
        VersionCompatibility::Same
    );
    assert!(recordable_version(&token));
    assert!(!recordable_version(""));
    assert!(!recordable_version("codex-cli 0.164.0"));
}
