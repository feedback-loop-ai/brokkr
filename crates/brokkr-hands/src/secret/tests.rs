use super::*;

fn bound(name: &str, value: &[u8]) -> BoundSecret {
    BoundSecret {
        name: name.to_string(),
        secret: Secret::new(value.to_vec()),
        mask_only: false,
    }
}

#[test]
fn mask_only_secret_redacts_every_surface_without_binding_environment() {
    let staged = BoundSecret::mask_only(
        "STAGED_TOKEN".to_string(),
        Secret::new(b"ultra-refresh-value".to_vec()),
    );
    let declared = bound("ENV_TOKEN", b"declared-env-value");
    let bindings = [declared, staged];
    let mut cmd = std::process::Command::new("true");
    bind_environment(&mut cmd, &bindings).unwrap();
    let envs: Vec<_> = cmd.get_envs().collect();
    assert_eq!(
        envs,
        vec![(
            std::ffi::OsStr::new("ENV_TOKEN"),
            Some(std::ffi::OsStr::new("declared-env-value"))
        )]
    );
    assert_eq!(
        mask_projected("tok=ultra-refresh-value env=declared-env-value", &bindings),
        "tok=[secret:STAGED_TOKEN] env=[secret:ENV_TOKEN]"
    );
    assert_eq!(
        BoundSecret::mask_ansi_evidence(b"err=ultra-refresh-value", &bindings),
        "err=[secret:STAGED_TOKEN]"
    );
    let mut value = serde_json::json!({"note": "ultra-refresh-value"});
    mask_json(&mut value, &bindings);
    assert_eq!(value, serde_json::json!({"note": "[secret:STAGED_TOKEN]"}));
}

// -------------------------------------------------- layer 4: type

#[test]
fn debug_prints_redacted_never_the_value() {
    let secret = Secret::new(b"hunter22".to_vec());
    assert_eq!(format!("{secret:?}"), "Secret(REDACTED)");
}

#[test]
fn wipe_zeroizes_the_buffer() {
    let mut buf = b"hunter22".to_vec();
    wipe(&mut buf);
    assert!(buf.iter().all(|b| *b == 0));
}

// ------------------------------------------- layer 1: name grammar

#[test]
fn name_grammar_vectors() {
    for good in ["A", "GH_TOKEN", "X9", "A_B_C", "TOKEN2"] {
        assert!(valid_name(good), "{good} must be valid");
    }
    for bad in ["", "a", "gh_token", "9X", "_A", "A-B", "A B", "TOKEn", "Ä"] {
        assert!(!valid_name(bad), "{bad:?} must be invalid");
    }
}

#[test]
fn denylist_covers_exact_names_and_the_harness_prefix() {
    // `BROKKR_` configures this release's binary: a code-loading
    // primitive in a seat's hands, so it is pinned here.
    for name in [
        "PATH",
        "IFS",
        "BASH_ENV",
        "ENV",
        "NODE_OPTIONS",
        "LD_PRELOAD",
        "LD_LIBRARY_PATH",
        "LD_AUDIT",
        "LD_",
        "DYLD_INSERT_LIBRARIES",
        "DYLD_LIBRARY_PATH",
        "DYLD_",
        "BROKKR_X",
        "BROKKR_",
        "BROKKR_CODEX_BIN",
    ] {
        assert!(denylisted(name), "{name} must be denylisted");
        assert!(validate_name(name).is_err(), "{name} must not validate");
    }
    // Exact names and the prefixes with their underscore only: a longer or
    // shorter name that merely begins alike stays bindable.
    for name in [
        "PATHS",
        "GH_TOKEN",
        "LD",
        "LDAP_TOKEN",
        "DYLD",
        "DYLDX",
        "ENV_KEY",
        "NODE_OPTIONS_X",
        "BASH_ENVIRONMENT",
        "FORG_X",
        "BROKKR",
        "BROKK_X",
    ] {
        assert!(!denylisted(name), "{name} must not be denylisted");
        assert_eq!(validate_name(name), Ok(()), "{name} must validate");
    }
}

// ------------------------------------------------ layer 1: scanner

#[test]
fn scanner_finds_well_formed_references() {
    assert_eq!(
        scan_secret_refs("secret:NAME").unwrap(),
        Vec::<String>::new()
    );
    assert_eq!(
        scan_secret_refs("curl -H 'auth: {{secret:GH_TOKEN}}' {{secret:API_KEY}}").unwrap(),
        vec!["GH_TOKEN", "API_KEY"]
    );
    assert_eq!(
        scan_secret_refs("no references here").unwrap(),
        Vec::<String>::new()
    );
    // "secret:" without opening braces is not a reference.
    assert_eq!(
        scan_secret_refs("https://x/secret:thing").unwrap(),
        Vec::<String>::new()
    );
}

#[test]
fn scanner_rejects_malformed_occurrences() {
    for (text, why) in [
        ("{{secret:gh_token}}", "lowercase"),
        ("{{secret:}}", "empty"),
        ("{{ secret:NAME }}", "interior whitespace"),
        ("{{\tsecret:NAME}}", "interior tab"),
        ("{{secret: NAME}}", "space after colon"),
        ("{{secret:NAME", "unclosed"),
        ("{{secret:NAMe}}", "partial lowercase tail"),
        ("{{secret:9NAME}}", "leading digit"),
    ] {
        assert!(
            scan_secret_refs(text).is_err(),
            "{why}: {text:?} must be malformed"
        );
    }
}

#[test]
fn scanner_error_never_silently_passes_typos_into_argv() {
    let error = scan_secret_refs("{{secret:GH_TOKEN").unwrap_err();
    assert!(
        error.contains("GH_TOKEN"),
        "error names the reference: {error}"
    );
}

// ---------------------------------------------- layer 5: encoders

#[test]
fn base64_matches_rfc4648_vectors() {
    // RFC 4648 test vectors.
    for (input, padded) in [
        (&b""[..], ""),
        (b"f", "Zg=="),
        (b"fo", "Zm8="),
        (b"foo", "Zm9v"),
        (b"foob", "Zm9vYg=="),
        (b"fooba", "Zm9vYmE="),
        (b"foobar", "Zm9vYmFy"),
    ] {
        assert_eq!(enc_b64_std(input), padded.as_bytes());
        assert_eq!(
            enc_b64_std_nopad(input),
            padded.trim_end_matches('=').as_bytes()
        );
    }
    // URL-safe alphabet swaps +/ for -_.
    assert_eq!(enc_b64_std(&[0xfb, 0xff]), b"+/8=");
    assert_eq!(enc_b64_url(&[0xfb, 0xff]), b"-_8=");
    assert_eq!(enc_b64_url_nopad(&[0xfb, 0xff]), b"-_8");
}

#[test]
fn hex_and_percent_match_fixed_vectors() {
    assert_eq!(enc_hex_lower(b"\x00\xabZ"), b"00ab5a");
    assert_eq!(enc_hex_upper(b"\x00\xabZ"), b"00AB5A");
    assert_eq!(enc_pct_upper(b"a+b !"), b"a%2Bb%20%21");
    assert_eq!(enc_pct_lower(b"a+b !"), b"a%2bb%20%21");
    assert_eq!(
        enc_pct_upper(b"AZaz09-._~"),
        b"AZaz09-._~",
        "unreserved pass through"
    );
}

// ------------------------------------------------ layer 5: masker

#[test]
fn masker_replaces_every_listed_encoding() {
    let value = b"tok3n+v4lue!";
    let bindings = vec![bound("API_TOKEN", value)];
    for (label, encode) in NEEDLE_ENCODINGS {
        let leak = encode(value);
        let mut text = b"before ".to_vec();
        text.extend_from_slice(&leak);
        text.extend_from_slice(b" after");
        let masked = mask_bytes(&text, &bindings);
        assert_eq!(
            masked, b"before [secret:API_TOKEN] after",
            "{label} must mask"
        );
    }
}

#[test]
fn masker_handles_multiple_secrets_longest_needle_first() {
    // ALPHA's value is a strict prefix of BETA's: the longer needle
    // must win where both match.
    let bindings = vec![bound("ALPHA", b"abcdef"), bound("BETA", b"abcdefgh")];
    let masked = mask_bytes(b"x abcdefgh y abcdef z", &bindings);
    assert_eq!(masked, b"x [secret:BETA] y [secret:ALPHA] z");
}

#[test]
fn masker_passes_needle_free_text_through_byte_identical() {
    let bindings = vec![bound("API_TOKEN", b"tok3n+v4lue!")];
    let text = b"ordinary build output, no secrets \xff\xfe here".to_vec();
    assert_eq!(mask_bytes(&text, &bindings), text);
    assert_eq!(mask_bytes(b"anything", &[]), b"anything");
    assert_eq!(mask_bytes(b"anything", &[bound("EMPTY", b"")]), b"anything");
}

#[test]
fn masker_operates_on_bytes_so_invalid_utf8_neighbors_still_mask() {
    let bindings = vec![bound("API_TOKEN", b"tok3n+v4lue!")];
    let mut text = vec![0xff, 0xfe];
    text.extend_from_slice(b"tok3n+v4lue!");
    text.push(0xff);
    let masked = mask_bytes(&text, &bindings);
    let mut expected = vec![0xff, 0xfe];
    expected.extend_from_slice(b"[secret:API_TOKEN]");
    expected.push(0xff);
    assert_eq!(masked, expected);
}

#[test]
fn masker_masks_adjacent_and_repeated_needles() {
    // Every occurrence from the second byte on overlaps the one before,
    // and occurrences that overlap or touch are one run (#1213).
    let bindings = vec![bound("K", b"vvvv")];
    assert_eq!(mask_bytes(b"vvvvvvvv", &bindings), b"[secret:K]");
    assert_eq!(
        mask_bytes(b"vvvv-vvvv", &bindings),
        b"[secret:K]-[secret:K]"
    );
    // Occurrences that touch and do not overlap: no third occurrence
    // bridges them, and they are still one run, of one value or of two.
    let bindings = vec![bound("A", b"abcd"), bound("W", b"wxyz")];
    assert_eq!(mask_bytes(b"-abcdabcd-", &bindings), b"-[secret:A]-");
    assert_eq!(mask_bytes(b"-wxyzabcd-", &bindings), b"-[secret:W]-");
}

/// `mask_intersects`, which decision 0114's `reset` asks: a masked run
/// touches a span only when the two share a byte. A run wholly before the
/// span, wholly after it, or meeting it at an edge does not.
#[test]
fn mask_intersects_only_a_run_that_shares_a_byte_with_the_span() {
    let bindings = vec![bound("K", b"vvvv")];
    // The runs are 3..7 and 11..15.
    let text = "ab vvvv cd vvvv";
    for (span, expected) in [
        (0..3, false),
        (7..11, false),
        (8..10, false),
        (0..4, true),
        (6..12, true),
        (14..15, true),
        (0..15, true),
    ] {
        assert_eq!(
            mask_intersects(text, &bindings, span.clone()),
            expected,
            "{span:?}"
        );
    }
}

#[test]
fn occurrences_finds_every_start_overlapping_ones_included() {
    let occurrences = |bytes, needle| super::Occurrences::new(bytes, needle).collect::<Vec<_>>();
    assert_eq!(occurrences(b"abababab", b"abab"), vec![0, 2, 4]);
    assert_eq!(occurrences(b"aabaabaab", b"aabaa"), vec![0, 3]);
    assert_eq!(occurrences(b"aaabaaab", b"aab"), vec![1, 5]);
    assert_eq!(occurrences(b"xyz", b"q"), Vec::<usize>::new());
}

#[test]
fn covered_gives_out_a_run_once_the_next_disjoint_start_closes_it() {
    // A run is given out once the next disjoint occurrence is read, not
    // after the whole text, so many runs never wait in a slot each.
    let needles = vec![(b"abcd".to_vec(), "A")];
    let text = b"abcd-abcd-abcd-abcd-";
    let mut runs = super::covered(text, &needles);
    assert_eq!(runs.next(), Some((0, 4, "A")));
    assert_eq!(runs.open, Some((5, 9, "A")));
    assert_eq!(runs.heads[0].peek(), Some(&10));
    assert_eq!(
        runs.collect::<Vec<_>>(),
        vec![(5, 9, "A"), (10, 14, "A"), (15, 19, "A")]
    );
}

/// The 44-character value of #1213's case, and the eight-character one
/// whose last byte is its first.
const LONG: &str = "Z0123456789abcdefghijklmnopqrstuvwxyzABCDEFG";
const SHORT: &str = "prefix!Z";
/// A value starting inside `LONG`'s last three bytes.
const TAIL: &str = "EFG!suffix";

/// Each overlap #1213 rules on, as the bindings in the order bound, the
/// text that holds them, and the text masked: the shorter value first and
/// the longer starting at its last byte; the reverse; one value inside
/// another; and two sharing one byte.
fn overlaps() -> Vec<(Vec<BoundSecret>, String, String)> {
    let pair = |first: (&str, &str), second: (&str, &str)| {
        vec![
            bound(first.0, first.1.as_bytes()),
            bound(second.0, second.1.as_bytes()),
        ]
    };
    vec![
        (
            pair(("LONG", LONG), ("SHORT", SHORT)),
            format!("a prefix!{LONG} b"),
            "a [secret:SHORT] b".to_string(),
        ),
        (
            pair(("TAIL", TAIL), ("LONG", LONG)),
            format!("a {LONG}!suffix b"),
            "a [secret:LONG] b".to_string(),
        ),
        (
            pair(("INNER", "cdefgh"), ("OUTER", "abcdefghij")),
            "a abcdefghij b cdefgh c".to_string(),
            "a [secret:OUTER] b [secret:INNER] c".to_string(),
        ),
        (
            pair(("RIGHT", "Xdefghi"), ("LEFT", "abcdefX")),
            "a abcdefXdefghi b".to_string(),
            "a [secret:LEFT] b".to_string(),
        ),
    ]
}

#[test]
fn masker_masks_the_union_of_overlapping_values_as_one_run() {
    for (bindings, text, masked) in overlaps() {
        assert_eq!(mask_text(text.as_bytes(), &bindings), masked, "{text}");
    }
}

#[test]
fn mask_json_masks_the_union_in_a_string_value_and_an_object_key() {
    for (bindings, text, masked) in overlaps() {
        let mut value = serde_json::json!({"said": text.clone(), text.clone(): 1});
        mask_json(&mut value, &bindings);
        let expected = serde_json::json!({"said": masked.clone(), masked.clone(): 1});
        assert_eq!(value, expected, "{text}");
    }
}

#[test]
fn mask_projected_masks_the_union_of_an_escaped_form_and_a_raw_one() {
    // `SHORT` and `TAIL` with a quote in them, so each reaches projected
    // text escaped, overlapping `LONG` raw.
    let short = SHORT.replace('!', "\"");
    let tail = TAIL.replace('!', "\"");
    let bindings = vec![
        bound("SHORT", short.as_bytes()),
        bound("TAIL", tail.as_bytes()),
        bound("LONG", LONG.as_bytes()),
    ];
    let projected = format!("{{\"a\":\"prefix\\\"{LONG}\\\"suffix\"}}");
    assert_eq!(
        mask_projected(&projected, &bindings),
        "{\"a\":\"[secret:SHORT]\"}"
    );
}

#[test]
fn mask_projected_names_the_first_occurrence_raw_or_escaped() {
    let tail = TAIL.replace('!', "\"");
    let short = SHORT.replace('!', "\"");
    let cases = [
        // Raw first, an escaped form starting in its last three bytes.
        (
            vec![
                bound("TAIL", tail.as_bytes()),
                bound("LONG", LONG.as_bytes()),
            ],
            format!("<{LONG}\\\"suffix>"),
            "<[secret:LONG]>",
        ),
        // Escaped first, the raw value starting at its last byte.
        (
            vec![
                bound("LONG", LONG.as_bytes()),
                bound("SHORT", short.as_bytes()),
            ],
            format!("<prefix\\\"{LONG}>"),
            "<[secret:SHORT]>",
        ),
        // A raw value inside an escaped one.
        (
            vec![bound("INNER", b"cdefgh"), bound("OUTER", b"ab\"cdefgh\"ij")],
            "<ab\\\"cdefgh\\\"ij>".to_string(),
            "<[secret:OUTER]>",
        ),
        // An escaped value inside a raw one.
        (
            vec![bound("INNER", b"c\"d"), bound("OUTER", b"xc\\\"dy")],
            "<xc\\\"dy>".to_string(),
            "<[secret:OUTER]>",
        ),
    ];
    for (bindings, projected, masked) in cases {
        assert_eq!(mask_projected(&projected, &bindings), masked, "{projected}");
    }
}

#[test]
fn mask_json_keeps_one_member_for_keys_a_union_makes_one() {
    // The house rule: `mask_json` keeps one member for keys masking makes
    // one, as it always did, and a caller to whom that matters detects it,
    // as the broker's output edge does. No byte of either value is left.
    let bindings = vec![bound("LEFT", b"abcd"), bound("RIGHT", b"defg")];
    let mut value = serde_json::json!({"abcd": 1, "abcdefg": 2});
    mask_json(&mut value, &bindings);
    assert_eq!(value, serde_json::json!({"[secret:LEFT]": 2}));
    let text = value.to_string();
    assert!(!text.contains("abcd") && !text.contains("defg"), "{text}");
}

#[test]
fn masker_masks_text_without_overlap_as_it_always_did() {
    // A golden: separate occurrences of two values, raw and encoded, and
    // a needle-free neighbour, each run read as before #1213.
    let bindings = vec![bound("ALPHA", b"abcdef"), bound("BETA", b"tok3n+v4lue!")];
    let text = b"x abcdef y dG9rM24rdjRsdWUh z tok3n%2Bv4lue%21 \xff abcdefabc";
    assert_eq!(
        mask_bytes(text, &bindings),
        b"x [secret:ALPHA] y [secret:BETA] z [secret:BETA] \xff [secret:ALPHA]abc"
    );
}

#[test]
fn the_guard_refuses_a_value_whose_start_an_earlier_match_covers() {
    // Two bytes before, so neither value starts on a stride of its own
    // length: the guard finds each wherever it starts.
    let bindings = vec![
        bound("LONG", LONG.as_bytes()),
        bound("SHORT", SHORT.as_bytes()),
    ];
    let guard = Guard::new(&bindings);
    let text = format!("a prefix!{LONG} b");
    assert!(!guard.text(text.as_bytes()));
    assert!(guard.text(mask_text(text.as_bytes(), &bindings).as_bytes()));
    // Controls in which LONG alone explains the refusal: SHORT's bytes
    // still cover LONG's start, but SHORT is not bound; and LONG in clear
    // where SHORT, bound, does not occur.
    assert!(!Guard::new(&bindings[..1]).text(text.as_bytes()));
    assert!(!guard.text(format!("a {LONG} b").as_bytes()));
}

// ------------------------------------------------- layer 2: store

#[test]
fn store_round_trip_set_list_remove() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secrets.env");
    assert_eq!(store_names(&path).unwrap(), Vec::<String>::new());
    store_set(&path, "GH_TOKEN", "tokenvalue1").unwrap();
    store_set(&path, "API_KEY", "keyvalue22").unwrap();
    assert_eq!(store_names(&path).unwrap(), vec!["API_KEY", "GH_TOKEN"]);
    store_set(&path, "GH_TOKEN", "rotated-value").unwrap();
    assert_eq!(store_names(&path).unwrap(), vec!["API_KEY", "GH_TOKEN"]);
    let bindings = resolve_bindings(&path, &["GH_TOKEN".to_string()]).unwrap();
    assert_eq!(bindings[0].secret().expose_for_spawn(), b"rotated-value");
    assert!(store_remove(&path, "GH_TOKEN").unwrap());
    assert!(
        !store_remove(&path, "GH_TOKEN").unwrap(),
        "second remove finds nothing"
    );
    assert_eq!(store_names(&path).unwrap(), vec!["API_KEY"]);
}

#[test]
fn resolve_missing_name_names_the_secret_and_the_path_only() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secrets.env");
    store_set(&path, "PRESENT", "somevalue").unwrap();
    let error = resolve_bindings(&path, &["ABSENT".to_string()]).unwrap_err();
    assert!(error.contains("ABSENT"), "{error}");
    assert!(error.contains("secrets.env"), "{error}");
    assert!(!error.contains("somevalue"), "never the contents: {error}");
}

#[test]
fn corrupt_and_unavailable_store_paths_fail_without_exposing_bytes() {
    let dir = tempfile::tempdir().unwrap();
    // Nothing stands at the path, so the store holds no entry (#1461).
    let missing = dir.path().join("missing.env");
    assert_eq!(read_store(&missing).map(|entries| entries.len()), Ok(0));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for (name, bytes, expected) in [
            ("non-utf8.env", vec![0xff, b'=', b'x'], "non-UTF-8 name"),
            ("bad-name.env", b"lower=value".to_vec(), "ill-formed name"),
        ] {
            let path = dir.path().join(name);
            std::fs::write(&path, bytes).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
            assert!(read_store(&path).unwrap_err().contains(expected));
        }
    }

    let duplicate = dir.path().join("duplicate.env");
    std::fs::write(&duplicate, b"TOKEN=first-value\nTOKEN=second-value\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&duplicate, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let bindings = resolve_bindings(&duplicate, &["TOKEN".into()]).unwrap();
    assert_eq!(bindings[0].secret().expose_for_spawn(), b"second-value");
}

#[test]
fn store_write_remove_and_empty_resolve_cover_refusal_boundaries() {
    assert_eq!(store_parent(Path::new("secrets.env")), Path::new("."));
    assert_eq!(store_parent(Path::new("/")), Path::new("."));
    assert_eq!(
        store_parent(Path::new("/tmp/secrets.env")),
        Path::new("/tmp")
    );
    use store::WriteRefusal;
    let dir = tempfile::tempdir().unwrap();
    let injectable = dir.path().join("injectable.env");
    let entries: [(String, Secret); 1] = [("TOKEN".into(), Secret::new(b"long-enough".to_vec()))];
    let write = |path: &Path| write_store_with(path, &entries, set_store_mode, write_store_entry);
    assert!(matches!(
        write_store_with(
            &injectable,
            &entries,
            |_, _| Err(std::io::Error::other("mode")),
            write_store_entry,
        ),
        Err(WriteRefusal::Mode { .. })
    ));
    assert!(matches!(
        write_store_with(&injectable, &entries, set_store_mode, |_, _, _| Err(
            std::io::Error::other("write")
        )),
        Err(WriteRefusal::Write { path, .. }) if path == injectable
    ));
    let parent_file = dir.path().join("parent-file");
    std::fs::write(&parent_file, "not a directory").unwrap();
    assert!(matches!(
        write(&parent_file.join("secrets.env")),
        Err(WriteRefusal::Create { parent, .. }) if parent == parent_file
    ));
    assert!(store_set(&parent_file.join("secrets.env"), "TOKEN", "long-enough").is_err());

    let destination_directory = dir.path().join("destination-directory");
    std::fs::create_dir(&destination_directory).unwrap();
    assert!(matches!(
        write(&destination_directory),
        Err(WriteRefusal::Replace { path, .. }) if path == destination_directory
    ));
    assert!(matches!(
        write_store_with(Path::new(""), &[], set_store_mode, write_store_entry),
        Err(WriteRefusal::Replace { path, .. }) if path.as_os_str().is_empty()
    ));
    assert!(write_store(&destination_directory, &entries).is_err());
    // Stage on Linux; on macOS `create_dir_all("/proc")` refuses first.
    #[cfg(target_os = "linux")]
    assert!(matches!(
        write(Path::new("/proc/forge-secrets.env")),
        Err(WriteRefusal::Stage { path, .. }) if path == Path::new("/proc/forge-secrets.env")
    ));

    let directory = dir.path().join("read-as-directory");
    std::fs::create_dir(&directory).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert!(read_store(&directory).is_err());

    let missing = dir.path().join("absent.env");
    assert!(!store_remove(&missing, "TOKEN").unwrap());
    assert!(resolve_bindings(&missing, &[]).unwrap().is_empty());
}

/// #1461: a store is absent only where nothing stands at its path. A lookup
/// that fails, after the store was found standing or at once, and a dangling
/// link refuse every reader of the store, naming the path and the cause.
#[test]
fn a_store_that_stands_and_cannot_be_looked_up_refuses_every_reader() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let shut = root.join("shut");
    std::fs::create_dir(&shut).unwrap();
    let under_shut = store_at(&shut, "secrets.env", b"TOKEN=fake-value-1461\n", 0o600);
    // The first lookup finds this link standing; the next one, which follows
    // it, is refused search permission.
    let through = root.join("through.env");
    symlink(&under_shut, &through).unwrap();
    let dangling = root.join("dangling.env");
    symlink(root.join("gone.env"), &dangling).unwrap();
    let mode = |mode| std::fs::set_permissions(&shut, std::fs::Permissions::from_mode(mode));
    let denied = "Permission denied (os error 13)";
    let cases = [
        (&through, denied),
        (&under_shut, denied),
        (&dangling, "No such file or directory (os error 2)"),
    ];

    mode(0o000).unwrap();
    let answers = cases.map(|(path, _)| {
        let names = store_names(path).map(|names| names.len());
        let removed = store_remove(path, "TOKEN");
        let held = store_bindings(path).map(|held| held.len());
        let bindable = store_bindability(path);
        (
            names,
            removed,
            held.map_err(|error| error.to_string()),
            bindable.map_err(|error| error.to_string()),
        )
    });
    mode(0o700).unwrap();

    for ((path, cause), answer) in cases.into_iter().zip(answers) {
        let refused = format!("cannot read secrets store {}: {cause}", path.display());
        let expected = (
            Err(refused.clone()),
            Err(refused.clone()),
            Err(refused.clone()),
            Err(refused.clone()),
        );
        assert_eq!(answer, expected);
    }
}

/// #1461: doctor's answer per name is the binder's own: a value the binder
/// refuses answers with the binder's cause, one it takes answers `Ok`, and
/// binding agrees.
#[test]
fn each_name_answers_whether_the_binder_takes_its_value() {
    let dir = tempfile::tempdir().unwrap();
    let path = store_at(
        dir.path(),
        "secrets.env",
        b"TAKEN=fake-text-value\nRAW=fake-\xff\nENDED=fake-\0cut\n",
        0o600,
    );
    let answered = store_bindability(&path).unwrap();
    assert_eq!(
        answered,
        [
            ("TAKEN".to_string(), Ok(())),
            ("RAW".to_string(), Err(BindError::NotUtf8("RAW".into()))),
            (
                "ENDED".to_string(),
                Err(BindError::HoldsNul("ENDED".into()))
            )
        ]
    );
    let bind = |name: &str| {
        let bindings = resolve_bindings(&path, &[name.to_string()]).unwrap();
        bind_environment(&mut std::process::Command::new("true"), &bindings)
    };
    assert_eq!(bind("TAKEN"), Ok(()));
    assert_eq!(bind("RAW"), Err(BindError::NotUtf8("RAW".into())));
    assert_eq!(bind("ENDED"), Err(BindError::HoldsNul("ENDED".into())));
    assert_eq!(
        BindError::HoldsNul("ENDED".into()).to_string(),
        "secret 'ENDED' holds a NUL byte, which no environment value can carry"
    );
}

/// Where nothing stands, every reader finds nothing; where a store stands,
/// [`store_bindings`] gives each of its bindings, in the store's own order.
#[test]
fn only_a_path_nothing_stands_at_holds_no_binding() {
    let dir = tempfile::tempdir().unwrap();
    let absent = dir.path().join("absent.env");
    assert_eq!(store_names(&absent), Ok(Vec::new()));
    assert_eq!(store_remove(&absent, "TOKEN"), Ok(false));
    assert!(store_bindings(&absent).unwrap().is_empty());
    assert!(!absent.exists(), "a remove writes no store");

    let present = store_at(dir.path(), "present.env", b"B=fake-b\nA=fake-a\n", 0o600);
    let held = store_bindings(&present).unwrap();
    let pairs: Vec<(&str, &[u8])> = held
        .iter()
        .map(|bound| (bound.name(), bound.secret().expose_for_spawn()))
        .collect();
    assert_eq!(pairs, [("B", &b"fake-b"[..]), ("A", &b"fake-a"[..])]);
}

/// Each write refusal reads as the `format!` that built it did, tempfile's
/// "failed to persist temporary file: " included in Replace.
#[test]
fn every_store_write_refusal_reads_as_it_always_has() {
    use store::WriteRefusal;
    let io = || std::io::Error::other("denied");
    let path = || std::path::PathBuf::from("/store/secrets.env");
    for (error, text) in [
        (
            WriteRefusal::Create {
                parent: "/store".into(),
                source: io(),
            },
            "cannot create /store: denied",
        ),
        (
            WriteRefusal::Stage {
                path: path(),
                source: io(),
            },
            "cannot stage secrets store /store/secrets.env: denied",
        ),
        (
            WriteRefusal::Mode { source: io() },
            "cannot set secrets store mode: denied",
        ),
        (
            WriteRefusal::Write {
                path: path(),
                source: io(),
            },
            "cannot write secrets store /store/secrets.env: denied",
        ),
        (
            WriteRefusal::Replace {
                path: path(),
                source: io(),
            },
            "cannot replace secrets store /store/secrets.env: \
             failed to persist temporary file: denied",
        ),
    ] {
        assert_eq!(error.to_string(), text);
    }
}

#[test]
fn store_set_refuses_every_rejected_value_class() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secrets.env");
    for (value, why) in [
        ("", "empty"),
        ("two\nlines", "multi-line"),
        ("two\rlines", "carriage return"),
        ("nul\0byte", "NUL"),
        ("abc", "under 4 bytes"),
    ] {
        assert!(
            store_set(&path, "NAME", value).is_err(),
            "{why} must refuse"
        );
    }
    assert!(
        store_set(&path, "NAME", "short7c").unwrap().is_some(),
        "under 8 bytes warns"
    );
    assert!(store_set(&path, "NAME", "longenough").unwrap().is_none());
    for name in ["PATH", "BROKKR_X", "lower", "9BAD"] {
        assert!(
            store_set(&path, name, "longenough").is_err(),
            "{name} must refuse"
        );
    }
}

/// `SHORT_VALUE_WARN_BYTES` is the shortest value accepted without the
/// warning, not the longest warned about (#419).
#[test]
fn a_value_exactly_at_the_warning_bound_is_accepted_quietly() {
    assert_eq!(
        validate_value("1234567"),
        Ok(Some(
            "warning: secret value is shorter than 8 bytes; short values mask aggressively"
                .to_string()
        ))
    );
    assert_eq!(validate_value("12345678"), Ok(None));
}

#[cfg(unix)]
#[test]
fn store_created_0600_and_replace_never_widens() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secrets.env");
    store_set(&path, "GH_TOKEN", "tokenvalue1").unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "created 0600");
    // Tighten to 0400: a rewrite must not widen it back.
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o400)).unwrap();
    store_set(&path, "API_KEY", "keyvalue22").unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o400, "atomic replace preserves the stricter mode");
}

#[cfg(unix)]
#[test]
fn broader_than_0600_store_refuses_on_read() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secrets.env");
    store_set(&path, "GH_TOKEN", "tokenvalue1").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let error = store_names(&path).unwrap_err();
    assert!(error.contains("broader"), "{error}");
    assert!(error.contains("secrets.env"), "names the path: {error}");
    assert!(
        !error.contains("tokenvalue1"),
        "never the contents: {error}"
    );
}

#[test]
fn store_parse_skips_comments_and_refuses_garbage() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("secrets.env");
    std::fs::write(&path, "# comment\n\nGH_TOKEN=abcd1234\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    assert_eq!(store_names(&path).unwrap(), vec!["GH_TOKEN"]);
    std::fs::write(&path, "no equals sign\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let error = store_names(&path).unwrap_err();
    assert!(error.contains("line 1"), "{error}");
    assert!(!error.contains("equals"), "never the contents: {error}");
}

#[test]
fn mask_json_masks_every_decoded_string_and_leaves_keys_and_scalars() {
    // A value with a quote and a backslash is JSON-escaped on the wire,
    // so only masking after parsing can find it: this is the stream-json
    // surface decision 0012's layer 5 covers for the model harnesses.
    let value = "p\"a\\ss-w0rd";
    let store_dir = tempfile::tempdir().unwrap();
    let store = store_dir.path().join("secrets.env");
    store_set(&store, "API_TOKEN", value).unwrap();
    let bindings = resolve_bindings(&store, &["API_TOKEN".to_string()]).unwrap();
    let wire = serde_json::to_string(&serde_json::json!({
        "target": format!("/work/{value}"),
        "nested": [{"note": format!("said {value}")}, 7, true, null],
        "tokens": 3,
    }))
    .unwrap();
    assert!(!wire.contains(value), "the wire form is escaped: {wire}");
    let mut parsed: serde_json::Value = serde_json::from_str(&wire).unwrap();
    mask_json(&mut parsed, &bindings);
    assert_eq!(
        parsed,
        serde_json::json!({
            "target": "/work/[secret:API_TOKEN]",
            "nested": [{"note": "said [secret:API_TOKEN]"}, 7, true, null],
            "tokens": 3,
        })
    );
}

#[test]
fn mask_projected_masks_a_value_a_projector_reserialised() {
    // A transcript projector renders a tool call's arguments object as
    // serialised JSON, so a value with a quote, a backslash and a tab
    // reaches the projected text escaped: `mask_bytes` misses it there
    // and `mask_projected` does not, while still masking the raw value.
    let value = "p\"a\\ss\tw0rd";
    let store_dir = tempfile::tempdir().unwrap();
    let store = store_dir.path().join("secrets.env");
    store_set(&store, "API_TOKEN", value).unwrap();
    let bindings = resolve_bindings(&store, &["API_TOKEN".to_string()]).unwrap();
    let arguments = serde_json::json!({"header": value}).to_string();
    assert_eq!(arguments, "{\"header\":\"p\\\"a\\\\ss\\tw0rd\"}");
    let projected = format!("Bash {arguments} then {value}");
    assert_eq!(
        String::from_utf8(mask_bytes(projected.as_bytes(), &bindings)).unwrap(),
        format!("Bash {arguments} then [secret:API_TOKEN]")
    );
    assert_eq!(
        mask_projected(&projected, &bindings),
        "Bash {\"header\":\"[secret:API_TOKEN]\"} then [secret:API_TOKEN]"
    );
}

#[test]
fn mask_json_masks_object_keys_and_leaves_numbers_as_numbers() {
    // A result file's keys are the seat's to choose, so a key that echoes
    // a bound value is masked like any string. A count stays a count.
    let store_dir = tempfile::tempdir().unwrap();
    let store = store_dir.path().join("secrets.env");
    store_set(&store, "API_TOKEN", "key-leak-value").unwrap();
    let bindings = resolve_bindings(&store, &["API_TOKEN".to_string()]).unwrap();
    let mut value = serde_json::json!({
        "key-leak-value": {"inner key-leak-value": 1},
        "tokens": 42,
    });
    mask_json(&mut value, &bindings);
    assert_eq!(
        value,
        serde_json::json!({
            "[secret:API_TOKEN]": {"inner [secret:API_TOKEN]": 1},
            "tokens": 42,
        })
    );
}

/// Whether `number` is any one of the `values`, each bound on its own.
fn by_value(number: &str, values: &[&str]) -> bool {
    let bindings: Vec<BoundSecret> = values
        .iter()
        .map(|value| bound("NUMBER", value.as_bytes()))
        .collect();
    let guard = Guard::new(&bindings);
    guard.valued(number.as_bytes())
}

#[test]
fn a_number_is_a_bound_value_by_what_it_is_worth_however_either_side_spells_it() {
    // Each normalization alone: an exponent's case, sign and leading zeros,
    // a point anywhere, trailing zeros past it, leading zeros before it,
    // and every zero the one zero, its sign read as spelling.
    let equal = [
        ("1.0e20", "1e+20"),
        ("1e+20", "100000000000000000000"),
        ("1.50e3", "1500"),
        ("1e020", "1E20"),
        ("87.654321e7", "876543210"),
        ("876543210.000000000", "876543210"),
        ("000000000876543210", "876543210"),
        ("8.7654321e08", "876543210"),
        ("876543210", "0876543210"),
        ("-876543210", "876543210"),
        ("0.005", "5e-3"),
        ("0.5", ".5"),
        ("5", "5."),
        ("0", "0000"),
        ("-0", "0000"),
        ("0.0e5", "-0000"),
        ("0e99999999999999999999999999999999", "0000"),
        (
            "12345678901234567890123456789",
            "12345678901234567890123456789.0",
        ),
    ];
    for (number, value) in equal {
        assert_eq!(
            (number, value, by_value(number, &[value])),
            (number, value, true)
        );
    }
    let apart = [
        ("876543211", "876543210"),
        ("87654321", "876543210"),
        ("8.7654321e9", "876543210"),
        ("7", "0000"),
        ("1e-20", "0000"),
        ("1500", "1500x"),
        ("1500", "15 00"),
        ("1500", "1500e"),
        ("1500", "1.5.0"),
        ("1500", "e3"),
        ("1500", "."),
        ("1500", "-"),
        ("1.5.0", "1500"),
        ("1e", "1000"),
        ("1e+", "1000"),
        ("", "1000"),
    ];
    for (number, value) in apart {
        assert_eq!(
            (number, value, by_value(number, &[value])),
            (number, value, false)
        );
    }
}

#[test]
fn each_binding_is_read_on_its_own_and_a_vast_exponent_fails_closed() {
    // PIN=0000 bound beside NUMBER=0876543210: the number is still found,
    // the zeros pad nothing, and an unrelated number is neither.
    let both = ["0000", "0876543210"];
    assert!(by_value("876543210", &both));
    assert!(by_value("0", &both));
    assert!(!by_value("7", &both));
    assert!(!by_value("876543210", &["text", "0000"]));
    // An exponent past the number's reading is any bound number, and is
    // none where no binding is a number; a vast binding is no exact number.
    let vast = "1e10000000000000000000000000000";
    assert!(by_value(vast, &["1234"]));
    assert!(!by_value(vast, &["word"]));
    assert!(!by_value("1e28", &["1e1000000000000000000000000000000"]));
    assert!(by_value(
        "1e1000000000000000000000000000",
        &["1e1000000000000000000000000000"]
    ));
    assert!(!by_value("876543210", &[]));
}

#[test]
fn the_guard_polls_its_caller_between_bounded_batches_and_stops_at_its_word() {
    // 130 numbers, none bound, each read twice, as JSON writes it and as
    // the text it decodes to: the poll is read before the first, the 65th,
    // the 129th, the 193rd and the 257th of those 260 readings; an error it
    // answers ends the scan there, before any number after it is compared,
    // and is handed back as it was.
    let bindings = vec![bound("NUMBER", b"876543210")];
    let guard = Guard::new(&bindings);
    let numbers: Vec<String> = (0..130).map(|n| n.to_string()).collect();
    let frame = format!("[{}]", numbers.join(",")).into_bytes();
    assert_eq!(polled(&guard, &frame, None), (Ok(true), 5));
    // The bound value, spelled as no masker finds it, past the second
    // batch is never compared once the poll answers before it.
    let frame = format!("[{},8.7654321e8]", numbers.join(",")).into_bytes();
    assert_eq!(polled(&guard, &frame, Some(2)), (Err("deadline"), 2));
    assert_eq!(polled(&guard, &frame, None), (Ok(false), 3));
}

/// The guard's answer on the JSON `frame`, read through a poll that ends
/// the scan at its `stop`th call where there is one, and how many times it
/// was polled.
fn polled(guard: &Guard, frame: &[u8], stop: Option<usize>) -> (Result<bool, &'static str>, usize) {
    let mut polls = 0;
    let answer = guard.json_within(frame, || {
        polls += 1;
        match Some(polls) == stop {
            true => Err("deadline"),
            false => Ok(()),
        }
    });
    (answer, polls)
}

#[test]
fn the_guard_polls_its_caller_through_a_long_reading_and_stops_at_its_word() {
    // A string of letters three stretches long and one number: each of the
    // two readings is polled at every stretch it passes, and the number
    // once, before the first of the two times it is compared.
    let bindings = vec![bound("NUMBER", b"876543210")];
    let guard = Guard::new(&bindings);
    let letters = vec![b'a'; 3 * guard::STRETCH];
    let frame = [&b"[\""[..], &letters, b"\",1]"].concat();
    assert_eq!(polled(&guard, &frame, None), (Ok(true), 7));
    // A string that is a run of digits as long is polled as often: at each
    // stretch the JSON reading passes, at each stretch the text it spells
    // passes within the run, and once before the run is compared.
    let digits = vec![b'7'; 3 * guard::STRETCH];
    let spelled = [&b"[\""[..], &digits, b"\"]"].concat();
    assert_eq!(polled(&guard, &spelled, None), (Ok(true), 7));
    // The bound value, spelled as no masker finds it, after the letters,
    // or after a run of digits as long, is never compared once a poll
    // within the reading before it answers.
    let after_letters = [&b"[\""[..], &letters, b"\",8.7654321e8]"].concat();
    let after_digits = [&b"["[..], &digits, b",8.7654321e8]"].concat();
    for frame in [after_letters, after_digits] {
        assert_eq!(polled(&guard, &frame, Some(2)), (Err("deadline"), 2));
        assert_eq!(polled(&guard, &frame, None).0, Ok(false));
    }
}

// ------------------------------------------- layer 2: store reader

/// A store file under a canonical temporary root, at `mode`.
fn store_at(dir: &Path, name: &str, bytes: &[u8], mode: u32) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.canonicalize().unwrap().join(name);
    std::fs::write(&path, bytes).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    path
}

fn read_handle(path: &Path) -> Result<Vec<(String, Secret)>, store::StoreError> {
    store::read_store_file(std::fs::File::open(path).unwrap(), path)
}

/// The operator's text, pinned once: every cause renders at the legacy
/// `String` edge exactly as the pre-extraction reader wrote it.
#[test]
fn store_causes_render_the_legacy_text_at_the_string_edge() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let absent = root.join("absent.env");
    assert_eq!(store_names(&absent), Ok(Vec::<String>::new()));
    assert_eq!(
        resolve_bindings(&absent, &["TOKEN".into()]).unwrap_err(),
        format!(
            "cannot read secrets store {}: No such file or directory (os error 2)",
            absent.display()
        )
    );
    let broad = store_at(&root, "broad.env", b"TOKEN=abcd1234\n", 0o644);
    assert_eq!(
        store_names(&broad),
        Err(format!(
            "refusing secrets store {}: permissions 644 are broader than 0600",
            broad.display()
        ))
    );
    for (name, bytes, cause) in [
        (
            "garbage.env",
            &b"# c\nTOKEN=abcd\nno equals\n"[..],
            "line 3 is not NAME=value",
        ),
        (
            "non-utf8.env",
            b"\xff=abcd\n",
            "line 1 has a non-UTF-8 name",
        ),
        (
            "ill-formed.env",
            b"\nlower=abcd\n",
            "line 2 has an ill-formed name",
        ),
    ] {
        let path = store_at(&root, name, bytes, 0o600);
        assert_eq!(
            store_remove(&path, "TOKEN"),
            Err(format!("secrets store {} {cause}", path.display()))
        );
    }
    let present = store_at(&root, "present.env", b"PRESENT=somevalue\n", 0o600);
    assert_eq!(
        resolve_bindings(&present, &["PRESENT".into(), "ABSENT".into()]).unwrap_err(),
        format!(
            "secret 'ABSENT' is not in the store at {} (brokkr system secrets set ABSENT)",
            present.display()
        )
    );
}

/// The descriptor reader's typed causes, each with its path and line.
#[test]
fn the_descriptor_reader_returns_typed_causes() {
    use store::StoreError;
    let dir = tempfile::tempdir().unwrap();
    let broad = store_at(dir.path(), "broad.env", b"TOKEN=abcd1234\n", 0o640);
    assert!(matches!(
        read_handle(&broad),
        Err(StoreError::BroadMode { path, mode: 0o640 }) if path == broad
    ));
    type Cause = fn(&StoreError) -> Option<(&Path, usize)>;
    let cases: [(&str, &[u8], Cause); 3] = [
        ("garbage.env", b"A=b\r\nno equals\n", |e| match e {
            StoreError::NotAssignment { path, line } => Some((path, *line)),
            _ => None,
        }),
        ("non-utf8.env", b"A=b\n\xfe=c\n", |e| match e {
            StoreError::NonUtf8Name { path, line } => Some((path, *line)),
            _ => None,
        }),
        ("ill-formed.env", b"A=b\n9A=c\n", |e| match e {
            StoreError::IllFormedName { path, line } => Some((path, *line)),
            _ => None,
        }),
    ];
    for (name, bytes, cause) in cases {
        let path = store_at(dir.path(), name, bytes, 0o600);
        let error = read_handle(&path).unwrap_err();
        assert_eq!(
            cause(&error),
            Some((path.as_path(), 2)),
            "{name}: {error:?}"
        );
    }
    let directory = dir.path().canonicalize().unwrap().join("directory");
    std::fs::create_dir(&directory).unwrap();
    std::fs::set_permissions(
        &directory,
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )
    .unwrap();
    let opened = std::fs::File::open(&directory).unwrap();
    assert!(matches!(
        store::read_store_file(opened, &directory),
        Err(StoreError::NotRegularFile { path, file_type: "directory" }) if path == directory
    ));
    // A regular store whose handle cannot be read is the read's own cause.
    let unread = store_at(dir.path(), "unread.env", b"A=b\n", 0o600);
    let write_only = std::fs::OpenOptions::new().write(true).open(&unread);
    assert!(matches!(
        store::read_store_file(write_only.unwrap(), &unread),
        Err(StoreError::Io { path, source })
            if path == unread && source.raw_os_error() == Some(libc::EBADF)
    ));
}

/// Comments, blank lines and CRLF are skipped, a line splits at its first
/// `=`, a later assignment overrides, and a value keeps its raw bytes,
/// which the injector, not the reader, refuses as non-UTF-8.
#[test]
fn the_descriptor_reader_parses_the_env_format_once_into_raw_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = store_at(
        dir.path(),
        "secrets.env",
        b"# comment\r\n\r\nURL=a=b\r\nRAW=\xff\xfe\nURL=later=c\n",
        0o600,
    );
    let entries = read_handle(&path).unwrap();
    let values: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(name, secret)| (name.as_str(), secret.expose_for_spawn()))
        .collect();
    assert_eq!(values, [("URL", &b"later=c"[..]), ("RAW", b"\xff\xfe")]);
    let bindings = store::bind_names(entries, &["RAW".into()], &path).unwrap();
    assert_eq!(
        bind_environment(&mut std::process::Command::new("true"), &bindings),
        Err(BindError::NotUtf8("RAW".into()))
    );
}

/// The mode check and the read both go through the supplied handle: a
/// path replaced after the open reaches neither.
#[test]
fn the_descriptor_reader_checks_and_reads_the_handle_not_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = store_at(dir.path(), "secrets.env", b"ADMITTED=first-value\n", 0o600);
    let admitted = std::fs::File::open(&path).unwrap();
    let swapped = store_at(dir.path(), "swapped.env", b"SWAPPED=other-value\n", 0o644);
    std::fs::rename(&swapped, &path).unwrap();
    let entries = store::read_store_file(admitted, &path).unwrap();
    let names: Vec<&str> = entries.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["ADMITTED"]);
    assert_eq!(entries[0].1.expose_for_spawn(), b"first-value");
}

/// A missing name is classified from the one parse: with the store gone
/// after its read, the cause is still the missing name, not an I/O
/// failure from a second look.
#[test]
fn a_missing_name_is_classified_without_rereading_the_store() {
    let dir = tempfile::tempdir().unwrap();
    let path = store_at(dir.path(), "secrets.env", b"PRESENT=somevalue\n", 0o600);
    let entries = read_handle(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    let names = ["PRESENT".to_string(), "ABSENT".to_string()];
    assert!(matches!(
        store::bind_names(entries, &names, &path),
        Err(store::StoreError::MissingName { name, path: at }) if name == "ABSENT" && at == path
    ));
}

/// A FIFO at `mode` under a canonical temporary root, via mkfifo(1).
fn fifo_at(dir: &Path, mode: &str) -> std::path::PathBuf {
    let path = dir.canonicalize().unwrap().join("secrets.env");
    let made = std::process::Command::new("mkfifo")
        .args(["-m", mode])
        .arg(&path)
        .status();
    assert!(made.unwrap().success());
    path
}

/// `work`'s answer if it comes within five seconds; otherwise `None`,
/// after releasing any open still blocked on `fifo` so its thread ends.
fn within_bound<T: Send + 'static>(
    fifo: &Path,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<T> {
    use std::os::unix::fs::OpenOptionsExt;
    let (sent, answer) = std::sync::mpsc::channel();
    std::thread::spawn(move || sent.send(work()));
    let outcome = answer.recv_timeout(std::time::Duration::from_secs(5)).ok();
    if outcome.is_none() {
        for write in [true, false] {
            let _ = std::fs::OpenOptions::new()
                .read(!write)
                .write(write)
                .custom_flags(libc::O_NONBLOCK)
                .open(fifo);
        }
    }
    outcome
}

/// The legacy path refuses a broad mode before it opens anything, as the
/// pre-extraction reader did: a writerless FIFO does not block the open,
/// and an owner-unreadable file refuses on its mode, not on the open.
#[test]
fn a_broad_store_path_refuses_on_its_mode_before_any_open() {
    let dir = tempfile::tempdir().unwrap();
    let unreadable = store_at(dir.path(), "unreadable.env", b"TOKEN=abcd\n", 0o040);
    assert_eq!(
        store_names(&unreadable),
        Err(format!(
            "refusing secrets store {}: permissions 040 are broader than 0600",
            unreadable.display()
        ))
    );
    let fifo = fifo_at(dir.path(), "644");
    let at = fifo.clone();
    assert_eq!(
        within_bound(&fifo, move || store_names(&at)),
        Some(Err(format!(
            "refusing secrets store {}: permissions 644 are broader than 0600",
            fifo.display()
        )))
    );
}

/// One reader of a store, answering the words it refused with.
type Reader = fn(&Path) -> Option<String>;

/// #1461: a mode-0600 FIFO that no one writes to, standing at the path
/// beside a journal or at a pinned one, refuses every reader of the store at
/// once, by its type: none waits on a peer, and none reads it as a store.
#[test]
fn a_writerless_fifo_at_a_store_path_refuses_every_reader_at_once() {
    let readers: [Reader; 5] = [
        |path| store_names(path).err(),
        |path| {
            let refused = store_bindings(path).err();
            refused.map(|error| error.to_string())
        },
        |path| store_remove(path, "TOKEN").err(),
        |path| resolve_bindings(path, &["TOKEN".to_string()]).err(),
        |path| {
            let refused = resolve_optional_binding(path, "TOKEN").err();
            refused.map(|error| error.to_string())
        },
    ];
    let dir = tempfile::tempdir().unwrap();
    for place in ["state", "pinned"] {
        let at = dir.path().join(place);
        std::fs::create_dir(&at).unwrap();
        let fifo = fifo_at(&at, "600");
        let refused = format!(
            "refusing secrets store {}: it is a FIFO, not a regular file",
            fifo.display()
        );
        for reader in readers {
            let at = fifo.clone();
            assert_eq!(
                within_bound(&fifo, move || reader(&at)),
                Some(Some(refused.clone()))
            );
        }
    }
}

/// A store size the allocator refuses is the `out of memory` I/O cause,
/// never an abort.
#[test]
fn an_unallocatable_store_size_is_the_out_of_memory_cause() {
    let error = store::store_buffer(u64::MAX).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::OutOfMemory);
    let cause = store::StoreError::Io {
        path: "/store/secrets.env".into(),
        source: error,
    };
    assert_eq!(
        cause.to_string(),
        "cannot read secrets store /store/secrets.env: out of memory"
    );
}

/// A declared name the store lacks refuses even when the process's own
/// environment carries it: there is no ambient fallback.
#[test]
fn a_missing_binding_never_falls_back_to_the_ambient_environment() {
    let ambient = std::env::vars_os()
        .filter_map(|(name, _)| name.into_string().ok())
        .find(|name| valid_name(name) && !denylisted(name))
        .expect("the test process carries an upper-case environment name");
    let dir = tempfile::tempdir().unwrap();
    let path = store_at(dir.path(), "secrets.env", b"PRESENT=somevalue\n", 0o600);
    assert!(matches!(
        store::bind_names(read_handle(&path).unwrap(), std::slice::from_ref(&ambient), &path),
        Err(store::StoreError::MissingName { name, .. }) if name == ambient
    ));
}

// ------------------------------------------- the confined handoff (U6c8)

use super::handoff::{exec_confined_with, BINDINGS_MAX, HANDOFF_MAX};
use crate::broker::Refusal;
use std::ffi::{CStr, OsString};
use std::io::Read;

fn owned(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

/// `body` as one binding frame: its four-byte big-endian length first.
fn handoff_frame(body: &[u8]) -> Vec<u8> {
    let mut frame = Vec::from(u32::try_from(body.len()).unwrap().to_be_bytes());
    frame.extend_from_slice(body);
    frame
}

/// What the sender hands over for the declared `names` from the store
/// that `handle` holds, which `path` names: the frame, or its cause.
#[cfg(target_os = "linux")]
fn sending(handle: &std::fs::File, path: &Path, names: &[&str]) -> Result<Vec<u8>, Refusal> {
    use std::os::fd::AsFd;
    let mut sent = None;
    let send = |frame: &[u8]| {
        sent = Some(frame.to_vec());
        Ok(())
    };
    let answer = send_environment(handle.as_fd(), path, &owned(names), drop, send);
    answer.map(|()| sent.unwrap())
}

/// What the sender gives its caller for the declared `names` from the
/// store `handle` holds, which `path` names, `send` answering for the
/// transport: the names of the bindings it found, none where it gave none;
/// whether they had been given when `send` was asked to write, where it
/// was; and its answer.
#[cfg(target_os = "linux")]
type Handed = (Option<Vec<String>>, Option<bool>, Result<(), Refusal>);

#[cfg(target_os = "linux")]
fn handed_over(
    handle: &std::fs::File,
    path: &Path,
    names: &[String],
    send: impl FnOnce(&[u8]) -> Result<(), Refusal>,
) -> Handed {
    let found = std::cell::RefCell::new(None);
    let given = |bindings: Vec<BoundSecret>| {
        let named = bindings.iter().map(|bound| bound.name().to_owned());
        found.replace(Some(named.collect()));
    };
    let before = std::cell::Cell::new(None);
    let asked = |frame: &[u8]| {
        before.set(Some(found.borrow().is_some()));
        send(frame)
    };
    let answer = send_environment(std::os::fd::AsFd::as_fd(handle), path, names, given, asked);
    (found.into_inner(), before.get(), answer)
}

/// [`sending`] from the store holding `bytes`.
#[cfg(target_os = "linux")]
fn sent_from(bytes: &[u8], names: &[&str]) -> Result<Vec<u8>, Refusal> {
    let dir = tempfile::tempdir().unwrap();
    let path = store_at(dir.path(), "secrets.env", bytes, 0o600);
    sending(&std::fs::File::open(&path).unwrap(), &path, names)
}

#[cfg(target_os = "linux")]
#[test]
fn the_sender_frames_the_injectors_environment_of_the_declared_names_alone() {
    let store = b"DOCS_TOKEN=a \"quoted\" value\nOTHER=never sent\n";
    let body = br#"{"DOCS_TOKEN":"a \"quoted\" value"}"#;
    assert_eq!(sent_from(store, &["DOCS_TOKEN"]), Ok(handoff_frame(body)));
    // No name, no lookup: a store no reader would take still sends `{}`.
    let dir = tempfile::tempdir().unwrap();
    let broad = store_at(dir.path(), "broad.env", b"garbage", 0o644);
    let handle = std::fs::File::open(&broad).unwrap();
    assert_eq!(sending(&handle, &broad, &[]), Ok(handoff_frame(b"{}")));
    // Whatever the transport answers is the sender's answer, and the
    // bindings it looked up are given to its caller before the transport
    // is asked to write a byte, sent or not, so a write that stalls never
    // holds them back (operator ruling 2026-10-13); a lookup that refused
    // gives none, and asks for no write.
    let path = store_at(dir.path(), "secrets.env", store, 0o600);
    let handle = std::fs::File::open(&path).unwrap();
    let kept = |name: &str, send: fn(&[u8]) -> Result<(), Refusal>| {
        handed_over(&handle, &path, &owned(&[name]), send)
    };
    let token = Some(owned(&["DOCS_TOKEN"]));
    assert_eq!(
        kept("DOCS_TOKEN", |_| Err(Refusal::Exec)),
        (token.clone(), Some(true), Err(Refusal::Exec))
    );
    assert_eq!(kept("DOCS_TOKEN", |_| Ok(())), (token, Some(true), Ok(())));
    let not_in = format!(
        "secret 'MISSING' is not in the store at {} (brokkr system secrets set MISSING)",
        path.display()
    );
    assert_eq!(
        kept("MISSING", |_| Ok(())),
        (None, None, Err(Refusal::Name(not_in)))
    );
}

#[cfg(target_os = "linux")]
#[test]
fn the_sender_carries_decision_0012s_own_causes_from_the_admitted_handle() {
    let dir = tempfile::tempdir().unwrap();
    let missing = store_at(dir.path(), "missing.env", b"OTHER=value\n", 0o600);
    let broad = store_at(dir.path(), "broad.env", b"DOCS_TOKEN=value\n", 0o640);
    let raw = store_at(dir.path(), "raw.env", b"DOCS_TOKEN=\xff\xfe\n", 0o600);
    let shut = store_at(dir.path(), "shut.env", b"DOCS_TOKEN=value\n", 0o000);
    let cause = |path: &Path| {
        let handle = std::fs::File::open(path).unwrap();
        sending(&handle, path, &["DOCS_TOKEN"])
    };
    let name = |text: String| Err(Refusal::Name(text));
    let not_in = format!(
        "secret 'DOCS_TOKEN' is not in the store at {} (brokkr system secrets set DOCS_TOKEN)",
        missing.display()
    );
    assert_eq!(cause(&missing), name(not_in));
    let broad_text = format!(
        "refusing secrets store {}: permissions 640 are broader than 0600",
        broad.display()
    );
    assert_eq!(cause(&broad), name(broad_text));
    assert_eq!(
        cause(&raw),
        name("secret 'DOCS_TOKEN' is not valid UTF-8".into())
    );
    // A path handle to a store this user may not read: reopened through
    // the handle, the open itself refuses.
    let flags = rustix::fs::OFlags::PATH | rustix::fs::OFlags::CLOEXEC;
    let path_only = rustix::fs::open(&shut, flags, rustix::fs::Mode::empty()).unwrap();
    let unread = sending(&std::fs::File::from(path_only), &shut, &["DOCS_TOKEN"]);
    let denied = format!(
        "cannot read secrets store {}: Permission denied (os error 13)",
        shut.display()
    );
    assert_eq!(unread, name(denied));
}

#[cfg(target_os = "linux")]
#[test]
fn the_sender_refuses_a_frame_past_mb4s_bounds_and_sends_one_at_them() {
    // 256 bindings and a 1 MiB body are sent; one binding or one byte more
    // is the handoff cause.
    let names: Vec<String> = (0..=BINDINGS_MAX).map(|at| format!("N{at:03}")).collect();
    let store: String = names.iter().map(|name| format!("{name}=value\n")).collect();
    let declared: Vec<&str> = names.iter().map(String::as_str).collect();
    let most = sent_from(store.as_bytes(), &declared[..BINDINGS_MAX]).map(|frame| frame.len());
    // `{`, each `"N000":"value"` and the commas between them, and `}`.
    assert_eq!(most, Ok(4 + 2 + BINDINGS_MAX * 15 - 1));
    assert_eq!(
        sent_from(store.as_bytes(), &declared),
        Err(Refusal::Handoff)
    );
    // A frame refused is never written, and the bindings it would carry
    // are still given to the caller.
    let dir = tempfile::tempdir().unwrap();
    let path = store_at(dir.path(), "secrets.env", store.as_bytes(), 0o600);
    let handle = std::fs::File::open(&path).unwrap();
    let unsent = |frame: &[u8]| -> Result<(), Refusal> { panic!("sent {} bytes", frame.len()) };
    let (given, asked, answer) = handed_over(&handle, &path, &names, unsent);
    let given = given.map(|given| given.len());
    assert_eq!(
        (given, asked, answer),
        (Some(BINDINGS_MAX + 1), None, Err(Refusal::Handoff))
    );
    let fixed = br#"{"DOCS_TOKEN":""}"#.len();
    let value = |size: usize| format!("DOCS_TOKEN={}\n", "v".repeat(size));
    let at = sent_from(value(HANDOFF_MAX - fixed).as_bytes(), &["DOCS_TOKEN"]);
    assert_eq!(at.map(|frame| frame.len()), Ok(4 + HANDOFF_MAX));
    let over = sent_from(value(HANDOFF_MAX - fixed + 1).as_bytes(), &["DOCS_TOKEN"]);
    assert_eq!(over, Err(Refusal::Handoff));
}

#[cfg(not(target_os = "linux"))]
#[test]
fn off_linux_the_sender_reads_no_store_for_a_declared_name() {
    let dir = tempfile::tempdir().unwrap();
    let path = store_at(dir.path(), "secrets.env", b"DOCS_TOKEN=value\n", 0o600);
    let handle = std::fs::File::open(&path).unwrap();
    let send = |frame: &[u8]| -> Result<(), Refusal> { panic!("sent {} bytes", frame.len()) };
    let names = owned(&["DOCS_TOKEN"]);
    let given = |_: Vec<BoundSecret>| panic!("a store never read gave a binding");
    let answer = send_environment(
        std::os::fd::AsFd::as_fd(&handle),
        &path,
        &names,
        given,
        send,
    );
    let unread = format!("cannot read secrets store {}: unsupported", path.display());
    assert_eq!(answer, Err(Refusal::Name(unread)));
}

/// What the receiver does with `input` for the declared `names`, its fixed
/// environment `HOME` and `PATH`: its cause, and the exec it asked for, if
/// it reached one: the program, argv and environment, as text.
fn receiving(input: impl Read, names: &[&str]) -> (Refusal, Option<[Vec<String>; 3]>) {
    let fixed = [("HOME", "/runtime/home"), ("PATH", "/usr/bin")];
    let fixed = fixed.map(|(key, value)| (OsString::from(key), OsString::from(value)));
    let argv = owned(&["docs-mcp", "--stdio"]);
    let server = (Path::new("/opt/docs/bin/docs-mcp"), argv.as_slice());
    let text = |string: &CStr| string.to_str().unwrap().to_string();
    let mut asked = None;
    let exec = |program: &CStr, argv: &[&CStr], environment: &[&CStr]| {
        let each = |strings: &[&CStr]| strings.iter().map(|string| text(string)).collect();
        asked = Some([vec![text(program)], each(argv), each(environment)]);
    };
    let names = owned(names);
    let refusal = exec_confined_with(input, &names, fixed.to_vec(), server, || true, exec);
    (refusal, asked)
}

/// The exec a received `DOCS_TOKEN` of `value` asks for.
fn execed(value: &str) -> Option<[Vec<String>; 3]> {
    let environment = ["HOME=/runtime/home", "PATH=/usr/bin"].map(String::from);
    let environment = [environment.to_vec(), vec![format!("DOCS_TOKEN={value}")]].concat();
    Some([
        vec!["/opt/docs/bin/docs-mcp".to_string()],
        owned(&["docs-mcp", "--stdio"]),
        environment,
    ])
}

#[test]
fn the_receiver_execs_the_sealed_server_with_its_final_environment_alone() {
    let whole = handoff_frame(br#"{"DOCS_TOKEN":"value"}"#);
    let answer = receiving(whole.as_slice(), &["DOCS_TOKEN"]);
    assert_eq!(answer, (Refusal::Exec, execed("value")));
    // A frame at the bound, padded with the whitespace JSON allows.
    let mut padded = br#"{"DOCS_TOKEN":"value"}"#.to_vec();
    padded.resize(HANDOFF_MAX, b' ');
    let answer = receiving(handoff_frame(&padded).as_slice(), &["DOCS_TOKEN"]);
    assert_eq!(answer, (Refusal::Exec, execed("value")));
    // 256 bindings, each its own.
    let names: Vec<String> = (0..BINDINGS_MAX).map(|at| format!("N{at:03}")).collect();
    let body: serde_json::Map<String, serde_json::Value> = names
        .iter()
        .map(|name| (name.clone(), name.as_str().into()))
        .collect();
    let body = serde_json::to_vec(&body).unwrap();
    let declared: Vec<&str> = names.iter().map(String::as_str).collect();
    let (refusal, asked) = receiving(handoff_frame(&body).as_slice(), &declared);
    let environment = asked.map(|[_, _, environment]| environment.len());
    assert_eq!(
        (refusal, environment),
        (Refusal::Exec, Some(2 + BINDINGS_MAX))
    );
}

/// A reader of `bytes` that then fails, as a pipe still open at the
/// deadline does once the broker ends the box.
struct Stalled(std::io::Cursor<Vec<u8>>);

impl Read for Stalled {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self.0.read(buf)? {
            0 => Err(std::io::ErrorKind::TimedOut.into()),
            read => Ok(read),
        }
    }
}

#[test]
fn the_receiver_refuses_every_frame_but_one_whole_closed_one_and_execs_nothing() {
    let whole = handoff_frame(br#"{"DOCS_TOKEN":"value"}"#);
    let framed = |body: &str| handoff_frame(body.as_bytes());
    // A whole frame one byte past the bound, padded as JSON allows.
    let mut over = br#"{"DOCS_TOKEN":"value"}"#.to_vec();
    over.resize(HANDOFF_MAX + 1, b' ');
    let cases: [(&str, Vec<u8>); 15] = [
        ("empty", Vec::new()),
        ("length", whole[..2].to_vec()),
        ("over", handoff_frame(&over)),
        ("truncated", whole[..whole.len() - 1].to_vec()),
        ("trailing", [whole.clone(), vec![b'\n']].concat()),
        ("second", [whole.clone(), framed("{}")].concat()),
        ("partial second", [whole.clone(), vec![0, 0]].concat()),
        ("unknown", framed(r#"{"DOCS_TOKEN":"value","OTHER":"x"}"#)),
        ("missing", framed("{}")),
        ("renamed", framed(r#"{"OTHER":"value"}"#)),
        (
            "duplicate",
            framed(r#"{"DOCS_TOKEN":"value","DOCS_TOKEN":"value"}"#),
        ),
        ("deep", framed(r#"{"DOCS_TOKEN":{"a":{"b":{"c":"d"}}}}"#)),
        ("not an object", framed(r#"[["DOCS_TOKEN","value"]]"#)),
        ("NUL value", framed(r#"{"DOCS_TOKEN":"va\u0000lue"}"#)),
        ("NUL name", framed(r#"{"DOCS_TOKEN\u0000":"value"}"#)),
    ];
    for (case, input) in cases {
        let answer = receiving(input.as_slice(), &["DOCS_TOKEN"]);
        assert_eq!((case, answer), (case, (Refusal::Handoff, None)));
    }
    // A whole frame whose pipe stays open past the deadline never execs.
    let open = receiving(Stalled(std::io::Cursor::new(whole)), &["DOCS_TOKEN"]);
    assert_eq!(open, (Refusal::Handoff, None));
    // One binding past the bound refuses, though every name is declared.
    let names: Vec<String> = (0..=BINDINGS_MAX).map(|at| format!("N{at:03}")).collect();
    let many: serde_json::Map<String, serde_json::Value> = names
        .iter()
        .map(|name| (name.clone(), "v".into()))
        .collect();
    let declared: Vec<&str> = names.iter().map(String::as_str).collect();
    let count = handoff_frame(&serde_json::to_vec(&many).unwrap());
    assert_eq!(
        receiving(count.as_slice(), &declared),
        (Refusal::Handoff, None)
    );
    // A repeated name refuses as it is read, even where the names it is
    // held to repeat it too.
    let twice = framed(r#"{"DOCS_TOKEN":"value","DOCS_TOKEN":"value"}"#);
    let repeated = receiving(twice.as_slice(), &["DOCS_TOKEN", "DOCS_TOKEN"]);
    assert_eq!(repeated, (Refusal::Handoff, None));
    // Nor does a binding that would replace a fixed name.
    let home = receiving(framed(r#"{"HOME":"/work"}"#).as_slice(), &["HOME"]);
    assert_eq!(home, (Refusal::Handoff, None));
}

#[test]
fn the_exec_is_the_kernels_alone_and_only_once_the_box_is_prepared() {
    let whole = handoff_frame(br#"{"DOCS_TOKEN":"value"}"#);
    let names = owned(&["DOCS_TOKEN"]);
    let argv = owned(&["docs-mcp"]);
    let never = |_: &CStr, _: &[&CStr], _: &[&CStr]| panic!("no exec");
    // An unprepared box, an empty argv or a name with NUL never execs.
    let unprepared = (Path::new("/bin/true"), argv.as_slice());
    let answer = exec_confined_with(
        whole.as_slice(),
        &names,
        vec![],
        unprepared,
        || false,
        never,
    );
    assert_eq!(answer, Refusal::Exec);
    let empty = (Path::new("/bin/true"), &[][..]);
    let prepare = || panic!("prepared for no argv");
    assert_eq!(
        exec_confined_with(whole.as_slice(), &names, vec![], empty, prepare, never),
        Refusal::Exec
    );
    let nul = (Path::new("/bin/tr\0ue"), argv.as_slice());
    assert_eq!(
        exec_confined_with(whole.as_slice(), &names, vec![], nul, || true, never),
        Refusal::Exec
    );
    let nul_arg = owned(&["docs\0mcp"]);
    let nul_arg = (Path::new("/bin/true"), nul_arg.as_slice());
    assert_eq!(
        exec_confined_with(whole.as_slice(), &names, vec![], nul_arg, || true, never),
        Refusal::Exec
    );
    // The real exec of an absent program returns the boxed-exec cause. A
    // script the kernel will not run is the real box's to show: here a
    // shell's retry would replace this very process.
    let absent = (Path::new("/nonexistent/brokkr-u6c8"), argv.as_slice());
    let answer = exec_confined(whole.as_slice(), &names, vec![], absent, || true);
    assert_eq!(answer, Refusal::Exec);
}

#[cfg(target_os = "linux")]
#[test]
fn every_descriptor_above_the_standard_streams_is_sealed_before_the_exec_or_nothing_starts() {
    use super::handoff::sealing;
    use rustix::io::{fcntl_getfd, fcntl_setfd, FdFlags};
    let whole = handoff_frame(br#"{"DOCS_TOKEN":"value"}"#);
    let names = owned(&["DOCS_TOKEN"]);
    let argv = owned(&["docs-mcp"]);
    let server = (Path::new("/bin/true"), argv.as_slice());
    // A seal that fails, which may have left any descriptor open across
    // the exec, refuses as an unprepared box does, and neither execs; one
    // that holds, after a prepared box, execs once.
    let cases = [((true, false), 0), ((false, true), 0), ((true, true), 1)];
    for ((prepared, sealed), expected) in cases {
        let execs = std::cell::Cell::new(0);
        let exec = |_: &CStr, _: &[&CStr], _: &[&CStr]| execs.set(execs.get() + 1);
        let prepare = sealing(|| prepared, || sealed);
        let answer = exec_confined_with(whole.as_slice(), &names, vec![], server, prepare, exec);
        let case = (prepared, sealed);
        assert_eq!((case, answer, execs.get()), (case, Refusal::Exec, expected));
    }
    // An unprepared box is never sealed.
    let unprepared = sealing(|| false, || panic!("sealed an unprepared box"));
    assert!(!unprepared());
    // The real receiver seals every descriptor, one left open across an
    // exec included, before its exec, which here finds no program.
    let (kept, _writer) = std::io::pipe().unwrap();
    fcntl_setfd(&kept, FdFlags::empty()).unwrap();
    let absent = (Path::new("/nonexistent/brokkr-u6c8"), argv.as_slice());
    let answer = exec_confined(whole.as_slice(), &names, vec![], absent, || true);
    assert_eq!(
        (answer, fcntl_getfd(&kept)),
        (Refusal::Exec, Ok(FdFlags::CLOEXEC))
    );
}
