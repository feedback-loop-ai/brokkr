//! Strict read-only read-surface adapter (`runs`, `inspect`, `doctor`) for
//! decoupled storage port backends (`fs:<dir>` and `postgres://`).
//!
//! Every operation here is strictly read-only: no files, directories,
//! `-wal`/`-shm` sidecars, or PostgreSQL DDL/write statements are ever issued.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::Result;
use brokkr_core::canonical::ZERO_HASH;
use brokkr_core::ending::closing;
use brokkr_core::fold::fold;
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
    summary_row, Cooling, Cursor, Paged, Quarantine, Refusal, RunEntry, RunRow, RunsView, WaitFact,
};
use thiserror::Error;

use super::{connect_pg, http, pg_label, FsStorePaths, StoreTarget};
use crate::exit::Exit;
use crate::fleet::{cooling_rows, Filter, PAGE_ROWS};
use crate::render::{self, Style};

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
    match selection::source(workspace, realms, store, db, secrets_file)? {
        Source::Sqlite(journal) => Ok(Err(journal.db)),
        Source::Port(backend) => runs_on(
            &backend.0,
            ask,
            &Style::detect(),
            &mut std::io::stdout().lock(),
        )
        .map(Ok),
    }
}

mod selection;
#[cfg(test)]
pub(crate) use selection::inspect_load;
pub(crate) use selection::{refused, PortReader, PortWindow, Source};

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
    #[error("runs list: the journal changed during all {PAGE_ATTEMPTS} attempts to read a page")]
    PageChanged,
    #[error(transparent)]
    Http(#[from] http::ClientError),
    #[error("{0}")]
    Store(#[from] StoreError),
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

    fn headers(&self) -> Result<BTreeMap<String, StoredProjectionRun>, PortReadError> {
        let projected = if reject_symlink_path(&self.paths.index)?.is_some() {
            match SqliteProjectionStore::list_run_headers_read_only(&self.paths.index) {
                Ok(headers) => headers,
                Err(err @ StoreError::SymlinkRefused(_)) => return Err(err.into()),
                Err(_) => Vec::new(),
            }
        } else {
            Vec::new()
        };
        Ok(projected.into_iter().collect())
    }

    fn cooling(&self, now: &str) -> Result<Vec<Cooling>, PortReadError> {
        let rows = self
            .paths
            .read_queue(|queue| SqliteCoordinationStore::active_cooldowns_read_only(queue, now))?;
        Ok(cooling_rows(rows))
    }
}

const PAGE_ATTEMPTS: usize = 3;

/// A head comes from the fold or the actual stream, never the displayed
/// sequence (which may be absent on a quarantined run).
#[derive(PartialEq, Eq)]
enum Head {
    Folded((u64, String)),
    Unreadable,
}

struct VersionedRow {
    row: RunRow,
    head: Head,
}

impl VersionedRow {
    fn from_log(run: &ListedPortRun, cooling: &[Cooling]) -> Self {
        let head = match (&run.load_error, run.events.last()) {
            (Some(_), _) => Head::Unreadable,
            (None, None) => Head::Folded((0, ZERO_HASH.to_owned())),
            (None, Some(event)) => Head::Folded((event.seq, event.event_hash.clone())),
        };
        Self {
            row: build_run_row(run, cooling),
            head,
        }
    }
}

#[derive(Default)]
struct Candidates {
    rows: Vec<RunRow>,
    heads: BTreeMap<String, Head>,
    running: Vec<String>,
    brief: BTreeSet<String>,
    read_separately: bool,
}

impl Candidates {
    fn push(&mut self, read: VersionedRow) {
        self.heads.insert(read.row.run_id.clone(), read.head);
        self.rows.push(read.row);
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

    /// Reconcile unindexed runs one at a time. Neither the fleet nor
    /// latest retains every run's stream while reading the next.
    fn visit_runs(
        &self,
        mut visit: impl FnMut(ListedPortRun) -> Result<(), PortReadError>,
    ) -> Result<(), PortReadError> {
        let headers = match self {
            Self::Fs(fs) => fs.headers()?,
            Self::Postgres { .. } | Self::Http { .. } => BTreeMap::new(),
        };
        for id in self.list_run_ids()? {
            let header = headers.get(&id);
            visit(self.listed(id, header)?)?;
        }
        Ok(())
    }

    fn listed(
        &self,
        id: String,
        header: Option<&StoredProjectionRun>,
    ) -> Result<ListedPortRun, PortReadError> {
        listed_from_log(self.event_log(), id, header).map_err(|err| self.wrap_store_err(err))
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

    /// One kept-row query selects the heads, including those of running
    /// runs whose standing needs their whole values before filtering.
    fn candidates(&self, every: bool, cooling: &[Cooling]) -> Result<Candidates, PortReadError> {
        let mut found = Candidates::default();
        let ask = if every { KeptAsk::Whole } else { KeptAsk::Rows };
        let Some(listed) = self.kept(&ask)? else {
            self.visit_runs(|run| {
                found.push(VersionedRow::from_log(&run, cooling));
                Ok(())
            })?;
            found.read_separately = self.projections().is_some();
            return Ok(found);
        };
        for run in listed {
            match run.kept {
                Some(KeptRow::Row(row)) => {
                    if row.lane_running {
                        found.running.push(run.run_id.clone());
                    } else {
                        let brief = summary_row(&row, None, &WaitFact::NoWait, cooling);
                        found.brief.insert(brief.run_id.clone());
                        found.rows.push(brief);
                    }
                    found.heads.insert(run.run_id, Head::Folded(row.folded));
                }
                kept => {
                    found.read_separately |= kept.is_none();
                    found.push(self.whole_row(&run.run_id, kept, cooling)?);
                }
            }
        }
        Ok(found)
    }

    /// Both running-row expansion and final hydration must read exactly
    /// the selected heads. A missing run differs from a missing projection.
    fn whole_rows(
        &self,
        run_ids: Vec<String>,
        heads: &BTreeMap<String, Head>,
        cooling: &[Cooling],
    ) -> Result<Vec<RunRow>, PortReadError> {
        if run_ids.is_empty() {
            return Ok(Vec::new());
        }
        let listed = self.kept(&KeptAsk::WholeOf(run_ids.clone()))?;
        let listed = listed.unwrap_or_default().into_iter();
        let mut kept: BTreeMap<_, _> = listed.map(|run| (run.run_id, run.kept)).collect();
        let whole = |run_id: String| {
            let kept = kept.remove(&run_id).ok_or(PortReadError::PageChanged)?;
            let read = self.whole_row(&run_id, kept, cooling)?;
            let selected = (&run_id, heads.get(&run_id));
            if selected != (&read.row.run_id, Some(&read.head)) {
                return Err(PortReadError::PageChanged);
            }
            Ok(read.row)
        };
        run_ids.into_iter().map(whole).collect()
    }

    /// `run_id`'s row with its whole values: from what is `kept` of it, from
    /// the store's own fold where it folds, or from its events, which alone
    /// say why a run does not read.
    fn whole_row(
        &self,
        run_id: &str,
        kept: Option<KeptRow>,
        cooling: &[Cooling],
    ) -> Result<VersionedRow, PortReadError> {
        let wrap = |err| self.wrap_store_err(err);
        let kept = match kept {
            Some(KeptRow::Whole(kept)) => Some(*kept),
            Some(KeptRow::Row(_) | KeptRow::Fleet(..) | KeptRow::Head(..)) | None => {
                let folded = self.projections().map(|store| store.catch_up_run(run_id));
                let folded = split_quarantinable(folded.transpose()).map_err(wrap)?;
                folded.ok().flatten().flatten()
            }
        };
        if let Some(kept) = kept {
            let waits = WaitFact::of(kept.head.as_ref());
            let whole = Some(&kept.whole);
            return Ok(VersionedRow {
                row: summary_row(&kept.row, whole, &waits, cooling),
                head: Head::Folded(kept.row.folded),
            });
        }
        let read = self.listed(run_id.to_string(), None)?;
        Ok(VersionedRow::from_log(&read, cooling))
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

/// Distinguish per-run stored-data/corruption errors (surfaced as quarantine
/// rows in `runs`) from backend/transport/security/contention failures (which
/// must abort the command).
pub(crate) fn is_quarantinable_run_error(err: &StoreError) -> bool {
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
#[cfg(test)]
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
    let limit = ask.limit.map_or(PAGE_ROWS, |n| n as usize);
    let request = PageAsk {
        after: ask.after,
        now: ask.now,
        limit,
        keep: &|row| ask.filter.keeps(row),
    };
    let (page, _) = listed_page(backend, &request, every, &cooling)?;
    if every {
        let view = RunsView::of(page.rows.into_iter().map(|(_, row)| row).collect());
        write_runs_view(&view, ask.json, (&label, ask.now), style, out)?;
        return Ok(Exit::Completed.into());
    }
    write_paged_runs(page, limit, &ask, (&label, &hint_target), style, out)?;
    Ok(Exit::Completed.into())
}

struct PageAsk<'a> {
    after: Option<&'a Cursor>,
    now: &'a str,
    limit: usize,
    keep: &'a dyn Fn(&RunRow) -> bool,
}

/// Discard the entire attempt on movement, including the filter, order,
/// lookahead and cursor. A run can also disappear during an event read.
fn listed_page(
    backend: &PortBackend,
    ask: &PageAsk<'_>,
    every: bool,
    cooling: &[Cooling],
) -> Result<(brokkr_view::Page, Option<Cursor>), PortReadError> {
    if backend.projections().is_none() {
        return read_page(backend, ask, every, cooling);
    }
    for _ in 0..PAGE_ATTEMPTS {
        match read_page(backend, ask, every, cooling) {
            Err(
                PortReadError::PageChanged
                | PortReadError::Store(StoreError::RunNotFound(_))
                | PortReadError::PostgresStore {
                    source: StoreError::RunNotFound(_),
                    ..
                },
            ) => {}
            result => return result,
        }
    }
    Err(PortReadError::PageChanged)
}

fn read_page(
    backend: &PortBackend,
    ask: &PageAsk<'_>,
    every: bool,
    cooling: &[Cooling],
) -> Result<(brokkr_view::Page, Option<Cursor>), PortReadError> {
    let found = backend.candidates(every, cooling)?;
    // A single stream supplies one whole row. Bracket that read with
    // matching ID lists so an append need not stop for us to list it.
    // Across multiple streams, matching append-only heads also establish
    // a common instant between passes, including runs outside the page.
    let changed = match (found.read_separately, found.heads.len()) {
        (false, _) => false,
        (true, 1) => backend.list_run_ids()?.iter().ne(found.heads.keys()),
        (true, _) => found.heads != backend.candidates(every, cooling)?.heads,
    };
    if changed {
        return Err(PortReadError::PageChanged);
    }
    let mut all_rows = found.rows;
    all_rows.extend(backend.whole_rows(found.running, &found.heads, cooling)?);
    all_rows.retain(ask.keep);
    all_rows.sort_by(|a, b| b.place().cmp(&a.place()));
    let limit = match every {
        true => all_rows.len(),
        false => ask.limit,
    };
    let (mut page, ahead) = page_rows(&all_rows, ask.after, limit, ask.now);
    // Running rows and stream reads already supplied their whole values.
    let (ids, slots): (Vec<_>, Vec<_>) = page
        .rows
        .iter_mut()
        .filter(|(_, row)| found.brief.contains(&row.run_id))
        .map(|(_, row)| (row.run_id.clone(), row))
        .unzip();
    let whole = backend.whole_rows(ids, &found.heads, cooling)?;
    for (row, read) in slots.into_iter().zip(whole) {
        *row = read;
    }
    Ok((page, ahead))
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
) -> (brokkr_view::Page, Option<Cursor>) {
    let Ok(page) = brokkr_view::window(after, (limit, now), PAGE_ROWS, |section, place, wanted| {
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

pub(crate) use super::doctor::{report_doctor, DoctorTarget};
#[cfg(test)]
pub(super) use super::doctor::{
    report_doctor_at, report_fs_log_and_index_with, report_pg_doctor_on,
};
