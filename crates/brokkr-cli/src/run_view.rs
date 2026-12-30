//! One run, one view (#508): on a terminal, `brokkr run`, `resume` and
//! `watch` open the console at their run's level — the session `brokkr
//! tui --run <id>` opens, through the same [`console`] — and off one they
//! print exactly what they always have.
//!
//! The view reads the journal read-only, as `brokkr tui` does. Beside a
//! drive it runs on a thread of its own while the engine drives on this
//! one: `q` closes it and leaves the run driving with its plain output,
//! Ctrl+C is handed to the engine's stop path as SIGINT, and a run that
//! ends holds its final frame until a key before the summary prints.

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, OnceLock};

use anyhow::Result;
use brokkr_core::fold::fold;
use brokkr_runtime::realms::Hearth;
use brokkr_runtime::Engine;

use crate::run_pages;
use crate::store_target::journal::PortTarget;
use crate::store_target::read::{PortReader, Source};
use crate::tui::{self, Closed, DriveEnd, Watched};
use crate::tui_read::{tui_source, tui_source_port};
use crate::{drive_to_end, open_journal, render, settle, Access, Exit};

/// Whether a verb opens the run view: on a terminal, its stdin and its
/// stdout both, unless `--no-view` asked for today's output there. The
/// pipeline's lanes and other sessions run `brokkr run` with neither, and
/// must not notice the view exists.
pub(crate) fn opens(stdin: bool, stdout: bool, no_view: bool) -> bool {
    stdin && stdout && !no_view
}

/// What a run view reaches beyond this process's own logic, as function
/// pointers whose production values are [`PRODUCTION`]'s: the house's
/// closure seam, as `tui::TerminalOps` is, so a test drives a run beside
/// a view without a terminal.
pub(crate) struct Viewer {
    /// Whether stdin and stdout are each a terminal.
    pub terminal: fn() -> (bool, bool),
    /// The console over the hearths, opened on a run and watching it.
    pub console: fn(Vec<Hearth>, Option<String>, usize, Watched) -> Result<Closed>,
    /// The console over a decoupled port store (`fs:<dir>` or `postgres://`).
    pub console_port: fn(&PortTarget, String, Watched) -> Result<Closed>,
    /// Read-only console over an already selected backend.
    pub browse: fn(Arc<PortReader>, Option<String>, Watched) -> Result<Closed>,
    /// Ctrl+C, which raw mode delivers as a key, handed to the engine's
    /// own stop path.
    pub interrupt: fn() -> std::io::Result<()>,
}

/// The viewer every verb opens in production.
pub(crate) const PRODUCTION: Viewer = Viewer {
    terminal,
    console,
    console_port,
    browse,
    interrupt,
};

fn terminal() -> (bool, bool) {
    (
        std::io::stdin().is_terminal(),
        std::io::stdout().is_terminal(),
    )
}

/// The console over `hearths`, opened on `run` and watching what
/// `watched` names: `brokkr tui`'s session, and every run view's. The
/// environment facts are read once here and everything else is injected;
/// the refusals live inside `tui::start`, and the source opens a store
/// only when it is called, which is after that gate.
pub(crate) fn console(
    hearths: Vec<Hearth>,
    run: Option<String>,
    tab: usize,
    watched: Watched,
) -> Result<Closed> {
    let db_is_file = hearths.iter().any(|hearth| hearth.journal.is_file());
    // A world with one hearth names no tabs, and the console draws none.
    let tabs: Vec<String> = match hearths.len() {
        0 | 1 => Vec::new(),
        _ => hearths.iter().map(Hearth::label).collect(),
    };
    run_console(db_is_file, run, tabs, tab, watched, tui_source(hearths))
}

fn run_console<S>(
    db_is_file: bool,
    run: Option<String>,
    tabs: Vec<String>,
    tab: usize,
    watched: Watched,
    source: S,
) -> Result<Closed>
where
    S: FnMut(tui::Ask) -> Result<tui::Refreshed> + Send + 'static,
{
    // Read on a thread of its own, so a key never waits for the journal
    // (#744).
    tui::behind(source, |source| {
        tui::start(tui::Session {
            db_is_file,
            run,
            tabs,
            tab,
            ops: tui::production_ops(),
            is_tty: std::io::stdout().is_terminal(),
            // Animation is enabled exactly when colour is, through the same
            // pure rule `brokkr runs` uses: NO_COLOR, TERM=dumb and a
            // non-tty all yield a still graph. No new flag, no new env var.
            animate: render::Style::detect().color,
            backend: ratatui::backend::CrosstermBackend::new(std::io::stdout()),
            restore: std::io::stdout(),
            source,
            max_iterations: usize::MAX,
            watched,
        })
    })
}

/// The console over a decoupled port store (`fs:<dir>` or `postgres://`),
/// opened on `run` while it drives on an interactive terminal (`#1455` Slice 2B).
pub(crate) fn console_port(target: &PortTarget, run: String, watched: Watched) -> Result<Closed> {
    let source = tui_source_port(target.clone(), run.clone());
    run_console(true, Some(run), Vec::new(), 0, watched, source)
}

/// SIGINT to this process: what a terminal's Ctrl+C sends outside raw
/// mode. The engine's stop handler ends every live attempt and exits 130;
/// before its first attempt the signal's default ends the process.
fn interrupt() -> std::io::Result<()> {
    use rustix::process::{getpid, kill_process, Signal};
    kill_process(getpid(), Signal::INT).map_err(std::io::Error::from)
}

/// The one hearth a run view reads: the journal its run is written to.
fn sole(journal: &Path) -> Vec<Hearth> {
    vec![Hearth {
        realms: Vec::new(),
        journal: journal.to_path_buf(),
    }]
}

/// Drive `engine`, which writes `journal`, to its ending: beside the run
/// view where [`opens`] rules a terminal, and exactly as it always has
/// where it does not.
fn drive_with(
    engine: &mut Engine,
    no_view: bool,
    viewer: &Viewer,
    signer: Option<crate::verbs::receipt::Signer>,
    open_console: impl FnOnce(String, Watched) -> Result<Closed> + Send,
) -> Result<ExitCode> {
    let (stdin, stdout) = (viewer.terminal)();
    if !opens(stdin, stdout, no_view) {
        return drive_to_end(engine, signer, Engine::drive);
    }
    crate::hands::reap_at_start(engine.keyed().as_ref());
    let run = engine.run_id.clone();
    beside(
        || engine.drive().map(|end| settle(engine, end, signer)),
        |ended| {
            let closed = open_console(run.clone(), Watched::Driven(ended));
            said(closed, &run, viewer.interrupt, &mut std::io::stderr());
        },
    )?
    .finish(engine)
}

enum DriveTarget<'a> {
    Sqlite(&'a Path),
    Port(&'a PortTarget),
}

fn drive_target(
    engine: &mut Engine,
    target: DriveTarget<'_>,
    no_view: bool,
    viewer: &Viewer,
    signer: Option<crate::verbs::receipt::Signer>,
) -> Result<ExitCode> {
    drive_with(
        engine,
        no_view,
        viewer,
        signer,
        |run, watched| match target {
            DriveTarget::Sqlite(journal) => (viewer.console)(sole(journal), Some(run), 0, watched),
            DriveTarget::Port(port) => (viewer.console_port)(port, run, watched),
        },
    )
}

pub(crate) fn drive(
    engine: &mut Engine,
    journal: &Path,
    no_view: bool,
    viewer: &Viewer,
    signer: Option<crate::verbs::receipt::Signer>,
) -> Result<ExitCode> {
    drive_target(
        engine,
        DriveTarget::Sqlite(journal),
        no_view,
        viewer,
        signer,
    )
}

/// Drive `engine` backed by a decoupled [`PortTarget`]: opens the live run view
/// on interactive terminals when `no_view` is false, matching SQLite `drive`.
pub(crate) fn drive_port(
    engine: &mut Engine,
    target: &PortTarget,
    no_view: bool,
    viewer: &Viewer,
    signer: Option<crate::verbs::receipt::Signer>,
) -> Result<ExitCode> {
    drive_target(engine, DriveTarget::Port(target), no_view, viewer, signer)
}

/// The drive's end, told to its view when the drive returns and when it
/// unwinds, and which of the two: a drive that panicked has ended too,
/// and a view left waiting on a key would hold the scope's join, and the
/// process, open on a terminal the panic hook has already left.
struct Ends<'a>(&'a OnceLock<DriveEnd>);

impl Drop for Ends<'_> {
    fn drop(&mut self) {
        let end = match std::thread::panicking() {
            true => DriveEnd::Unwound,
            false => DriveEnd::Returned,
        };
        // Set once, here: this guard is the only writer.
        let _ = self.0.set(end);
    }
}

/// `drive` on this thread and `view` on its own, the view told how the
/// drive ended once it has returned or unwound. What the drive returned
/// comes back once the view has closed, so a view holding the final
/// frame holds the summary until its key.
fn beside<T>(drive: impl FnOnce() -> T, view: impl FnOnce(Arc<OnceLock<DriveEnd>>) + Send) -> T {
    let ended = Arc::new(OnceLock::new());
    let told = Arc::clone(&ended);
    std::thread::scope(|scope| {
        let viewing = scope.spawn(move || view(told));
        let end = {
            let _ends = Ends(&ended);
            drive()
        };
        // A view that panicked has restored the terminal and printed its
        // message through the console's hook; the run's ending still
        // prints, as it would have without the view.
        let _ = viewing.join();
        end
    })
}

/// What a run view's close says, and does, on `out`: `q` leaves the run
/// driving here with its plain output and says how to open the view
/// again; Ctrl+C is handed to the engine's stop path and is never a
/// silent detach; a view that could not open, or failed, says why.
fn said(
    closed: Result<Closed>,
    run: &str,
    interrupt: fn() -> std::io::Result<()>,
    out: &mut dyn Write,
) {
    let line = match closed {
        Ok(Closed::Ended) => return,
        Ok(Closed::Quit) => format!(
            "the view closed; run {run} keeps driving here. Open it again with: \
             brokkr tui --run {run}"
        ),
        Ok(Closed::Interrupted) => match told(out, run, interrupt) {
            Ok(()) => return,
            Err(error) => format!(
                "Ctrl+C could not stop run {run} ({error}); it keeps driving here. \
                 Stop it with: brokkr runs operator stop --run {run} --cause <cause> --reason <why>"
            ),
        },
        Err(error) => format!("the view did not stay open: {error}; run {run} keeps driving here"),
    };
    // Stderr closed under a detached run has no reader to tell.
    let _ = writeln!(out, "{line}");
}

/// Ctrl+C said on `out`, then raised. Said first: the engine's handler
/// exits the process, and a process that ignores SIGINT (`trap '' INT`)
/// keeps the run driving, which the line already names.
fn told(
    out: &mut dyn Write,
    run: &str,
    interrupt: fn() -> std::io::Result<()>,
) -> std::io::Result<()> {
    let _ = writeln!(
        out,
        "Ctrl+C: run {run} stops here as SIGINT stops it, unless this process ignores SIGINT"
    );
    interrupt()
}

/// The standalone console and terminal watch share this read-only source.
pub(crate) fn browse(
    port: Arc<PortReader>,
    run: Option<String>,
    watched: Watched,
) -> Result<Closed> {
    run_console(
        true,
        run,
        Vec::new(),
        0,
        watched,
        crate::tui_read::browse(port),
    )
}

/// Pin the selection before the first frame, even for a prefix or latest.
pub(crate) enum Watching {
    Sqlite(PathBuf),
    Port(Arc<PortReader>),
}

pub(crate) enum Reader<'a> {
    Sqlite(Box<brokkr_store::Store>),
    Port(&'a PortReader),
}

impl Watching {
    pub(crate) fn resolve(workspace: &Path, source: Source, name: &str) -> Result<(Self, String)> {
        Ok(match source {
            Source::Sqlite(journal) => {
                let db = crate::journal_of(workspace, journal.realms, journal.db)?;
                let id = crate::selector::resolve_run(&open_journal(&db, Access::Read)?, name)?;
                (Self::Sqlite(db), id)
            }
            Source::Port(port) => {
                let (id, _) = port.selected(name)?;
                (Self::Port(port), id)
            }
        })
    }

    pub(crate) fn label(&self) -> String {
        match self {
            Self::Sqlite(path) => path.display().to_string(),
            Self::Port(port) => port.label(),
        }
    }

    pub(crate) fn poll(&self, id: &str) -> Result<((u64, String), Reader<'_>)> {
        Ok(match self {
            Self::Sqlite(path) => {
                let store = open_journal(path, Access::Read)?;
                (store.head_hash(id)?, Reader::Sqlite(Box::new(store)))
            }
            Self::Port(port) => (port.head(id)?, Reader::Port(port)),
        })
    }

    /// On a terminal the run view watches the run's own journal. After
    /// close, read its status again to exit as the printed frames would.
    pub(crate) fn watch(&self, run: &str, viewer: &Viewer) -> Result<ExitCode> {
        let watched = Watched::Journal(run.to_string());
        let start = Some(run.to_string());
        let events = match self {
            Self::Sqlite(path) => {
                (viewer.console)(sole(path), start, 0, watched)?;
                open_journal(path, Access::Read)?.load(run)?
            }
            Self::Port(port) => {
                (viewer.browse)(Arc::clone(port), start, watched)?;
                port.events(run)?
            }
        };
        let status = fold(&events).ok().map(|state| state.run.status());
        Ok(Exit::of_settled(status.as_ref())
            .unwrap_or(Exit::Running)
            .into())
    }
}

impl Reader<'_> {
    pub(crate) fn frame(
        self,
        id: &str,
        now: &str,
    ) -> Result<(brokkr_view::RunView, Option<brokkr_core::RunState>)> {
        match self {
            Self::Sqlite(store) => {
                let read = run_pages::viewed(&store, id, run_pages::Shows::Frame, now)?;
                Ok((read.view, read.folded.ok()))
            }
            Self::Port(port) => port.frame(id, now),
        }
    }
}

#[cfg(test)]
mod tests;
