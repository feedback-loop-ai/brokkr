//! The ordinals a writer keeps (#994): a run's checkpoints carry 1..n per
//! stream in seq order, a member's result-only record carries none (H1),
//! two sequential effects on one attempt continue one stream but count
//! apart by their rows' bounds, an import and an older writer's append
//! keep them under the trigger, and a journal from before the column is
//! altered and walked once at a writer's open.

use brokkr_core::envelope::{EventEnvelope, EventType};
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value as Json};

use super::ordinal::{add_column, BACKFILLED, COLUMN};
use super::*;
use crate::test_support::{append, checkpoint_of, opened};
use crate::tests::envelope_builder::EnvelopeBuilder;
use crate::tests::store;

/// The `stream_ordinal` SQLite holds at `seq`, or none where the row is
/// not there.
fn ordinal(store: &Store, run_id: &str, seq: u64) -> Option<i64> {
    store
        .conn
        .query_row(
            &format!("SELECT {COLUMN} FROM event_index WHERE run_id = ?1 AND seq = ?2"),
            params![run_id, seq as i64],
            |row| row.get::<_, Option<i64>>(0),
        )
        .optional()
        .unwrap()
        .flatten()
}

/// `n` of `fx`'s own turns at attempt `a`, in order.
fn own_turns(n: u64) -> Vec<(EventType, Json)> {
    (1..=n)
        .map(|turn| {
            (
                EventType::EffectCheckpointed,
                checkpoint_of("fx", "a", None, turn),
            )
        })
        .collect()
}

/// A checkpointed event naming its member by its result alone, as a
/// member's result-only record does.
fn resulted(attempt: &str, member: &str) -> Json {
    json!({"effect_id": "fx", "attempt_id": attempt, "result": {"member": member}})
}

/// The next event of `run_id`, sealed onto its head, and planted as an
/// older writer or an import plants one: past the store's writer, so the
/// trigger alone indexes and numbers it.
fn planted(store: &Store, run_id: &str, kind: EventType, payload: Json) -> EventEnvelope {
    let (seq, previous) = store.head_hash(run_id).unwrap();
    let envelope = EnvelopeBuilder::new(kind, payload)
        .run(run_id)
        .seq(seq + 1)
        .event_id(format!("{run_id}-{}", seq + 1))
        .previous(previous)
        .sealed();
    crate::test_support::plant_envelope(&store.conn, &envelope).unwrap();
    envelope
}

/// A run `r` asked and started at attempt `a`, then `events`.
fn begun(store: &mut Store, events: Vec<(EventType, Json)>) -> Vec<EventEnvelope> {
    opened(store, "r", "implement", &[]);
    let mut made = vec![append(
        store,
        "r",
        EventType::EffectRequested,
        json!({"effect_id": "fx", "seat": "worker"}),
    )];
    made.push(append(
        store,
        "r",
        EventType::EffectStarted,
        json!({"effect_id": "fx", "attempt_id": "a"}),
    ));
    for (kind, payload) in events {
        made.push(append(store, "r", kind, payload));
    }
    made
}

/// `events` with one checkpoint of `fx`'s member `m` after them.
fn with_member(mut events: Vec<(EventType, Json)>, turn: u64) -> Vec<(EventType, Json)> {
    events.push((
        EventType::EffectCheckpointed,
        checkpoint_of("fx", "a", Some("m"), turn),
    ));
    events
}

/// The seqs of `events`.
fn seqs(events: &[EventEnvelope]) -> Vec<u64> {
    events.iter().map(|event| event.seq).collect()
}

#[test]
fn a_run_s_checkpoints_carry_their_stream_ordinals() {
    let (_dir, mut store) = store();
    let made = begun(&mut store, with_member(own_turns(2), 1));
    let seqs = seqs(&made);
    assert_eq!(
        [ordinal(&store, "r", seqs[2]), ordinal(&store, "r", seqs[3])],
        [Some(1), Some(2)],
        "the seat's own checkpoints are 1 and 2 in seq order"
    );
    assert_eq!(
        ordinal(&store, "r", seqs[4]),
        Some(1),
        "the member's own stream begins at 1"
    );
    // Every row that is not a checkpoint of a stream carries none.
    for seq in 1..=seqs[2] {
        if seqs.contains(&seq) {
            continue;
        }
        assert_eq!(ordinal(&store, "r", seq), None, "row {seq} carries none");
    }
}

/// H1: a member's result-only record is an `effect/checkpointed` row whose
/// `event_index.member` comes from its result, where its checkpoint names
/// none. The ordinal never counts it: it carries 0, never NULL, so NULL
/// means only "still to number".
#[test]
fn a_member_s_result_only_record_carries_zero() {
    let (_dir, mut store) = store();
    let made = begun(
        &mut store,
        vec![
            (
                EventType::EffectCheckpointed,
                checkpoint_of("fx", "a", Some("m"), 1),
            ),
            (EventType::EffectCheckpointed, resulted("a", "m")),
            (
                EventType::EffectCheckpointed,
                checkpoint_of("fx", "a", Some("m"), 2),
            ),
        ],
    );
    let seqs = seqs(&made);
    let (first, result, second) = (seqs[2], seqs[3], seqs[4]);
    assert_eq!(
        ordinal(&store, "r", result),
        Some(0),
        "the result-only record carries the not-counted value"
    );
    assert_eq!(
        [ordinal(&store, "r", first), ordinal(&store, "r", second)],
        [Some(1), Some(2)],
        "the checkpoints either side are 1 and 2"
    );
}

/// `fx`'s two own turns at attempt `a`, then a second effect `gx`'s two
/// on the same attempt: their seqs, in order.
fn two_effects(store: &mut Store) -> (u64, u64, u64, u64) {
    let made = begun(store, own_turns(2));
    let (first, second) = (made[2].seq, made[3].seq);
    append(
        store,
        "r",
        EventType::EffectRequested,
        json!({"effect_id": "gx", "seat": "worker"}),
    );
    append(
        store,
        "r",
        EventType::EffectStarted,
        json!({"effect_id": "gx", "attempt_id": "a"}),
    );
    let third = append(
        store,
        "r",
        EventType::EffectCheckpointed,
        checkpoint_of("gx", "a", None, 1),
    )
    .seq;
    let fourth = append(
        store,
        "r",
        EventType::EffectCheckpointed,
        checkpoint_of("gx", "a", None, 2),
    )
    .seq;
    (first, second, third, fourth)
}

/// The two effects' four ordinals restart at each effect's first row.
fn assert_two_effects(store: &Store, (first, second, third, fourth): (u64, u64, u64, u64)) {
    assert_eq!(
        [
            ordinal(store, "r", first),
            ordinal(store, "r", second),
            ordinal(store, "r", third),
            ordinal(store, "r", fourth),
        ],
        [Some(1), Some(2), Some(1), Some(2)],
        "each effect's first row restarts at 1"
    );
}

/// Import `ndjson` into a fresh journal, keeping its tempdir alive.
fn imported(ndjson: &str) -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let mut dest = Store::open(&dir.path().join("dest.db")).unwrap();
    dest.import_run(
        ndjson,
        &Default::default(),
        std::path::Path::new("/exports/r.ndjson"),
    )
    .unwrap();
    (dir, dest)
}

/// M1/H2: sequential effects reusing one attempt keep apart: each effect's
/// first counted row restarts at 1, so each row's bounds count its own
/// checkpoints by difference.
#[test]
fn sequential_effects_on_one_attempt_restart_their_ordinals() {
    let (_dir, mut store) = store();
    let seqs = two_effects(&mut store);
    assert_two_effects(&store, seqs);
}

/// An older writer's append, which inserts the event past the store's
/// writer, and an import, which adopts a verified chain, both keep the
/// ordinals: the trigger lives in the journal, not in either writer.
#[test]
fn an_older_writer_and_an_import_keep_the_ordinals() {
    let (_dir, mut source) = store();
    let made = begun(&mut source, own_turns(2));
    let older = planted(
        &source,
        "r",
        EventType::EffectCheckpointed,
        checkpoint_of("fx", "a", None, 3),
    );
    assert_eq!(
        ordinal(&source, "r", older.seq),
        Some(3),
        "an older writer's append is numbered"
    );
    assert_eq!(
        [
            ordinal(&source, "r", made[2].seq),
            ordinal(&source, "r", made[3].seq)
        ],
        [Some(1), Some(2)]
    );
    // The planted append leaves the summary behind, as an older writer's
    // does; the test's store drop is told not to hold the run to it.
    crate::test_support::lags(&mut source, &["r"]);
    // The import: a verified chain adopted into a fresh journal keeps the
    // same row ordinals, inserted by the trigger alone.
    let ndjson = source.export_ndjson("r").unwrap();
    let (_dir, dest) = imported(&ndjson);
    assert_eq!(
        [
            ordinal(&dest, "r", made[2].seq),
            ordinal(&dest, "r", made[3].seq),
            ordinal(&dest, "r", older.seq),
        ],
        [Some(1), Some(2), Some(3)]
    );
}

/// A fresh store's `sqlite_master` holds one projection of the ordinal:
/// the event trigger inserts the row as an older engine's does, without
/// the column, and `event_index_ordinal` alone numbers it.
#[test]
fn the_ordinal_is_projected_by_one_trigger() {
    let (_dir, store) = store();
    let sql = |name: &str| -> String {
        store
            .conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = ?1",
                [name],
                |row| row.get(0),
            )
            .unwrap()
    };
    let inserting = sql("event_index_of_an_event");
    assert!(
        !inserting.contains(COLUMN),
        "the event trigger embeds no ordinal projection: {inserting}"
    );
    let numbering = sql("event_index_ordinal");
    assert!(
        numbering.contains("UPDATE event_index") && numbering.contains(COLUMN),
        "the index trigger writes the ordinal: {numbering}"
    );
    let projected: i64 = store
        .conn
        .query_row(
            "SELECT count(*) FROM sqlite_master
             WHERE type = 'trigger' AND sql LIKE ?1",
            [format!("%{COLUMN}%")],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(projected, 1, "one trigger projects the ordinal");
}

/// An older engine's append is numbered by the trigger it finds in the
/// journal: its event trigger inserts main's seven columns, no ordinal,
/// and `event_index_ordinal` numbers the row the insert left NULL.
#[test]
fn an_older_engine_s_insert_is_numbered_by_the_index_trigger() {
    let (_dir, mut store) = store();
    let made = begun(&mut store, own_turns(2));
    store
        .conn
        .execute_batch(&format!(
            "DROP TRIGGER event_index_of_an_event;
             CREATE TRIGGER event_index_of_an_event AFTER INSERT ON events BEGIN
                 INSERT OR IGNORE INTO event_index ({}) SELECT {};
             END;",
            super::COLUMNS,
            super::projected("NEW"),
        ))
        .unwrap();
    let older = planted(
        &store,
        "r",
        EventType::EffectCheckpointed,
        checkpoint_of("fx", "a", None, 3),
    );
    assert_eq!(
        [
            ordinal(&store, "r", made[2].seq),
            ordinal(&store, "r", made[3].seq),
            ordinal(&store, "r", older.seq),
        ],
        [Some(1), Some(2), Some(3)],
        "the older engine's insert is numbered by the journal's index trigger"
    );
    crate::test_support::lags(&mut store, &["r"]);
}

/// Drop the ordinals' objects and column, as a journal from before them
/// carries none, one statement at a time: the shape a writable open must
/// alter in place rather than drop.
fn unordinal(conn: &rusqlite::Connection) {
    for sql in [
        "DROP TRIGGER event_index_ordinal",
        "DROP TRIGGER event_index_of_an_event",
        "DROP INDEX event_index_ordinal_stale",
        "DROP INDEX event_index_ordinal_written",
        "ALTER TABLE event_index DROP COLUMN stream_ordinal",
        "DELETE FROM meta WHERE key = 'event_index_ordinal_backfill'",
    ] {
        conn.execute(sql, []).unwrap();
    }
}

/// A writer's journal of `events` with the ordinals' objects and column
/// dropped, as a journal from before them carries none, reopened
/// read-only: the shape a writable open must alter in place rather than
/// drop, and a reader that cannot.
fn before_column(events: Vec<(EventType, Json)>) -> (tempfile::TempDir, Vec<EventEnvelope>, Store) {
    let (dir, mut store) = store();
    let made = begun(&mut store, events);
    let path = store.path().to_path_buf();
    drop(store);
    let conn = rusqlite::Connection::open(&path).unwrap();
    unordinal(&conn);
    drop(conn);
    let reader = Store::open_read_only(&path).unwrap();
    (dir, made, reader)
}

/// The rows a journal from before the column keeps, numbered at a
/// writer's open: the column is added in place, and the walk fills 1..n
/// per stream without dropping a row. A read-only reader before it takes
/// the kept way rather than read a NULL as zero.
#[test]
fn a_journal_from_before_the_column_is_altered_and_numbered() {
    let (_dir, made, reader) = before_column(with_member(own_turns(2), 1));
    let rows: i64 = reader
        .conn
        .query_row("SELECT count(*) FROM event_index", [], |row| row.get(0))
        .unwrap();
    assert!(!index_intact(&reader.conn).unwrap(), "the column is gone");
    assert!(!reader.reads_index().unwrap(), "a reader cannot number it");
    assert_eq!(
        reader
            .seat_count("r", &reader.open_run("r").unwrap(), ("fx", None))
            .unwrap(),
        None,
        "a reader without the column takes the kept way"
    );
    let path = reader.path().to_path_buf();
    drop(reader);
    let store = Store::open(&path).unwrap();
    assert!(index_intact(&store.conn).unwrap());
    assert!(finished(&store.conn, BACKFILLED).unwrap());
    let after: i64 = store
        .conn
        .query_row("SELECT count(*) FROM event_index", [], |row| row.get(0))
        .unwrap();
    assert_eq!(after, rows, "the altered table keeps its rows");
    let seqs = seqs(&made);
    assert_eq!(
        [
            ordinal(&store, "r", seqs[2]),
            ordinal(&store, "r", seqs[3]),
            ordinal(&store, "r", seqs[4]),
        ],
        [Some(1), Some(2), Some(1)],
        "the backfill numbers each stream in seq order"
    );
}

/// A NULL an older writer or a lost trigger left inside a stream is
/// repaired by the next writable open, under the column's own meta key.
#[test]
fn a_null_ordinal_is_repaired_at_the_next_writable_open() {
    let (_dir, mut store) = store();
    let made = begun(&mut store, own_turns(2));
    let path = store.path().to_path_buf();
    let seq = made[2].seq;
    drop(store);
    let conn = rusqlite::Connection::open(&path).unwrap();
    // The trigger is gone and the first row is unnumbered: the shape a
    // writer from before the column leaves, with the column already here.
    conn.execute_batch(&format!(
        "DROP TRIGGER event_index_ordinal;
         UPDATE event_index SET stream_ordinal = NULL WHERE run_id = 'r' AND seq = {seq};"
    ))
    .unwrap();
    drop(conn);
    let reader = Store::open_read_only(&path).unwrap();
    assert!(!index_intact(&reader.conn).unwrap());
    assert_eq!(
        reader
            .seat_count("r", &reader.open_run("r").unwrap(), ("fx", None))
            .unwrap(),
        None
    );
    drop(reader);
    let store = Store::open(&path).unwrap();
    assert!(index_intact(&store.conn).unwrap());
    assert_eq!(ordinal(&store, "r", seq), Some(1), "the walk repairs it");
}

/// `add_column` is the one statement an altered table takes, and a table
/// that already holds the column asks and writes nothing.
#[test]
fn the_column_is_added_once() {
    let (_dir, store) = store();
    add_column(&store.conn).unwrap();
    assert!(crate::schema::holds(&store.conn, "event_index", [COLUMN]).unwrap());
    add_column(&store.conn).unwrap();
}

/// A read-only connection cannot alter a journal from before the column:
/// the `ALTER`'s refusal is the store's error, never a table reported
/// whole. The fault is the read-only open's own, as the checkpoint
/// column's refusal test plants it.
#[test]
fn a_column_the_read_only_journal_cannot_add_is_refused() {
    let (_dir, _made, reader) = before_column(own_turns(1));
    let refused = add_column(&reader.conn).unwrap_err();
    assert!(matches!(refused, StoreError::Sqlite(_)), "{refused:?}");
    assert_eq!(
        refused.to_string(),
        "sqlite: attempt to write a readonly database"
    );
}

/// The `stream_ordinal` every row of `run_id` holds, by its seq: what a
/// live writer, an import and a backfill must agree on.
fn ordinals(store: &Store, run_id: &str) -> Vec<(u64, Option<i64>)> {
    let mut statement = store
        .conn
        .prepare(&format!(
            "SELECT seq, {COLUMN} FROM event_index WHERE run_id = ?1 ORDER BY seq"
        ))
        .unwrap();
    statement
        .query_map([run_id], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

/// A fold-valid journal with the ordinals' not-counted shapes: the seat's
/// own checkpoints, a member's checkpoint and its result-only record, and
/// an attemptless checkpoint.
fn ordinal_shapes(store: &mut Store) -> Vec<EventEnvelope> {
    let mut made = begun(store, with_member(own_turns(2), 1));
    made.push(append(
        store,
        "r",
        EventType::EffectCheckpointed,
        resulted("a", "m"),
    ));
    made.push(append(
        store,
        "r",
        EventType::EffectCheckpointed,
        json!({"effect_id": "fx", "checkpoint": {"step": "seat-turn", "turn": 9}}),
    ));
    made
}

/// The backfill numbers a "not counted" row 0 exactly as the trigger does:
/// an import and a journal from before the column give the live append's
/// column row for row.
#[test]
fn an_import_and_a_backfill_number_like_a_live_append() {
    let (_dir, mut source) = store();
    let made = ordinal_shapes(&mut source);
    let live = ordinals(&source, "r");
    let result = made
        .iter()
        .find(|event| event.payload.get("result").is_some())
        .unwrap()
        .seq;
    let attemptless = made.last().unwrap().seq;
    assert_eq!(
        [
            ordinal(&source, "r", result),
            ordinal(&source, "r", attemptless),
        ],
        [Some(0), Some(0)],
        "a result-only record and an attemptless checkpoint carry 0"
    );
    let ndjson = source.export_ndjson("r").unwrap();
    let path = source.path().to_path_buf();
    drop(source);

    let (_dir, dest) = imported(&ndjson);
    assert_eq!(ordinals(&dest, "r"), live, "the import's column");
    drop(dest);

    let conn = rusqlite::Connection::open(&path).unwrap();
    unordinal(&conn);
    drop(conn);
    let store = Store::open(&path).unwrap();
    assert_eq!(ordinals(&store, "r"), live, "the backfill's column");
}

/// The backfill restarts at each effect boundary exactly as the trigger
/// does. Two effects sharing one attempt are out of place to the fold, so
/// this journal cannot be imported or reopened whole; the backfill's own
/// statement is run on it instead, which is the column the next writable
/// open would write.
#[test]
fn the_backfill_restarts_at_an_effect_boundary_like_the_trigger() {
    let (_dir, mut store) = store();
    let seqs = two_effects(&mut store);
    let live = ordinals(&store, "r");
    store
        .conn
        .execute(
            &format!("UPDATE event_index SET {COLUMN} = NULL WHERE run_id = 'r'"),
            [],
        )
        .unwrap();
    store.conn.execute(&super::ordinal::NUMBER, ["r"]).unwrap();
    assert_eq!(ordinals(&store, "r"), live, "the backfill's column");
    assert_two_effects(&store, seqs);
}

/// M2: a finished marker does not skip a NULL. All schema objects are
/// intact, so the repair's presence check runs nothing; the stale index
/// still names the row, so the next writable open numbers it.
#[test]
fn a_finished_marker_does_not_skip_a_null_ordinal() {
    let (_dir, mut store) = store();
    let made = begun(&mut store, own_turns(3));
    let path = store.path().to_path_buf();
    let second = made[3].seq;
    assert!(finished(&store.conn, BACKFILLED).unwrap(), "the walk ran");
    drop(store);
    let conn = rusqlite::Connection::open(&path).unwrap();
    conn.execute(
        &format!("UPDATE event_index SET {COLUMN} = NULL WHERE run_id = 'r' AND seq = ?1"),
        [second as i64],
    )
    .unwrap();
    drop(conn);
    let reader = Store::open_read_only(&path).unwrap();
    assert!(index_intact(&reader.conn).unwrap(), "the schema is intact");
    assert_eq!(
        reader
            .seat_count("r", &reader.open_run("r").unwrap(), ("fx", None))
            .unwrap(),
        None,
        "the read refuses the NULL as it must"
    );
    drop(reader);
    let store = Store::open(&path).unwrap();
    assert_eq!(
        ordinal(&store, "r", second),
        Some(2),
        "the writable open repairs the NULL despite the marker"
    );
    assert_eq!(
        store
            .seat_count("r", &store.open_run("r").unwrap(), ("fx", None))
            .unwrap(),
        Some(3),
        "the repaired count stands"
    );
}

/// A stale index from before the stream's key is made anew: the presence
/// question alone would leave the old shape, and a participant's read
/// would scan another's rows. The key's own check asks the index's SQL,
/// and a missing index is not the new one either.
#[test]
fn an_old_stale_index_key_is_repaired_at_the_next_writable_open() {
    let (_dir, store) = store();
    let path = store.path().to_path_buf();
    store
        .conn
        .execute_batch("DROP INDEX event_index_ordinal_stale")
        .unwrap();
    assert!(
        !super::ordinal::intact(&store.conn).unwrap(),
        "a missing stale index is not the new one"
    );
    store
        .conn
        .execute_batch(&format!(
            "CREATE INDEX event_index_ordinal_stale ON event_index (run_id)
             WHERE type = '{CHECKPOINTED}' AND {COLUMN} IS NULL"
        ))
        .unwrap();
    assert!(
        !super::ordinal::intact(&store.conn).unwrap(),
        "the streamless key is not the new one"
    );
    assert!(!index_intact(&store.conn).unwrap());
    drop(store);
    let store = Store::open(&path).unwrap();
    assert!(index_intact(&store.conn).unwrap(), "the open re-keyed it");
    let sql: String = store
        .conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'index'
             AND name = 'event_index_ordinal_stale'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert!(
        sql.contains("attempt_id") && sql.contains("member") && sql.contains("seq"),
        "the re-keyed index names the stream: {sql}"
    );
}

/// `ordinal::check` agrees on result-only, attemptless, and effect-restarting
/// streams, reports `Behind` on a NULL checkpoint ordinal, and reports
/// `Corrupt` on a wrong non-NULL ordinal.
#[test]
fn ordinal_check_handles_all_shapes_lag_and_corruption() {
    let (_dir, mut s1) = store();
    let made = ordinal_shapes(&mut s1);
    let events = s1.load("r").unwrap();
    assert_eq!(
        super::ordinal::check(&s1.conn, "r", &events).unwrap(),
        super::ordinal::OrdinalState::Agrees
    );
    let cp_seq = made[2].seq;
    for (seq, value, state, reset) in [
        (cp_seq, "NULL", super::ordinal::OrdinalState::Behind, None),
        (cp_seq, "77", super::ordinal::OrdinalState::Corrupt, None),
        (1, "1", super::ordinal::OrdinalState::Corrupt, Some("NULL")),
    ] {
        s1.conn
            .execute(
                &format!(
                    "UPDATE event_index SET {COLUMN} = {value} WHERE run_id = 'r' AND seq = ?1"
                ),
                [seq as i64],
            )
            .unwrap();
        assert_eq!(
            super::ordinal::check(&s1.conn, "r", &events).unwrap(),
            state
        );
        if let Some(restore) = reset {
            s1.conn
                .execute(
                    &format!(
                        "UPDATE event_index SET {COLUMN} = {restore} WHERE run_id = 'r' AND seq = ?1"
                    ),
                    [seq as i64],
                )
                .unwrap();
        } else {
            super::ordinal::renumber(&s1.conn, "r").unwrap();
        }
        assert_eq!(
            super::ordinal::check(&s1.conn, "r", &events).unwrap(),
            super::ordinal::OrdinalState::Agrees
        );
    }

    // Sequential effects on one attempt also match expected restart ordinals.
    let (_dir2, mut s2) = store();
    let _ = two_effects(&mut s2);
    let events2 = s2.load("r").unwrap();
    assert_eq!(
        super::ordinal::check(&s2.conn, "r", &events2).unwrap(),
        super::ordinal::OrdinalState::Agrees
    );
}
