//! Strict read-only read-surface adapter (`runs`, `inspect`, `doctor`) for
//! decoupled storage port backends (`fs:<dir>` and `postgres://`).
//!
//! Every operation here is strictly read-only: no files, directories,
//! `-wal`/`-shm` sidecars, or PostgreSQL DDL/write statements are ever issued.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Result;
use brokkr_core::ending::closing;
use brokkr_core::fold::{fold, RunState};
use brokkr_core::EventEnvelope;
use brokkr_store::ports::{
    normalize_storage_path, reject_symlink_path, CoordinationStore, EventLog, FsEventLog, KeptAsk,
    KeptRow, ListedRun, ProjectionStore, SqliteCoordinationStore, SqliteProjectionStore,
    StoredProjectionRun,
};
use brokkr_store::StoreError;
use brokkr_store_http::{Endpoint, HttpStore};
use brokkr_store_pg::{PgConfig, PgError, PgStore};
use brokkr_view::{
    Cooling, Cursor, Paged, Quarantine, Refusal, RunEntry, RunRow, RunView, RunsView, WaitFact,
    Waits,
};
use thiserror::Error;

use super::{connect_pg, http, pg_label, FsStorePaths, StoreTarget};
use crate::exit::Exit;
use crate::fleet::{cooling_rows, Filter, PAGE_ROWS};
use crate::render::{self, Style};
use crate::selector::{self, RunRef};

/// Non-SQLite backend target routed through decoupled storage ports.
pub(crate) enum PortTarget<'a> {
    Fs(&'a Path),
    Postgres(&'a PgConfig),
    Http(&'a Endpoint, &'a Path, Option<&'a Path>),
}

/// Read-only parameters for `brokkr runs` over a port-based backend.
pub(crate) struct PortRunsAsk<'a> {
    pub(crate) json: bool,
    pub(crate) limit: Option<u32>,
    pub(crate) after: Option<&'a Cursor>,
    pub(crate) run: Option<&'a str>,
    pub(crate) filter: Filter,
    pub(crate) now: &'a str,
}

/// Dispatch `brokkr runs` onto a non-SQLite [`StoreTarget`] when `--store` or
/// (absent `--realms`/`--db`) `BROKKR_STORE_URL` selects `fs:<dir>` or
/// `postgres://`; returns `Ok(Err(db))` with the resolved optional SQLite
/// `--db` path otherwise.
pub(crate) fn maybe_runs_port(
    (workspace, realms): (&Path, Option<&Path>),
    (store, db, secrets_file): (Option<&str>, Option<std::path::PathBuf>, Option<&Path>),
    ask: PortRunsAsk<'_>,
) -> Result<Result<ExitCode, Option<std::path::PathBuf>>> {
    let target =
        StoreTarget::explicit_from_env(store, db.as_deref(), realms.is_some()).transpose()?;
    let port = match &target {
        Some(StoreTarget::Sqlite(path)) => return Ok(Err(Some(path.clone()))),
        Some(StoreTarget::Fs(dir)) => PortTarget::Fs(dir),
        Some(StoreTarget::Postgres(cfg)) => PortTarget::Postgres(cfg),
        Some(StoreTarget::Http(endpoint)) => PortTarget::Http(endpoint, workspace, secrets_file),
        None => return Ok(Err(db)),
    };
    crate::validate_realms(workspace, realms)?;
    runs(port, ask, &Style::detect(), &mut std::io::stdout().lock()).map(Ok)
}

/// Typed refusal returned by the port backend adapters (`fs:<dir>` and
/// `postgres://`), preserving underlying [`PgError`] and [`StoreError`] sources
/// (decision 0071 ruling 8).
#[derive(Debug, Error)]
pub(crate) enum PortReadError {
    #[error("store directory does not exist: {}; a read never creates one", .0.display())]
    StoreDirMissing(PathBuf),
    #[error("store path is not a directory: {}", .0.display())]
    StorePathNotDirectory(PathBuf),
    #[error(
        "{0} is no fs: store: it holds neither runs/ nor queue.db and is not empty, so no queue \
         is started in it"
    )]
    NotAnFsStore(String),
    #[error("{target}: {source}")]
    PostgresConnect {
        target: String,
        #[source]
        source: PgError,
    },
    #[error("{target}: {source}")]
    PostgresStore {
        target: String,
        #[source]
        source: StoreError,
    },
    #[error(
        "cannot resolve 'latest': run '{run_id}' is unreadable and has no recorded timestamp ({source})"
    )]
    UnreadableLatestCandidate {
        run_id: String,
        #[source]
        source: StoreError,
    },
    #[error(transparent)]
    Http(#[from] http::ClientError),
    #[error(transparent)]
    Store(#[from] StoreError),
}

#[derive(Clone, Copy)]
enum OrderPolicy {
    PreserveSplitOrder,
    RunIdTieBreak,
}

struct ListedPortRun {
    run_id: String,
    feature: String,
    created_at: String,
    list_order: Option<u64>,
    events: Vec<EventEnvelope>,
    load_error: Option<StoreError>,
}

pub(super) struct FsReadBackend {
    pub(super) paths: FsStorePaths,
    pub(super) log: FsEventLog,
}

/// The paths of the existing `fs:<dir>` store at `dir`, refusing a missing
/// directory, a file, or a symlink: a verb that reaches the store never
/// creates its directory.
pub(crate) fn existing_fs_store(dir: &Path) -> Result<FsStorePaths, PortReadError> {
    let root = normalize_storage_path(dir)?;
    let Some(meta) = reject_symlink_path(&root)? else {
        return Err(PortReadError::StoreDirMissing(root));
    };
    if !meta.is_dir() {
        return Err(PortReadError::StorePathNotDirectory(root));
    }
    Ok(FsStorePaths::of(&root))
}

impl FsReadBackend {
    pub(super) fn open_read_only(dir: &Path) -> Result<Self, PortReadError> {
        let paths = existing_fs_store(dir)?;
        let log = FsEventLog::open_read_only(&paths.runs)?;
        Ok(Self { paths, log })
    }

    fn list_runs(&self) -> Result<Vec<ListedPortRun>, PortReadError> {
        let projected = if reject_symlink_path(&self.paths.index)?.is_some() {
            match SqliteProjectionStore::list_run_headers_read_only(&self.paths.index) {
                Ok(headers) => headers,
                Err(err @ StoreError::SymlinkRefused(_)) => return Err(err.into()),
                Err(_) => Vec::new(),
            }
        } else {
            Vec::new()
        };
        let run_ids = self.log.list_run_dirs()?;
        reconcile_runs(
            &self.log,
            run_ids,
            projected,
            OrderPolicy::PreserveSplitOrder,
        )
        .map_err(PortReadError::Store)
    }

    fn cooling(&self, now: &str) -> Result<Vec<Cooling>, PortReadError> {
        let rows = self
            .paths
            .read_queue(|queue| SqliteCoordinationStore::active_cooldowns_read_only(queue, now))?;
        Ok(cooling_rows(rows))
    }
}

enum PortBackend {
    Fs(FsReadBackend),
    Postgres {
        store: PgStore,
        label: String,
        hint_target: String,
    },
    Http {
        store: HttpStore,
        label: String,
    },
}

impl PortBackend {
    fn open_read_only(target: PortTarget<'_>) -> Result<Self, PortReadError> {
        match target {
            PortTarget::Fs(dir) => Ok(Self::Fs(FsReadBackend::open_read_only(dir)?)),
            PortTarget::Postgres(cfg) => Ok(Self::Postgres {
                store: connect_pg(cfg, PgStore::connect_read_only)?,
                label: pg_label(cfg),
                hint_target: cfg.hint_url(),
            }),
            PortTarget::Http(endpoint, workspace, secrets_file) => Ok(Self::Http {
                store: http::connect(workspace, endpoint, secrets_file)?,
                label: http::label(endpoint),
            }),
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Fs(fs) => fs.paths.label(),
            Self::Postgres { label, .. } | Self::Http { label, .. } => label.clone(),
        }
    }

    fn hint_target(&self) -> String {
        match self {
            Self::Fs(fs) => fs.paths.target(),
            Self::Postgres { hint_target, .. } => hint_target.clone(),
            Self::Http { label, .. } => label.clone(),
        }
    }

    fn wrap_store_err(&self, source: StoreError) -> PortReadError {
        match self {
            Self::Fs(_) | Self::Http { .. } => PortReadError::Store(source),
            Self::Postgres { label, .. } => PortReadError::PostgresStore {
                target: label.clone(),
                source,
            },
        }
    }

    fn event_log(&self) -> &dyn EventLog {
        match self {
            Self::Fs(fs) => &fs.log,
            Self::Postgres { store, .. } => store,
            Self::Http { store, .. } => store,
        }
    }

    fn list_run_ids(&self) -> Result<Vec<String>, PortReadError> {
        match self {
            Self::Fs(fs) => fs.log.list_run_dirs().map_err(PortReadError::Store),
            Self::Postgres { .. } | Self::Http { .. } => self
                .event_log()
                .list_run_ids()
                .map_err(|err| self.wrap_store_err(err)),
        }
    }

    fn load_exact_run(&self, run_id: &str) -> Result<Option<ListedPortRun>, PortReadError> {
        match listed_from_log(self.event_log(), run_id.to_string(), None) {
            Ok(listed) => Ok(Some(listed)),
            Err(StoreError::RunNotFound(_) | StoreError::UnsafeRunId(_)) => Ok(None),
            Err(err) => Err(self.wrap_store_err(err)),
        }
    }

    fn list_runs(&self) -> Result<Vec<ListedPortRun>, PortReadError> {
        match self {
            Self::Fs(fs) => fs.list_runs(),
            Self::Postgres { .. } | Self::Http { .. } => {
                pg_list_runs(self.event_log()).map_err(|err| self.wrap_store_err(err))
            }
        }
    }

    fn projections(&self) -> Option<&dyn ProjectionStore> {
        match self {
            Self::Fs(_) => None,
            Self::Postgres { store, .. } => Some(store),
            Self::Http { store, .. } => Some(store),
        }
    }

    /// What is kept of the runs `ask` names (decision 0089), or `None` where
    /// the store keeps nothing and the runs' events are read instead.
    fn kept(&self, ask: &KeptAsk) -> Result<Option<Vec<ListedRun>>, PortReadError> {
        let Some(projections) = self.projections() else {
            return Ok(None);
        };
        let listed = projections.kept_runs(ask);
        listed.map_err(|err| self.wrap_store_err(err))
    }

    /// Every run's row: each whole where `whole`, else in brief but for the
    /// running ones, whose standing waits on what only the whole carries.
    fn kept_rows(
        &self,
        whole: bool,
        cooling: &[Cooling],
    ) -> Result<Option<Vec<RunRow>>, PortReadError> {
        let ask = match whole {
            true => KeptAsk::Whole,
            false => KeptAsk::Rows,
        };
        let Some(listed) = self.kept(&ask)? else {
            return Ok(None);
        };
        let mut rows = Vec::with_capacity(listed.len());
        let mut running = Vec::new();
        for run in listed {
            match run.kept {
                Some(KeptRow::Row(row)) if row.lane_running => running.push(run.run_id),
                Some(KeptRow::Row(row)) => rows.push(brokkr_view::summary_row(
                    &row,
                    None,
                    &WaitFact::NoWait,
                    cooling,
                )),
                kept => rows.push(self.whole_row(&run.run_id, kept, cooling)?),
            }
        }
        rows.extend(self.whole_rows(running, cooling)?);
        Ok(Some(rows))
    }

    /// The row of each of `run_ids`, in their order, with its whole values. A
    /// run nothing is kept of any more is read as any other behind its head.
    fn whole_rows(
        &self,
        run_ids: Vec<String>,
        cooling: &[Cooling],
    ) -> Result<Vec<RunRow>, PortReadError> {
        if run_ids.is_empty() {
            return Ok(Vec::new());
        }
        let listed = self.kept(&KeptAsk::WholeOf(run_ids.clone()))?;
        let listed = listed.unwrap_or_default().into_iter();
        let mut kept: BTreeMap<_, _> = listed.map(|run| (run.run_id, run.kept)).collect();
        let whole = |run_id: &String| {
            let kept = kept.remove(run_id).flatten();
            self.whole_row(run_id, kept, cooling)
        };
        run_ids.iter().map(whole).collect()
    }

    /// `run_id`'s row with its whole values: from what is `kept` of it, from
    /// the store's own fold where it folds, or from its events, which alone
    /// say why a run does not read.
    fn whole_row(
        &self,
        run_id: &str,
        kept: Option<KeptRow>,
        cooling: &[Cooling],
    ) -> Result<RunRow, PortReadError> {
        let wrap = |err| self.wrap_store_err(err);
        let kept = match kept {
            Some(KeptRow::Whole(kept)) => Some(*kept),
            Some(KeptRow::Row(_)) | None => {
                let folded = self.projections().map(|store| store.catch_up_run(run_id));
                let folded = split_quarantinable(folded.transpose()).map_err(wrap)?;
                folded.ok().flatten().flatten()
            }
        };
        if let Some(kept) = kept {
            let waits = WaitFact::of(kept.head.as_ref());
            let whole = Some(&kept.whole);
            return Ok(brokkr_view::summary_row(&kept.row, whole, &waits, cooling));
        }
        let read = listed_from_log(self.event_log(), run_id.to_string(), None).map_err(wrap)?;
        Ok(build_run_row(&read, cooling))
    }

    fn cooling(&self, now: &str) -> Result<Vec<Cooling>, PortReadError> {
        let coordination: &dyn CoordinationStore = match self {
            Self::Fs(fs) => return fs.cooling(now),
            Self::Postgres { store, .. } => store,
            Self::Http { store, .. } => store,
        };
        coordination
            .active_cooldowns(now)
            .map(cooling_rows)
            .map_err(|err| self.wrap_store_err(err))
    }
}

fn pg_list_runs(store: &dyn EventLog) -> Result<Vec<ListedPortRun>, StoreError> {
    let run_ids = store.list_run_ids()?;
    reconcile_runs(store, run_ids, Vec::new(), OrderPolicy::RunIdTieBreak)
}

/// Distinguish per-run stored-data/corruption errors (surfaced as quarantine
/// rows in `runs`) from backend/transport/security/contention failures (which
/// must abort the command).
pub(super) fn is_quarantinable_run_error(err: &StoreError) -> bool {
    match err {
        StoreError::Damaged { .. }
        | StoreError::Unparsed { .. }
        | StoreError::Chain(_)
        | StoreError::RowBeforeChain { .. }
        | StoreError::InvalidManifest { .. }
        | StoreError::Json(_)
        | StoreError::TokenCountOutOfRange(..)
        | StoreError::DivergentEventLog { .. }
        | StoreError::ProviderWait(_)
        | StoreError::CooldownFieldOutOfRange { .. }
        | StoreError::SeatRecord(_)
        | StoreError::SeatTree(_)
        | StoreError::AfterTerminal { .. }
        | StoreError::AlreadyAcknowledged { .. }
        | StoreError::Import(_) => true,
        StoreError::Io(_)
        | StoreError::Sqlite(_)
        | StoreError::RunNotFound(_)
        | StoreError::RunExists(_)
        | StoreError::RunIdTooLong { .. }
        | StoreError::RunIdUnnameable(_)
        | StoreError::UnsafeRunId(_)
        | StoreError::SchemaMismatch { .. }
        | StoreError::AppendConflict { .. }
        | StoreError::HeadMoved { .. }
        | StoreError::UnknownHead { .. }
        | StoreError::Queue(_)
        | StoreError::Orders(_)
        | StoreError::Worktree(_)
        | StoreError::Clock { .. }
        | StoreError::Contended { .. }
        | StoreError::ProjectionLag { .. }
        | StoreError::FencedAppendRolledBack { .. }
        | StoreError::FencedAppendLanded { .. }
        | StoreError::SymlinkRefused(_)
        | StoreError::InvalidPath(_)
        | StoreError::ForeignDatabase { .. }
        | StoreError::HardLinkRefused { .. }
        | StoreError::JournalIdentityChanged(_) => false,
        // A broken session or invalid topology affects the whole reader.
        StoreError::UnsupportedTopology(_)
        | StoreError::SplitSessionUnsupported
        | StoreError::RunLockHeld
        | StoreError::MultipleRunSessions
        | StoreError::LockLost
        | StoreError::CommitIndeterminate(_) => false,
    }
}

fn split_quarantinable<T>(res: Result<T, StoreError>) -> Result<Result<T, StoreError>, StoreError> {
    match res {
        Ok(val) => Ok(Ok(val)),
        Err(err) if is_quarantinable_run_error(&err) => Ok(Err(err)),
        Err(err) => Err(err),
    }
}

/// Reconcile authoritative event-log runs against optional projection headers,
/// always validating manifests, metadata, and streams against [`EventLog`] so
/// stale projected headers or corrupt files are never silently trusted, while
/// tie-breaking deterministically by `(list_order, run_id)` on `fs:<dir>`
/// (invariant across live projection and `reindex`, decision 0128 R4) and by
/// `run_id` on `postgres://` (R5).
fn reconcile_runs(
    log: &dyn EventLog,
    run_ids: Vec<String>,
    projected: Vec<(String, StoredProjectionRun)>,
    order_policy: OrderPolicy,
) -> Result<Vec<ListedPortRun>, StoreError> {
    let projected_by_id: BTreeMap<String, StoredProjectionRun> = projected.into_iter().collect();
    let mut rows = Vec::with_capacity(run_ids.len());
    for run_id in run_ids {
        let proj = projected_by_id.get(&run_id);
        rows.push(listed_from_log(log, run_id, proj)?);
    }
    rows.sort_by(|a, b| match order_policy {
        OrderPolicy::PreserveSplitOrder => a
            .created_at
            .cmp(&b.created_at)
            .then_with(|| {
                (a.list_order.is_none(), a.list_order).cmp(&(b.list_order.is_none(), b.list_order))
            })
            .then_with(|| a.run_id.cmp(&b.run_id)),
        OrderPolicy::RunIdTieBreak => a
            .created_at
            .cmp(&b.created_at)
            .then_with(|| a.run_id.cmp(&b.run_id)),
    });
    Ok(rows)
}

fn listed_from_log(
    log: &dyn EventLog,
    run_id: String,
    proj: Option<&StoredProjectionRun>,
) -> Result<ListedPortRun, StoreError> {
    let manifest = split_quarantinable(log.manifest(&run_id))?;
    let meta = split_quarantinable(log.run_metadata(&run_id))?;
    let events = split_quarantinable(log.read_stream(&run_id, 1))?;
    let meta_ref = meta.as_ref().ok().and_then(Option::as_ref);
    let list_order = meta_ref.and_then(|m| m.list_order);
    let (resolved_feature, resolved_created_at) = SqliteProjectionStore::resolve_listing(
        events.as_deref().unwrap_or(&[]),
        manifest.as_ref().ok(),
        meta_ref,
    );
    let mut feature = resolved_feature.to_string();
    let mut created_at = resolved_created_at.to_string();
    let (events, load_error) = match (manifest, meta, events) {
        (Ok(_), Ok(_), Ok(evs)) => (evs, None),
        (Err(err), _, _) | (_, Err(err), _) | (_, _, Err(err)) => {
            if let Some(hdr) = proj {
                if feature.is_empty() {
                    feature = hdr.feature.clone();
                }
                if created_at.is_empty() {
                    created_at = hdr.created_at.clone();
                }
            }
            (Vec::new(), Some(err))
        }
    };
    Ok(ListedPortRun {
        run_id,
        feature,
        created_at,
        list_order,
        events,
        load_error,
    })
}

fn load_listed_events(listed: &ListedPortRun) -> Result<&[EventEnvelope], &StoreError> {
    if let Some(err) = &listed.load_error {
        return Err(err);
    }
    Ok(listed.events.as_slice())
}

fn build_run_row(listed: &ListedPortRun, cooling: &[Cooling]) -> RunRow {
    let (events, state, detail) = match load_listed_events(listed) {
        Ok(events) => match fold(events) {
            Ok(state) => (events, Some(state), None),
            Err(err) => (
                events,
                None,
                Some((Quarantine::DoesNotFold, err.to_string())),
            ),
        },
        Err(err) => (
            &[][..],
            None,
            Some((Quarantine::DoesNotLoad, err.to_string())),
        ),
    };
    let residuals = brokkr_view::residual_findings_at(&listed.run_id, events, state.as_ref());
    let ended = state.as_ref().and_then(|s| closing(events, s));
    let waits = WaitFact::applied(events, state.as_ref());
    let park_cause = brokkr_core::CauseRead::latest(events).map(Box::new);
    let refusal = detail.as_ref().map(|(kind, text)| Refusal {
        acknowledgement: None,
        ..kind.in_words(text)
    });
    let crew = brokkr_core::crew::CrewLabel::of_events(events);
    let entry = RunEntry {
        park_cause,
        crew: crew.as_deref().map(brokkr_core::crew::CrewLabel::as_str),
        run_id: &listed.run_id,
        feature: &listed.feature,
        created_at: &listed.created_at,
        last_recorded_at: events.last().map(|e| e.recorded_at.as_str()),
        state: state.as_ref(),
        detail: refusal,
        residuals: &residuals,
        closing: ended,
        waits,
    };
    brokkr_view::run_row(&entry, cooling)
}

/// `brokkr runs` over an `fs:<dir>` or `postgres://` backend.
pub(crate) fn runs(
    target: PortTarget<'_>,
    ask: PortRunsAsk<'_>,
    style: &Style,
    out: &mut dyn Write,
) -> Result<ExitCode> {
    let backend = PortBackend::open_read_only(target)?;
    runs_on(&backend, ask, style, out)
}

#[cfg(test)]
pub(super) fn runs_on_pg(
    store: PgStore,
    cfg: &PgConfig,
    ask: PortRunsAsk<'_>,
    style: &Style,
    out: &mut dyn Write,
) -> Result<ExitCode> {
    let backend = PortBackend::Postgres {
        store,
        label: pg_label(cfg),
        hint_target: cfg.hint_url(),
    };
    runs_on(&backend, ask, style, out)
}

fn runs_on(
    backend: &PortBackend,
    ask: PortRunsAsk<'_>,
    style: &Style,
    out: &mut dyn Write,
) -> Result<ExitCode> {
    let label = backend.label();
    let hint_target = backend.hint_target();
    if let Some(run_id) = ask.run {
        let found = backend
            .load_exact_run(run_id)?
            .ok_or_else(|| backend.wrap_store_err(StoreError::RunNotFound(run_id.to_string())))?;
        let cooling = backend.cooling(ask.now)?;
        let view = RunsView::of(vec![build_run_row(&found, &cooling)]);
        write_runs_view(&view, ask.json, (&label, ask.now), style, out)?;
        return Ok(Exit::Completed.into());
    }
    let cooling = backend.cooling(ask.now)?;
    let every = ask.limit.is_none() && ask.after.is_none();
    let (page, limit) = listed_page(backend, &ask, every, &cooling)?;
    if every {
        let view = RunsView::of(page.rows.into_iter().map(|(_, row)| row).collect());
        write_runs_view(&view, ask.json, (&label, ask.now), style, out)?;
        return Ok(Exit::Completed.into());
    }
    write_paged_runs(page, limit, &ask, (&label, &hint_target), style, out)?;
    Ok(Exit::Completed.into())
}

/// The rows `ask` lists, in the page's order, and the page's limit. A listing
/// of `every` run reads each whole; a page is ordered and filtered by the
/// rows, and only the runs it lists are read whole.
fn listed_page(
    backend: &PortBackend,
    ask: &PortRunsAsk<'_>,
    every: bool,
    cooling: &[Cooling],
) -> Result<(brokkr_view::Page, usize), PortReadError> {
    let (mut all_rows, brief) = match backend.kept_rows(every, cooling)? {
        Some(rows) => (rows, !every),
        None => {
            let listed = backend.list_runs()?;
            let row = |run| build_run_row(run, cooling);
            (listed.iter().map(row).collect(), false)
        }
    };
    all_rows.retain(|row| ask.filter.keeps(row));
    all_rows.sort_by(|a, b| b.place().cmp(&a.place()));
    let limit = match every {
        true => all_rows.len(),
        false => ask.limit.map_or(PAGE_ROWS, |n| n as usize),
    };
    let mut page = page_rows(&all_rows, ask.after, limit, ask.now);
    if brief {
        let run_ids = page.rows.iter().map(|(_, row)| row.run_id.clone());
        let whole = backend.whole_rows(run_ids.collect(), cooling)?;
        for ((_, row), read) in page.rows.iter_mut().zip(whole) {
            *row = read;
        }
    }
    Ok((page, limit))
}

fn write_paged_runs(
    page: brokkr_view::Page,
    limit: usize,
    ask: &PortRunsAsk<'_>,
    (label, hint_target): (&str, &str),
    style: &Style,
    out: &mut dyn Write,
) -> Result<()> {
    let mut view = RunsView::of(page.rows.into_iter().map(|(_, row)| row).collect());
    if ask.json {
        view.page = Some(Paged {
            next: page.next,
            behind: 0,
        });
        writeln!(out, "{}", serde_json::to_string_pretty(&view)?)?;
        return Ok(());
    }
    out.write_all(render::framed_runs(&view, ("store", label), ask.now, style).as_bytes())?;
    if let Some(next) = page.next {
        let store_word = render::shell_word(hint_target);
        let after_word = render::shell_word(&next.to_string());
        let filter_flags = ask.filter.flags();
        let hint = format!(
            "next page  brokkr runs --store {store_word} --limit {limit} --after {after_word}{filter_flags}\n"
        );
        out.write_all(hint.as_bytes())?;
    }
    Ok(())
}

fn write_runs_view(
    view: &RunsView,
    json: bool,
    (label, now): (&str, &str),
    style: &Style,
    out: &mut dyn Write,
) -> Result<()> {
    if json {
        writeln!(out, "{}", serde_json::to_string_pretty(view)?)?;
    } else {
        out.write_all(render::framed_runs(view, ("store", label), now, style).as_bytes())?;
    }
    Ok(())
}

fn page_rows(
    rows: &[RunRow],
    after: Option<&Cursor>,
    limit: usize,
    now: &str,
) -> brokkr_view::Page {
    let Ok((page, _)) = brokkr_view::window(after, (limit, now), 0, |section, place, wanted| {
        Ok::<_, std::convert::Infallible>(brokkr_view::section_of_rows(
            rows,
            section,
            now,
            place,
            (wanted, &|_| true),
        ))
    });
    page
}

fn resolve_latest_run(backend: &PortBackend) -> Result<ListedPortRun> {
    let mut listed = backend.list_runs()?;
    if let Some(pos) = listed
        .iter()
        .position(|item| item.load_error.is_some() && item.created_at.is_empty())
    {
        let unknown = listed.swap_remove(pos);
        let source = unknown.load_error.expect("matched item carries load_error");
        return Err(PortReadError::UnreadableLatestCandidate {
            run_id: unknown.run_id,
            source,
        }
        .into());
    }
    let refs: Vec<RunRef<'_>> = listed
        .iter()
        .map(|item| RunRef {
            run_id: &item.run_id,
            created_at: &item.created_at,
        })
        .collect();
    let run_id = selector::resolve(&refs, selector::LATEST)?;
    // `selector::resolve` always returns an ID present in `refs` (verified by
    // `store_target::read_tests::fs_read_surfaces_with_index_queue_paging_and_inspect`).
    Ok(listed
        .into_iter()
        .find(|item| item.run_id == run_id)
        .expect("resolved run_id exists in listed runs"))
}

fn resolve_for_inspect(backend: &PortBackend, requested_run: &str) -> Result<ListedPortRun> {
    if requested_run.is_empty() {
        return Err(selector::resolve(&[], requested_run)
            .expect_err("empty selector always refuses as Blank"));
    }
    if requested_run == selector::LATEST {
        return resolve_latest_run(backend);
    }
    if let Some(exact) = backend.load_exact_run(requested_run)? {
        return Ok(exact);
    }
    let ids = backend.list_run_ids()?;
    let refs: Vec<RunRef<'_>> = ids
        .iter()
        .map(|run_id| RunRef {
            run_id,
            created_at: "",
        })
        .collect();
    let run_id = selector::resolve(&refs, requested_run)?;
    // A listed directory the store refuses to name (`UnsafeRunId`), or one
    // that vanished since the listing (`RunNotFound`), is refused as that
    // typed error, never a panic
    // (`read_tests::inspect_by_prefix_refuses_an_unsafe_listed_run_dir`).
    Ok(listed_from_log(backend.event_log(), run_id, None)
        .map_err(|err| backend.wrap_store_err(err))?)
}

/// Load and fold a single run from an `fs:<dir>` or `postgres://` backend
/// for `brokkr runs inspect`.
pub(crate) fn inspect_load(
    target: PortTarget<'_>,
    requested_run: &str,
    now: &str,
) -> Result<(RunView, String, RunState, Vec<EventEnvelope>)> {
    let backend = PortBackend::open_read_only(target)?;
    let matched = resolve_for_inspect(&backend, requested_run)?;
    if let Some(err) = matched.load_error {
        return Err(backend.wrap_store_err(err).into());
    }
    let run_id = matched.run_id;
    let events = matched.events;
    let state = fold(&events)?;
    let cooling = backend.cooling(now)?;
    let waits = Waits::of(&WaitFact::applied(&events, Some(&state)), &cooling);
    let view = RunView::from_events(&events, Some(&state), waits).with_approvals_at(
        &events,
        Some(&state),
        now,
    );
    Ok((view, run_id, state, events))
}

pub(crate) use super::doctor::{report_doctor, DoctorTarget};
#[cfg(test)]
pub(super) use super::doctor::{
    report_doctor_at, report_fs_log_and_index_with, report_pg_doctor_on,
};
