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
                scope,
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
