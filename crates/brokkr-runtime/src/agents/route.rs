//! A route's overlay declaration, the fact the adapter owns and the
//! engine composes from (decision 0056's 2026-09-14 note as amended by
//! issue #1052 ask 2).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{resolve_route, Adapter};

/// A route's overlay, declared once on the adapter that owns the route
/// (decision 0056's 2026-09-14 note as amended; issue #1052 ask 2). The
/// loader resolves and digests the file; `path` is the canonical file the
/// declaration names, `file` is the path as written relative to the
/// adapter's own directory, and `sha256` is the digest the driver's one
/// read must reproduce. The engine composes `--patch` from this fact and
/// binds it to the declared digest; the driver still reads the file once
/// and checks the digest itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeclaredRouteOverlay {
    pub(crate) file: String,
    pub(crate) path: PathBuf,
    pub(crate) sha256: String,
}

impl DeclaredRouteOverlay {
    /// The `--patch` value for a run whose working directory is
    /// `workdir`: the declared file's path relative to it, or the
    /// declaration's own adapter-relative spelling when the file is
    /// outside that tree. The fallback still composes a `--patch`, so the
    /// driver's absent-binding refusal (`PatchUnbound`) is what stops the
    /// start, never a quiet seat with no overlay at all.
    ///
    /// `workdir` is expected canonical, as `Bundle::compile_as` makes it;
    /// this function reads nothing.
    pub(crate) fn patch_value(&self, workdir: &Path) -> String {
        // An empty working directory names no tree to be relative to; the
        // adapter-relative spelling is the fallback, as it is outside the
        // tree. `strip_prefix("")` would otherwise succeed on an absolute
        // path and return it with a doubled root.
        if workdir.as_os_str().is_empty() {
            return self.file.clone();
        }
        let relative = self.path.strip_prefix(workdir).ok().and_then(|path| {
            path.components()
                .map(|component| component.as_os_str().to_str())
                .collect::<Option<Vec<_>>>()
                .map(|parts| parts.join("/"))
        });
        relative.unwrap_or_else(|| self.file.clone())
    }
}

/// Whether one composed segment is the route overlay's `--patch` pair
/// (#1052 ask 2): exactly the flag and a non-empty value. It is a
/// template contribution that is neither a model/effort pin nor a
/// permission control, so the pin checks pass it by; any other shape is
/// still judged as one of those.
pub(crate) fn is_patch_pair(argv: &[String]) -> bool {
    matches!(argv, [flag, value] if flag == "--patch" && !value.is_empty())
}

/// One route's declared overlay(s) (decision 0056's 2026-11-12 and 2026-12-06
/// notes, #1052, #1588): either one route-wide overlay for every model on the
/// route (`overlay`), or a non-empty per-model map keyed by the model id after
/// the route segment (`overlays`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RouteOverlays {
    Single(DeclaredRouteOverlay),
    PerModel(BTreeMap<String, DeclaredRouteOverlay>),
}

/// The closed outcome of looking up a concrete model's overlay on its route
/// (#1588): the route declares no overlay, the route (or this model's entry)
/// declares one, or the route declares per-model `overlays` with no entry for
/// this model id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RouteOverlayLookup<'o, 'c> {
    None,
    Declared(&'o DeclaredRouteOverlay),
    MissingModel { route: &'c str, model: &'c str },
}

impl<'o> RouteOverlayLookup<'o, '_> {
    /// The declared overlay when one was resolved, `None` otherwise.
    pub(crate) fn declared(self) -> Option<&'o DeclaredRouteOverlay> {
        match self {
            Self::Declared(overlay) => Some(overlay),
            Self::None | Self::MissingModel { .. } => None,
        }
    }
}

impl RouteOverlays {
    /// Look up the overlay for a concrete model id on `route`, using the same
    /// first-`/` split (`split_route`) that `resolve_route` uses.
    pub(crate) fn lookup<'o, 'c>(
        &'o self,
        route: &'c str,
        concrete: &'c str,
    ) -> RouteOverlayLookup<'o, 'c> {
        match self {
            Self::Single(overlay) => RouteOverlayLookup::Declared(overlay),
            Self::PerModel(entries) => {
                let model = brokkr_protocol::adapter_data::split_route(concrete).1;
                match entries.get(model) {
                    Some(overlay) => RouteOverlayLookup::Declared(overlay),
                    None => RouteOverlayLookup::MissingModel { route, model },
                }
            }
        }
    }
}

/// Look up `concrete`'s overlay against `adapter`'s routes and `overlays` map.
pub(crate) fn lookup_in<'o, 'c>(
    adapter: &Adapter,
    overlays: Option<&'o BTreeMap<String, RouteOverlays>>,
    concrete: &'c str,
) -> RouteOverlayLookup<'o, 'c> {
    let (route, _) = resolve_route(adapter, concrete);
    match route.and_then(|route| Some((route, overlays?.get(route)?))) {
        Some((route, declared)) => declared.lookup(route, concrete),
        None => RouteOverlayLookup::None,
    }
}

#[cfg(test)]
impl super::Adapters {
    pub(crate) fn route_overlay(
        &self,
        provider: &str,
        concrete: &str,
    ) -> Option<&DeclaredRouteOverlay> {
        self.route_overlay_lookup(provider, concrete).declared()
    }
}
