//! Typed decoder and Rust-side clearing cut-offs for `provider_lift_probes`
//! rows (decision 0106 ruling 3, slice 0106c1).
//!
//! Every column of every row in `provider_lift_probes` is read as a SQLite
//! `Value` in `seq` order, checked against its storage class, its DDL `CHECK`
//! constraints and its kind's NULL shape, and checked for the cross-row facts
//! the writers guarantee:
//! - every `'answer'` row's `start_seq` names a `'start'` row with a lower
//!   `seq`;
//! - `'start'` rows' `cleared_through_seq` snapshots are whole integers in
//!   `0..=COALESCE(MAX(provider_cooldowns.seq), 0)` that never decrease in
//!   `seq` order;
//! - `(probe, site, rounds)`, consumed `lift`, and answered `start_seq` are
//!   unique across the table;
//! - every `'start'` carrying a `lift` names a grant that decodes through
//!   [`super::grant::read_grant_by_id`] and authorizes every target field of
//!   that start.
//!
//! The per-route clearing cut-offs are computed in Rust from the decoded rows
//! only, never from a SQL aggregate over raw values.

use std::collections::{HashMap, HashSet};

use rusqlite::types::Value;
use rusqlite::{Connection, Row};
use time::OffsetDateTime;

use super::grant::{
    any_text, cell, grant_matches_start, integer_time, non_empty_text, positive_i64, positive_u64,
    read_grant_by_id, StartTarget,
};
use super::LiftId;
use crate::queue::cooldown::Cooldown;
use crate::queue::refusal::{QueueRefusal, StartedProbeKey};
use crate::StoreError;

/// Per-`(provider, route)` highest answered `cleared_through_seq` snapshot,
/// computed in Rust from decoded `provider_lift_probes` rows.
pub(crate) type RouteCutoffs = HashMap<String, HashMap<String, i64>>;

/// The single `SELECT` that reads `provider_lift_probes` in `seq` order along
/// with the queue's highest issued cool-down `seq` in the same snapshot.
pub(super) const PROBES_SQL: &str =
    "SELECT seq, kind, probe, lift, run_id, effect_id, site, rounds,
            provider, route, cleared_through_seq, started_at, start_seq, answered_at,
            (SELECT COALESCE(MAX(seq), 0) FROM provider_cooldowns)
     FROM provider_lift_probes
     ORDER BY seq";

/// The closed set of `provider_lift_probes.kind` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ProbeKind {
    Start,
    Answer,
}

/// Decode `provider_lift_probes.kind` strictly by SQLite storage class and
/// vocabulary, refusing any non-TEXT or unknown value as `LiftProbeKind { seq }`.
pub(super) fn decode_probe_kind(raw: Value, seq: i64) -> Result<ProbeKind, StoreError> {
    match raw {
        Value::Text(kind) if kind == "start" => Ok(ProbeKind::Start),
        Value::Text(kind) if kind == "answer" => Ok(ProbeKind::Answer),
        _ => Err(QueueRefusal::LiftProbeKind { seq }.into()),
    }
}

fn probe_time(raw: Value, seq: i64) -> Result<OffsetDateTime, StoreError> {
    integer_time(raw).ok_or_else(|| QueueRefusal::LiftProbeTime { seq }.into())
}

fn probe_named(raw: Value, seq: i64) -> Result<String, StoreError> {
    non_empty_text(raw).ok_or_else(|| QueueRefusal::LiftProbeRow { seq }.into())
}

fn probe_text(raw: Value, seq: i64) -> Result<String, StoreError> {
    any_text(raw).ok_or_else(|| QueueRefusal::LiftProbeRow { seq }.into())
}

fn probe_rounds(raw: Value, seq: i64) -> Result<u64, StoreError> {
    positive_u64(raw).ok_or_else(|| QueueRefusal::LiftProbeRow { seq }.into())
}

fn probe_optional_lift(raw: Value, seq: i64) -> Result<Option<LiftId>, StoreError> {
    match raw {
        Value::Null => Ok(None),
        other => positive_i64(other)
            .map(|id| Some(LiftId(id)))
            .ok_or_else(|| QueueRefusal::LiftProbeRow { seq }.into()),
    }
}

fn probe_snapshot(raw: Value, max_cooldown_seq: i64, seq: i64) -> Result<i64, StoreError> {
    match raw {
        Value::Integer(n) if (0..=max_cooldown_seq).contains(&n) => Ok(n),
        _ => Err(QueueRefusal::LiftProbeSnapshot { seq }.into()),
    }
}

fn require_nulls(values: &[Value], seq: i64) -> Result<(), StoreError> {
    if values.iter().all(|value| *value == Value::Null) {
        Ok(())
    } else {
        Err(QueueRefusal::LiftProbeRow { seq }.into())
    }
}

struct RawProbe {
    seq: i64,
    kind: Value,
    probe: Value,
    lift: Value,
    run_id: Value,
    effect_id: Value,
    site: Value,
    rounds: Value,
    provider: Value,
    route: Value,
    cleared_through_seq: Value,
    started_at: Value,
    start_seq: Value,
    answered_at: Value,
    max_cooldown_seq: i64,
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
}

enum DecodedProbe {
    Start(DecodedStart),
    Answer(DecodedAnswer),
}

impl RawProbe {
    fn read(row: &Row<'_>) -> rusqlite::Result<RawProbe> {
        Ok(RawProbe {
            seq: row.get(0)?,
            kind: cell(row, 1),
            probe: cell(row, 2),
            lift: cell(row, 3),
            run_id: cell(row, 4),
            effect_id: cell(row, 5),
            site: cell(row, 6),
            rounds: cell(row, 7),
            provider: cell(row, 8),
            route: cell(row, 9),
            cleared_through_seq: cell(row, 10),
            started_at: cell(row, 11),
            start_seq: cell(row, 12),
            answered_at: cell(row, 13),
            max_cooldown_seq: row.get_unwrap(14),
        })
    }

    fn decode(mut self) -> Result<DecodedProbe, StoreError> {
        let kind = std::mem::replace(&mut self.kind, Value::Null);
        match decode_probe_kind(kind, self.seq)? {
            ProbeKind::Start => decode_start(self).map(DecodedProbe::Start),
            ProbeKind::Answer => decode_answer(self).map(DecodedProbe::Answer),
        }
    }
}

fn decode_start(raw: RawProbe) -> Result<DecodedStart, StoreError> {
    let seq = raw.seq;
    probe_time(raw.started_at, seq)?;
    let cleared_through_seq = probe_snapshot(raw.cleared_through_seq, raw.max_cooldown_seq, seq)?;
    require_nulls(&[raw.start_seq, raw.answered_at], seq)?;
    Ok(DecodedStart {
        seq,
        probe: probe_named(raw.probe, seq)?,
        lift: probe_optional_lift(raw.lift, seq)?,
        run_id: probe_named(raw.run_id, seq)?,
        effect_id: probe_named(raw.effect_id, seq)?,
        site: probe_text(raw.site, seq)?,
        rounds: probe_rounds(raw.rounds, seq)?,
        provider: probe_named(raw.provider, seq)?,
        route: probe_named(raw.route, seq)?,
        cleared_through_seq,
    })
}

fn decode_answer(raw: RawProbe) -> Result<DecodedAnswer, StoreError> {
    let seq = raw.seq;
    probe_time(raw.answered_at, seq)?;
    let start_seq = positive_i64(raw.start_seq).ok_or(QueueRefusal::LiftProbeRow { seq })?;
    require_nulls(
        &[
            raw.probe,
            raw.lift,
            raw.run_id,
            raw.effect_id,
            raw.site,
            raw.rounds,
            raw.provider,
            raw.route,
            raw.cleared_through_seq,
            raw.started_at,
        ],
        seq,
    )?;
    Ok(DecodedAnswer { seq, start_seq })
}

struct StartSnapshot {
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
            verify_consumed_grant(conn, &start, lift)?;
        }
        self.starts.insert(
            start.seq,
            StartSnapshot {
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
        self.cutoffs
            .entry(start.provider.clone())
            .or_default()
            .entry(start.route.clone())
            .and_modify(|max| *max = (*max).max(start.cleared_through_seq))
            .or_insert(start.cleared_through_seq);
        Ok(())
    }
}

fn verify_consumed_grant(
    conn: &Connection,
    start: &DecodedStart,
    lift: LiftId,
) -> Result<(), StoreError> {
    let grant = read_grant_by_id(conn, lift)?;
    let target = StartTarget {
        run_id: &start.run_id,
        effect_id: &start.effect_id,
        site: &start.site,
        rounds: start.rounds,
        probe: &start.probe,
        provider: &start.provider,
        route: &start.route,
    };
    if !grant
        .as_ref()
        .is_some_and(|grant| grant_matches_start(grant, &target))
    {
        return Err(QueueRefusal::LiftProbeGrant {
            seq: start.seq,
            lift: lift.0,
        }
        .into());
    }
    Ok(())
}

/// Read `provider_lift_probes` once in `seq` order, validate every column and
/// every cross-row invariant the writers guarantee, and return the per-route
/// highest answered `cleared_through_seq` cut-offs computed in Rust.
pub(crate) fn decode_probe_cutoffs(conn: &Connection) -> Result<RouteCutoffs, StoreError> {
    let mut statement = conn.prepare(PROBES_SQL)?;
    let raw = statement.query_map([], RawProbe::read)?;
    let mut ledger = ProbeLedger::default();
    for row in raw {
        match row?.decode()? {
            DecodedProbe::Start(start) => ledger.record_start(conn, start)?,
            DecodedProbe::Answer(answer) => ledger.record_answer(answer)?,
        }
    }
    Ok(ledger.cutoffs)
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
