//! Resolving the one secrets store at launch and holding continuations to the
//! store the run started with (decision 0012 addendum, #1461 ruling B).

use std::path::{Path, PathBuf};

use super::{LaunchError, LaunchRequest};
use crate::places::{
    normalized_store_place, resolve_secrets_store, run_local, SecretsStore, SECRETS,
};
use crate::Engine;

/// Resolve the one secrets store `request` uses under `state` and `host`:
/// `--secrets-file`, else the workspace store if that file exists, else the
/// host store if that file exists, else today's workspace spelling.
pub(super) fn resolve_launch_store(
    request: &LaunchRequest,
    state: Option<&Path>,
    host: Option<PathBuf>,
) -> SecretsStore {
    let operated = request
        .repo
        .clone()
        .unwrap_or_else(|| std::env::current_dir().expect("cwd"));
    let workdir = std::path::absolute(&operated).unwrap_or(operated);
    let workspace = run_local(state, &workdir).join(SECRETS);
    resolve_secrets_store(request.secrets.clone(), workspace, host)
}

/// Hold a resumed or continued run to the store it started with (#1461).
/// Runs started before #1461 record no `secrets_store` on `run/started` and
/// pass through; runs that recorded one refuse if the resolver would now pick
/// a different place, naming both places.
pub(super) fn check_started_store(
    engine: &Engine,
    run_id: &str,
    chosen: &Path,
) -> Result<(), LaunchError> {
    let Some(started) = engine.started_secrets_store() else {
        return Ok(());
    };
    let started = PathBuf::from(started);
    let now = normalized_store_place(chosen);
    if now != started {
        return Err(LaunchError::SecretsStoreChanged {
            run_id: run_id.to_string(),
            started,
            now,
        });
    }
    Ok(())
}
