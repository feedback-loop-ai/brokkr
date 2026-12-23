//! Lossless JSON tree and secret-leaf walker shared by Ultra credential stagers
//! (decision 0166, #1705).
//!
//! Preserves repeated object members in wire order so validation never drops an
//! observed string behind a lossy map decode.

use std::collections::HashSet;
use std::fmt;

use serde::de::{Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde_json::Value;

pub(crate) const MIN_STAGED_SECRET_BYTES: usize = 8;

pub(crate) enum RawJson {
    Scalar(Value),
    String(String),
    Array(Vec<RawJson>),
    Object(Vec<(String, RawJson)>),
}

impl RawJson {
    pub(crate) fn into_value(self) -> Value {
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

pub(crate) struct RawJsonVisitor;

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

pub(crate) enum WalkViolation {
    ShortSecret { field: String },
    NonStringSecret { field: String },
    DuplicateMember,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SecretWalkError {
    #[error(
        "{owner}'s {route} credential field '{field}' is shorter than {MIN_STAGED_SECRET_BYTES} bytes and cannot be safely staged"
    )]
    ShortSecret {
        owner: &'static str,
        route: &'static str,
        field: String,
    },
    #[error(
        "{owner}'s {route} credential field '{field}' is not a string and cannot be safely staged"
    )]
    NonStringSecret {
        owner: &'static str,
        route: &'static str,
        field: String,
    },
    #[error(
        "{owner}'s {route} credential contains a duplicate JSON member and cannot be safely staged"
    )]
    DuplicateMember {
        owner: &'static str,
        route: &'static str,
    },
}

impl WalkViolation {
    pub(crate) fn into_error(self, owner: &'static str, route: &'static str) -> SecretWalkError {
        match self {
            Self::ShortSecret { field } => SecretWalkError::ShortSecret {
                owner,
                route,
                field,
            },
            Self::NonStringSecret { field } => SecretWalkError::NonStringSecret {
                owner,
                route,
                field,
            },
            Self::DuplicateMember => SecretWalkError::DuplicateMember { owner, route },
        }
    }
}

pub(crate) struct WalkRules {
    pub(crate) mask_name: &'static str,
    pub(crate) known_fields: &'static [&'static str],
    pub(crate) dpop_metadata: fn(&str, &RawJson) -> bool,
    pub(crate) entry_metadata: fn(&str, &RawJson) -> bool,
    pub(crate) metadata_container: Option<&'static str>,
}

pub(crate) fn repeated_keys(entries: &[(String, RawJson)]) -> HashSet<&str> {
    let mut seen = HashSet::with_capacity(entries.len());
    let mut repeated = HashSet::new();
    for (key, _) in entries {
        if !seen.insert(key.as_str()) {
            repeated.insert(key.as_str());
        }
    }
    repeated
}

pub(crate) fn safe_field_segment<'a>(key: &'a str, known: &[&str]) -> &'a str {
    if known.contains(&key) {
        key
    } else {
        "<redacted>"
    }
}

pub(crate) fn recorded_entry_metadata(key: &str, value: &RawJson, string_fields: &[&str]) -> bool {
    match (key, value) {
        (key, RawJson::String(_)) if string_fields.contains(&key) => true,
        ("expires", RawJson::Scalar(Value::Number(_))) => true,
        _ => false,
    }
}

pub(crate) fn walk_value<E>(
    rules: &WalkRules,
    field: &str,
    allow_dpop_metadata: bool,
    value: &RawJson,
    out: &mut Vec<(&'static str, Vec<u8>)>,
    violation: &mut Option<E>,
    map: impl Fn(WalkViolation) -> E,
) {
    let mut found = None;
    walk_secret_value(rules, field, allow_dpop_metadata, value, out, &mut found);
    if let Some(found) = found {
        violation.get_or_insert_with(|| map(found));
    }
}

#[derive(Clone, Copy)]
pub(crate) struct WalkLevel {
    pub(crate) skip_entry_metadata: bool,
    pub(crate) allow_dpop_at_level: bool,
}

pub(crate) fn walk_members<E>(
    rules: &WalkRules,
    prefix: &str,
    entries: &[(String, RawJson)],
    level: WalkLevel,
    out: &mut Vec<(&'static str, Vec<u8>)>,
    violation: &mut Option<E>,
    map: &impl Fn(WalkViolation) -> E,
) {
    let repeated = repeated_keys(entries);
    if !repeated.is_empty() {
        violation.get_or_insert_with(|| map(WalkViolation::DuplicateMember));
    }
    for (key, value) in entries {
        let is_repeated = repeated.contains(key.as_str());
        if level.skip_entry_metadata && !is_repeated && (rules.entry_metadata)(key, value) {
            continue;
        }
        let segment = safe_field_segment(key, rules.known_fields);
        let field = if prefix.is_empty() {
            segment.to_owned()
        } else {
            format!("{prefix}.{segment}")
        };
        if prefix.is_empty() && !is_repeated && rules.metadata_container == Some(key.as_str()) {
            if let RawJson::Object(nested) = value {
                walk_members(
                    rules,
                    &field,
                    nested,
                    WalkLevel {
                        skip_entry_metadata: false,
                        allow_dpop_at_level: true,
                    },
                    out,
                    violation,
                    map,
                );
                continue;
            }
        }
        walk_value(
            rules,
            &field,
            level.allow_dpop_at_level && !is_repeated && key == "dpopKey",
            value,
            out,
            violation,
            map,
        );
    }
}

pub(crate) fn walk_secret_value(
    rules: &WalkRules,
    field: &str,
    allow_dpop_metadata: bool,
    value: &RawJson,
    out: &mut Vec<(&'static str, Vec<u8>)>,
    violation: &mut Option<WalkViolation>,
) {
    match value {
        RawJson::String(text) => {
            if text.len() < MIN_STAGED_SECRET_BYTES {
                violation.get_or_insert(WalkViolation::ShortSecret {
                    field: field.to_owned(),
                });
            }
            out.push((rules.mask_name, text.as_bytes().to_vec()));
        }
        RawJson::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                walk_secret_value(
                    rules,
                    &format!("{field}[{index}]"),
                    false,
                    item,
                    out,
                    violation,
                );
            }
        }
        RawJson::Object(entries) => {
            let repeated = repeated_keys(entries);
            if !repeated.is_empty() {
                violation.get_or_insert(WalkViolation::DuplicateMember);
            }
            for (key, inner) in entries {
                let is_repeated = repeated.contains(key.as_str());
                if allow_dpop_metadata && !is_repeated && (rules.dpop_metadata)(key, inner) {
                    continue;
                }
                let child = format!("{field}.{}", safe_field_segment(key, rules.known_fields));
                walk_secret_value(rules, &child, false, inner, out, violation);
            }
        }
        RawJson::Scalar(_) => {
            violation.get_or_insert(WalkViolation::NonStringSecret {
                field: field.to_owned(),
            });
        }
    }
}
