//! Unified dispatched run-local state resolution shared by `resume` and
//! `inspect --capability-call` (decision 0138 ruling 4; decision 0071 ruling 5).

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use brokkr_core::envelope::{EventEnvelope, EventType};
use brokkr_store::{Claim, EntryId, Generation, QueueRefusal, Store, StoreError};
use serde_json::Value;

use super::secrets::{started_secrets_store, StartedSecretsStore};
use super::{LaunchError, LaunchRequest, NewRun, QueuedLaunch};
use std::ffi::OsString;

use crate::places::{
    comparable_path, dispatched_run_local, dispatched_run_local_in, dispatched_run_local_xdg_in,
    DISPATCHED_RUNS,
};
use crate::realms::World;

/// The backend whose local state and admission a new launch uses.
pub(super) enum StartTarget<'a> {
    Sqlite,
    Port {
        local_path: Option<&'a Path>,
        claim: Option<(EntryId, &'a str, Generation)>,
    },
}

impl<'a> StartTarget<'a> {
    pub(super) fn sqlite_journal<'req>(&self, request: &'req LaunchRequest) -> Option<&'req Path> {
        match self {
            Self::Sqlite => Some(&request.journal),
            Self::Port { .. } => None,
        }
    }

    pub(super) fn port_claim(&self) -> Option<(EntryId, &'a str, Generation)> {
        match self {
            Self::Sqlite => None,
            Self::Port { claim, .. } => *claim,
        }
    }

    pub(super) fn queue_start_claim(
        &self,
        sqlite_claim: Option<(Claim, Generation)>,
    ) -> Option<crate::engine::start::QueueStartClaim<'a>> {
        match (self.port_claim(), sqlite_claim) {
            (Some((entry, worker, generation)), _) => {
                Some(crate::engine::start::QueueStartClaim::Port {
                    entry,
                    worker,
                    generation,
                })
            }
            (None, Some((c, g))) => Some(crate::engine::start::QueueStartClaim::Sqlite(c, g)),
            (None, None) => None,
        }
    }

    /// Dispatched runs keep local state outside the operated tree (decision
    /// 0138 ruling 4). Remote journals use the host state root.
    pub(super) fn state_for(
        &self,
        request: &LaunchRequest,
        run: &NewRun,
    ) -> Result<(Option<PathBuf>, Option<String>), LaunchError> {
        if run.claim.is_none() && self.port_claim().is_none() {
            return Ok((super::state_of(&request.workspace)?, None));
        }
        let run_id = crate::engine::start::run_id_for(&run.feature);
        let tree = request.operated();
        let local = match self {
            Self::Sqlite => Some(request.journal.as_path()),
            Self::Port { local_path, .. } => *local_path,
        };
        let dir = match local {
            Some(journal) => dispatched_run_local(journal, tree, &run_id)?,
            None => crate::places::remote_dispatched_path(tree, Some(&run_id))?,
        };
        Ok((Some(dir), Some(run_id)))
    }
}

/// Recorded journal source used to resolve where a dispatched run's external
/// per-run local state lives.
pub enum RunStateSource<'a> {
    Sqlite(&'a Store),
    Port(&'a [EventEnvelope]),
}

fn queue_entry_id(manifest: &Value) -> Option<EntryId> {
    manifest
        .get("queue_entry")?
        .get("entry")?
        .as_i64()
        .map(EntryId)
}

fn manifest_realm_info(manifest: &Value) -> Option<(PathBuf, PathBuf)> {
    let world = World::from_manifest(manifest).ok().flatten()?;
    let realm_name = manifest
        .get("realms")
        .and_then(|r| r.get("realm"))
        .and_then(Value::as_str)?;
    let realm = world.map.realms.iter().find(|r| r.name == realm_name)?;
    Some((world.path_of(realm), world.journal_of(realm)))
}

fn started_event(events: &[EventEnvelope]) -> Option<&EventEnvelope> {
    events
        .iter()
        .find(|ev| ev.event_type == EventType::RunStarted)
}

fn started_checkout(event: &EventEnvelope) -> Option<&Path> {
    event
        .payload
        .get("checkout")
        .and_then(Value::as_str)
        .map(Path::new)
}

fn queued_checkout(store: &Store, manifest: &Value) -> Result<Option<PathBuf>, LaunchError> {
    let Some(entry_id) = queue_entry_id(manifest) else {
        return Ok(None);
    };
    match store.queue_entry(entry_id) {
        Ok(entry) => Ok(QueuedLaunch::decode(&entry.payload)
            .ok()
            .map(|launch| launch.operated(&launch.workspace))),
        Err(StoreError::Queue(QueueRefusal::UnknownEntry(_))) => Ok(None),
        Err(err) => Err(err.into()),
    }
}

/// Shared checkout precedence across SQLite and port stores: a recorded
/// checkout fact (`queue_entry` payload or `run/started.checkout`) always
/// outranks the mapped realm's base repository path so a managed worktree
/// `/trees/T` never collapses back to `/repos/base`.
fn select_recorded_checkout<'a>(
    queued: Option<&'a Path>,
    started: Option<&'a EventEnvelope>,
    realm_base: Option<&'a Path>,
) -> Option<&'a Path> {
    queued
        .or_else(|| started.and_then(started_checkout))
        .or(realm_base)
}

fn pinned_under(events: &[EventEnvelope], run_dir: &Path) -> bool {
    matches!(
        started_secrets_store(events),
        StartedSecretsStore::Pinned(pin) if Path::new(pin).starts_with(run_dir)
    )
}

fn pinned_port_run_dir(
    events: &[EventEnvelope],
    run_id: &str,
    known_checkout: Option<&Path>,
) -> Result<Option<PathBuf>, LaunchError> {
    let StartedSecretsStore::Pinned(pin) = started_secrets_store(events) else {
        return Ok(None);
    };
    let Some(dir) = Path::new(pin).parent() else {
        return Ok(None);
    };
    let is_run_dir = dir.file_name() == Some(OsStr::new(run_id))
        && dir.parent().and_then(Path::file_name) == Some(OsStr::new(DISPATCHED_RUNS));
    if !is_run_dir {
        return Ok(None);
    }
    let real_dir = comparable_path(dir)?;
    if let Some(checkout) = known_checkout {
        let real_tree = comparable_path(checkout)?;
        if real_dir.starts_with(&real_tree) {
            return Ok(None);
        }
    }
    Ok(Some(dir.to_path_buf()))
}

fn port_dispatched_run_state(
    events: &[EventEnvelope],
    run_id: &str,
    explicit_repo: Option<&Path>,
    workspace: &Path,
) -> Result<Option<PathBuf>, LaunchError> {
    port_dispatched_run_state_in(
        events,
        run_id,
        explicit_repo,
        workspace,
        std::env::var_os("XDG_STATE_HOME"),
        std::env::var_os("HOME"),
    )
}

fn port_dispatched_run_state_in(
    events: &[EventEnvelope],
    run_id: &str,
    explicit_repo: Option<&Path>,
    workspace: &Path,
    xdg_state: Option<OsString>,
    home: Option<OsString>,
) -> Result<Option<PathBuf>, LaunchError> {
    let Some((started, manifest)) =
        started_event(events).and_then(|ev| ev.payload.get("manifest").map(|m| (ev, m)))
    else {
        return Ok(None);
    };
    if manifest.get("queue_entry").is_none() {
        return Ok(None);
    }
    let realm_info = manifest_realm_info(manifest);
    let known_checkout = select_recorded_checkout(
        None,
        Some(started),
        realm_info.as_ref().map(|(path, _)| path.as_path()),
    )
    .or(explicit_repo);
    let checkout = known_checkout.unwrap_or(workspace);
    if let Some((_, journal)) = &realm_info {
        let run_dir =
            dispatched_run_local_in(journal, checkout, run_id, xdg_state.clone(), home.clone())?;
        if run_dir.exists() || pinned_under(events, &run_dir) {
            return Ok(Some(run_dir));
        }
    }
    if let Some(pinned) = pinned_port_run_dir(events, run_id, known_checkout)? {
        return Ok(Some(pinned));
    }
    if let Some(xdg_dir) = dispatched_run_local_xdg_in(checkout, run_id, xdg_state, home)? {
        if xdg_dir.exists() {
            return Ok(Some(xdg_dir));
        }
    }
    Ok(None)
}

fn sqlite_dispatched_run_state(
    store: &Store,
    run_id: &str,
    explicit_repo: Option<&Path>,
    workspace: &Path,
) -> Result<Option<PathBuf>, LaunchError> {
    let manifest = store.manifest(run_id)?;
    if manifest.get("queue_entry").is_none() {
        return Ok(None);
    }
    let queued = queued_checkout(store, &manifest)?;
    let loaded_events = if queued.is_none() {
        Some(store.load(run_id)?)
    } else {
        None
    };
    let realm_base = manifest_realm_info(&manifest).map(|(path, _)| path);
    let started = loaded_events.as_deref().and_then(started_event);
    let checkout = select_recorded_checkout(queued.as_deref(), started, realm_base.as_deref())
        .or(explicit_repo)
        .unwrap_or(workspace);
    let run_dir = dispatched_run_local(store.path(), checkout, run_id)?;
    if run_dir.exists() {
        return Ok(Some(run_dir));
    }
    let events = match loaded_events {
        Some(events) => events,
        None => store.load(run_id)?,
    };
    Ok(pinned_under(&events, &run_dir).then_some(run_dir))
}

/// Resolve the external per-run local state directory for a dispatched run
/// (`results`, `artifacts`, `secrets`, and keyed `scratch` parent), preferring
/// the run's recorded checkout (`queue_entry` payload on SQLite, then
/// `run/started.checkout`) over the mapped realm base path, then explicit
/// `--repo` (`explicit_repo`), then `workspace`. For legacy unmapped port runs
/// lacking a recorded checkout when `--repo` was not passed, a pinned
/// `<journal_dir>/runs/<run>/secrets.env` is accepted without rejecting on an
/// ancestor `workspace` cwd. Returns `Ok(None)` for direct runs and
/// pre-upgrade dispatched runs using legacy workspace-local state.
pub fn dispatched_run_state(
    source: RunStateSource<'_>,
    run_id: &str,
    explicit_repo: Option<&Path>,
    workspace: &Path,
) -> Result<Option<PathBuf>, LaunchError> {
    match source {
        RunStateSource::Sqlite(store) => {
            sqlite_dispatched_run_state(store, run_id, explicit_repo, workspace)
        }
        RunStateSource::Port(events) => {
            port_dispatched_run_state(events, run_id, explicit_repo, workspace)
        }
    }
}

#[cfg(test)]
mod tests {
    use brokkr_core::envelope::{EventEnvelope, EventType};
    use brokkr_store::{Attribution, NewEntry, Store};
    use serde_json::json;
    use tempfile::tempdir;

    use super::*;

    fn started(run_id: &str, payload: Value) -> EventEnvelope {
        EventEnvelope {
            event_schema_version: 1,
            event_id: format!("ev-{run_id}"),
            run_id: run_id.into(),
            seq: 1,
            recorded_at: "2026-12-06T00:00:00Z".into(),
            event_type: EventType::RunStarted,
            causation_id: None,
            correlation_id: run_id.into(),
            attempt_id: None,
            payload,
            previous_hash: String::new(),
            event_hash: "h".into(),
        }
    }

    #[test]
    fn port_dispatched_state_covers_pinned_xdg_and_unmatched_branches() {
        let dir = tempdir().unwrap();
        let tree = dir.path().join("tree");
        let xdg = dir.path().join("xdg");
        std::fs::create_dir_all(&tree).unwrap();
        let xdg_run = xdg.join("brokkr/runs/run-xdg");
        std::fs::create_dir_all(&xdg_run).unwrap();

        // 1. Existing XDG external dir for unmapped dispatched port run.
        let ev = started(
            "run-xdg",
            json!({"feature": "f", "manifest": {"queue_entry": {"entry": 1, "claim": 1}}}),
        );
        let found = port_dispatched_run_state_in(
            &[ev],
            "run-xdg",
            Some(&tree),
            &tree,
            Some(xdg.as_os_str().to_os_string()),
            None,
        )
        .unwrap();
        assert_eq!(found, Some(xdg_run.canonicalize().unwrap()));

        // 2. Pin pointing to root (`/`), non-run layout, or inside explicit `tree` is ignored
        //    cleanly, and absent XDG/HOME yields None.
        let inside_pin = started(
            "run-in",
            json!({
                "feature": "f",
                "manifest": {"queue_entry": {"entry": 1, "claim": 1}},
                "secrets_store": tree.join("runs/run-in/secrets.env").to_str().unwrap(),
            }),
        );
        assert_eq!(
            port_dispatched_run_state_in(&[inside_pin], "run-in", Some(&tree), &tree, None, None)
                .unwrap(),
            None
        );
        let root_pin = started(
            "run-root",
            json!({
                "feature": "f",
                "manifest": {"queue_entry": {"entry": 1, "claim": 1}},
                "secrets_store": "/",
            }),
        );
        assert_eq!(
            port_dispatched_run_state_in(&[root_pin], "run-root", Some(&tree), &tree, None, None)
                .unwrap(),
            None
        );
        let wrong_dir_pin = started(
            "run-other",
            json!({
                "feature": "f",
                "manifest": {"queue_entry": {"entry": 1, "claim": 1}},
                "secrets_store": dir.path().join("other/secrets.env").to_str().unwrap(),
            }),
        );
        assert_eq!(
            port_dispatched_run_state_in(&[wrong_dir_pin], "run-other", None, &tree, None, None)
                .unwrap(),
            None
        );
    }

    #[test]
    fn port_dispatched_state_covers_mapped_pinned_and_legacy_branches() {
        let dir = tempdir().unwrap();
        let tree = dir.path().join("tree");
        std::fs::create_dir_all(&tree).unwrap();
        let db = dir.path().join("hearth/forge.db");
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let map_path = dir.path().join("realms.json");
        std::fs::write(
            &map_path,
            json!({
                "schema": "forge.realms/v4",
                "journal": db.to_str().unwrap(),
                "realms": [{"name": "alpha", "path": tree.to_str().unwrap(), "default_branch": "main", "boundary": "open"}]
            })
            .to_string(),
        )
        .unwrap();
        let world = World::load(&map_path).unwrap();
        let pin = world.pin(Some(&tree)).unwrap();
        let expected_dir = dispatched_run_local(&db, &tree, "run-map-pin").unwrap();
        let mapped_pinned = started(
            "run-map-pin",
            json!({
                "feature": "f",
                "manifest": {"queue_entry": {"entry": 1, "claim": 1}, "realms": pin},
                "secrets_store": expected_dir.join("secrets.env").to_str().unwrap(),
            }),
        );
        assert_eq!(
            port_dispatched_run_state_in(
                &[mapped_pinned],
                "run-map-pin",
                Some(&tree),
                &tree,
                None,
                None
            )
            .unwrap(),
            Some(expected_dir)
        );
        let mapped_legacy = started(
            "run-map-legacy",
            json!({
                "feature": "f",
                "manifest": {"queue_entry": {"entry": 1, "claim": 1}, "realms": pin},
            }),
        );
        assert_eq!(
            port_dispatched_run_state_in(
                &[mapped_legacy],
                "run-map-legacy",
                Some(&tree),
                &tree,
                None,
                None
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn recorded_checkout_outranks_mapped_realm_base_and_accepts_legacy_unmapped_pin() {
        let dir = tempdir().unwrap();
        let base_root = dir.path().canonicalize().unwrap();
        let repo_base = base_root.join("repos/base");
        let base_journal = repo_base.join(".forge/forge.db");
        let worktree = base_root.join("trees/T");
        std::fs::create_dir_all(base_journal.parent().unwrap()).unwrap();
        std::fs::create_dir_all(&worktree).unwrap();

        let map_path = base_root.join("realms.json");
        std::fs::write(
            &map_path,
            json!({
                "schema": "forge.realms/v4",
                "journal": base_journal.to_str().unwrap(),
                "realms": [{
                    "name": "alpha",
                    "path": repo_base.to_str().unwrap(),
                    "default_branch": "main",
                    "boundary": "namespace"
                }]
            })
            .to_string(),
        )
        .unwrap();
        let world = World::load(&map_path).unwrap();
        let realm_pin = world.pin(Some(&repo_base)).unwrap();

        // Journal sits at /repos/base/.forge/forge.db while dispatched run operated /trees/T:
        // recorded checkout /trees/T MUST outrank mapped realm base /repos/base so the valid
        // directory /repos/base/.forge/runs/run-wt is accepted (not rejected as inside base!).
        let expected_run = repo_base.join(".forge/runs/run-wt");
        let pin_file = expected_run.join("secrets.env");
        let manifest = json!({"queue_entry": {"entry": 99, "claim": 1}, "realms": realm_pin});
        let ev = started(
            "run-wt",
            json!({
                "feature": "f",
                "manifest": manifest,
                "checkout": worktree.to_str().unwrap(),
                "secrets_store": pin_file.to_str().unwrap(),
            }),
        );
        assert_eq!(
            port_dispatched_run_state_in(&[ev], "run-wt", None, &repo_base, None, None).unwrap(),
            Some(expected_run.clone())
        );

        // Same precedence on SQLite when queue entry 99 is absent: reads run/started.checkout.
        let mut store = Store::open(&base_journal).unwrap();
        store
            .start_run(
                "run-wt",
                "f",
                "b",
                &manifest,
                json!({
                    "feature": "f",
                    "manifest": manifest,
                    "checkout": worktree.to_str().unwrap(),
                    "secrets_store": pin_file.to_str().unwrap(),
                }),
                None,
            )
            .unwrap();
        assert_eq!(
            dispatched_run_state(RunStateSource::Sqlite(&store), "run-wt", None, &repo_base)
                .unwrap(),
            Some(expected_run)
        );

        // Legacy unmapped port run WITHOUT `checkout` inspected from ancestor cwd `/work`
        // without `--repo`: `<journal_dir>/runs/<run>/secrets.env` is NOT falsely rejected.
        let work = base_root.join("work");
        let legacy_run_dir = work.join(".forge/runs/run-legacy");
        let legacy_ev = started(
            "run-legacy",
            json!({
                "feature": "f",
                "manifest": {"queue_entry": {"entry": 1, "claim": 1}},
                "secrets_store": legacy_run_dir.join("secrets.env").to_str().unwrap(),
            }),
        );
        assert_eq!(
            port_dispatched_run_state_in(&[legacy_ev], "run-legacy", None, &work, None, None)
                .unwrap(),
            Some(legacy_run_dir)
        );
    }

    #[test]
    fn queued_checkout_handles_corrupt_payload_missing_entry_and_contention() {
        let dir = tempdir().unwrap();
        let db = dir.path().join("forge.db");
        let mut store = Store::open(&db).unwrap();
        let bad_id = store
            .queue_add(
                NewEntry {
                    payload: "not-json",
                    priority: 0,
                    waits: &[],
                },
                Attribution {
                    operator: "t",
                    reason: "r",
                },
            )
            .unwrap();
        assert_eq!(
            queued_checkout(
                &store,
                &json!({"queue_entry": {"entry": bad_id.0, "claim": 1}})
            )
            .unwrap(),
            None
        );
        assert_eq!(
            queued_checkout(&store, &json!({"queue_entry": {}})).unwrap(),
            None
        );
        // Missing queue entry returns None, while real store errors propagate.
        assert_eq!(
            queued_checkout(&store, &json!({"queue_entry": {"entry": 9999, "claim": 1}})).unwrap(),
            None
        );
        // In rollback mode a peer's exclusive lock shuts readers out.
        drop(store);
        let busy_conn = rusqlite::Connection::open(&db).unwrap();
        busy_conn
            .pragma_update(None, "journal_mode", "DELETE")
            .unwrap();
        let mut ro = Store::open_read_only(&db).unwrap();
        ro.set_patience(std::time::Duration::ZERO).unwrap();
        busy_conn.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let err = queued_checkout(
            &ro,
            &json!({"queue_entry": {"entry": bad_id.0, "claim": 1}}),
        )
        .expect_err("Contended store error from queue_entry must propagate");
        assert!(
            matches!(err, LaunchError::Store(StoreError::Contended { .. })),
            "expected LaunchError::Store(Contended), got {err:?}"
        );
    }
}
