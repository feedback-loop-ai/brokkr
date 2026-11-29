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
use brokkr_core::ending::closing;
use brokkr_core::fold::{fold, RunState};
use brokkr_core::EventEnvelope;
use brokkr_store::ports::{
    normalize_storage_path, reject_symlink_path, CoordinationStore, EventLog, FsEventLog,
    SqliteCoordinationStore, SqliteProjectionStore, StoredProjectionRun,
};
use brokkr_store::StoreError;
use brokkr_store_pg::{PgConfig, PgError, PgStore};
use brokkr_view::{
    Cooling, Cursor, Paged, Quarantine, Refusal, RunEntry, RunRow, RunView, RunsView, WaitFact,
    Waits,
};
use thiserror::Error;

use crate::exit::Exit;
use crate::fleet::{cooling_rows, Filter, PAGE_ROWS};
use crate::render::{self, Style};
use crate::selector::{self, RunRef};
use crate::store_target::FsStorePaths;

/// Non-SQLite backend target routed through decoupled storage ports.
pub(crate) enum PortTarget<'a> {
    Fs(&'a Path),
    Postgres(&'a PgConfig),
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
    (store, db): (Option<&str>, Option<std::path::PathBuf>),
    ask: PortRunsAsk<'_>,
) -> Result<Result<ExitCode, Option<std::path::PathBuf>>> {
    match crate::store_target::StoreTarget::explicit_from_env(
        store,
        db.as_deref(),
        realms.is_some(),
    ) {
        Some(Ok(crate::store_target::StoreTarget::Sqlite(path))) => Ok(Err(Some(path))),
        Some(Ok(crate::store_target::StoreTarget::Fs(dir))) => {
            crate::validate_realms(workspace, realms)?;
            runs(
                PortTarget::Fs(&dir),
                ask,
                &Style::detect(),
                &mut std::io::stdout().lock(),
            )
            .map(Ok)
        }
        Some(Ok(crate::store_target::StoreTarget::Postgres(cfg))) => {
            crate::validate_realms(workspace, realms)?;
            runs(
                PortTarget::Postgres(&cfg),
                ask,
                &Style::detect(),
                &mut std::io::stdout().lock(),
            )
            .map(Ok)
        }
        Some(Err(err)) => Err(err.into()),
        None => Ok(Err(db)),
    }
}

/// Typed refusal returned by read-only port backend adapters (`fs:<dir>` and
/// `postgres://`), preserving underlying [`PgError`] and [`StoreError`] sources
/// (decision 0071 ruling 8).
#[derive(Debug, Error)]
pub(crate) enum PortReadError {
    #[error("store directory does not exist: {}; a read never creates one", .0.display())]
    StoreDirMissing(PathBuf),
    #[error("store path is not a directory: {}", .0.display())]
    StorePathNotDirectory(PathBuf),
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
    projected_pos: Option<usize>,
    events: Vec<EventEnvelope>,
    load_error: Option<StoreError>,
}

pub(super) struct FsReadBackend {
    pub(super) paths: FsStorePaths,
    pub(super) log: FsEventLog,
}

impl FsReadBackend {
    pub(super) fn open_read_only(dir: &Path) -> Result<Self, PortReadError> {
        let root = normalize_storage_path(dir)?;
        let Some(meta) = reject_symlink_path(&root)? else {
            return Err(PortReadError::StoreDirMissing(root));
        };
        if !meta.is_dir() {
            return Err(PortReadError::StorePathNotDirectory(root));
        }
        let paths = FsStorePaths::of(&root);
        let log = FsEventLog::open_read_only(&paths.runs)?;
        Ok(Self { paths, log })
    }

    fn list_runs(&self) -> Result<Vec<ListedPortRun>, PortReadError> {
        let projected = if reject_symlink_path(&self.paths.index)?.is_some() {
            match SqliteProjectionStore::list_run_headers_read_only(&self.paths.index) {
                Ok(headers) => headers,
                Err(StoreError::DivergentEventLog { .. }) => Vec::new(),
                Err(err) => return Err(err.into()),
            }
        } else {
            Vec::new()
        };
        let run_ids = self.log.list_run_dirs()?;
        Ok(reconcile_runs(
            &self.log,
            run_ids,
            projected,
            OrderPolicy::PreserveSplitOrder,
        ))
    }

    fn cooling(&self, now: &str) -> Result<Vec<Cooling>, PortReadError> {
        if reject_symlink_path(&self.paths.queue)?.is_none() {
            return Ok(Vec::new());
        }
        let rows = SqliteCoordinationStore::active_cooldowns_read_only(&self.paths.queue, now)?;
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
}

impl PortBackend {
    fn open_read_only(target: PortTarget<'_>) -> Result<Self, PortReadError> {
        match target {
            PortTarget::Fs(dir) => Ok(Self::Fs(FsReadBackend::open_read_only(dir)?)),
            PortTarget::Postgres(cfg) => {
                let label = cfg.redacted_url();
                let hint_target = cfg.hint_url();
                let store = PgStore::connect_read_only(cfg).map_err(|source| {
                    PortReadError::PostgresConnect {
                        target: label.clone(),
                        source,
                    }
                })?;
                Ok(Self::Postgres {
                    store,
                    label,
                    hint_target,
                })
            }
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Fs(fs) => format!("fs:{}", fs.paths.root.display()),
            Self::Postgres { label, .. } => label.clone(),
        }
    }

    fn hint_target(&self) -> String {
        match self {
            Self::Fs(fs) => format!("fs:{}", fs.paths.root.display()),
            Self::Postgres { hint_target, .. } => hint_target.clone(),
        }
    }

    fn wrap_store_err(&self, source: StoreError) -> PortReadError {
        match self {
            Self::Fs(_) => PortReadError::Store(source),
            Self::Postgres { label, .. } => PortReadError::PostgresStore {
                target: label.clone(),
                source,
            },
        }
    }

    fn list_runs(&self) -> Result<Vec<ListedPortRun>, PortReadError> {
        match self {
            Self::Fs(fs) => fs.list_runs(),
            Self::Postgres { store, .. } => {
                pg_list_runs(store).map_err(|err| self.wrap_store_err(err))
            }
        }
    }

    fn cooling(&self, now: &str) -> Result<Vec<Cooling>, PortReadError> {
        match self {
            Self::Fs(fs) => fs.cooling(now),
            Self::Postgres { store, .. } => store
                .active_cooldowns(now)
                .map(cooling_rows)
                .map_err(|err| self.wrap_store_err(err)),
        }
    }
}

fn pg_list_runs(store: &PgStore) -> Result<Vec<ListedPortRun>, StoreError> {
    let run_ids = store.list_run_ids()?;
    Ok(reconcile_runs(
        store,
        run_ids,
        Vec::new(),
        OrderPolicy::RunIdTieBreak,
    ))
}

fn clear_incomplete_projected_groups(rows: &mut [ListedPortRun]) {
    let incomplete: BTreeSet<(String, Option<u64>)> = rows
        .iter()
        .filter(|row| row.projected_pos.is_none())
        .map(|row| (row.created_at.clone(), row.list_order))
        .collect();
    for row in rows.iter_mut() {
        if row.projected_pos.is_some()
            && incomplete.contains(&(row.created_at.clone(), row.list_order))
        {
            row.projected_pos = None;
        }
    }
}

/// Reconcile authoritative event-log runs against optional projection ordering,
/// always validating manifests, metadata, and streams against [`EventLog`] so
/// stale projected headers or corrupt files are never silently trusted, while
/// preserving split SQLite / `metadata.list_order` tie-break order on `fs:<dir>`
/// (decision 0128 R4) and deterministic `run_id` tie-break on `postgres://` (R5).
fn reconcile_runs(
    log: &dyn EventLog,
    run_ids: Vec<String>,
    projected: Vec<(String, StoredProjectionRun)>,
    order_policy: OrderPolicy,
) -> Vec<ListedPortRun> {
    let projected_info: BTreeMap<String, (usize, String)> = projected
        .into_iter()
        .enumerate()
        .map(|(pos, (id, hdr))| (id, (pos, hdr.created_at)))
        .collect();
    let mut rows: Vec<ListedPortRun> = run_ids
        .into_iter()
        .map(|run_id| {
            let proj = projected_info.get(&run_id);
            listed_from_log(log, run_id, proj)
        })
        .collect();
    if matches!(order_policy, OrderPolicy::PreserveSplitOrder) {
        clear_incomplete_projected_groups(&mut rows);
    }
    rows.sort_by(|a, b| match order_policy {
        OrderPolicy::PreserveSplitOrder => a
            .created_at
            .cmp(&b.created_at)
            .then_with(|| {
                (a.list_order.is_none(), a.list_order).cmp(&(b.list_order.is_none(), b.list_order))
            })
            .then_with(|| a.projected_pos.cmp(&b.projected_pos))
            .then_with(|| a.run_id.cmp(&b.run_id)),
        OrderPolicy::RunIdTieBreak => a
            .created_at
            .cmp(&b.created_at)
            .then_with(|| a.run_id.cmp(&b.run_id)),
    });
    rows
}

fn listed_from_log(
    log: &dyn EventLog,
    run_id: String,
    proj: Option<&(usize, String)>,
) -> ListedPortRun {
    let manifest = log.manifest(&run_id);
    let meta = log.run_metadata(&run_id);
    let events = log.read_stream(&run_id, 1);
    let meta_ref = meta.as_ref().ok().and_then(Option::as_ref);
    let list_order = meta_ref.and_then(|m| m.list_order);
    let (feature, created_at) = SqliteProjectionStore::resolve_listing(
        events.as_deref().unwrap_or(&[]),
        manifest.as_ref().ok(),
        meta_ref,
    );
    let feature = feature.to_string();
    let created_at = created_at.to_string();
    let projected_pos = proj
        .filter(|(_, proj_created)| proj_created.as_str() == created_at.as_str())
        .map(|(pos, _)| *pos);
    let (events, load_error) = match (manifest, meta, events) {
        (Ok(_), Ok(_), Ok(evs)) => (evs, None),
        (Err(err), _, _) | (_, Err(err), _) | (_, _, Err(err)) => (Vec::new(), Some(err)),
    };
    ListedPortRun {
        run_id,
        feature,
        created_at,
        list_order,
        projected_pos,
        events,
        load_error,
    }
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
    let entry = RunEntry {
        park_cause,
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
        label: cfg.redacted_url(),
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
    let listed = backend.list_runs()?;
    let cooling = backend.cooling(ask.now)?;
    if let Some(run_id) = ask.run {
        let found = listed
            .iter()
            .find(|item| item.run_id == run_id)
            .ok_or_else(|| backend.wrap_store_err(StoreError::RunNotFound(run_id.to_string())))?;
        let view = RunsView::of(vec![build_run_row(found, &cooling)]);
        write_runs_view(&view, ask.json, (&label, ask.now), style, out)?;
        return Ok(Exit::Completed.into());
    }
    let mut all_rows: Vec<RunRow> = listed
        .iter()
        .map(|row| build_run_row(row, &cooling))
        .filter(|row| ask.filter.keeps(row))
        .collect();
    all_rows.sort_by(|a, b| b.place().cmp(&a.place()));
    if ask.limit.is_none() && ask.after.is_none() {
        let ordered = page_rows(&all_rows, None, all_rows.len(), ask.now);
        let view = RunsView::of(ordered.rows.into_iter().map(|(_, row)| row).collect());
        write_runs_view(&view, ask.json, (&label, ask.now), style, out)?;
        return Ok(Exit::Completed.into());
    }
    write_paged_runs(&all_rows, &ask, (&label, &hint_target), style, out)?;
    Ok(Exit::Completed.into())
}

fn write_paged_runs(
    all_rows: &[RunRow],
    ask: &PortRunsAsk<'_>,
    (label, hint_target): (&str, &str),
    style: &Style,
    out: &mut dyn Write,
) -> Result<()> {
    let limit = ask.limit.map_or(PAGE_ROWS, |n| n as usize);
    let page = page_rows(all_rows, ask.after, limit, ask.now);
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

/// Load and fold a single run from an `fs:<dir>` or `postgres://` backend
/// for `brokkr runs inspect`.
pub(crate) fn inspect_load(
    target: PortTarget<'_>,
    requested_run: &str,
    now: &str,
) -> Result<(RunView, String, RunState, Vec<EventEnvelope>)> {
    let backend = PortBackend::open_read_only(target)?;
    let listed = backend.list_runs()?;
    let refs: Vec<RunRef<'_>> = listed
        .iter()
        .map(|item| RunRef {
            run_id: &item.run_id,
            created_at: &item.created_at,
        })
        .collect();
    let run_id = selector::resolve(&refs, requested_run)?;
    // `selector::resolve` always returns an ID present in `refs` (verified by
    // `store_target::read_tests::fs_read_surfaces_with_index_queue_paging_and_inspect`).
    let matched = listed
        .into_iter()
        .find(|item| item.run_id == run_id)
        .expect("resolved run_id exists in listed runs");
    if let Some(err) = matched.load_error {
        return Err(backend.wrap_store_err(err).into());
    }
    let events = matched.events;
    let state = fold(&events)?;
    let cooling = backend.cooling(now)?;
    let waits = Waits::of(&WaitFact::applied(&events, Some(&state)), &cooling);
    let view = RunView::from_events(&events, Some(&state), waits);
    Ok((view, run_id, state, events))
}

pub(crate) use super::doctor::report_doctor;
#[cfg(test)]
pub(super) use super::doctor::{report_doctor_at, report_pg_doctor_on};
