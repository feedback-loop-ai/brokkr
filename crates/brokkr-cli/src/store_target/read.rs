//! Strict read-only read-surface adapter (`runs`, `inspect`, `doctor`) for
//! decoupled storage port backends (`fs:<dir>` and `postgres://`).
//!
//! Every operation here is strictly read-only: no files, directories,
//! `-wal`/`-shm` sidecars, or PostgreSQL DDL/write statements are ever issued.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use anyhow::{bail, Result};
use brokkr_core::ending::closing;
use brokkr_core::fold::{fold, RunState};
use brokkr_core::EventEnvelope;
use brokkr_store::ports::{
    normalize_storage_path, read_verified_log, reject_symlink_path, CoordinationStore, EventLog,
    FsEventLog, ProjectionStore, SqliteCoordinationStore, SqliteProjectionStore, VerifiedRun,
};
use brokkr_store::StoreError;
use brokkr_store_pg::{PgConfig, PgStore};
use brokkr_view::{
    Cooling, Cursor, Paged, Quarantine, Refusal, RunEntry, RunRow, RunView, RunsView, WaitFact,
    Waits,
};

use crate::doctor::Report;
use crate::exit::Exit;
use crate::fleet::{cooling_rows, Filter, PAGE_ROWS};
use crate::render::{self, Style};
use crate::selector::{self, RunRef};
use crate::store_target::FsStorePaths;

/// Fixed RFC3339 probe timestamp used by strictly read-only coordination
/// health checks in `brokkr doctor`.
const DOCTOR_PROBE_CLOCK: &str = "1970-01-01T00:00:00Z";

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

struct ListedPortRun {
    run_id: String,
    feature: String,
    created_at: String,
    events: Option<Vec<EventEnvelope>>,
    load_error: Option<StoreError>,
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

    fn list_runs(&self) -> Result<Vec<ListedPortRun>> {
        let projected = if reject_symlink_path(&self.paths.index)?.is_some() {
            SqliteProjectionStore::list_runs_read_only(&self.paths.index)?
        } else {
            Vec::new()
        };
        reconcile_runs(&self.log, projected).map_err(Into::into)
    }

    fn cooling(&self, now: &str) -> Result<Vec<Cooling>> {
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
    fn open_read_only(target: PortTarget<'_>) -> Result<Self> {
        match target {
            PortTarget::Fs(dir) => Ok(Self::Fs(FsReadBackend::open_read_only(dir)?)),
            PortTarget::Postgres(cfg) => {
                let label = cfg.redacted_url();
                let hint_target = cfg.hint_url();
                let store = PgStore::connect_read_only(cfg)
                    .map_err(|err| anyhow::anyhow!("{label}: {err}"))?;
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

    fn list_runs(&self) -> Result<Vec<ListedPortRun>> {
        match self {
            Self::Fs(fs) => fs.list_runs(),
            Self::Postgres { store, label, .. } => {
                pg_list_runs(store).map_err(|err| pg_store_err(label, err))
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
            Self::Postgres { store, label, .. } => store
                .active_cooldowns(now)
                .map(cooling_rows)
                .map_err(|err| pg_store_err(label, err)),
        }
    }
}

fn pg_list_runs(store: &PgStore) -> Result<Vec<ListedPortRun>, StoreError> {
    let projected = store.list_runs()?;
    reconcile_runs(store, projected)
}

fn pg_store_err(label: &str, err: StoreError) -> anyhow::Error {
    anyhow::anyhow!("{label}: {err}")
}

/// Reconcile authoritative [`EventLog::list_run_ids`] membership with optional
/// projected headers so unstarted or newly committed runs absent from the
/// projection index are never hidden, and manifest/metadata/stream load errors
/// are preserved rather than silently dropped.
fn reconcile_runs(
    log: &dyn EventLog,
    projected: Vec<(String, String, String)>,
) -> Result<Vec<ListedPortRun>, StoreError> {
    let mut indexed: BTreeMap<String, (String, String)> = projected
        .into_iter()
        .map(|(id, feature, created_at)| (id, (feature, created_at)))
        .collect();
    let mut rows = Vec::new();
    for run_id in log.list_run_ids()? {
        if let Some((feature, created_at)) = indexed.remove(&run_id) {
            rows.push(ListedPortRun {
                run_id,
                feature,
                created_at,
                events: None,
                load_error: None,
            });
        } else {
            rows.push(listed_from_log(log, run_id));
        }
    }
    rows.sort_by(|a, b| {
        a.created_at
            .cmp(&b.created_at)
            .then_with(|| a.run_id.cmp(&b.run_id))
    });
    Ok(rows)
}

fn listed_from_log(log: &dyn EventLog, run_id: String) -> ListedPortRun {
    let manifest = log.manifest(&run_id);
    let meta = log.run_metadata(&run_id);
    let events = log.read_stream(&run_id, 1);
    let (feature, created_at) = SqliteProjectionStore::resolve_listing(
        events.as_deref().unwrap_or(&[]),
        manifest.as_ref().ok(),
        meta.as_ref().ok().and_then(Option::as_ref),
    );
    let feature = feature.to_string();
    let created_at = created_at.to_string();
    let (events, load_error) = match (manifest, meta, events) {
        (Ok(_), Ok(_), Ok(evs)) => (Some(evs), None),
        (Err(err), _, _) | (_, Err(err), _) | (_, _, Err(err)) => (None, Some(err)),
    };
    ListedPortRun {
        run_id,
        feature,
        created_at,
        events,
        load_error,
    }
}

fn load_listed_events<'a>(
    backend: &PortBackend,
    listed: &'a ListedPortRun,
) -> Result<Cow<'a, [EventEnvelope]>, String> {
    if let Some(err) = &listed.load_error {
        return Err(err.to_string());
    }
    match &listed.events {
        Some(events) => Ok(Cow::Borrowed(events.as_slice())),
        None => backend
            .load_stream(&listed.run_id)
            .map(Cow::Owned)
            .map_err(|err| err.to_string()),
    }
}

fn build_run_row(backend: &PortBackend, listed: &ListedPortRun, cooling: &[Cooling]) -> RunRow {
    let (events, state, detail) = match load_listed_events(backend, listed) {
        Ok(events) => match fold(&events) {
            Ok(state) => (events, Some(state), None),
            Err(err) => (
                events,
                None,
                Some((Quarantine::DoesNotFold, err.to_string())),
            ),
        },
        Err(err) => (
            Cow::Borrowed(&[][..]),
            None,
            Some((Quarantine::DoesNotLoad, err)),
        ),
    };
    let residuals = brokkr_view::residual_findings_at(&listed.run_id, &events, state.as_ref());
    let ended = state.as_ref().and_then(|s| closing(&events, s));
    let waits = WaitFact::applied(&events, state.as_ref());
    let park_cause = brokkr_core::CauseRead::latest(&events).map(Box::new);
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
    let label = backend.label();
    let hint_target = backend.hint_target();
    let cooling = backend.cooling(ask.now)?;
    let listed = backend.list_runs()?;
    if let Some(run_id) = ask.run {
        let found = listed
            .iter()
            .find(|item| item.run_id == run_id)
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
        return Err(err.into());
    }
    let events = match matched.events {
        Some(events) => events,
        None => backend.load_stream(&run_id)?,
    };
    let state = fold(&events)?;
    let cooling = backend.cooling(now)?;
    let waits = Waits::of(&WaitFact::applied(&events, Some(&state)), &cooling);
    let view = RunView::from_events(&events, Some(&state), waits);
    Ok((view, run_id, state, events))
}

/// Report strictly read-only health for `fs:<dir>` or `postgres://` in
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
    let fs_label = format!("fs:{}", fs.paths.root.display());
    let verified = match read_verified_log(&fs.log) {
        Ok(verified) => {
            let events: usize = verified.iter().map(|r| r.events.len()).sum();
            report.ok(
                "database",
                format!(
                    "{fs_label} opens (split event log, {} runs, {} events)",
                    verified.len(),
                    events
                ),
            );
            Some(verified)
        }
        Err(err) => {
            report.missing("database", format!("{fs_label}: {err}"));
            None
        }
    };
    report_fs_index_doctor(report, &fs.paths.index, &fs_label, verified.as_deref());
    report_fs_queue_doctor(report, &fs.paths.queue);
}

fn report_fs_index_doctor(
    report: &mut Report,
    index_path: &Path,
    fs_hint: &str,
    verified: Option<&[VerifiedRun]>,
) {
    match reject_symlink_path(index_path) {
        Ok(None) => report.warn(
            "projection index",
            format!(
                "{} absent (run 'brokkr journal reindex --store {}' to build)",
                index_path.display(),
                render::shell_word(fs_hint)
            ),
        ),
        Ok(Some(_)) => match SqliteProjectionStore::list_runs_read_only(index_path) {
            Ok(proj_runs) => {
                report.ok(
                    "projection index",
                    format!(
                        "{} opens (read-only verified, {} runs)",
                        index_path.display(),
                        proj_runs.len()
                    ),
                );
                if let Some(verified) = verified {
                    report_projection_membership(
                        report,
                        "projection index",
                        &index_path.display().to_string(),
                        fs_hint,
                        verified,
                        &proj_runs,
                    );
                }
            }
            Err(err) => report.missing(
                "projection index",
                format!("{}: {err}", index_path.display()),
            ),
        },
        Err(err) => report.missing(
            "projection index",
            format!("{}: {err}", index_path.display()),
        ),
    }
}

fn report_fs_queue_doctor(report: &mut Report, queue_path: &Path) {
    match reject_symlink_path(queue_path) {
        Ok(None) => {}
        Ok(Some(_)) => {
            match SqliteCoordinationStore::active_cooldowns_read_only(
                queue_path,
                DOCTOR_PROBE_CLOCK,
            ) {
                Ok(_) => report.ok(
                    "coordination queue",
                    format!("{} opens (read-only verified)", queue_path.display()),
                ),
                Err(err) => report.missing(
                    "coordination queue",
                    format!("{}: {err}", queue_path.display()),
                ),
            }
        }
        Err(err) => report.missing(
            "coordination queue",
            format!("{}: {err}", queue_path.display()),
        ),
    }
}

fn report_pg_doctor(report: &mut Report, cfg: &PgConfig) {
    let label = cfg.redacted_url();
    let hint_target = cfg.hint_url();
    let store = match PgStore::connect_read_only(cfg) {
        Ok(store) => store,
        Err(err) => {
            report.missing("database", format!("{label}: {err}"));
            return;
        }
    };
    report_pg_doctor_on(report, &store, &label, &hint_target);
}

pub(super) fn report_pg_doctor_on(
    report: &mut Report,
    store: &PgStore,
    label: &str,
    hint_target: &str,
) {
    let verified = match read_verified_log(store) {
        Ok(verified) => verified,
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
    let events: usize = verified.iter().map(|r| r.events.len()).sum();
    report.ok(
        "database",
        format!(
            "{label} opens (postgres, {} runs, {} events)",
            verified.len(),
            events
        ),
    );
    report_projection_membership(report, "summary", label, hint_target, &verified, &proj_runs);
}

fn report_projection_membership(
    report: &mut Report,
    section: &str,
    label: &str,
    hint_target: &str,
    verified: &[VerifiedRun],
    proj_runs: &[(String, String, String)],
) {
    let log_ids: BTreeSet<&str> = verified.iter().map(|r| r.run_id.as_str()).collect();
    let proj_ids: BTreeSet<&str> = proj_runs.iter().map(|(id, _, _)| id.as_str()).collect();
    let orphan_count = proj_ids.difference(&log_ids).count();
    let missing_count = log_ids.difference(&proj_ids).count();
    let hint_word = render::shell_word(hint_target);
    if orphan_count > 0 {
        report.missing(
            section,
            format!(
                "{label}: projection mismatch ({orphan_count} orphan, {missing_count} unindexed; run 'brokkr journal reindex --store {hint_word}')"
            ),
        );
    } else if missing_count > 0 {
        report.warn(
            section,
            format!(
                "{label}: {} projected runs vs {} event-log runs (run 'brokkr journal reindex --store {hint_word}')",
                proj_runs.len(),
                verified.len()
            ),
        );
    }
}
