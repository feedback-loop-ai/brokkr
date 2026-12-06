//! Unit tests for `bundle::replay` compile-time guards and manifest pinning
//! (proposed decision 0140, #434).

use std::collections::BTreeMap;

use brokkr_core::replay::ReplayMode;
use serde_json::json;

use super::{pin_manifest, refuse_deduplicates, validate_inline_single, ReplaySiteContext};
use crate::bundle::SiteFacts;

#[test]
fn replay_compile_guards_refuse_every_disallowed_site_context_and_raw_command() {
    let dedup = json!({"replay": "deduplicates"});
    for (ctx, fragment) in [
        (ReplaySiteContext::Agent, "an agent"),
        (ReplaySiteContext::Panel, "panel"),
        (ReplaySiteContext::Sequence, "sequence"),
        (ReplaySiteContext::Select, "select container"),
        (ReplaySiteContext::WrappedVerify, "wraps it into a sequence"),
    ] {
        let err = refuse_deduplicates("work", &dedup, ctx).unwrap_err();
        assert!(err.to_string().contains(fragment), "{ctx:?}: {err}");
    }
    assert!(refuse_deduplicates(
        "work",
        &json!({"replay": "bogus"}),
        ReplaySiteContext::Agent
    )
    .is_err());
    assert!(
        refuse_deduplicates("work", &json!({"replay": true}), ReplaySiteContext::Agent).is_err()
    );
    let raw_err = validate_inline_single("work", &dedup, &["/bin/sh".into()]).unwrap_err();
    assert!(raw_err.to_string().contains("exec"), "{raw_err}");
    let exec_ok = [
        "brokkr",
        "driver",
        "exec",
        "--",
        "echo",
        "{idempotency_key}",
    ]
    .map(String::from);
    assert_eq!(
        validate_inline_single("work", &dedup, &exec_ok).unwrap(),
        ReplayMode::Deduplicates
    );
    let exec_miss = ["brokkr", "driver", "exec", "--", "true"].map(String::from);
    assert!(validate_inline_single("work", &dedup, &exec_miss).is_err());
    let harness = ["brokkr", "driver", "claude", "--", "x"].map(String::from);
    assert!(validate_inline_single("work", &dedup, &harness).is_err());
    assert!(validate_inline_single("work", &json!({"replay": 1}), &exec_ok).is_err());
    let mut sites: BTreeMap<String, SiteFacts> = BTreeMap::new();
    sites.entry("work".to_string()).or_default().replay = ReplayMode::Deduplicates;
    let mut manifest = json!({});
    pin_manifest(&sites, &mut manifest);
    assert_eq!(manifest["replay"], json!({"work": "deduplicates"}));
}

#[test]
fn dialect_wrapped_verify_refuses_deduplicates_during_seat_assembly() {
    let dir = tempfile::tempdir().unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::create_dir_all(dir.path().join("roles")).unwrap();
    std::fs::write(dir.path().join("roles/role.md"), "role\n").unwrap();
    let dialect = crate::dialect::Dialect::load(&root.join("dialects/openspec.json"))
        .unwrap()
        .0;
    let verify = json!({
        "results": ["pass", "fail"],
        "role": "roles/role.md",
        "replay": "deduplicates",
        "driver": {"command": ["brokkr", "driver", "exec", "--", "echo", "{idempotency_key}"]}
    });
    let (config, policy) = crate::bundle::tests::dialect_config(verify);
    std::fs::write(dir.path().join("bundle.json"), config.to_string()).unwrap();
    std::fs::write(dir.path().join("policy.json"), policy.to_string()).unwrap();
    let err = crate::bundle::Bundle::compile_with_realm(
        dir.path(),
        &root.join("agents"),
        &root.join("adapters"),
        None,
        Some(&dialect),
        brokkr_core::realms::Boundary::Namespace,
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("wraps it into a sequence"),
        "unexpected error: {err}"
    );
}
