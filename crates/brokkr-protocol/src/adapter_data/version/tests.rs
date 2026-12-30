//! Unit tests for harness version token parsing and semantic major-version
//! comparison (#1240).

use super::{
    assess_harness_versions, compare_harness_version, compare_version_floor, is_plain_version,
    parse_observed_version, recordable_version, ObservedVersionReader, VersionCompatibility,
    VersionFloor,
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
        // Comparable without integer-width ceiling (leading zeros normalized)
        (
            "99999999999999999999999999999.0.0",
            "1.0.0",
            VersionCompatibility::Incompatible,
        ),
        (
            "99999999999999999999999999999.0.0",
            "99999999999999999999999999999.1.0",
            VersionCompatibility::Compatible,
        ),
        ("01.0.0", "1.2.3", VersionCompatibility::Compatible),
        ("00.1.0", "0.2.0", VersionCompatibility::Compatible),
        ("00.0.0", "1.0.0", VersionCompatibility::Incompatible),
        // CannotCompare: non-version character inside suffix on measured side
        (
            "2.1.251",
            "2.1.287-rc.1 (extra)",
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

#[test]
fn measured_side_over_80_bytes_still_compares_while_observed_keeps_80_byte_bound() {
    let long_measured_other_major = format!("2.0.0-{}", "a".repeat(90));
    let long_measured_same_major = format!("1.0.0-{}", "a".repeat(90));
    assert!(long_measured_other_major.len() > 80);

    // Well-formed measured version over 80 bytes compares normally.
    assert_eq!(
        compare_harness_version("1.0.0", &long_measured_other_major),
        VersionCompatibility::Incompatible
    );
    assert_eq!(
        compare_harness_version("1.2.3", &long_measured_same_major),
        VersionCompatibility::Compatible
    );
    // Observed side stays bounded by recordable_version (80 bytes).
    assert_eq!(
        compare_harness_version(&long_measured_other_major, "1.0.0"),
        VersionCompatibility::CannotCompare
    );
}

#[test]
fn streaming_reader_matches_parse_observed_version_across_chunk_boundaries() {
    let long_prefix_banner = format!("{} 9.0.0\n", "a".repeat(4096));
    let long_blank_lines = format!("{}9.0.0\n", "\n".repeat(4096));
    let straddling_token = format!("{} 0.164.0-beta\n", "a".repeat(4088));
    let mut split_multibyte = b"9.0.0 (Claude Code)\n".to_vec();
    split_multibyte.extend(std::iter::repeat_n(b'a', 4075));
    split_multibyte.extend_from_slice("é".as_bytes());
    let mut late_invalid_utf8 = b"0.164.0\n".to_vec();
    late_invalid_utf8.extend(std::iter::repeat_n(b'a', 4088));
    late_invalid_utf8.push(0xff);
    let mut three_byte_split = b"codex-cli 0.164.0\n".to_vec();
    three_byte_split.extend_from_slice("€".as_bytes());
    let trailing_incomplete_utf8 = b"1.2.3\n\xc3".to_vec();
    let invalid_continuation_after_carry = b"1.2.3\n\xc3 ".to_vec();
    let overlong_then_valid = format!("{} 2.3.4\n", "9".repeat(81));
    let cr_and_spaces = b"\r\n  \t foo\r9.0.0  \nignored 1.0.0\n".to_vec();
    let first_line_tokenless = b"  \r\n  banner-only \n9.0.0\n".to_vec();
    let utf8_whitespace_lead = " \u{00a0}\n\u{feff} 3.4.5\n".as_bytes().to_vec();

    let inputs: &[(&[u8], Option<&str>)] = &[
        (b"", None),
        (b"1.2.3", Some("1.2.3")),
        (b"2.1.251 (Claude Code)\n", Some("2.1.251")),
        (b"codex-cli\t0.164.0\n", Some("0.164.0")),
        (b"\n9.0.0\n", Some("9.0.0")),
        (long_prefix_banner.as_bytes(), Some("9.0.0")),
        (long_blank_lines.as_bytes(), Some("9.0.0")),
        (straddling_token.as_bytes(), Some("0.164.0-beta")),
        (&split_multibyte, Some("9.0.0")),
        (&late_invalid_utf8, None),
        (&three_byte_split, Some("0.164.0")),
        (&trailing_incomplete_utf8, None),
        (&invalid_continuation_after_carry, None),
        (overlong_then_valid.as_bytes(), Some("2.3.4")),
        (&cr_and_spaces, Some("9.0.0")),
        (&first_line_tokenless, None),
        (&utf8_whitespace_lead, Some("3.4.5")),
        (b"\xef\xbb\xbf9.0.0\n", None),
        (b"2.1.\x07316\n", None),
    ];

    for &(raw, expected) in inputs {
        let expected = expected.map(str::to_string);
        assert_eq!(parse_observed_version(raw), expected, "whole: {raw:?}");
        for step in [1usize, 2, 3, 7, 4096] {
            let mut reader = ObservedVersionReader::new();
            reader.push(b"");
            for chunk in raw.chunks(step) {
                reader.push(chunk);
            }
            reader.push(b"");
            assert_eq!(
                reader.finish(),
                expected,
                "chunk step={step} for raw len={}",
                raw.len()
            );
        }
    }

    // Pushing further bytes after an invalid UTF-8 chunk stays invalid.
    let mut reader = ObservedVersionReader::new();
    reader.push(b"1.0.0 \xff");
    reader.push(b"2.0.0\n");
    assert_eq!(reader.finish(), None);
}

#[test]
fn assess_harness_versions_aggregates_distinct_measured_sets() {
    use VersionCompatibility as C;

    // Empty measured set answers Same with no entries.
    assert_eq!(
        assess_harness_versions("2.1.316", std::iter::empty()),
        (C::Same, vec![])
    );

    // Single exact match answers Same.
    assert_eq!(
        assess_harness_versions("2.1.287", ["2.1.287"]),
        (C::Same, vec![])
    );

    // Multiple same-major shapes where observed matches one lowers Compatible to Same.
    assert_eq!(
        assess_harness_versions("2.1.308", ["2.1.316", "2.1.287", "2.1.308", "2.1.287"]),
        (C::Same, vec![])
    );

    // Multiple same-major shapes where observed matches none answers Compatible
    // with distinct sorted entries (including major 0).
    assert_eq!(
        assess_harness_versions("2.1.336", ["2.1.316", "2.1.287", "2.1.308", "2.1.287"]),
        (C::Compatible, vec!["2.1.287", "2.1.308", "2.1.316"])
    );
    assert_eq!(
        assess_harness_versions("0.174.0", ["0.164.0"]),
        (C::Compatible, vec!["0.164.0"])
    );

    // Different major anywhere wins over Same and Compatible, never lowered.
    assert_eq!(
        assess_harness_versions("2.1.308", ["2.1.308", "1.9.0", "2.1.316"]),
        (C::Incompatible, vec!["1.9.0"])
    );
    assert_eq!(
        assess_harness_versions("3.0.0", ["2.1.308", "1.5.14", "2.1.287"]),
        (C::Incompatible, vec!["1.5.14", "2.1.287", "2.1.308"])
    );

    // A measured set holding both a free-text version and another major refuses
    // as Incompatible, naming only the incompatible version numbers.
    assert_eq!(
        assess_harness_versions(
            "3.0.0",
            ["wrapper sha256 abc over 2.1.287", "2.1.308", "1.5.14"]
        ),
        (C::Incompatible, vec!["1.5.14", "2.1.308"])
    );

    // An incomparable measured entry is never lowered by a Same sibling.
    assert_eq!(
        assess_harness_versions("2.1.308", ["2.1.308", "wrapper free text"]),
        (C::CannotCompare, vec!["wrapper free text"])
    );

    // An incomparable observed token against versioned + free-text measured
    // entries returns CannotCompare with all distinct entries sorted.
    assert_eq!(
        assess_harness_versions("1.2", ["2.1.308", "free text"]),
        (C::CannotCompare, vec!["2.1.308", "free text"])
    );
    assert_eq!(
        assess_harness_versions("", ["2.1.308"]),
        (C::CannotCompare, vec!["2.1.308"])
    );
}

fn recorded_opencode_version_banner() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/evidence/adapters/opencode-cli-2-6/version.txt"
    ))
    .unwrap()
}

#[test]
fn opencode_version_banner_preserves_the_shared_major_check() {
    assert_eq!(
        parse_observed_version(&recorded_opencode_version_banner()).as_deref(),
        Some("2.6.4")
    );
    for (banner, expected) in [
        ("opencode   v2.6.4\n", Some("2.6.4")),
        ("opencode 2.6.4\n", Some("2.6.4")),
        ("codex v2.6.4\n", None),
        ("opencode vbad\n", None),
        ("opencode other v2.6.4\n", None),
    ] {
        assert_eq!(
            parse_observed_version(banner.as_bytes()).as_deref(),
            expected
        );
    }
    assert_eq!(
        assess_harness_versions("1.19.6", ["2.6.4"]),
        (VersionCompatibility::Incompatible, vec!["2.6.4"])
    );
}

#[test]
fn version_banner_cap_applies_after_stripping_opencode_v_prefix() {
    let token_of_len = |len: usize| {
        let prefix = "3.0.0-";
        format!("{prefix}{}", "a".repeat(len - prefix.len()))
    };
    for len in [79, 80, 81] {
        let token = token_of_len(len);
        assert_eq!(token.len(), len);
        let expected = (len <= 80).then_some(token.as_str());
        assert_eq!(
            parse_observed_version(format!("{token}\n").as_bytes()).as_deref(),
            expected,
            "bare {len}"
        );
        assert_eq!(
            parse_observed_version(format!("opencode {token}\n").as_bytes()).as_deref(),
            expected,
            "opencode bare {len}"
        );
        assert_eq!(
            parse_observed_version(format!("opencode v{token}\n").as_bytes()).as_deref(),
            expected,
            "opencode v {len}"
        );
        // Chunked across the `v` prefix must match the unchunked result.
        let mut reader = ObservedVersionReader::new();
        reader.push(b"opencode v");
        reader.push(token.as_bytes());
        reader.push(b"\n");
        assert_eq!(reader.finish().as_deref(), expected, "chunked v {len}");
        // Non-opencode `v` prefix is never stripped.
        assert_eq!(
            parse_observed_version(format!("codex v{token}\n").as_bytes()),
            None,
            "codex v {len}"
        );
    }
    let incompat = token_of_len(80);
    let observed = parse_observed_version(format!("opencode v{incompat}\n").as_bytes())
        .expect("80-byte token after display v must parse");
    assert_eq!(
        assess_harness_versions(&observed, ["2.6.4"]),
        (VersionCompatibility::Incompatible, vec!["2.6.4"])
    );
}

#[test]
fn opencode_v_prefix_applies_only_to_token_after_leading_opencode() {
    assert_eq!(
        parse_observed_version(&recorded_opencode_version_banner()).as_deref(),
        Some("2.6.4")
    );
    assert_eq!(
        parse_observed_version(b"codex-cli backed by opencode v2.6.4 version 0.175.0\n").as_deref(),
        Some("0.175.0")
    );
    assert_eq!(
        assess_harness_versions("0.175.0", ["0.164.0"]),
        (VersionCompatibility::Compatible, vec!["0.164.0"])
    );
    for (banner, expected) in [
        ("  \n  opencode v2.6.4\n", Some("2.6.4")),
        ("wrapper opencode v2.6.4\n", None),
        ("opencode opencode v2.6.4\n", None),
        ("opencode cli v2.6.4\n", None),
        ("v2.6.4\n", None),
        ("opencode v\n", None),
    ] {
        assert_eq!(
            parse_observed_version(banner.as_bytes()).as_deref(),
            expected,
            "banner: {banner:?}"
        );
    }
}

#[test]
fn plain_version_validation_accepts_canonical_triples_and_refuses_others() {
    for valid in ["0.0.0", "0.177.1", "2.1.336", "10.20.30"] {
        assert!(is_plain_version(valid), "{valid} should be valid");
    }
    let too_long = format!("0.177.{}", "1".repeat(75));
    for invalid in [
        "",
        "0.177",
        "0.177.1.0",
        "v0.177.1",
        "0.177.1-rc.1",
        "0.177.1+build.1",
        "00.177.1",
        "0.0177.1",
        "0.177.01",
        "0.177.1 ",
        &too_long,
    ] {
        assert!(!is_plain_version(invalid), "{invalid:?} should be refused");
    }
}

#[test]
fn compare_version_floor_orders_releases_prereleases_and_incomparable_tokens() {
    let cases = [
        // Older: major, minor, patch, and prerelease of exact floor
        ("0.174.0", "0.177.1", VersionFloor::Older),
        ("0.177.0", "0.177.1", VersionFloor::Older),
        ("0.177.1-rc.1", "0.177.1", VersionFloor::Older),
        ("0.166.0", "0.177.1", VersionFloor::Older),
        ("0.99.99", "1.0.0", VersionFloor::Older),
        // Meets: exact, build metadata on exact, newer patch/minor/major, numeric > lexicographic
        ("0.177.1", "0.177.1", VersionFloor::Meets),
        ("0.177.1+build.4", "0.177.1", VersionFloor::Meets),
        ("0.177.2-rc.1", "0.177.1", VersionFloor::Meets),
        ("0.177.3", "0.177.1", VersionFloor::Meets),
        ("0.178.0", "0.177.1", VersionFloor::Meets),
        ("0.1000.0", "0.177.1", VersionFloor::Meets),
        ("1.0.0", "0.177.1", VersionFloor::Meets),
        // CannotCompare: bad observed or bad floor
        ("", "0.177.1", VersionFloor::CannotCompare),
        ("codex-dev", "0.177.1", VersionFloor::CannotCompare),
        ("0.177", "0.177.1", VersionFloor::CannotCompare),
        ("0.177.1.0", "0.177.1", VersionFloor::CannotCompare),
        ("0.174.0", "0.177", VersionFloor::CannotCompare),
        ("0.174.0", "0.177.1-rc.1", VersionFloor::CannotCompare),
    ];
    for (observed, floor, expected) in cases {
        assert_eq!(
            compare_version_floor(observed, floor),
            expected,
            "observed={observed:?}, floor={floor:?}"
        );
    }
}
