//! Shipped Claude adapter multi-standing resume declaration checks (#226).

use std::path::Path;

use brokkr_runtime::agents::{Adapters, ResumeIdentity, ResumeStatus};

const EVIDENCE: &str = "docs/evidence/adapters/claude-resume-2-1-336.md";

#[test]
fn shipped_claude_adapter_declares_qualified_resume_shapes() {
    let adapters_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters");
    let adapters = Adapters::load(&adapters_dir).expect("shipped adapters load");
    let claude = adapters.adapter("claude").expect("claude adapter");

    for (name, expected_boundaries, expected_hands) in [
        ("boxed-workspace", vec!["namespace".to_string()], "boxed"),
        ("work-site", vec!["not applicable".to_string()], "none"),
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
                axis.as_deref().is_some_and(|text| text.contains(EVIDENCE)),
                "{name} evidence must cite {EVIDENCE}: {:?}",
                entry.evidence
            );
        }
    }

    let boxed = claude.resume.shape("boxed-workspace").unwrap();
    assert!(
        !boxed
            .boundaries
            .iter()
            .any(|b| b == "seatbelt" || b == "container"),
        "unmeasured macOS seatbelt and container boundaries stay omitted: {:?}",
        boxed.boundaries
    );
}
