//! Typed `ValueRef` decoder and Rust-side clearing cut-offs for
//! `provider_lift_probes` rows (decision 0106 ruling 3, slice 0106c1).
//!
//! Single-row NOT NULL, CHECK, and foreign key invariants are judged by SQLite
//! in `queue::judged` before this decoder runs. Every column is read strictly
//! by storage class through `row.get_ref` / `ValueRef` (never `get_unwrap` or a
//! typed `get`), refusing invalid UTF-8 as `LiftProbeRow { seq }` and
//! out-of-range timestamps as `LiftProbeTime { seq }`.
//!
//! Rust enforces the cross-row facts and once-guards:
//! - every `'answer'` row's `start_seq` names a `'start'` row (not another
//!   `'answer'`);
//! - `'start'` rows' `cleared_through_seq` never decrease in `seq` order and
//!   never exceed the judged highest-`seq` `provider_cooldowns` row (`0` when
//!   empty, decoded via `decode_bound_seq`);
//! - `(probe, site, rounds)`, consumed `lift`, and answered `start_seq` are
//!   unique across the table;
//! - every `'start'` carrying a `lift` names a grant that decodes and
//!   authorizes all seven target fields of that start.

use std::collections::{BTreeMap, HashMap, HashSet};

use rusqlite::{Connection, Row};
use time::OffsetDateTime;

use super::grant::{grant_matches_start, read_grants_by_id, StartTarget};
use super::{LiftGrant, LiftId};
use crate::queue::cooldown::Cooldown;
use crate::queue::judged::{
    decode_bound_seq_bound, probes_sql_bound, read_i64, read_opt_i64, read_text, read_texts,
    read_time, Backend, BoundBackend,
};
use crate::queue::refusal::{QueueRefusal, StartedProbeKey};
use crate::StoreError;

/// Per-`(provider, route)` highest answered `cleared_through_seq` snapshot,
/// computed in Rust from decoded `provider_lift_probes` rows.
pub(crate) type RouteCutoffs = HashMap<String, HashMap<String, i64>>;

/// The closed set of `provider_lift_probes.kind` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProbeKind {
    Start,
    Answer,
}

/// Decode `provider_lift_probes.kind` after SQLite's `lift_probe_kind_named`
/// CHECK verified `typeof(kind) = 'text' AND kind IN ('start', 'answer')`
/// (bound by `queue::judged::tests::v8_probe_ddl_checks_refuse_each_single_row_violation`).
fn decode_probe_kind(kind: &str) -> ProbeKind {
    if kind == "start" {
        ProbeKind::Start
    } else {
        ProbeKind::Answer
    }
}

struct DecodedStart {
    seq: i64,
    probe: String,
    lift: Option<LiftId>,
    run_id: String,
    effect_id: String,
    site: String,
    rounds: u64,
    provider: String,
    route: String,
    cleared_through_seq: i64,
}

struct DecodedAnswer {
    seq: i64,
    start_seq: i64,
    answered_at: OffsetDateTime,
}

enum DecodedProbe {
    Start(DecodedStart),
    Answer(DecodedAnswer),
}

fn decode_probe_row(row: &Row<'_>, max_cooldown_seq: i64) -> Result<DecodedProbe, StoreError> {
    let seq = read_i64(row, 0).expect("provider_lift_probes.seq is INTEGER PRIMARY KEY");
    let kind_text = read_text(row, 1).expect("SQLite verified kind is UTF-8 'start' or 'answer'");
    match decode_probe_kind(&kind_text) {
        ProbeKind::Start => decode_start(row, seq, max_cooldown_seq).map(DecodedProbe::Start),
        ProbeKind::Answer => decode_answer(row, seq).map(DecodedProbe::Answer),
    }
}

fn decode_start(
    row: &Row<'_>,
    seq: i64,
    max_cooldown_seq: i64,
) -> Result<DecodedStart, StoreError> {
    read_time(row, 11).ok_or(QueueRefusal::LiftProbeTime { seq })?;
    let cleared_through_seq =
        read_i64(row, 10).expect("SQLite verified cleared_through_seq is non-negative integer");
    if cleared_through_seq > max_cooldown_seq {
        return Err(QueueRefusal::LiftProbeSnapshot { seq }.into());
    }
    let row_err = || StoreError::from(QueueRefusal::LiftProbeRow { seq });
    let [probe, run_id, effect_id, site, provider, route] =
        read_texts(row, [2, 4, 5, 6, 8, 9], row_err)?;
    let lift = read_opt_i64(row, 3)
        .expect("SQLite verified lift is NULL or positive integer")
        .map(LiftId);
    let rounds = read_i64(row, 7).expect("SQLite verified rounds is positive integer") as u64;
    Ok(DecodedStart {
        seq,
        probe,
        lift,
        run_id,
        effect_id,
        site,
        rounds,
        provider,
        route,
        cleared_through_seq,
    })
}

fn decode_answer(row: &Row<'_>, seq: i64) -> Result<DecodedAnswer, StoreError> {
    let answered_at = read_time(row, 13).ok_or(QueueRefusal::LiftProbeTime { seq })?;
    let start_seq = read_i64(row, 12).expect("SQLite verified start_seq is positive integer");
    Ok(DecodedAnswer {
        seq,
        start_seq,
        answered_at,
    })
}

struct StartSnapshot {
    lift: Option<LiftId>,
    provider: String,
    route: String,
    cleared_through_seq: i64,
}

#[derive(Default)]
struct ProbeLedger {
    prev_snapshot: i64,
    starts: HashMap<i64, StartSnapshot>,
    seen_keys: HashSet<(String, String, u64)>,
    seen_lifts: HashSet<LiftId>,
    seen_answers: HashSet<i64>,
    answered_lifts: HashMap<LiftId, OffsetDateTime>,
    grants: Option<BTreeMap<LiftId, LiftGrant>>,
    cutoffs: RouteCutoffs,
}

impl ProbeLedger {
    fn record_start(&mut self, conn: &Connection, start: DecodedStart) -> Result<(), StoreError> {
        if start.cleared_through_seq < self.prev_snapshot {
            return Err(QueueRefusal::LiftProbeSnapshot { seq: start.seq }.into());
        }
        self.prev_snapshot = start.cleared_through_seq;
        let key = (start.probe.clone(), start.site.clone(), start.rounds);
        if !self.seen_keys.insert(key) {
            return Err(
                QueueRefusal::LiftProbeStartDuplicate(Box::new(StartedProbeKey {
                    probe: start.probe,
                    site: start.site,
                    rounds: start.rounds,
                }))
                .into(),
            );
        }
        if let Some(lift) = start.lift {
            if !self.seen_lifts.insert(lift) {
                return Err(QueueRefusal::LiftProbeConsumedDuplicate { lift: lift.0 }.into());
            }
            self.verify_consumed_grant(conn, &start, lift)?;
        }
        self.starts.insert(
            start.seq,
            StartSnapshot {
                lift: start.lift,
                provider: start.provider,
                route: start.route,
                cleared_through_seq: start.cleared_through_seq,
            },
        );
        Ok(())
    }

    fn record_answer(&mut self, answer: DecodedAnswer) -> Result<(), StoreError> {
        let Some(start) = self.starts.get(&answer.start_seq) else {
            return Err(QueueRefusal::LiftProbeAnswerOrder { seq: answer.seq }.into());
        };
        if !self.seen_answers.insert(answer.start_seq) {
            return Err(QueueRefusal::LiftProbeAnswerDuplicate {
                start_seq: answer.start_seq,
            }
            .into());
        }
        if let Some(lift) = start.lift {
            self.answered_lifts.insert(lift, answer.answered_at);
        }
        self.cutoffs
            .entry(start.provider.clone())
            .or_default()
            .entry(start.route.clone())
            .and_modify(|max| *max = (*max).max(start.cleared_through_seq))
            .or_insert(start.cleared_through_seq);
        Ok(())
    }

    fn verify_consumed_grant(
        &mut self,
        conn: &Connection,
        start: &DecodedStart,
        lift: LiftId,
    ) -> Result<(), StoreError> {
        let grants = match &self.grants {
            Some(grants) => grants,
            None => self.grants.insert(read_grants_by_id(conn)?),
        };
        let grant = grants.get(&lift);
        let target = StartTarget {
            run_id: &start.run_id,
            effect_id: &start.effect_id,
            site: &start.site,
            rounds: start.rounds,
            probe: &start.probe,
            provider: &start.provider,
            route: &start.route,
        };
        if !grant.is_some_and(|grant| grant_matches_start(grant, &target)) {
            return Err(QueueRefusal::LiftProbeGrant {
                seq: start.seq,
                lift: lift.0,
            }
            .into());
        }
        Ok(())
    }
}

/// Decoded summary of `provider_lift_probes`: per-route clearing cut-offs,
/// the set of valid `start` row `seq`s, and the set of consumed lift grant ids.
pub(super) struct ProbeSummary {
    pub(super) cutoffs: RouteCutoffs,
    pub(super) starts: HashSet<i64>,
    pub(super) consumed_lifts: HashSet<LiftId>,
    pub(super) answered_lifts: HashMap<LiftId, OffsetDateTime>,
    pub(super) grants: Option<BTreeMap<LiftId, LiftGrant>>,
}

/// Read `provider_lift_probes` once in `seq` order, validate every cross-row
/// invariant and once-guard, and return the decoded summary.
pub(super) fn decode_probes(conn: &Connection) -> Result<ProbeSummary, StoreError> {
    decode_probes_bound(BoundBackend::journal(conn, Backend::JOURNAL))
}

pub(super) fn decode_probes_bound(target: BoundBackend<'_>) -> Result<ProbeSummary, StoreError> {
    let conn = target.conn();
    let mut statement = conn.prepare(probes_sql_bound(target))?;
    let mut rows = statement.query([])?;
    let mut ledger = ProbeLedger::default();
    let mut bound: Option<i64> = None;
    while let Some(row) = rows.next()? {
        let max_cooldown_seq = match bound {
            Some(seq) => seq,
            None => *bound.insert(decode_bound_seq_bound(target, row, 14)?),
        };
        match decode_probe_row(row, max_cooldown_seq)? {
            DecodedProbe::Start(start) => ledger.record_start(conn, start)?,
            DecodedProbe::Answer(answer) => ledger.record_answer(answer)?,
        }
    }
    Ok(ProbeSummary {
        cutoffs: ledger.cutoffs,
        starts: ledger.starts.into_keys().collect(),
        consumed_lifts: ledger.seen_lifts,
        answered_lifts: ledger.answered_lifts,
        grants: ledger.grants,
    })
}

/// Read `provider_lift_probes` once in `seq` order, validate every cross-row
/// invariant and once-guard, and return the per-route highest answered
/// `cleared_through_seq` cut-offs computed in Rust.
pub(crate) fn decode_probe_cutoffs(conn: &Connection) -> Result<RouteCutoffs, StoreError> {
    Ok(decode_probes(conn)?.cutoffs)
}

/// Drop every decoded cool-down candidate whose `seq` is at or below its
/// `(provider, route)` cut-off from [`decode_probe_cutoffs`].
pub(crate) fn apply_cutoffs(
    candidates: Vec<(i64, Cooldown)>,
    cutoffs: &RouteCutoffs,
) -> Vec<Cooldown> {
    candidates
        .into_iter()
        .filter(|(seq, row)| {
            cutoffs
                .get(row.provider.as_str())
                .and_then(|routes| routes.get(row.route.as_str()))
                .is_none_or(|cutoff| *seq > *cutoff)
        })
        .map(|(_, row)| row)
        .collect()
}
