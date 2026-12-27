//! The shape tree both sides of `grok_schema_equals_the_record` reduce to: one
//! observed from recorded JSON, one read off the product's schema table.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::drivers::grok::wire::{FieldSchema, Schema};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Shape {
    Null,
    Str,
    Bool,
    Uint,
    Array(Box<Shape>),
    Map(Box<Shape>),
    Object(BTreeMap<String, (bool, Shape)>),
    OneOf(BTreeSet<Shape>),
    JsonStr(Box<Shape>),
    Tagged {
        tag: String,
        variants: BTreeMap<String, Shape>,
    },
}

#[derive(Default)]
pub(super) struct Obs {
    types: BTreeSet<&'static str>,
    obj_count: usize,
    fields: BTreeMap<String, (usize, Obs)>,
    item: Option<Box<Obs>>,
    blocks: BTreeMap<String, Obs>,
    pub(super) json_str: Option<Box<Obs>>,
}

impl Obs {
    pub(super) fn feed(&mut self, value: &Value) {
        match value {
            Value::Null => {
                self.types.insert("null");
            }
            Value::Bool(_) => {
                self.types.insert("bool");
            }
            Value::Number(num) => {
                if num.is_u64() {
                    self.types.insert("uint");
                } else if num.is_i64() {
                    self.types.insert("int");
                } else {
                    self.types.insert("num");
                }
            }
            Value::String(_) => {
                self.types.insert("str");
            }
            Value::Array(items) => {
                self.types.insert("array");
                let inner = self.item.get_or_insert_with(|| Box::new(Obs::default()));
                for elem in items {
                    inner.feed(elem);
                }
            }
            Value::Object(map) => {
                self.types.insert("object");
                self.obj_count += 1;
                for (key, val) in map {
                    let entry = self
                        .fields
                        .entry(key.clone())
                        .or_insert_with(|| (0, Obs::default()));
                    entry.0 += 1;
                    match val {
                        Value::Array(blocks) if key == "error" => entry.1.feed_error(blocks),
                        _ => entry.1.feed(val),
                    }
                }
            }
        }
    }

    /// The content blocks of a tool's `error`.
    fn feed_error(&mut self, blocks: &[Value]) {
        self.types.insert("array");
        let inner = self.item.get_or_insert_with(|| Box::new(Obs::default()));
        for block in blocks {
            inner.feed_block(block);
        }
    }

    /// A content block is told apart by its `type`, as is a block inside one.
    fn feed_block(&mut self, value: &Value) {
        let (Some(block), Some(kind)) = (value.as_object(), value["type"].as_str()) else {
            return self.feed(value);
        };
        self.types.insert("block");
        let seen = self.blocks.entry(kind.to_owned()).or_default();
        seen.types.insert("object");
        seen.obj_count += 1;
        for (key, val) in block {
            let entry = seen.fields.entry(key.clone()).or_default();
            entry.0 += 1;
            entry.1.feed_block(val);
        }
    }

    pub(super) fn feed_json_str(&mut self, raw: &str) {
        self.types.insert("json_str");
        let parsed: Value = serde_json::from_str(raw).expect("recorded JSON string arguments");
        self.json_str
            .get_or_insert_with(|| Box::new(Obs::default()))
            .feed(&parsed);
    }

    /// One observed type is that type's shape; several are the exact union.
    pub(super) fn to_shape(&self) -> Shape {
        let mut shapes: BTreeSet<Shape> = self.types.iter().map(|t| self.type_shape(t)).collect();
        match shapes.len() {
            1 => shapes.pop_first().unwrap(),
            _ => Shape::OneOf(shapes),
        }
    }

    fn type_shape(&self, observed: &str) -> Shape {
        match observed {
            "null" => Shape::Null,
            "str" => Shape::Str,
            "bool" => Shape::Bool,
            "uint" => Shape::Uint,
            "array" => Shape::Array(Box::new(self.item.as_ref().unwrap().to_shape())),
            "json_str" => Shape::JsonStr(Box::new(self.json_str.as_ref().unwrap().to_shape())),
            "object" => self.object_shape(),
            "block" => Shape::Tagged {
                tag: "type".to_owned(),
                variants: self
                    .blocks
                    .iter()
                    .map(|(kind, seen)| (kind.clone(), seen.to_shape()))
                    .collect(),
            },
            other => panic!("unexpected observed type {other}"),
        }
    }

    fn object_shape(&self) -> Shape {
        let mut out = BTreeMap::new();
        for (key, (count, child)) in &self.fields {
            out.insert(key.clone(), (*count == self.obj_count, child.to_shape()));
        }
        Shape::Object(out)
    }
}

pub(super) fn fields_to_shape(fields: &[FieldSchema]) -> Shape {
    let mut out = BTreeMap::new();
    for field in fields {
        let prev = out.insert(
            field.name.to_owned(),
            (field.required, schema_to_shape(*field.schema)),
        );
        assert!(prev.is_none(), "duplicate field {}", field.name);
    }
    Shape::Object(out)
}

pub(super) fn schema_to_shape(schema: Schema) -> Shape {
    match schema {
        // What an observation of nothing is: the entry of an empty array.
        Schema::Uncaptured => Obs::default().to_shape(),
        Schema::Null => Shape::Null,
        Schema::Str => Shape::Str,
        Schema::Bool => Shape::Bool,
        Schema::Uint => Shape::Uint,
        Schema::Array(item) => Shape::Array(Box::new(schema_to_shape(*item))),
        Schema::Map(value) => Shape::Map(Box::new(schema_to_shape(*value))),
        Schema::Object(fields) => fields_to_shape(fields),
        Schema::OneOf(options) => {
            Shape::OneOf(options.iter().map(|s| schema_to_shape(**s)).collect())
        }
        Schema::Tagged { tag, variants } => Shape::Tagged {
            tag: tag.to_owned(),
            variants: variants
                .iter()
                .map(|(k, v)| ((*k).to_owned(), schema_to_shape(**v)))
                .collect(),
        },
    }
}
