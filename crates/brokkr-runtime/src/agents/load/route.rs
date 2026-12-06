//! An adapter's `routes`, read once (decision 0036 ruling 2; decision
//! 0056's 2026-09-14 note as amended by issue #1052 ask 2). A route entry
//! is either today's string egress class or an object carrying that class
//! beside the route's overlay declaration. The class and its readers stay
//! exactly where they were; the overlay is a separate map on the adapter,
//! so no egress reader moves.
//!
//! The overlay is the route's own fact and lives with the route: its file
//! is relative to the adapter file's directory, resolved through symlinks
//! and held inside that directory, a regular file within the driver
//! reader's bound, and it must carry the declared SHA-256. Every refusal
//! names the adapter, the route and the field, never the value.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, Path, PathBuf};

use brokkr_core::canonical::{is_sha256_hex, sha256_bytes};
use serde_json::{Map, Value};

use super::{
    egress_class, object, only_keys, route_name, string, EgressClass, LibraryError, ROUTE_GRAMMAR,
};
use crate::agents::{DeclaredRouteOverlay, RouteOverlays};

/// The one driver that admits a route overlay today (decision 0056's
/// 2026-09-14 note). An adapter dispatching another driver may not
/// declare one: that driver would receive a `--patch` it does not read.
const OVERLAY_DRIVER: &str = "dsh";

/// The driver reader's bound, mirrored here so the loader refuses an
/// over-bound file before any run reaches the driver's own check. The
/// authoritative constant is `brokkr_drivers`' `adapters::route_overlay`'s
/// `MAX_BYTES`, which is private to the drivers' crate, one the engine does
/// not link (decision 0129 ruling 8); this loader states the same number
/// rather than widening that crate from here.
const MAX_BYTES: u64 = 64 * 1024;

/// The keys of an object route entry: the class every route has, and either
/// one route-wide `overlay` or per-model `overlays` (#1588).
const ROUTE_KEYS: [&str; 3] = ["egress", "overlay", "overlays"];
/// The keys of an overlay declaration.
const OVERLAY_KEYS: [&str; 2] = ["file", "sha256"];
/// The most characters a plain model id holds, mirroring
/// `brokkr_drivers::adapters::stream_turn::PLAIN_ID_LIMIT` (private to the
/// drivers' crate, which `brokkr-runtime` does not link per decision 0129
/// ruling 8).
const PLAIN_MODEL_ID_LIMIT: usize = 80;

/// Whether `text` is a plain model id: 1 to [`PLAIN_MODEL_ID_LIMIT`]
/// characters, the first an ASCII letter or a digit and each other an ASCII
/// letter, a digit, `.`, `_` or `-` (the tree's plain model id rule,
/// mirrored from `brokkr_drivers::adapters::stream_turn::plain`).
fn plain_model_id(text: &str) -> bool {
    let mut bytes = text.bytes();
    let first = bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphanumeric());
    first
        && text.len() <= PLAIN_MODEL_ID_LIMIT
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Both maps one adapter's `routes` declaration produces: the classes its
/// existing readers take, and the route overlays the engine composes.
#[derive(Debug)]
pub(super) struct Declared {
    pub(super) routes: BTreeMap<String, EgressClass>,
    pub(super) overlays: BTreeMap<String, RouteOverlays>,
}

/// Read an adapter's `routes`, or refuse its first bad entry.
pub(super) fn declarations(
    map: &Map<String, Value>,
    what: &str,
    path: &Path,
    driver: &[String],
) -> Result<Declared, LibraryError> {
    declared_routes(map, what, path, driver).map_err(|fault| match fault {
        RouteFault::Library(error) => error,
        RouteFault::Refused(refusal) => LibraryError::Invalid(refusal.to_string()),
    })
}

/// Why one adapter's `routes` declaration was refused: one variant per
/// check, in the order the checks run, so a test can tell which fired.
/// Each names the adapter, the route and the field, never the value. It
/// becomes text only in [`declarations`].
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
enum RouteRefusal<'a> {
    #[error("{what} 'routes' must be an object of route name → egress class")]
    NotObject { what: &'a str },
    #[error("{what} 'routes' cannot resolve the adapter file's own directory")]
    NoDirectory { what: &'a str },
    #[error(
        "{what} 'routes' names '{route}', which does not match {grammar}",
        grammar = ROUTE_GRAMMAR
    )]
    BadName { what: &'a str, route: &'a str },
    #[error("{what} 'routes.{route}' needs 'egress': the route's class is declared in both forms")]
    NeedsEgress { what: &'a str, route: &'a str },
    #[error(
        "{what} 'routes.{route}.egress' is not one of {vocabulary}; a route's class is the same \
         closed vocabulary in both forms (decision 0036 ruling 1)",
        vocabulary = EgressClass::VOCABULARY
    )]
    BadEgress { what: &'a str, route: &'a str },
    #[error(
        "{what} 'routes.{route}' needs 'overlay': the object form is how a route declares one"
    )]
    NeedsOverlay { what: &'a str, route: &'a str },
    #[error(
        "{what} 'routes.{route}.overlay' declares a route overlay on an \
         adapter that dispatches '{kind}'; only the '{overlay_driver}' \
         driver reads a route overlay, so a driver that does not is \
         refused at load rather than handed a flag it ignores",
        overlay_driver = OVERLAY_DRIVER
    )]
    WrongDriver {
        what: &'a str,
        route: &'a str,
        kind: &'a str,
    },
    #[error(
        "{what} 'routes.{route}' must be a string egress class or an object \
         with 'egress' and 'overlay'"
    )]
    NeitherForm { what: &'a str, route: &'a str },
    #[error(
        "{what} 'routes.{route}' declares both 'overlay' and 'overlays'; \
         declare one route-wide 'overlay' or per-model 'overlays', not both"
    )]
    BothOverlayForms { what: &'a str, route: &'a str },
    #[error(
        "{what} 'routes.{route}.overlays' declares per-model route overlays on an \
         adapter that dispatches '{kind}'; only the '{overlay_driver}' \
         driver reads a route overlay, so a driver that does not is \
         refused at load rather than handed a flag it ignores",
        overlay_driver = OVERLAY_DRIVER
    )]
    WrongDriverPerModel {
        what: &'a str,
        route: &'a str,
        kind: &'a str,
    },
    #[error(
        "{what} 'routes.{route}.overlays' must be a JSON object of model id → overlay declaration"
    )]
    OverlaysNotObject { what: &'a str, route: &'a str },
    #[error("{what} 'routes.{route}.overlays' must declare at least one model overlay")]
    OverlaysEmpty { what: &'a str, route: &'a str },
    #[error(
        "{what} 'routes.{route}.overlays' has a key that is not a plain model id \
         (1 to {limit} characters: an ASCII letter or digit, then ASCII letters, \
         digits, '.', '_' and '-')",
        limit = PLAIN_MODEL_ID_LIMIT
    )]
    BadOverlayModelKey { what: &'a str, route: &'a str },
}

/// What [`declared_routes`] refuses with: the shared readers' own
/// [`LibraryError`], carried unchanged, or this declaration's typed refusal.
#[derive(Debug)]
enum RouteFault<'a> {
    Library(LibraryError),
    Refused(RouteRefusal<'a>),
}

impl From<LibraryError> for RouteFault<'_> {
    fn from(error: LibraryError) -> Self {
        Self::Library(error)
    }
}

impl<'a> From<RouteRefusal<'a>> for RouteFault<'a> {
    fn from(refusal: RouteRefusal<'a>) -> Self {
        Self::Refused(refusal)
    }
}

/// [`declarations`] before its refusal becomes text.
fn declared_routes<'a>(
    map: &'a Map<String, Value>,
    what: &'a str,
    path: &Path,
    driver: &'a [String],
) -> Result<Declared, RouteFault<'a>> {
    let mut routes = BTreeMap::new();
    let mut overlays = BTreeMap::new();
    let Some(declared) = map.get("routes") else {
        return Ok(Declared { routes, overlays });
    };
    let Some(entries) = declared.as_object() else {
        return Err(RouteRefusal::NotObject { what }.into());
    };
    let directory = directory(path, what)?;
    for (route, value) in entries {
        if !route_name(route) {
            return Err(RouteRefusal::BadName { what, route }.into());
        }
        match value {
            Value::String(_) => {
                routes.insert(
                    route.clone(),
                    egress_class(value, &format!("routes.{route}"), what)?,
                );
            }
            Value::Object(entry) => {
                let (class, overlay) = object_entry(entry, what, route, driver, &directory)?;
                routes.insert(route.clone(), class);
                overlays.insert(route.clone(), overlay);
            }
            _ => return Err(RouteRefusal::NeitherForm { what, route }.into()),
        }
    }
    Ok(Declared { routes, overlays })
}

/// Verify the adapter dispatches the one driver that reads a route overlay.
fn ensure_overlay_driver<'a>(
    driver: &'a [String],
    what: &'a str,
    route: &'a str,
    per_model: bool,
) -> Result<(), RouteRefusal<'a>> {
    let kind = crate::capabilities::harness_of(driver);
    if kind == OVERLAY_DRIVER {
        return Ok(());
    }
    Err(if per_model {
        RouteRefusal::WrongDriverPerModel { what, route, kind }
    } else {
        RouteRefusal::WrongDriver { what, route, kind }
    })
}

/// One object route entry: its keys, its class, then either its single
/// route-wide `overlay` or its per-model `overlays` map, which only the
/// overlay driver reads.
fn object_entry<'a>(
    entry: &'a Map<String, Value>,
    what: &'a str,
    route: &'a str,
    driver: &'a [String],
    directory: &Path,
) -> Result<(EgressClass, RouteOverlays), RouteFault<'a>> {
    only_keys(entry, &ROUTE_KEYS, &format!("{what} 'routes.{route}'"))?;
    let egress = entry
        .get("egress")
        .ok_or(RouteRefusal::NeedsEgress { what, route })?;
    let class = route_egress(egress, route, what)?;
    let overlays = match (entry.get("overlay"), entry.get("overlays")) {
        (Some(_), Some(_)) => return Err(RouteRefusal::BothOverlayForms { what, route }.into()),
        (None, None) => return Err(RouteRefusal::NeedsOverlay { what, route }.into()),
        (Some(overlay), None) => {
            ensure_overlay_driver(driver, what, route, false)?;
            RouteOverlays::Single(overlay_declaration(overlay, what, route, directory)?)
        }
        (None, Some(overlays)) => {
            ensure_overlay_driver(driver, what, route, true)?;
            per_model_overlays(overlays, what, route, directory)?
        }
    };
    Ok((class, overlays))
}

/// The per-model `overlays` branch of [`object_entry`] (#1588): a non-empty
/// object keyed by plain model ids on `route`, each value checked by the same
/// overlay rules as the single form.
fn per_model_overlays<'a>(
    raw: &'a Value,
    what: &'a str,
    route: &'a str,
    directory: &Path,
) -> Result<RouteOverlays, RouteFault<'a>> {
    let Some(entries) = raw.as_object() else {
        return Err(RouteRefusal::OverlaysNotObject { what, route }.into());
    };
    if entries.is_empty() {
        return Err(RouteRefusal::OverlaysEmpty { what, route }.into());
    }
    let mut by_model = BTreeMap::new();
    for (model, value) in entries {
        if !plain_model_id(model) {
            return Err(RouteRefusal::BadOverlayModelKey { what, route }.into());
        }
        let declared = model_overlay_declaration(value, what, route, model, directory)?;
        by_model.insert(model.clone(), declared);
    }
    Ok(RouteOverlays::PerModel(by_model))
}

/// The class an object entry's `egress` states, refused in the closed
/// vocabulary without echoing the value.
fn route_egress<'a>(
    declared: &Value,
    route: &'a str,
    what: &'a str,
) -> Result<EgressClass, RouteRefusal<'a>> {
    declared
        .as_str()
        .and_then(EgressClass::parse)
        .ok_or(RouteRefusal::BadEgress { what, route })
}

/// The adapter file's own directory, canonical, where its overlay paths
/// resolve.
fn directory<'a>(path: &Path, what: &'a str) -> Result<PathBuf, RouteRefusal<'a>> {
    path.parent()
        .unwrap_or_else(|| Path::new(""))
        .canonicalize()
        .map_err(|_| RouteRefusal::NoDirectory { what })
}

/// One overlay declaration: `file` and `sha256`, checked against the file
/// the first names. Every refusal names the adapter, the route and the
/// field, never the value.
fn overlay_declaration(
    raw: &Value,
    what: &str,
    route: &str,
    directory: &Path,
) -> Result<DeclaredRouteOverlay, LibraryError> {
    overlay_declaration_with(
        raw,
        what,
        route,
        directory,
        |path| std::fs::metadata(path),
        |path| std::fs::read(path),
    )
    .map_err(|fault| match fault {
        OverlayFault::Library(error) => error,
        OverlayFault::Refused(refusal) => LibraryError::Invalid(refusal.to_string()),
    })
}

/// The text the canonicalize failure and the not-a-file check share.
const NOT_REGULAR: &str =
    "does not resolve to a regular file inside the adapter file's own directory";
/// The text the metadata fault and the read fault share.
const UNREADABLE: &str =
    "does not resolve to a readable regular file inside the adapter file's own directory";
/// The text the metadata bound and the read bound share.
const OVER_BOUND: &str = "is past the route overlay's byte bound";

/// Why one overlay declaration was refused: one variant per check, in the
/// order the checks run, so a test can tell which fired even where two
/// share their words. Each names the adapter, the route and the field,
/// never the value or a path. It becomes text only in
/// [`overlay_declaration`].
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
enum OverlayRefusal<'a> {
    #[error(
        "{what} 'routes.{route}.overlay.file' must be relative to the adapter file's own directory"
    )]
    Absolute { what: &'a str, route: &'a str },
    #[error(
        "{what} 'routes.{route}.overlay.file' must not traverse out of the adapter file's own \
         directory"
    )]
    Traverses { what: &'a str, route: &'a str },
    #[error("{what} 'routes.{route}.overlay.file' {text}", text = NOT_REGULAR)]
    Unresolved { what: &'a str, route: &'a str },
    #[error(
        "{what} 'routes.{route}.overlay.file' resolves outside the adapter file's own directory"
    )]
    Outside { what: &'a str, route: &'a str },
    #[error("{what} 'routes.{route}.overlay.file' {text}", text = UNREADABLE)]
    MetadataUnreadable { what: &'a str, route: &'a str },
    #[error("{what} 'routes.{route}.overlay.file' {text}", text = NOT_REGULAR)]
    NotRegular { what: &'a str, route: &'a str },
    #[error("{what} 'routes.{route}.overlay.file' {text}", text = OVER_BOUND)]
    MetadataOverBound { what: &'a str, route: &'a str },
    #[error(
        "{what} 'routes.{route}.overlay.sha256' must be a 64-character lowercase hexadecimal \
         digest"
    )]
    Malformed { what: &'a str, route: &'a str },
    #[error("{what} 'routes.{route}.overlay.file' {text}", text = UNREADABLE)]
    ReadUnreadable { what: &'a str, route: &'a str },
    #[error("{what} 'routes.{route}.overlay.file' {text}", text = OVER_BOUND)]
    ReadOverBound { what: &'a str, route: &'a str },
    #[error(
        "{what} 'routes.{route}.overlay.sha256' does not equal the digest of the file this \
         route declares"
    )]
    Mismatch { what: &'a str, route: &'a str },
}

/// One overlay check failure, independent of whether it belongs to the single
/// route-wide `overlay` or a per-model `overlays.<model>` entry (decision 0071
/// ruling 5: one check, two field paths).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OverlayIssue {
    Absolute,
    Traverses,
    Unresolved,
    Outside,
    MetadataUnreadable,
    NotRegular,
    MetadataOverBound,
    Malformed,
    ReadUnreadable,
    ReadOverBound,
    Mismatch,
}

impl OverlayIssue {
    /// The field (`file` or `sha256`) and fixed refusal reason for this check.
    fn detail(self) -> (&'static str, &'static str) {
        match self {
            Self::Absolute => (
                "file",
                "must be relative to the adapter file's own directory",
            ),
            Self::Traverses => (
                "file",
                "must not traverse out of the adapter file's own directory",
            ),
            Self::Unresolved | Self::NotRegular => ("file", NOT_REGULAR),
            Self::Outside => ("file", "resolves outside the adapter file's own directory"),
            Self::MetadataUnreadable | Self::ReadUnreadable => ("file", UNREADABLE),
            Self::MetadataOverBound | Self::ReadOverBound => ("file", OVER_BOUND),
            Self::Malformed => (
                "sha256",
                "must be a 64-character lowercase hexadecimal digest",
            ),
            Self::Mismatch => (
                "sha256",
                "does not equal the digest of the file this route declares",
            ),
        }
    }

    /// Map this check failure onto the single-form [`OverlayRefusal`].
    fn into_single<'a>(self, what: &'a str, route: &'a str) -> OverlayRefusal<'a> {
        match self {
            Self::Absolute => OverlayRefusal::Absolute { what, route },
            Self::Traverses => OverlayRefusal::Traverses { what, route },
            Self::Unresolved => OverlayRefusal::Unresolved { what, route },
            Self::Outside => OverlayRefusal::Outside { what, route },
            Self::MetadataUnreadable => OverlayRefusal::MetadataUnreadable { what, route },
            Self::NotRegular => OverlayRefusal::NotRegular { what, route },
            Self::MetadataOverBound => OverlayRefusal::MetadataOverBound { what, route },
            Self::Malformed => OverlayRefusal::Malformed { what, route },
            Self::ReadUnreadable => OverlayRefusal::ReadUnreadable { what, route },
            Self::ReadOverBound => OverlayRefusal::ReadOverBound { what, route },
            Self::Mismatch => OverlayRefusal::Mismatch { what, route },
        }
    }
}

/// Typed refusal for one per-model `routes.<route>.overlays.<model>` entry:
/// names the adapter, the route, the plain model key and the field, never a
/// path, a digest or a file's content.
#[derive(Debug, PartialEq, Eq)]
struct ModelOverlayRefusal<'a> {
    what: &'a str,
    route: &'a str,
    model: &'a str,
    issue: OverlayIssue,
}

impl fmt::Display for ModelOverlayRefusal<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (field, reason) = self.issue.detail();
        write!(
            f,
            "{} 'routes.{}.overlays.{}.{field}' {reason}",
            self.what, self.route, self.model
        )
    }
}

/// What [`overlay_declaration_with`] refuses with: the shared readers'
/// own [`LibraryError`], carried unchanged, or this file's typed refusal.
#[derive(Debug)]
enum OverlayFault<'a> {
    Library(LibraryError),
    Refused(OverlayRefusal<'a>),
}

/// What [`check_overlay_with`] refuses with before the caller names either the
/// single `overlay` or a per-model `overlays.<model>` field path.
enum CheckedOverlayFault {
    Library(LibraryError),
    Issue(OverlayIssue),
}

impl From<LibraryError> for CheckedOverlayFault {
    fn from(error: LibraryError) -> Self {
        Self::Library(error)
    }
}

impl From<OverlayIssue> for CheckedOverlayFault {
    fn from(issue: OverlayIssue) -> Self {
        Self::Issue(issue)
    }
}

/// One per-model overlay entry under `routes.<route>.overlays.<model>`, checked
/// by the same rules as the single `overlay` form.
fn model_overlay_declaration(
    raw: &Value,
    what: &str,
    route: &str,
    model: &str,
    directory: &Path,
) -> Result<DeclaredRouteOverlay, LibraryError> {
    let at = format!("{what} 'routes.{route}.overlays.{model}'");
    check_overlay_with(
        raw,
        &at,
        directory,
        |path| std::fs::metadata(path),
        |path| std::fs::read(path),
    )
    .map_err(|fault| match fault {
        CheckedOverlayFault::Library(error) => error,
        CheckedOverlayFault::Issue(issue) => LibraryError::Invalid(
            ModelOverlayRefusal {
                what,
                route,
                model,
                issue,
            }
            .to_string(),
        ),
    })
}

/// [`overlay_declaration`] over an injected metadata read and file read,
/// the closure seams the fault tests use. Production's one path is the
/// call above with `std::fs::metadata` and `std::fs::read`.
fn overlay_declaration_with<'a, M, R>(
    raw: &Value,
    what: &'a str,
    route: &'a str,
    directory: &Path,
    metadata: M,
    read: R,
) -> Result<DeclaredRouteOverlay, OverlayFault<'a>>
where
    M: FnOnce(&Path) -> std::io::Result<std::fs::Metadata>,
    R: FnOnce(&Path) -> std::io::Result<Vec<u8>>,
{
    let at = format!("{what} 'routes.{route}.overlay'");
    check_overlay_with(raw, &at, directory, metadata, read).map_err(|fault| match fault {
        CheckedOverlayFault::Library(error) => OverlayFault::Library(error),
        CheckedOverlayFault::Issue(issue) => OverlayFault::Refused(issue.into_single(what, route)),
    })
}

/// The single shared check for one overlay object (`file` and `sha256`).
fn check_overlay_with<M, R>(
    raw: &Value,
    at: &str,
    directory: &Path,
    metadata: M,
    read: R,
) -> Result<DeclaredRouteOverlay, CheckedOverlayFault>
where
    M: FnOnce(&Path) -> std::io::Result<std::fs::Metadata>,
    R: FnOnce(&Path) -> std::io::Result<Vec<u8>>,
{
    let declared = object(raw, at)?;
    only_keys(declared, &OVERLAY_KEYS, at)?;
    let file = string(declared, "file", at)?;
    let resolved = checked_overlay_path(&file, directory)?;
    let meta = metadata(&resolved).map_err(|_| OverlayIssue::MetadataUnreadable)?;
    if !meta.is_file() {
        return Err(OverlayIssue::NotRegular.into());
    }
    if meta.len() > MAX_BYTES {
        return Err(OverlayIssue::MetadataOverBound.into());
    }
    let sha256 = string(declared, "sha256", at)?;
    if !is_sha256_hex(&sha256) {
        return Err(OverlayIssue::Malformed.into());
    }
    let bytes = read(&resolved).map_err(|_| OverlayIssue::ReadUnreadable)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(OverlayIssue::ReadOverBound.into());
    }
    if sha256_bytes(&bytes) != sha256 {
        return Err(OverlayIssue::Mismatch.into());
    }
    Ok(DeclaredRouteOverlay {
        file,
        path: resolved,
        sha256,
    })
}

/// The declared file's canonical path, held inside the adapter's own
/// directory through symlinks. The two lexical refusals come first, so an
/// absolute path or a `..` component is named as itself rather than as an
/// escape.
fn checked_overlay_path(file: &str, directory: &Path) -> Result<PathBuf, OverlayIssue> {
    let relative = Path::new(file);
    if relative.is_absolute() {
        return Err(OverlayIssue::Absolute);
    }
    if relative
        .components()
        .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(OverlayIssue::Traverses);
    }
    let resolved = directory
        .join(relative)
        .canonicalize()
        .map_err(|_| OverlayIssue::Unresolved)?;
    if !resolved.starts_with(directory) {
        return Err(OverlayIssue::Outside);
    }
    Ok(resolved)
}

#[cfg(test)]
fn overlay_path<'a>(
    file: &str,
    what: &'a str,
    route: &'a str,
    directory: &Path,
) -> Result<PathBuf, OverlayRefusal<'a>> {
    checked_overlay_path(file, directory).map_err(|issue| issue.into_single(what, route))
}

#[cfg(test)]
mod tests;
