//! Resolving the one secrets store at launch and holding continuations to the
//! store the run started with (decision 0012 addendum, #1461 ruling B).

use std::path::{Path, PathBuf};

use thiserror::Error;

use super::{LaunchError, LaunchRequest};
use crate::engine::boxed::StartedSecretsStore;
use crate::places::{
    kept_store_place, resolve_secrets_store, run_local, SecretsStore, SecretsStoreSource, SECRETS,
};
use crate::Engine;

/// Why a continued or resumed run's secrets-store pin refused (#1461).
#[derive(Debug, Error)]
pub enum SecretsPinError {
    /// A run started before #1461 (no `secrets_store` pin on `run/started`)
    /// would now resolve to the host store (#1461 H2).
    #[error(
        "run '{run_id}' started before #1461 with no secrets_store pin on run/started and would \
         now resolve to the host store '{}'; continue it with `brokkr resume --run {run_id} \
         --secrets-file {}` to keep the workspace store it started with (or pass --secrets-file \
         {} to bind the host store explicitly)",
        host.display(),
        shell_quote(workspace),
        shell_quote(host)
    )]
    LegacyRunWouldBindHost {
        run_id: String,
        host: PathBuf,
        workspace: PathBuf,
    },
    /// `run/started` carries a `secrets_store` field whose JSON value is not a
    /// string (#1461 M2).
    #[error(
        "run '{run_id}' has malformed run/started record: field '{field}' must be a string, \
         found {found}"
    )]
    InvalidRecord {
        run_id: String,
        field: &'static str,
        found: &'static str,
    },
}

/// The launch store resolved once to its canonical kept place, alongside the
/// workspace store path for diagnostics.
pub(super) struct ResolvedLaunchStore {
    pub(super) chosen: SecretsStore,
    pub(super) kept: PathBuf,
    pub(super) pin: String,
    pub(super) workspace: PathBuf,
    pub(super) in_run_local: bool,
}

/// Resolve the one secrets store `request` uses under `state` and `host`:
/// `--secrets-file`, else the workspace store if that file exists, else the
/// host store if that file exists, else today's workspace spelling.
pub(super) fn resolve_launch_store(
    request: &LaunchRequest,
    state: Option<&Path>,
    host: Result<PathBuf, crate::admission::HostError>,
) -> Result<(SecretsStore, PathBuf), LaunchError> {
    let operated = request
        .repo
        .clone()
        .unwrap_or_else(|| std::env::current_dir().expect("cwd"));
    let workdir = std::path::absolute(&operated).unwrap_or(operated);
    let workspace = run_local(state, &workdir).join(SECRETS);
    let chosen = resolve_secrets_store(request.secrets.clone(), workspace.clone(), host)?;
    Ok((chosen, workspace))
}

/// Resolve the launch store ONCE to its canonical kept place (#1461 H1).
pub(super) fn resolve_kept_launch_store(
    request: &LaunchRequest,
    state: Option<&Path>,
    host: Result<PathBuf, crate::admission::HostError>,
) -> Result<ResolvedLaunchStore, LaunchError> {
    let (chosen, workspace) = resolve_launch_store(request, state, host)?;
    let run_local_dir = workspace.parent().unwrap_or(Path::new(""));
    let kept = kept_store_place(&chosen, run_local_dir)?;
    let abs_chosen = std::path::absolute(&chosen.path).unwrap_or_else(|_| chosen.path.clone());
    let in_run_local =
        chosen.source == SecretsStoreSource::Default || abs_chosen.parent() == Some(run_local_dir);
    let pin = kept
        .to_str()
        .ok_or_else(|| crate::places::SecretsStoreError::NonUtf8 { path: kept.clone() })?
        .to_string();
    Ok(ResolvedLaunchStore {
        chosen,
        kept,
        pin,
        workspace,
        in_run_local,
    })
}

/// Attach `kept` (resolved once at launch) and the configured spelling to
/// `engine` (#1461 H1, S1): seats, drivers and boxes bind only `kept`, while
/// the spelling is retained solely for ruling 17's `led` checks.
pub(super) fn attach_kept_store(engine: &mut Engine, resolved: ResolvedLaunchStore) {
    engine.pin_kept_store(resolved.chosen.path, resolved.kept, resolved.in_run_local);
}

/// Hold a resumed or continued run to the store it started with (#1461).
///
/// Runs started before #1461 record no `secrets_store` on `run/started`: they
/// refuse fail-closed when the resolver now answers `Host` (#1461 H2), and
/// continue unchanged when it answers `Flag`, `Workspace` or `Default`. Runs
/// that recorded a pin refuse if the resolver would now pick a different place.
pub(super) fn check_started_store(
    engine: &Engine,
    run_id: &str,
    resolved: &ResolvedLaunchStore,
) -> Result<(), LaunchError> {
    let started = match engine.started_secrets_store() {
        StartedSecretsStore::Pinned(pin) => pin,
        StartedSecretsStore::Absent => {
            if resolved.chosen.source == SecretsStoreSource::Host {
                return Err(SecretsPinError::LegacyRunWouldBindHost {
                    run_id: run_id.to_string(),
                    host: resolved.kept.clone(),
                    workspace: resolved.workspace.clone(),
                }
                .into());
            }
            return Ok(());
        }
        StartedSecretsStore::Malformed { field, found } => {
            return Err(SecretsPinError::InvalidRecord {
                run_id: run_id.to_string(),
                field,
                found,
            }
            .into());
        }
    };
    if resolved.pin != started {
        return Err(LaunchError::SecretsStoreChanged {
            run_id: run_id.to_string(),
            started: PathBuf::from(started),
            now: resolved.kept.clone(),
        });
    }
    Ok(())
}

/// Quote `path` as one POSIX shell word using single quotes, with any embedded
/// single quote written as `'\''` (#1461 L2).
pub(super) fn shell_quote(path: &Path) -> String {
    let text = path.display().to_string();
    format!("'{}'", text.replace('\'', "'\\''"))
}
