use super::TranscriptKind;

#[test]
fn every_transcript_kind_round_trips_its_wire_word() {
    // The match generated from these rows is exhaustive. Adding a kind
    // requires adding its wire spelling to the test.
    macro_rules! check_kinds {
        ($($variant:ident => $word:literal),+ $(,)?) => {
            let expected = |kind| match kind {
                $(TranscriptKind::$variant => $word),+
            };
            for kind in [$(TranscriptKind::$variant),+] {
                let word = expected(kind);
                assert_eq!(kind.as_str(), word);
                assert_eq!(TranscriptKind::parse(word), Some(kind));
            }
        };
    }

    check_kinds! {
        ClaudeSession => "claude-session",
        CodexThread => "codex-thread",
        DshSession => "dsh-session",
        AgyConversation => "agy-conversation",
        MuseSession => "muse-session",
        PiSession => "pi-session",
        OpencodeSession => "opencode-session",
        QoderSession => "qoder-session",
        GrokSession => "grok-session",
        None => "none",
    }
    assert_eq!(TranscriptKind::parse("other-session"), None);
    assert!(super::locator_matches_kind(
        TranscriptKind::QoderSession,
        "projects/slug/32786eb8-d649-4c35-9110-c8c87a1cdb7d.jsonl"
    ));
    assert!(!super::locator_matches_kind(
        TranscriptKind::QoderSession,
        ""
    ));
    assert!(super::locator_matches_kind(
        TranscriptKind::GrokSession,
        "0193f5a0-0000-7000-8000-00000000b002"
    ));
    assert!(!super::locator_matches_kind(
        TranscriptKind::GrokSession,
        "../0193f5a0-0000-7000-8000-00000000b002"
    ));
}
