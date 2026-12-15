//! Stage pi's Ultra login in the private launch directory (decision 0166).

use std::fs::File;
use std::io::{self, Write};
use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::adapters::mcp::UltraStageDir;
use crate::drivers::secret_mask::sha256;

use super::{AGENT_DIR_ENV, PI_ULTRA_ROUTE};

const FILE: &str = "auth.json";
const MASK_NAME: &str = "GOOGLE_AI_ULTRA_CREDENTIAL";
const MIN_STAGED_SECRET_BYTES: usize = 8;
pub(super) const SIGN_IN: &str = "pi auth login google-ai-ultra";

/// Keep the provider's entry opaque. Pi owns its credential format and
/// refreshes the private copy. Other entries are skipped during decoding.
#[derive(Deserialize)]
struct UltraAuth {
    #[serde(rename = "google-ai-ultra")]
    entry: Map<String, Value>,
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
    #[error("could not write pi's private {PI_ULTRA_ROUTE} credential file: {}", .0.kind())]
    Write(#[source] io::Error),
}

#[derive(Clone, Copy)]
enum WalkMode {
    Stage,
    Refresh,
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
    let auth: UltraAuth = serde_json::from_reader(source).map_err(|_| StageError::SignIn)?;
    let secrets = walk_entry(&auth.entry, WalkMode::Stage)?;
    let body = format!(r#"{{"{PI_ULTRA_ROUTE}":{}}}"#, Value::Object(auth.entry));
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
/// Uses the same recursive walk and recorded-type rules as [`stage`]: secret
/// strings of any length under objects and arrays are collected, recorded
/// metadata fields are skipped only when matching their recorded JSON types,
/// and non-string scalars refuse.
pub(super) fn read_refreshed_secrets(raw: &[u8]) -> Option<Vec<(&'static str, Vec<u8>)>> {
    let auth: UltraAuth = serde_json::from_slice(raw).ok()?;
    walk_entry(&auth.entry, WalkMode::Refresh).ok()
}

/// Entry fields that the pi 1.9 Ultra record shows are non-secret metadata
/// when carrying their recorded JSON type: `type` (string `"oauth"`) and
/// `expires` (numeric millisecond epoch).
fn is_recorded_entry_metadata(key: &str, value: &Value) -> bool {
    matches!(
        (key, value),
        ("type", Value::String(_)) | ("expires", Value::Number(_))
    )
}

fn is_recorded_dpop_metadata(parent: &str, key: &str, value: &Value) -> bool {
    parent == "dpopKey" && matches!((key, value), ("kty" | "crv", Value::String(_)))
}

fn walk_entry(
    entry: &Map<String, Value>,
    mode: WalkMode,
) -> Result<Vec<(&'static str, Vec<u8>)>, StageError> {
    let mut secrets = Vec::new();
    for (key, value) in entry {
        if !is_recorded_entry_metadata(key, value) {
            walk_value(key, value, mode, &mut secrets)?;
        }
    }
    Ok(secrets)
}

fn walk_value(
    field: &str,
    value: &Value,
    mode: WalkMode,
    out: &mut Vec<(&'static str, Vec<u8>)>,
) -> Result<(), StageError> {
    match value {
        Value::String(text) => {
            if matches!(mode, WalkMode::Stage) && text.len() < MIN_STAGED_SECRET_BYTES {
                return Err(StageError::ShortSecret {
                    field: field.to_owned(),
                });
            }
            out.push((MASK_NAME, text.as_bytes().to_vec()));
            Ok(())
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                walk_value(&format!("{field}[{index}]"), item, mode, out)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for (key, inner) in map {
                if !is_recorded_dpop_metadata(field, key, inner) {
                    walk_value(&format!("{field}.{key}"), inner, mode, out)?;
                }
            }
            Ok(())
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => Err(StageError::NonStringSecret {
            field: field.to_owned(),
        }),
    }
}
