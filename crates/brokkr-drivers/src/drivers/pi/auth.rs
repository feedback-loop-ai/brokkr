//! Stage pi's Ultra login in the private launch directory (decision 0166).

use std::collections::HashSet;
use std::fmt;
use std::fs::File;
use std::io::{self, Write};
use std::path::PathBuf;

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

use crate::adapters::mcp::UltraStageDir;
use crate::drivers::secret_mask::{sha256, StagedRead};

use super::{AGENT_DIR_ENV, PI_ULTRA_ROUTE};

const FILE: &str = "auth.json";
const MASK_NAME: &str = "GOOGLE_AI_ULTRA_CREDENTIAL";
const MIN_STAGED_SECRET_BYTES: usize = 8;
pub(super) const SIGN_IN: &str = "pi auth login google-ai-ultra";

/// Recorded public schema field names of pi 1.9's `google-ai-ultra` entry.
/// Any other JSON member name is redacted before reaching an error message so
/// initial validation (before a mask exists) never echoes raw sensitive keys.
const KNOWN_FIELDS: &[&str] = &[
    "type",
    "refresh",
    "access",
    "expires",
    "dpopKey",
    "dpopNonce",
    "kty",
    "crv",
    "x",
    "y",
    "d",
];

/// Lossless JSON tree that preserves repeated object members in wire order so
/// validation never drops an observed string behind a lossy map decode.
pub(super) enum RawJson {
    Scalar(Value),
    String(String),
    Array(Vec<RawJson>),
    Object(Vec<(String, RawJson)>),
}

impl RawJson {
    fn into_value(self) -> Value {
        match self {
            Self::Scalar(value) => value,
            Self::String(text) => Value::String(text),
            Self::Array(items) => Value::Array(items.into_iter().map(Self::into_value).collect()),
            Self::Object(entries) => Value::Object(
                entries
                    .into_iter()
                    .map(|(key, value)| (key, value.into_value()))
                    .collect(),
            ),
        }
    }
}

pub(super) struct RawJsonVisitor;

impl<'de> Visitor<'de> for RawJsonVisitor {
    type Value = RawJson;

    fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E>(self, value: bool) -> Result<RawJson, E> {
        Ok(RawJson::Scalar(Value::Bool(value)))
    }

    fn visit_i64<E>(self, value: i64) -> Result<RawJson, E> {
        Ok(RawJson::Scalar(Value::from(value)))
    }

    fn visit_u64<E>(self, value: u64) -> Result<RawJson, E> {
        Ok(RawJson::Scalar(Value::from(value)))
    }

    fn visit_f64<E>(self, value: f64) -> Result<RawJson, E> {
        Ok(RawJson::Scalar(Value::from(value)))
    }

    fn visit_str<E>(self, value: &str) -> Result<RawJson, E> {
        Ok(RawJson::String(value.to_owned()))
    }

    fn visit_unit<E>(self) -> Result<RawJson, E> {
        Ok(RawJson::Scalar(Value::Null))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<RawJson, A::Error> {
        let mut items = Vec::new();
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(RawJson::Array(items))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RawJson, A::Error> {
        let mut entries = Vec::new();
        while let Some((key, value)) = map.next_entry::<String, RawJson>()? {
            entries.push((key, value));
        }
        Ok(RawJson::Object(entries))
    }
}

impl<'de> Deserialize<'de> for RawJson {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_any(RawJsonVisitor)
    }
}

enum AuthDoc {
    SingleValid {
        entry: Vec<(String, RawJson)>,
        secrets: Vec<(&'static str, Vec<u8>)>,
    },
    Invalid {
        error: StageError,
        secrets: Vec<(&'static str, Vec<u8>)>,
    },
}

pub(super) struct StagedAuth {
    pub(super) path: PathBuf,
    pub(super) digest: [u8; 32],
    pub(super) secrets: Vec<(&'static str, Vec<u8>)>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum StageError {
    #[error("not_logged_in: pi could not read a {PI_ULTRA_ROUTE} credential; run `{SIGN_IN}`")]
    SignIn,
    #[error(
        "pi's {PI_ULTRA_ROUTE} credential field '{field}' is shorter than {MIN_STAGED_SECRET_BYTES} bytes and cannot be safely staged"
    )]
    ShortSecret { field: String },
    #[error(
        "pi's {PI_ULTRA_ROUTE} credential field '{field}' is not a string and cannot be safely staged"
    )]
    NonStringSecret { field: String },
    #[error(
        "pi's {PI_ULTRA_ROUTE} credential contains a duplicate JSON member and cannot be safely staged"
    )]
    DuplicateMember,
    #[error("could not write pi's private {PI_ULTRA_ROUTE} credential file: {}", .0.kind())]
    Write(#[source] io::Error),
}

fn non_empty_env(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

pub(super) fn operator_file() -> Result<PathBuf, StageError> {
    let agent = match non_empty_env(AGENT_DIR_ENV) {
        Some(dir) => dir,
        None => non_empty_env("HOME")
            .ok_or(StageError::SignIn)?
            .join(".pi/agent"),
    };
    Ok(agent.join(FILE))
}

pub(super) fn stage(dir: &UltraStageDir) -> Result<StagedAuth, StageError> {
    let source = File::open(operator_file()?).map_err(|_| StageError::SignIn)?;
    let root: RawJson = serde_json::from_reader(source).map_err(|_| StageError::SignIn)?;
    let (entry, secrets) = match inspect_document(root, false) {
        AuthDoc::SingleValid { entry, secrets } => (entry, secrets),
        AuthDoc::Invalid { error, .. } => return Err(error),
    };
    let body = format!(
        r#"{{"{PI_ULTRA_ROUTE}":{}}}"#,
        RawJson::Object(entry).into_value()
    );
    let mut target = dir.create_private_file(FILE).map_err(StageError::Write)?;
    target
        .write_all(body.as_bytes())
        .map_err(StageError::Write)?;
    Ok(StagedAuth {
        path: dir.path().join(FILE),
        digest: sha256(body.as_bytes()),
        secrets,
    })
}

/// Re-read secret strings from a staged `auth.json` after an in-turn refresh.
/// Uses the same lossless decode, duplicate-member refusal, recursive walk,
/// recorded-type, length, and non-string rules as [`stage`], while always
/// collecting every string leaf reached even when a violation is present so
/// learning and refusing stay separate.
pub(super) fn read_refreshed_secrets(raw: &[u8]) -> StagedRead {
    let Ok(root) = serde_json::from_slice::<RawJson>(raw) else {
        return StagedRead::Unparseable;
    };
    match inspect_document(root, true) {
        AuthDoc::SingleValid { secrets, .. } => StagedRead::Valid(secrets),
        AuthDoc::Invalid { secrets, .. } => StagedRead::Invalid { secrets },
    }
}

fn safe_field_segment(key: &str) -> &str {
    if KNOWN_FIELDS.contains(&key) {
        key
    } else {
        "<redacted>"
    }
}

fn repeated_keys(entries: &[(String, RawJson)]) -> HashSet<&str> {
    let mut seen = HashSet::with_capacity(entries.len());
    let mut repeated = HashSet::new();
    for (key, _) in entries {
        if !seen.insert(key.as_str()) {
            repeated.insert(key.as_str());
        }
    }
    repeated
}

/// Collect every string leaf reachable from the document. For an operator's
/// `auth.json` (`walk_extras` false) only the Ultra entries matter; for a
/// staged refresh (`walk_extras` true) every non-Ultra member is walked too
/// so a secret anywhere in a parseable document is either masked or refused,
/// never dropped or returned as unparseable.
fn inspect_document(root: RawJson, walk_extras: bool) -> AuthDoc {
    let members = match root {
        RawJson::Object(members) => members,
        other => {
            let mut secrets = Vec::new();
            let mut violation = None;
            walk_value(PI_ULTRA_ROUTE, false, &other, &mut secrets, &mut violation);
            return AuthDoc::Invalid {
                error: StageError::SignIn,
                secrets,
            };
        }
    };
    let has_top_dup = !repeated_keys(&members).is_empty();
    let mut ultra_entries = Vec::new();
    let mut extras = Vec::new();
    for (key, value) in members {
        if key == PI_ULTRA_ROUTE {
            ultra_entries.push(value);
        } else if walk_extras {
            extras.push((key, value));
        }
    }
    if has_top_dup {
        let mut secrets = Vec::new();
        let mut violation = Some(StageError::DuplicateMember);
        collect_entries(ultra_entries, &mut secrets, &mut violation);
        collect_extras(extras, &mut secrets, &mut violation);
        return AuthDoc::Invalid {
            error: StageError::DuplicateMember,
            secrets,
        };
    }
    let Some(only) = ultra_entries.pop() else {
        let mut secrets = Vec::new();
        let mut violation = None;
        collect_extras(extras, &mut secrets, &mut violation);
        return AuthDoc::Invalid {
            error: StageError::SignIn,
            secrets,
        };
    };
    let mut secrets = Vec::new();
    let mut violation = None;
    let entry = match only {
        RawJson::Object(entry) => {
            walk_entry(&entry, true, &mut secrets, &mut violation);
            Some(entry)
        }
        other => {
            walk_value(PI_ULTRA_ROUTE, false, &other, &mut secrets, &mut violation);
            None
        }
    };
    let has_extras = !extras.is_empty();
    collect_extras(extras, &mut secrets, &mut violation);
    if has_extras {
        violation.get_or_insert(StageError::SignIn);
    }
    let Some(entry) = entry else {
        return AuthDoc::Invalid {
            error: StageError::SignIn,
            secrets,
        };
    };
    match violation {
        Some(error) => AuthDoc::Invalid { error, secrets },
        None => AuthDoc::SingleValid { entry, secrets },
    }
}

fn collect_entries(
    entries: Vec<RawJson>,
    secrets: &mut Vec<(&'static str, Vec<u8>)>,
    violation: &mut Option<StageError>,
) {
    for entry in entries {
        match entry {
            RawJson::Object(fields) => walk_entry(&fields, false, secrets, violation),
            other => walk_value(PI_ULTRA_ROUTE, false, &other, secrets, violation),
        }
    }
}

fn collect_extras(
    extras: Vec<(String, RawJson)>,
    secrets: &mut Vec<(&'static str, Vec<u8>)>,
    violation: &mut Option<StageError>,
) {
    for (key, value) in extras {
        walk_value(safe_field_segment(&key), false, &value, secrets, violation);
    }
}

/// Entry fields that the pi 1.9 Ultra record shows are non-secret metadata
/// when carrying their recorded JSON type: `type` (string `"oauth"`) and
/// `expires` (numeric millisecond epoch).
fn is_recorded_entry_metadata(key: &str, value: &RawJson) -> bool {
    matches!(
        (key, value),
        ("type", RawJson::String(_)) | ("expires", RawJson::Scalar(Value::Number(_)))
    )
}

fn is_recorded_dpop_metadata(key: &str, value: &RawJson) -> bool {
    matches!((key, value), ("kty" | "crv", RawJson::String(_)))
}

fn walk_entry(
    entries: &[(String, RawJson)],
    allow_metadata: bool,
    out: &mut Vec<(&'static str, Vec<u8>)>,
    violation: &mut Option<StageError>,
) {
    let repeated = repeated_keys(entries);
    if !repeated.is_empty() {
        violation.get_or_insert(StageError::DuplicateMember);
    }
    for (key, value) in entries {
        let is_repeated = repeated.contains(key.as_str());
        if allow_metadata && !is_repeated && is_recorded_entry_metadata(key, value) {
            continue;
        }
        walk_value(
            safe_field_segment(key),
            allow_metadata && !is_repeated && key == "dpopKey",
            value,
            out,
            violation,
        );
    }
}

fn walk_value(
    field: &str,
    allow_dpop_metadata: bool,
    value: &RawJson,
    out: &mut Vec<(&'static str, Vec<u8>)>,
    violation: &mut Option<StageError>,
) {
    match value {
        RawJson::String(text) => {
            if text.len() < MIN_STAGED_SECRET_BYTES {
                violation.get_or_insert(StageError::ShortSecret {
                    field: field.to_owned(),
                });
            }
            out.push((MASK_NAME, text.as_bytes().to_vec()));
        }
        RawJson::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                walk_value(&format!("{field}[{index}]"), false, item, out, violation);
            }
        }
        RawJson::Object(entries) => {
            let repeated = repeated_keys(entries);
            if !repeated.is_empty() {
                violation.get_or_insert(StageError::DuplicateMember);
            }
            for (key, inner) in entries {
                let is_repeated = repeated.contains(key.as_str());
                if allow_dpop_metadata && !is_repeated && is_recorded_dpop_metadata(key, inner) {
                    continue;
                }
                let child = format!("{field}.{}", safe_field_segment(key));
                walk_value(&child, false, inner, out, violation);
            }
        }
        RawJson::Scalar(_) => {
            violation.get_or_insert(StageError::NonStringSecret {
                field: field.to_owned(),
            });
        }
    }
}
