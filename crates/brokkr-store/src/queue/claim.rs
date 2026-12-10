//! The dispatcher's claim (decision 0095 ruling 1): an entry is claimed
//! before its run exists, and each durable step of a start from the queue
//! is written before what it stands for. A `claim` makes a queued entry
//! `launching` under a token, the claim's seq; a `link` records the run
//! started under it; a `spawn` records that its driver is starting; and a
//! `reclaim` returns an entry whose start wrote no run to its place. Each
//! step is one `Immediate` transaction that checks its token inside it, and
//! is journaled as a queue command whose operator is `dispatch`, with the
//! reason the dispatcher gives.
//!
//! The claim re-checks what the pass that admitted the entry read and
//! measured (ruling 7): the entry still queued, under the pin and the
//! latch the pass read; no other entry launching; and, handed to a judge
//! the caller supplies, the id the journal names itself by, the entry's
//! waits, each with what its awaited entry has come to now, and the
//! census, by each run with an event past the high-water the pass read
//! before counting.
//!
//! A journal's id is stored inside it and read through the claim's own
//! connection, so a path, a symlink or a file renamed since never bears
//! on which journal a claim writes in. A byte copy of a journal carries
//! its id and is the same journal: two copies each dispatched from are
//! outside the threat model (2026-09-26; #430, 2026-10-24).
//!
//! Every step after the claim checks, inside its transaction, that the
//! generation it is taken under is the one the claim row recorded; and
//! every step, the claim and the dispatcher's own `hold` included, is
//! journaled only under the journal's latest holder (ruling 2), read in
//! the same transaction, so a dispatcher fenced out writes nothing.
//!
//! A linked entry keeps the stored word `launching`, its run set: it
//! reads `Claimed`, and no longer refuses another claim as `InFlight`.
//! That is how ruling 7's "while another entry stands launching" is read
//! here: an entry stands launching until its run is linked.
//!
//! A reclaim of a start its admission refused (the crossing fence, the
//! compile or `refuse_unboxable`) writes a `queue_refusals` row with the
//! `reclaim`, keyed by its seq, and says the entry's count of such rows
//! since its latest `release`, read in the same transaction; a digest
//! refusal or a `Contended` start reclaims uncounted. A counted refusal
//! that brings that count to the journal's bound, read from its settings
//! at the start of the pass, holds the entry for the operator by the
//! dispatcher's own `hold`, in the reclaim's place and in its transaction,
//! the refusal's row keyed by the `hold`.
//!
//! A dispatcher that dies, or is fenced out, mid-start leaves its entry
//! launching or linked with no `spawn` row, for the next to reconcile
//! (ruling 3). The run a claim started is found by its manifest, which
//! carries the claim; the journal's latest holder may link, spawn or
//! reclaim a claim an older generation took, linking it only to the run
//! that carries it; and no reclaim, by any generation, ends a claim a run
//! carries.

use std::num::NonZeroU32;

use brokkr_core::envelope::{verify_chain, EventEnvelope};
use rusqlite::types::{FromSql, FromSqlResult, ValueRef};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use uuid::Uuid;

use super::beside::standing_now;
use super::holder::{holds, latest};
use super::storage::{queue_stored, wait_row, Stored, WAITS};
use super::{
    exists, in_force, launching_unlinked, leave_order, read_word, record, set_standing, standing,
    Attribution, Backend, Cooldown, EntryId, EntryState, QueueEntry, QueueRefusal, Seen, Standing,
    Wait,
};
use crate::read::rows_in;
use crate::schema::journal_named;
use crate::{patiently, Store, StoreError};
use time::OffsetDateTime;

/// The token a dispatcher's steps on one entry are taken under: the entry,
/// and the seq of the `claim` command that made it `launching`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Claim {
    pub(crate) entry: EntryId,
    pub(crate) seq: i64,
}

impl Claim {
    /// The entry this claim stands on, and the seq of the `claim` command
    /// that took it: what a run the dispatcher starts under it pins as its
    /// `queue_entry` (run-manifest/v14, decision 0095 ruling 5).
    pub fn parts(self) -> (EntryId, i64) {
        (self.entry, self.seq)
    }
}

/// The dispatcher a claim is taken by, as its generation (decision 0095
/// ruling 2), recorded on the claim: the holder row it appended when it
/// took the journal's lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Generation(pub i64);

/// The operator a dispatcher's step is journaled under.
const DISPATCH: &str = "dispatch";

/// The steps of a start from the queue, by the word each is journaled as:
/// the dispatcher's `hold` of a refused start is the operator's word.
#[derive(Debug, Clone, Copy)]
pub(super) enum Step {
    Adopt,
    Claim,
    Hold,
    Link,
    Reclaim,
    Spawn,
}

impl Step {
    pub(super) fn word(self) -> &'static str {
        match self {
            Step::Adopt => "adopt",
            Step::Claim => "claim",
            Step::Hold => super::QueueCommand::Hold.word(),
            Step::Link => "link",
            Step::Reclaim => "reclaim",
            Step::Spawn => "spawn",
        }
    }
}

/// Why a start's own admission refused it (decision 0095 ruling 7): a
/// refusal that may recur on the same bytes, so its reclaim counts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartRefusal {
    /// The crossing fence.
    Crossing,
    /// The bundle does not compile as the start compiles it.
    Compile,
    /// `refuse_unboxable`.
    Unboxable,
}

impl StartRefusal {
    const ALL: [StartRefusal; 3] = [
        StartRefusal::Crossing,
        StartRefusal::Compile,
        StartRefusal::Unboxable,
    ];

    /// The word a counted refusal is stored and held with, as
    /// `queue_refusals` holds it: the one a disposition's reason names.
    pub fn word(self) -> &'static str {
        match self {
            StartRefusal::Crossing => "crossing",
            StartRefusal::Compile => "compile",
            StartRefusal::Unboxable => "unboxable",
        }
    }
}

/// A counted refusal as `queue_refusals` holds it: one whose word is a
/// [`StartRefusal`]'s, so a word this brokkr does not know refuses the
/// count rather than being counted.
struct Counted;

impl FromSql for Counted {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let all = &StartRefusal::ALL;
        read_word(value, "queue_refusals.refusal", all, StartRefusal::word).map(|_| Counted)
    }
}

/// A run with an event past a pass's high-water: its id, its events, the
/// chain verified, and its manifest as the journal holds it.
type Moved = (String, Vec<EventEnvelope>, String);

/// One wait of the entry claimed, with what its awaited entry has come to
/// now: its standing, and when it is linked, its run's events, the chain
/// verified; none for an entry with no run.
type Awaiting = (Wait, EntryState, Vec<EventEnvelope>);

/// The facts a claim's judge reads, handed to it inside the claim's own
/// transaction: the id the journal names itself by, the entry's waits with
/// what their awaited entries have come to, each run with an event past the
/// pass's high-water, and every cool-down row in force at the claim's
/// `now` (decision 0103 ruling 2(a), slice 4d1). A parameter object, as
/// decision 0071 ruling 10 asks of a list this long.
pub struct ClaimFacts<'a> {
    pub journal: Option<Uuid>,
    pub waits: &'a [Awaiting],
    pub moved: &'a [Moved],
    pub cooling: &'a [Cooldown],
}

/// A claim's judge that refuses nothing, for the tests that only need a
/// claim taken.
#[cfg(test)]
pub(crate) fn concede(_facts: ClaimFacts<'_>) -> Result<(), ()> {
    Ok(())
}

/// What a pass read and measured of the entry it admits, which its claim
/// is taken over: the entry as the pass read it, the events high-water it
/// read before its census, the manifest digest of the bundle it admitted,
/// the dispatcher's generation, and `now` — the instant the journal's
/// cool-down rows are read in force at (decision 0103 ruling 2(a), slice
/// 4d1; decision 0071 ruling 10 gives the pass's facts one home).
pub struct Claiming<'a> {
    pub entry: &'a QueueEntry,
    pub high_water: i64,
    pub digest: &'a str,
    pub generation: Generation,
    pub now: OffsetDateTime,
}

/// One step's `Immediate` transaction: `body` checks and writes inside it,
/// on a queue this brokkr reads, and lands whole or not at all.
pub(super) fn in_step<T>(
    conn: &mut Connection,
    body: impl FnOnce(&Transaction<'_>) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    queue_stored(&tx)?;
    let done = body(&tx)?;
    tx.commit()?;
    Ok(done)
}

/// Journal one step under the dispatcher of `generation`, saying its place
/// in the journal of commands: refused, with the whole step, unless that
/// generation is the journal's latest holder.
fn journal(
    tx: &Transaction<'_>,
    entry: EntryId,
    step: Step,
    generation: Generation,
    reason: &str,
) -> Result<i64, StoreError> {
    latest(tx, generation)?;
    let by = Attribution {
        operator: DISPATCH,
        reason,
    };
    record(tx, entry, step.word(), None, by)
}

/// Why an entry standing so cannot be claimed, or `None` when it is
/// queued.
fn unclaimable(entry: EntryId, state: EntryState) -> Option<QueueRefusal> {
    match state {
        EntryState::Queued => None,
        EntryState::Held => Some(QueueRefusal::Held(entry)),
        EntryState::Launching => Some(QueueRefusal::Launching(entry)),
        EntryState::Claimed { run, .. } => Some(QueueRefusal::Claimed { entry, run }),
        EntryState::Dropped => Some(QueueRefusal::Dropped(entry)),
    }
}

/// Refuse a claim of `entry` unless it is queued, no other entry is
/// launching, and the pin and the latch standing on it are those `seen`.
fn claimable(tx: &Transaction<'_>, entry: EntryId, seen: Seen) -> Result<(), StoreError> {
    if let Some(refusal) = unclaimable(entry, standing(tx, entry)?) {
        return Err(refusal.into());
    }
    if let Some(other) = launching_unlinked(tx)? {
        return Err(QueueRefusal::InFlight(other).into());
    }
    let (latch, pin) = standing_now(tx, entry)?;
    let now = Seen {
        pin,
        latch: latch.map(|latch| latch.seq),
    };
    match now == seen {
        true => Ok(()),
        false => Err(QueueRefusal::Unseen(entry).into()),
    }
}

/// Each run with an event past `high_water`, by id, as it stands in `tx`;
/// one whose `runs` row is gone refuses the claim as not found.
fn moved(tx: &Transaction<'_>, high_water: i64) -> Result<Vec<Moved>, StoreError> {
    let runs: Vec<String> = tx
        .prepare("SELECT DISTINCT run_id FROM events WHERE rowid > ?1 ORDER BY run_id")?
        .query_map([high_water], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    runs.into_iter()
        .map(|run| {
            let events = verified(tx, &run)?;
            let manifest = tx
                .query_row(
                    "SELECT manifest FROM runs WHERE run_id = ?1",
                    [&run],
                    |row| row.get(0),
                )
                .optional()?
                .ok_or_else(|| StoreError::RunNotFound(run.clone()))?;
            Ok((run, events, manifest))
        })
        .collect()
}

/// A run's events as `tx` holds them, refused unless they chain.
fn verified(tx: &Transaction<'_>, run: &str) -> Result<Vec<EventEnvelope>, StoreError> {
    let events = rows_in(tx, run, None)?;
    verify_chain(&events)?;
    Ok(events)
}

/// Each wait of `entry`, with what its awaited entry has come to in `tx`.
fn awaited(tx: &Transaction<'_>, entry: EntryId) -> Result<Vec<Awaiting>, StoreError> {
    let waits: Vec<Wait> =
        (tx.prepare(WAITS)?.query_map([entry.0], wait_row)?).collect::<Result<_, _>>()?;
    waits
        .into_iter()
        .map(|wait| {
            let state = standing(tx, wait.entry)?;
            let events = match state.run() {
                Some(run) => verified(tx, run)?,
                None => Vec::new(),
            };
            Ok((wait, state, events))
        })
        .collect()
}

/// The id `conn`'s journal names itself by, or `None` for a journal not
/// yet named or whose id does not read as one.
fn journal_id(conn: &Connection) -> Result<Option<Uuid>, StoreError> {
    Ok(journal_named(conn)?.and_then(|named| Uuid::parse_str(&named).ok()))
}

fn claim_in<R>(
    tx: &Transaction<'_>,
    over: &Claiming<'_>,
    reason: &str,
    judge: &mut impl FnMut(ClaimFacts<'_>) -> Result<(), R>,
) -> Result<Result<Claim, R>, StoreError> {
    let entry = over.entry.id;
    claimable(tx, entry, over.entry.seen())?;
    let waits = awaited(tx, entry)?;
    let cooling = in_force(tx, over.now.unix_timestamp(), Stored::V8, Backend::JOURNAL)?;
    let moved = moved(tx, over.high_water)?;
    let facts = ClaimFacts {
        journal: journal_id(tx)?,
        waits: &waits,
        moved: &moved,
        cooling: &cooling,
    };
    if let Err(refused) = judge(facts) {
        return Ok(Err(refused));
    }
    let seq = journal(tx, entry, Step::Claim, over.generation, reason)?;
    tx.execute(
        "INSERT INTO queue_claims (seq, entry_id, generation, digest) VALUES (?1, ?2, ?3, ?4)",
        params![seq, entry.0, over.generation.0, over.digest],
    )?;
    set_standing(tx, entry, Standing::Launching)?;
    Ok(Ok(Claim { entry, seq }))
}

/// Refuse a step taken under `generation` unless it is the one `recorded`
/// on the claim row of `claim`, which the step's own check of its token
/// read.
fn claimed_by(claim: Claim, recorded: i64, generation: Generation) -> Result<(), StoreError> {
    match recorded == generation.0 {
        true => Ok(()),
        false => Err(QueueRefusal::OtherGeneration(claim, generation).into()),
    }
}

/// Who a link, a spawn or a reclaim is taken by, as its check of its
/// token read the claim: the generation that took it, or the journal's
/// latest holder settling a claim an older generation took and left, which
/// is dead or fenced out (decision 0095 ruling 3).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Taker {
    Own,
    Successor,
}

/// [`claimed_by`], or the successor to the generation `recorded`: refused
/// unless `generation` took the claim, or is newer and the journal's latest
/// holder.
fn taken_by(
    tx: &Transaction<'_>,
    claim: Claim,
    recorded: i64,
    generation: Generation,
) -> Result<Taker, StoreError> {
    if recorded < generation.0 && holds(tx, generation)? {
        return Ok(Taker::Successor);
    }
    claimed_by(claim, recorded, generation).map(|()| Taker::Own)
}

/// Which runs carry a claim: each whose manifest's `queue_entry` holds the
/// claim's entry as `entry` and its seq as `claim` (run-manifest/v14,
/// decision 0095 ruling 5), read as [`crate::ENGINE_OF_RUN`] reads
/// `engine`: a manifest that is not JSON carries none, `CASE` keeping
/// `json_each` from it, and of two keys the last answers, as serde reads
/// them, at each level: the last `queue_entry`, and its last `entry` and
/// last `claim`, each then read only as an integer, so a later key of
/// another type overrides an earlier integer. The outer `json_each` is
/// named, since an inner one's argument would otherwise read its own
/// `value`.
const CARRYING: &str = "SELECT run_id FROM runs WHERE CASE WHEN json_valid(manifest) THEN
         (SELECT CASE pin.type WHEN 'object' THEN
             (SELECT CASE type WHEN 'integer' THEN atom END FROM json_each(pin.value)
              WHERE key = 'entry' ORDER BY id DESC LIMIT 1) = ?1
             AND (SELECT CASE type WHEN 'integer' THEN atom END FROM json_each(pin.value)
              WHERE key = 'claim' ORDER BY id DESC LIMIT 1) = ?2
          END FROM json_each(manifest) AS pin WHERE pin.key = 'queue_entry'
          ORDER BY pin.id DESC LIMIT 1)
     END ORDER BY run_id";

/// The run whose manifest carries `claim`, or `None` where none does
/// (decision 0095 ruling 3). Two that carry one claim are no dispatcher's
/// writing, since a start is fenced by its claim standing launching, so
/// they are refused rather than one chosen.
fn carried(tx: &Transaction<'_>, claim: Claim) -> Result<Option<String>, StoreError> {
    let mut runs: Vec<String> = (tx.prepare(CARRYING)?)
        .query_map(params![claim.entry.0, claim.seq], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    match runs.len() {
        0 | 1 => Ok(runs.pop()),
        _ => Err(QueueRefusal::Carried(claim, runs).into()),
    }
}

/// Refuse a step unless its entry stands launching under `claim`, its
/// latest claim, and say the generation that took it.
fn launching_under(tx: &Transaction<'_>, claim: Claim) -> Result<i64, StoreError> {
    let state = standing(tx, claim.entry)?;
    let latest: Option<(i64, i64)> = tx
        .query_row(
            "SELECT seq, generation FROM queue_claims WHERE entry_id = ?1
             ORDER BY seq DESC LIMIT 1",
            [claim.entry.0],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let under = latest.filter(|&(seq, _)| state == EntryState::Launching && seq == claim.seq);
    match under {
        Some((_, recorded)) => Ok(recorded),
        None => Err(QueueRefusal::Stale(claim).into()),
    }
}

/// A step under a claim: its token, the generation it is taken under,
/// and the reason the dispatcher gives.
#[derive(Clone, Copy)]
struct Under<'a> {
    claim: Claim,
    generation: Generation,
    reason: &'a str,
}

fn link_in(tx: &Transaction<'_>, under: Under<'_>, run: &str) -> Result<(), StoreError> {
    let Under {
        claim,
        generation,
        reason,
    } = under;
    let taker = taken_by(tx, claim, launching_under(tx, claim)?, generation)?;
    if !exists(tx, "SELECT 1 FROM runs WHERE run_id = ?1", &run)? {
        return Err(StoreError::RunNotFound(run.to_string()));
    }
    // A successor adopts only the run that carries the claim (ruling 3).
    if taker == Taker::Successor && carried(tx, claim)?.as_deref() != Some(run) {
        return Err(QueueRefusal::OtherGeneration(claim, generation).into());
    }
    let taken: Option<i64> = tx
        .query_row(
            "SELECT entry_id FROM queue_entries WHERE run_id = ?1",
            params![run],
            |row| row.get(0),
        )
        .optional()?;
    if let Some(other) = taken {
        let run = run.to_string();
        let entry = EntryId(other);
        return Err(QueueRefusal::RunTaken { run, entry }.into());
    }
    tx.execute(
        "UPDATE queue_entries SET run_id = ?1 WHERE entry_id = ?2",
        params![run, claim.entry.0],
    )?;
    tx.execute(
        "UPDATE queue_claims SET run_id = ?1 WHERE seq = ?2",
        params![run, claim.seq],
    )?;
    leave_order(tx, claim.entry)?;
    journal(tx, claim.entry, Step::Link, generation, reason).map(drop)
}

fn spawn_in(tx: &Transaction<'_>, under: Under<'_>) -> Result<(), StoreError> {
    let Under {
        claim,
        generation,
        reason,
    } = under;
    let unspawned: Option<i64> = tx
        .query_row(
            "SELECT generation FROM queue_claims WHERE seq = ?1 AND entry_id = ?2
             AND run_id IS NOT NULL
             AND NOT EXISTS (SELECT 1 FROM queue_commands WHERE entry_id = ?2 AND command = ?3)",
            params![claim.seq, claim.entry.0, Step::Spawn.word()],
            |row| row.get(0),
        )
        .optional()?;
    match unspawned {
        Some(recorded) => taken_by(tx, claim, recorded, generation)?,
        None => return Err(QueueRefusal::Stale(claim).into()),
    };
    journal(tx, claim.entry, Step::Spawn, generation, reason).map(drop)
}

/// The fence a start from the queue runs inside its one transaction
/// ([`Store::start_run`]; decision 0095 ruling 4): refused, and no run
/// written, unless `generation` is the journal's latest holder, the entry
/// stands launching under `claim`, its latest claim, taken by `generation`,
/// and `digest`, the manifest digest of the bundle the start compiled, is
/// the one the claim recorded of the bundle its pass measured (ruling 7).
pub fn claim_stands(
    claim: Claim,
    generation: Generation,
    digest: &str,
) -> impl FnMut(&Transaction<'_>) -> Result<(), StoreError> + '_ {
    move |tx| {
        queue_stored(tx)?;
        latest(tx, generation)?;
        claimed_by(claim, launching_under(tx, claim)?, generation)?;
        let query = "SELECT digest FROM queue_claims WHERE seq = ?1";
        let claimed: String = tx.query_row(query, [claim.seq], |row| row.get(0))?;
        match claimed == digest {
            true => Ok(()),
            false => {
                let digests = Box::new((claimed, digest.to_owned()));
                Err(QueueRefusal::BundleMoved(claim, digests).into())
            }
        }
    }
}

/// How a reclaim disposed of its entry (decision 0095 ruling 7), with the
/// entry's count of counted refusals since its latest `release`: returned
/// to its place, or held at the bound by the refusal that reached it. The
/// store decides which, so the rule lives here alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Disposal {
    Reclaimed(u32),
    Held(StartRefusal, u32),
}

/// The refusals counted against `entry` since its latest `release`, or
/// since it was queued, each read by its word.
fn counted(tx: &Transaction<'_>, entry: EntryId) -> Result<Vec<Counted>, StoreError> {
    let query = "SELECT refusal FROM queue_refusals WHERE entry_id = ?1
        AND seq > COALESCE((SELECT MAX(seq) FROM queue_commands
            WHERE entry_id = ?1 AND command = ?2), 0)
        ORDER BY seq";
    let release = super::QueueCommand::Release.word();
    Ok(tx
        .prepare(query)?
        .query_map(params![entry.0, release], |row| row.get(0))?
        .collect::<Result<_, _>>()?)
}

/// Return the entry launching under `under`'s claim to the queue, or hold
/// it where `refused` counts and brings its count to `bound`, writing the
/// counted refusal's row keyed by that command; and say which, with the
/// count.
fn reclaim_in(
    tx: &Transaction<'_>,
    under: Under<'_>,
    refused: Option<StartRefusal>,
    bound: NonZeroU32,
) -> Result<Disposal, StoreError> {
    let Under {
        claim,
        generation,
        reason,
    } = under;
    taken_by(tx, claim, launching_under(tx, claim)?, generation)?;
    // No reclaim ends a claim whose run exists (decision 0095 ruling 3).
    if let Some(run) = carried(tx, claim)? {
        let entry = claim.entry;
        return Err(QueueRefusal::RunTaken { run, entry }.into());
    }
    let prior = counted(tx, claim.entry)?.len() as u32;
    dispose_refusal(tx, claim.entry, prior, refused, bound, |tx, step| {
        journal(tx, claim.entry, step, generation, reason)
    })
}

pub(super) fn dispose_refusal(
    tx: &Transaction<'_>,
    entry: EntryId,
    prior: u32,
    refused: Option<StartRefusal>,
    bound: NonZeroU32,
    record_step: impl FnOnce(&Transaction<'_>, Step) -> Result<i64, StoreError>,
) -> Result<Disposal, StoreError> {
    let count = prior + u32::from(refused.is_some());
    let (disposal, standing, step) = match refused {
        Some(refusal) if count >= bound.get() => {
            (Disposal::Held(refusal, count), Standing::Held, Step::Hold)
        }
        _ => (Disposal::Reclaimed(count), Standing::Queued, Step::Reclaim),
    };
    set_standing(tx, entry, standing)?;
    let seq = record_step(tx, step)?;
    if let Some(refusal) = refused {
        tx.execute(
            "INSERT INTO queue_refusals (seq, entry_id, refusal) VALUES (?1, ?2, ?3)",
            params![seq, entry.0, refusal.word()],
        )?;
    }
    Ok(disposal)
}

/// What a dispatcher left unsettled (decision 0095 ruling 3): each entry
/// left launching, under its standing claim, with the run whose manifest
/// carries that claim, if any; and each entry linked with no `spawn` row,
/// under its claim, with its run.
type Unsettled = (Vec<(Claim, Option<String>)>, Vec<(Claim, String)>);

/// Each entry in state `?1` with no command `?2`, under its latest claim,
/// with its run, by entry. [`standing_row`] reads a row.
pub(super) const STANDING: &str = "SELECT e.entry_id, c.seq, e.run_id FROM queue_entries e
        JOIN queue_claims c ON c.seq = (SELECT MAX(seq) FROM queue_claims WHERE entry_id = e.entry_id)
        WHERE e.state = ?1
        AND NOT EXISTS (SELECT 1 FROM queue_commands WHERE entry_id = e.entry_id AND command = ?2)
        ORDER BY e.entry_id";

pub(super) fn standing_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<(Claim, Option<String>)> {
    let (entry, seq) = (EntryId(row.get(0)?), row.get(1)?);
    Ok((Claim { entry, seq }, row.get(2)?))
}

fn unsettled_in<R>(
    tx: &Transaction<'_>,
    generation: Generation,
    judge: &mut impl FnMut(Option<Uuid>) -> Result<(), R>,
) -> Result<Result<Unsettled, R>, StoreError> {
    if let Err(refused) = judge(journal_id(tx)?) {
        return Ok(Err(refused));
    }
    latest(tx, generation)?;
    let words = params![Standing::Launching.word(), Step::Spawn.word()];
    let standing: Vec<(Claim, Option<String>)> =
        (tx.prepare(STANDING)?.query_map(words, standing_row)?).collect::<Result<_, _>>()?;
    let (mut launching, mut linked) = (Vec::new(), Vec::new());
    for (claim, run) in standing {
        match run {
            Some(run) => linked.push((claim, run)),
            None => launching.push((claim, carried(tx, claim)?)),
        }
    }
    Ok(Ok((launching, linked)))
}

impl Store {
    /// The highest rowid of the events table, `0` for none: what an
    /// admission pass reads before it counts the runs running, so that its
    /// claim re-reads each run with an event past it. Events are never
    /// updated or deleted, so it only rises.
    pub fn high_water(&self) -> Result<i64, StoreError> {
        patiently("high_water", self.patience, &self.path, || {
            let query = "SELECT COALESCE(MAX(rowid), 0) FROM events";
            Ok(self.conn.query_row(query, [], |row| row.get(0))?)
        })
    }

    /// The id the journal this store's connection holds names itself by,
    /// read with SQL on that connection and never through the filesystem,
    /// so no path, symlink or file renamed since bears on it. `None` for
    /// a journal not yet named, which only a read-only open sees, or one
    /// whose id does not read as one.
    pub fn journal(&self) -> Result<Option<Uuid>, StoreError> {
        patiently("journal", self.patience, &self.path, || {
            journal_id(&self.conn)
        })
    }

    /// Claim `entry`, as a pass read it, for the dispatcher of
    /// `generation`: it stands `launching`, in its place, under the
    /// [`Claim`] returned, and the claim records `digest`, the manifest
    /// digest of the bundle the pass admitted (decision 0095 ruling 7).
    /// Refused, writing nothing, unless the entry is queued under the pin
    /// and the latch the pass read and no other entry is launching; and
    /// `judge` is handed, inside the claim's transaction, the journal's own
    /// id as [`Store::journal`] reads it, each of the entry's waits with
    /// what its awaited entry has come to, each run with an event past
    /// `high_water`, the one the pass read before its census, by id with
    /// its events and manifest, and every cool-down row in force at
    /// `claiming.now` ([`ClaimFacts`]); its refusal is returned as the
    /// claim's, with nothing written.
    ///
    /// The cool-down rows are read inside this transaction, so a row a
    /// peer recorded between the pass's read and this claim reaches the
    /// judge (decision 0103 ruling 2(a), slice 4d1). `now` is the pass's
    /// instant, an argument as decision 0071 ruling 1 asks.
    pub fn queue_claim_with<R>(
        &mut self,
        claiming: &Claiming<'_>,
        reason: &str,
        mut judge: impl FnMut(ClaimFacts<'_>) -> Result<(), R>,
    ) -> Result<Result<Claim, R>, StoreError> {
        let conn = &mut self.conn;
        patiently("queue_claim", self.patience, &self.path, || {
            in_step(conn, |tx| claim_in(tx, claiming, reason, &mut judge))
        })
    }

    /// Link the entry launching under `claim`, taken by `generation`, to
    /// `run`, the run its start wrote, journaling the `link`: the entry
    /// leaves the queue's order, and neither its run nor the run's entry
    /// can be rewritten after.
    pub fn queue_link(
        &mut self,
        claim: Claim,
        generation: Generation,
        run: &str,
        reason: &str,
    ) -> Result<(), StoreError> {
        let under = Under {
            claim,
            generation,
            reason,
        };
        let conn = &mut self.conn;
        patiently("queue_link", self.patience, &self.path, || {
            in_step(conn, |tx| link_in(tx, under, run))
        })
    }

    /// Journal the `spawn` of the run `claim`, taken by `generation`, was
    /// linked to, before its driver starts: once, so no run is spawned
    /// twice.
    pub fn queue_spawn(
        &mut self,
        claim: Claim,
        generation: Generation,
        reason: &str,
    ) -> Result<(), StoreError> {
        let under = Under {
            claim,
            generation,
            reason,
        };
        let conn = &mut self.conn;
        patiently("queue_spawn", self.patience, &self.path, || {
            in_step(conn, |tx| spawn_in(tx, under))
        })
    }

    /// Return the entry launching under `claim`, taken by `generation`, to
    /// the queue, in its place, journaling the `reclaim`: for a start that
    /// wrote no run. Its next claim is a new one. A start its admission
    /// `refused` is counted against the entry by a `queue_refusals` row
    /// keyed by the command that disposes of it; a digest refusal or a
    /// `Contended` start passes `None` and is not. Says the [`Disposal`],
    /// with the entry's count since its latest `release`, this refusal
    /// included, read in the same transaction. A counted refusal that
    /// brings the count to `bound`, the journal's bound as the pass read it
    /// at its start, holds the entry instead, by the dispatcher's `hold`,
    /// for the operator to release.
    pub fn queue_reclaim(
        &mut self,
        claim: Claim,
        generation: Generation,
        refused: Option<StartRefusal>,
        bound: NonZeroU32,
        reason: &str,
    ) -> Result<Disposal, StoreError> {
        let under = Under {
            claim,
            generation,
            reason,
        };
        let conn = &mut self.conn;
        patiently("queue_reclaim", self.patience, &self.path, || {
            in_step(conn, |tx| reclaim_in(tx, under, refused, bound))
        })
    }

    /// What the journal's dispatchers left unsettled, for the dispatcher
    /// of `generation` to reconcile before its pass (decision 0095 ruling
    /// 3): each entry left launching, under its standing claim, with the
    /// run whose manifest carries that claim, if any, by one query over
    /// `runs.manifest`; and each entry linked with no `spawn` row, under
    /// its claim, with its run. An entry with a `spawn` row is settled.
    /// `judge` is handed first, inside the query's transaction and before
    /// anything of the queue is read, the id the journal names itself by,
    /// as [`Store::journal`] reads it: its refusal is returned as the
    /// query's, with nothing read past it. Refused unless `generation` is
    /// the journal's latest holder, and where two runs carry one claim. A
    /// link, a spawn or a reclaim of a claim an older generation took is
    /// that latest holder's to take, a link only to the run that carries
    /// it.
    pub fn queue_unsettled_with<R>(
        &mut self,
        generation: Generation,
        mut judge: impl FnMut(Option<Uuid>) -> Result<(), R>,
    ) -> Result<Result<Unsettled, R>, StoreError> {
        let conn = &mut self.conn;
        patiently("queue_unsettled", self.patience, &self.path, || {
            in_step(conn, |tx| unsettled_in(tx, generation, &mut judge))
        })
    }
}

#[cfg(test)]
mod tests;
