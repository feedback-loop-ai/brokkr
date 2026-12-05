//! Shipped Claude adapter multi-standing resume declaration checks (#226).

use std::path::Path;

use brokkr_runtime::agents::{Adapters, ResumeIdentity, ResumeStatus};

#[test]
fn shipped_claude_adapter_declares_honest_unmeasured_work_site_shape() {
    let adapters_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters");
    let adapters = Adapters::load(&adapters_dir).expect("shipped adapters load");
    let claude = adapters.adapter("claude").expect("claude adapter");
    let entry = claude
        .resume
        .shape("work-site")
        .expect("claude declares work-site resume shape");
    assert_eq!(entry.status, ResumeStatus::Unmeasured);
    assert!(
        matches!(entry.identity, ResumeIdentity::Unknown { .. }),
        "unmeasured work-site identity must be Unknown: {:?}",
        entry.identity
    );
    assert_eq!(entry.classes, vec!["work".to_string()]);
    assert_eq!(entry.boundaries, vec!["not applicable".to_string()]);
    assert_eq!(entry.hands, "none");
    assert!(
        entry.evidence.interface.is_none()
            && entry.evidence.restrictions.is_none()
            && entry.evidence.root.is_none()
            && entry.evidence.accounting.is_none(),
        "unknown-identity work-site claims no versioned evidence: {:?}",
        entry.evidence
    );
    assert!(
        entry
            .reason
            .as_deref()
            .is_some_and(|why| why.contains("main does not perform")),
        "claude work-site names its non-shipping disposition"
    );
}
