//! Decoupled storage-port (`fs:<dir>` / `postgres://`) dispatch pass, standing
//! loop, and detached driver spawn (`#1455` Slice 2B, decision 0148).

use std::collections::BTreeMap;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use brokkr_runtime::argv::Executable;
use brokkr_runtime::dispatch::{
    self, Binary, PortPassReport, PortPassRequest, PortStarted, SpawnFailed,
};
use brokkr_runtime::launch::{self, QueuedLaunch};
use brokkr_runtime::Engine;
use brokkr_store::ports::DynJournal;
use brokkr_store::{EntryId, EntryState};

use super::{host_path, lead, nap, stopping, Stop};
use crate::render::Safe;
use crate::store_target::journal::{open_port_journal, open_port_journal_store, PortTarget};
use crate::verbs::queue::on_this_host_with_secrets;
use crate::{drive_to_end, Exit};

/// `brokkr queue dispatch --once --store <fs:|postgres://>`: acquire the real
/// per-store dispatch lock, run one reconciled & host-admitted pass, spawn a
/// detached `queue dispatch drive` process per started/adopted run, and return
/// without blocking on those drivers.
pub(super) fn once(target: &PortTarget, out: &mut dyn Write) -> Result<ExitCode> {
    let binary = Binary::started(&Executable::current())?;
    let mut spawn = |local: Option<&Path>, journal: &DynJournal, item: &PortStarted| {
        spawn_port_driver(&binary, target, local, journal, item)
    };
    once_with(target, out, &mut spawn)
}

type PortSpawner<'a> =
    &'a mut dyn FnMut(Option<&Path>, &DynJournal, &PortStarted) -> Result<Child, SpawnFailed>;

fn tick_and_report(
    target: &PortTarget,
    journal: &DynJournal,
    dispatcher: &dispatch::PortDispatcher,
    local_path: Option<&Path>,
    spawn: PortSpawner<'_>,
    mut on_ok: impl FnMut(&PortStarted, Child),
    out: &mut dyn Write,
) -> Result<(PortPassReport, bool)> {
    let mut spawn_errors = Vec::new();
    let mut on_child = |info: &PortStarted, res: Result<Child, SpawnFailed>| match res {
        Ok(child) => on_ok(info, child),
        Err(err) => spawn_errors.push((info.clone(), err)),
    };
    let report = run_tick(
        target,
        journal,
        dispatcher,
        local_path,
        spawn,
        &mut on_child,
    )?;
    write_tick_report(&report, &spawn_errors, out)?;
    let had_errors = !report.reclaimed.is_empty() || !spawn_errors.is_empty();
    Ok((report, had_errors))
}

fn once_with(target: &PortTarget, out: &mut dyn Write, spawn: PortSpawner<'_>) -> Result<ExitCode> {
    let (port_journal, local_path) = open_port_journal(target)?;
    let dispatcher = take_dispatcher(&port_journal, local_path.as_deref())?;
    let res = tick_and_report(
        target,
        &port_journal,
        &dispatcher,
        local_path.as_deref(),
        spawn,
        |_, _| {},
        out,
    );
    let (_, failed) = res?;
    Ok(if failed {
        Exit::Failed
    } else {
        Exit::Completed
    }
    .into())
}

/// `brokkr queue dispatch --store <fs:|postgres://>` (standing loop): hold the
/// per-store dispatch lock across ticks every `every` seconds until SIGINT or
/// SIGTERM, spawning detached drivers and reaping exited children between ticks.
pub(super) fn standing(
    every: Duration,
    target: &PortTarget,
    out: &mut dyn Write,
) -> Result<ExitCode> {
    let stop = stopping()?;
    let binary = Binary::started(&Executable::current())?;
    let mut spawn = |local: Option<&Path>, journal: &DynJournal, item: &PortStarted| {
        spawn_port_driver(&binary, target, local, journal, item)
    };
    standing_with(every, target, out, &stop, &mut spawn)
}

fn standing_with(
    every: Duration,
    target: &PortTarget,
    out: &mut dyn Write,
    stop: &Stop,
    spawn: PortSpawner<'_>,
) -> Result<ExitCode> {
    let (port_journal, local_path) = open_port_journal(target)?;
    let dispatcher = take_dispatcher(&port_journal, local_path.as_deref())?;
    let mut drivers: BTreeMap<u32, (String, Child)> = BTreeMap::new();
    loop {
        if stop.asked() {
            break;
        }
        let tick_start = Instant::now();
        let res = tick_and_report(
            target,
            &port_journal,
            &dispatcher,
            local_path.as_deref(),
            spawn,
            |info, child| {
                drivers.insert(child.id(), (info.run_id.clone(), child));
            },
            out,
        );
        let _ = res?;
        reap_port_drivers(&mut drivers, out)?;
        let elapsed = tick_start.elapsed();
        if let Some(rest) = every.checked_sub(elapsed) {
            nap(stop, rest);
        }
    }
    reap_port_drivers(&mut drivers, out)?;
    for (pid, (run_id, _)) in &drivers {
        writeln!(out, "driver pid {pid} still driving {run_id}")?;
    }
    writeln!(out, "dispatcher stopped")?;
    Ok(Exit::Completed.into())
}

/// `brokkr queue dispatch drive --store <fs:|postgres://> --entry <e> --claim <g>`:
/// resume the run linked to `entry` in the decoupled store and drive it to end.
pub(super) fn drive(target: &PortTarget, entry: i64, claim: i64) -> Result<ExitCode> {
    let (port_journal, local_path) = open_port_journal(target)?;
    let row = port_journal.coordination().queue_entry(EntryId(entry))?;
    let run_id = match row.state {
        EntryState::Claimed { run, .. } => run,
        other => bail!("queue entry {entry} is not claimed ({other:?}); refusing to drive"),
    };
    let active = port_journal
        .coordination()
        .queue_entry_claim_generation(EntryId(entry))?;
    if active != Some(brokkr_store::Generation(claim)) {
        let found = active.map_or_else(|| "none".to_string(), |g| g.0.to_string());
        bail!(
            "queue entry {entry} claim generation {claim} does not match active claim ({found}); refusing to drive"
        );
    }
    let queued = QueuedLaunch::decode(&row.payload)?;
    let placeholder = local_path
        .clone()
        .unwrap_or_else(|| PathBuf::from("port-journal"));
    let (req, _) = queued.rebuild(placeholder, host_path())?;
    let mut engine = launch::resume_in_journal(req, &run_id, port_journal, local_path)?;
    drive_to_end(&mut engine, Engine::drive)
}

fn run_tick(
    target: &PortTarget,
    journal: &DynJournal,
    dispatcher: &dispatch::PortDispatcher,
    local_path: Option<&Path>,
    spawn: PortSpawner<'_>,
    on_child: &mut dyn FnMut(&PortStarted, Result<Child, SpawnFailed>),
) -> Result<PortPassReport> {
    let mut to_spawn: Vec<PortStarted> = Vec::new();
    let report = on_this_host_with_secrets(&[], |host, _| {
        let req = PortPassRequest::new(local_path.map(Path::to_path_buf), host_path(), Some(host));
        let mut notice = crate::verbs::delivery::print_note;
        let res = dispatch::port_pass_held(
            journal,
            dispatcher,
            &req,
            || open_port_journal_store(target),
            |info, engine| {
                // Release the started Engine's run lock BEFORE spawning the
                // detached driver so the driver can take the lock immediately.
                drop(engine);
                to_spawn.push(info.clone());
                Ok(())
            },
            &mut notice,
        );
        let report = res?;
        Ok(report)
    });
    let report = report?;
    for item in report.adopted.iter().chain(to_spawn.iter()) {
        let spawned = spawn(local_path, journal, item);
        let ok = spawned.is_ok();
        on_child(item, spawned);
        if ok {
            let reason = format!(
                "dispatch: run '{}' under claim {} of entry {} is handed to its driver",
                item.run_id, item.generation.0, item.entry
            );
            let (worker, gen) = (dispatcher.worker.as_str(), dispatcher.generation);
            journal
                .coordination()
                .queue_spawn_port(item.entry, worker, gen, &reason)?;
        }
    }
    Ok(report)
}

fn spawn_port_driver(
    binary: &Binary,
    target: &PortTarget,
    local_path: Option<&Path>,
    journal: &DynJournal,
    info: &PortStarted,
) -> Result<Child, SpawnFailed> {
    try_spawn_port_driver(binary, target, local_path, journal, info)
        .map_err(|e| SpawnFailed::Refused(e.to_string()))
}

fn try_spawn_port_driver(
    binary: &Binary,
    target: &PortTarget,
    local_path: Option<&Path>,
    journal: &DynJournal,
    info: &PortStarted,
) -> Result<Child> {
    let row = journal.coordination().queue_entry(info.entry)?;
    let queued = QueuedLaunch::decode(&row.payload)?;
    let log = dispatch::port_driver_log(local_path, &queued, &info.run_id)?;
    let errors = log.try_clone()?;
    let cwd = queued.workspace;

    let mut command = Command::new(binary.path());
    command
        .arg("queue")
        .arg("dispatch")
        .arg("drive")
        .arg(format!("--entry={}", info.entry.0))
        .arg(format!("--claim={}", info.generation.0))
        .current_dir(&cwd)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(errors);
    configure_driver_target(&mut command, target);
    // SAFETY: `lead` calls `setsid()` alone between fork and exec, allocating nothing.
    unsafe { command.pre_exec(lead) };
    Ok(command.spawn()?)
}

fn reap_port_drivers(
    drivers: &mut BTreeMap<u32, (String, Child)>,
    out: &mut dyn Write,
) -> Result<()> {
    let mut done = Vec::new();
    drivers.retain(|pid, (run_id, child)| match child.try_wait() {
        Ok(None) => true,
        Ok(Some(status)) => {
            done.push((*pid, run_id.clone(), format!("{status}")));
            false
        }
        Err(err) => {
            done.push((*pid, run_id.clone(), err.to_string()));
            false
        }
    });
    for (pid, run_id, status) in done {
        writeln!(out, "driver pid {pid} for {run_id} exited: {status}")?;
    }
    Ok(())
}

fn write_tick_report(
    report: &PortPassReport,
    spawn_errors: &[(PortStarted, SpawnFailed)],
    out: &mut dyn Write,
) -> Result<()> {
    for item in &report.adopted {
        let (e, r, g) = (item.entry.0, &item.run_id, item.generation.0);
        writeln!(out, "adopted entry {e} as {r} (generation {g})")?;
    }
    for item in &report.started {
        let (e, r, g) = (item.entry.0, &item.run_id, item.generation.0);
        writeln!(out, "started entry {e} as {r} (generation {g})")?;
    }
    for item in &report.reclaimed {
        let state = if item.held { "held" } else { "reclaimed" };
        let reason = Safe::new(&item.reason);
        writeln!(out, "{state} entry {}: {}", item.entry.0, reason.as_str())?;
    }
    for (info, err) in spawn_errors {
        let msg = err.to_string();
        let safe = Safe::new(&msg);
        writeln!(
            out,
            "spawn failed for entry {} ({}): {}",
            info.entry.0,
            info.run_id,
            safe.as_str()
        )?;
    }
    if report.started.is_empty() && report.adopted.is_empty() && report.reclaimed.is_empty() {
        let (g, d) = (report.generation.0, report.deferred);
        writeln!(out, "dispatch pass (generation {g}): {d} deferred")?;
    }
    Ok(())
}

fn take_dispatcher(
    journal: &DynJournal,
    local_path: Option<&Path>,
) -> Result<dispatch::PortDispatcher> {
    match dispatch::take_port_dispatch(journal, local_path)? {
        Ok(held) => Ok(held),
        Err(refused) => Err(anyhow!(refused)),
    }
}

fn configure_driver_target(command: &mut Command, target: &PortTarget) {
    match target {
        PortTarget::Fs(_) => {
            command.arg(format!("--store={}", target.display_flag()));
        }
        PortTarget::Http(remote) => {
            command.arg(format!("--store={}", remote.endpoint.base()));
            if let Some(secrets_file) = remote.secrets_file.as_deref() {
                command.arg("--secrets-file").arg(secrets_file);
            }
            command.current_dir(&remote.workspace);
        }
        PortTarget::Postgres(cfg) => {
            // Pass Postgres target and optional password via env (never argv)
            // so credentials never leak in `ps` and URL options/IPv6 survive.
            command.env("BROKKR_STORE_URL", cfg.hint_url());
            if let Some(pw) = cfg.password.as_deref() {
                command.env("PGPASSWORD", pw);
            }
        }
    }
}

#[cfg(test)]
#[path = "ports_tests.rs"]
mod tests;
