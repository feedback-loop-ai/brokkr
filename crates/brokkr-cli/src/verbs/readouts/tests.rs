//! What `inspect --capability-call` writes of a verified response on a
//! terminal and off one (decision 0065 slice two, U8g). The binary's
//! output is never a terminal in the CLI suite, which proves the bytes
//! off one; this proves the terminal's line.

use std::path::{Path, PathBuf};

use brokkr_core::EventType;
use brokkr_runtime::engine::evidence::Retirement;
use brokkr_store::Store;
use brokkr_view::capability_calls::{CallEvidence, CallState, CapabilityCall};
use brokkr_view::Cell as ViewCell;
use serde_json::json;

use super::{print_retired, retired_at, run_view_of, shown, CallRefused};
use crate::cli_args::{InspectArgs, SeatsArgs};
use crate::fleet::page::tests::Refusing;
use crate::run_pages::{viewed, Shows};
use crate::tests::running_store;
use crate::{render, watch_loop, write_frame};

/// Runs `r1` and `r2` started and in phase `work`, `r2` by an engine that
/// writes seat-record v6 and its seat `e` started and checkpointed once,
/// by an attributed call `c1` that cites no retained response, their
/// projections current; then the event index keying `r1`'s phase entry as
/// a checkpoint, and `r2`'s checkpoint as another member's. A read through
/// the pages, whose trail is the index's, misses `r1`'s phase, which the
/// run read whole shows; `r2`'s view whole, its checkpoints made from the
/// events its opening kept, shows the seat's checkpoint, which the seat's
/// pages, read through the index, miss.
fn seed_capability_call(
    store: &mut Store,
    run_id: &str,
    manifest: serde_json::Value,
    checkpoint: serde_json::Value,
) {
    store
        .create_run(run_id, "feature", "test", &manifest)
        .unwrap();
    let attempt = json!({"effect_id": "e", "attempt_id": "a"});
    let mut checkpointed = attempt.clone();
    checkpointed["checkpoint"] = checkpoint;
    let seat = [
        (
            EventType::RunStarted,
            json!({"feature": "feature", "manifest": manifest}),
        ),
        (EventType::PhaseEntered, json!({"phase": "work"})),
        (
            EventType::EffectRequested,
            json!({"effect_id": "e", "seat": "s", "phase": "work"}),
        ),
        (EventType::EffectStarted, attempt),
        (EventType::EffectCheckpointed, checkpointed),
    ];
    for (kind, payload) in seat {
        store
            .append_next(run_id, kind, payload, None, None)
            .unwrap();
    }
}

fn keyed_off_its_trail(db: &Path) {
    running_store(db, "r1");
    let mut store = Store::open(db).unwrap();
    seed_capability_call(
        &mut store,
        "r2",
        json!({"files": {}, "engine": "0.12.0"}),
        json!({"step": "seat-turn", "turn": 1, "tool": "WebSearch",
            "capability": "web-search", "dialect": "claude-native-search", "call_id": "c1",
            "call_state": "observed"}),
    );
    drop(store);
    drop(Store::open(db).unwrap());
    let journal = rusqlite::Connection::open(db).unwrap();
    let keyed =
        "UPDATE event_index SET type = 'effect/checkpointed' WHERE run_id = 'r1' AND seq = 2";
    assert_eq!(journal.execute(keyed, []).unwrap(), 1);
    let elsewhere = "UPDATE event_index SET member = 'elsewhere' WHERE run_id = 'r2' AND seq = 5";
    assert_eq!(journal.execute(elsewhere, []).unwrap(), 1);
}

/// A journal [`keyed_off_its_trail`] in a directory of its own, its path,
/// and a read of it.
fn keyed_journal() -> (tempfile::TempDir, PathBuf, Store) {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    keyed_off_its_trail(&db);
    let store = Store::open_read_only(&db).unwrap();
    (dir, db, store)
}

/// The phases `view` shows, by name, and how many checkpoints each of its
/// participants shows.
fn shown_of(view: &brokkr_view::RunView) -> (Vec<&str>, Vec<usize>) {
    let phases = view.phases.iter().map(|phase| phase.name.as_str());
    let participants = view.participants.iter();
    let checkpoints = participants.map(|participant| participant.checkpoints.len());
    (phases.collect(), checkpoints.collect())
}

/// Each run reader reads through the pages (decision 0089 slice 3), by its
/// own entry point: `inspect` and `seats`' view, whole and framed, `watch`'s
/// frame and `/api/view`'s body are the paged read's, which misses the
/// phase the run read whole shows; and the view whole, `inspect --json`'s,
/// `seats --json`'s and `/api/view`'s, shows the checkpoint its opening
/// kept, which the seat's pages miss.
#[test]
fn every_run_reader_reads_through_the_pages() {
    let (dir, db, store) = keyed_journal();
    let whole = |run| brokkr_view::run_view(&store.load(run).unwrap(), None);
    let now = crate::now_rfc3339();
    let read = |run, shows| {
        let db = Some(db.clone());
        run_view_of(dir.path(), None, db, run, shows, &now, &viewed)
            .unwrap()
            .0
    };
    assert_eq!(shown_of(&whole("r2")), (vec!["work"], vec![1]));
    for (shows, checkpoints) in [(Shows::Everything, 1), (Shows::Frame, 0)] {
        assert_eq!(shown_of(&read("r1", shows)), (vec![], vec![]), "{shows:?}");
        let seated = read("r2", shows);
        let shown = (vec!["work"], vec![checkpoints]);
        assert_eq!(shown_of(&seated), shown, "{shows:?}");
    }
    let whole = whole("r1");
    assert_eq!(shown_of(&whole), (vec!["work"], vec![]));
    let style = render::Style::plain(80);
    let frame = viewed(&store, "r1", Shows::Frame, &crate::now_rfc3339())
        .unwrap()
        .view;
    let clock = || "2026-01-01T00:00:00Z".to_string();
    let mut painted = Vec::new();
    let frame = render::inspect(&frame, None, false, &crate::now_rfc3339(), &style);
    write_frame(&mut painted, &frame, false, &mut clock.clone()).unwrap();
    let mut watched = Vec::new();
    let mut tick = clock;
    watch_loop(
        &db,
        "r1",
        1000,
        false,
        &style,
        &mut watched,
        &mut tick,
        &mut |_| {},
        1,
    )
    .unwrap();
    assert_eq!(
        String::from_utf8(watched).unwrap(),
        String::from_utf8(painted).unwrap()
    );
    let paged = viewed(&store, "r1", Shows::Everything, &crate::now_rfc3339())
        .unwrap()
        .view;
    let paged = serde_json::to_string(&paged.with_scopes()).unwrap();
    assert_ne!(paged, serde_json::to_string(&whole.with_scopes()).unwrap());
    let kept = viewed(&store, "r2", Shows::Everything, &crate::now_rfc3339())
        .unwrap()
        .view;
    assert_eq!(shown_of(&kept), (vec!["work"], vec![1]));
    let kept = serde_json::to_string(&kept.with_scopes()).unwrap();
    for (run, body) in [("r1", paged), ("r2", kept)] {
        let served = crate::ui::handle(&db, &format!("/api/view/{run}"));
        assert_eq!((served.status, served.body), ("200 OK", body), "{run}");
    }
}

/// `brokkr runs inspect --run <run>`, `--json` as `json` asks, over `db`, and
/// `--capability-call` where `call` names one.
fn inspect_args(db: &Path, run: &str, json: bool, call: Option<&str>) -> InspectArgs {
    let (read, capability_call) = (crate::tests::read_at(db, json), call.map(String::from));
    let (run, phase, seat, repo) = (run.to_string(), None, None, None);
    InspectArgs {
        run,
        read,
        phase,
        seat,
        capability_call,
        repo,
    }
}

/// `brokkr runs seats --run <run>`, `--json` as `json` asks, over `db`.
fn seats_args(db: &Path, run: &str, json: bool) -> SeatsArgs {
    let (run, journal) = (run.to_string(), crate::tests::at(db));
    SeatsArgs { run, journal, json }
}

/// `inspect` and `seats` print the pages (decision 0089 slice 3), each
/// asking for the read it shows: their frames are the frame's read, which
/// misses `r1`'s phase and `r2`'s checkpoint; their `--json` is the view
/// whole, which shows the checkpoint its opening kept; and `inspect
/// --capability-call` reads the view whole, so it finds the call the
/// seat's pages miss and refuses it for the response it cites none of.
/// Their own entry points print the bytes the reads they ask for print.
#[test]
fn inspect_and_seats_print_the_pages_by_their_own_entry_points() {
    let (dir, db, store) = keyed_journal();
    let style = render::Style::detect();
    let now = crate::now_rfc3339();
    let read = |run, shows| viewed(&store, run, shows, &now).unwrap().view;
    let today = |run| {
        let events = store.load(run).unwrap();
        brokkr_view::run_view(&events, brokkr_core::fold::fold(&events).as_ref().ok())
    };
    let served = |view: brokkr_view::RunView| {
        let served = serde_json::to_string_pretty(&view.with_scopes()).unwrap();
        format!("{served}\n")
    };
    let asked = std::cell::RefCell::new(Vec::new());
    let look = |store: &Store, run: &str, shows, now: &str| {
        asked.borrow_mut().push(shows);
        viewed(store, run, shows, now)
    };
    let printed = |out: Vec<u8>| String::from_utf8(out).unwrap();
    let inspect = |run, json, call| {
        let mut out = Vec::new();
        let args = inspect_args(&db, run, json, call);
        super::inspect_with(dir.path(), args, &mut out, &look).map(|_| printed(out))
    };
    let seats = |run, json| {
        let mut out = Vec::new();
        let args = seats_args(&db, run, json);
        super::seats_with(dir.path(), args, &mut out, &look, render::Style::detect_for).unwrap();
        printed(out)
    };
    for run in ["r1", "r2"] {
        let frame = read(run, Shows::Frame);
        let inspected = render::inspect(&frame, None, true, &crate::now_rfc3339(), &style);
        assert_eq!(inspect(run, false, None).unwrap(), inspected, "{run}");
        assert_eq!(seats(run, false), render::seats(&frame, &style), "{run}");
        let whole = served(read(run, Shows::Everything));
        assert_eq!(inspect(run, true, None).unwrap(), whole, "{run}");
        assert_eq!(seats(run, true), whole, "{run}");
    }
    for json in [false, true] {
        let refused = inspect("r2", json, Some("c1")).unwrap_err();
        assert_eq!(refused.downcast_ref(), Some(&CallRefused::NoRetained));
    }
    let shown = [
        Shows::Frame,
        Shows::Frame,
        Shows::Everything,
        Shows::Everything,
    ];
    let both = [Shows::Everything; 2];
    assert_eq!(asked.take(), [&shown[..], &shown, &both].concat());
    // What the bytes tell apart: `r1`'s pages from its run read whole, and
    // `r2`'s view whole from its frame.
    let painted = |view| render::inspect(&view, None, true, &crate::now_rfc3339(), &style);
    assert_ne!(painted(read("r1", Shows::Frame)), painted(today("r1")));
    assert_ne!(served(read("r1", Shows::Everything)), served(today("r1")));
    let framed = served(read("r2", Shows::Frame));
    assert_ne!(served(read("r2", Shows::Everything)), framed);
    for (run, json) in [("r1", false), ("r1", true), ("r2", true)] {
        let (mut inspected, mut seated) = (Vec::new(), Vec::new());
        super::inspect(
            dir.path(),
            inspect_args(&db, run, json, None),
            &mut inspected,
        )
        .unwrap();
        super::seats(dir.path(), seats_args(&db, run, json), &mut seated).unwrap();
        let printed = (printed(inspected), printed(seated));
        let expected = (inspect(run, json, None).unwrap(), seats(run, json));
        assert_eq!(printed, expected, "{run} {json}");
    }
}

/// `brokkr runs seats` keeps the width it had before the graph's tables
/// (#1167): `COLUMNS` where it is set, else 80, and never the width the
/// terminal measures, here 60 cells, which would cut its activity where
/// main 5c0386f13 printed it whole.
#[test]
fn seats_is_sized_by_columns_else_eighty_and_never_by_the_terminal() {
    let (dir, db, _store) = keyed_journal();
    let seats = |columns: Option<&str>| {
        let env = |name: &str| match name {
            "COLUMNS" => columns.map(std::ffi::OsString::from),
            "NO_COLOR" => Some("1".into()),
            _ => None,
        };
        let style = |width| render::Style::detect_in(true, env, width, || Some(60));
        let mut out = Vec::new();
        let args = seats_args(&db, "r2", false);
        super::seats_with(dir.path(), args, &mut out, &viewed, style).unwrap();
        String::from_utf8(out).unwrap()
    };
    let block = |activity: &str| {
        let head =
            "  participant status  attempts turns cost tokens model boundary effort activity";
        let row = "  s           working 1        1     —    —      —     —        —";
        let note = "  model is the provider's claim, not proof · effort is configuration";
        format!("seats\n{note}\n{head}\n{row}{activity}\n    transcript  —\n")
    };
    assert_eq!(
        seats(None),
        block("      WebSearch"),
        "80, not the terminal's 60"
    );
    assert_eq!(seats(Some("60")), block(""), "COLUMNS where it is set");
}

/// Off a terminal, a response is written exactly, a byte that is not
/// text and an escape included. On a terminal, controls are dropped,
/// invisible format characters are marked, and the line is ended.
#[test]
fn a_response_is_exact_off_a_terminal_and_cannot_steer_one() {
    let bytes = "{\"t\":\"a\u{1b}[2Jb\u{9b}c\u{202e}d\u{2066}e\"}\n".as_bytes();
    let bytes = [bytes, &[0xff]].concat();
    assert_eq!(&*shown(&bytes, false), &bytes[..]);
    let painted = "{\"t\":\"a[2Jbc<U+202E>d<U+2066>e\"}\u{fffd}\n";
    assert_eq!(&*shown(&bytes, true), painted.as_bytes());
}

/// H1: a readout of a retired call writes the retirement's words and ends
/// the row, and the read is empty where this host names no HOME.
#[test]
fn a_retired_call_prints_its_words_and_a_host_with_no_home_has_no_history() {
    let digest = "a".repeat(64);
    let call = CapabilityCall {
        capability: "web-search".into(),
        dialect: "native".into(),
        tool: "WebSearch".into(),
        call_id: "c1".into(),
        state: CallState::Succeeded,
        response_sha256: Some(digest.clone()),
    };
    let cell = |text: &str| ViewCell {
        text: text.to_string(),
        absent: false,
        note: None,
    };
    let evidence = CallEvidence {
        call: Some(call.clone()),
        cell: cell("cell text"),
        response: cell(&digest),
    };
    let retired: Retirement = serde_json::from_value(json!({
        "artifacts": "/evidence/root",
        "cause": "discarded",
        "operator": "operator",
        "reason": "given up",
        "retired_at": "2026-11-08T00:00:00Z",
        "engine": "0.13.1",
    }))
    .unwrap();
    let mut out = Vec::new();
    print_retired(&call, &evidence, &retired, false, &mut out).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        format!("capability call c1\ncell text\nresponse sha256 {digest}\n\nresponse discarded\n")
    );

    let refused =
        print_retired(&call, &evidence, &retired, false, &mut Refusing::default()).unwrap_err();
    assert_eq!(refused.to_string(), "broken pipe");

    let mut env = crate::tests::env_guard::EnvGuard::lock();
    env.remove("HOME");
    let history = retired_at(Path::new("/evidence/root")).unwrap();
    assert_eq!((history.current, history.superseded), (None, Vec::new()));
}

/// `brokkr runs` paints a cooling run's wait on its row: the provider, the
/// route, the aggregate's later end and the provider's words (decision
/// 0103 slice 4f). The row reads `waiting` under running, and the
/// summary read paints the probe's later round, not the event's first end.
#[test]
fn runs_paints_a_cooling_run_with_the_aggregate_s_later_end() {
    use crate::fleet::Called;
    use crate::tests::cooling::{assert_painted, mixed_cooling_journal};

    let (_dir, db) = mixed_cooling_journal();
    let style = render::Style::plain(200);
    let mut out = Vec::new();
    crate::verbs::readouts::hearth_runs(
        (&db, "realm"),
        (false, None, None),
        (
            crate::fleet::Filter::default(),
            Called {
                db: Some(&db),
                realms: None,
            },
        ),
        &style,
        &mut out,
    )
    .unwrap();
    let printed = String::from_utf8(out).unwrap();
    assert!(printed.contains("r1 waiting work"), "{printed}");
    assert_painted(&printed);
    assert!(!printed.contains("needs you"), "{printed}");
}

/// `brokkr runs inspect` shows the same wait from the same derivation: its
/// aggregate end and the provider's words, and not the event's first end.
#[test]
fn inspect_shows_a_cooling_run_s_wait_with_the_aggregate_s_later_end() {
    use crate::tests::cooling::{assert_painted, mixed_cooling_journal};

    let (dir, db) = mixed_cooling_journal();
    let mut out = Vec::new();
    super::inspect(dir.path(), inspect_args(&db, "r1", false, None), &mut out).unwrap();
    let printed = String::from_utf8(out).unwrap();
    assert!(
        printed.contains("waiting · phase work · seq 5"),
        "{printed}"
    );
    assert_painted(&printed);
}

/// An engine-authored step record of attempt `a0` of effect `e0`, step
/// `judge`, whose verdict reports one finding `id`.
fn judged(id: &str) -> serde_json::Value {
    judged_in("e0", "a0", id)
}

/// [`judged`], of attempt `attempt` of effect `effect`.
fn judged_in(effect: &str, attempt: &str, id: &str) -> serde_json::Value {
    let site = "5a1e00000000beef000000000000000000000000000000000000000000000000";
    let finding = json!({"site": site, "id": id, "file": "a.rs", "summary": "s",
                         "severity": "low", "security": false});
    json!({"effect_id": effect, "attempt_id": attempt,
           "checkpoint": {"step": "sequence-step-finished", "authored": "engine",
                          "step_name": "judge", "member": "judge", "model": "m",
                          "result": {"result": "residual", "findings": [finding]}}})
}

/// Run `r1` of a journal in `dir`, in review, its effect `e0` requested
/// and started as attempt `a0`, then `journal` appended: the journal's
/// path.
fn in_review(dir: &Path, journal: Vec<(EventType, serde_json::Value)>) -> PathBuf {
    let db = dir.join("forge.db");
    let mut store = Store::open(&db).unwrap();
    let manifest = json!({"files": {}, "engine": "0.14.0"});
    store
        .create_run("r1", "feature", "test", &manifest)
        .unwrap();
    let attempt = json!({"effect_id": "e0", "attempt_id": "a0"});
    let asked = json!({"effect_id": "e0", "seat": "review", "phase": "review"});
    let opening = [
        (
            EventType::RunStarted,
            json!({"feature": "feature", "manifest": manifest}),
        ),
        (EventType::PhaseEntered, json!({"phase": "review"})),
        (EventType::EffectRequested, asked),
        (EventType::EffectStarted, attempt),
    ];
    for (kind, payload) in opening.into_iter().chain(journal) {
        store.append_next("r1", kind, payload, None, None).unwrap();
    }
    db
}

/// What plain `inspect` prints of run `r1` in `db` after its verdicts
/// header, its run read by `read`.
fn inspected_verdicts(dir: &Path, db: &Path, read: super::Reads<'_>) -> String {
    let mut out = Vec::new();
    let args = inspect_args(db, "r1", false, None);
    super::inspect_with(dir, args, &mut out, read).unwrap();
    let printed = String::from_utf8(out).unwrap();
    let verdicts = printed.split("\nverdicts\n").nth(1);
    verdicts.unwrap_or_default().to_string()
}

/// The verdict line `inspect` prints of [`judged_in`]'s finding `id`.
fn judged_line(id: &str) -> String {
    format!("  review · finding {id} · by review:judge · site 5a1e00000000 · low · a.rs · s\n")
}

/// A seat turn of `e0`'s attempt `a0`.
fn turn(turn: u64) -> (EventType, serde_json::Value) {
    let checkpoint = json!({"step": "seat-turn", "turn": turn});
    let payload = json!({"effect_id": "e0", "attempt_id": "a0", "checkpoint": checkpoint});
    (EventType::EffectCheckpointed, payload)
}

/// The seat turns `numbers` names, the rows a long run fills its budget
/// with.
fn turns(
    numbers: impl Iterator<Item = u64>,
) -> impl Iterator<Item = (EventType, serde_json::Value)> {
    numbers.map(turn)
}

/// The one line plain `inspect` prints where its budget left the first
/// `unread` of the `head` rows unread.
fn unread_line(unread: u64, head: u64) -> String {
    format!(
        "  … runs inspect read the newest {} of the run's {head} journal rows for \
         verdicts; the first {unread} were not read, and `runs inspect --phase <phase>` or \
         `--seat <seat>` reads the run whole\n",
        head - unread
    )
}

/// #1212, L2: plain `inspect` reads its verdicts within the frame's
/// budget. A run of `VERDICT_ROWS` and seven rows: `outside`, judged in
/// attempt `a0` at seq 5 before the window, is not read; `inside`, judged
/// in the retry `a1`, started inside the window, shows in its phase, read
/// from `e0`'s request before the window; and one line says how many rows
/// were not read.
#[test]
fn plain_inspect_reads_its_verdicts_within_the_frames_budget() {
    let dir = tempfile::tempdir().unwrap();
    let mut journal = vec![(EventType::EffectCheckpointed, judged("outside"))];
    journal.extend(turns(1..super::VERDICT_ROWS));
    let retry = [
        (
            EventType::EffectFailed,
            json!({"effect_id": "e0", "attempt_id": "a0", "error": "e"}),
        ),
        (
            EventType::EffectStarted,
            json!({"effect_id": "e0", "attempt_id": "a1"}),
        ),
        (
            EventType::EffectCheckpointed,
            judged_in("e0", "a1", "inside"),
        ),
    ];
    journal.extend(retry);
    let db = in_review(dir.path(), journal);
    let verdicts = inspected_verdicts(dir.path(), &db, &viewed);
    assert_eq!(
        verdicts,
        format!("{}{}", judged_line("inside"), unread_line(7, 1007))
    );
}

/// #1212, L2's review: a verdict inside the budget shows even when its
/// attempt began before it. A run whose `a0` started at the window's own
/// cut and whose newest row, a sequence step's authored record, sits
/// inside the window: plain `inspect` prints it and says the earlier rows
/// were not read.
#[test]
fn plain_inspect_reads_a_verdict_from_an_attempt_begun_before_its_budget() {
    let dir = tempfile::tempdir().unwrap();
    let mut journal: Vec<_> = turns(1..super::VERDICT_ROWS).collect();
    journal.push((EventType::EffectCheckpointed, judged("newest")));
    let db = in_review(dir.path(), journal);
    let verdicts = inspected_verdicts(dir.path(), &db, &viewed);
    assert_eq!(
        verdicts,
        format!("{}{}", judged_line("newest"), unread_line(4, 1004))
    );
}

/// #1212, L2: a run within the budget reads every verdict it holds, with
/// no line of rows unread.
#[test]
fn plain_inspect_reads_every_verdict_of_a_run_within_its_budget() {
    let dir = tempfile::tempdir().unwrap();
    let db = in_review(
        dir.path(),
        vec![
            (EventType::EffectCheckpointed, judged("early")),
            (EventType::EffectCheckpointed, judged("later")),
        ],
    );
    let verdicts = inspected_verdicts(dir.path(), &db, &viewed);
    assert_eq!(
        verdicts,
        format!("{}{}", judged_line("early"), judged_line("later"))
    );
}

/// #1212, L2: a budget that cuts rows off with no verdict inside them
/// still says so, under the verdicts header rather than silently.
#[test]
fn plain_inspect_says_when_its_budget_holds_no_verdict() {
    let dir = tempfile::tempdir().unwrap();
    let db = in_review(dir.path(), turns(1..=super::VERDICT_ROWS + 1).collect());
    let verdicts = inspected_verdicts(dir.path(), &db, &viewed);
    assert_eq!(verdicts, unread_line(5, 1005));
}

/// A journal in `dir` whose run holds `outside` before the budget and
/// `inside` at its newest row, its event index not read (its trail index
/// dropped): the run the frame reads whole, and whose verdicts block falls
/// back to the whole read.
fn index_less_journal(dir: &Path) -> PathBuf {
    let mut journal = vec![(EventType::EffectCheckpointed, judged("outside"))];
    journal.extend(turns(1..super::VERDICT_ROWS));
    journal.push((EventType::EffectCheckpointed, judged("inside")));
    let db = in_review(dir, journal);
    let journal = rusqlite::Connection::open(&db).unwrap();
    journal
        .execute_batch("DROP INDEX event_index_trail")
        .unwrap();
    drop(journal);
    db
}

/// #1212, L2: a journal whose event index is not read is read whole, as
/// the frame reads it (decision 0089 ruling 8), rather than bounded by a
/// window the index cannot name: a verdict before the window shows too,
/// and no line says rows were left out.
#[test]
fn plain_inspect_reads_an_index_less_journal_whole() {
    let dir = tempfile::tempdir().unwrap();
    let db = index_less_journal(dir.path());
    let verdicts = inspected_verdicts(dir.path(), &db, &viewed);
    assert_eq!(
        verdicts,
        format!("{}{}", judged_line("outside"), judged_line("inside"))
    );
}

/// #1212, L2's review (R2): the verdicts block's own read falls back to the
/// whole journal where the event index is not read, even where the frame's
/// read reached it (the race between the frame's read and the block's).
/// Plain `inspect` never reaches this arm — an index-less journal takes
/// `Rows::Whole` first — so the block is read directly.
#[test]
fn verdict_rows_reads_an_index_less_journal_whole() {
    let dir = tempfile::tempdir().unwrap();
    let db = index_less_journal(dir.path());
    let store = Store::open_read_only(&db).unwrap();
    let head = store.load("r1").unwrap().len() as u64;
    assert!(head > super::VERDICT_ROWS, "{head}");
    let rows = super::verdict_rows(&store, "r1", head, Vec::new()).unwrap();
    assert_eq!(rows.unread, 0);
    assert_eq!(rows.events.first().map(|event| event.seq), Some(1));
    assert_eq!(rows.events.last().map(|event| event.seq), Some(head));
}

/// #1212, L2's review (R1): a panel member's authored finish before the
/// budget is read by its attempt's key, so its attempt's settled payload
/// inside the budget is a verdict with its finding under its member,
/// never unverified legacy evidence.
#[test]
fn plain_inspect_reads_a_member_finished_before_its_budget() {
    let dir = tempfile::tempdir().unwrap();
    let site = "5a1e00000000beef000000000000000000000000000000000000000000000000";
    let finding = json!({"site": site, "id": "settled", "file": "a.rs", "summary": "s",
                         "severity": "low", "security": false});
    let marker = json!({"step": "panel-member-finished", "authored": "engine",
                        "member": "a", "outcome": "succeeded", "site_ref": site});
    let mut journal = vec![(
        EventType::EffectCheckpointed,
        json!({"effect_id": "e0", "attempt_id": "a0", "checkpoint": marker}),
    )];
    journal.extend(turns(1..super::VERDICT_ROWS));
    journal.push((
        EventType::EffectFailed,
        json!({"effect_id": "e0", "attempt_id": "a0", "error": "e",
               "settled_members": {"a": {"result": "residual", "findings": [finding]}}}),
    ));
    let db = in_review(dir.path(), journal);
    let verdicts = inspected_verdicts(dir.path(), &db, &viewed);
    assert_eq!(
        verdicts,
        format!(
            "  review · finding settled · by review:a · site 5a1e00000000 · low · a.rs · s\n{}",
            unread_line(5, 1005)
        )
    );
}

/// #1212, L2's review (R2): where the frame's paged read is kept and the
/// run is read whole, the verdicts block reads that whole run too, so a
/// verdict before the budget shows and no line claims rows were not read.
#[test]
fn plain_inspect_reads_a_kept_journals_verdicts_whole() {
    let dir = tempfile::tempdir().unwrap();
    let mut journal = vec![(EventType::EffectCheckpointed, judged("early"))];
    journal.extend(turns(1..super::VERDICT_ROWS));
    journal.push((EventType::EffectCheckpointed, judged("late")));
    let db = in_review(dir.path(), journal);
    // The frame's trail no longer begins at the run's first event, so the
    // frame's read is kept and the run is read whole; the index itself is
    // still read, so the block's own window would otherwise cut.
    let index = rusqlite::Connection::open(&db).unwrap();
    index
        .execute(
            "DELETE FROM event_index WHERE run_id = 'r1' AND seq = 1",
            [],
        )
        .unwrap();
    drop(index);
    let verdicts = inspected_verdicts(dir.path(), &db, &viewed);
    assert_eq!(
        verdicts,
        format!("{}{}", judged_line("early"), judged_line("late"))
    );
}

/// #1212, L2's review (R5): plain `inspect`'s verdict block reads no row
/// past its frame's head. A run in review whose judge step journaled `early`
/// before the frame's read, and `late` after it, appended through the read
/// seam between the frame's read and the verdict block's: the block shows
/// `early` and not `late`, and a run within the budget shows every verdict
/// it holds with no line of rows unread.
#[test]
fn inspects_verdict_block_reads_no_row_past_its_frames_head() {
    let dir = tempfile::tempdir().unwrap();
    let db = in_review(
        dir.path(),
        vec![(EventType::EffectCheckpointed, judged("early"))],
    );
    let late = |store: &Store, run: &str, shows, now: &str| {
        let read = viewed(store, run, shows, now);
        let mut writer = Store::open(&db).unwrap();
        let (kind, payload) = (EventType::EffectCheckpointed, judged("late"));
        writer.append_next(run, kind, payload, None, None).unwrap();
        read
    };
    let verdicts = inspected_verdicts(dir.path(), &db, &late);
    assert_eq!(verdicts, judged_line("early"));
    let journaled = Store::open(&db).unwrap().load("r1").unwrap();
    assert_eq!(journaled.last().unwrap().payload, judged("late"));
}

/// Decision 0138 ruling 4: `inspect --capability-call` for a dispatched run
/// reads retained response artifacts from the run's external per-run state
/// directory even after the managed worktree has been removed on disk, while
/// pre-upgrade dispatched runs without an external directory fall back to
/// `folder::run_local(repo)`.
fn write_retained_artifact(run_local: &Path, sha: &str, body: &[u8]) {
    use std::os::unix::fs::PermissionsExt;
    let artifacts = brokkr_runtime::engine::artifacts::artifact_root(run_local);
    let digests = artifacts.join("sha256");
    std::fs::create_dir_all(&digests).unwrap();
    for dir in [&artifacts, &digests] {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    std::fs::write(digests.join(sha), body).unwrap();
}

fn ok_artifact_payload() -> (&'static [u8], String) {
    (
        br#"{"ok":true}"#,
        brokkr_core::canonical::sha256_hex(&json!({"ok": true})),
    )
}

#[test]
fn inspect_capability_call_reads_dispatched_external_state_after_tree_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let hearth = dir.path().join("hearth");
    let tree = dir.path().join("managed/alpha/WO-9");
    let legacy_repo = dir.path().join("legacy-repo");
    for d in [&hearth, &tree, &legacy_repo] {
        std::fs::create_dir_all(d).unwrap();
    }
    let db = hearth.join("forge.db");
    let (body, sha_real) = ok_artifact_payload();

    let mut store = Store::open(&db).unwrap();
    let seed_call = |store: &mut Store, run_id: &str, digest: &str| {
        seed_capability_call(
            store,
            run_id,
            json!({"files": {}, "engine": "0.17.0", "queue_entry": {"entry": 1, "claim": 1}}),
            json!({
                "step": "seat-turn",
                "turn": 1,
                "tool": "WebSearch",
                "capability": "web-search",
                "dialect": "claude-native-search",
                "call_id": "c-ext",
                "call_state": "succeeded",
                "response_sha256": digest
            }),
        );
    };

    // 1. Dispatched run with retained artifact in external per-run state; remove tree on disk.
    seed_call(&mut store, "disp-1", &sha_real);
    let external = brokkr_runtime::places::dispatched_run_local(&db, &tree, "disp-1").unwrap();
    write_retained_artifact(&external, &sha_real, body);
    std::fs::remove_dir_all(&tree).unwrap();
    assert!(!tree.exists());

    let mut args = inspect_args(&db, "disp-1", true, Some("c-ext"));
    args.repo = Some(tree.clone());
    let mut out = Vec::new();
    super::inspect_with(&hearth, args, &mut out, &viewed).unwrap();
    let rendered = String::from_utf8(out).unwrap();
    assert!(rendered.contains(r#""response":{"ok":true}"#), "{rendered}");

    // 2. Pre-upgrade dispatched run (no external runs/<run> dir) falls back to legacy folder::run_local(repo).
    seed_call(&mut store, "disp-legacy", &sha_real);
    write_retained_artifact(&legacy_repo.join(".forge"), &sha_real, body);
    // Mark legacy_repo as a recipe library so folder::run_local resolves <repo>/.forge.
    std::fs::create_dir_all(legacy_repo.join("recipes")).unwrap();
    std::fs::create_dir_all(legacy_repo.join("adapters")).unwrap();
    std::fs::create_dir_all(legacy_repo.join("agents")).unwrap();

    let mut legacy_args = inspect_args(&db, "disp-legacy", true, Some("c-ext"));
    legacy_args.repo = Some(legacy_repo.clone());
    let mut legacy_out = Vec::new();
    super::inspect_with(&legacy_repo, legacy_args, &mut legacy_out, &viewed).unwrap();
    let legacy_rendered = String::from_utf8(legacy_out).unwrap();
    assert!(
        legacy_rendered.contains(r#""response":{"ok":true}"#),
        "{legacy_rendered}"
    );
}

#[test]
fn call_run_local_falls_back_for_direct_runs_and_port_stores() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    for d in ["recipes", "adapters", "agents", ".forge"] {
        std::fs::create_dir_all(repo.join(d)).unwrap();
    }
    let db = dir.path().join("forge.db");
    let mut store = Store::open(&db).unwrap();
    store
        .create_run("direct-1", "feature", "test", &json!({"files": {}}))
        .unwrap();
    let expected = crate::folder::run_local(&repo).unwrap();
    let sqlite =
        super::LoadedInspect::Sqlite(Box::new((store, crate::run_pages::Rows::Whole(Vec::new()))));
    assert_eq!(
        super::call_run_local(&repo, Some(&repo), "direct-1", &sqlite).unwrap(),
        expected
    );
    let port = super::LoadedInspect::Port(Vec::new());
    assert_eq!(
        super::call_run_local(&repo, Some(&repo), "direct-1", &port).unwrap(),
        expected
    );

    // Pinned external dir that does not exist on disk also falls back to folder::run_local.
    let missing_pin = dir.path().join("missing-state/runs/disp-gone/secrets.env");
    let gone_ev = brokkr_core::EventEnvelope {
        event_schema_version: 1,
        event_id: "ev-gone".into(),
        run_id: "disp-gone".into(),
        seq: 1,
        recorded_at: "2026-12-06T00:00:00Z".into(),
        event_type: brokkr_core::EventType::RunStarted,
        causation_id: None,
        correlation_id: "disp-gone".into(),
        attempt_id: None,
        payload: json!({
            "feature": "f",
            "manifest": {"queue_entry": {"entry": 1, "claim": 1}},
            "secrets_store": missing_pin.to_str().unwrap(),
        }),
        previous_hash: String::new(),
        event_hash: "h".into(),
    };
    let gone_port = super::LoadedInspect::Port(vec![gone_ev]);
    assert_eq!(
        super::call_run_local(&repo, Some(&repo), "disp-gone", &gone_port).unwrap(),
        expected
    );
}

#[test]
fn inspect_capability_call_from_parent_cwd_without_repo_uses_recorded_checkout() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    let tree = work.join("tree");
    let dot_forge = work.join(".forge");
    for d in [&tree, &dot_forge] {
        std::fs::create_dir_all(d).unwrap();
    }
    let db = dot_forge.join("forge.db");
    let (body, sha_real) = ok_artifact_payload();

    let mut store = Store::open(&db).unwrap();
    // Record the queued entry whose checkout was `/work/tree` (distinct from cwd `/work`).
    let queued = brokkr_runtime::launch::QueuedLaunch {
        encoding: brokkr_runtime::launch::Encoding::V1,
        workspace: work.clone(),
        bundle: brokkr_runtime::launch::BundleSource::Dir(work.join("bundle")),
        repo: Some(tree.clone()),
        secrets: None,
        feature: "parent-cwd-test".into(),
        map: brokkr_runtime::launch::MapSource::Unmapped,
        dispatch: None,
        crew: None,
        base: None,
    };
    let payload = queued.encode().unwrap();
    let entry_id = store
        .queue_add(
            brokkr_store::NewEntry {
                payload: &payload,
                priority: 0,
                waits: &[],
            },
            brokkr_store::Attribution {
                operator: "tester",
                reason: "item 6",
            },
        )
        .unwrap();

    seed_capability_call(
        &mut store,
        "disp-parent",
        json!({"files": {}, "engine": "0.17.0", "queue_entry": {"entry": entry_id.0, "claim": 1}}),
        json!({
            "step": "seat-turn",
            "turn": 1,
            "tool": "WebSearch",
            "capability": "web-search",
            "dialect": "claude-native-search",
            "call_id": "c-parent",
            "call_state": "succeeded",
            "response_sha256": sha_real
        }),
    );

    // Since journal is `/work/.forge/forge.db` and checkout was `/work/tree`, external run state
    // lives beside the journal at `/work/.forge/runs/disp-parent`!
    let external = brokkr_runtime::places::dispatched_run_local(&db, &tree, "disp-parent").unwrap();
    assert_eq!(
        external,
        dot_forge.canonicalize().unwrap().join("runs/disp-parent")
    );
    write_retained_artifact(&external, &sha_real, body);

    // Invoke `inspect --capability-call` from cwd `/work` WITHOUT `--repo`!
    let args = inspect_args(&db, "disp-parent", true, Some("c-parent"));
    assert!(args.repo.is_none());
    let mut out = Vec::new();
    super::inspect_with(&work, args, &mut out, &viewed).unwrap();
    let rendered = String::from_utf8(out).unwrap();
    assert!(rendered.contains(r#""response":{"ok":true}"#), "{rendered}");

    // Also verify call_run_local resolves LoadedInspect::Port from parent `/work`
    // WITHOUT passing `/work/tree` explicitly, reading recorded checkout metadata.
    let events = store.load("disp-parent").unwrap();
    let mut port_ev = events[0].clone();
    port_ev.payload["secrets_store"] = json!(external.join("secrets.env").to_str().unwrap());
    port_ev.payload["checkout"] = json!(tree.to_str().unwrap());
    let port = super::LoadedInspect::Port(vec![port_ev.clone()]);
    assert_eq!(
        super::call_run_local(&work, None, "disp-parent", &port).unwrap(),
        external
    );

    // Legacy pre-upgrade unmapped port run lacking `checkout` still resolves its
    // `<journal_dir>/runs/<run>/secrets.env` pin when `--repo` was not passed.
    port_ev.payload.as_object_mut().unwrap().remove("checkout");
    let legacy_port = super::LoadedInspect::Port(vec![port_ev]);
    assert_eq!(
        super::call_run_local(&work, None, "disp-parent", &legacy_port).unwrap(),
        external
    );
}

#[test]
fn inspect_shows_egress_totals_in_both_formats_on_an_indexed_run() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let mut store = Store::open(&db).unwrap();
    let digest = brokkr_core::egress::EgressPolicy { rules: Vec::new() }
        .canonical_digest()
        .unwrap();
    seed_capability_call(
        &mut store,
        "egress",
        json!({"egress": {"s": digest}}),
        json!({"step": "seat-turn"}),
    );
    use crate::run_pages::{console, Console};
    let (shown, _) = console(&store, "egress", Console::Run, None, None, 0, 0).unwrap();
    assert_eq!(shown.view().egress, None);
    store
        .append_next(
            "egress",
            EventType::EffectCheckpointed,
            json!({
                "effect_id": "e", "attempt_id": "a", "site": "s",
                "checkpoint": {"step": "egress-proxy"},
                "egress": {
                    "decisions": [{"decision": {"outcome": "denied", "reason": "malformed_request"}}],
                    "dropped": {"allowed": 0, "denied": 8, "upstream_failed_after_egress": 0}
                }
            }),
            Some("a".into()),
            None,
        )
        .unwrap();
    let moved = store.head_hash("egress").unwrap();
    let (refreshed, read) = console(
        &store,
        "egress",
        Console::Run,
        Some(shown),
        Some(&moved),
        0,
        0,
    )
    .unwrap();
    assert_eq!(
        (refreshed.view().egress.unwrap().counts.denied, read),
        (9, 1),
        "the incremental read carries the one new checkpoint",
    );
    let head = store.open_run("egress").unwrap();
    let brokkr_store::RunRead::Current {
        state: Some(_),
        egress,
        page,
        ..
    } = store.run_read("egress", &head, head.seq).unwrap()
    else {
        panic!("expected an indexed run at the verified head");
    };
    use brokkr_core::egress::{EgressCounts, EgressTotals};
    let denials = |denied| EgressCounts {
        denied,
        ..Default::default()
    };
    assert_eq!(page.len(), 0);
    assert_eq!(
        egress,
        Some(EgressTotals {
            counts: denials(9),
            dropped: denials(8)
        })
    );
    let inspect = |json| {
        let args = InspectArgs {
            run: "egress".into(),
            read: crate::tests::read_at(&db, json),
            phase: None,
            seat: None,
            capability_call: None,
            repo: None,
        };
        let mut out = Vec::new();
        assert_eq!(
            super::inspect(dir.path(), args, &mut out).unwrap(),
            std::process::ExitCode::SUCCESS
        );
        String::from_utf8(out).unwrap()
    };
    let expected = "0 allowed, 9 denied, 0 failed after egress, 8 beyond the journal cap";
    let view: serde_json::Value = serde_json::from_str(&inspect(true)).unwrap();
    let human = inspect(false);
    assert_eq!(
        (
            view["egress"]["counts"]["denied"].as_u64(),
            human
                .lines()
                .find(|line| line.trim_start().starts_with("egress "))
                .map(str::trim)
        ),
        (Some(9), Some(format!("egress  {expected}").as_str()))
    );
    assert_eq!(view["egress"]["dropped"]["denied"], 8);
}
