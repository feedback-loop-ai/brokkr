use super::*;

#[test]
fn config_fields_preserve_bare_empty_and_multiline_values() {
    for (listing, prefix, scope) in [
        (Listing::OwnFile, b"".as_slice(), None),
        (Listing::IncludingFile, b"", None),
        (Listing::Guard, b"local\0", Some(ListedScope::Local)),
    ] {
        let cases = [
            (b"example.a\0".as_slice(), ConfigValue::Bare),
            (b"example.b\n\0", ConfigValue::Explicit(Vec::new())),
            (
                b"example.c\nfirst\nsecond\0",
                ConfigValue::Explicit(b"first\nsecond".to_vec()),
            ),
        ];
        let mut bytes = Vec::new();
        let mut expected = Vec::new();
        for ((entry, value), key) in cases
            .into_iter()
            .zip(["example.a", "example.b", "example.c"])
        {
            bytes.extend_from_slice(prefix);
            bytes.extend_from_slice(entry);
            expected.push(ConfigEntry {
                source: scope.map_or(ConfigSource::File, ConfigSource::Guard),
                key: key.as_bytes().to_vec(),
                value,
            });
        }
        assert_eq!(
            ConfigListing::parse(&bytes, listing),
            Ok(ConfigListing(expected))
        );
        bytes.pop();
        assert_eq!(
            ConfigListing::parse(&bytes, listing),
            Err(AnswerShape::IncompleteRecord)
        );
    }
    for broken in [b"local\0".as_slice(), b"local\0\0", b"local\0\nvalue\0"] {
        assert_eq!(
            ConfigListing::guard(broken),
            Err(AnswerShape::IncompleteRecord)
        );
    }
    assert_eq!(
        ConfigListing::guard(b"other\0example.a\0"),
        Err(AnswerShape::UnknownScope)
    );
}

#[test]
fn git_boolean_is_conservative_for_bare_and_unknown_values() {
    for (value, enabled) in [
        ("", true),
        ("\n", false),
        ("\nfalse", false),
        ("\nNO", false),
        ("\noff", false),
        ("\n0", false),
        ("\ntrue", true),
        ("\nyes", true),
        ("\n1", true),
        ("\n2", true),
        ("\nunknown", true),
    ] {
        let entry = format!("extensions.worktreeconfig{value}\0");
        let file = ConfigListing::parse(entry.as_bytes(), Listing::OwnFile).unwrap();
        assert_eq!(file.enables_worktree_config(), enabled, "{value:?}");
        let scoped = ConfigListing::guard(format!("local\0{entry}").as_bytes()).unwrap();
        assert_eq!(scoped.refuses_worktree_config(), enabled, "{value:?}");
    }
}

#[test]
fn stage_and_ignored_require_complete_raw_paths() {
    let record = format!("160000 {} 0\tdir/with\ttab\0", "f".repeat(64));
    let stage = IndexStage::parse(record.as_bytes()).unwrap();
    assert_eq!(stage.gitlinks, BTreeSet::from([b"dir/with\ttab".to_vec()]));
    assert_eq!(
        stage.tracked,
        BTreeSet::from([b"dir".to_vec(), b"dir/with\ttab".to_vec()])
    );
    assert_eq!(
        IndexStage::parse(record.trim_end_matches('\0').as_bytes()),
        Err(AnswerShape::IncompleteRecord)
    );
    assert_eq!(
        IndexStage::parse(b"160000 invalid 0\tpath\0"),
        Err(AnswerShape::UnknownLine)
    );
    assert_eq!(
        Ignored::parse(b"dir/\0file-\xff\0"),
        Ok(Ignored(BTreeSet::from([
            b"dir".to_vec(),
            b"file-\xff".to_vec()
        ])))
    );
    assert_eq!(
        Ignored::parse(b"dir/\0file"),
        Err(AnswerShape::IncompleteRecord)
    );
}

#[test]
fn report_preserves_origins_scopes_and_complete_fields() {
    let rows = b"local\0file:.git/config\0sample.a\0worktree\0file:tools/cfg\0sample.b\n\0command\0command line:\0sample.c\nx\ny\0";
    let report = ConfigListing::report(rows).unwrap();
    let file = |path: &str| ConfigOrigin::File(SpelledPath::observed(Path::new(path)));
    let row = |scope, origin, key: &str, value| ConfigEntry {
        source: ConfigSource::Report(scope, origin),
        key: key.as_bytes().to_vec(),
        value,
    };
    assert_eq!(
        report.0,
        [
            row(
                ListedScope::Local,
                file(".git/config"),
                "sample.a",
                ConfigValue::Bare
            ),
            row(
                ListedScope::Worktree,
                file("tools/cfg"),
                "sample.b",
                ConfigValue::Explicit(vec![])
            ),
            row(
                ListedScope::Command,
                ConfigOrigin::CommandLine,
                "sample.c",
                ConfigValue::Explicit(b"x\ny".to_vec())
            ),
        ]
    );
    assert_eq!(
        report.reported_worktree_file(),
        Some(Path::new("tools/cfg"))
    );
    for bytes in [
        b"system\0".as_slice(),
        b"system\0file:",
        b"system\0file:\0",
        b"global\0file:a\0",
        &rows[..rows.len() - 1],
    ] {
        assert_eq!(
            ConfigListing::report(bytes),
            Err(AnswerShape::IncompleteRecord)
        );
    }
    assert_eq!(
        ConfigListing::report(b"worktree\0command line:\0sample.x\0"),
        Err(AnswerShape::UnknownOrigin)
    );
}

#[test]
fn route_answers_keep_path_bytes_and_reject_partial_records() {
    use AnswerShape::{IncompleteRecord, UnknownLine, UnparsableVersion};
    assert_eq!(directory(b"/a\nb\n\n"), Ok(PathBuf::from("/a\nb\n")));
    assert_eq!(directory(b"/a"), Err(IncompleteRecord));
    for raw in [b"\n".as_slice(), b"/a\0\n"] {
        assert_eq!(directory(raw), Err(UnknownLine));
    }
    assert_eq!(
        global_paths(b"/a\n/b\n"),
        Ok(vec![PathBuf::from("/a"), PathBuf::from("/b")])
    );
    assert_eq!(global_paths(b"relative\n"), Err(UnknownLine));
    for (version, available) in [
        ("2.41.1", false),
        ("2.42.0 (Apple Git-1)", true),
        ("3.0", true),
    ] {
        assert_eq!(
            GitVersion::parse(format!("git version {version}\n").as_bytes())
                .unwrap()
                .reports_global(),
            available
        );
    }
    for version in [
        "other",
        "git version 1.2",
        "git version 1\n",
        "git version 2.x\n",
        "git version 2.3\nextra\n",
    ] {
        assert_eq!(
            GitVersion::parse(version.as_bytes()),
            Err(UnparsableVersion)
        );
    }
    assert_eq!(
        WorktreeList::parse(
            b"worktree /a\nb\0bare\0\0worktree /b\0HEAD abc\0detached\0locked reason\0\0"
        ),
        Ok(WorktreeList(vec![
            Worktree {
                path: "/a\nb".into(),
                bare: true
            },
            Worktree {
                path: "/b".into(),
                bare: false
            }
        ]))
    );
    for broken in [b"worktree /a\0HEAD".as_slice(), b"worktree /a\0HEAD abc\0"] {
        assert_eq!(WorktreeList::parse(broken), Err(IncompleteRecord));
    }
    for bad in [
        b"worktree a\0\0".as_slice(),
        b"worktree /a\0other\0\0",
        b"other\0\0",
    ] {
        assert_eq!(WorktreeList::parse(bad), Err(UnknownLine));
    }
}

#[test]
fn alternates_decode_the_path_quoted_by_git() {
    use crate::hands::git::corpus::{Layout, Ordinary};
    let f = Layout::Ordinary(Ordinary::Plain).build();
    let target = f.root.join("tab\tand-quote\"");
    std::fs::create_dir(&target).unwrap();
    std::fs::write(
        f.repo.join(".git/objects/info/alternates"),
        format!("{}\n", target.display()),
    )
    .unwrap();
    let out = f.output(&f.repo, &["count-objects", "-v"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.ends_with(b"tab\\tand-quote\\\"\"\n"));
    assert_eq!(
        CountObjects::parse(&out.stdout),
        Ok(CountObjects(vec![target]))
    );
    assert_eq!(
        unquote(br#""\a\b\t\n\v\f\r\\\"\377""#),
        Ok(b"\x07\x08\t\n\x0b\x0c\r\\\"\xff".to_vec())
    );
    for (bad, shape) in [
        ("other", AnswerShape::IncompleteRecord),
        ("other\n", AnswerShape::UnknownLine),
        ("count:\n", AnswerShape::UnknownLine),
        ("alternate: relative\n", AnswerShape::UnknownLine),
        ("alternate: \"/missing\n", AnswerShape::IncompleteRecord),
        ("alternate: \"/\\0\"\n", AnswerShape::IncompleteRecord),
        ("alternate: \"/\\x\"\n", AnswerShape::UnknownLine),
        ("alternate: \"/\\08a\"\n", AnswerShape::UnknownLine),
        ("alternate: \"/a\"b\"\n", AnswerShape::UnknownLine),
        ("key: \n", AnswerShape::UnknownLine),
        (": value\n", AnswerShape::UnknownLine),
    ] {
        assert_eq!(CountObjects::parse(bad.as_bytes()), Err(shape));
    }
}

#[test]
fn index_stage_rejects_empty_fields_and_invalid_headers() {
    let oid40 = "0123456789abcdef0123456789abcdef01234567";
    let bad_oid_hex = "0123456789abcdef0123456789abcdef0123456g";
    for (raw, shape) in [
        (
            format!("100644 {oid40} 0\t\0"),
            AnswerShape::IncompleteRecord,
        ),
        ("100644  0\ta\0".to_string(), AnswerShape::IncompleteRecord),
        (
            format!("100644 {oid40} \ta\0"),
            AnswerShape::IncompleteRecord,
        ),
        (
            format!("100644 {oid40} 0 extra\ta\0"),
            AnswerShape::UnknownLine,
        ),
        (format!("10064 {oid40} 0\ta\0"), AnswerShape::UnknownLine),
        (format!("100648 {oid40} 0\ta\0"), AnswerShape::UnknownLine),
        (
            "100644 deadbeef 0\ta\0".to_string(),
            AnswerShape::UnknownLine,
        ),
        (
            format!("100644 {bad_oid_hex} 0\ta\0"),
            AnswerShape::UnknownLine,
        ),
        (format!("100644 {oid40} 4\ta\0"), AnswerShape::UnknownLine),
    ] {
        assert_eq!(IndexStage::parse(raw.as_bytes()), Err(shape), "raw={raw:?}");
    }
}
