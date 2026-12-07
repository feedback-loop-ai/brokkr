//! The seat summary (decision 0089, slice 2): one row per participant of
//! an attempt, a seat, a panel member or a sequence step (ruling 1), the
//! rows brokkr-core's projection carries in the writer's [`Account`],
//! each field in a typed column of its own ([`SeatRow::COLUMNS`]).
//!
//! What the fold states, the writer keeps (ruling 3): an append that
//! writes the run's summary row writes its seat rows from the same
//! carried account in the same transaction, only the rows the append
//! moved where the table stands at the head the account was carried
//! from, and every row where it does not. A row is keyed by the run and
//! its place among the run's rows in the order the projection opened
//! them, `opened`: the projection's own key, its request, attempt, member
//! and the site its start opened, held in the row beside it, opens one
//! place and never moves it, so the place is that key's one image and the
//! order the rows are grouped in. A re-opened attempt's second site is a
//! second row, and the key's site column keeps the two apart. No text
//! stands in for an absent attempt, member or site, as a sentinel would
//! collide with an attempt, a member or a site a journal names by that
//! text.
//!
//! The rows carry their own head (#753 ruling 2a), `seat_head`'s
//! `(folded_seq, folded_hash)`, the last event they were folded through:
//! a binary from before this table moves a run's head and its summary
//! row and leaves its seat rows behind, so they are read only while their
//! head is the run's, and every writable open refolds a run whose seat
//! head lags, one run per transaction, with a backfill key of its own
//! (ruling 8), so no run's summary falls behind for it.
//!
//! A run whose rows do not keep all the run view reads of them keeps no
//! seat head ([`Account::seats_kept`], the rule's one home): its rows read
//! stale, so a reader reads it whole, and every writable open refolds it,
//! as it refolds a lagging run. While its last start names no effect or
//! one not yet asked, that lasts until an event ends that start or asks
//! its effect. Once a participant record has landed before the first
//! request that asked its effect, an order no kept row represents
//! exactly, it lasts for good: no later event brings the head back. No
//! engine writes either order.
//!
//! A seat head also names the shape of the rows it vouches for, `shape`,
//! a digest of [`SeatRow::COLUMNS`] and [`PROJECTION`] (#753): an older
//! build writing the same journal writes its head without it, or of
//! another projection, its rows without the columns it does not know or
//! to facts it did not keep, so a run it wrote lags for this build as a
//! run whose head moved does, and is refolded whole by the next writer.
//!
//! Each row keeps a digest of itself as its writer wrote it (#753, the
//! operator's 2026-10-24 ruling), in one private column, `digest`: a read
//! that finds a row its digest is not of reads the run stale, whatever
//! column was edited and however, and the doctor names it. The aggregate
//! readouts find a window's seats through the `(started_ms)` index
//! (decision 0089 ruling 7).
//!
//! The rows are derived, never exported and never chained: the journal's
//! events stay the record (decisions 0001 and 0003), and no
//! `brokkr-runtime` decision reads a row (ruling 1).

use std::collections::BTreeSet;
use std::sync::LazyLock;

use brokkr_core::canonical::sha256_bytes;
use brokkr_core::seat::row::{Datum, SeatRow};
use brokkr_core::summary::Account;
use rusqlite::types::{Value, ValueRef};
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row};

use crate::event_index::{finished, first_parted, mark_finished, place, IndexFault};
use crate::schema::{all_present, holds_keyed};
use crate::summary::{refold_once, Compared};
use crate::{head_of, patiently, Disagreement, Store, StoreError};

mod seal;
mod stale;

use seal::{digest, value, Cell, Seal};
#[cfg(test)]
pub(crate) use stale::SHAPE_INDEX;
pub(crate) use stale::{forget_summary_triggers, migrate_stale, stale_intact};

/// The meta key that records the backfill finished (ruling 8): its own,
/// so keeping seat rows sends no run's summary behind (#753 ruling 4a).
const BACKFILLED: &str = "seat_summary_backfill";

const TABLES: [&str; 2] = ["seat_summary", "seat_head"];

/// The indexes the aggregates read through (decision 0089 ruling 7): a
/// window's seats by `(started_ms)`, and a checkpoint's site row by the
/// site's own key.
const INDEXES: [&str; 2] = ["seat_summary_started", "seat_summary_site"];

/// A row's columns after its key as the table declares them, each its
/// name and its type, comma-joined.
fn declared() -> String {
    let columns: Vec<String> = SeatRow::COLUMNS
        .iter()
        .map(|(name, kind)| format!("{name} {kind}"))
        .collect();
    columns.join(", ")
}

/// The projection whose facts the rows keep: bumped when what a row means
/// changes without a column's name or type moving, so every earlier head
/// is another build's and its run lags until this build refolds it. 1 was
/// the columns alone; 2 is a participant record before its effect's
/// request keeping no seat head (#753, decision 0089 ruling 8); 3 keys
/// reopened unsited attempt openings via the `opening` column (#1557).
const PROJECTION: u32 = 3;

/// The shape of the rows this build writes, a digest of their declared
/// columns and the [`PROJECTION`] that derived them, which every seat head
/// it writes names: a head that names another, or none, is another
/// build's, and its rows lag for this one.
pub(crate) static SHAPE: LazyLock<String> =
    LazyLock::new(|| sha256_bytes(format!("{PROJECTION}\n{}", declared()).as_bytes()));

/// The two tables, made anew: a journal that lost one loses the other
/// with it, so no seat head outlives the rows it vouches for and every
/// run is walked again; and the backfill marked unfinished. A head's
/// `shape` takes no `NOT NULL`, so an older build's writer, which names
/// three columns of it, still appends, and leaves its head shapeless.
fn migration() -> String {
    format!(
        "DROP TABLE IF EXISTS seat_summary;
        DROP TABLE IF EXISTS seat_head;
        CREATE TABLE seat_summary (
            run_id TEXT NOT NULL, opened INTEGER NOT NULL, {}, digest TEXT NOT NULL,
            PRIMARY KEY (run_id, opened)
        ) WITHOUT ROWID;
        CREATE TABLE seat_head (
            run_id TEXT PRIMARY KEY, folded_seq INTEGER NOT NULL, folded_hash TEXT NOT NULL,
            shape TEXT
        ) WITHOUT ROWID;
        CREATE INDEX seat_summary_started ON seat_summary (started_ms)
            WHERE site IS NOT NULL;
        CREATE INDEX seat_summary_site
            ON seat_summary (run_id, attempt_id, member, started_seq)
            WHERE site IS NOT NULL;
        DELETE FROM meta WHERE key = '{BACKFILLED}';",
        declared()
    )
}

/// Does this journal carry both tables, the rows' with every column a
/// row is kept in and its digest, keyed by `(run_id, opened)`, and the
/// heads' with every column the set's bodies read and the shape they name,
/// keyed by `run_id`? Pure reads. A table without one is a shape an
/// unreleased build of this slice made, a row without its digest or
/// without the facts slice 2b keeps, a keyless remake, or a head that
/// names no shape or cannot satisfy the set's bodies, which
/// [`migrate_seats`] makes anew. The head's question is
/// [`stale::shaped_head`]'s, the same one the summary repair's drop asks,
/// so a remade head has one home; the rows' key is asked in the same one
/// read, so a keyless `seat_summary` is no more trusted than a keyless
/// head.
pub(crate) fn seats_intact(conn: &Connection) -> Result<bool, StoreError> {
    Ok(all_present(conn, "table", &TABLES)?
        && holds_keyed(conn, "seat_summary", kept(), &["run_id", "opened"])?
        && stale::shaped_head(conn)?
        && all_present(conn, "index", &INDEXES)?)
}

const SHAPED: &str = "shape";

/// Create the tables, on a connection holding the write lock: the seventh
/// additive repair. Their presence is asked again under the lock, so an
/// opener that raced a peer to it drops none of the rows the peer's walk
/// has written since. Whatever object holds either name is dropped as
/// itself first: a VIEW or an INDEX named `seat_summary` or `seat_head`
/// would refuse the tables' `DROP TABLE` with "use DROP VIEW" or "use
/// DROP INDEX", failing the open closed. Their rows come from the backfill
/// that follows the open, outside this lock. Remaking the tables drops the
/// heads' triggers and the shape index with them, so the eighth repair,
/// which names the runs whose rows lag, runs after this one and sees their
/// loss.
pub(crate) fn migrate_seats(conn: &Connection) -> Result<(), StoreError> {
    if !seats_intact(conn)? {
        for name in TABLES {
            stale::drop_named(conn, name)?;
        }
        conn.execute_batch(&migration())?;
    }
    Ok(())
}

/// Record that the backfill finished; a journal created with the tables
/// has nothing to backfill, and a run it lacks a seat head for is read as
/// stale until the open's walk folds it.
pub(crate) fn mark_seated(conn: &Connection) -> Result<(), StoreError> {
    mark_finished(conn, BACKFILLED)
}

/// The names of a row's columns after its key, its digest last.
fn kept() -> impl Iterator<Item = &'static str> {
    let names = SeatRow::COLUMNS.iter().map(|(name, _)| *name);
    names.chain([DIGEST])
}

/// [`kept`], comma-joined.
fn names() -> String {
    kept().collect::<Vec<_>>().join(", ")
}

const DIGEST: &str = "digest";

static INSERT: LazyLock<String> = LazyLock::new(|| {
    let bound: Vec<String> = (1..=SeatRow::COLUMNS.len() + 3)
        .map(|at| format!("?{at}"))
        .collect();
    format!(
        "INSERT OR REPLACE INTO seat_summary (run_id, opened, {}) VALUES ({})",
        names(),
        bound.join(", ")
    )
});

/// A run's rows by their key, each its place, its columns and its
/// digest.
static KEPT: LazyLock<String> = LazyLock::new(|| {
    format!(
        "SELECT opened, {} FROM seat_summary WHERE run_id = ?1 ORDER BY opened",
        names()
    )
});

/// A run's rows read only where the journal holds the run and its seat
/// head is the head named, of this build's shape (`?5`): none for a head
/// that lags, another build's, or a run the journal does not hold, and
/// one empty row for a run with no rows, so one statement reads the head
/// and the rows as one snapshot. Where `?4` names an effect, only that
/// effect's rows, read by the run's key, so no other effect's row leaves
/// SQLite.
static CURRENT: LazyLock<String> = LazyLock::new(|| {
    let columns: Vec<String> = kept().map(|name| format!("s.{name}")).collect();
    format!(
        "SELECT s.opened, {} FROM runs AS r
             JOIN seat_head AS h ON h.run_id = r.run_id
             LEFT JOIN seat_summary AS s ON s.run_id = h.run_id
                 AND (?4 IS NULL OR s.effect_id = ?4)
         WHERE r.run_id = ?1 AND h.folded_seq = ?2 AND h.folded_hash = ?3 AND h.shape = ?5
         ORDER BY s.opened",
        columns.join(", ")
    )
});

/// Whether a run's rows stand at the places their writer gives, `0, 1,
/// 2, …`, each an integer: none before the first, past a gap, or not a
/// number. Read in SQLite, so no row leaves it.
const PLACED: &str = "SELECT count(*) = coalesce(max(opened) + 1, 0)
         AND coalesce(min(opened), 0) = 0 AND count(*) = total(typeof(opened) = 'integer')
     FROM seat_summary WHERE run_id = ?1";

const HEAD: &str = "INSERT OR REPLACE INTO seat_head (run_id, folded_seq, folded_hash, shape)
     VALUES (?1, ?2, ?3, ?4)";

/// A run's seat head, and whether it names this build's shape (`?2`).
const FOLDED: &str = "SELECT folded_seq, folded_hash, shape IS ?2 FROM seat_head WHERE run_id = ?1";

/// Whether a run's seat head `head` lags its summary row `run` (decision
/// 0089 ruling 8): no head, a head at another head than the row names,
/// which the summary's trigger keeps at the run's last event, or a head
/// written by a build of another shape than the one `shape` names. The
/// one home of the seat-currentness rule; the aggregate window reads call
/// it too, so a run they would serve is left whole exactly when this
/// summary reads its rows stale.
pub(crate) fn lags(run: &str, head: &str, shape: &str) -> String {
    format!(
        "({head}.run_id IS NULL OR {head}.folded_seq <> {run}.head_seq
     OR {head}.folded_hash <> {run}.head_hash OR {head}.shape IS NOT {shape})"
    )
}

/// The first run past `after` (`?2`), or the first of all, whose seat
/// head lags ([`lags`] with this build's shape, `?1`): one search of each
/// key a run.
static LAGGING: LazyLock<String> = LazyLock::new(|| lagging("s.run_id > ?2 AND"));

static FIRST_LAGGING: LazyLock<String> = LazyLock::new(|| lagging(""));

fn lagging(after: &str) -> String {
    format!(
        "SELECT s.run_id FROM run_summary AS s
         LEFT JOIN seat_head AS h ON h.run_id = s.run_id
         WHERE {after} {}
         ORDER BY s.run_id LIMIT 1",
        lags("s", "h", "?1")
    )
}

/// The columns `row` is written as at the place `opened` of `run_id`'s
/// rows, by name, its digest last: what every writer writes and the
/// doctor expects.
fn written(run_id: &str, opened: usize, row: &SeatRow) -> Vec<(&'static str, Value)> {
    let data = row.data();
    let sealed = digest(run_id, opened as i64, &data);
    let values = data.into_iter().map(value).chain([Value::Text(sealed)]);
    kept().zip(values).collect()
}

/// The head `run_id`'s seat rows were folded through, if any, and whether
/// a writer of this build's shape wrote it.
fn folded(conn: &Connection, run_id: &str) -> Result<Option<(u64, String, bool)>, StoreError> {
    let found = conn
        .prepare_cached(FOLDED)?
        .query_row(params![run_id, *SHAPE], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional();
    Ok(found?)
}

/// Does `run_id`'s seat head stand at `head`, written by this build's
/// shape?
fn folded_at(conn: &Connection, run_id: &str, head: (u64, &str)) -> Result<bool, StoreError> {
    let folded = folded(conn, run_id)?;
    let folded = folded
        .as_ref()
        .map(|(seq, hash, shaped)| (*seq, hash.as_str(), *shaped));
    Ok(folded == Some((head.0, head.1, true)))
}

/// Record that `run_id`'s seat rows are folded through `head`, in this
/// build's shape.
pub(crate) fn write_head(
    tx: &Connection,
    run_id: &str,
    (seq, hash): (u64, &str),
) -> Result<(), StoreError> {
    tx.prepare_cached(HEAD)?
        .execute(params![run_id, seq as i64, hash, *SHAPE])?;
    Ok(())
}

/// The rows the table already holds of `run_id`, as `before` carries
/// them, where its seat head stands at `before`'s head in this build's
/// shape; otherwise none, and the table holds none of the run's once this
/// returns, so rows another build wrote are all written again.
fn held<'a>(
    tx: &Connection,
    run_id: &str,
    before: Option<&'a Account>,
) -> Result<&'a [SeatRow], StoreError> {
    if let Some(before) = before {
        if folded_at(tx, run_id, before.head())? {
            return Ok(before.seats());
        }
    }
    let cleared = tx.prepare_cached("DELETE FROM seat_summary WHERE run_id = ?1");
    cleared?.execute([run_id])?;
    Ok(&[])
}

/// Write `account`'s seat rows and head, inside the caller's transaction:
/// only the rows that are not `before`'s where the table stands at the
/// head `before` was carried to, so an append writes the rows its events
/// moved, a carried member whose source they named again among them; and
/// every row where it does not, or where no `before` is given. Where the
/// rows do not keep what the run view reads of them
/// ([`Account::seats_kept`]), no seat head is kept, so they read stale.
pub(crate) fn write(
    tx: &Connection,
    account: &Account,
    before: Option<&Account>,
) -> Result<(), StoreError> {
    let run_id = account.run_id();
    let held = held(tx, run_id, before)?;
    let mut insert = tx.prepare_cached(&INSERT)?;
    for (opened, row) in account.seats().iter().enumerate() {
        if held.get(opened) != Some(row) {
            let key = [
                Value::Text(run_id.to_string()),
                Value::Integer(opened as i64),
            ];
            let values = written(run_id, opened, row)
                .into_iter()
                .map(|(_, value)| value);
            insert.execute(params_from_iter(key.into_iter().chain(values)))?;
        }
    }
    match account.seats_kept() {
        true => write_head(tx, run_id, account.head()),
        false => {
            let withheld = tx.prepare_cached("DELETE FROM seat_head WHERE run_id = ?1");
            withheld?.execute([run_id])?;
            Ok(())
        }
    }
}

/// What a run's seat rows read as: current, at the run's last event, or
/// stale, where nothing is read from them (ruling 8's fallback).
#[derive(Debug, Clone, PartialEq)]
pub enum SeatRows {
    Current(Vec<SeatRow>),
    Stale,
}

/// A part of a row's key as its data holds it: an integer, a text, or
/// neither.
type Part = (Option<i64>, Option<String>);

fn part(datum: &Datum) -> Part {
    match datum {
        Datum::Null => (None, None),
        Datum::Integer(value) => (Some(*value), None),
        Datum::Text(value) => (None, Some(value.clone())),
    }
}

/// What the rows read so far admit of the next, as the projection opens
/// them: each key once, each request's own row, naming no attempt, no
/// member and no site, before every other row of it, and the requests in
/// the order they were asked. A row's key is its first four columns, the
/// four [`SeatRow::COLUMNS`] opens a row under, with its request's seq and
/// effect, its attempt and its member, and its `site` column after them:
/// the site its start opened, which keeps a re-opened attempt's two sites
/// two rows.
#[derive(Default)]
struct Opened {
    keys: BTreeSet<[Part; 6]>,
    asked: Option<Part>,
}

/// The columns a row's key takes beside its first four: `site` and `opening`.
static SITE: LazyLock<usize> = LazyLock::new(|| col("site"));
static OPENING: LazyLock<usize> = LazyLock::new(|| col("opening"));

fn col(name: &str) -> usize {
    SeatRow::COLUMNS
        .iter()
        .position(|(column, _)| *column == name)
        .expect("seat row key column")
}

impl Opened {
    fn admits(&mut self, data: &[Datum]) -> bool {
        let key: [Part; 6] = [
            part(&data[0]),
            part(&data[1]),
            part(&data[2]),
            part(&data[3]),
            part(&data[*SITE]),
            part(&data[*OPENING]),
        ];
        let none = (None, None);
        let own = [
            key[0].clone(),
            key[1].clone(),
            none.clone(),
            none.clone(),
            none.clone(),
            none,
        ];
        let asked = self.asked.as_ref().is_none_or(|asked| key[0] > *asked);
        if asked {
            self.asked = Some(key[0].clone());
        }
        let fits = match asked {
            true => key == own,
            false => self.keys.contains(&own),
        };
        fits && self.keys.insert(key)
    }
}

/// `run_id`'s rows, where its seat head is `head`; stale where it is
/// not, or where a row holds what no writer writes: a value, a place
/// other than the places its writer gives ([`PLACED`]), a key out of the
/// order [`Opened`] admits, or anything its digest is not of, the
/// backstop for every shape the guards before it do not name.
fn current(conn: &Connection, run_id: &str, head: (u64, &str)) -> Result<SeatRows, StoreError> {
    let mut rows = Vec::new();
    let mut opened = Opened::default();
    let whole = |_: usize| true;
    let read = sealed_at(conn, run_id, head, None, &whole, |data| {
        let seat = Some(data).filter(|data| opened.admits(data));
        seat.and_then(SeatRow::of_data).map(|seat| rows.push(seat))
    })?;
    Ok(match read {
        true => SeatRows::Current(rows),
        false => SeatRows::Stale,
    })
}

/// Each row of `run_id` at `head`, or of its effect `effect` alone where
/// one is named ([`CURRENT`]), handed to `each` as its first `held`
/// values, where the run's places are its writer's ([`PLACED`]) and the
/// row's digest is of its run, its place and its values: false where they
/// are not, where a row holds a value no row writes or one `each` refuses
/// (`None`), or where the seat head is not `head`.
fn sealed_at(
    conn: &Connection,
    run_id: &str,
    head: (u64, &str),
    effect: Option<&str>,
    held: &dyn Fn(usize) -> bool,
    mut each: impl FnMut(Vec<Datum>) -> Option<()>,
) -> Result<bool, StoreError> {
    let placed: bool = conn
        .prepare_cached(PLACED)?
        .query_row([run_id], |row| row.get(0))?;
    if !placed {
        return Ok(false);
    }
    let mut statement = conn.prepare_cached(&CURRENT)?;
    let mut found = statement.query(params![run_id, head.0 as i64, head.1, effect, *SHAPE])?;
    let mut at_head = false;
    while let Some(row) = found.next()? {
        at_head = true;
        let Some(place) = row.get::<_, Option<i64>>(0)? else {
            continue;
        };
        if unsealed(row, run_id, place, held)?
            .and_then(&mut each)
            .is_none()
        {
            return Ok(false);
        }
    }
    Ok(at_head)
}

/// The values of `row` that `held` admits, the row at `place` of
/// `run_id`'s, where its digest is of its run, its place and its values:
/// each value is fed to the digest as SQLite holds it ([`Seal`]) and only
/// those admitted are copied, so a row's values past them never reach the
/// heap. `None` where a value is one no row writes or the digest is not
/// the row's.
fn unsealed(
    row: &Row<'_>,
    run_id: &str,
    place: i64,
    held: &dyn Fn(usize) -> bool,
) -> Result<Option<Vec<Datum>>, StoreError> {
    let mut seal = Seal::of(run_id, place);
    let mut data = Vec::new();
    for at in 1..=SeatRow::COLUMNS.len() {
        let Some(cell) = Cell::of(row.get_ref(at)?) else {
            return Ok(None);
        };
        seal.put(cell);
        if held(at) {
            data.push(cell.datum());
        }
    }
    let sealed = row.get_ref(SeatRow::COLUMNS.len() + 1)?;
    Ok((sealed == ValueRef::Text(seal.hex().as_bytes())).then_some(data))
}

/// How `account`'s seat rows stand in the table (ruling 4): behind where
/// their seat head is not the account's head, or another build's, a lag
/// the next writer refolds; else the first row that parts from the account's, by its
/// place and how, its digest a column of it, the rows streamed beside the
/// account's. Rows that do not keep the live block
/// ([`Account::seats_kept`]) stand where their writer leaves them with no
/// seat head, and are behind where one is kept or a row parts: a headless
/// row is a lag's as readily as a writer's.
pub(crate) fn compared(conn: &Connection, account: &Account) -> Result<Compared, StoreError> {
    let run_id = account.run_id();
    let kept = account.seats_kept();
    let headed = match kept {
        true => folded_at(conn, run_id, account.head())?,
        false => folded(conn, run_id)?.is_none(),
    };
    if !headed {
        return Ok(Compared::SeatsBehind);
    }
    let mut statement = conn.prepare_cached(&KEPT)?;
    let rows = statement.query([run_id])?;
    let seats = account.seats().iter().enumerate();
    let expected = seats.map(|(opened, row)| (opened as u64, written(run_id, opened, row)));
    Ok(match (first_parted(rows, expected)?, kept) {
        (Some((row, fault)), true) => Compared::Disagrees(Disagreement::Seated {
            run_id: run_id.to_string(),
            row,
            fault,
        }),
        (Some(_), false) => Compared::SeatsBehind,
        (None, _) => Compared::Agrees,
    })
}

/// The words `brokkr doctor` names a seat row that is not its fold's by,
/// at its place as the row holds it.
pub(crate) fn named(
    f: &mut std::fmt::Formatter<'_>,
    run_id: &str,
    row: u64,
    fault: IndexFault,
) -> std::fmt::Result {
    let row = place(row);
    match fault {
        IndexFault::Missing => write!(
            f,
            "run '{run_id}': its fold's seat row {row} has no seat summary row"
        ),
        IndexFault::Column(column) => write!(
            f,
            "run '{run_id}': its seat rows stand at its head, and the {column} of its seat row \
             {row} is not its fold's"
        ),
        IndexFault::Stray => write!(
            f,
            "run '{run_id}': the seat summary holds a row at {row}, where its fold holds none"
        ),
    }
}

/// The words `brokkr doctor` names a seat head of no run by.
pub(crate) fn headless(f: &mut std::fmt::Formatter<'_>, run_id: &str) -> std::fmt::Result {
    write!(
        f,
        "run '{run_id}': the seat summary holds a seat head of it, where the journal holds no \
         such run"
    )
}

/// Each run id the seat summary holds rows of and `runs` does not, with
/// its first such place, in run id order: the rows a sweep that walks
/// `runs` never reaches, read in one statement. A run a peer creates
/// meanwhile is never named, since its `runs` row commits before its
/// first seat row.
const RUNLESS_ROWS: &str = "SELECT run_id, min(opened) FROM seat_summary
     WHERE run_id NOT IN (SELECT run_id FROM runs) GROUP BY run_id ORDER BY run_id";

/// Each run id the seat summary holds a seat head of and `runs` does not,
/// in run id order; a run's head commits with its `runs` row.
const RUNLESS_HEADS: &str = "SELECT run_id FROM seat_head
     WHERE run_id NOT IN (SELECT run_id FROM runs) ORDER BY run_id";

/// Every seat row of a run the journal does not hold, named as a stray at
/// its run's first such place, one below zero carried in its bits as
/// [`first_parted`] carries it, then every seat head of one (ruling 4):
/// no fold stands behind either, since every fold is a `runs` row's.
pub(crate) fn runless(conn: &Connection) -> Result<Vec<Disagreement>, StoreError> {
    let mut rows = conn.prepare_cached(RUNLESS_ROWS)?;
    let strays = rows.query_map([], |row| {
        Ok(Disagreement::Seated {
            run_id: row.get(0)?,
            row: row.get::<_, i64>(1)? as u64,
            fault: IndexFault::Stray,
        })
    })?;
    let mut found: Vec<Disagreement> = strays.collect::<Result<_, _>>()?;
    let mut heads = conn.prepare_cached(RUNLESS_HEADS)?;
    let headless = heads.query_map([], |row| {
        Ok(Disagreement::SeatHead {
            run_id: row.get(0)?,
        })
    })?;
    for head in headless {
        found.push(head?);
    }
    Ok(found)
}

impl Store {
    /// Refold every run whose seat head lags its head, one run per
    /// transaction, and record the backfill finished (ruling 8). Every
    /// writable open makes it after the summary's catch-up, spending no
    /// patience: a peer's lock ends it, and the next open carries on where
    /// it stopped, since a run it refolded no longer lags. A run that does
    /// not load is passed over, as the summary's catch-up passes it.
    /// `between` runs on this connection after a run is read and before
    /// its transaction, the instant the tests stage a peer's lock at. The
    /// runs are read by their key one at a time, so the memory is the
    /// largest run's.
    pub(crate) fn seat_behind_with(
        &mut self,
        mut between: impl FnMut(&Connection),
    ) -> Result<(), StoreError> {
        let mut after: Option<String> = None;
        while let Some(run_id) = self.lagging_after(after.as_deref())? {
            self.refold(&run_id, &mut between)?;
            after = Some(run_id);
        }
        if !finished(&self.conn, BACKFILLED)? {
            let conn = &self.conn;
            patiently("seat", self.patience, &self.path, || mark_seated(conn))?;
        }
        Ok(())
    }

    /// Refold `run_id` read whole, its summary row and its seat rows, in a
    /// transaction of its own, `between` run after it is read: one run of
    /// either catch-up. A run that does not load is passed over.
    pub(crate) fn refold(
        &mut self,
        run_id: &str,
        between: &mut impl FnMut(&Connection),
    ) -> Result<(), StoreError> {
        if let Ok(events) = self.load(run_id) {
            let account = Account::whole(run_id, &events);
            between(&self.conn);
            let conn = &mut self.conn;
            patiently("catch_up", self.patience, &self.path, || {
                refold_once(conn, &account)
            })?;
        }
        Ok(())
    }

    /// The first run past `after` whose seat head lags, or the first of
    /// all.
    fn lagging_after(&self, after: Option<&str>) -> Result<Option<String>, StoreError> {
        let shape = SHAPE.as_str();
        let next = match after {
            None => self
                .conn
                .query_row(&FIRST_LAGGING, [shape], |row| row.get(0)),
            Some(after) => self
                .conn
                .query_row(&LAGGING, [shape, after], |row| row.get(0)),
        };
        Ok(next.optional()?)
    }

    /// A run's seat rows, what brokkr-core's `facts` groups into the run
    /// view's participants (ruling 7), while the journal holds the run,
    /// carries the tables, their backfill finished and the run's seat head
    /// is its last event; [`SeatRows::Stale`] otherwise, for a reader to read the run
    /// whole instead (ruling 8). Every read is made in one read
    /// transaction, so the run's last event, its seat head and its rows are
    /// one snapshot, and a peer's append between two of them cannot pass
    /// for the head the rows stand at. A read already inside one is
    /// refused in SQLite's words, as [`Store::as_one_read`] refuses it.
    pub fn seat_rows(&self, run_id: &str) -> Result<SeatRows, StoreError> {
        self.seat_rows_with(run_id, || {})
    }

    /// [`Store::seat_rows`], `between` run after the run's last event is
    /// read and before its seat head and rows are: the instant a peer's
    /// append lands, which the tests stage.
    pub(crate) fn seat_rows_with(
        &self,
        run_id: &str,
        mut between: impl FnMut(),
    ) -> Result<SeatRows, StoreError> {
        patiently("seat_rows", self.patience, &self.path, || {
            let _snapshot = self.conn.unchecked_transaction()?;
            let (seq, hash) = head_of(&self.conn, run_id)?;
            between();
            rows_at(&self.conn, run_id, (seq, &hash))
        })
    }
}

/// `run_id`'s seat rows standing at `head`, its last event as a read
/// already begun found it: [`SeatRows::Stale`] unless the journal carries
/// the tables and their backfill finished. [`Store::seat_rows`] and the
/// run view's read ([`Store::run_read`]) read them so, each in its one
/// snapshot.
pub(crate) fn rows_at(
    conn: &Connection,
    run_id: &str,
    head: (u64, &str),
) -> Result<SeatRows, StoreError> {
    if !kept_whole(conn)? {
        return Ok(SeatRows::Stale);
    }
    current(conn, run_id, head)
}

/// `run_id`'s rows of the effect `effect_id` standing at `head`, read as
/// [`rows_at`] reads the run's and each handed to `each` as its first
/// `held` values and its site column after them, once its digest is
/// checked, so the reader holds one row's values it reads at a time, never
/// a row's lists, and no other effect's row: false where the run's rows
/// would read stale for it, a table, the backfill, the seat head, a place
/// or a digest (the seat view's read, [`Store::seat_read`]). The site
/// column is the last value so a reader can tell a site's row from a
/// participant's without holding the columns between. The order
/// [`Opened`] admits is the run's, which a reader of one effect's rows does
/// not see; the digest holds every row it reads to its writer's.
pub(crate) fn effect_rows_at(
    conn: &Connection,
    run_id: &str,
    head: (u64, &str),
    (effect_id, held): (&str, usize),
    mut each: impl FnMut(&[Datum]),
) -> Result<bool, StoreError> {
    if !kept_whole(conn)? {
        return Ok(false);
    }
    // `unsealed` counts a column from one, as SQLite does; `SITE` and
    // `OPENING` are their places among the values a row is read as, from zero.
    let kept = |at: usize| at <= held || at == *SITE + 1 || at == *OPENING + 1;
    sealed_at(conn, run_id, head, Some(effect_id), &kept, |data| {
        each(&data);
        Some(())
    })
}

/// Does this journal carry the tables and has their backfill finished?
fn kept_whole(conn: &Connection) -> Result<bool, StoreError> {
    Ok(seats_intact(conn)? && finished(conn, BACKFILLED)?)
}

#[cfg(test)]
mod tests;
