//! Stage pi's Ultra login in the private launch directory (decision 0162).

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::{Map, Value};

use super::{AGENT_DIR_ENV, PI_ULTRA_ROUTE};

const FILE: &str = "auth.json";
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

pub(super) fn stage(dir: &Path) -> Result<(), StageError> {
    let source = File::open(operator_file()?).map_err(|_| StageError::SignIn)?;
    let auth: UltraAuth = serde_json::from_reader(source).map_err(|_| StageError::SignIn)?;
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
    .map_err(StageError::Write)
}
