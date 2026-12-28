use serde_json::json;

use super::{
    attempt_of, record_of, validate_bytes, AgentsMdContentError, AgentsMdPresent, AgentsMdRecord,
    AgentsMdRecordError, FILENAME, MAX_BYTES, SITES_FIELD,
};
use crate::canonical::sha256_bytes;

#[test]
fn validate_bytes_accepts_valid_utf8_up_to_cap_and_computes_digest() {
    assert_eq!(FILENAME, "AGENTS.md");
    let body = b"# Repo rules\nUse cargo test.\n";
    let doc = validate_bytes(body).unwrap();
    assert_eq!(doc.text(), "# Repo rules\nUse cargo test.\n");
    let expected_sha = sha256_bytes(body);
    let expected_present = AgentsMdPresent::new(expected_sha.clone(), body.len()).unwrap();
    assert_eq!(
        doc.record(),
        AgentsMdRecord::Present(expected_present.clone())
    );
    assert_eq!(expected_present.sha256(), expected_sha);
    assert_eq!(expected_present.bytes(), body.len());
    assert_eq!(expected_present.short_digest(), &expected_sha[..12]);

    let at_cap = vec![b'x'; MAX_BYTES];
    let capped = validate_bytes(&at_cap).unwrap();
    assert_eq!(
        capped.record(),
        AgentsMdRecord::Present(AgentsMdPresent::new(sha256_bytes(&at_cap), MAX_BYTES).unwrap())
    );

    let empty = validate_bytes(b"").unwrap();
    assert_eq!(empty.text(), "");
    assert_eq!(
        empty.record(),
        AgentsMdRecord::Present(AgentsMdPresent::new(sha256_bytes(b""), 0).unwrap())
    );
}

#[test]
fn present_constructor_enforces_digest_and_size_invariants() {
    let valid_sha = sha256_bytes(b"ok");
    let present = AgentsMdPresent::new(valid_sha.clone(), 2).unwrap();
    assert_eq!(present.sha256(), valid_sha);
    assert_eq!(present.bytes(), 2);
    assert_eq!(present.short_digest(), &valid_sha[..12]);

    // Short, non-ASCII, uppercase, and non-hex digests cannot be constructed
    // so `short_digest()` can never panic on an out-of-bounds or mid-char slice.
    assert_eq!(
        AgentsMdPresent::new("short".to_string(), 1),
        Err(AgentsMdRecordError::InvalidDigest)
    );
    assert_eq!(
        AgentsMdPresent::new("é".repeat(32), 1),
        Err(AgentsMdRecordError::InvalidDigest)
    );
    assert_eq!(
        AgentsMdPresent::new("A".repeat(64), 1),
        Err(AgentsMdRecordError::InvalidDigest)
    );
    assert_eq!(
        AgentsMdPresent::new("g".repeat(64), 1),
        Err(AgentsMdRecordError::InvalidDigest)
    );
    assert_eq!(
        AgentsMdPresent::new(valid_sha, MAX_BYTES + 1),
        Err(AgentsMdRecordError::ExceedsLimit {
            bytes: MAX_BYTES + 1,
            limit: MAX_BYTES,
        })
    );
}

#[test]
fn validate_bytes_refuses_oversize_nul_and_invalid_utf8() {
    let over = vec![b'a'; MAX_BYTES + 1];
    assert_eq!(
        validate_bytes(&over),
        Err(AgentsMdContentError::TooLarge { limit: MAX_BYTES })
    );
    assert_eq!(
        AgentsMdContentError::TooLarge { limit: MAX_BYTES }.to_string(),
        "AGENTS.md exceeds the 65536-byte limit"
    );

    assert_eq!(
        validate_bytes(b"rule\0secret"),
        Err(AgentsMdContentError::NulByte)
    );
    assert_eq!(
        AgentsMdContentError::NulByte.to_string(),
        "AGENTS.md contains a NUL byte"
    );

    assert_eq!(
        validate_bytes(&[0xff, 0xfe]),
        Err(AgentsMdContentError::InvalidUtf8)
    );
    assert_eq!(
        AgentsMdContentError::InvalidUtf8.to_string(),
        "AGENTS.md is not valid UTF-8"
    );
}

fn sample_present() -> (String, AgentsMdRecord, serde_json::Value) {
    let digest = sha256_bytes(b"hello");
    let present = AgentsMdRecord::Present(AgentsMdPresent::new(digest.clone(), 5).unwrap());
    let present_json = serde_json::to_value(&present).unwrap();
    (digest, present, present_json)
}

#[test]
fn record_round_trips_and_refuses_malformed_shapes() {
    let (digest, present, present_json) = sample_present();
    assert_eq!(
        present_json,
        json!({"status": "present", "sha256": digest, "bytes": 5})
    );
    assert_eq!(
        record_of(&json!({"agents_md": present_json})),
        Ok(Some(present))
    );

    let absent = AgentsMdRecord::Absent;
    let absent_json = serde_json::to_value(&absent).unwrap();
    assert_eq!(absent_json, json!({"status": "absent"}));
    assert_eq!(
        record_of(&json!({"agents_md": absent_json})),
        Ok(Some(absent))
    );

    assert_eq!(record_of(&json!({})), Ok(None));

    assert!(matches!(
        record_of(
            &json!({"agents_md": {"status": "present", "sha256": digest, "bytes": 5, "extra": true}})
        ),
        Err(AgentsMdRecordError::Shape(_))
    ));
    assert!(matches!(
        record_of(&json!({"agents_md": {"status": "absent", "extra": 1}})),
        Err(AgentsMdRecordError::Shape(_))
    ));
    assert!(matches!(
        record_of(&json!({"agents_md": "not-an-object"})),
        Err(AgentsMdRecordError::Shape(_))
    ));
    assert_eq!(
        record_of(&json!({"agents_md": {"status": "present", "sha256": "ABCD", "bytes": 4}})),
        Err(AgentsMdRecordError::InvalidDigest)
    );
    assert_eq!(
        record_of(
            &json!({"agents_md": {"status": "present", "sha256": "A".repeat(64), "bytes": 4}})
        ),
        Err(AgentsMdRecordError::InvalidDigest)
    );
    assert_eq!(
        record_of(
            &json!({"agents_md": {"status": "present", "sha256": digest, "bytes": MAX_BYTES + 1}})
        ),
        Err(AgentsMdRecordError::ExceedsLimit {
            bytes: MAX_BYTES + 1,
            limit: MAX_BYTES,
        })
    );

    assert_eq!(
        AgentsMdRecordError::InvalidDigest.to_string(),
        "agents_md sha256 must be 64 lowercase hex characters"
    );
    assert_eq!(
        AgentsMdRecordError::ExceedsLimit {
            bytes: 70_000,
            limit: MAX_BYTES,
        }
        .to_string(),
        "agents_md byte count 70000 exceeds the 65536-byte limit"
    );
}

#[test]
fn record_refuses_incomplete_present_and_fields_on_absent() {
    let digest = sha256_bytes(b"hello");
    assert_eq!(
        record_of(&json!({"agents_md": {"status": "present", "sha256": digest}})),
        Err(AgentsMdRecordError::IncompletePresent)
    );
    assert_eq!(
        record_of(&json!({"agents_md": {"status": "present", "bytes": 5}})),
        Err(AgentsMdRecordError::IncompletePresent)
    );
    assert_eq!(
        AgentsMdRecordError::IncompletePresent.to_string(),
        "agents_md present record requires both sha256 and bytes"
    );
    assert_eq!(
        record_of(&json!({"agents_md": {"status": "absent", "sha256": digest}})),
        Err(AgentsMdRecordError::FieldsOnAbsent)
    );
    assert_eq!(
        record_of(&json!({"agents_md": {"status": "absent", "bytes": 0}})),
        Err(AgentsMdRecordError::FieldsOnAbsent)
    );
    assert_eq!(
        AgentsMdRecordError::FieldsOnAbsent.to_string(),
        "agents_md absent record must not carry sha256 or bytes"
    );
}

#[test]
fn attempt_of_parses_optional_sites_and_refuses_malformed_sites() {
    let (_, present, present_json) = sample_present();

    assert_eq!(attempt_of(&json!({})), Ok(None));
    assert_eq!(
        attempt_of(&json!({ SITES_FIELD: ["model_a"] })),
        Err(AgentsMdRecordError::SitesWithoutRecord)
    );
    assert_eq!(
        AgentsMdRecordError::SitesWithoutRecord.to_string(),
        "agents_md_sites cannot appear without an agents_md record"
    );

    let all = attempt_of(&json!({ "agents_md": present_json }))
        .unwrap()
        .unwrap();
    assert_eq!(all.record(), &present);
    assert!(all.applies_to_member("any_member"));

    let scoped = attempt_of(&json!({
        "agents_md": present_json,
        SITES_FIELD: ["model_a", "step1:model_b"]
    }))
    .unwrap()
    .unwrap();
    assert_eq!(scoped.record(), &present);
    assert!(scoped.applies_to_member("model_a"));
    assert!(scoped.applies_to_member("step1:model_b"));
    assert!(!scoped.applies_to_member("exec_b"));

    for bad in [json!("model_a"), json!([1]), json!([]), json!([""])] {
        assert_eq!(
            attempt_of(&json!({
                "agents_md": present_json,
                SITES_FIELD: bad
            })),
            Err(AgentsMdRecordError::InvalidSites)
        );
    }
    assert_eq!(
        AgentsMdRecordError::InvalidSites.to_string(),
        "agents_md_sites must be a non-empty array of non-empty site tags"
    );
    assert!(matches!(
        attempt_of(&json!({ "agents_md": "bad", SITES_FIELD: ["a"] })),
        Err(AgentsMdRecordError::Shape(_))
    ));
}
