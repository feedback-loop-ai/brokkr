//! The steps of one adapter definition, each a group of its fields, in
//! the order `parse_adapter` reads them: the invocation, the served
//! models, the tool permissions, the MCP carriage, the pinning flags, the
//! hands and the fields the definition settles last. Every refusal stays
//! in the order it was written, so a file failing several checks reports
//! the same first one.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use brokkr_core::canonical::sha256_bytes;
use serde_json::{Map, Value};

use super::route;
use super::{
    adapter_egress, auth, capability, hands_notice, harness_hands, invalid, models, name_map,
    named, no_notice_without_workspace, object, only_keys, pin_flag, route_name, string,
    string_array, trust_tier, EgressClass, HarnessHands, LibraryError, McpSupport, ToolPermissions,
    TrustTier, ROUTE_GRAMMAR,
};
use brokkr_core::seat::is_declared_record_kind;
use brokkr_protocol::adapter_data::AdapterKind;

use crate::agents::kinds::{RecordKinds, RootKind, RootShapeUnmet};
use crate::agents::mcp::McpDecoded;
use crate::agents::ResumeAssessment;

/// Every top-level key an adapter file may write; any other is refused.
pub(super) const ADAPTER_KEYS: [&str; 21] = [
    "provider",
    "trust_tier",
    "egress",
    "routes",
    "credentials",
    "harness_auth",
    "binary",
    "hint",
    "driver",
    "models",
    "judges",
    "model_flag",
    "efforts",
    "effort_flag",
    "effortless_routes",
    "tool_permissions",
    "mcp",
    "hands",
    "resume",
    "record_kinds",
    "native_capabilities",
];

/// Decision 0075 ruling 2: the kinds this harness's seat records name, a
/// `transcript` kind and, where the harness confirms one, a
/// `root_session` kind, each one seat-record v8 kind. Absent declares
/// nothing, which every shipped adapter is: the built-in drivers declare
/// their own kinds by writing them. `none` needs no declaration, so it is
/// refused here as a declaration of nothing. A `root_session` kind names
/// in `resume_shape` the shape (or non-empty list of distinct shapes) of
/// `resume` its seats rejoin by, and a `resume_shape` stands only beside one
/// (the controller's ruling R14; decision 0075 addendum of 2026-12-01, #1492).
pub(super) fn record_kinds(
    map: &Map<String, Value>,
    what: &str,
    resume: &ResumeAssessment,
) -> Result<Option<RecordKinds>, LibraryError> {
    let Some(declared) = map.get("record_kinds") else {
        return Ok(None);
    };
    let (transcript, root) = declared_kinds(declared, what)?;
    root_needs_resume(map, what, root.kind.is_some())?;
    Ok(Some(RecordKinds {
        transcript,
        root_session: root_kind(root, what, resume)?,
    }))
}

/// The root half of a `record_kinds` object as written: its root kind,
/// already judged, and the object kept for the `resume_shape` read after
/// the `resume` check.
struct DeclaredRoot<'a> {
    raw: &'a Map<String, Value>,
    what: String,
    kind: Option<String>,
}

/// The `record_kinds` object's kinds, each judged, the transcript's before
/// the root's.
fn declared_kinds<'a>(
    declared: &'a Value,
    adapter: &str,
) -> Result<(String, DeclaredRoot<'a>), LibraryError> {
    let what = format!("{adapter} 'record_kinds'");
    let raw = object(declared, &what)?;
    only_keys(raw, &["transcript", "root_session", "resume_shape"], &what)?;
    let transcript = one_kind(raw, "transcript", &what)?;
    let kind = match raw.contains_key("root_session") {
        true => Some(one_kind(raw, "root_session", &what)?),
        false => None,
    };
    Ok((transcript, DeclaredRoot { raw, what, kind }))
}

/// The kind `raw` writes at `key`: one kind word, never `none`.
fn one_kind(raw: &Map<String, Value>, key: &str, what: &str) -> Result<String, LibraryError> {
    let kind = string(raw, key, what)?;
    match is_declared_record_kind(&kind) {
        true => Ok(kind),
        false => invalid(format!(
            "{what} '{key}' must be one kind of at most 40 bytes matching \
             ^[a-z][a-z0-9]*(-[a-z0-9]+)*$, and not 'none'"
        )),
    }
}

/// A root session kind is what a rejoin would be offered on, and whether
/// one exists is a capability: declared, never defaulted (decision 0075
/// ruling 1).
fn root_needs_resume(
    map: &Map<String, Value>,
    adapter: &str,
    rooted: bool,
) -> Result<(), LibraryError> {
    match rooted && !map.contains_key("resume") {
        true => Err(LibraryError::RootWithoutResume {
            adapter: adapter.to_string(),
        }),
        false => Ok(()),
    }
}

/// Collect a JSON array's string items, optionally refusing empty strings,
/// with the caller's exact refusal text. Shared by `string_array` and
/// `resume_shape_names` so the list walk lives once.
pub(super) fn string_items(
    items: &[Value],
    allow_empty: bool,
    refusal: impl FnOnce() -> String,
) -> Result<Vec<String>, LibraryError> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item.as_str() {
            Some(text) if allow_empty || !text.is_empty() => out.push(text.to_string()),
            _ => return invalid(refusal()),
        }
    }
    Ok(out)
}

/// Parse `record_kinds.resume_shape` as one non-empty shape name or a list of
/// non-empty shape names. A single string and a one-member list normalize to
/// the same vector (#1492).
fn resume_shape_names(
    raw: &Map<String, Value>,
    what: &str,
) -> Result<Option<Vec<String>>, LibraryError> {
    let Some(value) = raw.get("resume_shape") else {
        return Ok(None);
    };
    match value {
        Value::String(text) if !text.is_empty() => Ok(Some(vec![text.clone()])),
        Value::Array(items) => Ok(Some(string_items(items, false, || {
            format!("{what} 'resume_shape' must hold non-empty strings only")
        })?)),
        _ => invalid(format!(
            "{what} 'resume_shape' must be a non-empty string or an array of non-empty strings"
        )),
    }
}

/// The root kind paired with the `resume` shape or non-empty list of distinct
/// `resume` shapes its seats rejoin by, each named only beside the other (the
/// controller's ruling R14; decision 0075 addendum of 2026-12-01, #1492).
fn root_kind(
    root: DeclaredRoot<'_>,
    adapter: &str,
    resume: &ResumeAssessment,
) -> Result<Option<RootKind>, LibraryError> {
    let shapes = resume_shape_names(root.raw, &root.what)?;
    let refused = |unmet| {
        let adapter = adapter.to_string();
        Err(LibraryError::RootShape { adapter, unmet })
    };
    let (kind, resume_shape) = match (root.kind, shapes) {
        (None, None) => return Ok(None),
        (Some(_), None) => return refused(RootShapeUnmet::Unnamed),
        (None, Some(_)) => return refused(RootShapeUnmet::Rootless),
        (Some(kind), Some(shapes)) => (kind, shapes),
    };
    if resume_shape.is_empty() {
        return refused(RootShapeUnmet::Empty);
    }
    let mut seen = BTreeSet::new();
    for shape in &resume_shape {
        if !seen.insert(shape.as_str()) {
            return refused(RootShapeUnmet::Repeated(shape.clone()));
        }
        if resume.shape(shape).is_none() {
            return refused(RootShapeUnmet::Undeclared(shape.clone()));
        }
    }
    Ok(Some(RootKind { kind, resume_shape }))
}

/// Who the provider is and how it is invoked, with the native inventory
/// its driver's harness judges.
pub(super) struct Invocation {
    pub(super) native: crate::capabilities::NativeInventory,
    pub(super) provider: String,
    pub(super) binary: String,
    pub(super) driver: Vec<String>,
}

pub(super) fn invocation(
    name: &str,
    map: &Map<String, Value>,
    strict_problem: Option<String>,
    what: &str,
) -> Result<Invocation, LibraryError> {
    // Every adapter is authority data: its native capabilities (decision
    // 0065 ruling 4) and its models' tiers (decision 0075 ruling 5)
    // alike, so a key written twice anywhere in the file is a refusal
    // rather than whichever copy came second. `strict_problem` is what
    // the one strict parse of the adapter's bytes refused (`json_of`),
    // and `map` is then the lenient parse it is refused beside.
    if let Some(problem) = strict_problem {
        return invalid(format!("{what}: {problem}"));
    }
    let native = crate::capabilities::NativeInventory::parse(what, map.get("native_capabilities"))
        .map_err(LibraryError::Invalid)?;
    let provider = string(map, "provider", what)?;
    if provider != name {
        return invalid(format!(
            "{what} declares provider '{provider}' but the file is named \
             '{name}.json'; the file name is the provider name"
        ));
    }
    let binary = string(map, "binary", what)?;
    let driver = string_array(map, "driver", what)?;
    if driver.is_empty() {
        return invalid(format!("{what} 'driver' is empty; it is the invocation"));
    }
    // Rebuild unit 11: both declared halves parse under the grammar of the
    // harness this adapter dispatches, here, whether or not a realm uses
    // them (operator ruling 2).
    native
        .check_declared(what, crate::capabilities::harness_of(&driver))
        .map_err(LibraryError::Invalid)?;
    Ok(Invocation {
        native,
        provider,
        binary,
        driver,
    })
}

/// The abstract models the adapter serves, the ones it marks
/// provisional, and the judges among them.
pub(super) struct Served {
    pub(super) models: BTreeMap<String, String>,
    pub(super) model_min_cli_versions: BTreeMap<String, String>,
    pub(super) provisional: BTreeSet<String>,
    pub(super) judges: Vec<String>,
}

pub(super) fn served(
    map: &Map<String, Value>,
    what: &str,
    driver: &[String],
) -> Result<Served, LibraryError> {
    let models::ParsedModels {
        models,
        min_cli_versions: model_min_cli_versions,
        provisional,
    } = models::models(map, what)?;
    let judges = match map.get("judges") {
        Some(_) => string_array(map, "judges", what)?,
        None => Vec::new(),
    };
    named(&judges, "judges", what)?;
    let harness = crate::capabilities::harness_of(driver);
    if AdapterKind::parse(harness).is_some_and(AdapterKind::requires_provisional_office)
        && (provisional.len() != models.len() || !judges.is_empty())
    {
        return invalid(format!(
            "{what} dispatches '{harness}', which requires every model to be provisional and judges to be empty"
        ));
    }
    for judge in &judges {
        if !models.contains_key(judge) {
            return invalid(format!(
                "{what} declares judge '{judge}' but maps no model with that abstract name"
            ));
        }
    }
    Ok(Served {
        models,
        model_min_cli_versions,
        provisional,
        judges,
    })
}

/// The per-tool allow-list mapping, or the measured gap where there is
/// none.
pub(super) fn tool_permissions(
    map: &Map<String, Value>,
    what: &str,
) -> Result<(Option<ToolPermissions>, Option<String>), LibraryError> {
    // Three legal shapes, two outcomes. `"unsupported"` and a declared
    // gap BOTH yield `None` — the refusal in `compose` is identical, so
    // no seat gains power by the reason existing. What the reason buys
    // is that a future reader learns the gap was MEASURED against the
    // provider's CLI, not defaulted by whoever wrote the file first.
    let (tool_permissions, tool_permissions_gap) = match capability(map, "tool_permissions", what)?
    {
        None => (None, None),
        Some(value) => {
            let raw = object(value, &format!("{what} 'tool_permissions'"))?;
            if raw.contains_key("unsupported") {
                only_keys(raw, &["unsupported"], &format!("{what} 'tool_permissions'"))?;
                (
                    None,
                    Some(string(
                        raw,
                        "unsupported",
                        &format!("{what} 'tool_permissions'"),
                    )?),
                )
            } else {
                only_keys(
                    raw,
                    &["flag", "separator", "names"],
                    &format!("{what} 'tool_permissions'"),
                )?;
                (
                    Some(ToolPermissions {
                        flag: string(raw, "flag", &format!("{what} 'tool_permissions'"))?,
                        separator: string(raw, "separator", &format!("{what} 'tool_permissions'"))?,
                        names: name_map(raw, "names", &format!("{what} 'tool_permissions'"))?,
                    }),
                    None,
                )
            }
        }
    };
    Ok((tool_permissions, tool_permissions_gap))
}

/// The MCP carriage, decoded against the driver; admitted once the
/// hands and the resume assessment are read.
pub(super) fn mcp(
    map: &Map<String, Value>,
    what: &str,
    driver: &[String],
) -> Result<McpDecoded, LibraryError> {
    Ok(McpSupport::decode(
        what,
        capability(map, "mcp", what)?,
        driver,
    )?)
}

/// The install hint, and how a pin reaches the provider: the model flag,
/// the effort vocabulary and the routes that refuse every effort.
pub(super) struct Pinning {
    pub(super) hint: Option<String>,
    pub(super) model_flag: Option<String>,
    pub(super) efforts: Vec<String>,
    pub(super) effortless_routes: BTreeMap<String, String>,
}

pub(super) fn pinning(map: &Map<String, Value>, what: &str) -> Result<Pinning, LibraryError> {
    let hint = match map.get("hint") {
        None => None,
        Some(_) => Some(string(map, "hint", what)?),
    };
    let model_flag = pin_flag(map, "model_flag", what)?;
    // The effort vocabulary this provider declares (decision 0035
    // ruling 5), read beside the flag that expresses it. Required, and
    // required even when empty, for the reason `model_flag` is: an
    // absent declaration would read as "effortless" and quietly excuse
    // every seat this provider serves from the pin — which is the
    // implicit default ruling 1 exists to refuse.
    let efforts = string_array(map, "efforts", what)?;
    named(&efforts, "efforts", what)?;
    Ok(Pinning {
        hint,
        model_flag,
        efforts,
        effortless_routes: effortless_routes(map, what)?,
    })
}

/// Decision 0035 addendum 2026-09-11: routes measured as refusing
/// every reasoning level, mapped to the measurement that listed
/// them. Absent is no such route — an absent declaration excuses
/// nothing, which is the implicit-default refusal ruling 1 exists
/// for. Keys obey the route grammar, like `routes` and
/// `credentials`; values are non-empty evidence strings.
fn effortless_routes(
    map: &Map<String, Value>,
    what: &str,
) -> Result<BTreeMap<String, String>, LibraryError> {
    let effortless_routes = match map.get("effortless_routes") {
        None => BTreeMap::new(),
        Some(declared) => {
            let Some(entries) = declared.as_object() else {
                return invalid(format!(
                    "{what} 'effortless_routes' must be an object of route name → measurement"
                ));
            };
            let mut out = BTreeMap::new();
            for (route, value) in entries {
                if !route_name(route) {
                    return invalid(format!(
                        "{what} 'effortless_routes' names '{route}', which does not match {ROUTE_GRAMMAR}"
                    ));
                }
                match value.as_str() {
                    Some(text) if !text.is_empty() => {
                        out.insert(route.clone(), text.to_string());
                    }
                    _ => {
                        return invalid(format!(
                            "{what} 'effortless_routes.{route}' must be a non-empty string naming the measurement"
                        ))
                    }
                }
            }
            out
        }
    };
    Ok(effortless_routes)
}

/// How the provider puts its hands in the box, or why it cannot.
pub(super) struct Hands {
    pub(super) hands: Option<Vec<String>>,
    pub(super) hands_gap: Option<String>,
    pub(super) harness: HarnessHands,
    pub(super) hands_notice: Option<brokkr_protocol::adapter_data::HandsNotice>,
}

pub(super) fn hands(map: &Map<String, Value>, what: &str) -> Result<Hands, LibraryError> {
    // Decision 0043: how the provider puts its hands in the box, or the
    // measured reason it cannot. The same three legal shapes as
    // `tool_permissions`, for the same reason.
    // Absent is legal here, unlike `tool_permissions`: the key arrived
    // with decision 0043, and an adapter written before it — including
    // every `brokkr init` scaffold in the field — must keep compiling.
    // Absent reads as unsupported with no reason, fail-closed.
    let (hands, hands_gap, harness, hands_notice) =
        match map.get("hands").map(|_| capability(map, "hands", what)) {
            None | Some(Ok(None)) => (None, None, HarnessHands::default(), None),
            Some(Err(error)) => return Err(error),
            Some(Ok(Some(value))) => {
                let raw = object(value, &format!("{what} 'hands'"))?;
                if raw.contains_key("unsupported") {
                    no_notice_without_workspace(raw, what)?;
                    only_keys(raw, &["unsupported"], &format!("{what} 'hands'"))?;
                    (
                        None,
                        Some(string(raw, "unsupported", &format!("{what} 'hands'"))?),
                        HarnessHands::default(),
                        None,
                    )
                } else {
                    only_keys(
                        raw,
                        &["workspace", "harness", "notice"],
                        &format!("{what} 'hands'"),
                    )?;
                    let workspace = string_array(raw, "workspace", &format!("{what} 'hands'"))?;
                    let notice = hands_notice(raw, &workspace, what)?;
                    (Some(workspace), None, harness_hands(raw, what)?, notice)
                }
            }
        };
    Ok(Hands {
        hands,
        hands_gap,
        harness,
        hands_notice,
    })
}

/// The fields the definition settles after MCP admission, in the order
/// the adapter's fields read them: the trust tier, the egress class and
/// routes, the harness's authentication, the effort flag and the file's
/// digest.
pub(super) struct Settled {
    pub(super) trust_tier: TrustTier,
    pub(super) egress: EgressClass,
    pub(super) routes: BTreeMap<String, EgressClass>,
    pub(super) route_overlays: BTreeMap<String, crate::agents::RouteOverlays>,
    pub(super) harness_auth: Vec<String>,
    pub(super) effort_flag: Option<String>,
    pub(super) digest: String,
}

pub(super) fn settled(
    map: &Map<String, Value>,
    credentials: &BTreeMap<String, String>,
    (path, bytes): (&Path, &[u8]),
    what: &str,
    driver: &[String],
) -> Result<Settled, LibraryError> {
    let trust_tier = trust_tier(map, what)?;
    let egress = adapter_egress(map, what)?;
    let route::Declared { routes, overlays } = route::declarations(map, what, path, driver)?;
    Ok(Settled {
        trust_tier,
        egress,
        routes,
        route_overlays: overlays,
        harness_auth: auth::harness_auth(map, credentials, what)?,
        effort_flag: pin_flag(map, "effort_flag", what)?,
        digest: sha256_bytes(bytes),
    })
}
