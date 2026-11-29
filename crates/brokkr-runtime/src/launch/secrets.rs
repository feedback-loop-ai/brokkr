//! Resolving the one secrets store at launch and holding continuations to the
//! store the run started with (decision 0012 addendum, #1461 ruling B).

use std::path::{Path, PathBuf};

use super::{LaunchError, LaunchRequest};
use crate::places::{
    kept_store_place, resolve_secrets_store, run_local, SecretsStore, SecretsStoreSource, SECRETS,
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

/// Resolve the launch store ONCE to its canonical kept place (#1461 H1).
pub(super) fn resolve_kept_launch_store(
    request: &LaunchRequest,
    state: Option<&Path>,
    host: Option<PathBuf>,
) -> Result<(SecretsStore, PathBuf), LaunchError> {
    let chosen = resolve_launch_store(request, state, host);
    let kept = kept_store_place(&chosen)?;
    Ok((chosen, kept))
}

/// Attach `kept` (resolved once at launch) to `engine` (#1461 H1), never the
/// original spelling. For a default store, ensures the run-local folder exists
/// so the kept place is immediately verifiable on disk.
pub(super) fn attach_kept_store(engine: &mut Engine, source: SecretsStoreSource, kept: PathBuf) {
    engine.pin_kept_store(kept, source == SecretsStoreSource::Default);
}

/// Hold a resumed or continued run to the store it started with (#1461).
/// Runs started before #1461 record no `secrets_store` on `run/started` and
/// pass through; runs that recorded one refuse if the resolver would now pick
/// a different place, naming both places.
pub(super) fn check_started_store(
    engine: &Engine,
    run_id: &str,
    now: &Path,
) -> Result<(), LaunchError> {
    let Some(started) = engine.started_secrets_store() else {
        return Ok(());
    };
    let started = PathBuf::from(started);
    if now != started {
        return Err(LaunchError::SecretsStoreChanged {
            run_id: run_id.to_string(),
            started,
            now: now.to_path_buf(),
        });
    }
    Ok(())
}
