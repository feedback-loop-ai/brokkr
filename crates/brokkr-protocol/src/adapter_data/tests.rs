use std::collections::BTreeSet;

use crate::native_controls::SealedBoundary;

use super::{
    resume_shape_covers, ClaudeRejoinStanding, CodexRejoinStanding, CLAUDE_REJOIN_STANDINGS,
    CODEX_REJOIN_STANDINGS, REJOIN_SEAT_CLASS,
};

#[test]
fn resume_shape_covers_requires_class_boundary_and_hands() {
    assert_eq!(REJOIN_SEAT_CLASS, "work");
    assert!(resume_shape_covers(
        &[REJOIN_SEAT_CLASS],
        &["namespace"],
        Some("boxed"),
        REJOIN_SEAT_CLASS,
        "namespace",
        "boxed",
    ));
    assert!(!resume_shape_covers(
        &["gate"],
        &["namespace"],
        Some("boxed"),
        "work",
        "namespace",
        "boxed",
    ));
    assert!(!resume_shape_covers(
        &["work"],
        &["not applicable"],
        Some("boxed"),
        "work",
        "namespace",
        "boxed",
    ));
    assert!(!resume_shape_covers(
        &["work"],
        &["namespace"],
        Some("none"),
        "work",
        "namespace",
        "boxed",
    ));
    assert!(!resume_shape_covers(
        &["work"],
        &["namespace"],
        None,
        "work",
        "namespace",
        "boxed",
    ));
}

#[test]
fn claude_rejoin_standings_pairs_boxed_and_unboxed_work_shapes() {
    assert_eq!(
        CLAUDE_REJOIN_STANDINGS,
        [
            ClaudeRejoinStanding::BoxedNamespace,
            ClaudeRejoinStanding::BoxedSeatbelt,
            ClaudeRejoinStanding::BoxedContainer,
            ClaudeRejoinStanding::Unboxed,
        ]
    );
    let rows: Vec<((&str, &str), &str)> = CLAUDE_REJOIN_STANDINGS
        .iter()
        .map(|s| ((s.boundary_word(), s.hands_word()), s.resume_shape()))
        .collect();
    assert_eq!(
        rows,
        [
            (("namespace", "boxed"), "boxed-workspace"),
            (("seatbelt", "boxed"), "boxed-workspace"),
            (("container", "boxed"), "boxed-workspace"),
            (("not applicable", "none"), "work-site"),
        ]
    );
    let keys: BTreeSet<(&str, &str)> = CLAUDE_REJOIN_STANDINGS
        .iter()
        .map(|s| (s.boundary_word(), s.hands_word()))
        .collect();
    assert_eq!(keys.len(), CLAUDE_REJOIN_STANDINGS.len());
    let boxed_boundaries: &[&str] = &["namespace", "seatbelt", "container"];
    let work_site_boundaries: &[&str] = &["not applicable"];
    for standing in CLAUDE_REJOIN_STANDINGS {
        let boundary = standing.boundary_word();
        let hands = standing.hands_word();
        assert_eq!(ClaudeRejoinStanding::parse(boundary, hands), Some(standing));
        let (own_boundaries, own_hands, other_boundaries, other_hands) = match standing {
            ClaudeRejoinStanding::BoxedNamespace
            | ClaudeRejoinStanding::BoxedSeatbelt
            | ClaudeRejoinStanding::BoxedContainer => {
                (boxed_boundaries, "boxed", work_site_boundaries, "none")
            }
            ClaudeRejoinStanding::Unboxed => {
                (work_site_boundaries, "none", boxed_boundaries, "boxed")
            }
        };
        assert!(resume_shape_covers(
            &[REJOIN_SEAT_CLASS],
            own_boundaries,
            Some(own_hands),
            REJOIN_SEAT_CLASS,
            boundary,
            hands,
        ));
        assert!(!resume_shape_covers(
            &[REJOIN_SEAT_CLASS],
            other_boundaries,
            Some(other_hands),
            REJOIN_SEAT_CLASS,
            boundary,
            hands,
        ));
    }
    for (boundary, hands) in [
        ("namespace", "none"),
        ("seatbelt", "none"),
        ("container", "none"),
        ("not applicable", "boxed"),
        ("harness", "none"),
        ("harness", "boxed"),
        ("open", "none"),
        ("open", "boxed"),
        ("", ""),
    ] {
        assert_eq!(
            ClaudeRejoinStanding::parse(boundary, hands),
            None,
            "impossible or unlisted standing must not parse: ({boundary}, {hands})"
        );
    }
    assert_eq!(
        ClaudeRejoinStanding::boxed(SealedBoundary::Namespace),
        Some(ClaudeRejoinStanding::BoxedNamespace)
    );
    assert_eq!(
        ClaudeRejoinStanding::boxed(SealedBoundary::Seatbelt),
        Some(ClaudeRejoinStanding::BoxedSeatbelt)
    );
    assert_eq!(
        ClaudeRejoinStanding::boxed(SealedBoundary::Container),
        Some(ClaudeRejoinStanding::BoxedContainer)
    );
    assert_eq!(ClaudeRejoinStanding::boxed(SealedBoundary::Harness), None);
    assert_eq!(ClaudeRejoinStanding::boxed(SealedBoundary::Open), None);
}

#[test]
fn codex_rejoin_standings_bind_each_coordinate_to_its_exact_shape() {
    assert_eq!(
        CODEX_REJOIN_STANDINGS.map(|s| (s, s.boundary(), s.hands(), s.shape())),
        [
            (
                CodexRejoinStanding::WorkSiteHarness,
                "harness",
                "none",
                "work-site",
            ),
            (
                CodexRejoinStanding::WorkSiteInline,
                "not applicable",
                "none",
                "work-site",
            ),
            (
                CodexRejoinStanding::BoxedNamespace,
                "namespace",
                "boxed",
                "boxed-workspace",
            ),
        ]
    );
    for standing in CODEX_REJOIN_STANDINGS {
        assert_eq!(
            CodexRejoinStanding::lookup(standing.boundary(), standing.hands()),
            Some(standing)
        );
    }
    for (boundary, hands) in [
        ("open", "none"),
        ("open", "boxed"),
        ("harness", "boxed"),
        ("not applicable", "boxed"),
        ("namespace", "none"),
        ("seatbelt", "boxed"),
        ("container", "boxed"),
        ("", "none"),
    ] {
        assert_eq!(
            CodexRejoinStanding::lookup(boundary, hands),
            None,
            "{boundary} / {hands}"
        );
    }
}

#[test]
fn dsh_rejoin_standings_pair_exact_boundary_hands_and_shape() {
    use super::{DshRejoinStanding, DSH_REJOIN_STANDINGS};

    assert_eq!(
        DSH_REJOIN_STANDINGS,
        [
            DshRejoinStanding::HeadlessBoxedNamespace,
            DshRejoinStanding::HeadlessWork,
        ]
    );
    assert_eq!(
        DshRejoinStanding::HeadlessBoxedNamespace.boundary(),
        "namespace"
    );
    assert_eq!(DshRejoinStanding::HeadlessBoxedNamespace.hands(), "boxed");
    assert_eq!(
        DshRejoinStanding::HeadlessBoxedNamespace.shape(),
        "headless-boxed"
    );
    assert_eq!(DshRejoinStanding::HeadlessWork.boundary(), "not applicable");
    assert_eq!(DshRejoinStanding::HeadlessWork.hands(), "none");
    assert_eq!(DshRejoinStanding::HeadlessWork.shape(), "headless-work");

    assert_eq!(
        DshRejoinStanding::parse("namespace", "boxed"),
        Some(DshRejoinStanding::HeadlessBoxedNamespace)
    );
    assert_eq!(
        DshRejoinStanding::parse("not applicable", "none"),
        Some(DshRejoinStanding::HeadlessWork)
    );
    for (boundary, hands) in [
        ("namespace", "none"),
        ("not applicable", "boxed"),
        ("seatbelt", "boxed"),
        ("container", "boxed"),
        ("harness", "none"),
        ("", "none"),
    ] {
        assert_eq!(
            DshRejoinStanding::parse(boundary, hands),
            None,
            "unlisted ({boundary:?}, {hands:?}) must decline"
        );
    }
}

#[test]
fn recorded_dsh_resume_boundaries_keep_unknown_distinct_from_no_hands() {
    use super::ResumeBoundary;
    use brokkr_core::realms::Boundary;

    for (word, expected) in [
        (
            "namespace",
            Some(ResumeBoundary::Bounded(Boundary::Namespace)),
        ),
        ("not applicable", Some(ResumeBoundary::NoHands)),
        ("unknown", None),
    ] {
        assert_eq!(ResumeBoundary::from_recorded(word), expected);
    }
}

#[test]
fn dsh_session_ids_limit_the_full_identifier_to_eighty_bytes() {
    use super::plain_dsh_session_id;

    let longest = "s".repeat(80);
    assert!(plain_dsh_session_id(&longest));
    assert!(!plain_dsh_session_id(&format!("{longest}1")));
}

#[test]
fn qoder_transcript_kind_is_declared_and_parsed() {
    use crate::adapter_data::TranscriptKind;
    use crate::{
        DeclaredTranscriptKind, InvalidDeclaredRootSessionKind, InvalidDeclaredTranscriptKind,
    };

    assert_eq!(TranscriptKind::QoderSession.label(), "qoder-session");
    let kind = DeclaredTranscriptKind::parse("qoder-session").unwrap();
    assert_eq!(kind, DeclaredTranscriptKind::QoderSession);
    assert_eq!(
        DeclaredTranscriptKind::parse(""),
        Err(InvalidDeclaredTranscriptKind)
    );
    let mut map = serde_json::Map::new();
    kind.write_into(&mut map);
    assert_eq!(map["declared_transcript_kind"], "qoder-session");
    assert_eq!(
        DeclaredTranscriptKind::read_from(&serde_json::json!({
            "resume_context": map
        }))
        .unwrap(),
        Some(DeclaredTranscriptKind::QoderSession)
    );
    let mut root_map = serde_json::Map::new();
    kind.write_root_session_into(&mut root_map);
    assert_eq!(root_map["declared_root_session_kind"], "qoder-session");
    assert_eq!(
        DeclaredTranscriptKind::read_root_session_from(&serde_json::json!({
            "resume_context": root_map
        }))
        .unwrap(),
        Some(DeclaredTranscriptKind::QoderSession)
    );
    assert_eq!(
        DeclaredTranscriptKind::read_root_session_from(&serde_json::json!({
            "resume_context": {"declared_root_session_kind": 7}
        })),
        Err(InvalidDeclaredRootSessionKind)
    );
    assert!(!kind.is_agy_conversation());
    use crate::adapter_data::AdapterKind;
    for driver in [AdapterKind::Qoder, AdapterKind::Pi] {
        assert_eq!(
            driver.kept_rejoin_standings(),
            &[
                (("not applicable", "none"), "print-work-site"),
                (("namespace", "boxed"), "print-work-site-boxed"),
            ]
        );
        assert_eq!(
            driver.kept_rejoin_standing(),
            driver.kept_rejoin_standings().first().copied()
        );
    }
    assert_eq!(
        AdapterKind::Opencode.kept_rejoin_standings(),
        &[
            (("not applicable", "none"), "work-site"),
            (("namespace", "boxed"), "work-site-boxed"),
        ]
    );
    assert!(AdapterKind::Exec.kept_rejoin_standing().is_none());
    assert!(AdapterKind::Exec.kept_rejoin_standings().is_empty());
}

#[test]
fn vibe_rejoin_shapes_match_their_standings() {
    use crate::adapter_data::AdapterKind;
    assert_eq!(
        AdapterKind::Vibe.kept_rejoin_standings(),
        &[
            (("not applicable", "none"), "vibe-work-site"),
            (("namespace", "boxed"), "vibe-work-site-boxed"),
        ]
    );
}

#[test]
fn grok_transcript_kind_is_declared_and_parsed() {
    use crate::adapter_data::{AdapterKind, TranscriptKind};
    use crate::DeclaredTranscriptKind;

    assert_eq!(TranscriptKind::GrokSession.label(), "grok-session");
    let kind = DeclaredTranscriptKind::parse("grok-session").unwrap();
    assert_eq!(kind, DeclaredTranscriptKind::GrokSession);
    let mut map = serde_json::Map::new();
    kind.write_into(&mut map);
    assert_eq!(map["declared_transcript_kind"], "grok-session");
    assert_eq!(
        DeclaredTranscriptKind::read_from(&serde_json::json!({
            "resume_context": map
        }))
        .unwrap(),
        Some(DeclaredTranscriptKind::GrokSession)
    );
    let mut root_map = serde_json::Map::new();
    kind.write_root_session_into(&mut root_map);
    assert_eq!(root_map["declared_root_session_kind"], "grok-session");
    assert_eq!(
        DeclaredTranscriptKind::read_root_session_from(&serde_json::json!({
            "resume_context": root_map
        }))
        .unwrap(),
        Some(DeclaredTranscriptKind::GrokSession)
    );
    assert_eq!(
        AdapterKind::Grok.kept_rejoin_standing(),
        Some((("not applicable", "none"), "print-work-site"))
    );
    assert_eq!(
        AdapterKind::Grok.kept_rejoin_standings(),
        &[
            (("not applicable", "none"), "print-work-site"),
            (("namespace", "boxed"), "print-work-site-boxed")
        ]
    );
    assert!(AdapterKind::Grok.keeps_sessions_in_engine_tree());
}
