//! The console's production read pays for what changed (#744): the
//! fleet's cadence over a journal that has not moved reads nothing, the
//! selected run included.

use brokkr_core::EventType;
use brokkr_store_pg::{
    test_support::{sample_manifest, sealed_env, MockPgServer},
    PgStore,
};
use serde_json::json;

use super::*;
use crate::fleet::kept_tests::{
    lost_in_its_log, swapped_in, unlisted, without_its_first_event, Swap, FIRST_EVENT_GONE,
    UNLISTED,
};
use crate::tests::running_store;
use brokkr_store::test_support::unmigrate;

/// The checkpoints the selected run carries beside its opening events.
const CHECKPOINTS: usize = 200;

/// The fixed instant this source reads at: an aggregate and "(ended)"
/// need one RFC 3339 clock, never the wall's.
const NOW: &str = "2026-01-02T00:00:00Z";

/// Append `event_type` with `payload` to `run_id` as the engine would,
/// handing the store the fold it appends onto, so the run's summary is
/// kept at its head (decision 0089 ruling 3).
fn append(db: &Path, run_id: &str, event_type: EventType, payload: serde_json::Value) {
    let mut store = Store::open(db).unwrap();
    let events = store.load(run_id).unwrap();
    store.carry(brokkr_core::summary::Account::whole(run_id, &events));
    store
        .append_next(run_id, event_type, payload, None, None)
        .unwrap();
}

/// A running run with an effect in flight, checkpointing in its attempt,
/// so the stream index keys its checkpoints and the console reads them a
/// page at a time.
fn checkpointing(db: &Path, run_id: &str) {
    running_store(db, run_id);
    append(
        db,
        run_id,
        EventType::EffectRequested,
        json!({"effect_id": "eff", "seat": "work", "phase": "work"}),
    );
    append(
        db,
        run_id,
        EventType::EffectStarted,
        json!({"effect_id": "eff", "attempt_id": "att"}),
    );
    for _ in 0..CHECKPOINTS {
        append(db, run_id, EventType::EffectCheckpointed, checkpoint());
    }
}

/// A checkpoint of the effect in flight, in its attempt.
fn checkpoint() -> serde_json::Value {
    json!({"effect_id": "eff", "attempt_id": "att", "checkpoint": {"step": "turn"}})
}

/// One frame of `brokkr tui` over `db`, open on `run`: how many events it
/// read, and the run view it drew, as JSON.
fn frame(db: &Path, kept: &mut Kept, run: &str, force: bool) -> (usize, String) {
    let (read, view, _) = framed(db, kept, run, force);
    (read, view)
}

/// [`frame`], and the words the fleet's row of `run` carries.
fn framed(db: &Path, kept: &mut Kept, run: &str, force: bool) -> (usize, String, Option<String>) {
    let ask = tui::Ask {
        run: Some(run),
        subject: None,
        run_level: false,
        force,
        fleet: true,
        tab: 0,
        window: Default::default(),
        live_rows: 0,
        live_offset: 0,
    };
    let views = read_views(db, true, ask, kept, &mut None, || NOW.to_string())
        .unwrap()
        .expect("the fleet's cadence draws a frame");
    let view = serde_json::to_string(&views.run).unwrap();
    let row = views.runs.runs.into_iter().find(|row| row.run_id == run);
    (kept.read, view, row.and_then(|row| row.detail))
}

/// The acceptance at the console's own source: with a run selected, the
/// fleet's cadence over a journal that has not moved reads no event, the
/// run's or the fleet's, and draws the run as it drew it. The fleet is a
/// page of the summary (decision 0089), which reads no event: what lands
/// in another run reads none; what lands in the selected run reads that
/// event alone, verified onto the head the run was read at, and what the
/// console shows again (#753, decision 0089 slice 3), never the run whole;
/// and `r` opens it again, its chain verified whole. Loading the selected
/// run at every frame (a `run_of` that keeps nothing) reads its 204 events
/// at the idle tick; one that opens the run again on a moved head reads
/// its 205 after the append.
#[test]
fn the_fleet_cadence_reads_nothing_of_a_journal_that_has_not_moved() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    checkpointing(&db, "selected");
    running_store(&db, "other");
    let selected = 4 + CHECKPOINTS;
    let mut kept = Kept::default();

    let (read, drawn) = frame(&db, &mut kept, "selected", true);
    assert_eq!(read, selected, "the run, and none of the fleet's events");
    assert_eq!(frame(&db, &mut kept, "selected", false), (0, drawn.clone()));

    append(
        &db,
        "other",
        EventType::PhaseEntered,
        json!({"phase": "on"}),
    );
    assert_eq!(frame(&db, &mut kept, "selected", false), (0, drawn.clone()));

    append(&db, "selected", EventType::EffectCheckpointed, checkpoint());
    let (read, moved) = frame(&db, &mut kept, "selected", false);
    assert_eq!(read, 1, "the event landed since, never the run");
    assert_ne!(moved, drawn);
    assert_eq!(frame(&db, &mut kept, "selected", false), (0, moved.clone()));
    assert_eq!(
        frame(&db, &mut kept, "selected", true),
        (selected + 1, moved)
    );
}

/// The open run is read again with the fleet when the journal beneath
/// the console is replaced by one that keeps its head and lost its first
/// event, moved into place or copied over it in place at its length: the
/// fleet's cadence draws no run, as the whole read loads none, where a
/// `moved` that asks only the head draws the run kept from the journal
/// that was moved, and a `run_of` that does not read the run whole when
/// the fleet does draws it from the one copied over.
#[test]
fn the_open_run_is_read_again_from_a_journal_replaced_beneath_it() {
    use std::os::unix::fs::MetadataExt;
    for swap in [Swap::Moved, Swap::InPlace] {
        let dir = tempfile::tempdir().unwrap();
        let (db, mut kept) = opened(dir.path());
        let before = std::fs::metadata(&db).unwrap();

        swapped_in(&without_its_first_event(&db, "selected"), &db, swap);
        let after = std::fs::metadata(&db).unwrap();
        let same = after.ino() == before.ino();
        assert_eq!(same, swap == Swap::InPlace, "{swap:?}");
        assert_eq!(after.len(), before.len(), "{swap:?}: the same length");
        read_again(&db, &mut kept, &format!("{swap:?}"));
    }
}

/// A console open on a checkpointing run, `selected`, in a fresh journal
/// under `dir` as a binary from before the summary left it, so the fleet
/// is the kept read (decision 0089 ruling 8), its first frame drawn:
/// where the journal is, and what the console keeps.
fn opened(dir: &Path) -> (std::path::PathBuf, Kept) {
    let db = dir.join("forge.db");
    checkpointing(&db, "selected");
    unmigrate(&rusqlite::Connection::open(&db).unwrap()).unwrap();
    let mut kept = Kept::default();
    let (_, drawn) = frame(&db, &mut kept, "selected", true);
    assert_ne!(drawn, "null");
    (db, kept)
}

/// The fleet's next frame over `db` draws no run, as the whole read loads
/// none, and shows the run quarantined in the whole read's words. `case`
/// names the case.
fn read_again(db: &Path, kept: &mut Kept, case: &str) {
    let drawn = frame(db, kept, "selected", false);
    assert_eq!(drawn, (0, "null".into()), "{case}");
    let Pages::Kept { rows, .. } = &kept.fleet else {
        panic!("{case}: a journal the summary does not page is read the kept way");
    };
    let words = rows[0].detail.as_deref();
    assert_eq!(words, Some(FIRST_EVENT_GONE), "{case}");
}

/// On a journal the summary pages, a row lost below the selected run's
/// head is not seen by the fleet, whose page checks a row against its
/// run's head alone (decision 0089 ruling 5), but the opened run is: its
/// rows are counted at every frame, it is read again and refused, and the
/// refusal is the fleet's row of it, quarantined in the store's words.
#[test]
fn the_opened_run_is_read_again_when_a_row_below_its_head_is_lost() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    checkpointing(&db, "selected");
    let mut kept = Kept::default();
    let (_, drawn, healthy) = framed(&db, &mut kept, "selected", true);
    assert_ne!(drawn, "null");
    assert_eq!(healthy, None);
    let _held = lost_in_its_log(&db, "selected");
    let refused = Some(FIRST_EVENT_GONE.to_string());
    let frame = framed(&db, &mut kept, "selected", false);
    assert_eq!(frame, (0, "null".into(), refused));
    assert!(matches!(kept.fleet, Pages::Summary(_)));
}

/// The open run is read again with the fleet when its first event is lost
/// into the write-ahead log of a connection held open, the journal file
/// untouched: the fleet's cadence draws no run and shows the whole read's
/// quarantine, where a `refresh` that counts only when the journal file's
/// length or times moved draws the run as it was kept.
#[test]
fn the_open_run_is_read_again_when_a_row_is_lost_in_the_write_ahead_log() {
    let dir = tempfile::tempdir().unwrap();
    let (db, mut kept) = opened(dir.path());
    let _held = lost_in_its_log(&db, "selected");
    read_again(&db, &mut kept, "in the log");
}

/// The fleet's cadence off, open on `selected`, asking the window of
/// `filter` from its top.
fn asked(filter: &str) -> tui::Ask<'static> {
    tui::Ask {
        run: Some("selected"),
        subject: None,
        run_level: false,
        force: false,
        fleet: false,
        tab: 0,
        window: tui::Window {
            after: None,
            filter: filter.to_string(),
        },
        live_rows: 0,
        live_offset: 0,
    }
}

/// Decision 0089 rulings 5 and 6: a frame whose window alone moved is
/// read, where one at the window it has is not; and the run it opens, which
/// the store refuses whole and its window does not list, is listed refused
/// beside the window's rows and counted with them.
#[test]
fn a_moved_window_lists_the_opened_run_s_refusal_it_does_not_hold() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    checkpointing(&db, "selected");
    running_store(&db, "other");
    let mut kept = Kept::default();
    framed(&db, &mut kept, "selected", true);
    let clock = || NOW.to_string();
    let still = read_views(&db, true, asked(""), &mut kept, &mut None, clock);
    assert!(still.unwrap().is_none(), "nothing moved");
    let _held = lost_in_its_log(&db, "selected");
    let views = read_views(&db, true, asked("other"), &mut kept, &mut None, clock);
    let views = views.unwrap().expect("the window moved");
    let rows: Vec<(String, Option<String>)> = views
        .runs
        .runs
        .iter()
        .map(|row| (row.run_id.clone(), row.detail.clone()))
        .collect();
    let refused = Some(FIRST_EVENT_GONE.to_string());
    let listed = [
        ("other".to_string(), None),
        ("selected".to_string(), refused),
    ];
    assert_eq!((rows, views.runs.count), (listed.to_vec(), 2));
    assert_eq!(
        (views.window, views.run.is_none()),
        (asked("other").window, true)
    );
}

/// Decision 0089 ruling 6: under a filter the console reads the fleet
/// forward by keyset and keeps only the rows the filter keeps, the page
/// of them and the one ahead, with the key past the first page of them;
/// the window there holds the rest. Of 300 runs, 100 are kept.
#[test]
fn a_filtered_window_holds_the_page_it_keeps_and_the_one_ahead() {
    use brokkr_store::test_support::{generate, Generated, Standing, Width};
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let now = "2026-10-20T00:00:00Z";
    let at = time::OffsetDateTime::parse(now, &time::format_description::well_known::Rfc3339);
    let runs: Vec<Generated> = (0..300)
        .map(|n| Generated {
            run_id: match n % 3 {
                0 => format!("kept-{n:03}"),
                _ => format!("other-{n:03}"),
            },
            standing: Standing::Finished,
            events: 3,
            last_at: (at.unwrap() - time::Duration::minutes(n))
                .format(&time::format_description::well_known::Rfc3339)
                .unwrap(),
            width: Width::Narrow,
        })
        .collect();
    generate(&Store::open(&db).unwrap(), &runs).unwrap();
    let store = Store::open_read_only(&db).unwrap();
    let window = |after| tui::Window {
        after,
        filter: "kept".to_string(),
    };
    let read = |window: &tui::Window| {
        let listed = fleet_page(&store, &mut Kept::default(), now, (window, None), None);
        let listed = listed.unwrap();
        let ids: Vec<String> = listed.runs.runs.into_iter().map(|row| row.run_id).collect();
        (ids, listed.ahead)
    };
    let (first, ahead) = read(&window(None));
    let kept: Vec<String> = (0..100).map(|n| format!("kept-{:03}", 3 * n)).collect();
    assert_eq!(first, kept);
    let ahead = ahead.unwrap();
    assert_eq!(ahead.run_id, "kept-147");
    let (second, past) = read(&window(Some(ahead)));
    assert_eq!((second, past), (kept[50..].to_vec(), None));
}

/// Decision 0089 ruling 6: the console's window is one read of the
/// journal, so a writer that moves a stale running run out of NeedsYou
/// into Running between the sections' reads lists it once, as it stood
/// when the window's read began.
#[test]
fn a_run_a_writer_moves_between_the_sections_reads_lists_once_in_the_window() {
    use crate::tests::envelope_builder::EnvelopeBuilder;
    use brokkr_store::test_support::{plant_envelope, plant_run};
    use std::cell::Cell;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let stale = "2026-01-01T00:00:00Z";
    drop(Store::open(&db).unwrap());
    let started = json!({"feature": "moved", "manifest": {}});
    let started = EnvelopeBuilder::new(EventType::RunStarted, started)
        .run("moved")
        .at(stale)
        .sealed();
    let planting = rusqlite::Connection::open(&db).unwrap();
    plant_run(&planting, "moved", "{}").unwrap();
    plant_envelope(&planting, &started).unwrap();
    drop(planting);
    drop(Store::open(&db).unwrap());
    let store = Store::open_read_only(&db).unwrap();
    let now = time::OffsetDateTime::now_utc()
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap();
    let fired = Cell::new(false);
    let keep = |row: &brokkr_view::RunRow| {
        if !fired.replace(true) {
            append(
                &db,
                "moved",
                EventType::PhaseEntered,
                json!({"phase": "on"}),
            );
        }
        row.run_id == "moved"
    };
    let window = tui::Window::default();
    let listed = fleet_page_with(
        &store,
        &mut Kept::default(),
        (&now, None),
        (&window, None),
        &keep,
    )
    .unwrap();
    let rows: Vec<(String, Option<String>)> = listed
        .runs
        .runs
        .into_iter()
        .map(|row| (row.run_id, row.last_recorded_at))
        .collect();
    assert!(fired.get(), "the writer moved the run mid-window");
    assert_eq!(rows, [("moved".to_string(), Some(stale.to_string()))]);
    let section = brokkr_store::test_support::lane(&store, "moved");
    assert_eq!(section.as_deref(), Some("running"));
}

/// A journal whose runs the store cannot list is the frame's refusal, in
/// the store's own words: the console draws no fleet it could not read.
#[test]
fn a_journal_whose_runs_cannot_be_listed_refuses_the_frame_in_the_stores_words() {
    let dir = tempfile::tempdir().unwrap();
    let db = unlisted(dir.path());
    let ask = tui::Ask {
        run: None,
        subject: None,
        run_level: false,
        force: false,
        fleet: true,
        tab: 0,
        window: Default::default(),
        live_rows: 0,
        live_offset: 0,
    };
    let refused = read_views(&db, true, ask, &mut Kept::default(), &mut None, || {
        NOW.to_string()
    })
    .err()
    .expect("a fleet the store cannot list is refused");
    assert_eq!(refused.to_string(), UNLISTED);
}

/// INFO `tui-pinned-store-reload`: `Kept` caches the opened run's
/// `secrets_store` pin across frames and invalidates on run switch, `force`, or
/// journal replacement.
#[test]
fn tui_caches_pinned_store_per_opened_run_until_switch_force_or_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    let mut store = Store::open(&db).unwrap();
    for (run, pin) in [
        ("run-a", "/opt/host-a/secrets.env"),
        ("run-b", "/opt/host-b/secrets.env"),
    ] {
        store
            .create_run(run, "b", "d", &serde_json::json!({}))
            .unwrap();
        store
            .append_next(
                run,
                brokkr_core::EventType::RunStarted,
                serde_json::json!({"feature": "f", "secrets_store": pin}),
                None,
                None,
            )
            .unwrap();
    }
    let mut kept = Kept::default();
    assert_eq!(
        pinned_for(&mut kept, &store, "run-a", false),
        Ok(Some(std::path::PathBuf::from("/opt/host-a/secrets.env")))
    );
    // Replace cached value with a sentinel to prove a subsequent non-forced
    // frame for the same run reuses the cache without calling `store.load`.
    kept.pinned = Some((
        "run-a".into(),
        Some(std::path::PathBuf::from("/cached-sentinel")),
    ));
    assert_eq!(
        pinned_for(&mut kept, &store, "run-a", false),
        Ok(Some(std::path::PathBuf::from("/cached-sentinel")))
    );
    // Switching to another run reloads for the new run.
    assert_eq!(
        pinned_for(&mut kept, &store, "run-b", false),
        Ok(Some(std::path::PathBuf::from("/opt/host-b/secrets.env")))
    );
    // Explicit force reloads from the store.
    kept.pinned = Some(("run-b".into(), None));
    assert_eq!(
        pinned_for(&mut kept, &store, "run-b", true),
        Ok(Some(std::path::PathBuf::from("/opt/host-b/secrets.env")))
    );
    // Journal replacement clears the cached pin.
    kept.invalidate_pin(false);
    assert!(kept.pinned.is_some());
    kept.invalidate_pin(true);
    assert!(kept.pinned.is_none());
}

/// A run started with `pin` as its `secrets_store`.
fn started_with(store: &mut Store, run: &str, pin: serde_json::Value) {
    store.create_run(run, "b", "d", &json!({})).unwrap();
    let started = json!({"feature": "f", "secrets_store": pin});
    store
        .append_next(run, EventType::RunStarted, started, None, None)
        .unwrap();
}

/// #1461: only a pin that read is kept. An error is read again at the next
/// resolution, refusing while it stands and not once it has cleared, and a
/// forced read that errs drops the pin kept before it.
#[test]
fn tui_keeps_only_a_pin_that_read() {
    use local_transcript::PinnedStoreError;

    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(&dir.path().join("forge.db")).unwrap();
    started_with(&mut store, "bad", json!(7));
    let mut kept = Kept::default();
    for _ in 0..2 {
        let refused = pinned_for(&mut kept, &store, "bad", false);
        assert!(
            matches!(refused, Err(PinnedStoreError::Malformed { .. })),
            "{refused:?}"
        );
        assert_eq!(kept.pinned, None);
    }

    let refused = pinned_for(&mut kept, &store, "late", false);
    assert!(
        matches!(refused, Err(PinnedStoreError::Load { .. })),
        "{refused:?}"
    );
    assert_eq!(kept.pinned, None);
    started_with(&mut store, "late", json!("/opt/late/secrets.env"));
    let read = Some(PathBuf::from("/opt/late/secrets.env"));
    assert_eq!(
        pinned_for(&mut kept, &store, "late", false),
        Ok(read.clone())
    );
    assert_eq!(kept.pinned, Some(("late".into(), read)));

    kept.pinned = Some(("bad".into(), None));
    let refused = pinned_for(&mut kept, &store, "bad", true);
    assert!(
        matches!(refused, Err(PinnedStoreError::Malformed { .. })),
        "{refused:?}"
    );
    assert_eq!(kept.pinned, None);
}

fn fleet_store() -> (MockPgServer, PgStore) {
    let server = MockPgServer::start();
    let writer = PgStore::connect(&server.config()).unwrap();
    (server, writer)
}

fn seed_pages(writer: &PgStore, last: usize) {
    use brokkr_store::ports::EventLog;
    for n in 0..=last {
        let id = format!("page-{n:04}");
        let events =
            crate::store_target::read_tests::started_and_completed_events_at(&id, &id, NOW, NOW);
        writer
            .import_run_stream(&id, &sample_manifest(&id), &events)
            .unwrap();
    }
}

#[test]
fn shared_store_pages_and_latest_only_open_selected_streams() {
    use crate::store_target::read_tests::started_and_completed_events_at;
    use brokkr_store::ports::{catch_up_runs, EventLog};

    let (server, writer) = fleet_store();
    let add = |id: &str, stamp| {
        let events = started_and_completed_events_at(id, id, stamp, stamp);
        writer
            .import_run_stream(id, &sample_manifest(id), &events)
            .unwrap();
    };
    seed_pages(&writer, AHEAD_ROWS);
    catch_up_runs(&writer, &writer, &|| false).unwrap();
    let port = reader(server.url());
    server.db.lock().unwrap().queries.clear();
    let mut source = browse(port.clone());
    let fleet = || tui::Ask {
        run: None,
        ..asked("")
    };
    let first = source(fleet()).unwrap().unwrap();
    assert_eq!(first.runs.count, AHEAD_ROWS);
    assert_eq!(first.unread.older, 1);
    assert!(source(fleet()).unwrap().is_none());
    assert!(source(tui::Ask {
        fleet: true,
        ..fleet()
    })
    .unwrap()
    .is_some());
    let mut next = fleet();
    next.window.after = first.ahead;
    let second = source(next).unwrap().unwrap();
    assert_eq!(
        second.runs.runs[0].run_id,
        first.runs.runs[PAGE_ROWS].run_id
    );
    let latest = format!("page-{AHEAD_ROWS:04}");
    assert_eq!(port.inspect("latest", NOW).unwrap().1, latest);
    let reads = || {
        server
            .db
            .lock()
            .unwrap()
            .queries
            .iter()
            .filter(|sql| {
                sql.starts_with("SELECT seq, event_hash, envelope_json FROM brokkr_events")
            })
            .count()
    };
    assert_eq!(reads(), 1);
    let detail = source(tui::Ask {
        run: Some("page-0000"),
        ..fleet()
    })
    .unwrap()
    .unwrap();
    assert_eq!(detail.run.unwrap().event_count, 2);
    assert_eq!(reads(), 2);
    let filtered = source(tui::Ask {
        run: None,
        ..asked("page-0000")
    })
    .unwrap()
    .unwrap();
    assert_eq!(filtered.runs.count, 1);
    assert_eq!(filtered.runs.runs[0].run_id, "page-0000");

    // A cut creation stamp needs its original stream before ordering.
    add("long-stamp", "2026-12-29T00:00:00.123456789012345678901Z");
    catch_up_runs(&writer, &writer, &|| false).unwrap();
    let before = reads();
    assert_eq!(port.selected("latest").unwrap().0, "long-stamp");
    assert_eq!(reads() - before, 2);

    // A server without summaries answers the same selector.
    server
        .db
        .lock()
        .unwrap()
        .omit_tables
        .insert("brokkr_kept_runs".into());
    assert_eq!(port.selected("latest").unwrap().0, "long-stamp");
}

#[test]
fn shared_store_watch_pins_its_run_and_refuses_local_transcript_access() {
    use crate::run_view::{Viewer, Watching, PRODUCTION};
    use crate::store_target::read::Source;
    use brokkr_store::ports::{EventLog, FsEventLog};
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("seed.db");
    checkpointing(&db, "selected");
    let store = Store::open_read_only(&db).unwrap();
    let log = FsEventLog::open(dir.path().join("runs")).unwrap();
    log.import_run_stream("selected", &json!({}), &store.load("selected").unwrap())
        .unwrap();
    let target = || crate::TargetArgs {
        store: Some(format!("fs:{}", dir.path().display())),
        ..Default::default()
    };
    let args = crate::TuiArgs {
        run: Some("sel".into()),
        target: target(),
    };
    let viewer = Viewer {
        browse: |_, id, watched| {
            assert_eq!(id.as_deref(), Some("selected"));
            assert!(matches!(watched, tui::Watched::Console));
            Ok(tui::Closed::Quit)
        },
        ..PRODUCTION
    };
    assert_eq!(
        crate::verbs::readouts::tui(dir.path(), args, crate::run_tui, &viewer).unwrap(),
        std::process::ExitCode::SUCCESS
    );
    let Source::Port(port) = target().read(dir.path()).unwrap() else {
        panic!("expected fs")
    };
    let label = port.label();
    let viewer = Viewer {
        browse: |port, id, watched| {
            assert_eq!(id.as_deref(), Some("selected"));
            assert!(matches!(watched, tui::Watched::Journal(id) if id == "selected"));
            let mut source = browse(port);
            assert!(source(asked("")).unwrap().is_some());
            let run = source(tui::Ask {
                run_level: true,
                ..asked("")
            })
            .unwrap()
            .unwrap();
            let part = &run.run.unwrap().participants[0];
            let subject = tui::Subject::of(0, None, "selected".into(), part);
            let pane = source(tui::Ask {
                subject: Some(subject),
                run_level: true,
                ..asked("")
            })
            .unwrap()
            .unwrap();
            let refusal = pane.transcript.unwrap();
            assert_eq!(
                refusal.unavailable,
                Some(brokkr_view::transcript::Unavailable::Unreadable)
            );
            assert!(refusal
                .explanation
                .unwrap()
                .contains("transcript unavailable on fs:"));
            Ok(tui::Closed::Quit)
        },
        ..PRODUCTION
    };
    let (selected, id) = Watching::resolve(dir.path(), Source::Port(port), "sel").unwrap();
    assert_eq!(selected.label(), label);
    assert_eq!(
        selected.watch(&id, &viewer).unwrap(),
        std::process::ExitCode::from(crate::Exit::Running)
    );
    assert!(!dir.path().join("index.db").exists());
    assert!(!dir.path().join("queue.db").exists());
}

fn split_reader(root: &Path) -> std::sync::Arc<crate::store_target::read::PortReader> {
    use brokkr_store::ports::{EventLog, FsEventLog};
    let log = FsEventLog::open(root.join("runs")).unwrap();
    for id in ["selected", "healthy"] {
        let events =
            crate::store_target::read_tests::started_and_completed_events_at(id, id, NOW, NOW);
        log.import_run_stream(
            id,
            &brokkr_store_pg::test_support::sample_manifest(id),
            &events,
        )
        .unwrap();
    }
    reader(format!("fs:{}", root.display()))
}

fn reader(target: String) -> std::sync::Arc<crate::store_target::read::PortReader> {
    let args = crate::TargetArgs {
        store: Some(target),
        ..Default::default()
    };
    let crate::store_target::read::Source::Port(port) = args.read(Path::new(".")).unwrap() else {
        panic!("expected a port")
    };
    port
}

fn assert_quarantined(list: &RunsView, reason: &str) {
    let bad = list
        .runs
        .iter()
        .find(|row| row.run_id == "selected")
        .unwrap();
    assert_eq!(bad.quarantine, Some(brokkr_view::Quarantine::DoesNotLoad));
    assert!(bad.detail.as_ref().unwrap().contains(reason));
}

#[test]
fn shared_store_quarantines_only_the_damaged_selection() {
    for name in ["events.ndjson", "manifest.json"] {
        let dir = tempfile::tempdir().unwrap();
        let mut source = browse(split_reader(dir.path()));
        // First cache a healthy row so the next poll must recheck it.
        if name == "events.ndjson" {
            let opened = source(asked("")).unwrap().unwrap();
            assert_eq!(opened.run.unwrap().event_count, 2);
        }
        std::fs::write(dir.path().join("runs/selected").join(name), b"bad json\n").unwrap();
        for tick in 0..=crate::WATCH_TRANSIENT_FRAMES {
            let run_level = tick == 1;
            let frame = source(tui::Ask {
                fleet: true,
                run_level,
                ..asked("")
            })
            .unwrap()
            .unwrap();
            assert!(frame.run.is_none());
            assert_quarantined(&frame.runs, name);
            assert_eq!(frame.runs.count, if run_level { 1 } else { 2 });
        }
        let healthy = source(tui::Ask {
            run: Some("healthy"),
            run_level: true,
            ..asked("")
        })
        .unwrap()
        .unwrap();
        assert_eq!(healthy.run.unwrap().event_count, 2);
    }
}

#[test]
fn shared_store_missing_events_quarantines_then_vanishes_without_a_fleet_tick() {
    let dir = tempfile::tempdir().unwrap();
    let port = split_reader(dir.path());
    let run = dir.path().join("runs/selected");
    let events = run.join("events.ndjson");
    std::fs::remove_file(&events).unwrap();
    // Only absence is damage. Opening a non-regular file must still refuse.
    std::fs::create_dir(&events).unwrap();
    let Err(error) = port.opened("selected", NOW) else {
        panic!("opened a non-regular event file")
    };
    assert!(matches!(
        error.downcast_ref::<crate::store_target::read::PortReadError>(),
        Some(crate::store_target::read::PortReadError::Store(StoreError::Io(err)))
            if err.kind() == std::io::ErrorKind::Other
    ));
    std::fs::remove_dir(&events).unwrap();
    assert!(run.join("manifest.json").is_file() && run.join("tip.json").is_file());
    assert!(matches!(
        port.head("selected"),
        Err(StoreError::Damaged {
            damage: brokkr_store::Damage::MissingEvents,
            ..
        })
    ));
    let mut source = browse(port);
    let list = source(asked("")).unwrap().unwrap().runs;
    assert_eq!(list.count, 2);
    assert_quarantined(&list, "missing events.ndjson");
    assert!(source(asked("")).unwrap().is_none());
    std::fs::remove_dir_all(run).unwrap();
    let after = source(asked("")).unwrap().unwrap();
    assert_eq!(after.runs.count, 1);
    assert_eq!(after.runs.runs[0].run_id, "healthy");
    assert_eq!(after.runs.runs[0].seq, Some(2));
}

#[test]
fn shared_store_vanishes_between_head_and_open() {
    use brokkr_store::ports::EventLog;
    for run_level in [true, false] {
        let (server, writer) = fleet_store();
        let id = "selected";
        seed_pages(&writer, AHEAD_ROWS - 1);
        let events = crate::store_target::read_tests::started_and_completed_events_at(
            id,
            id,
            NOW,
            "2026-01-02T01:00:00Z",
        );
        writer
            .import_run_stream(id, &sample_manifest(id), &events)
            .unwrap();
        // The disappearing row would lead the first page by its later stamp.
        brokkr_store::ports::catch_up_runs(&writer, &writer, &|| false).unwrap();
        let mut source = browse(reader(server.url()));
        server.db.lock().unwrap().on_query = Some((
            "SELECT manifest_json FROM brokkr_runs WHERE run_id = $1".into(),
            std::sync::Arc::new(|db| {
                db.runs.remove("selected").unwrap();
            }),
        ));
        let ask = || tui::Ask {
            run_level,
            ..asked("")
        };
        let frame = source(ask()).unwrap().unwrap();
        assert!(frame.run.is_none());
        if run_level {
            assert_eq!(frame.runs.count, 1);
            let missing = StoreError::RunNotFound(id.into());
            assert_eq!(
                frame.runs.runs[0].detail.as_deref(),
                Some(missing.to_string().as_str())
            );
        } else {
            assert_eq!(frame.ahead.unwrap().run_id, "page-0050");
            assert_eq!(frame.runs.count, AHEAD_ROWS);
            assert_eq!(frame.runs.runs[PAGE_ROWS].run_id, "page-0049");
        }
        assert!(source(ask()).unwrap().is_none());
    }
}

#[test]
fn shared_store_watch_retries_frame_at_unchanged_head() {
    let dir = tempfile::tempdir().unwrap();
    let watching = crate::run_view::Watching::Port(split_reader(dir.path()));
    let queue = dir.path().join("queue.db");
    std::fs::create_dir(&queue).unwrap();
    let mut frames = Vec::new();
    let style = crate::render::Style::plain(80);
    let mut clock = || NOW.into();
    let exit = crate::watch_loop(
        &watching,
        "selected",
        1,
        crate::WatchFrames::new(false, &style, &mut frames, &mut clock),
        &mut |_| std::fs::remove_dir(&queue).unwrap(),
        2,
    )
    .unwrap();
    let text = String::from_utf8(frames).unwrap();
    assert_eq!(
        text.matches("the journal is not readable right now")
            .count(),
        1
    );
    assert!(text.contains("selected"), "{text}");
    assert_eq!(exit, std::process::ExitCode::SUCCESS);
}

fn live_events(id: &str) -> Vec<brokkr_core::EventEnvelope> {
    let mut live =
        crate::store_target::read_tests::started_and_completed_events_at(id, id, NOW, NOW);
    live.truncate(1);
    for (kind, payload) in crate::fleet::kept_tests::in_flight(id).into_iter().skip(1) {
        live.push(sealed_env(
            id,
            live.len() as u64 + 1,
            &live.last().unwrap().event_hash,
            kind,
            payload,
            NOW,
        ));
    }
    live
}

#[test]
fn shared_store_window_loses_only_the_vanished_run() {
    let dir = tempfile::tempdir().unwrap();
    let port = split_reader(dir.path());
    let mut fleet = crate::store_target::read::PortWindow::default();
    let mut source = browse(port.clone());
    let window = Default::default();
    assert_eq!(fleet.read(&port, &window, NOW).unwrap().runs.count, 2);
    assert_eq!(source(asked("")).unwrap().unwrap().runs.count, 2);
    std::fs::remove_dir_all(dir.path().join("runs/selected")).unwrap();
    let after = fleet.read(&port, &window, NOW).unwrap();
    assert_eq!(after.runs.count, 1);
    assert_eq!(after.runs.runs[0].run_id, "healthy");
    for _ in 0..=crate::WATCH_TRANSIENT_FRAMES {
        let frame = source(tui::Ask {
            fleet: true,
            ..asked("")
        })
        .unwrap()
        .unwrap();
        assert_eq!(frame.runs.count, 1);
        assert_eq!(frame.runs.runs[0].run_id, "healthy");
        assert!(frame.run.is_none());
    }
}

#[test]
fn shared_store_window_rechecks_winners_past_the_fold_budget() {
    use crate::store_target::read::PortWindow;
    use brokkr_store::ports::{catch_up_runs, EventLog};
    let (server, writer) = fleet_store();
    let mut starts = Vec::new();
    for n in 0..=AHEAD_ROWS + 1 {
        let id = format!("batch-{n:03}");
        let events =
            crate::store_target::read_tests::started_and_completed_events_at(&id, &id, NOW, NOW);
        let len = if n > AHEAD_ROWS { 2 } else { 1 };
        writer
            .import_run_stream(&id, &sample_manifest(&id), &events[..len])
            .unwrap();
        starts.push((id, events));
        if n == AHEAD_ROWS {
            catch_up_runs(&writer, &writer, &|| false).unwrap();
        }
    }
    let port = reader(server.url());
    let mut fleet = PortWindow::default();
    let mut poll = || {
        fleet
            .read(&port, &Default::default(), "2026-02-01T00:00:00Z")
            .unwrap()
    };
    let first = poll();
    assert_eq!(first.unread.behind, 0);
    // All earlier heads change. The last held run stays live and the
    // unindexed tail competes with the changed rows for the fold budget.
    for (id, events) in &starts[..AHEAD_ROWS] {
        writer
            .append_envelopes(id, (1, &events[0].event_hash), &events[1..])
            .unwrap();
    }
    let next = poll();
    assert_eq!(next.runs.runs[0].run_id, starts[AHEAD_ROWS].0);
    assert_eq!(
        next.unread,
        tui::Unread {
            older: 1,
            behind: 0
        }
    );
    for _ in 0..4 {
        let done = poll();
        assert_eq!(done.runs.runs[0].run_id, starts[AHEAD_ROWS].0);
        assert_eq!(
            done.unread,
            tui::Unread {
                older: 2,
                behind: 0
            }
        );
    }
}

#[test]
fn shared_store_window_skips_whole_features_on_every_poll() {
    use brokkr_store::ports::{catch_up_runs, EventLog};
    let (server, writer) = fleet_store();
    let feature = format!("title\n{}", "body".repeat(16_384));
    for (id, count) in [("live", 1), ("done", 2)] {
        let events = crate::store_target::read_tests::started_and_completed_events_at(
            id, &feature, NOW, NOW,
        );
        writer
            .import_run_stream(id, &sample_manifest(&feature), &events[..count])
            .unwrap();
    }
    // The second batch rechecks retained rows without opening any
    // start events, including the two with large features.
    seed_pages(&writer, AHEAD_ROWS);
    catch_up_runs(&writer, &writer, &|| false).unwrap();
    let port = reader(server.url());
    let mut fleet = crate::store_target::read::PortWindow::default();
    server.db.lock().unwrap().queries.clear();
    for tick in 0..2 {
        let frame = fleet.read(&port, &Default::default(), NOW).unwrap();
        assert_eq!(frame.runs.count, AHEAD_ROWS);
        assert!(frame.runs.runs.iter().any(|row| row.run_id == "live"));
        assert_eq!(
            frame.runs.runs.iter().any(|row| row.run_id == "page-0098"),
            tick == 0
        );
        if tick == 0 {
            server.db.lock().unwrap().runs.remove("page-0098");
        }
    }
    let db = server.db.lock().unwrap();
    let queries: Vec<_> = db
        .queries
        .iter()
        .filter(|q| q.starts_with("SELECT r.run_id, k."))
        .collect();
    assert_eq!(queries.len(), 2);
    assert!(db
        .queries
        .iter()
        .any(|q| q.starts_with("SELECT r.run_id, h.seq, h.event_hash")));
    for q in &db.queries {
        if !q.starts_with("SELECT r.run_id, k.") {
            assert!(!q.contains("envelope_json"), "{q}");
        }
    }
    for query in queries {
        assert!(
            query.contains("k.row_json") && !query.contains("k.kept_json"),
            "{query}"
        );
    }
}

#[test]
fn shared_store_fleet_omits_large_nul_checkpoints() {
    use brokkr_store::ports::{catch_up_runs, EventLog, KeptAsk, KeptRow, ProjectionStore};
    let (server, writer) = fleet_store();
    let id = "checkpoint";
    let mut live = live_events(id);
    let mut payload = checkpoint();
    payload["note"] = format!("\0{}", "x".repeat(100_000)).into();
    live.push(sealed_env(
        id,
        5,
        &live[3].event_hash,
        EventType::EffectCheckpointed,
        payload,
        NOW,
    ));
    writer
        .import_run_stream(id, &sample_manifest(id), &live)
        .unwrap();
    catch_up_runs(&writer, &writer, &|| false).unwrap();
    assert_eq!(
        server.db.lock().unwrap().events_jsonb[&(id.into(), 5)],
        None
    );
    let ask = KeptAsk::FleetOf(vec![id.into()]);
    let rows = writer.kept_runs(&ask).unwrap().unwrap();
    let db = server.db.lock().unwrap();
    assert!(db
        .queries
        .iter()
        .any(|q| q.contains(r#"h.envelope IS NULL AND strpos(h.envelope_json, '"waits"') > 0"#)));
    assert!(matches!(
        rows[0].kept,
        Some(KeptRow::Fleet(_, (5, _), None))
    ));
}

fn live_waits() -> serde_json::Value {
    json!([{"site":"a","provider":"claude","route":"anthropic","words":"busy",
        "seconds":18000,"until":"2026-01-02T05:00:00Z","rounds":1}])
}

#[test]
fn shared_store_fleet_places_a_wait_on_the_start_like_the_stream() {
    use brokkr_store::ports::{catch_up_runs, EventLog};
    let (server, writer) = fleet_store();
    let id = "waiting";
    let manifest = sample_manifest(id);
    let start = sealed_env(
        id,
        1,
        brokkr_core::canonical::ZERO_HASH,
        EventType::RunStarted,
        json!({"feature":id,"manifest":manifest,"initial_phase":"implement","waits":live_waits()}),
        NOW,
    );
    writer.import_run_stream(id, &manifest, &[start]).unwrap();
    catch_up_runs(&writer, &writer, &|| false).unwrap();
    let port = reader(server.url());
    let now = "2026-01-02T04:00:00Z";
    let (stream, _) = port.opened(id, now).unwrap().unwrap();
    assert_eq!(stream.waits.waits.len(), 1);
    let mut fleet = crate::store_target::read::PortWindow::default();
    let listed = fleet.read(&port, &Default::default(), now).unwrap();
    let row = &listed.runs.runs[0];
    assert_eq!(row.waits, stream.waits);
    assert_eq!(brokkr_view::section_of(row, now), Section::Running);
}

#[test]
fn shared_store_window_places_waits_before_cutting_cursors() {
    use crate::store_target::read::PortWindow;
    use brokkr_store::ports::{catch_up_runs, EventLog};
    let (server, writer) = fleet_store();
    // Exactly one page ends with a live wait. Without its head it would
    // be stale and sort before every run needing the operator.
    let id = "z-wait";
    let mut live = live_events(id);
    let fail = json!({"effect_id":"eff","attempt_id":"att","error":"rate_limit", "note":"\0",
        "waits":live_waits()});
    live.push(sealed_env(
        id,
        5,
        &live[3].event_hash,
        EventType::EffectFailed,
        fail,
        NOW,
    ));
    writer
        .import_run_stream(id, &sample_manifest(id), &live)
        .unwrap();
    for n in 0..AHEAD_ROWS {
        let run = format!("run-{n:03}");
        let mut events =
            crate::store_target::read_tests::started_and_completed_events_at(&run, &run, NOW, NOW);
        if n < PAGE_ROWS - 1 {
            events.truncate(1);
        }
        writer
            .import_run_stream(&run, &sample_manifest(&run), &events)
            .unwrap();
    }
    catch_up_runs(&writer, &writer, &|| false).unwrap();
    let port = reader(server.url());
    let mut fleet = PortWindow::default();
    let now = "2026-01-02T04:00:00Z";
    let first = fleet.read(&port, &Default::default(), now).unwrap();
    let ahead = first.ahead.unwrap();
    assert_eq!(
        (ahead.section, ahead.run_id.as_str()),
        (Section::Running, id)
    );
    assert_eq!(first.runs.runs[PAGE_ROWS - 1].run_id, id);
    let next = first.runs.page.unwrap().next.unwrap();
    assert_eq!(
        (next.section, next.run_id.as_str()),
        (Section::Recent, "run-050")
    );
    let window = tui::Window {
        after: Some(ahead),
        ..Default::default()
    };
    let second = fleet.read(&port, &window, now).unwrap();
    assert_eq!(second.runs.count, PAGE_ROWS + 1);
    assert_eq!(second.runs.runs[0].run_id, "run-099");
}

#[test]
fn shared_store_window_bounds_stream_reads_during_checkpoints() {
    use brokkr_store::ports::{catch_up_runs, EventLog};
    use std::sync::Arc;
    let (server, writer) = fleet_store();
    let writer = Arc::new(writer);
    seed_pages(&writer, AHEAD_ROWS);
    let id = "active";
    let live = live_events(id);
    writer
        .import_run_stream(id, &sample_manifest(id), &live)
        .unwrap();
    let mut source = browse(reader(server.url()));
    let ask = || tui::Ask {
        run: None,
        fleet: true,
        ..asked("")
    };
    let stream = "SELECT seq, event_hash, envelope_json FROM brokkr_events WHERE run_id = $1 ORDER BY seq ASC";
    let checkpoint_writer = writer.clone();
    let advance = move || {
        let (seq, hash) = checkpoint_writer.head(id).unwrap();
        let event = sealed_env(
            id,
            seq + 1,
            &hash,
            EventType::EffectCheckpointed,
            checkpoint(),
            NOW,
        );
        checkpoint_writer
            .append_envelopes(id, (seq, &hash), &[event])
            .unwrap();
    };
    server.db.lock().unwrap().queries.clear();
    server.db.lock().unwrap().on_query_unlocked = Some((stream.into(), Arc::new(advance.clone())));
    let first = source(ask()).unwrap().unwrap();
    assert_eq!(first.runs.count, AHEAD_ROWS);
    assert_eq!(first.unread.behind, 0);
    assert_eq!(writer.head(id).unwrap().0, 5);
    let reads = || {
        server
            .db
            .lock()
            .unwrap()
            .queries
            .iter()
            .filter(|query| *query == stream)
            .count()
    };
    assert_eq!(reads(), AHEAD_ROWS);
    // The active run changes while the last two ids are still unread.
    advance();
    let next = source(ask()).unwrap().unwrap();
    assert_eq!(next.unread.behind, 0);
    assert_eq!(next.runs.runs[0].seq, Some(6));
    catch_up_runs(&*writer, &*writer, &|| false).unwrap();
    server.db.lock().unwrap().queries.clear();
    let kept = source(ask()).unwrap().unwrap();
    assert_eq!(kept.runs.count, AHEAD_ROWS);
    // A background pass keeps the completed count until it has a replacement.
    assert_eq!(
        next.unread,
        tui::Unread {
            older: 2,
            behind: 0
        }
    );
    assert_eq!(kept.unread, next.unread);
    assert_eq!(reads(), 0);
    let expand = server
        .db
        .lock()
        .unwrap()
        .queries
        .iter()
        .find(|query| query.starts_with("SELECT r.run_id, k.row_json"))
        .unwrap()
        .clone();
    server.db.lock().unwrap().on_query_unlocked = Some((expand, Arc::new(advance)));
    let moved = source(ask()).unwrap().unwrap();
    assert_eq!(moved.runs.count, AHEAD_ROWS);
    assert_eq!(writer.head(id).unwrap().0, 7);
    assert_eq!(moved.runs.runs[0].seq, Some(7));
    assert_eq!(reads(), 1);
    let db = server.db.lock().unwrap();
    assert!(db
        .queries
        .iter()
        .any(|q| q.contains("LIMIT $2::bigint") && q.contains("FROM brokkr_runs")));
    for q in &db.queries {
        assert!(!q.starts_with("SELECT run_id FROM brokkr_runs ORDER"));
        if q.starts_with("SELECT r.run_id, k.") {
            assert!(q.contains("WHERE r.run_id IN"), "{q}");
        }
    }
}

#[test]
fn shared_store_watch_refuses_wrapped_damage_immediately() {
    use crate::store_target::read::PortReadError;
    let damage = || brokkr_store::StoreError::Damaged {
        journal: "queue.db".into(),
        damage: brokkr_store::Damage::Malformed,
    };
    for refusal in [
        PortReadError::Store(damage()),
        PortReadError::PostgresStore {
            target: "pg".into(),
            source: damage(),
        },
    ] {
        assert!(crate::definitive_watch_error(&refusal.into()));
    }
}

#[test]
fn kept_idle_rejects_active_transcript_run_change_and_wal_wake() {
    use brokkr_store::ports::subscription::WalWake;
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("forge.db");
    running_store(&db, "selected");
    running_store(&db, "other");
    let mut writer = Store::open(&db).unwrap();
    writer
        .append_next(
            "other",
            EventType::PhaseEntered,
            json!({"phase": "w1"}),
            None,
            None,
        )
        .unwrap();
    let mut kept = Kept::default();
    framed(&db, &mut kept, "selected", true);
    let before = Journal::at(&db);
    assert!(kept.idle(&asked(""), false, before));

    // Active transcript overlay must not stay idle.
    assert!(!kept.idle(&asked(""), true, before));

    // Switching selected run must not stay idle.
    kept.wake = Some(WalWake::arm(&db));
    let other_ask = tui::Ask {
        run: Some("other"),
        ..asked("")
    };
    assert!(!kept.idle(&other_ask, false, before));

    // A WAL write wakes the armed watcher so idle returns false.
    kept.wake = Some(WalWake::arm(&db));
    writer
        .append_next(
            "other",
            EventType::PhaseEntered,
            json!({"phase": "w2"}),
            None,
            None,
        )
        .unwrap();
    let after = Journal::at(&db);
    assert!(!kept.fleet.replaced(after));
    assert!(!kept.idle(&asked(""), false, after));
}

#[test]
fn browse_refreshes_on_force_and_fleet_ticks() {
    let dir = tempfile::tempdir().unwrap();
    let mut source = browse(split_reader(dir.path()));
    let idle = || tui::Ask {
        run: None,
        ..asked("")
    };
    assert!(source(idle()).unwrap().is_some());
    assert!(source(idle()).unwrap().is_none());
    assert!(source(tui::Ask {
        force: true,
        ..idle()
    })
    .unwrap()
    .is_some());
    assert!(source(tui::Ask {
        fleet: true,
        ..idle()
    })
    .unwrap()
    .is_some());
}
