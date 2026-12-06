//! `notice.rs`'s own unit tests: each check of a hands-discovery notice and
//! its tool identifier names its own variant, in order, and every variant's
//! `Display` is pinned once as today's exact bytes (#353).

use serde_json::json;

use super::*;

#[test]
fn each_notice_check_refuses_in_its_own_variant() {
    assert_eq!(
        HandsNotice::parse(&json!("x")),
        Err(NoticeRefusal::NotObject)
    );
    assert_eq!(
        HandsNotice::parse(&json!({
            "workspace_tool": "w",
            "discovery_tool": "d",
            "extra": "x"
        })),
        Err(NoticeRefusal::UnknownMember {
            key: "extra".to_string()
        })
    );
    assert_eq!(
        HandsNotice::parse(&json!({"discovery_tool": "d"})),
        Err(NoticeRefusal::Missing {
            name: "workspace_tool"
        })
    );
    assert_eq!(
        HandsNotice::parse(&json!({"workspace_tool": "w"})),
        Err(NoticeRefusal::Missing {
            name: "discovery_tool"
        })
    );
    assert_eq!(
        HandsNotice::parse(&json!({"workspace_tool": 7, "discovery_tool": "d"})),
        Err(NoticeRefusal::NotString {
            name: "workspace_tool"
        })
    );
    assert_eq!(
        HandsNotice::parse(&json!({"workspace_tool": "w", "discovery_tool": ""})),
        Err(NoticeRefusal::InvalidIdentifier {
            name: "discovery_tool",
            refusal: ToolIdentifierRefusal::Length { len: 0 }
        })
    );
    let over = "a".repeat(TOOL_IDENTIFIER_LIMIT + 1);
    assert_eq!(
        tool_identifier(&over),
        Err(ToolIdentifierRefusal::Length {
            len: TOOL_IDENTIFIER_LIMIT + 1
        })
    );
    assert_eq!(tool_identifier("9bad"), Err(ToolIdentifierRefusal::Charset));
    assert_eq!(tool_identifier("a-b"), Err(ToolIdentifierRefusal::Charset));
    assert_eq!(tool_identifier("_ok_1"), Ok(()));
}

#[test]
fn notice_checks_fire_in_order() {
    // Unknown member refuses before missing required member.
    assert_eq!(
        HandsNotice::parse(&json!({"extra": 1})),
        Err(NoticeRefusal::UnknownMember {
            key: "extra".to_string()
        })
    );
    // workspace_tool is checked before discovery_tool.
    assert_eq!(
        HandsNotice::parse(&json!({"workspace_tool": 1, "discovery_tool": 2})),
        Err(NoticeRefusal::NotString {
            name: "workspace_tool"
        })
    );
}

#[test]
fn every_notice_refusal_reads_as_it_always_has() {
    assert_eq!(
        NoticeRefusal::NotObject.to_string(),
        "must be an object with exactly 'workspace_tool' and 'discovery_tool'"
    );
    assert_eq!(
        NoticeRefusal::UnknownMember {
            key: "extra".to_string()
        }
        .to_string(),
        "has unknown member 'extra'; only 'workspace_tool' and 'discovery_tool' are allowed"
    );
    assert_eq!(
        NoticeRefusal::Missing {
            name: "workspace_tool"
        }
        .to_string(),
        "is missing 'workspace_tool'"
    );
    assert_eq!(
        NoticeRefusal::NotString {
            name: "discovery_tool"
        }
        .to_string(),
        "'discovery_tool' must be a string"
    );
    assert_eq!(
        NoticeRefusal::InvalidIdentifier {
            name: "workspace_tool",
            refusal: ToolIdentifierRefusal::Length { len: 0 }
        }
        .to_string(),
        "'workspace_tool' must be 1 to 128 ASCII bytes; it is 0 bytes"
    );
    assert_eq!(
        NoticeRefusal::InvalidIdentifier {
            name: "discovery_tool",
            refusal: ToolIdentifierRefusal::Charset
        }
        .to_string(),
        "'discovery_tool' must match ^[A-Za-z_][A-Za-z0-9_]*$"
    );
    assert_eq!(
        HandsNotice::parse(&json!(1)).unwrap_err().to_string(),
        "must be an object with exactly 'workspace_tool' and 'discovery_tool'"
    );
    assert_eq!(
        tool_identifier("bad-name").unwrap_err().to_string(),
        "must match ^[A-Za-z_][A-Za-z0-9_]*$"
    );
}
