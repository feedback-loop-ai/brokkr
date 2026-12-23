//! `lowering_refusal.rs`'s own unit tests: each check of [`lower_allow`]
//! names its own typed variant, and every [`LowerAllowRefusal`] and
//! [`CapabilityGap`] variant's `Display` is pinned once as today's exact
//! bytes (#353).

use std::path::Path;

use super::*;
use crate::agents::{lower_allow, Adapter, Adapters};

fn shipped_claude() -> Adapter {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../adapters");
    Adapters::load(&root)
        .expect("shipped adapters load")
        .adapter("claude")
        .expect("shipped claude adapter")
        .clone()
}

#[test]
fn each_lowering_check_refuses_in_its_own_variant() {
    let claude = shipped_claude();
    assert_eq!(
        lower_allow(&claude, &[], "site"),
        Err(LowerAllowRefusal::EmptyAllow)
    );

    let unsupported = Adapter {
        tool_permissions: None,
        tool_permissions_gap: None,
        ..claude.clone()
    };
    let read = vec!["read".to_string()];
    assert_eq!(
        lower_allow(&unsupported, &read, "agent"),
        Err(LowerAllowRefusal::ToolPermissionsUnsupported {
            gap: None,
            holder: "agent".to_string(),
            allow: read.clone(),
        })
    );

    let with_gap = Adapter {
        tool_permissions: None,
        tool_permissions_gap: Some("restricts by sandbox CLASS".to_string()),
        ..claude.clone()
    };
    assert_eq!(
        lower_allow(&with_gap, &read, "agent"),
        Err(LowerAllowRefusal::ToolPermissionsUnsupported {
            gap: Some("restricts by sandbox CLASS".to_string()),
            holder: "agent".to_string(),
            allow: read.clone(),
        })
    );

    assert_eq!(
        lower_allow(&claude, &["no_such_tool".to_string()], "site"),
        Err(LowerAllowRefusal::UnmappedTool {
            tool: "no_such_tool".to_string()
        })
    );

    let mut aliased = claude.clone();
    aliased
        .tool_permissions
        .as_mut()
        .unwrap()
        .names
        .insert("search".to_string(), "WebSearch".to_string());
    assert_eq!(
        lower_allow(&aliased, &["search".to_string()], "agent"),
        Err(LowerAllowRefusal::NativeCapabilityAlias {
            tool: "search".to_string(),
            name: "WebSearch".to_string(),
            capability: "web-search".to_string(),
        })
    );
}

#[test]
fn every_lowering_refusal_reads_as_it_always_has() {
    for (gap, expected) in [
        (
            CapabilityGap::ModelFlagUnsupported,
            "the provider declares model_flag unsupported, so the chosen model \
             could not be pinned and the provider's own default would run",
        ),
        (
            CapabilityGap::EffortFlagUnsupported {
                effort: "high".to_string(),
            },
            "the provider declares effort_flag unsupported, so the agent's \
             effort 'high' could not be pinned and the provider's own \
             default would run",
        ),
        (
            CapabilityGap::EffortMissing {
                model: "opus".to_string(),
                efforts: vec!["low".to_string(), "high".to_string()],
            },
            "the provider takes an effort and this candidate pins none; add \
             \"efforts\": {\"opus\": \"<one of: low, high>\"} to the agent \
             (decision 0035 ruling 5)",
        ),
        (
            CapabilityGap::EffortUnknown {
                effort: "ultra".to_string(),
                efforts: vec!["low".to_string(), "high".to_string()],
            },
            "the provider declares no effort 'ultra'; its vocabulary \
             is low, high",
        ),
        (
            CapabilityGap::PiUltraBoxing,
            "pi's google-ai-ultra models require boxed hands (O1): unboxed tools can read \
             the refresh token and DPoP private key",
        ),
        (
            CapabilityGap::OpencodeUltraBoxing,
            "opencode's google-ai-plan models require boxed hands (O1): unboxed tools can read \
             the refresh token and DPoP private key",
        ),
        (
            CapabilityGap::HandsUnsupported { gap: None },
            "the provider declares hands unsupported, so the agent's hands cannot be put in the \
             box and the agent would run with the harness's own tools",
        ),
        (
            CapabilityGap::HandsUnsupported {
                gap: Some("no MCP surface".to_string()),
            },
            "the provider declares hands unsupported (no MCP surface), so the agent's hands \
             cannot be put in the box and the agent would run with the harness's own tools",
        ),
        (
            CapabilityGap::LowerAllow(LowerAllowRefusal::EmptyAllow),
            "the effective 'tools.allow' is explicitly empty, and no serving path yet \
             expresses an empty local allow set as a delivered restriction (joining no \
             names into an empty flag value proves nothing); the declaration is kept \
             exactly and refused rather than run unrestricted, until decision 0065 slice \
             one's lowering proves its delivery (design D5.3)",
        ),
        (
            CapabilityGap::RouteOverlayMissing {
                route: "dashscope".to_string(),
                model: "glm-5.4".to_string(),
            },
            "route 'dashscope' declares per-model overlays and has no entry for 'glm-5.4'",
        ),
    ] {
        assert_eq!(gap.to_string(), expected);
    }
}

#[test]
fn every_lower_allow_refusal_reads_as_it_always_has() {
    assert_eq!(
        LowerAllowRefusal::EmptyAllow.to_string(),
        "the effective 'tools.allow' is explicitly empty, and no serving path yet \
         expresses an empty local allow set as a delivered restriction (joining no \
         names into an empty flag value proves nothing); the declaration is kept \
         exactly and refused rather than run unrestricted, until decision 0065 slice \
         one's lowering proves its delivery (design D5.3)"
    );
    assert_eq!(
        LowerAllowRefusal::ToolPermissionsUnsupported {
            gap: None,
            holder: "agent".to_string(),
            allow: vec!["read".to_string()],
        }
        .to_string(),
        "the provider declares tool_permissions unsupported, so the agent's restriction to \
         [\"read\"] cannot be expressed and the agent would run with MORE power than it declares"
    );
    assert_eq!(
        LowerAllowRefusal::ToolPermissionsUnsupported {
            gap: Some("restricts by sandbox CLASS".to_string()),
            holder: "agent".to_string(),
            allow: vec!["read".to_string()],
        }
        .to_string(),
        "the provider declares tool_permissions unsupported (restricts by sandbox CLASS), so the \
         agent's restriction to [\"read\"] cannot be expressed and the agent would run with MORE \
         power than it declares"
    );
    assert_eq!(
        LowerAllowRefusal::UnmappedTool {
            tool: "bogus".to_string()
        }
        .to_string(),
        "the provider maps no tool permission named 'bogus'"
    );
    assert_eq!(
        LowerAllowRefusal::NativeCapabilityAlias {
            tool: "search".to_string(),
            name: "WebSearch".to_string(),
            capability: "web-search".to_string(),
        }
        .to_string(),
        "tool permission 'search' maps to 'WebSearch', a tool of the provider's native \
         capability 'web-search'; a legacy allow entry cannot authorize a capability, so \
         request 'web-search' by name under 'capabilities' and let the realm grant it \
         through a tool dialect (decision 0065 ruling 3)"
    );
}
