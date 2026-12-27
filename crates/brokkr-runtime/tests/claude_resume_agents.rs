//! Shipped Claude adapter multi-standing resume declaration checks (#226).

use std::path::Path;

use brokkr_runtime::agents::{Adapters, ResumeIdentity, ResumeStatus};

use crate::citation_token::contains_token;

const EVIDENCE: &str = "docs/evidence/adapters/claude-resume-2-1-336.md";

#[test]
fn shipped_claude_adapter_declares_qualified_resume_shapes() {
    let adapters_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters");
    let adapters = Adapters::load(&adapters_dir).expect("shipped adapters load");
    let claude = adapters.adapter("claude").expect("claude adapter");

    for (name, expected_boundaries, expected_hands, semver_compatible) in [
        (
            "boxed-workspace",
            vec!["namespace".to_string()],
            "boxed",
            true,
        ),
        (
            "work-site",
            vec!["not applicable".to_string()],
            "none",
            false,
        ),
    ] {
        let entry = claude
            .resume
            .shape(name)
            .unwrap_or_else(|| panic!("claude declares {name} resume shape"));
        assert_eq!(entry.status, ResumeStatus::Supported, "{name}");
        assert_eq!(
            entry.identity,
            ResumeIdentity::Measured {
                version: "2.1.336".into(),
                applies_to: "2.1.336".into(),
                wrapper_digest: None,
                semver_compatible,
            },
            "{name}"
        );
        assert_eq!(entry.classes, vec!["work".to_string()], "{name}");
        assert_eq!(entry.boundaries, expected_boundaries, "{name}");
        assert_eq!(entry.hands, expected_hands, "{name}");
        assert!(entry.reason.is_none(), "{name} omits unmeasured reason");
        for axis in [
            &entry.evidence.interface,
            &entry.evidence.restrictions,
            &entry.evidence.root,
            &entry.evidence.accounting,
        ] {
            assert!(
                axis.as_deref()
                    .is_some_and(|text| contains_token(text, EVIDENCE)),
                "{name} evidence must cite {EVIDENCE}: {:?}",
                entry.evidence
            );
        }
    }
}

#[test]
fn resume_evidence_citation_requires_prose_delimiters() {
    for rejected in [
        format!("{EVIDENCE}.bak (2026-12-08)"),
        format!("{EVIDENCE}~ (2026-12-08)"),
        format!("{EVIDENCE}+backup"),
        format!("{EVIDENCE}é"),
        format!("{EVIDENCE}/old"),
        format!("{EVIDENCE}-copy"),
        format!("{EVIDENCE}_2"),
        format!("{EVIDENCE}.(old)"),
        format!("({EVIDENCE}.bak)"),
        format!("({EVIDENCE}~)"),
        format!("old/{EVIDENCE} (2026-12-08)"),
        format!("é{EVIDENCE}"),
    ] {
        assert!(
            !contains_token(&rejected, EVIDENCE),
            "non-exact evidence path must be rejected: {rejected}"
        );
    }
    for accepted in [
        EVIDENCE.to_owned(),
        format!("{EVIDENCE} (2026-12-08)"),
        format!("({EVIDENCE})"),
        format!("{EVIDENCE}."),
        format!("{EVIDENCE}. Next sentence"),
        format!("({EVIDENCE}.)"),
        format!("{EVIDENCE},"),
        format!("{EVIDENCE}:"),
        format!("See\u{a0}{EVIDENCE}\u{a0}for details"),
    ] {
        assert!(
            contains_token(&accepted, EVIDENCE),
            "exact evidence citation must be accepted: {accepted}"
        );
    }
}
