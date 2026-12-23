//! The route a built-in driver serves a concrete model id on, one rule
//! for the driver that serves it and the compile that pins it (#430):
//! the id's own route, its prefix before the FIRST `/` (decision 0036
//! ruling 2), else the driver's default route, which only dsh has.

use super::AdapterKind;

use crate::native_controls::descriptor::DSH_DEFAULT_ROUTE as DSH_PROVIDER;

/// Pi's Google AI Ultra OAuth route.
pub const PI_ULTRA_ROUTE: &str = "google-ai-ultra";

/// The refusal shared by compilation and pi's launch check (decision 0166).
pub const PI_ULTRA_BOXING: &str =
    "pi's google-ai-ultra models require boxed hands (O1): unboxed tools can read the refresh token and DPoP private key";

/// OpenCode's Google AI Ultra OAuth route (#1705).
pub const OPENCODE_ULTRA_ROUTE: &str = "google-ai-plan";

/// The refusal shared by compilation and opencode's launch check (#1705).
pub const OPENCODE_ULTRA_BOXING: &str =
    "opencode's google-ai-plan models require boxed hands (O1): unboxed tools can read the refresh token and DPoP private key";

/// A built-in OAuth route whose model pin requires the engine's workspace
/// box (decision 0166 for pi, #1705 for opencode).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxedRoute {
    /// pi's Google AI Ultra route (decision 0166).
    PiUltra,
    /// opencode's Google AI Plan route (#1705).
    OpencodeUltra,
}

impl BoxedRoute {
    /// The refusal text shared by compilation and the driver's launch check.
    pub fn refusal(self) -> &'static str {
        match self {
            Self::PiUltra => PI_ULTRA_BOXING,
            Self::OpencodeUltra => OPENCODE_ULTRA_BOXING,
        }
    }
}

/// A concrete model id split on its FIRST `/`: the route it names, if
/// any, and the id that route serves.
pub fn split_route(model_id: &str) -> (Option<&str>, &str) {
    match model_id.split_once('/') {
        Some((route, id)) => (Some(route), id),
        None => (None, model_id),
    }
}

/// The route form a driver derives: a concrete model id's prefix before
/// its first `/` (decision 0036 ruling 2). One predicate, read by the
/// producer that attributes a refusal, by the transport that reads it, and
/// mirrored by `driver-refusal.v1`'s route pattern (decision 0103 ruling
/// 1(a)). A route that does not read here is refused before emission, never
/// rewritten.
pub(crate) fn route_form(route: &str) -> bool {
    let mut characters = route.chars();
    matches!(characters.next(), Some(first) if first.is_ascii_alphanumeric())
        && route.len() <= 80
        && characters.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

/// The route dsh serves `model_id` on: its own, else [`DSH_PROVIDER`].
pub fn dsh_route(model_id: &str) -> &str {
    split_route(model_id).0.unwrap_or(DSH_PROVIDER)
}

impl AdapterKind {
    /// The route this driver serves `model_id` on, where it has one.
    pub fn served_route(self, model_id: &str) -> Option<&str> {
        split_route(model_id)
            .0
            .or(crate::native_controls::descriptor::of(self).default_route)
    }
}

#[cfg(test)]
mod tests;
