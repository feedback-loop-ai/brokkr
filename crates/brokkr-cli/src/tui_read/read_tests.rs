//! The console's production read pays for what changed (#744): the
//! fleet's cadence over a journal that has not moved reads nothing, the
//! selected run included.

use brokkr_core::EventType;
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
