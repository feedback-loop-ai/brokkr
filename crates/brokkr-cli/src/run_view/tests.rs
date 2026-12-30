//! One run, one view (#508), at its seams: whether a verb opens the
//! view, a real drive beside a view however it closes, what each close
//! says and does, Ctrl+C raised as SIGINT, and `brokkr watch`'s view.
//! No pseudo-terminal crate is in the lockfile, so the terminal is the
//! viewer's injected answer, and the shell's own keys are proved under
//! `TestBackend` in `tui::view_tests`.

use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use brokkr_core::EventType;
use brokkr_runtime::{Bundle, EngineError};
use brokkr_store::Store;
use serde_json::json;

use super::*;
use crate::cli_args::ResumeArgs;
use crate::tests::{at, bundled, running_store, stage_hands_free_fast, stopped_mid_flight_copy};
use crate::tests::{watching, workspace};
use crate::verbs::receipt::{
    tests::{rewrite, signing},
    ReceiptError, Signer,
};
use crate::verbs::{delivery, readouts};

/// The view opens on a terminal, stdin and stdout both, and nowhere
/// else; `--no-view` keeps today's output even there.
#[test]
fn the_view_opens_on_a_terminal_both_ways_and_never_under_no_view() {
    let every = [false, true];
    let opened: Vec<(bool, bool, bool)> = every
        .iter()
        .flat_map(|stdin| every.iter().map(move |stdout| (*stdin, *stdout)))
        .flat_map(|(stdin, stdout)| every.map(|no_view| (stdin, stdout, no_view)))
        .filter(|(stdin, stdout, no_view)| opens(*stdin, *stdout, *no_view))
        .collect();
    assert_eq!(opened, [(true, true, false)]);
}

fn refused() -> std::io::Result<()> {
    Err(std::io::Error::other("the signal was refused"))
}

static RAISED: AtomicUsize = AtomicUsize::new(0);

fn raised() -> std::io::Result<()> {
    RAISED.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

/// What each close of a view over a driven run says on stderr: nothing
/// once the run ended, how to open the view again after `q`, what Ctrl+C
/// does before it is handed to the engine and why it was not when it
/// could not be, and why a view that did not stay open closed.
#[test]
fn each_close_says_what_became_of_the_run() {
    let said_on = |closed: Result<Closed>, interrupt: fn() -> std::io::Result<()>| {
        let mut out = Vec::new();
        said(closed, "run-1", interrupt, &mut out);
        String::from_utf8(out).unwrap()
    };
    assert_eq!(said_on(Ok(Closed::Ended), refused), "");
    assert_eq!(
        said_on(Ok(Closed::Quit), refused),
        "the view closed; run run-1 keeps driving here. Open it again with: \
         brokkr tui --run run-1\n"
    );
    let stopping =
        "Ctrl+C: run run-1 stops here as SIGINT stops it, unless this process ignores SIGINT\n";
    assert_eq!(said_on(Ok(Closed::Interrupted), raised), stopping);
    assert_eq!(RAISED.load(Ordering::SeqCst), 1, "Ctrl+C was handed on");
    assert_eq!(
        said_on(Ok(Closed::Interrupted), refused),
        format!(
            "{stopping}Ctrl+C could not stop run run-1 (the signal was refused); it keeps \
             driving here. Stop it with: brokkr runs operator stop --run run-1 --cause \
             <cause> --reason <why>\n"
        )
    );
    let small = Err(anyhow::anyhow!("this terminal is 50×10"));
    assert_eq!(
        said_on(small, refused),
        "the view did not stay open: this terminal is 50×10; run run-1 keeps driving here\n"
    );
}

/// The drive's ending comes back only once the view beside it has
/// closed, and the view is told when the drive has returned: so a view
/// holding its final frame holds the summary until its key. A view that
/// panics does not take the run's ending with it, and a drive that
/// panics has unwound for its view, which closes at once, its panic
/// carried on once the view has closed.
#[test]
fn the_drive_ends_before_its_view_and_the_summary_waits_for_it() {
    let order = Mutex::new(Vec::new());
    let end = beside(
        || {
            order.lock().unwrap().push("drove");
            7
        },
        |ended| {
            let closed = match awaited(&ended) {
                Some(DriveEnd::Returned) => "view closed on the end",
                Some(DriveEnd::Unwound) => "view closed on a panic",
                None => "view gave up waiting",
            };
            order.lock().unwrap().push(closed);
        },
    );
    order.lock().unwrap().push("summary");
    assert_eq!(end, 7);
    let wanted = ["drove", "view closed on the end", "summary"];
    assert_eq!(*order.lock().unwrap(), wanted);
    let end = beside(|| 8, |_| panic!("a view that panics"));
    assert_eq!(end, 8);
    let seen = Mutex::new(None);
    let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        beside(
            || -> u8 { panic!("a drive that panics") },
            |ended| *seen.lock().unwrap() = awaited(&ended),
        )
    }));
    let panic = unwound.unwrap_err();
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"a drive that panics"));
    let seen = *seen.lock().unwrap();
    assert_eq!(
        seen,
        Some(DriveEnd::Unwound),
        "the view saw the drive unwind"
    );
}

const ROLE: &str = "BROKKR_RUN_VIEW_TEST_ROLE";

/// The part this test binary plays when a test re-executes it. Run on
/// its own, it plays none.
#[test]
#[ignore = "played only when a test re-executes this binary"]
fn role() {
    if std::env::var(ROLE).as_deref() == Ok("interrupt") {
        interrupt().unwrap();
    }
    if let Some(dir) = std::env::var_os("BROKKR_TEST_RESUME_DIR") {
        let dir = Path::new(&dir);
        let run = std::env::var(ROLE).unwrap();
        if run == "gap" || run == "swapped" {
            let mut engine = resume_engine(dir, &run);
            let mut keys = signing(dir).0;
            let receipts = dir.join("receipts");
            if run == "swapped" {
                keys.receipt_dir = Some(receipts.clone());
            }
            let signer = Signer::load(keys).unwrap();
            let viewer = Viewer {
                terminal: on_a_terminal,
                ..PRODUCTION
            };
            let result = drive_with(&mut engine, false, &viewer, signer, |_, watched| {
                let Watched::Driven(ended) = watched else {
                    unreachable!()
                };
                assert_eq!(awaited(&ended), Some(DriveEnd::Returned));
                if run == "swapped" {
                    std::fs::rename(&receipts, dir.join("moved")).unwrap();
                    std::fs::create_dir(&receipts).unwrap();
                }
                eprintln!("view closed");
                Ok(Closed::Ended)
            });
            if run == "swapped" {
                assert_eq!(result.unwrap(), ExitCode::from(3));
                return;
            }
            let error = result.unwrap_err();
            assert!(
                matches!(error.downcast_ref(), Some(ReceiptError::Io(err)) if err.kind() == std::io::ErrorKind::AlreadyExists)
            );
            return;
        }
        let mut args = resume_args(dir, &run, false);
        let (viewer, expected) = if dir.join("seed").exists() {
            args.signing = signing(dir).0;
            (PRODUCTION, ExitCode::from(2))
        } else {
            (
                Viewer {
                    terminal: on_a_terminal,
                    console: classify_when_held,
                    ..PRODUCTION
                },
                ExitCode::from(3),
            )
        };
        assert_eq!(
            delivery::resume(&workspace(), args, &viewer).unwrap(),
            expected
        );
    }
}

/// Ctrl+C in the view is the SIGINT a terminal sends outside raw mode,
/// raised at this process, so the engine's stop handler meets it as it
/// would meet the operator's own: unhandled, it ends the process as the
/// signal does, and the shell reads 128 plus SIGINT. Ignored, as under
/// `nohup`, it returns, which is how its raise is measured at all.
#[test]
fn ctrl_c_is_raised_as_the_sigint_a_terminal_sends() {
    use std::os::unix::process::CommandExt;
    let played = |prelude: &str| {
        let script = format!("{prelude}\"$0\" --exact run_view::tests::role --ignored; exit $?");
        let mut command = Command::new("sh");
        command
            .args(["-c", &script])
            .arg(std::env::current_exe().unwrap())
            .env(ROLE, "interrupt")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        // Reset SIGINT to SIG_DFL in the child before exec so a runner that
        // inherited SIG_IGN still proves the unhandled case; `trap '' INT`
        // re-ignores it for the second assertion.
        // SAFETY: `libc::signal(SIGINT, SIG_DFL)` is async-signal-safe and
        // touches only the forked child before exec.
        unsafe {
            command.pre_exec(|| {
                libc::signal(libc::SIGINT, libc::SIG_DFL);
                Ok(())
            });
        }
        command.status().unwrap().code()
    };
    assert_eq!(played(""), Some(130));
    assert_eq!(played("trap '' INT; "), Some(0));
}

/// A view a driven run opened: the journal and the run it was opened on,
/// its hearth, and whether it saw the drive end.
type Opened = (PathBuf, Option<String>, usize, bool);

/// The views driven runs opened in these tests.
static OPENED: Mutex<Vec<Opened>> = Mutex::new(Vec::new());

fn on_a_terminal() -> (bool, bool) {
    (true, true)
}

/// A view opened on `run` over `hearths`, recorded with whether the
/// drive beside it had ended.
fn record(hearths: &[Hearth], run: Option<String>, tab: usize, watched: &Watched) {
    let ended = match watched {
        Watched::Driven(ended) => ended.get().is_some(),
        Watched::Console | Watched::Journal(_) => false,
    };
    let opened = (hearths[0].journal.clone(), run, tab, ended);
    OPENED.lock().unwrap().push(opened);
}

/// How the drive ended, once it has within a bound every drive in these
/// tests keeps: how a view holding its final frame waits for the drive.
fn awaited(ended: &OnceLock<DriveEnd>) -> Option<DriveEnd> {
    let deadline = Instant::now() + Duration::from_secs(30);
    while ended.get().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    ended.get().copied()
}

/// The final frame held: the view closes on the operator's key once the
/// drive beside it has returned.
fn holding(
    hearths: Vec<Hearth>,
    run: Option<String>,
    tab: usize,
    watched: Watched,
) -> Result<Closed> {
    if let Watched::Driven(ended) = &watched {
        awaited(ended);
    }
    record(&hearths, run, tab, &watched);
    Ok(Closed::Ended)
}

/// `q` at once.
fn quitting(hearths: Vec<Hearth>, run: Option<String>, tab: usize, _: Watched) -> Result<Closed> {
    record(&hearths, run, tab, &Watched::Console);
    Ok(Closed::Quit)
}

/// Ctrl+C at once.
fn interrupting(
    hearths: Vec<Hearth>,
    run: Option<String>,
    tab: usize,
    _: Watched,
) -> Result<Closed> {
    record(&hearths, run, tab, &Watched::Console);
    Ok(Closed::Interrupted)
}

static INTERRUPTS: AtomicUsize = AtomicUsize::new(0);

/// The engine's stop path, standing in: the run keeps driving, so the
/// test reads its ending.
fn counted() -> std::io::Result<()> {
    INTERRUPTS.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

/// Runs stopped mid-flight under the hands-free fast bundle, each with
/// an operator stop its resume concludes before any seat is spawned: the
/// bundle staged in `dir`, and the journal holding them.
fn staged_bundle(dir: &Path) -> Bundle {
    let staged = stage_hands_free_fast(dir, "viewed-hands-free", false);
    Bundle::compile_with(
        &staged,
        &workspace().join("agents"),
        &workspace().join("adapters"),
    )
    .unwrap()
}

fn stopped_runs(dir: &Path, runs: &[&str]) -> (PathBuf, PathBuf) {
    let compiled = staged_bundle(dir);
    let charters = brokkr_runtime::bundle::charters_intact(&compiled).unwrap();
    let db = dir.join("forge.db");
    for run in runs {
        stopped_mid_flight_copy(&db, run, &compiled.manifest, Some(&charters));
    }
    (dir.join("viewed-hands-free"), db)
}

/// `brokkr resume --run <run>` of a run [`stopped_runs`] staged in `dir`.
fn resumed(dir: &Path, run: &str, no_view: bool, viewer: &Viewer) -> ExitCode {
    delivery::resume(&workspace(), resume_args(dir, run, no_view), viewer).unwrap()
}

fn resume_args(dir: &Path, run: &str, no_view: bool) -> ResumeArgs {
    let (staged, db) = (dir.join("viewed-hands-free"), dir.join("forge.db"));
    ResumeArgs {
        delivery: crate::DeliveryArgs {
            secrets_file: Some(dir.join("secrets.env")),
            ..bundled(staged)
        },
        run: run.into(),
        journal: at(&db),
        repo: Some(dir.to_path_buf()),
        no_view,
        ..Default::default()
    }
}

fn signed_resume(dir: &Path) -> (ResumeArgs, PathBuf, PathBuf) {
    let run = "signed";
    let (_, db) = stopped_runs(dir, &[run]);
    let events = Store::open(&db).unwrap().load(run).unwrap();
    signed_args(dir, run, &events)
}

fn signed_args(
    dir: &Path,
    run: &str,
    events: &[brokkr_core::EventEnvelope],
) -> (ResumeArgs, PathBuf, PathBuf) {
    let (keys, public) = signing(dir);
    let signer = Signer::load(crate::cli_args::SigningArgs {
        sign_key: keys.sign_key.clone(),
        receipt_dir: keys.receipt_dir.clone(),
    })
    .unwrap()
    .unwrap();
    let prior = signer.publish(&fold(events).unwrap(), events).unwrap();
    let mut args = resume_args(dir, run, false);
    args.signing = keys;
    (args, prior, public)
}

#[test]
fn signed_resume_refuses_a_rehashed_store_before_driving() {
    let dir = tempfile::tempdir().unwrap();
    let (args, prior, _) = signed_resume(dir.path());
    let db = dir.path().join("forge.db");
    let store = brokkr_store::Store::open(&db).unwrap();
    let mut events = store.load(&args.run).unwrap();
    rewrite(&mut events);
    install_rewritten(&db, &events);
    assert_refused(args, &prior, &events);
}

fn install_rewritten(db: &Path, events: &[brokkr_core::EventEnvelope]) {
    let sql = rusqlite::Connection::open(db).unwrap();
    let trigger: String = sql
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name = 'events_append_only_update'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    sql.execute_batch("DROP TRIGGER events_append_only_update")
        .unwrap();
    for event in events {
        sql.execute(
            "UPDATE events SET envelope = ?1, event_hash = ?2 WHERE run_id = ?3 AND seq = ?4",
            rusqlite::params![
                serde_json::to_string(event).unwrap(),
                event.event_hash,
                event.run_id,
                event.seq
            ],
        )
        .unwrap();
    }
    sql.execute_batch(&trigger).unwrap();
}

fn assert_refused(args: ResumeArgs, prior: &Path, events: &[brokkr_core::EventEnvelope]) {
    let dir = prior.parent().unwrap();
    let store = Store::open(&dir.join("forge.db")).unwrap();
    let rewritten = store.load(&args.run).unwrap();
    assert_eq!(
        fold(&rewritten).unwrap().last_hash,
        events.last().unwrap().event_hash
    );
    assert_eq!(
        store.head_hash(&args.run).unwrap().1,
        events.last().unwrap().event_hash
    );
    let error = delivery::resume(&workspace(), args, &PRODUCTION).unwrap_err();
    assert!(
        matches!(error.downcast_ref(), Some(ReceiptError::PrefixChanged)),
        "{error:#}"
    );
    assert_eq!(store.load(&events[0].run_id).unwrap().len(), events.len());
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|path| {
            path.extension()
                .is_some_and(|ext| ext == "ndjson" || ext == "sig")
        })
        .collect();
    files.sort();
    assert_eq!(
        files,
        [prior.to_path_buf(), prior.with_extension("ndjson.sig")]
    );
}

fn started(dir: &Path) -> (Store, String) {
    let db = dir.join("forge.db");
    let engine = Engine::start(
        Store::open(&db).unwrap(),
        staged_bundle(dir),
        "test",
        Some(dir.into()),
    )
    .unwrap();
    let run = engine.run_id.clone();
    drop(engine);
    (Store::open(&db).unwrap(), run)
}

#[test]
fn signed_resume_refuses_forged_completion() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, run) = started(dir.path());
    let (args, prior, _) = signed_args(dir.path(), &run, &store.load(&run).unwrap());
    store
        .append_next(&run, EventType::RunCompleted, json!({}), None, None)
        .unwrap();
    let events = store.load(&run).unwrap();
    assert_eq!(
        fold(&events).unwrap().run.status(),
        brokkr_core::fold::Status::Completed
    );
    assert_refused(args, &prior, &events);
}

#[test]
fn signed_resume_refuses_rewritten_tail_after_checkpoint_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let bundle = staged_bundle(dir.path());
    let charters = brokkr_runtime::bundle::charters_intact(&bundle).unwrap();
    let db = dir.path().join("forge.db");
    crate::tests::stopped_mid_flight_prefix(&db, "signed", &bundle.manifest, Some(&charters), 30);
    let mut events = Store::open(&db).unwrap().load("signed").unwrap();
    let (args, prior, _) = signed_args(dir.path(), "signed", &events[..10]);
    let (_, latest, _) = signed_args(dir.path(), "signed", &events);
    std::fs::remove_file(latest.with_extension("ndjson.sig")).unwrap();
    std::fs::remove_file(latest).unwrap();
    rewrite(&mut events[10..]);
    install_rewritten(&db, &events[10..]);
    assert_refused(args, &prior, &events);
}

#[test]
fn signed_resume_checks_the_lock_and_first_turn() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, run) = started(dir.path());
    let (args, prior, _) = signed_args(dir.path(), &run, &store.load(&run).unwrap());
    let mut engine = resume_engine(dir.path(), &run);
    let mut signer = Signer::load(signing(dir.path()).0).unwrap().unwrap();
    let history = engine.pin_resume_history().unwrap();
    let seq = history.last().unwrap().seq;
    signer.resume(history).unwrap();
    store
        .append_next(&run, EventType::RunCompleted, json!({}), None, None)
        .unwrap();
    let error = delivery::resume(&workspace(), args, &PRODUCTION).unwrap_err();
    assert!(
        matches!(
            error.downcast_ref(),
            Some(brokkr_runtime::launch::LaunchError::Engine(
                EngineError::RunLock(brokkr_runtime::RunLockError::Driven { .. })
            ))
        ),
        "{error:#}"
    );
    assert!(matches!(engine.drive(), Err(EngineError::Store(
        brokkr_store::StoreError::HeadMoved { expected_seq, found_seq }
    )) if expected_seq == seq && found_seq == seq + 1));
    assert!(engine.pin_resume_history().is_none());
    assert_eq!(store.load(&run).unwrap().len(), seq as usize + 1);
    assert!(prior.with_extension("ndjson.sig").exists());
}

fn resume_engine(dir: &Path, run: &str) -> Engine {
    Engine::resume(
        Store::open(&dir.join("forge.db")).unwrap(),
        staged_bundle(dir),
        run,
        Some(dir.into()),
    )
    .unwrap()
}

fn run_child(dir: &Path, run: &str) -> std::process::Output {
    let output = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "run_view::tests::role",
            "--ignored",
            "--nocapture",
        ])
        .env(ROLE, run)
        .env("BROKKR_TEST_RESUME_DIR", dir)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    output
}

fn printed_summary(dir: &Path, run: &str) -> serde_json::Value {
    let output = run_child(dir, run);
    let stdout = std::str::from_utf8(&output.stdout).unwrap();
    let start = stdout.find('{').unwrap();
    let end = stdout.rfind('}').unwrap();
    serde_json::from_str(&stdout[start..=end]).unwrap()
}

#[test]
fn publication_failure_still_reports_the_anchor_gap() {
    let dir = tempfile::tempdir().unwrap();
    let (_, db) = stopped_runs(dir.path(), &["gap"]);
    let mut engine = resume_engine(dir.path(), "gap");
    let end = engine.drive().unwrap();
    let events = Store::open(&db).unwrap().load("gap").unwrap();
    assert_eq!(end.state.seq, events.len() as u64);
    signed_args(dir.path(), "gap", &events);
    let output = run_child(dir.path(), "gap");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.starts_with("view closed\nanchor gap for gap: git "),
        "{stderr}"
    );
}

#[test]
fn signed_path_is_suppressed_after_a_held_view_directory_swap() {
    let dir = tempfile::tempdir().unwrap();
    stopped_runs(dir.path(), &["swapped"]);
    let receipts = dir.path().join("receipts");
    std::fs::create_dir(&receipts).unwrap();
    let output = run_child(dir.path(), "swapped");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.starts_with("view closed\nanchor gap for swapped: git "),
        "{stderr}"
    );
    assert!(!stderr.contains("signed journal:"), "{stderr}");
    assert_eq!(std::fs::read_dir(receipts).unwrap().count(), 0);
    assert_eq!(
        std::fs::read_dir(dir.path().join("moved")).unwrap().count(),
        2
    );
}

#[test]
fn signed_parked_resume_reuses_the_pair_and_prints_the_summary() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, run) = started(dir.path());
    let park = brokkr_core::park::Park::ruled("waiting");
    store
        .append_next(
            &run,
            EventType::RunParked,
            park.payload(json!({})),
            None,
            None,
        )
        .unwrap();
    let events = store.load(&run).unwrap();
    let (_, prior, _) = signed_args(dir.path(), &run, &events);
    let pair = [prior.clone(), prior.with_extension("ndjson.sig")];
    let read = || {
        pair.each_ref().map(|file| {
            (
                std::fs::metadata(file).unwrap().ino(),
                std::fs::read(file).unwrap(),
            )
        })
    };
    let before = read();
    let state = fold(&events).unwrap();
    assert_eq!(
        printed_summary(dir.path(), &run),
        crate::summarize(&state, &events)
    );
    assert_eq!(read(), before);
    assert_eq!(store.load(&run).unwrap().len(), events.len());
}

#[test]
fn unsigned_summary_includes_classification_while_the_view_is_held() {
    let dir = tempfile::tempdir().unwrap();
    let (_, db) = stopped_runs(dir.path(), &["held"]);
    let summary = printed_summary(dir.path(), "held");
    let events = Store::open(&db).unwrap().load("held").unwrap();
    assert_eq!(summary["ending"], "withdrawn");
    assert_eq!(summary["seq"], events.len() - 1);
}

fn classify_when_held(
    hearths: Vec<Hearth>,
    run: Option<String>,
    _: usize,
    watched: Watched,
) -> Result<Closed> {
    let Watched::Driven(ended) = watched else {
        panic!("expected drive")
    };
    assert_eq!(awaited(&ended), Some(DriveEnd::Returned));
    classify(&hearths[0].journal, &run.unwrap())?;
    Ok(Closed::Ended)
}

fn classify(db: &Path, run: &str) -> Result<()> {
    let mut store = Store::open(db)?;
    let cited = brokkr_store::Store::open_read_only(db)?;
    brokkr_runtime::operator_classify(
        &mut store,
        &cited,
        run,
        &brokkr_runtime::Named {
            operator: "operator",
            reason: "withdrawn during the final frame",
            cause: brokkr_runtime::Cause {
                ending: brokkr_core::ending::Ending::Withdrawn,
                by_realm: None,
                by_run: None,
                by_ref: None,
            },
        },
    )?;
    Ok(())
}

#[test]
fn signed_publication_uses_the_returned_prefix_after_classification() {
    let dir = tempfile::tempdir().unwrap();
    let (args, _, public) = signed_resume(dir.path());
    let db = dir.path().join("forge.db");
    let mut engine = resume_engine(dir.path(), &args.run);
    let mut signer = Signer::load(args.signing).unwrap().unwrap();
    signer.resume(engine.pin_resume_history().unwrap()).unwrap();
    let code = drive_to_end(&mut engine, Some(signer), |engine| {
        let end = engine.drive()?;
        classify(&db, &engine.run_id).unwrap();
        Ok(end)
    })
    .unwrap();
    assert_eq!(code, ExitCode::from(3));
    verify_classified_prefix(dir.path(), public);
}

#[test]
fn signed_resume_keeps_the_stopped_receipt_when_the_view_classifies() {
    let dir = tempfile::tempdir().unwrap();
    let (args, _, public) = signed_resume(dir.path());
    let viewer = Viewer {
        terminal: on_a_terminal,
        console: classify_when_held,
        ..PRODUCTION
    };
    assert_eq!(
        delivery::resume(&workspace(), args, &viewer).unwrap(),
        ExitCode::from(3)
    );
    verify_classified_prefix(dir.path(), public);
}

fn verify_classified_prefix(dir: &Path, public: PathBuf) {
    let store = Store::open(&dir.join("forge.db")).unwrap();
    let mut events = store.load("signed").unwrap();
    let annotation = events.pop().unwrap();
    assert_eq!(annotation.payload["command"], "classify");
    let file = dir.join(format!(
        "{}-{}.ndjson",
        brokkr_core::canonical::sha256_bytes(b"signed"),
        events.len()
    ));
    let captured = std::fs::read_to_string(&file).unwrap();
    let expected = brokkr_store::ports::export_canonical_ndjson(&events).unwrap();
    assert!(captured == expected, "the receipt must end before classify");
    assert_eq!(
        crate::verbs::exchange::verify_run(crate::cli_args::VerifyRunArgs {
            file: Some(file),
            db: None,
            verify_key: Some(public),
            key_id: None,
        })
        .unwrap(),
        ExitCode::SUCCESS
    );
}

/// `brokkr resume` on a terminal opens the view on its run's journal and
/// drives beside it to the run's own exit, whichever way the view
/// closes: held on its final frame until the drive has returned, closed
/// by `q` with the run left driving, or by Ctrl+C handed to the stop
/// path. `--no-view` there opens none.
#[test]
fn resume_on_a_terminal_drives_beside_its_view_whichever_way_it_closes() {
    let dir = tempfile::tempdir().unwrap();
    let runs = ["held", "quit", "interrupted", "plain"];
    let (_, db) = stopped_runs(dir.path(), &runs);
    let viewing = |console| Viewer {
        terminal: on_a_terminal,
        console,
        browse: super::browse,
        console_port: super::console_port,
        interrupt: counted,
    };
    let stopped = ExitCode::from(3);
    assert_eq!(
        resumed(dir.path(), "held", false, &viewing(holding)),
        stopped
    );
    assert_eq!(
        resumed(dir.path(), "quit", false, &viewing(quitting)),
        stopped
    );
    let viewer = viewing(interrupting);
    assert_eq!(resumed(dir.path(), "interrupted", false, &viewer), stopped);
    assert_eq!(
        resumed(dir.path(), "plain", true, &viewing(holding)),
        stopped
    );
    let opened: Vec<_> = OPENED.lock().unwrap().clone();
    let opened: Vec<_> = opened.into_iter().filter(|view| view.0 == db).collect();
    let on = |run: &str, ended| (db.clone(), Some(run.to_string()), 0, ended);
    assert_eq!(
        opened,
        [
            on("held", true),
            on("quit", false),
            on("interrupted", false)
        ]
    );
    assert_eq!(INTERRUPTS.load(Ordering::SeqCst), 1);
}

/// The runs `brokkr watch`'s view was opened on, and what it watched.
static WATCHED: Mutex<Vec<(Option<String>, String)>> = Mutex::new(Vec::new());

fn watched_view(_: Vec<Hearth>, run: Option<String>, _: usize, watched: Watched) -> Result<Closed> {
    let watching = match watched {
        Watched::Journal(run) => run,
        Watched::Console | Watched::Driven(_) => String::new(),
    };
    WATCHED.lock().unwrap().push((run, watching));
    Ok(Closed::Quit)
}

/// `brokkr watch` on a terminal opens the view watching its run's own
/// journal, and exits as its frames would have: with a stopped run's
/// own code, and as running while the run runs. `--once` and
/// `--no-view` keep the frames there.
#[test]
fn watch_on_a_terminal_is_the_run_view_and_exits_as_its_frames_would() {
    let dir = tempfile::tempdir().unwrap();
    let (_, db) = stopped_runs(dir.path(), &["ended"]);
    resumed(dir.path(), "ended", true, &PRODUCTION);
    running_store(&db, "running");
    let viewer = Viewer {
        terminal: on_a_terminal,
        console: watched_view,
        browse: super::browse,
        console_port: super::console_port,
        interrupt: refused,
    };
    let watch = |run: &str, once: bool, no_view: bool| {
        let mut args = watching(run, &db, once, 100);
        args.no_view = no_view;
        readouts::watch(&workspace(), args, Some(1), &viewer).unwrap()
    };
    assert_eq!(watch("ended", false, false), ExitCode::from(3));
    assert_eq!(watch("running", false, false), ExitCode::from(1));
    assert_eq!(watch("running", true, false), ExitCode::from(1));
    assert_eq!(watch("running", false, true), ExitCode::from(1));
    let named = |run: &str| (Some(run.to_string()), run.to_string());
    assert_eq!(*WATCHED.lock().unwrap(), [named("ended"), named("running")]);
}

static PORT_OPENED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn port_holding(
    _: &crate::store_target::journal::PortTarget,
    run: String,
    watched: Watched,
) -> Result<Closed> {
    if let Watched::Driven(ended) = watched {
        while ended.get().is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    PORT_OPENED.lock().unwrap().push(run);
    Ok(Closed::Ended)
}

fn port_fixture(dir: &Path) -> (brokkr_store::ports::DynJournal, PortTarget) {
    let target = PortTarget::Fs(dir.join("fs-view"));
    let (journal, _) = crate::store_target::journal::open_port_journal(&target).unwrap();
    (journal, target)
}

fn port_args(dir: &Path, run: &str, signing: crate::cli_args::SigningArgs) -> ResumeArgs {
    ResumeArgs {
        delivery: crate::DeliveryArgs {
            secrets_file: Some(dir.join("secrets.env")),
            ..bundled(dir.join("viewed-hands-free"))
        },
        store: Some(format!("fs:{}", dir.join("fs-view").display())),
        signing,
        run: run.into(),
        ..Default::default()
    }
}

fn start_port_run(
    journal: &brokkr_store::ports::DynJournal,
    dir: &Path,
    run_id: &str,
) -> brokkr_core::EventEnvelope {
    let compiled = staged_bundle(dir);
    let charters = brokkr_runtime::bundle::charters_intact(&compiled).unwrap();
    let manifest = compiled.manifest;
    journal
        .start_run(
            run_id,
            &manifest,
            brokkr_store::ports::NewEvent {
                event_type: brokkr_core::envelope::EventType::RunStarted,
                payload: serde_json::json!({
                    "feature": run_id,
                    "manifest": manifest,
                    "charters": charters,
                }),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .unwrap()
}

#[test]
fn signed_port_resume_refuses_a_wait_before_coordination_changes() {
    use brokkr_store::ports::{NewEvent, SqliteProjectionStore};

    let dir = tempfile::tempdir().unwrap();
    let run = "forged-wait";
    let (journal, target) = port_fixture(dir.path());
    start_port_run(&journal, dir.path(), run);
    for (event_type, payload) in [
        (EventType::PhaseEntered, json!({"phase": "work"})),
        (
            EventType::EffectRequested,
            json!({"effect_id": "fx", "seat": "work"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "fx", "attempt_id": "a1"}),
        ),
    ] {
        journal
            .append_event(
                run,
                NewEvent {
                    event_type,
                    payload,
                    causation_id: None,
                    attempt_id: None,
                    ts: "2026-12-06T00:00:02Z",
                },
            )
            .unwrap();
    }
    let prefix = journal.load_verified(run).unwrap();
    let (args, _, _) = signed_args(dir.path(), run, &prefix);
    let head = prefix.last().unwrap();
    let wait = NewEvent {
        event_type: EventType::EffectFailed,
        payload: json!({
            "effect_id": "fx", "attempt_id": "a1", "error": "429",
            "waits": [{"provider": "openai", "route": "responses",
                "until": "2099-01-01T00:00:00Z", "words": "rate limited",
                "seconds": 3600, "rounds": 1}]
        }),
        causation_id: Some(&head.event_id),
        attempt_id: Some("a1"),
        ts: "2026-12-06T00:00:03Z",
    }
    .seal(run, head.seq + 1, "wait".into(), &head.event_hash);
    // Model a crash after the event log commit, before projection.
    journal
        .coordination()
        .mark_cooldown_pending(run, wait.seq)
        .unwrap();
    journal
        .event_log()
        .append_envelopes(run, (head.seq, &head.event_hash), &[wait])
        .unwrap();
    let events = journal.load_verified(run).unwrap();
    assert_eq!(fold(&events).unwrap().waiting, Some(5));
    let index = crate::store_target::FsStorePaths::of(&dir.path().join("fs-view")).index;
    let summary = || SqliteProjectionStore::read_projection_snapshot_read_only(&index).unwrap();
    let before = summary();
    drop(journal);

    let error = delivery::resume(
        &workspace(),
        port_args(dir.path(), run, args.signing),
        &PRODUCTION,
    )
    .unwrap_err();
    assert!(
        matches!(error.downcast_ref(), Some(ReceiptError::PrefixChanged)),
        "{error:#}"
    );
    let (journal, _) = crate::store_target::journal::open_port_journal(&target).unwrap();
    let coord = journal.coordination();
    let cooldowns = coord.active_cooldowns("2026-12-06T00:00:04Z").unwrap();
    let pending = coord.pending_cooldown_runs().unwrap();
    assert_eq!((cooldowns, pending), (vec![], vec![(run.into(), 5)]));
    assert_eq!(summary(), before);
    assert_eq!(
        journal.head(run).unwrap(),
        (5, events.last().unwrap().event_hash.clone())
    );
}

/// `brokkr resume --store fs:<dir>` on an interactive terminal opens the port
/// run view (`console_port`), and skips it with `--no-view` (`#1455` Slice 2B).
#[test]
fn port_resume_on_a_terminal_opens_port_view_unless_no_view() {
    let dir = tempfile::tempdir().unwrap();
    let (journal, target) = port_fixture(dir.path());
    for run_id in ["fs-view-open", "fs-view-plain"] {
        let e1 = start_port_run(&journal, dir.path(), run_id);
        let _ = journal
            .append_event(
                run_id,
                brokkr_store::ports::NewEvent {
                    event_type: brokkr_core::envelope::EventType::RunStopped,
                    payload: serde_json::json!({"reason": "stopped for test"}),
                    causation_id: Some(&e1.event_id),
                    attempt_id: None,
                    ts: "2026-12-06T00:00:02Z",
                },
            )
            .unwrap();
    }
    drop(journal);

    let viewer = Viewer {
        terminal: on_a_terminal,
        console: holding,
        browse: super::browse,
        console_port: port_holding,
        interrupt: refused,
    };
    let run_resume = |run: &str, no_view: bool, signing| {
        let mut args = port_args(dir.path(), run, signing);
        args.no_view = no_view;
        delivery::resume(&workspace(), args, &viewer)
    };

    let error = run_resume("fs-view-open", false, signing(dir.path()).0).unwrap_err();
    assert!(matches!(
        error.downcast_ref(),
        Some(ReceiptError::MissingPrior)
    ));
    assert_eq!(
        run_resume("fs-view-open", false, Default::default()).unwrap(),
        ExitCode::from(3)
    );
    assert_eq!(
        run_resume("fs-view-plain", true, Default::default()).unwrap(),
        ExitCode::from(3)
    );
    let (journal, _) = crate::store_target::journal::open_port_journal(&target).unwrap();
    let events = journal.load_verified("fs-view-plain").unwrap();
    let (args, prior, _) = signed_args(dir.path(), "fs-view-plain", &events);
    assert_eq!(
        run_resume("fs-view-plain", true, args.signing).unwrap(),
        ExitCode::from(3)
    );
    assert_eq!(
        std::fs::read_to_string(prior).unwrap(),
        brokkr_store::ports::export_canonical_ndjson(&events).unwrap()
    );
    let seen: Vec<String> = PORT_OPENED
        .lock()
        .unwrap()
        .iter()
        .filter(|id| id.starts_with("fs-view-"))
        .cloned()
        .collect();
    assert_eq!(seen, vec!["fs-view-open".to_string()]);
}

#[test]
fn tui_source_port_and_console_port_read_decoupled_runs() {
    let dir = tempfile::tempdir().unwrap();
    let fs_root = dir.path().join("fs-src");
    let target = crate::store_target::journal::PortTarget::Fs(fs_root.clone());
    let (journal, _) = crate::store_target::journal::open_port_journal(&target).unwrap();
    let m = serde_json::json!({"schema_version": "run-manifest/v14", "feature": "view-feat"});
    let _ = journal
        .start_run(
            "run-src-1",
            &m,
            brokkr_store::ports::NewEvent {
                event_type: brokkr_core::envelope::EventType::RunStarted,
                payload: serde_json::json!({"feature": "view-feat", "manifest": m}),
                causation_id: None,
                attempt_id: None,
                ts: "2026-12-06T00:00:01Z",
            },
        )
        .unwrap();
    drop(journal);

    let mut source = crate::tui_read::tui_source_port(target.clone(), "run-src-1".into());
    let ask = |force: bool| crate::tui::Ask {
        run: Some("run-src-1"),
        subject: None,
        run_level: true,
        force,
        fleet: false,
        tab: 0,
        window: crate::tui::Window::default(),
        live_rows: 20,
        live_offset: 0,
    };
    let first = source(ask(false)).unwrap().expect("initial refresh");
    assert_eq!(first.runs.runs.len(), 1);
    assert_eq!(first.runs.runs[0].run_id, "run-src-1");
    assert!(first.run.is_some());
    assert!(source(ask(false)).unwrap().is_none());
    assert!(source(ask(true)).unwrap().is_some());

    let mut missing = crate::tui_read::tui_source_port(target.clone(), "missing-run".into());
    assert!(missing(ask(false)).is_err());

    let err = super::console_port(&target, "run-src-1".into(), Watched::Console).unwrap_err();
    assert!(
        err.to_string().contains("needs a terminal"),
        "unexpected console_port error: {err:#}"
    );
}

#[test]
fn drive_with_propagates_engine_drive_error_after_closing_view() {
    let dir = tempfile::tempdir().unwrap();
    let (mut store, run) = started(dir.path());
    let mut engine = resume_engine(dir.path(), &run);
    let seq = engine.pin_resume_history().unwrap().last().unwrap().seq;
    store
        .append_next(&run, EventType::RunCompleted, json!({}), None, None)
        .unwrap();
    let viewer = Viewer {
        terminal: on_a_terminal,
        ..PRODUCTION
    };
    let error = drive_with(&mut engine, false, &viewer, None, |_, watched| {
        let Watched::Driven(ended) = watched else {
            unreachable!()
        };
        assert_eq!(awaited(&ended), Some(DriveEnd::Returned));
        Ok(Closed::Ended)
    })
    .unwrap_err();
    assert!(matches!(
        error.downcast_ref::<EngineError>(),
        Some(EngineError::Store(brokkr_store::StoreError::HeadMoved {
            expected_seq,
            found_seq,
        })) if *expected_seq == seq && *found_seq == seq + 1
    ));
}
