//! A probe's hold on its route (fix round 0106b1r4, F1; the operator's
//! ruling of 2026-11-18, amending decision 0103 ruling 2): one version 7
//! `probe_holds` row, written once the probe is reserved and before it is
//! dispatched, that the pass
//! and the claim read as a cool-down through the one in-force read
//! ([`super::in_force`]) while it is unended. A refusal's renewed round
//! ends it in the transaction that writes the round; an answer, or the
//! settlement of the probe's process tree, ends it by its row (fix round
//! 0106b1r10, H1). Nothing else does (fix round 0106b1r12, S1): no stored
//! end, margin, clock or run lock is read to end it, so a hold no
//! settlement ended stands through any journal name, a crash, and a lock
//! missing, free or replaced. Its stored end is kept as a readout only.

use rusqlite::{params, Connection, OptionalExtension};
use time::OffsetDateTime;

use super::aggregate_bound;
use super::{aggregate, time_of, Cooldown, CooldownAggregate, LAST_SECOND};
use crate::queue::judged::{holds_v7, Backend, BoundBackend};
use crate::queue::lift::{answer_probe_in, start_probe_in};
use crate::queue::storage::{cool_downs_stored, cool_downs_writable, Stored};
use crate::queue::{ProbePairMismatch, QueueRefusal, UnsettledHold, UnwrittenHold};
use crate::{
    chain, patiently, CooldownAppend, Landed, LiftGrant, LiftId, ProbeAnswerId, ProbeStart,
    ProbeStartId, Store, StoreError,
};

/// The hold one probe takes on its route before it is dispatched: the run,
/// waiting effect, site and round it probes for, the probe's own attempt,
/// the provider and route it asks, and the deadline its own spawn runs under.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeHold<'a> {
    pub run_id: &'a str,
    /// The waiting effect this probe asks for (decision 0106 ruling 3,
    /// slice 0106c2), recorded on its `provider_lift_probes` `'start'` row.
    pub effect_id: &'a str,
    /// The probe's own attempt: the driver instance that holds the route,
    /// so a later drive of the same run never ends or adopts an earlier
    /// instance's hold (fix round 0106b1r12, S3).
    pub attempt_id: &'a str,
    /// The invocation-site tag, `''` for an inline seat.
    pub site: &'a str,
    /// The wait's round (`ProviderWait::rounds`), recorded on the probe's
    /// `'start'` row (decision 0106 ruling 3, slice 0106c2).
    pub rounds: u64,
    pub provider: &'a str,
    pub route: &'a str,
    /// The probe's deadline, which the hold's row shows as its end, kept
    /// to the first whole second after it: a readout only, which no gate
    /// reads to end the hold (fix round 0106b1r12, S1).
    pub deadline: OffsetDateTime,
}

/// A written hold, by its row: what a renewed round or an unanswered end
/// closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProbeHoldId(i64);

#[cfg(test)]
impl ProbeHoldId {
    pub(crate) fn raw(self) -> i64 {
        self.0
    }

    pub(crate) fn for_test(seq: i64) -> Self {
        Self(seq)
    }
}

/// A written probe hold and its `provider_lift_probes` `'start'` row,
/// committed in one `Immediate` transaction (decision 0106 ruling 3,
/// slice 0106c2). Only [`Store::hold_probe`] and [`Store::hold_lifted_probe`]
/// construct one. An answered probe
/// ends both together through [`Store::answer_probe_hold`]; every other end
/// passes only [`Self::hold`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HeldProbe {
    hold: ProbeHoldId,
    start: ProbeStartId,
}

impl HeldProbe {
    /// The written hold's row id, passed to a renewed round or an unanswered
    /// hold end.
    pub fn hold(&self) -> ProbeHoldId {
        self.hold
    }

    /// The written `'start'` row's id, read by store-internal tests.
    #[cfg(test)]
    pub(crate) fn start(&self) -> ProbeStartId {
        self.start
    }

    /// Build an arbitrary `(hold, start)` pair for store-internal pairing tests.
    #[cfg(test)]
    pub(crate) fn for_test(hold: ProbeHoldId, start: ProbeStartId) -> Self {
        Self { hold, start }
    }
}

/// The first whole second strictly after `deadline`, never before it (fix
/// round 0106b1r6, D1). `None` where that second is past [`LAST_SECOND`]:
/// it is never clamped there, which would show the hold ending before its
/// probe's deadline (fix round 0106b1r9, E2).
fn after_second(deadline: OffsetDateTime) -> Option<i64> {
    let end = deadline.unix_timestamp() + 1;
    (end <= LAST_SECOND).then_some(end)
}

/// A hold that stands, as SQL: the one predicate every read and every end
/// of a hold selects by, at the storage edge, so a pass and a claim read
/// only the standing rows and never materialize the history (fix round
/// 0106b1r12, S1, and its return). Only the ended stamp decides, which its
/// answer, its renewed round's commit, or the settlement of its probe's
/// process tree writes, by the engine or by an operator; its stored end,
/// any clock and any lock state are never read.
macro_rules! standing_hold {
    () => {
        "ended_at IS NULL"
    };
}

/// One `probe_holds` row as the in-force read selects it.
struct HoldRow {
    seq: i64,
    run_id: String,
    attempt_id: String,
    site: String,
    provider: String,
    route: String,
    deadline: i64,
    recorded: i64,
}

impl HoldRow {
    /// The row as the in-force read joins it: its stored end is its end, a
    /// readout, and its words name the probing run, the attempt holding it
    /// and the evidence that alone ends it.
    fn cooldown(self) -> Result<Cooldown, StoreError> {
        Ok(Cooldown {
            until_at: time_of(self.deadline, self.seq)?,
            reason: format!(
                "a cool-down probe of run {} (attempt {}) holds the route until it answers, its \
                 renewed cool-down commits, or its process tree is settled",
                self.run_id, self.attempt_id
            ),
            site: self.site,
            provider: self.provider,
            route: self.route,
            retry_after_seconds: None,
            // A hold is no round of any episode.
            rounds: 0,
            recorded_at: time_of(self.recorded, self.seq)?,
            probe: true,
        })
    }
}

/// The standing holds' select: only the rows [`standing_hold`] names, read
/// through version 7's partial index over them.
pub(super) const STANDING: &str = concat!(
    "SELECT seq, run_id, attempt_id, site, provider, route, deadline_at, recorded_at
     FROM probe_holds WHERE ",
    standing_hold!(),
    " ORDER BY seq"
);

/// Every hold standing, as the rows the in-force read joins: each row
/// [`standing_hold`] selects, whatever the time, and no other. A queue that
/// holds no version 7 table holds no hold.
pub(super) fn standing(conn: &Connection) -> Result<Vec<Cooldown>, StoreError> {
    let mut statement = conn.prepare(STANDING)?;
    let raw = statement.query_map([], |row| {
        Ok(HoldRow {
            seq: row.get(0)?,
            run_id: row.get(1)?,
            attempt_id: row.get(2)?,
            site: row.get(3)?,
            provider: row.get(4)?,
            route: row.get(5)?,
            deadline: row.get(6)?,
            recorded: row.get(7)?,
        })
    })?;
    let rows = raw.collect::<Result<Vec<_>, _>>()?;
    rows.into_iter().map(HoldRow::cooldown).collect()
}

/// End the hold `id` at `at`, if it still stands, inside the caller's
/// transaction: a hold ends once, and one already ended, or absent, is left
/// as it was. `None` names no hold: a NULL seq matches no row, so no branch
/// decides it. Whatever the update reports, the hold is read again in the
/// same transaction, and one still standing refuses
/// ([`QueueRefusal::ProbeHoldUnended`]), so an end the table did not write
/// is never reported as written, and the caller's transaction, a renewed
/// round's included, rolls back whole (fix round 0106b1r13, M2).
pub(super) fn ended(conn: &Connection, id: Option<ProbeHoldId>, at: i64) -> Result<(), StoreError> {
    const END_HOLD: &str = concat!(
        "UPDATE probe_holds SET ended_at = ?2 WHERE seq = ?1 AND ",
        standing_hold!()
    );
    let seq = id.map(|id| id.0);
    conn.execute(END_HOLD, params![seq, at])?;
    let standing: Option<(String, String)> = conn
        .query_row(
            concat!(
                "SELECT run_id, attempt_id FROM probe_holds WHERE seq = ?1 AND ",
                standing_hold!()
            ),
            [seq],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    standing.map_or(Ok(()), |(run_id, attempt_id)| {
        let unended = UnsettledHold { run_id, attempt_id };
        Err(QueueRefusal::ProbeHoldUnended(Box::new(unended)).into())
    })
}

/// Refused where a hold of the run `run_id` naming one of `attempts` still
/// stands after its settlement's updates: the first such attempt, by name.
fn unsettled(conn: &Connection, run_id: &str, attempts: &[String]) -> Result<(), StoreError> {
    const COUNT_STANDING: &str = concat!(
        "SELECT COUNT(*) FROM probe_holds WHERE run_id = ?1 AND attempt_id = ?2 AND ",
        standing_hold!()
    );
    for attempt in attempts {
        let standing: i64 = conn.query_row(COUNT_STANDING, [run_id, attempt], |row| row.get(0))?;
        if standing > 0 {
            let unsettled = UnsettledHold {
                run_id: run_id.to_string(),
                attempt_id: attempt.clone(),
            };
            return Err(QueueRefusal::ProbeHoldUnsettled(Box::new(unsettled)).into());
        }
    }
    Ok(())
}

/// Write `hold`'s `probe_holds` row and its `provider_lift_probes` `'start'`
/// row inside `hold_probe`'s `Immediate` transaction (decision 0106 ruling 3,
/// slice 0106c2): both commit together, or a refusal rolls the hold back.
fn insert_hold_and_start(
    target: BoundBackend<'_>,
    hold: &ProbeHold<'_>,
    lift: Option<LiftId>,
    now: OffsetDateTime,
    ends: i64,
    unwritten: &impl Fn() -> UnwrittenHold,
) -> Result<HeldProbe, StoreError> {
    let tx = target.conn();
    // The hold's id is the row this INSERT returns, never the
    // connection's last rowid, which an ignored insert leaves at an
    // earlier row's (fix round 0106b1r6, D2).
    let written = tx
        .query_row(
            "INSERT INTO probe_holds
                (run_id, attempt_id, site, provider, route, recorded_at, deadline_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             RETURNING seq",
            params![
                hold.run_id,
                hold.attempt_id,
                hold.site,
                hold.provider,
                hold.route,
                now.unix_timestamp(),
                ends,
            ],
            |row| row.get(0),
        )
        .optional()?;
    let Some(seq) = written else {
        return Err(QueueRefusal::ProbeHoldUnwritten(Box::new(unwritten())).into());
    };
    let start = ProbeStart {
        probe: hold.attempt_id,
        lift,
        run_id: hold.run_id,
        effect_id: hold.effect_id,
        site: hold.site,
        rounds: hold.rounds,
        provider: hold.provider,
        route: hold.route,
    };
    let started = start_probe_in(target, &start, now)?;
    Ok(HeldProbe {
        hold: ProbeHoldId(seq),
        start: started.id,
    })
}

/// The probe-identity columns of a `probe_holds` row checked before answering.
struct HoldPair {
    run_id: String,
    attempt_id: String,
    site: String,
    provider: String,
    route: String,
}

/// The probe-identity columns of a `provider_lift_probes` `'start'` row checked
/// before answering.
struct StartPair {
    probe: String,
    lift: Option<i64>,
    grant_probe: Option<String>,
    run_id: String,
    site: String,
    provider: String,
    route: String,
}

fn read_hold_pair(tx: &Connection, hold: ProbeHoldId) -> Result<Option<HoldPair>, StoreError> {
    Ok(tx
        .query_row(
            "SELECT run_id, attempt_id, site, provider, route FROM probe_holds WHERE seq = ?1",
            [hold.0],
            |row| {
                Ok(HoldPair {
                    run_id: row.get(0)?,
                    attempt_id: row.get(1)?,
                    site: row.get(2)?,
                    provider: row.get(3)?,
                    route: row.get(4)?,
                })
            },
        )
        .optional()?)
}

fn read_start_pair(tx: &Connection, start: ProbeStartId) -> Result<Option<StartPair>, StoreError> {
    Ok(tx
        .query_row(
            "SELECT p.probe, p.lift, g.probe, p.run_id, p.site, p.provider, p.route
             FROM provider_lift_probes p
             LEFT JOIN provider_lifts g ON g.seq = p.lift
             WHERE p.seq = ?1 AND p.kind = 'start'",
            [start.0],
            |row| {
                Ok(StartPair {
                    probe: row.get(0)?,
                    lift: row.get(1)?,
                    grant_probe: row.get(2)?,
                    run_id: row.get(3)?,
                    site: row.get(4)?,
                    provider: row.get(5)?,
                    route: row.get(6)?,
                })
            },
        )
        .optional()?)
}

fn first_pair_mismatch(hold: &HoldPair, start: &StartPair) -> Option<ProbePairMismatch> {
    // An unlifted start carries `lift IS NULL` and `probe = attempt_id`; a
    // lifted start (decision 0106 ruling 3, slice 0106c3a) carries its
    // grant's id and `probe = grant.probe = hold.attempt_id`.
    let (identity_differs, identity_kind) = match start.lift {
        Some(_) => (
            start.grant_probe.as_deref() != Some(start.probe.as_str())
                || hold.attempt_id != start.probe,
            ProbePairMismatch::Lift,
        ),
        None => (hold.attempt_id != start.probe, ProbePairMismatch::Attempt),
    };
    [
        (hold.run_id != start.run_id, ProbePairMismatch::RunId),
        (hold.site != start.site, ProbePairMismatch::Site),
        (hold.provider != start.provider, ProbePairMismatch::Provider),
        (hold.route != start.route, ProbePairMismatch::Route),
        (identity_differs, identity_kind),
    ]
    .into_iter()
    .find_map(|(differs, mismatch)| differs.then_some(mismatch))
}

fn unpaired(held: HeldProbe, mismatch: ProbePairMismatch) -> StoreError {
    QueueRefusal::ProbeStartUnpaired {
        hold_seq: held.hold.0,
        start_seq: held.start.0,
        mismatch,
    }
    .into()
}

/// Check inside `answer_probe_hold`'s `Immediate` transaction, before any
/// write, that `held.hold` and `held.start` belong to the same probe.
fn verify_probe_pair(tx: &Connection, held: HeldProbe) -> Result<(), StoreError> {
    let hold =
        read_hold_pair(tx, held.hold)?.ok_or_else(|| unpaired(held, ProbePairMismatch::Hold))?;
    let start =
        read_start_pair(tx, held.start)?.ok_or_else(|| unpaired(held, ProbePairMismatch::Start))?;
    if let Some(mismatch) = first_pair_mismatch(&hold, &start) {
        return Err(unpaired(held, mismatch));
    }
    Ok(())
}

/// Verify `held`'s pairing, record its `'answer'` row, and end its hold inside
/// `answer_probe_hold`'s `Immediate` transaction.
fn answer_held_in(
    target: BoundBackend<'_>,
    held: HeldProbe,
    now: OffsetDateTime,
) -> Result<ProbeAnswerId, StoreError> {
    let tx = target.conn();
    verify_probe_pair(tx, held)?;
    let answer = answer_probe_in(target, held.start, now)?;
    ended(tx, Some(held.hold), now.unix_timestamp())?;
    Ok(answer)
}

impl Store {
    /// Write `hold` at `now`, before its probe is reserved, in its own
    /// `Immediate` transaction: the id is the evidence of the write, and
    /// every other end refuses by name, so the engine parks rather than
    /// probing an unheld route. A queue older than version 8 or a newer
    /// binary's (`cool_downs_writable`) refuses
    /// ([`QueueRefusal::ProbeHoldUnstorable`]; fix round 0106b1r9, E3). An
    /// insert the table took without writing its row, as a trigger that
    /// ignores it leaves it, refuses
    /// ([`QueueRefusal::ProbeHoldUnwritten`]), so no probe runs on a hold
    /// believed written (fix round 0106b1r6, D2). A hold whose end cannot
    /// be stored strictly after its deadline refuses before any write
    /// ([`QueueRefusal::ProbeHoldUnending`]; fix round 0106b1r9, E2). A
    /// route another standing hold or an unexpired cool-down holds at `now`,
    /// as [`Store::cooldown`] reads it, refuses in the same transaction
    /// ([`QueueRefusal::ProbeHoldContended`]; fix round 0106b1r13, H2).
    ///
    /// After the contention check and the `probe_holds` insert, the same
    /// transaction writes the probe's version 8 `provider_lift_probes`
    /// `'start'` row
    /// (`probe = hold.attempt_id`, `lift = None`, `cleared_through_seq` from
    /// the judged highest `provider_cooldowns.seq`) and returns both ids in
    /// [`HeldProbe`] (decision 0106 ruling 3, slice 0106c2). Any start
    /// refusal ([`QueueRefusal::ProbeAlreadyStarted`],
    /// [`QueueRefusal::LiftUnstorable`], or a judged-schema refusal) rolls
    /// the hold back so neither row commits.
    pub fn hold_probe(
        &mut self,
        hold: &ProbeHold<'_>,
        now: OffsetDateTime,
    ) -> Result<HeldProbe, StoreError> {
        self.hold_probe_with("hold_probe", hold, None, now)
    }

    /// Write `hold` and consume `grant` at `now` in one `Immediate`
    /// transaction (decision 0106 ruling 3, slice 0106c3a; operator lift-point
    /// ruling of 2026-11-27): refused by another standing probe hold
    /// ([`QueueRefusal::ProbeHoldContended`]), and admitted over every
    /// ordinary cool-down row standing in the same transaction's snapshot.
    /// `hold.attempt_id` is `grant.probe`; `start_probe_in` verifies the grant
    /// against the start (`LiftGrantMismatch`) and enforces one consumption
    /// per grant (`LiftAlreadyConsumed`).
    pub fn hold_lifted_probe(
        &mut self,
        hold: &ProbeHold<'_>,
        grant: &LiftGrant,
        now: OffsetDateTime,
    ) -> Result<HeldProbe, StoreError> {
        self.hold_probe_with("hold_lifted_probe", hold, Some(grant), now)
    }

    fn hold_probe_with(
        &mut self,
        op: &'static str,
        hold: &ProbeHold<'_>,
        lift: Option<&LiftGrant>,
        now: OffsetDateTime,
    ) -> Result<HeldProbe, StoreError> {
        patiently(op, self.patience, &self.path, || {
            hold_probe_journal(&self.conn, hold, lift, now)
        })
    }

    /// Journal `event`, a retry's `effect/started`, only where none of
    /// `routes`, each a provider and route its waits cooled, stands at
    /// `now`: every route is read through the in-force read the gates and
    /// [`Store::hold_probe`] read, in the `Immediate` transaction that
    /// appends the event, so the start's one decision covers all its routes
    /// in one snapshot and is serialized with every hold's write. A hold
    /// that commits first refuses the start
    /// ([`QueueRefusal::StartHeld`]), writing nothing; a start that commits
    /// first was admitted before that hold existed, and its launch follows
    /// the event this wrote (fix round 0106b1r14, R1).
    pub fn append_clear(
        &mut self,
        event: CooldownAppend<'_>,
        routes: &[(&str, &str)],
        now: OffsetDateTime,
    ) -> Result<Landed, StoreError> {
        let at = now.unix_timestamp();
        let clear = |tx: &Connection| {
            let Some(stored) = cool_downs_stored(tx)? else {
                return Ok(());
            };
            for (provider, route) in routes {
                if aggregate(tx, provider, route, at, stored, Backend::JOURNAL)?.is_some() {
                    let held = UnwrittenHold {
                        run_id: event.run_id.to_string(),
                        provider: provider.to_string(),
                        route: route.to_string(),
                    };
                    return Err(QueueRefusal::StartHeld(Box::new(held)).into());
                }
            }
            Ok(())
        };
        let (conn, carried) = (&mut self.conn, self.carried.get_mut().as_ref());
        let (landed, settled) = patiently("append", self.patience, &self.path, || {
            chain::append_once((conn, carried), &event, &[], &clear)
        })?;
        self.settle((event.run_id, 1), settled);
        Ok(landed)
    }

    /// End, at `now`, every hold standing for one of `attempts` of the run
    /// `run_id`: the attempts a settlement proved, whose probes' process
    /// trees are therefore over (fix round 0106b1r12, S2). The restarted
    /// engine's reaper and the operator's settle record are its callers; a
    /// hold naming any other attempt, of this run or another, is left as
    /// it stands. A queue that holds no version 7 table holds no hold. An
    /// end the table took without writing it, so that a hold of a settled
    /// attempt still stands once the updates ran, refuses
    /// ([`QueueRefusal::ProbeHoldUnsettled`]) and writes none of them: a
    /// settlement is never reported as applied while its hold stands.
    pub fn settle_probe_holds(
        &mut self,
        run_id: &str,
        attempts: &[String],
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        patiently("settle_probe_holds", self.patience, &self.path, || {
            settle_probe_holds_conn(&self.conn, run_id, attempts, now)
        })
    }

    /// End `held`'s probe hold and record its `'answer'` row at `now` in one
    /// `Immediate` transaction (decision 0106 ruling 3, slice 0106c2): both
    /// commit together or neither does. Before any write, the transaction
    /// checks that `held`'s hold row and `'start'` row belong to the same
    /// probe, refusing an unpaired pair with
    /// [`QueueRefusal::ProbeStartUnpaired`] (fix round 0106c2r1, S2). A
    /// refused answer leaves the hold standing, and a hold the table left
    /// standing refuses ([`QueueRefusal::ProbeHoldUnended`]) and rolls the
    /// answer back with it.
    pub fn answer_probe_hold(
        &mut self,
        held: HeldProbe,
        now: OffsetDateTime,
    ) -> Result<ProbeAnswerId, StoreError> {
        patiently("answer_probe_hold", self.patience, &self.path, || {
            let tx = self
                .conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            let answer = answer_held_in(BoundBackend::journal(&tx, Backend::JOURNAL), held, now)?;
            tx.commit()?;
            Ok(answer)
        })
    }

    /// End the hold `id` at `now` without writing an answer: used for every
    /// unanswered probe end whose process tree is settled. Only the hold the
    /// probe wrote is touched, and `None`, a probe on a queue that took no
    /// hold, touches none. The end and its check are one `Immediate`
    /// transaction: a hold the update left standing refuses
    /// ([`QueueRefusal::ProbeHoldUnended`]) and stands (fix round
    /// 0106b1r13, M2).
    pub fn end_probe_hold(
        &mut self,
        id: Option<ProbeHoldId>,
        now: OffsetDateTime,
    ) -> Result<(), StoreError> {
        patiently("end_probe_hold", self.patience, &self.path, || {
            let tx = self
                .conn
                .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
            ended(&tx, id, now.unix_timestamp())?;
            tx.commit()?;
            Ok(())
        })
    }
}

fn hold_probe_tx(
    tx: &rusqlite::Transaction<'_>,
    target: BoundBackend<'_>,
    hold: &ProbeHold<'_>,
    lift: Option<&LiftGrant>,
    now: OffsetDateTime,
) -> Result<HeldProbe, StoreError> {
    let unwritten = || UnwrittenHold {
        run_id: hold.run_id.to_string(),
        provider: hold.provider.to_string(),
        route: hold.route.to_string(),
    };
    let Some(ends) = after_second(hold.deadline) else {
        return Err(QueueRefusal::ProbeHoldUnending(Box::new(unwritten())).into());
    };
    if !cool_downs_writable(tx)? {
        return Err(QueueRefusal::ProbeHoldUnstorable(Box::new(unwritten())).into());
    }
    let at = now.unix_timestamp();
    let standing = aggregate_bound(target, hold.provider, hold.route, at, Stored::V8)?;
    let contended = match lift {
        Some(_) => matches!(standing, Some(CooldownAggregate::Held { .. })),
        None => standing.is_some(),
    };
    if contended {
        return Err(QueueRefusal::ProbeHoldContended(Box::new(unwritten())).into());
    }
    let lift_id = lift.map(|grant| grant.id);
    insert_hold_and_start(target, hold, lift_id, now, ends, &unwritten)
}

pub(crate) fn hold_probe_journal(
    conn: &Connection,
    hold: &ProbeHold<'_>,
    lift: Option<&LiftGrant>,
    now: OffsetDateTime,
) -> Result<HeldProbe, StoreError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let held = hold_probe_tx(
        &tx,
        BoundBackend::journal(&tx, Backend::JOURNAL),
        hold,
        lift,
        now,
    )?;
    tx.commit()?;
    Ok(held)
}

pub(crate) fn hold_probe_coordination(
    store: &crate::ports::SqliteCoordinationStore,
    hold: &ProbeHold<'_>,
    lift: Option<&LiftGrant>,
    now: OffsetDateTime,
) -> Result<HeldProbe, StoreError> {
    let conn = store.conn();
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let held = hold_probe_tx(&tx, BoundBackend::coordination_tx(&tx), hold, lift, now)?;
    tx.commit()?;
    Ok(held)
}

fn end_probe_tx(
    target: BoundBackend<'_>,
    held: Option<HeldProbe>,
    answered: bool,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    match (held, answered) {
        (Some(held), true) => {
            let _ = answer_held_in(target, held, now)?;
        }
        (held, _) => ended(target.conn(), held.map(|h| h.hold()), now.unix_timestamp())?,
    }
    Ok(())
}

pub(crate) fn end_probe_journal(
    conn: &Connection,
    held: Option<HeldProbe>,
    answered: bool,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let target = BoundBackend::journal(&tx, Backend::JOURNAL);
    end_probe_tx(target, held, answered, now)?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn end_probe_coordination(
    store: &crate::ports::SqliteCoordinationStore,
    held: Option<HeldProbe>,
    answered: bool,
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    let conn = store.conn();
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    end_probe_tx(BoundBackend::coordination_tx(&tx), held, answered, now)?;
    tx.commit()?;
    Ok(())
}

/// Read standing holds under one SQLite snapshot, with no writes.
pub(crate) fn check_probe_holds_conn(
    conn: &Connection,
    run_id: &str,
    attempts: &[String],
) -> Result<(), StoreError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Deferred)?;
    if cool_downs_stored(&tx)?.is_some_and(holds_v7) {
        unsettled(&tx, run_id, attempts)?;
    }
    tx.commit()?;
    Ok(())
}

pub(crate) fn settle_probe_holds_conn(
    conn: &Connection,
    run_id: &str,
    attempts: &[String],
    now: OffsetDateTime,
) -> Result<(), StoreError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    if cool_downs_writable(&tx)? {
        for attempt in attempts {
            tx.execute(
                concat!(
                    "UPDATE probe_holds SET ended_at = ?3
                     WHERE run_id = ?1 AND attempt_id = ?2 AND ",
                    standing_hold!()
                ),
                params![run_id, attempt, now.unix_timestamp()],
            )?;
        }
        unsettled(&tx, run_id, attempts)?;
    }
    tx.commit()?;
    Ok(())
}

fn append_clear_fenced_tx(
    tx: &rusqlite::Transaction<'_>,
    target: BoundBackend<'_>,
    (run_id, routes, now): (&str, &[(&str, &str)], OffsetDateTime),
    append: crate::ports::ClearAppend<'_>,
) -> Result<brokkr_core::EventEnvelope, StoreError> {
    let at = now.unix_timestamp();
    if let Some(stored) = cool_downs_stored(tx)? {
        for (provider, route) in routes {
            if aggregate_bound(target, provider, route, at, stored)?.is_some() {
                return Err(start_held(run_id, provider, route));
            }
        }
    }
    append()
}

fn start_held(run_id: &str, provider: &str, route: &str) -> StoreError {
    QueueRefusal::StartHeld(Box::new(UnwrittenHold {
        run_id: run_id.to_string(),
        provider: provider.to_string(),
        route: route.to_string(),
    }))
    .into()
}

/// Outcome of re-syncing pending peer cooldown markers inside
/// [`append_clear_fenced_conn`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PendingSync {
    pub(crate) inserted: u64,
    /// Whether any resolved peer cooldown rows or cleared markers were written.
    pub(crate) wrote: bool,
    /// Whether at least one peer still has an un-appended wait marker
    /// (`head_seq < target_seq`), which must fail closed against admitting a
    /// concurrent route-fenced `effect/started`.
    pub(crate) unresolved: bool,
}

pub(crate) fn append_clear_fenced_conn(
    conn: &Connection,
    is_journal: bool,
    (run_id, routes, now): (&str, &[(&str, &str)], OffsetDateTime),
    sync_pending: &mut dyn FnMut(&rusqlite::Transaction<'_>) -> Result<PendingSync, StoreError>,
    append: crate::ports::ClearAppend<'_>,
) -> Result<brokkr_core::EventEnvelope, StoreError> {
    let tx = rusqlite::Transaction::new_unchecked(conn, rusqlite::TransactionBehavior::Immediate)?;
    let synced = sync_pending(&tx)?;
    if synced.unresolved {
        if let Some((provider, route)) = routes.first() {
            if synced.wrote {
                tx.commit()?;
            }
            return Err(start_held(run_id, provider, route));
        }
    }
    let target = if is_journal {
        BoundBackend::journal(&tx, Backend::JOURNAL)
    } else {
        BoundBackend::coordination_tx(&tx)
    };
    match append_clear_fenced_tx(&tx, target, (run_id, routes, now), append) {
        Ok(env) => {
            tx.commit()?;
            Ok(env)
        }
        Err(err) => {
            if synced.wrote && matches!(err, StoreError::Queue(QueueRefusal::StartHeld(_))) {
                tx.commit()?;
            }
            Err(err)
        }
    }
}
