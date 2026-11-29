//! Strictly read-only `brokkr doctor` health reporting for decoupled storage
//! port backends (`fs:<dir>` and `postgres://`).

use std::path::Path;

use brokkr_store::ports::{
    read_verified_log, reject_symlink_path, CoordinationStore, ProjectionParity,
    SqliteCoordinationStore, SqliteProjectionStore, VerifiedRun,
};
use brokkr_store_pg::{PgConfig, PgStore};

use super::read::{FsReadBackend, PortTarget};
use crate::doctor::Report;
use crate::render;

/// Report strictly read-only health for `fs:<dir>` or `postgres://` in
/// `brokkr doctor`. Never creates files or mutates schema.
pub(crate) fn report_doctor(report: &mut Report, target: PortTarget<'_>) {
    let now = crate::now_rfc3339();
    report_doctor_at(report, target, &now);
}

pub(super) fn report_doctor_at(report: &mut Report, target: PortTarget<'_>, now: &str) {
    match target {
        PortTarget::Fs(dir) => report_fs_doctor(report, dir, now),
        PortTarget::Postgres(cfg) => report_pg_doctor(report, cfg, now),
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
    report_fs_queue_doctor(report, &fs.paths.queue, now);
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
        Ok(Some(_)) => report_fs_present_index(report, index_path, fs_hint, verified),
        Err(err) => report.missing(
            "projection index",
            format!("{}: {err}", index_path.display()),
        ),
    }
}

fn report_fs_present_index(
    report: &mut Report,
    index_path: &Path,
    fs_hint: &str,
    verified: Option<&[VerifiedRun]>,
) {
    let Some(verified) = verified else {
        match SqliteProjectionStore::list_run_headers_read_only(index_path) {
            Ok(proj_headers) => report.ok(
                "projection index",
                format!(
                    "{} opens (read-only verified, {} runs)",
                    index_path.display(),
                    proj_headers.len()
                ),
            ),
            Err(err) => report.missing(
                "projection index",
                format!("{}: {err}", index_path.display()),
            ),
        }
        return;
    };
    match SqliteProjectionStore::inspect_projection_parity_read_only(index_path, verified) {
        Ok(parity) => {
            report.ok(
                "projection index",
                format!(
                    "{} opens (read-only verified, {} runs)",
                    index_path.display(),
                    parity.projected_runs
                ),
            );
            report_projection_parity(
                report,
                "projection index",
                &index_path.display().to_string(),
                fs_hint,
                verified.len(),
                parity,
            );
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
    let label = cfg.redacted_url();
    let hint_target = cfg.hint_url();
    let store = match PgStore::connect_read_only(cfg) {
        Ok(store) => store,
        Err(err) => {
            report.missing("database", format!("{label}: {err}"));
            return;
        }
    };
    report_pg_doctor_on(report, &store, &label, &hint_target, now);
}

pub(super) fn report_pg_doctor_on(
    report: &mut Report,
    store: &PgStore,
    label: &str,
    hint_target: &str,
    now: &str,
) {
    let verified = match read_verified_log(store) {
        Ok(verified) => verified,
        Err(err) => {
            report.missing("database", format!("{label}: {err}"));
            return;
        }
    };
    let parity = match store.inspect_projection_parity(&verified) {
        Ok(parity) => parity,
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
    report_projection_parity(
        report,
        "summary",
        label,
        hint_target,
        verified.len(),
        parity,
    );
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
