//! Strict read-only read-surface adapter (`runs`, `inspect`, `doctor`) for
//! decoupled storage port backends (`fs:<dir>` and `postgres://...`).
//!
//! Every operation here is strictly read-only: no files, directories,
//! `-wal`/`-shm` sidecars, or PostgreSQL DDL/write statements are ever issued.

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{bail, Result};
use brokkr_core::ending::closing;
use brokkr_core::fold::{fold, RunState};
use brokkr_core::EventEnvelope;
use brokkr_store::ports::{
    normalize_storage_path, read_verified_log, reject_symlink_path, CoordinationStore, EventLog,
    FsEventLog, ProjectionStore, SqliteCoordinationStore, SqliteProjectionStore,
};
use brokkr_store::{Cooldown, StoreError};
use brokkr_store_pg::{PgConfig, PgStore};
use brokkr_view::{
    Cooling, Cursor, Paged, Quarantine, Refusal, RunEntry, RunRow, RunView, RunsView, WaitFact,
    Waits,
};

use crate::doctor::Report;
use crate::exit::Exit;
use crate::fleet::{Filter, PAGE_ROWS};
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
/// `BROKKR_STORE_URL` selects `fs:<dir>` or `postgres://...`; returns
/// `Ok(None)` with the resolved optional SQLite `--db` path otherwise.
pub(crate) fn maybe_runs_port(
    store: Option<&str>,
    db: Option<std::path::PathBuf>,
    ask: PortRunsAsk<'_>,
) -> Result<Result<ExitCode, Option<std::path::PathBuf>>> {
    match crate::store_target::StoreTarget::explicit_from_env(store, db.as_deref()) {
        Some(Ok(crate::store_target::StoreTarget::Sqlite(path))) => Ok(Err(Some(path))),
        Some(Ok(crate::store_target::StoreTarget::Fs(dir))) => runs(
            PortTarget::Fs(&dir),
            ask,
            &Style::detect(),
            &mut std::io::stdout().lock(),
        )
        .map(Ok),
        Some(Ok(crate::store_target::StoreTarget::Postgres(cfg))) => runs(
            PortTarget::Postgres(&cfg),
            ask,
            &Style::detect(),
            &mut std::io::stdout().lock(),
        )
        .map(Ok),
        Some(Err(err)) => Err(err.into()),
        None => Ok(Err(db)),
    }
}

struct FsReadBackend {
    paths: FsStorePaths,
    log: FsEventLog,
}

impl FsReadBackend {
    fn open_read_only(dir: &Path) -> Result<Self> {
        let root = normalize_storage_path(dir)?;
        let Some(meta) = reject_symlink_path(&root)? else {
            bail!(
                "store directory does not exist: {}; a read never creates one",
                root.display()
            );
        };
        anyhow::ensure!(
            meta.is_dir(),
            "store path is not a directory: {}",
            root.display()
        );
        let paths = FsStorePaths::of(&root);
        let log = FsEventLog::open_read_only(&paths.runs)?;
        Ok(Self { paths, log })
    }

    fn list_runs(&self) -> Result<Vec<(String, String, String)>> {
        if reject_symlink_path(&self.paths.index)?.is_some() {
            return SqliteProjectionStore::list_runs_read_only(&self.paths.index)
                .map_err(Into::into);
        }
        list_runs_from_log(&self.log)
    }

    fn cooling(&self, now: &str) -> Result<Vec<Cooling>> {
        if reject_symlink_path(&self.paths.queue)?.is_none() {
            return Ok(Vec::new());
        }
        let rows = SqliteCoordinationStore::active_cooldowns_read_only(&self.paths.queue, now)?;
        Ok(cooldowns_to_view(rows))
    }
}

enum PortBackend {
    Fs(FsReadBackend),
    Postgres { store: PgStore, label: String },
}

impl PortBackend {
    fn open_read_only(target: PortTarget<'_>) -> Result<Self> {
        match target {
            PortTarget::Fs(dir) => Ok(Self::Fs(FsReadBackend::open_read_only(dir)?)),
            PortTarget::Postgres(cfg) => {
                let label = cfg.redacted_url();
                let store = PgStore::connect_read_only(cfg)
                    .map_err(|err| anyhow::anyhow!("{label}: {err}"))?;
                Ok(Self::Postgres { store, label })
            }
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Fs(fs) => format!("fs:{}", fs.paths.root.display()),
            Self::Postgres { label, .. } => label.clone(),
        }
    }

    fn list_runs(&self) -> Result<Vec<(String, String, String)>> {
        match self {
            Self::Fs(fs) => fs.list_runs(),
            Self::Postgres { store, label } => {
                store.list_runs().map_err(|err| pg_store_err(label, err))
            }
        }
    }

    fn load_stream(&self, run_id: &str) -> Result<Vec<EventEnvelope>, StoreError> {
        match self {
            Self::Fs(fs) => fs.log.read_stream(run_id, 1),
            Self::Postgres { store, .. } => store.read_stream(run_id, 1),
        }
    }

    fn cooling(&self, now: &str) -> Result<Vec<Cooling>> {
        match self {
            Self::Fs(fs) => fs.cooling(now),
            Self::Postgres { store, label } => store
                .active_cooldowns(now)
                .map(cooldowns_to_view)
                .map_err(|err| pg_store_err(label, err)),
        }
    }
}

fn pg_store_err(label: &str, err: StoreError) -> anyhow::Error {
    anyhow::anyhow!("{label}: {err}")
}

/// Derive `(run_id, feature, created_at)` rows directly from an [`EventLog`]
/// when no projection index is present, preserving strict read-only semantics.
fn list_runs_from_log(log: &dyn EventLog) -> Result<Vec<(String, String, String)>> {
    let mut rows = Vec::new();
    for run_id in log.list_run_ids()? {
        let manifest = log.manifest(&run_id).ok();
        let meta = log.run_metadata(&run_id).ok().flatten();
        let events = log.read_stream(&run_id, 1).unwrap_or_default();
        let (feature, created_at) =
            SqliteProjectionStore::resolve_listing(&events, manifest.as_ref(), meta.as_ref());
        rows.push((created_at.to_string(), run_id, feature.to_string()));
    }
    rows.sort();
    Ok(rows
        .into_iter()
        .map(|(created_at, run_id, feature)| (run_id, feature, created_at))
        .collect())
}

fn cooldowns_to_view(rows: Vec<Cooldown>) -> Vec<Cooling> {
    rows.into_iter()
        .filter_map(|row| {
            let until = brokkr_core::stamp::write_millis(row.until_at).ok()?;
            Some(Cooling {
                provider: row.provider,
                route: row.route,
                until,
            })
        })
        .collect()
}

fn build_run_row(
    backend: &PortBackend,
    (run_id, feature, created_at): &(String, String, String),
    cooling: &[Cooling],
) -> RunRow {
    let (events, state, detail) = match backend.load_stream(run_id) {
        Ok(events) => match fold(&events) {
            Ok(state) => (events, Some(state), None),
            Err(err) => (
                events,
                None,
                Some((Quarantine::DoesNotFold, err.to_string())),
            ),
        },
        Err(err) => (
            Vec::new(),
            None,
            Some((Quarantine::DoesNotLoad, err.to_string())),
        ),
    };
    let residuals = brokkr_view::residual_findings_at(run_id, &events, state.as_ref());
    let ended = state.as_ref().and_then(|s| closing(&events, s));
    let waits = WaitFact::applied(&events, state.as_ref());
    let park_cause = brokkr_core::CauseRead::latest(&events).map(Box::new);
    let refusal = detail.as_ref().map(|(kind, text)| Refusal {
        acknowledgement: None,
        ..kind.in_words(text)
    });
    let entry = RunEntry {
        park_cause,
        run_id,
        feature,
        created_at,
        last_recorded_at: events.last().map(|e| e.recorded_at.as_str()),
        state: state.as_ref(),
        detail: refusal,
        residuals: &residuals,
        closing: ended,
        waits,
    };
    brokkr_view::run_row(&entry, cooling)
}

/// `brokkr runs` over an `fs:<dir>` or `postgres://...` backend.
pub(crate) fn runs(
    target: PortTarget<'_>,
    ask: PortRunsAsk<'_>,
    style: &Style,
    out: &mut dyn Write,
) -> Result<ExitCode> {
    let backend = PortBackend::open_read_only(target)?;
    let label = backend.label();
    let cooling = backend.cooling(ask.now)?;
    let listed = backend.list_runs()?;
    if let Some(run_id) = ask.run {
        let found = listed
            .iter()
            .find(|(id, _, _)| id == run_id)
            .ok_or_else(|| StoreError::RunNotFound(run_id.to_string()))?;
        let view = RunsView::of(vec![build_run_row(&backend, found, &cooling)]);
        write_runs_view(&view, ask.json, (&label, ask.now), style, out)?;
        return Ok(Exit::Completed.into());
    }
    let mut all_rows: Vec<RunRow> = listed
        .iter()
        .map(|row| build_run_row(&backend, row, &cooling))
        .filter(|row| ask.filter.keeps(row))
        .collect();
    all_rows.sort_by(|a, b| b.place().cmp(&a.place()));
    if ask.limit.is_none() && ask.after.is_none() {
        let view = RunsView::of(all_rows);
        write_runs_view(&view, ask.json, (&label, ask.now), style, out)?;
        return Ok(Exit::Completed.into());
    }
    write_paged_runs(&all_rows, &ask, &label, style, out)?;
    Ok(Exit::Completed.into())
}

fn write_paged_runs(
    all_rows: &[RunRow],
    ask: &PortRunsAsk<'_>,
    label: &str,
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
        let store_word = render::shell_word(label);
        let after_word = render::shell_word(&next.to_string());
        let hint = format!(
            "next page  brokkr runs --store {store_word} --limit {limit} --after {after_word}\n"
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

/// Load and fold a single run from an `fs:<dir>` or `postgres://...` backend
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
        .map(|(run_id, _, created_at)| RunRef { run_id, created_at })
        .collect();
    let run_id = selector::resolve(&refs, requested_run)?;
    let events = backend.load_stream(&run_id)?;
    let state = fold(&events)?;
    let cooling = backend.cooling(now)?;
    let waits = Waits::of(&WaitFact::applied(&events, Some(&state)), &cooling);
    let view = RunView::from_events(&events, Some(&state), waits);
    Ok((view, run_id, state, events))
}

/// Report strictly read-only health for `fs:<dir>` or `postgres://...` in
/// `brokkr doctor`. Never creates files or mutates schema.
pub(crate) fn report_doctor(report: &mut Report, target: PortTarget<'_>) {
    match target {
        PortTarget::Fs(dir) => report_fs_doctor(report, dir),
        PortTarget::Postgres(cfg) => report_pg_doctor(report, cfg),
    }
}

fn report_fs_doctor(report: &mut Report, dir: &Path) {
    let fs = match FsReadBackend::open_read_only(dir) {
        Ok(fs) => fs,
        Err(err) => {
            report.missing("database", format!("fs:{}: {err}", dir.display()));
            return;
        }
    };
    match read_verified_log(&fs.log) {
        Ok(verified) => {
            let events: usize = verified.iter().map(|r| r.events.len()).sum();
            report.ok(
                "database",
                format!(
                    "fs:{} opens (split event log, {} runs, {} events)",
                    fs.paths.root.display(),
                    verified.len(),
                    events
                ),
            );
        }
        Err(err) => report.missing("database", format!("fs:{}: {err}", fs.paths.root.display())),
    }
    report_fs_optional_db(report, "projection index", &fs.paths.index, true, &|p| {
        SqliteProjectionStore::inspect_read_only(p)
    });
    report_fs_optional_db(report, "coordination queue", &fs.paths.queue, false, &|p| {
        SqliteCoordinationStore::inspect_read_only(p)
    });
}

fn report_fs_optional_db(
    report: &mut Report,
    label: &str,
    path: &Path,
    warn_if_absent: bool,
    inspect: &dyn Fn(&Path) -> Result<(), StoreError>,
) {
    match reject_symlink_path(path) {
        Ok(None) if warn_if_absent => report.warn(
            label,
            format!(
                "{} absent (run 'brokkr journal reindex' to build)",
                path.display()
            ),
        ),
        Ok(None) => {}
        Ok(Some(_)) => match inspect(path) {
            Ok(()) => report.ok(
                label,
                format!("{} opens (read-only verified)", path.display()),
            ),
            Err(err) => report.missing(label, format!("{}: {err}", path.display())),
        },
        Err(err) => report.missing(label, format!("{}: {err}", path.display())),
    }
}

fn report_pg_doctor(report: &mut Report, cfg: &PgConfig) {
    let label = cfg.redacted_url();
    let store = match PgStore::connect_read_only(cfg) {
        Ok(store) => store,
        Err(err) => {
            report.missing("database", format!("{label}: {err}"));
            return;
        }
    };
    report_pg_doctor_on(report, &store, &label);
}

pub(super) fn report_pg_doctor_on(report: &mut Report, store: &PgStore, label: &str) {
    let log_ids = match store.list_run_ids() {
        Ok(ids) => ids,
        Err(err) => {
            report.missing("database", format!("{label}: {err}"));
            return;
        }
    };
    let proj_runs = match store.list_runs() {
        Ok(runs) => runs,
        Err(err) => {
            report.missing("summary", format!("{label}: {err}"));
            return;
        }
    };
    report.ok(
        "database",
        format!("{label} opens (postgres, {} runs)", log_ids.len()),
    );
    if proj_runs.len() != log_ids.len() {
        report.warn(
            "summary",
            format!(
                "{label}: {} projected runs vs {} event-log runs (run 'brokkr journal reindex --store {label}')",
                proj_runs.len(),
                log_ids.len()
            ),
        );
    }
}
