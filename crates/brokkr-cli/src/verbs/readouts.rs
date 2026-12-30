//! The verbs that read journals and the world and write nothing: `costs`,
//! `ledger`, `ui`, `tui`, `inspect`, `seats`, `watch`, `replay`, `runs`,
//! `realms` and `compare` (decision 0014: every readout is read-only).

use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::Result;
use brokkr_core::fold::fold;
use brokkr_runtime::engine::artifacts::artifact_root;
use brokkr_runtime::engine::evidence::{self, Retirement, RetirementHistory};
use brokkr_runtime::realms::Hearth;
use brokkr_store::ports::{EventLog, SqlitePorts};
use brokkr_store::{Store, StoreError};
use brokkr_view::capability_calls::{CallEvidence, CapabilityCall, NO_RETAINED};

use crate::cli_args::TargetArgs;
use crate::cli_args::{CompareArgs, InspectArgs, JournalArgs, LedgerArgs, RealmsArgs};
use crate::cli_args::{ReadViewArgs, RunReadArgs, RunsArgs};
use crate::cli_args::{SeatsArgs, TuiArgs, UiArgs, WatchArgs};
use crate::run_pages::{self, Rows, Shows};
use crate::store_target::read::{self as port_read, PortRunsAsk, Source};
use crate::{compare, fleet, ledger, realms, render, run_view, selector, tui};
use crate::{hearths_of, journal_of, now_rfc3339, open_journal, resolve_in_hearths};
use crate::{ui_journal, watch_loop, Access, Exit, Invocation};

/// `brokkr stats costs`: per-seat cost and session accounting.
pub(crate) fn costs(
    workspace: &Path,
    RunReadArgs { run, target }: RunReadArgs,
) -> Result<ExitCode> {
    let report = match target.read(workspace)? {
        Source::Sqlite(journal) => compare::costs(
            &open_journal(&journal.journal(workspace)?, Access::Read)?,
            &run,
        )?,
        Source::Port(port) => {
            let (id, events) = port.selected(&run)?;
            compare::stream_costs(id, events)
        }
    };
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(Exit::Completed.into())
}

/// `brokkr stats ledger`: the shipper's delivery ledger.
pub(crate) fn ledger(
    workspace: &Path,
    LedgerArgs { run, target, repo }: LedgerArgs,
) -> Result<ExitCode> {
    let (run, events) = match target.read(workspace)? {
        Source::Port(port) => {
            let (id, events) = port.selected(&run)?;
            brokkr_store::admit_run_id(&id)?;
            (id, events)
        }
        Source::Sqlite(journal) => {
            let db = journal.journal(workspace)?;
            anyhow::ensure!(
                db.is_file(),
                "journal does not exist: {}; ledger reads never create one",
                db.display()
            );
            let store = Store::open_read_only(&db)?;
            let run = selector::resolve_run(&store, &run)?;
            let events = store.load(&run)?;
            (run, events)
        }
    };
    match repo {
        Some(repo) => println!("{}", ledger::write(&run, events, &repo)?.display()),
        None => print!("{}", ledger::render(&run, events, workspace)?),
    }
    Ok(Exit::Completed.into())
}

/// `brokkr system ui`: serve the read-only surface through `serve_ui`.
pub(crate) fn ui(
    workspace: &Path,
    UiArgs {
        journal,
        port,
        open,
    }: UiArgs,
    serve_ui: impl FnOnce(PathBuf, u16, bool) -> std::io::Result<()>,
) -> Result<ExitCode> {
    serve_ui(ui_journal(workspace, journal)?, port, open)?;
    Ok(Exit::Completed.into())
}

/// `brokkr tui`: the console, drawn by `run_tui` over the world's hearths.
pub(crate) fn tui(
    workspace: &Path,
    TuiArgs { run, target }: TuiArgs,
    run_tui: impl FnOnce(Vec<Hearth>, Option<String>, usize) -> Result<tui::Closed>,
    viewer: &run_view::Viewer,
) -> Result<ExitCode> {
    let JournalArgs { realms, db } = match target.read(workspace)? {
        Source::Sqlite(journal) => journal,
        Source::Port(port) => {
            let id = run
                .map(|name| port.selected(&name).map(|(id, _)| id))
                .transpose()?;
            (viewer.browse)(port, id, tui::Watched::Console)?;
            return Ok(Exit::Completed.into());
        }
    };
    let hearths = hearths_of(workspace, realms, db)?;
    // Selectors resolve through decision 0015's one resolver —
    // but resolving needs a store, and `brokkr tui` refuses a
    // missing database *before* anything opens one, because
    // `Store::open` creates a file, a WAL and a meta row. So
    // resolution waits until a file is known to exist and
    // `tui::start` does the refusing. In a many-hearth world it
    // also says which hearth to open on: the one holding the run.
    let (tab, run) = match run {
        Some(run) => {
            let (tab, run) = resolve_in_hearths(&hearths, run)?;
            (tab, Some(run))
        }
        None => (0, None),
    };
    // However the console closed, `brokkr tui` did what it was asked.
    run_tui(hearths, run, tab)?;
    Ok(Exit::Completed.into())
}

/// How `inspect` and `seats` read their run for what they show it as:
/// [`run_pages::viewed`], or a test's look at which read a verb asks for,
/// which then reads it so (decision 0071 ruling 2's closure seam). The
/// caller's `now` is passed, so the aggregate this read paints and the
/// `(ended)` its frame decides are one instant (decision 0103 slice 4f).
type Reads<'r> = &'r dyn Fn(&Store, &str, Shows, &str) -> Result<run_pages::Viewed, StoreError>;

/// The view `inspect` derives and `seats` paints a block of: the run the
/// selector names, in the journal the world names, read by `read` as a
/// reader that `shows` it reads it, at `now`, and refused where it does
/// not fold; beside it, the journal it was read from, the run's id, and
/// the journal rows that read already holds ([`Rows`]).
fn run_view_of(
    workspace: &Path,
    realms: Option<PathBuf>,
    db: Option<PathBuf>,
    run: &str,
    shows: Shows,
    now: &str,
    read: Reads<'_>,
) -> Result<(
    brokkr_view::RunView,
    Store,
    String,
    brokkr_core::RunState,
    Rows,
)> {
    let db = journal_of(workspace, realms, db)?;
    let store = open_journal(&db, Access::Read)?;
    let run = selector::resolve_run(&store, run)?;
    let run_pages::Viewed { view, folded, rows } = read(&store, &run, shows, now)?;
    let state = folded?;
    Ok((view, store, run, state, rows))
}

/// `inspect --json`'s bytes, which `seats --json` prints too: the view as
/// the browser is served it, every scope decided (#351). The readouts a
/// terminal prints never decide them (#624).
fn print_served(view: brokkr_view::RunView, out: &mut dyn Write) -> Result<ExitCode> {
    let served = serde_json::to_string_pretty(&view.with_scopes())?;
    writeln!(out, "{served}")?;
    Ok(Exit::Completed.into())
}

/// `brokkr runs inspect`: explain a run, whole or scoped to a phase or a seat,
/// on `out`.
pub(crate) fn inspect(
    workspace: &Path,
    args: InspectArgs,
    out: &mut dyn Write,
) -> Result<ExitCode> {
    inspect_with(workspace, args, out, &run_pages::viewed)
}

enum LoadedInspect {
    Sqlite(Box<(Store, Rows)>),
    Port(Vec<brokkr_core::EventEnvelope>),
}

impl LoadedInspect {
    /// The rows the verdicts block of `run`'s frame reads, up to its head
    /// `head`: a journal's within the frame's budget ([`verdict_rows`])
    /// unless `scoped`, which reads it whole, and a port's as loaded.
    fn verdict_rows(
        self,
        (run, head): (&str, u64),
        scoped: bool,
    ) -> Result<VerdictRows, StoreError> {
        Ok(match self {
            LoadedInspect::Sqlite(inner) if scoped => VerdictRows::whole(inner.0.load(run)?),
            LoadedInspect::Sqlite(inner) => match inner.1 {
                Rows::Trail(trail) => verdict_rows(&inner.0, run, head, trail)?,
                Rows::Whole(events) => VerdictRows::whole(events),
            },
            LoadedInspect::Port(events) => VerdictRows::whole(events),
        })
    }
}

type Loaded = (
    brokkr_view::RunView,
    String,
    brokkr_core::RunState,
    LoadedInspect,
);

/// Resolve once for both inspect and seats. SQLite keeps its paged read.
fn load_inspect(
    workspace: &Path,
    target: TargetArgs,
    (run, shows, now): (&str, Shows, &str),
    read: Reads<'_>,
) -> Result<Loaded> {
    match target.read(workspace)? {
        Source::Sqlite(JournalArgs { realms, db }) => {
            let (v, s, r, st, rows) = run_view_of(workspace, realms, db, run, shows, now, read)?;
            Ok((v, r, st, LoadedInspect::Sqlite(Box::new((s, rows)))))
        }
        Source::Port(port) => {
            let (v, r, st, events) = port.inspect(run, now)?;
            Ok((v, r, st, LoadedInspect::Port(events)))
        }
    }
}

/// [`inspect`], its run read by `read`.
fn inspect_with(
    workspace: &Path,
    InspectArgs {
        run,
        read: ReadViewArgs { target, json },
        phase,
        seat,
        capability_call,
        repo,
    }: InspectArgs,
    out: &mut dyn Write,
    read: Reads<'_>,
) -> Result<ExitCode> {
    let whole = json || capability_call.is_some();
    let now = crate::now_rfc3339();
    let (view, run, state, loaded) =
        load_inspect(workspace, target, (&run, Shows::of(whole), &now), read)?;
    if let Some(call_id) = capability_call {
        return print_call(
            (workspace, repo.as_deref(), &run, &loaded),
            &view,
            &call_id,
            json,
            out,
        );
    }
    if json {
        return print_served(view, out);
    }
    // clap's ArgGroup already rules the two mutually exclusive.
    let scope = match (phase, seat) {
        (Some(phase), _) => Some(brokkr_view::Scope::Phase(phase)),
        (None, Some(seat)) => Some(brokkr_view::Scope::Seat(seat)),
        (None, None) => None,
    };
    let lens = brokkr_view::lens_for(&view, scope.as_ref())
        .map_err(|error| anyhow::Error::msg(render::scope_refusal(&error)))?;
    let frame = render::inspect(&view, lens.as_ref(), true, &now, &render::Style::detect());
    // The verdicts block reads the gate verdicts the journal records, a
    // sequence step's checkpoint and a panel member's marker among them,
    // each under its own seat (fix round 0109a1r3, M3), through the run's
    // fold, so a repaired run's late tail records no verdict, as the frame
    // shows none (fix round 0109a1r5, V5), and only as far as the frame's
    // own head, `state.seq`, so a verdict appended between the frame's
    // read and this one shows on no frame that predates it (fix round
    // 0109a1r7, X6). Unscoped, it reads within the frame's budget
    // ([`verdict_rows`]); a scope reads the journal whole.
    let read = loaded.verdict_rows((&run, state.seq), scope.is_some())?;
    let gates = brokkr_view::gate_records_within(&read.events, Some(&state), read.unread);
    let gates: Vec<_> = (gates.iter())
        .filter_map(|record| record.kept_by(lens.as_ref()))
        .collect();
    let block = render::inspect::gates(&gates);
    write!(out, "{frame}{}", read.with_its_cut(block, state.seq))?;
    Ok(Exit::Completed.into())
}

/// Why `inspect --capability-call` opens no call of the selected run's
/// (CR5), beside the runtime reader's `Unread`. Its `Display` is the
/// operator's text (decision 0071 ruling 8), by hand as this crate's
/// errors are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CallRefused {
    /// No checkpoint of the run records the call.
    Unrecorded,
    /// Two checkpoints of the run record it: choosing one would reconcile.
    RecordedTwice,
    /// The call cites no digest: the view's [`NO_RETAINED`].
    NoRetained,
    /// `--json`, and the verified bytes are not JSON.
    NotJson,
}

impl std::fmt::Display for CallRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            CallRefused::Unrecorded => "capability call is not recorded in this run",
            CallRefused::RecordedTwice => "capability call is recorded more than once in this run",
            CallRefused::NoRetained => NO_RETAINED,
            CallRefused::NotJson => "retained response artifact is not JSON",
        })
    }
}

impl std::error::Error for CallRefused {}

/// The one call `call_id` names among the checkpoints of the run `view`
/// derives, beside the evidence the view derived for it and the time the
/// journal recorded it, which a retirement is read against.
fn call_of<'v>(
    view: &'v brokkr_view::RunView,
    call_id: &str,
) -> Result<(&'v CapabilityCall, &'v CallEvidence, &'v str), CallRefused> {
    let mut named = (view.participants.iter())
        .flat_map(|participant| &participant.checkpoints)
        .filter_map(|row| {
            let evidence = &row.capability_call;
            Some((evidence.call.as_ref()?, evidence, row.recorded_at.as_str()))
        })
        .filter(|(call, _, _)| call.call_id == call_id);
    let found = named.next().ok_or(CallRefused::Unrecorded)?;
    named
        .next()
        .map_or(Ok(found), |_| Err(CallRefused::RecordedTwice))
}

/// What `inspect --capability-call` writes of the verified `bytes`:
/// exactly them where its output is no terminal, as a script or a file
/// reads them (CR5); on a terminal, their text with every control and
/// reordering character taken out ([`render::Safe`]) and its line ended,
/// so a server's response can neither move the cursor nor reorder the
/// line it is read on.
fn shown(bytes: &[u8], terminal: bool) -> std::borrow::Cow<'_, [u8]> {
    match terminal {
        false => std::borrow::Cow::Borrowed(bytes),
        true => {
            let text = String::from_utf8_lossy(bytes);
            let line = format!("{}\n", render::Safe::new(&text).as_str());
            std::borrow::Cow::Owned(line.into_bytes())
        }
    }
}

/// Resolve the run-local directory holding retained capability-call artifacts:
/// delegates to the runtime's unified dispatched-state resolver for both SQLite
/// journals and port backends (`fs:`, `postgres://`), deriving the run's
/// recorded checkout path before falling back to `folder::run_local(repo)`
/// (decision 0138 ruling 4; decision 0071 ruling 5).
fn call_run_local(
    workspace: &Path,
    repo: Option<&Path>,
    run: &str,
    loaded: &LoadedInspect,
) -> Result<PathBuf> {
    let source = match loaded {
        LoadedInspect::Sqlite(sqlite) => brokkr_runtime::launch::RunStateSource::Sqlite(&sqlite.0),
        LoadedInspect::Port(events) => brokkr_runtime::launch::RunStateSource::Port(events),
    };
    if let Some(external) =
        brokkr_runtime::launch::dispatched_run_state(source, run, repo, workspace)?
    {
        if external.exists() {
            return Ok(external);
        }
    }
    Ok(crate::folder::run_local(repo.unwrap_or(workspace))?)
}

/// `inspect --capability-call`: the one call `call_id` names in the run
/// `view` derives, with the provenance the view derived for it (decision
/// 0071 ruling 7), and the response its digest cites, opened and verified
/// in the run-local directory of the operated repository `repo`, resolved
/// as `ledger --repo` resolves it (operator ruling 2026-10-22), by the
/// runtime's one reader. With `json`, the view's call and the response's
/// own bytes, unparsed, in one envelope. No artifact path is taken from
/// the operator, nothing is fetched, and nothing is written but to `out`
/// (CR5).
fn print_call(
    (workspace, repo, run, loaded): (&Path, Option<&Path>, &str, &LoadedInspect),
    view: &brokkr_view::RunView,
    call_id: &str,
    json: bool,
    out: &mut dyn Write,
) -> Result<ExitCode> {
    let (call, evidence, recorded_at) = call_of(view, call_id)?;
    let sha256 = call.response_sha256.as_deref();
    let sha256 = sha256.ok_or(CallRefused::NoRetained)?;
    let run_local = call_run_local(workspace, repo, run, loaded)?;
    let root = artifact_root(&run_local);
    // A response retained before a retirement is named by the earliest
    // retirement sealed at or after it, current or superseded; one retained
    // after the last retirement is live evidence (decision 0105, H1).
    if let Some(retired) = retired_at(&root)?.covering(recorded_at) {
        return print_retired(call, evidence, &retired, json, out);
    }
    let bytes = brokkr_runtime::engine::artifacts::retained(&run_local, sha256)?;
    let response = shown(&bytes, std::io::stdout().is_terminal());
    if json {
        let parsed = serde_json::from_slice::<serde::de::IgnoredAny>(&bytes);
        parsed.map_err(|_| CallRefused::NotJson)?;
        let call = serde_json::to_string(call)?;
        write!(out, "{{\"call\":{call},\"response\":")?;
        out.write_all(&response)?;
        out.write_all(b"}\n")?;
    } else {
        let said = [&call.call_id, &evidence.cell.text, &evidence.response.text];
        let [id, line, digest] = said.map(|text| render::Safe::new(text));
        let (id, line, digest) = (id.as_str(), line.as_str(), digest.as_str());
        write!(
            out,
            "capability call {id}\n{line}\nresponse sha256 {digest}\n\n"
        )?;
        out.write_all(&response)?;
    }
    Ok(Exit::Completed.into())
}

/// Every retirement of the artifact root `root`, read from the host's
/// coordination root (decision 0105 ruling 5 and H1): empty where this
/// host names no HOME. A readout writes nothing.
fn retired_at(root: &Path) -> Result<RetirementHistory> {
    let Some(home) = std::env::var_os("HOME") else {
        return Ok(RetirementHistory::default());
    };
    let deadline = Instant::now() + Duration::from_secs(30);
    Ok(evidence::retirements(Path::new(&home), root, deadline)?)
}

/// What `inspect --capability-call` writes of a call whose artifact root
/// was retired: the provenance, and the retirement's words instead of the
/// bytes, never a corruption (decision 0105 ruling 5).
fn print_retired(
    call: &CapabilityCall,
    evidence: &CallEvidence,
    retired: &Retirement,
    json: bool,
    out: &mut dyn Write,
) -> Result<ExitCode> {
    let outcome = retired.outcome();
    let said = render::Safe::new(&outcome);
    if json {
        let call = serde_json::to_string(call)?;
        let retired = serde_json::to_string(retired)?;
        writeln!(out, "{{\"call\":{call},\"retirement\":{retired}}}")?;
        return Ok(Exit::Completed.into());
    }
    let provenance = [&call.call_id, &evidence.cell.text, &evidence.response.text];
    let [id, line, digest] = provenance.map(|text| render::Safe::new(text));
    let (id, line, digest) = (id.as_str(), line.as_str(), digest.as_str());
    write!(
        out,
        "capability call {id}\n{line}\nresponse sha256 {digest}\n\nresponse {}\n",
        said.as_str()
    )?;
    Ok(Exit::Completed.into())
}

/// `brokkr runs seats`: the seats block of `inspect`'s readout, on `out`.
pub(crate) fn seats(workspace: &Path, args: SeatsArgs, out: &mut dyn Write) -> Result<ExitCode> {
    seats_with(
        workspace,
        args,
        out,
        &run_pages::viewed,
        render::Style::detect_for,
    )
}

/// [`seats`], its run read by `read` and painted in the style `style`
/// reads for [`render::Width::Columns`]: `COLUMNS` where it is set, else
/// the default, never the terminal's own width (#1167).
fn seats_with(
    workspace: &Path,
    SeatsArgs { run, target, json }: SeatsArgs,
    out: &mut dyn Write,
    read: Reads<'_>,
    style: impl FnOnce(render::Width) -> render::Style,
) -> Result<ExitCode> {
    // A thin verb (design DD11): the journal `inspect` would
    // open, the view `inspect` would derive, and either the
    // seats block of `inspect`'s readout or `inspect --json`'s
    // own bytes. Nothing is derived here and no wire object is
    // versioned for the verb.
    let (view, ..) = load_inspect(
        workspace,
        target,
        (&run, Shows::of(json), &crate::now_rfc3339()),
        read,
    )?;
    if json {
        return print_served(view, out);
    }
    let style = style(render::Width::Columns);
    write!(out, "{}", render::seats(&view, &style))?;
    Ok(Exit::Completed.into())
}

/// `brokkr watch`: redraw a run live until it reaches a terminal status,
/// or for `watch_iteration_limit` frames when a test bounds it. On a
/// terminal, and not `--once`, it is the run view instead (#508).
pub(crate) fn watch(
    workspace: &Path,
    WatchArgs {
        run,
        target,
        once,
        interval_ms,
        no_view,
    }: WatchArgs,
    watch_iteration_limit: Option<usize>,
    viewer: &run_view::Viewer,
) -> Result<ExitCode> {
    let (source, run) = run_view::Watching::resolve(workspace, target.read(workspace)?, &run)?;
    let (stdin, stdout) = (viewer.terminal)();
    if !once && run_view::opens(stdin, stdout, no_view) {
        return source.watch(&run, viewer);
    }
    let style = render::Style::detect();
    let is_tty = std::io::stdout().is_terminal();
    let iterations = if once {
        1
    } else {
        watch_iteration_limit.unwrap_or(usize::MAX)
    };
    // Arm before the first head read. Frames coalesce a backlog at the
    // latest verified head, including after a missed wake.
    let mut feed = if iterations > 1 {
        match &source {
            run_view::Watching::Sqlite(db) => open_journal(db, Access::Read)
                .ok()
                .and_then(|store| SqlitePorts::new(&store).subscriber())
                .and_then(|open| open().ok()),
            run_view::Watching::Port(_) => None,
        }
    } else {
        None
    };
    watch_loop(
        &source,
        &run,
        interval_ms,
        crate::WatchFrames::new(is_tty, &style, &mut std::io::stdout(), &mut now_rfc3339),
        &mut |ms| {
            let timeout = Duration::from_millis(ms);
            if !feed
                .as_mut()
                .is_some_and(|reader| reader.wait(timeout).is_ok())
            {
                std::thread::sleep(timeout);
            }
        },
        iterations,
    )
}

/// `brokkr runs replay`: rebuild state from the journal twice and compare.
pub(crate) fn replay(
    workspace: &Path,
    RunReadArgs { run, target }: RunReadArgs,
) -> Result<ExitCode> {
    let events = match target.read(workspace)? {
        Source::Sqlite(journal) => {
            let store = open_journal(&journal.journal(workspace)?, Access::Read)?;
            store.load(&selector::resolve_run(&store, &run)?)?
        }
        Source::Port(port) => port.selected(&run)?.1,
    };
    let first = format!("{:?}", fold(&events)?);
    let second = format!("{:?}", fold(&events)?);
    anyhow::ensure!(first == second, "replay was not deterministic");
    let state = fold(&events)?;
    println!(
        "{}",
        serde_json::to_string_pretty(&crate::json_document::Replay {
            chain: "verified",
            events: events.len(),
            replay: "deterministic",
            state: brokkr_view::summary(&state, &events),
        })?
    );
    Ok(Exit::Completed.into())
}

/// `brokkr runs`: one line per run, the fleet's sections in order and
/// each by last activity — grouped by realm when the world has several
/// hearths. One hearth is read a page at a time (decision 0089).
pub(crate) fn runs(workspace: &Path, args: RunsArgs) -> Result<ExitCode> {
    let RunsArgs {
        read:
            ReadViewArgs {
                target:
                    TargetArgs {
                        journal: JournalArgs { realms, db },
                        store,
                        secrets_file,
                    },
                json,
            },
        limit,
        after,
        run,
        ending,
        needs_operator,
        hide_settled,
    } = args;
    let filter = fleet::Filter {
        ending,
        needs_operator,
        hide_settled,
    };
    let now = now_rfc3339();
    let ask = PortRunsAsk {
        json,
        limit,
        after: after.as_ref(),
        run: run.as_deref(),
        filter,
        now: &now,
    };
    let db = match port_read::maybe_runs_port(
        (workspace, realms.as_deref()),
        (store.as_deref(), db, secrets_file.as_deref()),
        ask,
    )? {
        Ok(code) => return Ok(code),
        Err(db) => db,
    };
    let hearths = hearths_of(workspace, realms.clone(), db.clone())?;
    // A world with several hearths lists each one under its own
    // realm; a world with one is listed under the same heading, down to
    // opening its journal the way it always has.
    if hearths.len() > 1 {
        anyhow::ensure!(
            limit.is_none() && after.is_none() && run.is_none(),
            "--limit, --after and --run page one hearth's runs, and this world has {} hearths: \
             name one journal with --db",
            hearths.len()
        );
        return runs_fleet(&hearths, (json, filter));
    }
    let hearth = hearths
        .into_iter()
        .next()
        .expect("a world resolves to at least one hearth");
    let named = (hearth.journal.as_path(), hearth.label());
    let style = render::Style::detect();
    let out = &mut std::io::stdout().lock();
    if let Some(run) = run {
        hearth_run((named.0, &named.1), (&run, json), &style, out)?;
        return Ok(Exit::Completed.into());
    }
    let called = fleet::Called {
        db: db.as_deref(),
        realms: realms.as_deref(),
    };
    let asked = (json, limit, after.as_ref());
    hearth_runs((named.0, &named.1), asked, (filter, called), &style, out)?;
    Ok(Exit::Completed.into())
}

/// `brokkr runs --run <id>` over the journal at `db`, of realm `realm`:
/// one run's row, the same `RunRow` the paged read lists, as JSON when
/// asked, else under the heading that counts it and over how it ended
/// (decision 0064 ruling 6); refused by name when the id names no run.
/// The derivation is brokkr-view's; this verb only asks its own hearth
/// for the run.
pub(crate) fn hearth_run(
    (db, realm): (&Path, &str),
    (run_id, json): (&str, bool),
    style: &render::Style,
    out: &mut impl Write,
) -> Result<()> {
    let store = open_journal(db, Access::Read)?;
    let now = now_rfc3339();
    let view = brokkr_view::RunsView::of(vec![fleet::one(&store, run_id, &now)?]);
    if json {
        writeln!(out, "{}", serde_json::to_string_pretty(&view)?)?;
    } else {
        let journal = db.display().to_string();
        let framed = render::framed_runs(&view, (realm, &journal), &now, style);
        out.write_all(framed.as_bytes())?;
    }
    Ok(())
}

/// `brokkr runs` over one hearth's journal at `db`, of realm `realm`,
/// written to `out`: every run `filter` keeps, or the page of them `limit`
/// and `after` ask for, as JSON when asked, its next page's command
/// `called` as this one was.
pub(crate) fn hearth_runs(
    (db, realm): (&Path, &str),
    (json, limit, after): (bool, Option<u32>, Option<&brokkr_view::Cursor>),
    (filter, called): (fleet::Filter, fleet::Called<'_>),
    style: &render::Style,
    out: &mut impl std::io::Write,
) -> Result<()> {
    let before = fleet::Journal::at(db);
    let store = open_journal(db, Access::Read)?;
    // A fleet listing survives one corrupt journal: that run
    // becomes a quarantined row carrying the refusal's own words,
    // and the rest of the fleet is still listed. The journal is
    // never touched — the refusal is reported. Read a page at a time
    // from the summary; a journal the summary does not page yet is read
    // the kept way (#744). A refresh reads at most a page and one ahead
    // of the runs behind the summary whole and counts the rest; the
    // listing of every run keys the rest and lists each at its place, all
    // of it one read of the journal (ruling 6).
    let now = now_rfc3339();
    let every = limit.is_none() && after.is_none();
    let journal = db.display().to_string();
    fleet::list_hearth(&store, (before, &now), every, |listing| {
        let listing = listing.filtered(filter);
        match (limit, after) {
            (None, None) if json => listing.every_json(out),
            (None, None) => listing.every_text(out, (realm, &journal), style),
            (limit, after) => {
                let limit = limit.map_or(fleet::PAGE_ROWS, |limit| limit as usize);
                listing.one(
                    out,
                    (after, limit),
                    json,
                    (called, (realm, &journal)),
                    style,
                )
            }
        }
    })
}

/// `brokkr runs` over several hearths: each journal's runs under its
/// realm, a hearth at a time and each a page at a time (decision 0089).
fn runs_fleet(hearths: &[Hearth], asked: (bool, fleet::Filter)) -> Result<ExitCode> {
    let style = render::Style::detect();
    let now = now_rfc3339();
    let out = &mut std::io::stdout().lock();
    fleet::list_world(hearths, asked, (&now, &style), out)?;
    Ok(Exit::Completed.into())
}

/// `brokkr system realms`: the world, each realm with its path, branch and HEAD.
pub(crate) fn realms(
    workspace: &Path,
    RealmsArgs { realms, db, json }: RealmsArgs,
) -> Result<ExitCode> {
    // `inspect`, not `resolve`: `realms` is a read surface with no
    // writes (decision 0023 ruling 6), and a readout that refuses
    // to describe the world because one contract moved is at its
    // least useful in exactly the world an operator typed it in.
    // The crossing lines below say which pin moved instead.
    let Invocation { world, journal, .. } = Invocation::inspect(workspace, realms, db)?.announce();
    let world = world.ok_or_else(|| {
        anyhow::anyhow!(
            "no map: this workspace has no {}/{map} or ./{map} and none was named with --realms",
            brokkr_runtime::places::FOLDER,
            map = brokkr_core::realms::DEFAULT_MAP_FILE
        )
    })?;
    let rows = realms::rows(&world);
    let source = world.source.display().to_string();
    let journal = journal.display().to_string();
    if json {
        println!(
            "{}",
            serde_json::to_string_pretty(&realms::view(&source, &journal, &rows))?
        );
    } else {
        print!(
            "{}",
            realms::render(&source, &journal, &rows, realms::per_realm(&world, &rows))
        );
    }
    Ok(Exit::Completed.into())
}

/// `brokkr runs compare`: two runs' aligned outcomes.
pub(crate) fn compare(
    workspace: &Path,
    CompareArgs {
        run_a,
        run_b,
        target,
    }: CompareArgs,
) -> Result<ExitCode> {
    match target.read(workspace)? {
        Source::Sqlite(journal) => compare::compare(&run_a, &run_b, &journal.journal(workspace)?)?,
        Source::Port(port) => compare::compare_port(&port, [&run_a, &run_b])?,
    }
    Ok(Exit::Completed.into())
}

mod verdicts;
#[cfg(test)]
use verdicts::VERDICT_ROWS;
use verdicts::{verdict_rows, VerdictRows};

#[cfg(test)]
mod tests;
