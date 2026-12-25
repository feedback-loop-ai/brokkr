//! `brokkr queue` (decision 0068 ruling 1): the dispatcher's queue in the
//! journal's own database. `add` queues the launch `brokkr run` would make
//! with the same arguments; `move`, `hold`, `release`, `repin` and `drop`
//! change an entry, and `merged` records that its work merged, each
//! journaled with its reason; `list` reads it, with
//! admission's verdict on each entry that waits, and `judge` shows the
//! same once it has latched the realm drift admission finds. `list`,
//! `judge` and `move` cover the active realm's queue unless told
//! otherwise ([`scope`], decision 0152 ruling 7). Nothing here
//! starts a run.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use anyhow::{Context, Result};
use brokkr_runtime::admission::{
    self, AdmissionStanding, Host, Judged, Machine, Reason, Sized, Verdict,
};
use brokkr_runtime::launch::{BundleSource, QueuedLaunch};
use brokkr_store::{Attribution, EntryState, NewEntry, QueueCommand, Wait};
use serde::Serialize;

use self::port::{journal_only, route, Route};
use self::scope::RealmScope;
use super::delivery::{new_run, operator_name};
use crate::cli_args::{
    JournalArgs, LaunchArgs, QueueAddArgs, QueueCmd, QueueEntryArgs, QueueEntryCore,
    QueueJudgeArgs, QueueListArgs, QueueMoveArgs, QueueRepinArgs, QueueShowArgs,
};
use crate::render::Safe;
use crate::store_target::StoreTarget;
use crate::{open_journal, Access, Exit, Invocation};

mod cooldowns;
mod port;
mod scope;

/// Run one queue command.
pub(crate) fn queue(workspace: &Path, command: QueueCmd) -> Result<ExitCode> {
    let out = &mut std::io::stdout();
    match command {
        QueueCmd::Add(args) => add(workspace, *args),
        QueueCmd::List(args) => list(workspace, args, out, &mut std::io::stderr()),
        QueueCmd::Cooldowns(args) => cooldowns::cooldowns(workspace, args, out),
        QueueCmd::Judge(args) => judge(workspace, args, out, &mut std::io::stderr()),
        QueueCmd::Move(args) => move_within(workspace, args, &mut std::io::stderr()),
        QueueCmd::Hold(args) => change(workspace, args, QueueCommand::Hold, &mut std::io::stderr()),
        QueueCmd::Release(args) => change(
            workspace,
            args,
            QueueCommand::Release,
            &mut std::io::stderr(),
        ),
        QueueCmd::Repin(args) => repin(workspace, args, &mut std::io::stderr()),
        QueueCmd::Drop(args) => change(workspace, args, QueueCommand::Drop, &mut std::io::stderr()),
        QueueCmd::Merged(args) => change(
            workspace,
            args,
            QueueCommand::Merged,
            &mut std::io::stderr(),
        ),
    }
}

/// `brokkr queue add`: the launch, encoded, last among the entries of its
/// own priority in the journal the launch would write, or, under `--store
/// fs:<dir>` or `postgres://…`, in that backend's coordination store. The
/// entry is launched from wherever the
/// dispatcher stands, so it names its workspace absolutely, and every path
/// it holds is anchored to that workspace ([`QueuedLaunch::of`]).
fn add(
    workspace: &Path,
    QueueAddArgs {
        launch,
        priority,
        after,
        base,
        reason,
        backend,
    }: QueueAddArgs,
) -> Result<ExitCode> {
    let route = route(
        workspace,
        launch.realms.as_deref(),
        backend.store.as_deref(),
        launch.db.clone(),
        launch.delivery.secrets_file.as_deref(),
    )?;
    let workspace = std::path::absolute(workspace)?;
    let (launch, coordination) = match route {
        Route::Journal(db) => (LaunchArgs { db, ..launch }, None),
        Route::Port(coordination) => (launch, Some(coordination)),
    };
    let (request, new) = new_run(&workspace, launch)?;
    let build_payload = |pg: Option<(&brokkr_store_pg::PgStore, &str)>| -> Result<String> {
        // Resolve the active realm once for both payload pinning and base
        // commit resolution so a concurrent worktree removal cannot pair one
        // realm's default branch with another realm's pin (decision 0138).
        let queued = match pg {
            Some((pg_store, label)) => {
                QueuedLaunch::of_with(&request, &new, label, None, |path| {
                    pg_store.worktree_by_path(path)
                })?
            }
            None => QueuedLaunch::of(&request, &new)?,
        };
        let resolved_base =
            resolve_add_base(&workspace, &request, &new, &queued.map, base.as_deref())?;
        Ok(queued.with_base(resolved_base).encode()?)
    };
    let id = match coordination {
        Some(coordination) => {
            let id = coordination.enqueue_built(
                priority,
                &after,
                &crate::now_rfc3339(),
                build_payload,
            )?;
            eprintln!(
                "{}: --reason is not journaled on this store backend (decision 0131 R5)",
                coordination.label()
            );
            id
        }
        None => {
            let payload = build_payload(None)?;
            let entry = NewEntry {
                payload: &payload,
                priority,
                waits: &after,
            };
            let mut store = open_journal(&request.journal, Access::Append)?;
            attributed(&reason, |by| store.queue_add(entry, by))?
        }
    };
    eprintln!("queued entry {id}");
    Ok(Exit::Completed.into())
}

/// Resolve the base commit recorded on a queued entry (decision 0138 ruling 3)
/// using the single realm snapshot already pinned into `queued_map`.
fn resolve_add_base(
    workspace: &Path,
    request: &brokkr_runtime::launch::LaunchRequest,
    new: &brokkr_runtime::launch::NewRun,
    queued_map: &brokkr_runtime::launch::MapSource,
    base: Option<&str>,
) -> Result<Option<brokkr_core::worktree::CommitOid>> {
    use brokkr_runtime::launch::{MapSource, RunMap};
    let operated = workspace.join(request.repo.as_deref().unwrap_or(&request.workspace));
    let world = match &new.map {
        RunMap::Ambient(world) | RunMap::Named(world) => Some(world),
        RunMap::Unmapped => None,
    };
    let held = match queued_map {
        MapSource::Ambient(held) | MapSource::Named(held) => Some(held),
        MapSource::Unmapped => None,
    };
    let default_branch = world.zip(held).and_then(|(world, held)| {
        let name = held.realm_name()?;
        world
            .map
            .realms
            .iter()
            .find(|r| r.name == name)
            .map(|realm| realm.default_branch.as_str())
    });
    Ok(brokkr_runtime::worktree::resolve_base_commit(
        &operated,
        base,
        default_branch,
    )?)
}

/// Do `act` as the operator, for `reason`.
pub(super) fn attributed<T>(reason: &str, act: impl FnOnce(Attribution<'_>) -> T) -> T {
    let operator = operator_name();
    act(Attribution {
        operator: &operator,
        reason,
    })
}

/// Open an entry command's resolved SQLite journal for writing, returning
/// both its path (for operator output) and the open store.
fn open_entry_journal(
    workspace: &Path,
    journal: JournalArgs,
) -> Result<(PathBuf, brokkr_store::Store)> {
    let path = journal.journal(workspace)?;
    let store = open_journal(&path, Access::Append)?;
    Ok((path, store))
}

/// `brokkr queue hold|release|drop|merged`.
fn change(
    workspace: &Path,
    args: QueueEntryArgs,
    command: QueueCommand,
    stderr: &mut impl Write,
) -> Result<ExitCode> {
    let QueueEntryArgs {
        core: QueueEntryCore {
            entry,
            reason,
            journal,
        },
        backend,
    } = args;
    let named = backend.store.as_deref();
    let target = port::entry_target(&journal, named)?;
    if let (QueueCommand::Merged, Some(StoreTarget::Postgres(cfg))) = (command, &target) {
        crate::validate_realms(workspace, journal.realms.as_deref())?;
        attributed(&reason, |by| port::record_merge(cfg, entry, by))?;
        return report_command(entry, command, None, &port::pg_target_label(cfg), stderr);
    }
    let journal = port::journal_target(journal, named, target)?;
    let (path, mut store) = open_entry_journal(workspace, journal)?;
    command_in(
        &mut store,
        (entry, &reason),
        command,
        &port::sqlite_label(&path),
        stderr,
    )
}

/// `brokkr queue move`: [`change`]'s move, of an entry in the realm the
/// command covers alone (decision 0152 ruling 7). An entry's realm is
/// fixed once queued, so the realm read here is the one the move acts in.
fn move_within(
    workspace: &Path,
    QueueMoveArgs {
        entry: args,
        to,
        scope,
    }: QueueMoveArgs,
    stderr: &mut impl Write,
) -> Result<ExitCode> {
    let QueueEntryArgs {
        core: args,
        backend,
    } = args;
    let journal = journal_only(args.journal, backend.store.as_deref())?;
    let (journal, _, world) = invoked_target(workspace, journal)?;
    let scope = RealmScope::resolve(&scope, world.as_ref(), (workspace, &journal))?;
    let mut store = open_journal(&journal, Access::Append)?;
    scope.admits(args.entry, store.queue_entry(args.entry)?.realm)?;
    let command = QueueCommand::Move { to };
    command_in(
        &mut store,
        (args.entry, &args.reason),
        command,
        &port::sqlite_label(&journal),
        stderr,
    )
}

/// Carry out `command` on `entry` in `store`, for its reason, and say what
/// it did (naming the target store or journal) on `stderr`.
fn command_in(
    store: &mut brokkr_store::Store,
    (entry, reason): (brokkr_store::EntryId, &str),
    command: QueueCommand,
    target: &str,
    stderr: &mut impl Write,
) -> Result<ExitCode> {
    let place = attributed(reason, |by| store.queue_command(entry, command, by))?;
    report_command(entry, command, place, target, stderr)
}

fn report_command(
    entry: brokkr_store::EntryId,
    command: QueueCommand,
    place: Option<u32>,
    target: &str,
    stderr: &mut impl Write,
) -> Result<ExitCode> {
    let said = match command {
        // Priority orders first, so the place held can be other than the
        // place asked for: say the one the command journaled.
        // `Store::queue_command` returns the place its command journaled,
        // and a move always journals one.
        QueueCommand::Move { .. } => {
            let place = place.expect("a move journals the place it holds");
            format!("moved queue entry {entry} to place {place} in {target}")
        }
        QueueCommand::Hold => format!("held queue entry {entry} in {target}"),
        QueueCommand::Release => format!("released queue entry {entry} in {target}"),
        QueueCommand::Drop => format!("dropped queue entry {entry} in {target}"),
        QueueCommand::Merged => format!("recorded queue entry {entry} merged in {target}"),
    };
    writeln!(stderr, "{}", Safe::new(&said).as_str())?;
    Ok(Exit::Completed.into())
}

fn release_journal(
    store: &mut brokkr_store::Store,
    entry: brokkr_store::EntryId,
    reason: &str,
) -> Result<brokkr_runtime::admission::Released> {
    attributed(reason, |by| Ok(admission::release(store, entry, by)?))
}

/// `brokkr queue repin`: the operator's release of an entry's latched
/// realm-drift hold ([`admission::release`]): its launch under the map
/// that would govern it now, written beside the one it was queued with
/// and journaled with its reason, saying the differences it accepted.
/// Admission compares the entry against the map it stands for from then
/// on. The differences are the latch's, read from the journal, so the
/// line `stderr` is told passes through [`Safe`] as the table's cells do.
fn repin(workspace: &Path, args: QueueRepinArgs, stderr: &mut impl Write) -> Result<ExitCode> {
    let QueueRepinArgs {
        core: QueueEntryCore {
            entry,
            reason,
            journal,
        },
        backend,
        secrets_file,
    } = args;
    let (realms, store, db) = (
        journal.realms.as_deref(),
        backend.store.as_deref(),
        journal.db.clone(),
    );
    let (target, accepted) = match route(workspace, realms, store, db, secrets_file.as_deref())? {
        Route::Journal(db) => {
            let journal = JournalArgs { db, ..journal }.journal(workspace)?;
            let mut store = open_journal(&journal, Access::Append)?;
            let accepted = release_journal(&mut store, entry, &reason)?;
            (port::sqlite_label(&journal), accepted)
        }
        Route::Port(coordination) => {
            let label = coordination.label();
            let accepted = attributed(&reason, |by| coordination.repin(entry, by))?;
            (label, accepted)
        }
    };
    let said = format!(
        "re-pinned queue entry {entry} to the realms map on disk in {target}, accepting: {accepted}"
    );
    writeln!(stderr, "{}", Safe::new(&said).as_str())?;
    Ok(Exit::Completed.into())
}

/// `brokkr queue list` over the journal, or over the storage backend
/// `--store` names: there the queue is shown as the backend stores it,
/// unjudged, and `stderr` says so (decision 0131 R5).
fn list(
    workspace: &Path,
    QueueShowArgs {
        list,
        backend,
        secrets_file,
    }: QueueShowArgs,
    out: &mut impl Write,
    stderr: &mut impl Write,
) -> Result<ExitCode> {
    let QueueListArgs {
        journal,
        scope,
        json,
    } = list;
    let named = route(
        workspace,
        journal.realms.as_deref(),
        backend.store.as_deref(),
        journal.db.clone(),
        secrets_file.as_deref(),
    )?;
    let coordination = match named {
        Route::Journal(db) => {
            let journal = JournalArgs { db, ..journal };
            let list = QueueListArgs {
                journal,
                scope,
                json,
            };
            return list_journal(workspace, list, out, stderr);
        }
        Route::Port(coordination) => coordination,
    };
    let scope = RealmScope::resolve_listing(&scope, None, (workspace, workspace))?;
    let entries = coordination
        .list()?
        .into_iter()
        .map(unjudged)
        .collect::<Result<Vec<_>>>()?;
    writeln!(
        stderr,
        "{}: admission is not judged over this backend; the queue is shown as stored, and \
         its entry ids are not accepted by {}, which act on the SQLite journal only",
        coordination.label(),
        coordination.journal_only_commands()
    )?;
    show(&entries, &[], (json, &scope), out, stderr)
}

/// A queue entry of a storage backend as the listing carries it: its
/// launch decoded, and no admission verdict, which only the SQLite journal
/// reads.
fn unjudged(entry: brokkr_store::QueueEntry) -> Result<Judged> {
    let launch = QueuedLaunch::decode(&entry.payload)
        .with_context(|| format!("queue entry {} holds no launch brokkr can read", entry.id))?;
    Ok(Judged {
        entry,
        launch,
        verdict: None,
        room: None,
        demand: None,
    })
}

/// `brokkr queue list`: a look, so the journal is opened read-only. Each
/// waiting entry carries admission's verdict, judged as the journal, the
/// maps and this machine stand now; a drift no latch records yet is
/// shown, and not latched. Each unstarted run is named on `stderr`.
fn list_journal(
    workspace: &Path,
    QueueListArgs {
        journal,
        scope,
        json,
    }: QueueListArgs,
    out: &mut impl Write,
    stderr: &mut impl Write,
) -> Result<ExitCode> {
    let (journal, journals, world) = invoked_target(workspace, journal)?;
    let scope = RealmScope::resolve_listing(&scope, world.as_ref(), (workspace, &journal))?;
    let store = open_journal(&journal, Access::Read)?;
    let (entries, unstarted) =
        on_this_host(&journals, |host| Ok(admission::pass_within(&store, host)?))?;
    show(&entries, &unstarted, (json, &scope), out, stderr)
}

/// `brokkr queue judge`: admission's writing pass ([`admission::judge`]),
/// which latches the realm drift it finds, journaled with the reason, and
/// then the listing `list` shows. The pass judges every realm's queue, as
/// the dispatcher's does; the listing covers the scope `list`'s does.
fn judge(
    workspace: &Path,
    QueueJudgeArgs {
        reason,
        list: QueueListArgs {
            journal,
            scope,
            json,
        },
        backend,
    }: QueueJudgeArgs,
    out: &mut impl Write,
    stderr: &mut impl Write,
) -> Result<ExitCode> {
    let journal = journal_only(journal, backend.store.as_deref())?;
    let (journal, journals, world) = invoked_target(workspace, journal)?;
    let scope = RealmScope::resolve(&scope, world.as_ref(), (workspace, &journal))?;
    let mut store = open_journal(&journal, Access::Append)?;
    let notice = format!(
        "judge checks realm drift across every realm in {}",
        port::sqlite_label(&journal)
    );
    writeln!(stderr, "{}", Safe::new(&notice).as_str())?;
    let mut latched = Vec::new();
    let judged = on_this_host(&journals, |host| {
        attributed(&reason, |by| {
            admission::judge_within_reporting(&mut store, host, by, |entry| {
                latched.push((entry.id, entry.realm.clone()));
            })
            .map_err(anyhow::Error::from)
        })
    });
    for (entry, realm) in latched {
        let queue = scope::named(realm.as_deref());
        let note = format!("latched queue entry {entry} in {queue}");
        writeln!(stderr, "{}", Safe::new(&note).as_str())?;
    }
    let (entries, unstarted) = judged?;
    show(&entries, &unstarted, (json, &scope), out, stderr)
}

/// Resolve the queue's journal and the journals it must size entries
/// against from the same invocation (decision 0125 ruling 3).
pub(super) fn admission_target(
    workspace: &Path,
    args: JournalArgs,
) -> Result<(PathBuf, Vec<PathBuf>)> {
    let (journal, journals, _) = invoked_target(workspace, args)?;
    Ok((journal, journals))
}

/// [`admission_target`], and the world the invocation read, which a
/// queue verb's scope resolves the active realm in.
fn invoked_target(
    workspace: &Path,
    args: JournalArgs,
) -> Result<(PathBuf, Vec<PathBuf>, Option<brokkr_runtime::World>)> {
    let invoked = Invocation::inspect(workspace, args.realms, args.db)?.announce();
    let journals = invoked
        .world
        .iter()
        .flat_map(|world| world.hearths().into_iter().map(|hearth| hearth.journal))
        .collect();
    Ok((invoked.journal, journals, invoked.world))
}

/// Do `act` on this machine as admission measures it (decision 0068
/// ruling 3, decision 0125): its host configuration where XDG puts it, its
/// temp directory where the standard library finds it, the free space
/// statvfs reports, and, to size entries by demand, every journal of the
/// resolved realms map and what this machine has now.
pub(super) fn on_this_host<T>(
    journals: &[PathBuf],
    act: impl FnOnce(&Host<'_>) -> Result<T>,
) -> Result<T> {
    on_this_host_with_secrets(journals, |host, _| act(host))
}

/// [`on_this_host`], also supplying the host secrets store derived once by
/// [`brokkr_runtime::places::host_secrets`] from the same configuration
/// directories (#1461 L3).
pub(super) fn on_this_host_with_secrets<T>(
    journals: &[PathBuf],
    act: impl FnOnce(&Host<'_>, &Path) -> Result<T>,
) -> Result<T> {
    let machine = Machine::here(journals);
    on_the_host_at(
        std::env::var_os("XDG_CONFIG_HOME"),
        std::env::var_os("HOME"),
        &std::env::temp_dir(),
        Some(&machine),
        act,
    )
}

/// [`on_this_host_with_secrets`], with the two directories that place the host
/// configuration, its temp directory and the machine it sizes entries on
/// given rather than read from the environment.
fn on_the_host_at<T>(
    xdg: Option<OsString>,
    home: Option<OsString>,
    temp: &Path,
    machine: Option<&Machine<'_>>,
    act: impl FnOnce(&Host<'_>, &Path) -> Result<T>,
) -> Result<T> {
    let file = admission::host_file(xdg.clone(), home.clone())?;
    let secrets = brokkr_runtime::places::host_secrets(xdg, home)?;
    act(
        &Host {
            file: &file,
            temp,
            free: &admission::free_bytes,
            machine,
        },
        &secrets,
    )
}

/// Write the queue to `out`, as a table or as `--json`, once each
/// unstarted run the pass named beside it is named on `stderr`: the seam a
/// test reads to pin what the binary prints. Only the entries of the realms
/// `scope` covers are written, each labelled with its realm where the
/// listing covers more than one ([`RealmScope::labels`]).
fn show(
    entries: &[Judged],
    unstarted: &[Reason],
    (json, scope): (bool, &RealmScope),
    out: &mut impl Write,
    stderr: &mut impl Write,
) -> Result<ExitCode> {
    write!(stderr, "{}", named(unstarted))?;
    if let Some(note) = scope.note() {
        writeln!(stderr, "{}", Safe::new(&note).as_str())?;
    }
    let mut rows = rows(entries);
    rows.retain(|row| scope.holds(row.realm));
    let labelled = scope.labels();
    paint(out, json, &rows, || table(&rows, labelled))
}

/// Write a queue readout to `out`: `rows` as `--json` emits them, or the
/// table an operator reads.
fn paint(
    out: &mut impl Write,
    json: bool,
    rows: &impl Serialize,
    table: impl FnOnce() -> String,
) -> Result<ExitCode> {
    match json {
        true => writeln!(out, "{}", serde_json::to_string_pretty(rows)?)?,
        false => write!(out, "{}", table())?,
    }
    Ok(Exit::Completed.into())
}

/// One entry as `list` shows it: the one derivation of its facts, which
/// the table and `--json` both paint. The queue has one surface today;
/// when a second shows it (#491's fleet view), this row moves to
/// brokkr-view (decision 0071 ruling 7).
#[derive(Serialize)]
struct Row<'a> {
    /// Its place in its realm's queue (decision 0152 ruling 3).
    place: Option<u32>,
    entry: i64,
    /// The realm whose queue it waits in; absent for one with no realm.
    #[serde(skip_serializing_if = "Option::is_none")]
    realm: Option<&'a str>,
    state: &'static str,
    run: Option<&'a str>,
    priority: i64,
    #[serde(serialize_with = "each_wait")]
    waits: &'a [Wait],
    added_at: &'a str,
    /// The launch as it is encoded.
    launch: &'a QueuedLaunch,
    /// Admission's word while the entry waits, `unjudged` where nothing
    /// judged it; `None` once the dispatcher has it or it left the queue.
    admission: Option<AdmissionRow>,
    /// What a measured pass sized it by (decision 0125 ruling 8): its
    /// demand, what is available and what is reserved; absent where the
    /// pass sized nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    demand: Option<&'a Sized>,
}

/// Admission's verdict as scripts read it: the entry's standing and each
/// reason it may not start now, typed by its kind.
#[derive(Serialize)]
struct AdmissionRow {
    standing: &'static str,
    reasons: Vec<ReasonRow>,
}

#[derive(Serialize)]
struct ReasonRow {
    kind: &'static str,
    says: String,
}

impl AdmissionRow {
    /// The cell of an entry in `state`: its `verdict`, or, since a pass
    /// over the journal judges every entry that waits,
    /// [`AdmissionStanding::Unjudged`] for one that waits with none.
    fn of_entry(state: &EntryState, verdict: Option<&Verdict>) -> Option<AdmissionRow> {
        match (verdict, state) {
            (Some(verdict), _) => Some(AdmissionRow::of(verdict)),
            (None, EntryState::Queued | EntryState::Held) => Some(AdmissionRow {
                standing: AdmissionStanding::Unjudged.word(),
                reasons: Vec::new(),
            }),
            (None, EntryState::Launching | EntryState::Claimed { .. } | EntryState::Dropped) => {
                None
            }
        }
    }

    fn of(verdict: &Verdict) -> AdmissionRow {
        AdmissionRow {
            standing: AdmissionStanding::Judged(verdict.standing()).word(),
            reasons: verdict
                .reasons
                .iter()
                .map(|reason| ReasonRow {
                    kind: reason.kind(),
                    says: reason.to_string(),
                })
                .collect(),
        }
    }

    /// The cell a table shows: the standing, and why when it is not
    /// admissible.
    fn cell(&self) -> String {
        let says: Vec<&str> = self
            .reasons
            .iter()
            .map(|reason| reason.says.as_str())
            .collect();
        match says.is_empty() {
            true => self.standing.to_string(),
            false => format!("{}: {}", self.standing, says.join(" | ")),
        }
    }
}

/// A wait as scripts read it.
#[derive(Serialize)]
struct WaitRow {
    entry: i64,
    on: &'static str,
}

fn each_wait<S: serde::Serializer>(waits: &&[Wait], to: S) -> Result<S::Ok, S::Error> {
    to.collect_seq(waits.iter().map(|wait| WaitRow {
        entry: wait.entry.0,
        on: wait.on.word(),
    }))
}

/// Each unstarted run the pass named beside the queue (decision 0095
/// ruling 4), a line each, its kind first as scripts read it. The run id
/// is the journal's, so the line passes through [`Safe`] as the table's
/// cells do.
fn named(unstarted: &[Reason]) -> String {
    (unstarted.iter())
        .map(|reason| {
            let says = Safe::new(&reason.to_string());
            format!("{}: {}\n", reason.kind(), says.as_str())
        })
        .collect()
}

fn rows(entries: &[Judged]) -> Vec<Row<'_>> {
    entries
        .iter()
        .map(
            |Judged {
                 entry,
                 launch,
                 verdict,
                 demand,
                 ..
             }| Row {
                place: entry.position,
                entry: entry.id.0,
                realm: entry.realm.as_deref(),
                state: entry.state.word(),
                run: entry.state.run(),
                priority: entry.priority,
                waits: &entry.waits,
                added_at: &entry.added_at,
                launch,
                admission: AdmissionRow::of_entry(&entry.state, verdict.as_ref()),
                demand: demand.as_ref(),
            },
        )
        .collect()
}

/// The listing as an operator reads it: one aligned line per entry, its
/// realm in a column of its own when `labelled`, `-` for none.
fn table(rows: &[Row<'_>], labelled: bool) -> String {
    if rows.is_empty() {
        return "the queue is empty\n".to_string();
    }
    let header = [
        "PLACE",
        "ENTRY",
        "STATE",
        "PRIORITY",
        "AFTER",
        "RUN",
        "BUNDLE",
        "FEATURE",
        "ADMISSION",
    ];
    let mut lines = vec![labelled_line(header.map(Safe::new), "REALM", labelled)];
    for row in rows {
        let dash = || "-".to_string();
        let waits: Vec<String> = row.waits.iter().map(ToString::to_string).collect();
        let bundle = match &row.launch.bundle {
            BundleSource::Dir(dir) => dir.display().to_string(),
            BundleSource::Recipe { name, .. } => format!("recipe {name}"),
        };
        let cells = [
            row.place.map_or_else(dash, |place| place.to_string()),
            row.entry.to_string(),
            row.state.to_string(),
            row.priority.to_string(),
            Some(waits.join(","))
                .filter(|w| !w.is_empty())
                .unwrap_or_else(dash),
            row.run.map_or_else(dash, str::to_string),
            bundle,
            row.launch.feature.clone(),
            row.admission.as_ref().map_or_else(dash, AdmissionRow::cell),
        ];
        let realm = row.realm.unwrap_or("-");
        lines.push(labelled_line(
            cells.map(|cell| Safe::new(&cell)),
            realm,
            labelled,
        ));
    }
    aligned(&lines)
}

/// A table line, with `realm` after its entry when `labelled`.
fn labelled_line<const N: usize>(cells: [Safe; N], realm: &str, labelled: bool) -> Vec<Safe> {
    let mut line = Vec::from(cells);
    if labelled {
        line.insert(2, Safe::new(realm));
    }
    line
}

/// Lines of cells set in aligned columns, two spaces apart, each line's
/// trailing blanks trimmed: the one layout every queue table shares.
fn aligned<L: AsRef<[Safe]>>(lines: &[L]) -> String {
    let columns = lines.first().map_or(0, |line| line.as_ref().len());
    let widths: Vec<usize> = (0..columns)
        .map(|column| {
            lines
                .iter()
                .map(|line| line.as_ref()[column].width())
                .max()
                .unwrap_or(0)
        })
        .collect();
    lines
        .iter()
        .map(|line| {
            let padded: Vec<String> = line
                .as_ref()
                .iter()
                .zip(&widths)
                .map(|(cell, width)| cell.padded(*width))
                .collect();
            format!("{}\n", padded.join("  ").trim_end())
        })
        .collect()
}

#[cfg(test)]
mod port_tests;
#[cfg(test)]
mod realm_tests;
#[cfg(test)]
mod tests;
