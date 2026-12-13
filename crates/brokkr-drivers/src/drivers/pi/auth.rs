//! Stage pi's Ultra login in the private launch directory (decision 0162).

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::secret::{self, BoundSecret, Secret};

use super::{AGENT_DIR_ENV, PI_ULTRA_ROUTE};

const FILE: &str = "auth.json";
const MASK_NAME: &str = "GOOGLE_AI_ULTRA_CREDENTIAL";
pub(super) const SIGN_IN: &str = "pi auth login google-ai-ultra";

/// Keep the provider's entry opaque. Pi owns its credential format and
/// refreshes the private copy. Other entries are skipped during decoding.
#[derive(Deserialize)]
struct UltraAuth {
    #[serde(rename = "google-ai-ultra")]
    entry: Map<String, Value>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum StageError {
    #[error("not_logged_in: pi could not read a {PI_ULTRA_ROUTE} credential; run `{SIGN_IN}`")]
    SignIn,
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

pub(super) fn stage(dir: &Path) -> Result<Vec<BoundSecret>, StageError> {
    let source = File::open(operator_file()?).map_err(|_| StageError::SignIn)?;
    let auth: UltraAuth = serde_json::from_reader(source).map_err(|_| StageError::SignIn)?;
    let secrets = collect_secrets(&auth.entry);
    let mut target = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(dir.join(FILE))
        .map_err(StageError::Write)?;
    write!(
        target,
        r#"{{"{PI_ULTRA_ROUTE}":{}}}"#,
        Value::Object(auth.entry)
    )
    .map_err(StageError::Write)?;
    Ok(secrets)
}

fn collect_secrets(entry: &Map<String, Value>) -> Vec<BoundSecret> {
    let mut secrets = Vec::new();
    for (key, value) in entry {
        if key == "type" {
            continue;
        }
        collect_value(value, &mut secrets);
    }
    secrets
}

fn collect_value(value: &Value, out: &mut Vec<BoundSecret>) {
    match value {
        Value::String(text) if text.len() >= secret::MIN_VALUE_BYTES => {
            out.push(BoundSecret::mask_only(
                MASK_NAME.to_owned(),
                Secret::new(text.as_bytes().to_vec()),
            ));
        }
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
