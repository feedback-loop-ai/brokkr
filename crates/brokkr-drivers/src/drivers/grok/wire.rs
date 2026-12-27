//! Grok's object-only schema-checked wire boundary. Every decoded envelope is
//! validated across its whole recorded tree before it can affect the turn.

use std::{collections::BTreeMap, fmt};

use serde::de::{self, MapAccess, Visitor};
use serde::Deserialize;
use serde_json::value::RawValue;

type Fields<'a> = BTreeMap<String, &'a RawValue>;

#[derive(Clone, Copy)]
pub(super) struct FieldSchema {
    pub(super) name: &'static str,
    pub(super) required: bool,
    pub(super) schema: &'static Schema,
}

macro_rules! req {
    ($name:expr, $schema:expr) => {
        crate::drivers::grok::wire::FieldSchema {
            name: $name,
            required: true,
            schema: $schema,
        }
    };
}

macro_rules! opt {
    ($name:expr, $schema:expr) => {
        crate::drivers::grok::wire::FieldSchema {
            name: $name,
            required: false,
            schema: $schema,
        }
    };
}

pub(super) use {opt, req};

pub(super) struct Object<'a>(Fields<'a>);

#[derive(Clone, Copy)]
pub(super) enum Schema {
    /// A value no capture shows. It is admitted unread, so nothing may act on
    /// it; the first capture that holds one must replace it with its shape
    /// (`grok_schema_equals_the_record`).
    Uncaptured,
    Null,
    Str,
    Bool,
    Uint,
    Array(&'static Schema),
    Map(&'static Schema),
    Object(&'static [FieldSchema]),
    OneOf(&'static [&'static Schema]),
    Tagged {
        tag: &'static str,
        variants: &'static [(&'static str, &'static Schema)],
    },
}

#[derive(Debug, thiserror::Error)]
pub(super) enum Error {
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("unexpected object key '{key}'")]
    Key { key: String, value: String },
    #[error("unexpected object field value")]
    Value,
    #[error("missing object key")]
    Missing,
}

impl Schema {
    pub(super) fn check(self, raw: &str) -> Result<(), Error> {
        match self {
            Self::Uncaptured => Ok(()),
            Self::Null => check_scalar::<()>(raw),
            Self::Str => check_scalar::<String>(raw),
            Self::Bool => check_scalar::<bool>(raw),
            Self::Uint => check_scalar::<u64>(raw),
            Self::Array(item) => check_array(raw, *item),
            Self::Map(value) => check_map(raw, *value),
            Self::Object(fields) => Object::read(raw)?.check(fields),
            Self::OneOf(options) => check_one_of(raw, options),
            Self::Tagged { tag, variants } => check_tagged(raw, tag, variants),
        }
    }
}

fn check_scalar<'a, T: Deserialize<'a>>(raw: &'a str) -> Result<(), Error> {
    serde_json::from_str::<T>(raw)?;
    Ok(())
}

fn check_array(raw: &str, item: Schema) -> Result<(), Error> {
    let items: Vec<&RawValue> = serde_json::from_str(raw)?;
    for elem in items {
        item.check(elem.get())?;
    }
    Ok(())
}

fn check_map(raw: &str, value: Schema) -> Result<(), Error> {
    let entries = Object::read(raw)?;
    for (_, raw_val) in entries.0 {
        value.check(raw_val.get())?;
    }
    Ok(())
}

fn check_one_of(raw: &str, options: &[&Schema]) -> Result<(), Error> {
    let mut errors = Vec::with_capacity(options.len());
    for schema in options {
        match schema.check(raw) {
            Ok(()) => return Ok(()),
            Err(error) => errors.push(error),
        }
    }
    Err(one_of_key_error(raw, options, errors).unwrap_or(Error::Value))
}

fn one_of_key_error(raw: &str, options: &[&Schema], errors: Vec<Error>) -> Option<Error> {
    let object = Object::read(raw).ok()?;
    if let Some((key, value)) = object.0.iter().find(|(key, _)| {
        options.iter().all(
            |schema| !matches!(schema, Schema::Object(fields) if lookup(fields, key).is_some()),
        )
    }) {
        return Some(unexpected_key(key, value));
    }
    let mut matched = options.iter().zip(errors).filter(|(schema, _)| {
        matches!(schema, Schema::Object(fields) if object.check_only_keys(fields).is_ok())
    });
    let (_, Error::Key { key, value }) = matched.next()? else {
        return None;
    };
    let same = matched.all(|(_, err)| matches!(err, Error::Key { key: k, .. } if k == key));
    same.then_some(Error::Key { key, value })
}

fn check_tagged(raw: &str, tag: &str, variants: &[(&str, &Schema)]) -> Result<(), Error> {
    let object = Object::read(raw)?;
    let key: String = object.field(tag)?;
    let schema = variants
        .iter()
        .find_map(|(name, schema)| (*name == key).then_some(**schema))
        .ok_or(Error::Value)?;
    schema.check(raw)
}

const UNDECODABLE_JSON_VALUE: &str = "<undecodable JSON value>";

pub(super) fn unexpected_key(key: &str, value: &RawValue) -> Error {
    Error::Key {
        key: key.to_owned(),
        value: canonical_json_value(value),
    }
}

pub(super) fn canonical_json_value(raw: &RawValue) -> String {
    let mut out = String::new();
    write_canonical_json(raw, &mut out);
    out
}

fn write_canonical_json(raw: &RawValue, out: &mut String) {
    let text = raw.get().trim();
    if let Ok(items) = serde_json::from_str::<Vec<&RawValue>>(text) {
        write_canonical_array(&items, out);
        return;
    }
    if let Ok(entries) = serde_json::from_str::<BTreeMap<String, &RawValue>>(text) {
        write_canonical_object(entries, out);
        return;
    }
    if is_json_number(text) {
        out.push_str(text);
        return;
    }
    if let Ok(decoded) = serde_json::from_str::<serde_json::Value>(text) {
        out.push_str(&decoded.to_string());
        return;
    }
    out.push_str(UNDECODABLE_JSON_VALUE);
}

fn write_canonical_array(items: &[&RawValue], out: &mut String) {
    out.push('[');
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        write_canonical_json(item, out);
    }
    out.push(']');
}

fn write_canonical_object(entries: BTreeMap<String, &RawValue>, out: &mut String) {
    out.push('{');
    for (idx, (key, value)) in entries.into_iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str(&serde_json::Value::String(key).to_string());
        out.push(':');
        write_canonical_json(value, out);
    }
    out.push('}');
}

pub(super) fn is_json_number(text: &str) -> bool {
    let bytes = text.as_bytes();
    let start = usize::from(bytes.first().copied() == Some(b'-'));
    let Some(mut index) = json_integer_end(bytes, start) else {
        return false;
    };
    if bytes.get(index).copied() == Some(b'.') {
        index += 1;
        let Some(end) = json_digits_end(bytes, index) else {
            return false;
        };
        index = end;
    }
    if matches!(bytes.get(index).copied(), Some(b'e') | Some(b'E')) {
        index += 1;
        if matches!(bytes.get(index).copied(), Some(b'+') | Some(b'-')) {
            index += 1;
        }
        let Some(end) = json_digits_end(bytes, index) else {
            return false;
        };
        index = end;
    }
    index == bytes.len()
}

fn json_integer_end(bytes: &[u8], index: usize) -> Option<usize> {
    match bytes.get(index).copied() {
        Some(b'0') => Some(index + 1),
        Some(b'1'..=b'9') => Some(json_digits_end(bytes, index + 1).unwrap_or(index + 1)),
        _ => None,
    }
}

fn json_digits_end(bytes: &[u8], mut index: usize) -> Option<usize> {
    let start = index;
    while bytes.get(index).is_some_and(|byte| byte.is_ascii_digit()) {
        index += 1;
    }
    (index > start).then_some(index)
}

fn lookup(fields: &[FieldSchema], key: &str) -> Option<FieldSchema> {
    fields.iter().find(|field| field.name == key).copied()
}

impl<'a> Object<'a> {
    pub(super) fn read(raw: &'a str) -> Result<Self, Error> {
        let mut reader = serde_json::Deserializer::from_str(raw);
        let object = serde::Deserializer::deserialize_map(&mut reader, ObjectVisitor)?;
        reader.end()?;
        Ok(object)
    }

    pub(super) fn check(&self, fields: &[FieldSchema]) -> Result<(), Error> {
        self.check_except(&[], fields)
    }

    pub(super) fn check_only_keys(&self, fields: &[FieldSchema]) -> Result<(), Error> {
        for (key, value) in &self.0 {
            if lookup(fields, key).is_none() {
                return Err(unexpected_key(key, value));
            }
        }
        Ok(())
    }

    /// Check every member except `skip`, which names members outside `fields`.
    pub(super) fn check_except(&self, skip: &[&str], fields: &[FieldSchema]) -> Result<(), Error> {
        for (key, value) in &self.0 {
            if skip.contains(&key.as_str()) {
                continue;
            }
            let Some(field) = lookup(fields, key) else {
                return Err(unexpected_key(key, value));
            };
            field.schema.check(value.get())?;
        }
        for field in fields {
            if field.required && !self.0.contains_key(field.name) {
                return Err(Error::Missing);
            }
        }
        Ok(())
    }

    /// Hold `fields`, all of them required, to their schemas and leave every
    /// other member unread. Only for an object no whole capture shows.
    pub(super) fn check_known(&self, skip: &[&str], fields: &[FieldSchema]) -> Result<(), Error> {
        for field in fields.iter().filter(|field| !skip.contains(&field.name)) {
            field
                .schema
                .check(self.get(field.name).ok_or(Error::Missing)?)?;
        }
        Ok(())
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    pub(super) fn get_raw(&self, key: &str) -> Option<&'a RawValue> {
        self.0.get(key).copied()
    }

    pub(super) fn get(&self, key: &str) -> Option<&'a str> {
        self.get_raw(key).map(RawValue::get)
    }

    pub(super) fn field<T: Deserialize<'a>>(&self, key: &str) -> Result<T, Error> {
        let raw = self.get(key).ok_or(Error::Missing)?;
        Ok(serde_json::from_str(raw)?)
    }

    pub(super) fn read_opt<T: Deserialize<'a>>(&self, key: &str) -> Option<T> {
        self.get(key).and_then(|raw| serde_json::from_str(raw).ok())
    }

    pub(super) fn read_object(&self, key: &str) -> Option<Self> {
        self.get(key).and_then(|raw| Self::read(raw).ok())
    }
}

struct ObjectVisitor;

impl<'de> Visitor<'de> for ObjectVisitor {
    type Value = Object<'de>;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON object with unique keys")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut fields = BTreeMap::new();
        while let Some((key, value)) = map.next_entry()? {
            if fields.insert(key, value).is_some() {
                return Err(de::Error::custom("duplicate object key"));
            }
        }
        Ok(Object(fields))
    }
}
