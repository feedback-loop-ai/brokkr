//! Stage pi's Ultra login in the private launch directory (decision 0162).

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value};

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
        "pi's {PI_ULTRA_ROUTE} credential field '{field}' is shorter than \
         {MIN_STAGED_SECRET_BYTES} bytes and cannot be safely staged"
    )]
    ShortSecret { field: String },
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

pub(super) fn stage(dir: &Path) -> Result<StagedAuth, StageError> {
    let source = File::open(operator_file()?).map_err(|_| StageError::SignIn)?;
    let auth: UltraAuth = serde_json::from_reader(source).map_err(|_| StageError::SignIn)?;
    check_secret_lengths(&auth.entry)?;
    let secrets = collect_secrets(&auth.entry);
    let body = format!(r#"{{"{PI_ULTRA_ROUTE}":{}}}"#, Value::Object(auth.entry));
    let path = dir.join(FILE);
    let mut target = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
        .map_err(StageError::Write)?;
    target
        .write_all(body.as_bytes())
        .map_err(StageError::Write)?;
    Ok(StagedAuth {
        path,
        digest: sha256(body.as_bytes()),
        secrets,
    })
}

/// Re-read secret strings from a staged `auth.json` after an in-turn refresh.
/// Secret strings of any length are collected; non-secret fields are skipped.
pub(super) fn read_refreshed_secrets(raw: &[u8]) -> Option<Vec<(&'static str, Vec<u8>)>> {
    let auth: UltraAuth = serde_json::from_slice(raw).ok()?;
    Some(collect_secrets(&auth.entry))
}

fn is_non_secret_entry_field(key: &str) -> bool {
    matches!(key, "type" | "expires")
}

fn check_secret_lengths(entry: &Map<String, Value>) -> Result<(), StageError> {
    for (key, value) in entry {
        if !is_non_secret_entry_field(key) {
            check_value_length(key, value)?;
        }
    }
    Ok(())
}

fn check_value_length(field: &str, value: &Value) -> Result<(), StageError> {
    match value {
        Value::String(text) if text.len() < MIN_STAGED_SECRET_BYTES => {
            Err(StageError::ShortSecret {
                field: field.to_owned(),
            })
        }
        Value::Object(map) => {
            for (key, inner) in map {
                if !matches!(key.as_str(), "kty" | "crv") {
                    check_value_length(&format!("{field}.{key}"), inner)?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn collect_secrets(entry: &Map<String, Value>) -> Vec<(&'static str, Vec<u8>)> {
    let mut secrets = Vec::new();
    for (key, value) in entry {
        if !is_non_secret_entry_field(key) {
            collect_value(value, &mut secrets);
        }
    }
    secrets
}

fn collect_value(value: &Value, out: &mut Vec<(&'static str, Vec<u8>)>) {
    match value {
        Value::String(text) => out.push((MASK_NAME, text.as_bytes().to_vec())),
        Value::Object(map) => {
            for (key, inner) in map {
                if !matches!(key.as_str(), "kty" | "crv") {
                    collect_value(inner, out);
                }
            }
        }
        _ => {}
    }
}
