//! What a site declares under `hands` (decision 0043), read once into its
//! type and refused by name.

use brokkr_core::egress::EgressPolicy;
use serde_json::{json, Map, Value};

use super::{BindRefusal, SpecRefusal};

/// Where the boundary lives (decision 0046 ruling 1), said once for
/// every site that tries to write it into a bundle or an agent file.
pub const BOUNDARY_IS_THE_REALMS: &str = "the boundary is declared by the realm \
    (realms.json, forge.realms/v4) and never by a bundle or an agent, because the \
    machine a realm runs on is the realm's fact (decision 0046 ruling 1)";

/// How a bound host path may be touched from inside the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindMode {
    /// Read-only.
    Ro,
    /// Read-write: writes land on the host. For the worktree and for
    /// nothing a hostile command could turn into a program you run.
    Rw,
    /// An overlay: the host path is the read-only lower layer and every
    /// write goes to an upper layer that lives for the seat and never
    /// touches the host. A toolchain cache is bound this way.
    Overlay,
}

impl BindMode {
    fn name(self) -> &'static str {
        match self {
            BindMode::Ro => "ro",
            BindMode::Rw => "rw",
            BindMode::Overlay => "overlay",
        }
    }
}

/// One extra bind into the box. `path` may start with `~/`, resolved
/// against the host home at spawn; `mask` names files UNDER the bind
/// that are hidden behind `/dev/null` — a credentials file inside a
/// toolchain directory that must otherwise be readable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bind {
    pub path: String,
    pub mode: BindMode,
    pub mask: Vec<String>,
}

/// What a site declared under `hands`. The string `"workspace"` is the
/// default spec; an object refines it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HandsSpec {
    pub network: bool,
    pub binds: Vec<Bind>,
    pub max_cpus: Option<usize>,
    pub egress: Option<EgressPolicy>,
}

impl HandsSpec {
    /// Parse a site's `hands` value, refusing in its typed [`SpecRefusal`].
    /// Closed vocabulary: the kind is `workspace` and nothing else; unknown
    /// keys are refused, because a dropped key here would be a dropped boundary.
    pub fn parse(raw: &Value) -> Result<HandsSpec, SpecRefusal> {
        match raw {
            Value::String(kind) if kind == "workspace" => Ok(HandsSpec::default()),
            Value::String(kind) => Err(SpecRefusal::UnknownKind { kind: kind.clone() }),
            Value::Object(object) => HandsSpec::checked_object(object),
            got => Err(SpecRefusal::NotKindOrObject {
                got: got.to_string(),
            }),
        }
    }

    /// The object's checks, in order, each refusing in its own variant.
    fn checked_object(object: &Map<String, Value>) -> Result<HandsSpec, SpecRefusal> {
        // Named as a misplaced field, never as an unknown key: the author
        // is told where the word lives (decision 0046 ruling 1).
        if object.contains_key("boundary") {
            return Err(SpecRefusal::Boundary);
        }
        let known = ["kind", "network", "binds", "max_cpus", "egress"];
        if let Some(key) = object.keys().find(|key| !known.contains(&key.as_str())) {
            return Err(SpecRefusal::UnknownKey { key: key.clone() });
        }
        if object.get("kind").and_then(Value::as_str) != Some("workspace") {
            return Err(SpecRefusal::Kind);
        }
        let network = match object.get("network") {
            None => false,
            Some(Value::Bool(flag)) => *flag,
            Some(got) => {
                return Err(SpecRefusal::Network {
                    got: got.to_string(),
                });
            }
        };
        let mut binds = Vec::new();
        if let Some(raw_binds) = object.get("binds") {
            let Some(entries) = raw_binds.as_array() else {
                return Err(SpecRefusal::BindsNotArray);
            };
            for entry in entries {
                binds.push(Bind::checked(entry).map_err(SpecRefusal::Bind)?);
            }
        }
        let max_cpus = match object.get("max_cpus") {
            None => None,
            Some(value) => match value.as_u64().filter(|n| *n >= 1) {
                Some(n) => Some(usize::try_from(n).unwrap_or(usize::MAX)),
                None => {
                    return Err(SpecRefusal::MaxCpus {
                        got: value.to_string(),
                    });
                }
            },
        };
        Ok(HandsSpec {
            network,
            binds,
            max_cpus,
            egress: object
                .get("egress")
                .map(|raw| egress(raw, network))
                .transpose()?,
        })
    }

    /// The spec as data again: what the manifest pins and what
    /// `brokkr hands serve --spec` is handed.
    pub fn to_value(&self) -> Value {
        let mut object = Map::new();
        object.insert("kind".to_string(), json!("workspace"));
        object.insert("network".to_string(), json!(self.network));
        object.insert(
            "binds".to_string(),
            json!(self
                .binds
                .iter()
                .map(|bind| json!({
                    "path": bind.path,
                    "mode": bind.mode.name(),
                    "mask": bind.mask,
                }))
                .collect::<Vec<_>>()),
        );
        if let Some(max_cpus) = self.max_cpus {
            object.insert("max_cpus".to_string(), json!(max_cpus));
        }
        if let Some(policy) = &self.egress {
            object.insert("egress".to_string(), json!(policy));
        }
        Value::Object(object)
    }
}

/// The containing document has already passed canonical strict parsing.
fn egress(raw: &Value, network: bool) -> Result<EgressPolicy, SpecRefusal> {
    if network {
        return Err(SpecRefusal::EgressWithNetwork);
    }
    if !raw.is_object() {
        return Err(SpecRefusal::EgressShape);
    }
    let policy: EgressPolicy =
        serde_json::from_value(raw.clone()).map_err(|_| SpecRefusal::EgressShape)?;
    policy
        .validate()
        .map_err(|error| SpecRefusal::EgressPolicy {
            reason: error.to_string(),
        })?;
    Ok(policy)
}

impl Bind {
    /// The bind's checks, in order, each refusing in its own variant.
    pub(super) fn checked(raw: &Value) -> Result<Bind, BindRefusal> {
        let Some(object) = raw.as_object() else {
            return Err(BindRefusal::NotObject);
        };
        let known = ["path", "mode", "mask"];
        if let Some(key) = object.keys().find(|key| !known.contains(&key.as_str())) {
            return Err(BindRefusal::UnknownKey { key: key.clone() });
        }
        let present = object.get("path").and_then(Value::as_str);
        let Some(path) = present.filter(|path| !path.is_empty()) else {
            return Err(BindRefusal::NoPath);
        };
        let path = path.to_string();
        let mode = match object.get("mode").and_then(Value::as_str) {
            Some("ro") => BindMode::Ro,
            Some("rw") => BindMode::Rw,
            Some("overlay") => BindMode::Overlay,
            _ => return Err(BindRefusal::Mode { path }),
        };
        let mut mask = Vec::new();
        if let Some(raw_mask) = object.get("mask") {
            let Some(names) = raw_mask.as_array() else {
                return Err(BindRefusal::MaskNotArray { path });
            };
            for name in names {
                match name.as_str().filter(|name| one_name(name)) {
                    Some(name) => mask.push(name.to_string()),
                    None => return Err(BindRefusal::MaskName { path }),
                }
            }
        }
        Ok(Bind { path, mode, mask })
    }
}

/// Whether `name` is one file's name a mask may hide: one normal path
/// component, not empty, `.` or `..`, and holding no `/` (#1091 ar3).
fn one_name(name: &str) -> bool {
    let first = std::path::Path::new(name).components().next();
    !name.contains('/') && matches!(first, Some(std::path::Component::Normal(_)))
}
