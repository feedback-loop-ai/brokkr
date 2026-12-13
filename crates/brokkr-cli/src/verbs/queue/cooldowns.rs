//! `brokkr queue cooldowns` (decision 0131 R5): the provider
//! cool-downs in force now, read from the SQLite journal or through
//! [`CoordinationStore::active_cooldowns`] on a storage backend. A look,
//! so nothing is opened for writing and nothing is created.

use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use anyhow::Result;
use brokkr_core::stamp::write_millis;
use brokkr_store::Cooldown;
use serde::Serialize;
use time::OffsetDateTime;

use super::port::{route, Route};
use super::{admission_target, aligned, paint};
use crate::cli_args::{JournalArgs, QueueCooldownsArgs};
use crate::render::Safe;
use crate::{open_journal, Access};

/// Run `brokkr queue cooldowns`, writing the readout to `out`.
pub(super) fn cooldowns(
    workspace: &Path,
    QueueCooldownsArgs {
        journal,
        backend,
        secrets_file,
        json,
    }: QueueCooldownsArgs,
    out: &mut impl Write,
) -> Result<ExitCode> {
    let now = OffsetDateTime::now_utc();
    let named = route(
        workspace,
        journal.realms.as_deref(),
        backend.store.as_deref(),
        journal.db.clone(),
        secrets_file.as_deref(),
    )?;
    let held = match named {
        Route::Port(coordination) => coordination.cooldowns(&write_millis(now)?)?,
        Route::Journal(db) => journaled(workspace, JournalArgs { db, ..journal }, now)?,
    };
    let rows = held
        .iter()
        .map(CooldownRow::of)
        .collect::<Result<Vec<_>>>()?;
    paint(out, json, &rows, || table(&rows))
}

/// The cool-downs in force at `now` in the SQLite journal `args` resolve.
fn journaled(workspace: &Path, args: JournalArgs, now: OffsetDateTime) -> Result<Vec<Cooldown>> {
    let (db, _) = admission_target(workspace, args)?;
    Ok(open_journal(&db, Access::Read)?.cooldowns_in_force(now)?)
}

/// One cool-down as scripts and the table read it: the one derivation of
/// its facts.
#[derive(Serialize)]
struct CooldownRow<'a> {
    provider: &'a str,
    route: &'a str,
    site: &'a str,
    until: String,
    reason: &'a str,
    retry_after_seconds: Option<u64>,
    rounds: u64,
    recorded_at: String,
    probe: bool,
}

impl<'a> CooldownRow<'a> {
    fn of(held: &'a Cooldown) -> Result<Self> {
        Ok(Self {
            provider: &held.provider,
            route: &held.route,
            site: &held.site,
            until: write_millis(held.until_at)?,
            reason: &held.reason,
            retry_after_seconds: held.retry_after_seconds,
            rounds: held.rounds,
            recorded_at: write_millis(held.recorded_at)?,
            probe: held.probe,
        })
    }
}

/// The cool-downs as an operator reads them: one aligned line each, every
/// cell passed through [`Safe`] because the provider's words are not ours.
fn table(rows: &[CooldownRow<'_>]) -> String {
    if rows.is_empty() {
        return "no provider is cooling\n".to_string();
    }
    let header = ["PROVIDER", "ROUTE", "SITE", "UNTIL", "ROUNDS", "REASON"];
    let mut lines = vec![header.map(Safe::new)];
    for row in rows {
        let cells = [
            row.provider.to_string(),
            row.route.to_string(),
            row.site.to_string(),
            row.until.clone(),
            row.rounds.to_string(),
            row.reason.to_string(),
        ];
        lines.push(cells.map(|cell| Safe::new(&cell)));
    }
    aligned(&lines)
}
