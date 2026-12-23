//! Strictly read-only `brokkr doctor` health reporting for decoupled storage
//! port backends (`fs:<dir>` and `postgres://`).

use std::path::Path;

use brokkr_store::ports::{
    evaluate_projection_parity, read_verified_log, reject_symlink_path, CoordinationStore,
    ProjectionParity, ProjectionSnapshot, SqliteCoordinationStore, SqliteProjectionStore,
    VerifiedRun,
};
use brokkr_store::StoreError;
use brokkr_store_pg::{PgConfig, PgStore};

use super::read::FsReadBackend;
use super::{connect_pg, pg_label};
use crate::doctor::Report;
use crate::render;

/// Store probes that open their backend.
pub(crate) enum DoctorTarget<'a> {
    Fs(&'a Path),
    Postgres(&'a PgConfig),
}

/// Report strictly read-only health for `fs:<dir>` or `postgres://` in
/// `brokkr doctor`. Never creates files or mutates schema.
pub(crate) fn report_doctor(report: &mut Report, target: DoctorTarget<'_>) {
    let now = crate::now_rfc3339();
    report_doctor_at(report, target, &now);
}

pub(super) fn report_doctor_at(report: &mut Report, target: DoctorTarget<'_>, now: &str) {
    match target {
        DoctorTarget::Fs(dir) => report_fs_doctor(report, dir, now),
        DoctorTarget::Postgres(cfg) => report_pg_doctor(report, cfg, now),
    }
}

fn report_fs_doctor(report: &mut Report, dir: &Path, now: &str) {
    let fs = match FsReadBackend::open_read_only(dir) {
        Ok(fs) => fs,
        Err(err) => {
            report.missing("database", format!("fs:{}: {err}", dir.display()));
            return;
        }
    };
    let fs_label = fs.paths.label();
    let index_path = &fs.paths.index;
    report_fs_log_and_index_with(
        report,
        &fs_label,
        index_path,
        &mut || read_verified_log(&fs.log),
        &mut || match reject_symlink_path(index_path)? {
            None => Ok(None),
            Some(_) => {
                SqliteProjectionStore::read_projection_snapshot_read_only(index_path).map(Some)
            }
        },
    );
    report_fs_queue_doctor(report, &fs.paths.queue, now);
}

pub(super) fn report_fs_log_and_index_with(
    report: &mut Report,
    fs_label: &str,
    index_path: &Path,
    read_log: &mut dyn FnMut() -> Result<Vec<VerifiedRun>, StoreError>,
    read_index: &mut dyn FnMut() -> Result<Option<ProjectionSnapshot>, StoreError>,
) {
    let mut verified = read_log();
    let index_snap = read_index();
    let parity = match (&verified, &index_snap) {
        (Ok(runs), Ok(Some((headers, events)))) => {
            // `read_verified_log` verifies every chain before returning (verified by
            // `ports::tests::coverage_edges::evaluate_projection_parity_rejects_unverified_sequence_bounds`).
            let initial = evaluate_projection_parity(runs, headers, events)
                .expect("verified runs already passed chain verification");
            if initial.orphan_runs > 0 || initial.divergent_runs > 0 {
                // A concurrent writer may have committed new log events and
                // updated `index.db` after our initial log read. Re-read the
                // append-only log once against the same index snapshot so a
                // strictly newer healthy projection is not reported divergent.
                verified = read_log();
                verified.as_ref().ok().map(|fresh| {
                    (
                        fresh.len(),
                        evaluate_projection_parity(fresh, headers, events)
                            .expect("verified runs already passed chain verification"),
                    )
                })
            } else {
                Some((runs.len(), initial))
            }
        }
        _ => None,
    };
    report_fs_log_status(report, fs_label, &verified);
    report_fs_index_outcome(report, index_path, fs_label, index_snap, parity);
}

fn report_fs_log_status(
    report: &mut Report,
    fs_label: &str,
    verified: &Result<Vec<VerifiedRun>, StoreError>,
) {
    match verified {
        Ok(runs) => {
            let events: usize = runs.iter().map(|r| r.events.len()).sum();
            report.ok(
                "database",
                format!(
                    "{fs_label} opens (split event log, {} runs, {} events)",
                    runs.len(),
                    events
                ),
            );
        }
        Err(err) => report.missing("database", format!("{fs_label}: {err}")),
    }
}

fn report_fs_index_outcome(
    report: &mut Report,
    index_path: &Path,
    fs_hint: &str,
    index_snap: Result<Option<ProjectionSnapshot>, StoreError>,
    parity: Option<(usize, ProjectionParity)>,
) {
    match index_snap {
        Ok(None) => report.warn(
            "projection index",
            format!(
                "{} absent (run 'brokkr journal reindex --store {}' to build)",
                index_path.display(),
                render::shell_word(fs_hint)
            ),
        ),
        Ok(Some((headers, _))) => {
            report.ok(
                "projection index",
                format!(
                    "{} opens (read-only verified, {} runs)",
                    index_path.display(),
                    headers.len()
                ),
            );
            if let Some((log_runs, parity)) = parity {
                report_projection_parity(
                    report,
                    "projection index",
                    &index_path.display().to_string(),
                    fs_hint,
                    log_runs,
                    parity,
                );
            }
        }
        Err(err) => report.missing(
            "projection index",
            format!("{}: {err}", index_path.display()),
        ),
    }
}

fn report_fs_queue_doctor(report: &mut Report, queue_path: &Path, now: &str) {
    match reject_symlink_path(queue_path) {
        Ok(None) => {}
        Ok(Some(_)) => {
            match SqliteCoordinationStore::inspect_coordination_read_only(queue_path, now) {
                Ok((queued, cooldowns)) => report.ok(
                    "coordination queue",
                    format!(
                        "{} opens (read-only verified, {queued} queued, {cooldowns} active cooldowns)",
                        queue_path.display()
                    ),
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

fn report_pg_doctor(report: &mut Report, cfg: &PgConfig, now: &str) {
    let store = match connect_pg(cfg, PgStore::connect_read_only) {
        Ok(store) => store,
        Err(err) => {
            report.missing("database", err.to_string());
            return;
        }
    };
    report_pg_doctor_on(report, &store, &pg_label(cfg), &cfg.hint_url(), now);
}

pub(super) fn report_pg_doctor_on(
    report: &mut Report,
    store: &PgStore,
    label: &str,
    hint_target: &str,
    now: &str,
) {
    let (verified, parity_res) = match store.inspect_doctor_snapshot() {
        Ok(snapshot) => snapshot,
        Err(err) => {
            report.missing("database", format!("{label}: {err}"));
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
    match parity_res {
        Ok(parity) => report_projection_parity(
            report,
            "summary",
            label,
            hint_target,
            verified.len(),
            parity,
        ),
        Err(err) => {
            let hint_word = render::shell_word(hint_target);
            report.missing(
                "summary",
                format!("{label}: {err} (run 'brokkr journal reindex --store {hint_word}')"),
            );
        }
    }
    report_pg_coordination_doctor(report, store, label, now);
}

fn report_pg_coordination_doctor(report: &mut Report, store: &PgStore, label: &str, now: &str) {
    let queued = match store.list_queue() {
        Ok(entries) => entries.len(),
        Err(err) => {
            report.missing("coordination queue", format!("{label}: {err}"));
            return;
        }
    };
    match store.active_cooldowns(now) {
        Ok(cooldowns) => report.ok(
            "coordination queue",
            format!(
                "{label} opens (postgres, {queued} queued, {} active cooldowns)",
                cooldowns.len()
            ),
        ),
        Err(err) => report.missing("coordination queue", format!("{label}: {err}")),
    }
}

fn report_projection_parity(
    report: &mut Report,
    section: &str,
    label: &str,
    hint_target: &str,
    log_runs: usize,
    parity: ProjectionParity,
) {
    let hint_word = render::shell_word(hint_target);
    if parity.orphan_runs > 0 || parity.divergent_runs > 0 {
        report.missing(
            section,
            format!(
                "{label}: projection divergence ({} orphan, {} divergent, {} unindexed, {} lagging; run 'brokkr journal reindex --store {hint_word}')",
                parity.orphan_runs,
                parity.divergent_runs,
                parity.unindexed_runs,
                parity.lagging_runs,
            ),
        );
    } else if parity.lagging_runs > 0 {
        report.warn(
            section,
            format!(
                "{label}: projection out of date ({} lagging, {} unindexed; run 'brokkr journal reindex --store {hint_word}')",
                parity.lagging_runs,
                parity.unindexed_runs,
            ),
        );
    } else if parity.unindexed_runs > 0 {
        report.warn(
            section,
            format!(
                "{label}: {} projected runs vs {log_runs} event-log runs (run 'brokkr journal reindex --store {hint_word}')",
                parity.projected_runs,
            ),
        );
    }
}
