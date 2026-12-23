//! Typed refusals for direct allow-list lowering and provider capability gaps
//! (#353): one variant per check, whose `Display` reproduces today's text byte
//! for byte.

use std::fmt;

use brokkr_protocol::adapter_data::{OPENCODE_ULTRA_BOXING, PI_ULTRA_BOXING};

/// Why lowering a direct `tools.allow` list onto an adapter refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LowerAllowRefusal {
    /// `tools.allow` is explicitly empty.
    #[error(
        "the effective 'tools.allow' is explicitly empty, and no serving path yet \
         expresses an empty local allow set as a delivered restriction (joining no \
         names into an empty flag value proves nothing); the declaration is kept \
         exactly and refused rather than run unrestricted, until decision 0065 slice \
         one's lowering proves its delivery (design D5.3)"
    )]
    EmptyAllow,
    /// The provider declares `tool_permissions` unsupported (bare or with a
    /// measured gap reason).
    #[error("{}", unsupported_permissions(.gap.as_deref(), .holder, .allow))]
    ToolPermissionsUnsupported {
        gap: Option<String>,
        holder: String,
        allow: Vec<String>,
    },
    /// The adapter maps no tool permission under `tool`.
    #[error("the provider maps no tool permission named '{tool}'")]
    UnmappedTool { tool: String },
    /// The tool permission maps to a tool of one of the provider's native
    /// capabilities (decision 0065 ruling 3).
    #[error(
        "tool permission '{tool}' maps to '{name}', a tool of the provider's native \
         capability '{capability}'; a legacy allow entry cannot authorize a capability, so \
         request '{capability}' by name under 'capabilities' and let the realm grant it \
         through a tool dialect (decision 0065 ruling 3)"
    )]
    NativeCapabilityAlias {
        tool: String,
        name: String,
        capability: String,
    },
}

/// Why a provider cannot express an agent's declared capability or restriction
/// during composition ([`super::ResolveError::Capability`], #353).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CapabilityGap {
    /// The adapter declares `model_flag` unsupported.
    #[error(
        "the provider declares model_flag unsupported, so the chosen model \
         could not be pinned and the provider's own default would run"
    )]
    ModelFlagUnsupported,
    /// The adapter declares `effort_flag` unsupported while the agent pins one.
    #[error(
        "the provider declares effort_flag unsupported, so the agent's \
         effort '{effort}' could not be pinned and the provider's own \
         default would run"
    )]
    EffortFlagUnsupported { effort: String },
    /// The adapter takes an effort and the agent pins none for this model.
    #[error(
        "the provider takes an effort and this candidate pins none; add \
         \"efforts\": {{\"{model}\": \"<one of: {}>\"}} to the agent \
         (decision 0035 ruling 5)",
        efforts.join(", ")
    )]
    EffortMissing { model: String, efforts: Vec<String> },
    /// The agent pins an effort outside the adapter's declared vocabulary.
    #[error(
        "the provider declares no effort '{effort}'; its vocabulary \
         is {}",
        efforts.join(", ")
    )]
    EffortUnknown {
        effort: String,
        efforts: Vec<String>,
    },
    /// The pi OAuth route requires the engine's workspace box.
    #[error("{PI_ULTRA_BOXING}")]
    PiUltraBoxing,
    /// The opencode OAuth route requires the engine's workspace box.
    #[error("{OPENCODE_ULTRA_BOXING}")]
    OpencodeUltraBoxing,
    /// The adapter declares `hands` unsupported (bare or with a measured gap).
    #[error("{}", unsupported_hands(.gap.as_deref()))]
    HandsUnsupported { gap: Option<String> },
    /// Lowering the agent's direct `tools.allow` list refused.
    #[error(transparent)]
    LowerAllow(#[from] LowerAllowRefusal),
    /// The route declares per-model `overlays` and has no entry for this model id (#1588).
    #[error("route '{route}' declares per-model overlays and has no entry for '{model}'")]
    RouteOverlayMissing { route: String, model: String },
}

fn unsupported_permissions<'a>(
    gap: Option<&'a str>,
    holder: &'a str,
    allow: &'a [String],
) -> UnsupportedPermissions<'a> {
    UnsupportedPermissions { gap, holder, allow }
}

struct UnsupportedPermissions<'a> {
    gap: Option<&'a str>,
    holder: &'a str,
    allow: &'a [String],
}

impl fmt::Display for UnsupportedPermissions<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the provider declares tool_permissions unsupported")?;
        if let Some(reason) = self.gap {
            write!(f, " ({reason})")?;
        }
        write!(
            f,
            ", so the {}'s restriction to {:?} cannot be expressed and the {} would run with MORE \
             power than it declares",
            self.holder, self.allow, self.holder
        )
    }
}

fn unsupported_hands(gap: Option<&str>) -> UnsupportedHands<'_> {
    UnsupportedHands { gap }
}

struct UnsupportedHands<'a> {
    gap: Option<&'a str>,
}

impl fmt::Display for UnsupportedHands<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the provider declares hands unsupported")?;
        if let Some(reason) = self.gap {
            write!(f, " ({reason})")?;
        }
        f.write_str(
            ", so the agent's hands cannot be put in the box and \
             the agent would run with the harness's own tools",
        )
    }
}

#[cfg(test)]
mod tests;
