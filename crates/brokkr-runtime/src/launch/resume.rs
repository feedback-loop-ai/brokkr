//! Resume admission on SQLite and journal ports.
use super::*;

/// Continue `run` under its exact pinned bundle, compiled in the world
/// and realm its own manifest pinned.
pub fn resume(request: LaunchRequest, run: &str) -> Result<Engine, LaunchError> {
    resume_with_host(request, run, crate::places::host_secrets_here())
}

/// Continue `run` over any [`DynJournal`] backend (`fs:<dir>`,
/// `postgres://`, or test ports) under its exact pinned bundle (`#1455`
/// Slice 2B).
pub fn resume_in_journal(
    request: LaunchRequest,
    run: &str,
    journal: DynJournal,
    local_path: Option<PathBuf>,
) -> Result<Engine, LaunchError> {
    resume_with(request, run, Some((journal, local_path)), |_| Ok(()))
}

/// Admit a locked replay before it can synchronize cooldowns or carry a summary.
/// The caller can pin the history it authenticates for the first drive turn.
pub fn resume_with<E: From<LaunchError>>(
    request: LaunchRequest,
    run: &str,
    ports: Option<(DynJournal, Option<PathBuf>)>,
    verify: impl FnOnce(&mut Engine) -> Result<(), E>,
) -> Result<Engine, E> {
    resume_checked(
        request,
        run,
        ports,
        crate::places::host_secrets_here(),
        verify,
    )
}

pub(crate) fn resume_with_host(
    request: LaunchRequest,
    run: &str,
    host_secrets: Result<PathBuf, HostError>,
) -> Result<Engine, LaunchError> {
    resume_checked(request, run, None, host_secrets, |_| Ok(()))
}

fn resume_checked<E: From<LaunchError>>(
    request: LaunchRequest,
    run: &str,
    ports: Option<(DynJournal, Option<PathBuf>)>,
    host_secrets: Result<PathBuf, HostError>,
    verify: impl FnOnce(&mut Engine) -> Result<(), E>,
) -> Result<Engine, E> {
    let (store, state) = match ports {
        Some((journal, local_path)) => {
            let state = state_of(&request.workspace).map_err(LaunchError::from)?;
            (EngineStore::ports(journal, local_path), state)
        }
        None => {
            let (state, store) = open_launch(&request)?;
            (EngineStore::sqlite(store), state)
        }
    };
    let mut engine = resumed_with(
        store,
        state,
        request,
        run,
        host_secrets,
        Engine::load_locked,
    )?;
    verify(&mut engine)?;
    engine.hydrate_resume().map_err(LaunchError::from)?;
    Ok(engine)
}

/// [`resume_with_host`], with the constructor that decides whether this entry
/// drives: `retry --member` reads and commands a run a live driver may
/// hold and drives nothing, so it resumes without the run lock (decision
/// 0108 ruling 2).
pub(super) fn resumed_with(
    store: EngineStore,
    state: Option<PathBuf>,
    request: LaunchRequest,
    run: &str,
    host_secrets: Result<PathBuf, HostError>,
    resume: fn(EngineStore, Bundle, &str, Option<PathBuf>) -> Result<Engine, EngineError>,
) -> Result<Engine, LaunchError> {
    let manifest = store.manifest(run)?;
    let events;
    let source = match store.as_sqlite() {
        Some(sqlite) => RunStateSource::Sqlite(sqlite),
        None => {
            events = store.load(run)?;
            RunStateSource::Port(&events)
        }
    };
    let state =
        match dispatched_run_state(source, run, request.repo.as_deref(), &request.workspace)? {
            Some(run_dir) => {
                drop(std::fs::create_dir_all(&run_dir));
                Some(run_dir)
            }
            None => state,
        };
    let dir = request.bundle.resolve()?;
    let repo = request.repo.as_deref().unwrap_or(&request.workspace);
    let leaf = (dir.as_path(), request.shelf.as_deref());
    let bundle = compile_from_manifest(
        &request.workspace,
        leaf,
        &manifest,
        repo,
        request.crew.as_ref(),
    )
    .map_err(|error| unreproducible(run, error))?;
    refuse_unboxable(&bundle, &request.host_path)?;
    let resolved = secrets::resolve_kept_launch_store(&request, state.as_deref(), host_secrets)?;
    let engine = resume(store, bundle, run, request.repo)?;
    fence_crossings(engine.world.as_ref(), &request.workspace)?;
    secrets::check_started_store(&engine, run, &resolved)?;
    finish_launch(engine, state, resolved)
}
