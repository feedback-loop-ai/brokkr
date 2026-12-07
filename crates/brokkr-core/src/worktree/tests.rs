use std::str::FromStr;

use crate::work_order::WorkOrderId;

use super::{CommitOid, CommitOidError, TreeKey, TreeKeyError, TreeState};

#[test]
fn tree_key_maps_work_order_else_entry_and_derives_branch() {
    let wo = WorkOrderId::from_number(42).unwrap();
    let wo_key = TreeKey::for_entry(Some(&wo), 7).unwrap();
    assert_eq!(wo_key, TreeKey::work_order(wo.clone()));
    assert_eq!(wo_key.to_string(), "WO-42");
    assert_eq!(wo_key.branch(), "brokkr/WO-42");

    // A later entry for the same work order keeps the same tree key and branch.
    let later = TreeKey::for_entry(Some(&wo), 99).unwrap();
    assert_eq!(later, wo_key);
    assert_eq!(later.branch(), "brokkr/WO-42");

    let entry_key = TreeKey::for_entry(None, 7).unwrap();
    assert_eq!(entry_key.to_string(), "entry-7");
    assert_eq!(entry_key.branch(), "brokkr/entry-7");
    assert_eq!(super::TreeEntryId::new(1).unwrap().get(), 1);
    assert_eq!(super::TreeEntryId::new(7).unwrap().get(), 7);
    assert_eq!(super::TreeEntryId::new(7).unwrap().to_string(), "7");
    assert_eq!(
        super::TreeEntryId::new(i64::MAX).unwrap().get(),
        i64::MAX as u64
    );
    assert_eq!(TreeKey::for_entry(Some(&wo), 0).unwrap(), wo_key);
    assert_eq!(
        TreeKey::for_entry(None, 0),
        Err(TreeKeyError::NonPositiveEntry(0))
    );
    assert_eq!(TreeKey::entry(1).unwrap().to_string(), "entry-1");

    assert_eq!(TreeKey::entry(0), Err(TreeKeyError::NonPositiveEntry(0)));
    assert_eq!(TreeKey::entry(-3), Err(TreeKeyError::NonPositiveEntry(-3)));
}

#[test]
fn tree_key_parses_and_roundtrips_json() {
    let wo = TreeKey::from_str("WO-12").unwrap();
    let entry = TreeKey::from_str("entry-5").unwrap();
    assert_eq!(serde_json::to_string(&wo).unwrap(), r#""WO-12""#);
    assert_eq!(serde_json::from_str::<TreeKey>(r#""WO-12""#).unwrap(), wo);
    assert_eq!(serde_json::to_string(&entry).unwrap(), r#""entry-5""#);
    assert_eq!(
        serde_json::from_str::<TreeKey>(r#""entry-5""#).unwrap(),
        entry
    );
    assert_eq!(TreeKey::from_str("entry-1").unwrap().to_string(), "entry-1");
    assert_eq!(TreeKey::from_str("entry-9").unwrap().to_string(), "entry-9");
    assert_eq!(
        TreeKey::from_str("entry-18446744073709551615")
            .unwrap()
            .to_string(),
        "entry-18446744073709551615"
    );
    for bad in [
        "",
        "WO-0",
        "WO-01",
        "entry-",
        "entry-0",
        "entry-01",
        "entry-+1",
        "entry--1",
        "entry-abc",
        "entry-999999999999999999999999",
        "foo",
    ] {
        assert_eq!(
            TreeKey::from_str(bad),
            Err(TreeKeyError::InvalidKey(bad.to_string())),
            "expected invalid key for {bad:?}"
        );
    }
    assert!(serde_json::from_str::<TreeKey>("123")
        .unwrap_err()
        .to_string()
        .contains("invalid type"));
    let err = serde_json::from_str::<TreeKey>(r#""bad""#).unwrap_err();
    assert_eq!(
        err.to_string(),
        "'bad' is not a valid tree key; expected 'WO-<n>' or 'entry-<id>' with a positive id"
    );
}

#[test]
fn commit_oid_validates_sha1_and_sha256_lowercase_hex() {
    let sha1 = "a".repeat(40);
    let sha256 = "0123456789abcdef".repeat(4);
    let parsed_1 = CommitOid::from_str(&sha1).unwrap();
    let parsed_256 = CommitOid::parse(&sha256).unwrap();
    assert_eq!(parsed_1.as_str(), sha1);
    assert_eq!(parsed_1.to_string(), sha1);
    assert_eq!(parsed_256.as_str(), sha256);

    let json = serde_json::to_string(&parsed_1).unwrap();
    assert_eq!(json, format!("\"{sha1}\""));
    assert_eq!(serde_json::from_str::<CommitOid>(&json).unwrap(), parsed_1);
    assert_eq!(
        CommitOid::from_str("bad"),
        Err(CommitOidError("bad".to_string()))
    );

    for bad in [
        "",
        "abc123",
        &"/".repeat(40),
        &":".repeat(40),
        &"`".repeat(40),
        &"A".repeat(40),
        &"F".repeat(40),
        &"g".repeat(40),
        &"a".repeat(39),
        &"a".repeat(41),
        &"a".repeat(63),
        &"a".repeat(65),
    ] {
        assert_eq!(
            CommitOid::parse(bad),
            Err(CommitOidError(bad.to_string())),
            "expected CommitOidError for {bad:?}"
        );
    }
    assert!(serde_json::from_str::<CommitOid>("123")
        .unwrap_err()
        .to_string()
        .contains("invalid type"));
    let err = serde_json::from_str::<CommitOid>(r#""HEAD""#).unwrap_err();
    assert_eq!(
        err.to_string(),
        "'HEAD' is not a full lowercase hex commit OID (40 or 64 hex characters)"
    );
}

#[test]
fn tree_state_closed_vocabulary_and_record_shapes() {
    assert_eq!(TreeState::ALL, [TreeState::Active, TreeState::Removed]);
    assert_eq!(TreeState::Active.word(), "active");
    assert_eq!(TreeState::Removed.word(), "removed");
    assert_eq!(TreeState::from_word("active"), Some(TreeState::Active));
    assert_eq!(TreeState::from_word("removed"), Some(TreeState::Removed));
    assert_eq!(TreeState::Active.to_string(), "active");
    assert_eq!(TreeState::Removed.to_string(), "removed");
    assert_eq!(
        serde_json::to_string(&TreeState::Active).unwrap(),
        r#""active""#
    );
    assert_eq!(
        serde_json::to_string(&TreeState::Removed).unwrap(),
        r#""removed""#
    );
    assert_eq!(
        serde_json::from_str::<TreeState>(r#""active""#).unwrap(),
        TreeState::Active
    );
    assert_eq!(
        serde_json::from_str::<TreeState>(r#""removed""#).unwrap(),
        TreeState::Removed
    );
    assert_eq!(TreeState::from_word("unknown"), None);
}
