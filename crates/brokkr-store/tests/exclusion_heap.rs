//! The exclusion's SQLite heap at volume (decision 0089 ruling 9's
//! aggregate exception, as amended on 2026-11-13 for SQLite without
//! lookaside): every window statement probes the whole read's keys, so
//! 5,000 stale runs add no more heap than 10. A materialized set would
//! hold every stale row in a temporary B-tree and grow past 64 KiB here
//! (the review measured 1.4 MB at the real store's row width).
//!
//! This is an integration test because `brokkr-store` forbids unsafe code
//! and SQLite exposes its memory high-water only through the C API; the
//! library's own tests cannot call it.

use std::path::Path;
use std::process::Command;

use brokkr_core::canonical::ZERO_HASH;
use brokkr_store::aggregate::RunOrder;
use brokkr_store::metered::SiteOrder;
use brokkr_store::Store;
use rusqlite::{params, Connection};

/// The fixed window and a day.
const FROM: i64 = 1_700_000_000_000;
const TO: i64 = FROM + 60_000;

/// The operator's SQLite cap, 1,000 KiB (2026-11-13).
pub(crate) const CAP: i64 = 1_024_000;

/// The parks statement's measured 152,024 B plus a tenth, the tighter
/// bound the operator's ruling asks for while that is under [`CAP`]. The
/// classes' table costs one preparation whatever the journal holds; the
/// figure is not a materialized set and does not follow the arm count.
const PARKS_BOUND: i64 = 167_227;

/// How much a volume measurement may exceed the ten-stale measurement:
/// above the probes' per-row share and below the materialized set's growth
/// at this size (about 1.4 MB).
const SLACK: i64 = 64 * 1_024;

/// How many times each statement is measured at a size; the least is the
/// statement's own share, so a one-time allocation of the first read is
/// left out.
const TAKES: usize = 5;

/// The parent test re-executes this binary with this variable set to `1`
/// and only this test selected. SQLite's memory counters are the process's,
/// and the other tests this binary carries open journals beside a
/// measurement; a process of its own is the only way to read the counters
/// with no other connection allocating in it.
pub(crate) const OWN_PROCESS: &str = "BROKKR_STORE_EXCLUSION_HEAP_OWN_PROCESS";

/// SQLite's memory counters: what it holds now and its high-water.
#[derive(Clone, Copy)]
struct Memory {
    now: i64,
    high: i64,
}

/// SQLite's counters, with `reset` starting the high-water again from now.
fn memory(reset: bool) -> Memory {
    let (mut now, mut high) = (0i64, 0i64);
    // SAFETY: `sqlite3_status64` writes the two counters through the two
    // pointers it is handed, each a live i64 on this stack, and reads
    // nothing else.
    let status = unsafe {
        rusqlite::ffi::sqlite3_status64(
            rusqlite::ffi::SQLITE_STATUS_MEMORY_USED,
            &mut now,
            &mut high,
            i32::from(reset),
        )
    };
    assert_eq!(status, 0, "SQLite reads its own memory status");
    Memory { now, high }
}

/// SQLite's high-water above where it stood before `read`, in bytes.
pub(crate) fn high_water(read: impl FnOnce()) -> i64 {
    let base = memory(true).now;
    read();
    memory(false).high - base
}

/// Each statement's least high-water over [`TAKES`] reads.
fn costs(store: &Store) -> [i64; 6] {
    let mut least = [i64::MAX; 6];
    for _ in 0..TAKES {
        let read = [
            high_water(|| {
                store
                    .window_runs(FROM, TO, RunOrder::Unordered, None, |_| {})
                    .unwrap()
            }),
            high_water(|| store.window_parks(FROM, TO, TO, None, |_| {}).unwrap()),
            high_water(|| store.window_spends(FROM, TO, None, |_| {}).unwrap()),
            high_water(|| {
                store
                    .window_sites(FROM, TO, None, SiteOrder::Model, |_| {})
                    .unwrap()
            }),
            high_water(|| store.durations(FROM, TO, |_, _| {}).unwrap()),
            high_water(|| store.finished_between(FROM, TO, |_, _| {}).unwrap()),
        ];
        for (least, read) in least.iter_mut().zip(read) {
            *least = (*least).min(read);
        }
    }
    least
}

/// Every stamp column `run_summary` carries (`aggregated_seq` and every
/// `*_folded_seq`), read from the table itself so adding a new stamped part
/// cannot leave this fixture stale-by-omission (decision 0071 ruling 5).
fn stamp_columns(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare(
            "SELECT name FROM pragma_table_info('run_summary')
             WHERE name = 'aggregated_seq' OR name LIKE '%_folded_seq'",
        )
        .unwrap();
    let cols: Vec<String> = stmt
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(!cols.is_empty(), "run_summary carries its stamp columns");
    cols
}

/// One stale run's row (no seat head) and its summary stamps.
fn run(conn: &Connection, update: &str, run_id: &str) {
    conn.execute(
        "INSERT INTO runs (run_id, feature, bundle_name, manifest, created_at)
         VALUES (?1, 'feat', 'self', '{}', '2026-01-01T00:00:00Z')",
        [run_id],
    )
    .unwrap();
    conn.execute(
        update,
        params![run_id, "completed", FROM + 30_000, "shipped", ZERO_HASH],
    )
    .unwrap();
}

/// The journal with `stale` stale runs in the window, opened for reading.
fn journal(path: &Path, stale: usize) -> Store {
    drop(Store::open(path).unwrap());
    let conn = Connection::open(path).unwrap();
    let stamps = stamp_columns(&conn)
        .into_iter()
        .map(|col| format!("{col} = 0"))
        .collect::<Vec<_>>()
        .join(", ");
    let update = format!(
        "UPDATE run_summary SET realm = 'alpha', status = ?2, started_ms = ?3,
            finished_ms = ?3, ending = ?4, folded_seq = 0, folded_hash = ?5,
            {stamps}, implement_visits = 0, review_first = 0,
            review_second = 0, review_back = 0
          WHERE run_id = ?1"
    );
    for index in 0..stale {
        let run_id = format!("stale-{index}");
        run(&conn, &update, &run_id);
    }
    drop(conn);
    let store = Store::open_read_only(path).unwrap();
    // Prove the fixture populated the stale set being measured (not the behind
    // lane), so a future stamp column cannot make this gate vacuous
    // (decision 0071 ruling 9).
    let mut behind = 0usize;
    store.behind_runs(|_, _| behind += 1).unwrap();
    assert_eq!(
        behind, 0,
        "stale fixture rows must not read behind their summary"
    );
    let mut fallbacks = 0usize;
    store
        .window_fallbacks(FROM, TO, None, |_| fallbacks += 1)
        .unwrap();
    assert_eq!(
        fallbacks, stale,
        "stale fixture must populate all {stale} fallback rows"
    );
    store
}

/// The test the child process runs, by the name the test binary lists it.
const CHILD: &str = "exclusion_heap::the_exclusion_holds_no_stale_set_in_sqlite";

/// The figures the child prints after `label`, or none where it printed no
/// such line.
fn printed(stderr: &str, label: &str) -> Option<Vec<i64>> {
    let line = stderr.lines().find_map(|line| line.strip_prefix(label))?;
    let list = line.trim().strip_prefix('[')?.strip_suffix(']')?;
    list.split(", ").map(|figure| figure.parse().ok()).collect()
}

/// Run the measurement `child` in a process of its own and prove it
/// measured: the child passed, ran exactly one test, and printed `count`
/// figures after each of `labels`. A filter that matches no test exits 0
/// having run nothing, so a renamed child would leave the cap unbound if
/// exit status were enough.
pub(crate) fn measured_in_its_own_process(name: &str, labels: &[&str], count: usize) {
    let child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env(OWN_PROCESS, "1")
        .output()
        .expect("the test binary re-executes");
    let stdout = String::from_utf8_lossy(&child.stdout);
    let stderr = String::from_utf8_lossy(&child.stderr);
    assert!(
        child.status.success(),
        "the heap measurement failed in the process of its own:\n{stdout}\n{stderr}"
    );
    assert!(
        stdout.contains("test result: ok. 1 passed; 0 failed"),
        "the child {name} ran no test, so it measured nothing:\n{stdout}"
    );
    eprint!("{stderr}");
    for label in labels {
        let figures = printed(&stderr, label).unwrap_or_default();
        assert_eq!(
            figures.len(),
            count,
            "the child printed its figures after {label:?}:\n{stderr}"
        );
    }
}

/// The window statements' SQLite heap does not grow with the stale set:
/// 5,000 stale runs add no more than ten. All six statements stay under the
/// operator's 1,024,000-byte cap, and the parks statement, whose classes'
/// table replaced sixty-four prepared arms in this unit, is held to its
/// measured figure plus a tenth. The measurement runs in a process of its
/// own, so no other test's connection moves the process-wide counters.
#[test]
fn the_exclusion_holds_no_stale_set_in_sqlite() {
    if std::env::var_os(OWN_PROCESS).is_none() {
        measured_in_its_own_process(
            CHILD,
            &[
                "SQLite high-water, 10 stale: ",
                "SQLite high-water, 5,000 stale: ",
            ],
            6,
        );
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("forge.db");
    let ten = costs(&journal(&path, 10));
    eprintln!("SQLite high-water, 10 stale: {ten:?}");
    drop(std::fs::remove_file(&path));

    let many = costs(&journal(&path, 5_000));
    eprintln!("SQLite high-water, 5,000 stale: {many:?}");

    // The exclusion's share is the growth over ten stale runs, not the
    // statement's constant preparation.
    for (at, (few, lots)) in ten.iter().zip(&many).enumerate() {
        assert!(
            *lots - *few <= SLACK,
            "statement {at}: SQLite grew from {few} to {lots} bytes with the stale set"
        );
    }
    for (at, figure) in many.iter().enumerate() {
        assert!(
            *figure < CAP,
            "statement {at}: SQLite held {figure} bytes at 5,000 stale, past the {CAP} cap"
        );
    }
    assert_eq!(
        many[1], ten[1],
        "the parks statement's preparation is the same at both sizes"
    );
    assert!(
        many[1] < PARKS_BOUND,
        "the parks statement: SQLite held {} bytes, past its measured figure's tenth ({PARKS_BOUND})",
        many[1]
    );
}
