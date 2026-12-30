//! Mock PostgreSQL handlers for dispatch holder generations, queue reconciliation,
//! refusal counting, and cooldown round queries (`#1455` Slice 2B).

use super::cooldown_sql::cooldown_core_cols;
use super::{pi64, pstr, MockDb, SqlRes};

pub(super) fn exec_dispatch_and_reconcile(
    db: &mut MockDb,
    norm: &str,
    params: &[Option<String>],
) -> SqlRes {
    if norm == "INSERT INTO brokkr_dispatch_holders (pid, started_at) VALUES ($1::integer, $2) RETURNING generation" {
        db.dispatch_next_gen += 1;
        let gen_id = db.dispatch_next_gen;
        let pid = pi64(params, 0) as i32;
        let started_at = pstr(params, 1).to_string();
        db.dispatch_holders.insert(gen_id, (pid, started_at));
        return Ok((vec![vec![Some(gen_id.to_string())]], "INSERT 0 1".into()));
    }
    if norm == "SELECT MAX(generation) FROM brokkr_dispatch_holders" {
        let max_gen = db
            .dispatch_holders
            .keys()
            .next_back()
            .map(|g| g.to_string());
        return Ok((vec![vec![max_gen]], "SELECT".into()));
    }
    if norm == "SELECT generation, pid, started_at FROM brokkr_dispatch_holders ORDER BY generation DESC LIMIT 1" {
        let rows = db
            .dispatch_holders
            .iter()
            .next_back()
            .map(|(gen_id, (pid, started))| {
                vec![vec![
                    Some(gen_id.to_string()),
                    Some(pid.to_string()),
                    Some(started.clone()),
                ]]
            })
            .unwrap_or_default();
        return Ok((rows, "SELECT".into()));
    }
    if norm == "SELECT id FROM brokkr_queue_entries WHERE run_id = $1 LIMIT 1" {
        let target = pstr(params, 0);
        let rows = db
            .queue_entries
            .iter()
            .find(|(_, row)| row.5.as_deref() == Some(target))
            .map(|(id, _)| vec![vec![Some(id.to_string())]])
            .unwrap_or_default();
        return Ok((rows, "SELECT".into()));
    }
    if norm == "SELECT 1 FROM brokkr_queue_entries WHERE id = $1::bigint AND status = 'launching' AND run_id IS NULL AND claimed_by = $2"
        || norm == "SELECT 1 FROM brokkr_queue_entries WHERE id = $1::bigint AND status = 'launching' AND run_id IS NULL AND claimed_by = $2 FOR UPDATE"
    {
        let id = pi64(params, 0);
        let lease = pstr(params, 1);
        let stands = db.queue_entries.get(&id).is_some_and(|row| {
            row.2 == "launching" && row.5.is_none() && row.3.as_deref() == Some(lease)
        });
        let rows = if stands { vec![vec![Some("1".into())]] } else { vec![] };
        return Ok((rows, "SELECT".into()));
    }
    if norm == "UPDATE brokkr_queue_entries SET status = 'claimed', run_id = $1, claimed_by = $3, spawned_at = NULL WHERE id = $2::bigint AND (status IN ('launching', 'claimed') AND (run_id IS NULL OR run_id = ''))" {
        let run_id = pstr(params, 0).to_string();
        let id = pi64(params, 1);
        let lease = pstr(params, 2).to_string();
        let affected = if let Some(row) = db.queue_entries.get_mut(&id) {
            if reconcilable_launch(row) {
                db.queue_spawned_at.remove(&id);
                row.2 = "claimed".into();
                row.5 = Some(run_id);
                row.3 = Some(lease);
                1
            } else {
                0
            }
        } else {
            0
        };
        return Ok((vec![], format!("UPDATE {affected}")));
    }
    exec_reconcile_refusals_and_rounds(db, norm, params)
}

fn exec_reconcile_refusals_and_rounds(
    db: &mut MockDb,
    norm: &str,
    params: &[Option<String>],
) -> SqlRes {
    if norm == "UPDATE brokkr_queue_entries SET status = 'pending', claimed_by = NULL, claimed_at = NULL, run_id = NULL, spawned_at = NULL WHERE id = $1::bigint AND (status IN ('launching', 'claimed') AND (run_id IS NULL OR run_id = ''))" {
        return transition_launching(db, pi64(params, 0), None, "pending");
    }
    if norm == "UPDATE brokkr_queue_entries SET status = 'held', claimed_by = NULL, claimed_at = NULL WHERE id = $1::bigint AND status = 'launching' AND run_id IS NULL AND claimed_by = $2" {
        return transition_launching(db, pi64(params, 0), Some(pstr(params, 1)), "held");
    }
    if norm == "SELECT COUNT(*) FROM brokkr_queue_refusals WHERE entry_id = $1::bigint" {
        let entry_id = pi64(params, 0);
        let cnt = db
            .queue_refusals
            .values()
            .filter(|(eid, _, _)| *eid == entry_id)
            .count();
        return Ok((vec![vec![Some(cnt.to_string())]], "SELECT 1".into()));
    }
    if norm == "INSERT INTO brokkr_queue_refusals (entry_id, refusal, recorded_at) VALUES ($1::bigint, $2, $3)" {
        db.queue_refusal_next_seq += 1;
        let seq = db.queue_refusal_next_seq;
        db.queue_refusals.insert(seq, (pi64(params, 0), pstr(params, 1).into(), pstr(params, 2).into()));
        return Ok((vec![], "INSERT 0 1".into()));
    }
    if norm == "SELECT seq, site, provider, route, until_at, reason, retry_after_seconds, rounds, recorded_at FROM brokkr_provider_cooldowns WHERE run_id = $1 AND event_seq = $2::bigint AND site = $3 ORDER BY rounds ASC" {
        let run_id = pstr(params, 0);
        let event_seq = pi64(params, 1);
        let site = pstr(params, 2);
        let mut matched: Vec<_> = db
            .cooldowns
            .iter()
            .filter(|(_, c)| c.0 == run_id && c.1 == event_seq && c.2 == site)
            .collect();
        matched.sort_by_key(|(_, c)| c.8);
        let rows = matched
            .into_iter()
            .map(|(seq, c)| {
                let core = cooldown_core_cols(c);
                vec![
                    Some(seq.to_string()),
                    Some(c.2.clone()),
                    core[0].clone(),
                    core[1].clone(),
                    core[2].clone(),
                    core[3].clone(),
                    core[4].clone(),
                    Some(c.8.to_string()),
                    Some(c.9.to_string()),
                ]
            })
            .collect();
        return Ok((rows, "SELECT".into()));
    }
    if norm == "SELECT seq, rounds, max_seconds FROM brokkr_provider_cooldowns WHERE run_id = $1 AND event_seq = $2::bigint AND site = $3 AND held IS NOT NULL ORDER BY rounds ASC" {
        let (run_id, event_seq, site) = (pstr(params, 0), pi64(params, 1), pstr(params, 2));
        let mut matched: Vec<_> = db
            .cooldowns
            .iter()
            .filter(|(_, c)| c.0 == run_id && c.1 == event_seq && c.2 == site && c.10.is_some())
            .collect();
        matched.sort_by_key(|(_, c)| c.8);
        let rows = matched
            .into_iter()
            .map(|(seq, c)| {
                vec![
                    Some(seq.to_string()),
                    Some(c.8.to_string()),
                    c.11.map(|v| v.to_string()),
                ]
            })
            .collect();
        return Ok((rows, "SELECT".into()));
    }
    exec_latches_and_claim_gen(db, norm, params)
}

fn exec_latches_and_claim_gen(db: &mut MockDb, norm: &str, params: &[Option<String>]) -> SqlRes {
    if norm == "SELECT claimed_by FROM brokkr_queue_entries WHERE id = $1::bigint" {
        let id = pi64(params, 0);
        let rows = db
            .queue_entries
            .get(&id)
            .map(|row| vec![vec![row.3.clone()]])
            .unwrap_or_default();
        return Ok((rows, "SELECT".into()));
    }
    if norm == "SELECT seq, finding FROM brokkr_queue_latches WHERE entry_id = $1::bigint AND released_at IS NULL ORDER BY seq DESC LIMIT 1" {
        let eid = pi64(params, 0);
        let rows = db
            .queue_latches
            .iter()
            .rev()
            .find(|(_, row)| row.0 == eid && row.7.is_none())
            .map(|(seq, row)| vec![vec![Some(seq.to_string()), Some(row.1.clone())]])
            .unwrap_or_default();
        return Ok((rows, "SELECT".into()));
    }
    if norm == "SELECT MAX(seq) FROM brokkr_queue_repins WHERE entry_id = $1::bigint" {
        let eid = pi64(params, 0);
        let pin = db
            .queue_repins
            .iter()
            .rev()
            .find(|(_, row)| row.0 == eid)
            .map(|(seq, _)| seq.to_string());
        return Ok((vec![vec![pin]], "SELECT".into()));
    }
    if norm == "SELECT status, run_id FROM brokkr_queue_entries WHERE id = $1::bigint FOR UPDATE" {
        let id = pi64(params, 0);
        let rows = db
            .queue_entries
            .get(&id)
            .map(|row| vec![vec![Some(row.2.clone()), row.5.clone()]])
            .unwrap_or_default();
        return Ok((rows, "SELECT".into()));
    }
    if norm == "INSERT INTO brokkr_queue_latches (entry_id, finding, operator, reason, recorded_at) VALUES ($1::bigint, $2, $3, $4, $5)" {
        db.queue_latch_next_seq += 1;
        let seq = db.queue_latch_next_seq;
        let (entry, finding, operator, reason, at) = attributed_write(params);
        db.queue_latches.insert(seq, (entry, finding, operator, reason, at, None, None, None));
        return Ok((vec![], "INSERT 0 1".into()));
    }
    exec_provenance_repin_and_spawn(db, norm, params)
}

fn attributed_write(params: &[Option<String>]) -> (i64, String, String, String, String) {
    (
        pi64(params, 0),
        pstr(params, 1).into(),
        pstr(params, 2).into(),
        pstr(params, 3).into(),
        pstr(params, 4).into(),
    )
}

pub(super) fn merge_col(db: &MockDb, id: i64) -> Option<String> {
    Some(u8::from(db.queue_merges.contains_key(&id)).to_string())
}

fn merges_permission_denied() -> (String, String) {
    (
        crate::error::SQLSTATE_INSUFFICIENT_PRIVILEGE.into(),
        "permission denied for table brokkr_queue_merges".into(),
    )
}

pub(super) fn require_merges_table(db: &MockDb) -> Result<(), (String, String)> {
    if db.omit_tables.contains(crate::schema::QUEUE_MERGES_TABLE) {
        return Err((
            "42P01".into(),
            "relation \"brokkr_queue_merges\" does not exist".into(),
        ));
    }
    if db.denied_tables.contains(crate::schema::QUEUE_MERGES_TABLE) {
        return Err(merges_permission_denied());
    }
    Ok(())
}

fn require_merges_select(db: &MockDb) -> Result<(), (String, String)> {
    require_merges_table(db)?;
    if db
        .column_select_grants
        .get(crate::schema::QUEUE_MERGES_TABLE)
        .is_some_and(|cols| !cols.contains("entry_id"))
    {
        return Err(merges_permission_denied());
    }
    Ok(())
}

fn exec_insert_queue_merge(db: &mut MockDb, params: &[Option<String>]) -> SqlRes {
    require_merges_table(db)?;
    let entry_id = pi64(params, 0);
    if !db.queue_entries.contains_key(&entry_id) {
        return Err((
            "23503".into(),
            "insert or update on table \"brokkr_queue_merges\" violates foreign key constraint"
                .into(),
        ));
    }
    db.queue_merges.entry(entry_id).or_default().push((
        pstr(params, 1).into(),
        pstr(params, 2).into(),
        pstr(params, 3).into(),
    ));
    Ok((vec![], "INSERT 0 1".into()))
}

fn exec_provenance_repin_and_spawn(
    db: &mut MockDb,
    norm: &str,
    params: &[Option<String>],
) -> SqlRes {
    if norm == "INSERT INTO brokkr_queue_merges (entry_id, operator, reason, recorded_at) VALUES ($1::bigint, $2, $3, $4)" {
        return exec_insert_queue_merge(db, params);
    }
    if norm == "UPDATE brokkr_runs SET claim_lease = $2 WHERE run_id = $1" {
        let run_id = pstr(params, 0);
        let lease = pstr(params, 1);
        if db.runs.contains_key(run_id) {
            db.run_claim_leases.insert(run_id.into(), lease.into());
            return Ok((vec![], "UPDATE 1".into()));
        }
        return Ok((vec![], "UPDATE 0".into()));
    }
    if norm == "SELECT claim_lease FROM brokkr_runs WHERE run_id = $1" {
        let run_id = pstr(params, 0);
        let rows = if db.runs.contains_key(run_id) {
            vec![vec![db.run_claim_leases.get(run_id).cloned()]]
        } else {
            vec![]
        };
        return Ok((rows, "SELECT".into()));
    }
    if norm == "UPDATE brokkr_queue_entries SET payload = $2 WHERE id = $1::bigint" {
        let id = pi64(params, 0);
        let payload = pstr(params, 1);
        let affected = if let Some(row) = db.queue_entries.get_mut(&id) {
            row.0 = payload.into();
            1
        } else {
            0
        };
        return Ok((vec![], format!("UPDATE {affected}")));
    }
    if norm == "INSERT INTO brokkr_queue_repins (entry_id, payload, operator, reason, recorded_at) VALUES ($1::bigint, $2, $3, $4, $5)" {
        db.queue_repin_next_seq += 1;
        let seq = db.queue_repin_next_seq;
        db.queue_repins.insert(seq, attributed_write(params));
        return Ok((vec![], "INSERT 0 1".into()));
    }
    if norm == "UPDATE brokkr_queue_latches SET released_by = $2, released_reason = $3, released_at = $4 WHERE entry_id = $1::bigint AND released_at IS NULL" {
        let id = pi64(params, 0);
        let op = pstr(params, 1).to_string();
        let reason = pstr(params, 2).to_string();
        let at = pstr(params, 3).to_string();
        let mut updated = 0usize;
        for row in db.queue_latches.values_mut() {
            if row.0 == id && row.7.is_none() {
                row.5 = Some(op.clone());
                row.6 = Some(reason.clone());
                row.7 = Some(at.clone());
                updated += 1;
            }
        }
        return Ok((vec![], format!("UPDATE {updated}")));
    }
    exec_adopt_and_spawn(db, norm, params)
}

fn pin_matches(row: &super::QueueRow, params: &[Option<String>], status_idx: usize) -> bool {
    params.len() <= status_idx
        || (row.2 == pstr(params, status_idx)
            && row.5.as_deref() == params[status_idx + 1].as_deref())
}

fn linked_lease_matches(row: &super::QueueRow, lease: &str, params: &[Option<String>]) -> bool {
    row.2 == "claimed"
        && row.5.as_deref().is_some_and(|run| !run.is_empty())
        && row.3.as_deref() == Some(lease)
        && pin_matches(row, params, 3)
}

fn exec_adopt_and_spawn(db: &mut MockDb, norm: &str, params: &[Option<String>]) -> SqlRes {
    if norm == "UPDATE brokkr_queue_entries SET claimed_by = $3 WHERE id = $1::bigint AND status = 'claimed' AND run_id <> '' AND spawned_at IS NULL AND claimed_by = $2"
        || norm == "UPDATE brokkr_queue_entries SET claimed_by = $3 WHERE id = $1::bigint AND status = 'claimed' AND run_id <> '' AND spawned_at IS NULL AND claimed_by = $2 AND status = $4 AND run_id IS NOT DISTINCT FROM $5"
    {
        let id = pi64(params, 0);
        let old_lease = pstr(params, 1);
        let new_lease = pstr(params, 2);
        let spawned = db.queue_spawned_at.contains_key(&id);
        let affected = match db.queue_entries.get_mut(&id) {
            Some(row)
                if !spawned && linked_lease_matches(row, old_lease, params) =>
            {
                row.3 = Some(new_lease.into());
                1
            }
            _ => 0,
        };
        return Ok((vec![], format!("UPDATE {affected}")));
    }
    if norm == "UPDATE brokkr_queue_entries SET spawned_at = COALESCE(spawned_at, $2) WHERE id = $1::bigint AND status = 'claimed' AND run_id <> '' AND claimed_by = $3"
        || norm == "UPDATE brokkr_queue_entries SET spawned_at = COALESCE(spawned_at, $2) WHERE id = $1::bigint AND status = 'claimed' AND run_id <> '' AND claimed_by = $3 AND status = $4 AND run_id IS NOT DISTINCT FROM $5"
    {
        let id = pi64(params, 0);
        let ts = pstr(params, 1);
        let lease = pstr(params, 2);
        let affected = match db.queue_entries.get(&id) {
            Some(row)
                if linked_lease_matches(row, lease, params) =>
            {
                db.queue_spawned_at.entry(id).or_insert_with(|| ts.into());
                1
            }
            _ => 0,
        };
        return Ok((vec![], format!("UPDATE {affected}")));
    }
    if norm == "SELECT spawned_at FROM brokkr_queue_entries WHERE id = $1::bigint" {
        let id = pi64(params, 0);
        let rows = if db.queue_entries.contains_key(&id) {
            vec![vec![db.queue_spawned_at.get(&id).cloned()]]
        } else {
            vec![]
        };
        return Ok((rows, "SELECT".into()));
    }
    Err(("42601".into(), format!("unhandled mock sql: {norm}")))
}

fn reconcilable_launch(row: &super::QueueRow) -> bool {
    matches!(row.2.as_str(), "launching" | "claimed") && row.5.as_deref().is_none_or(str::is_empty)
}

fn transition_launching(
    db: &mut MockDb,
    id: i64,
    expected_lease: Option<&str>,
    next_status: &str,
) -> SqlRes {
    let affected = match db.queue_entries.get_mut(&id) {
        Some(row)
            if expected_lease.map_or_else(
                || reconcilable_launch(row),
                |lease| row.2 == "launching" && row.5.is_none() && row.3.as_deref() == Some(lease),
            ) =>
        {
            if expected_lease.is_none() {
                row.5 = None;
                db.queue_spawned_at.remove(&id);
            }
            row.2 = next_status.into();
            row.3 = None;
            row.4 = None;
            1
        }
        _ => 0,
    };
    Ok((vec![], format!("UPDATE {affected}")))
}

macro_rules! norm_queue_snapshot_sql {
    ($merged:expr, $tail:expr) => {
        concat!(
            "SELECT e.id, e.status, e.priority, e.payload, e.added_at, e.run_id, ",
            "(SELECT MAX(r.seq) FROM brokkr_queue_repins r WHERE r.entry_id = e.id), ",
            "l.seq, l.finding, e.realm, ",
            $merged,
            ", COALESCE((SELECT json_agg(json_build_array(w.awaits, w.condition) ORDER BY w.awaits) FROM brokkr_queue_waits w WHERE w.entry_id = e.id), '[]')",
            " FROM brokkr_queue_entries e ",
            "LEFT JOIN LATERAL ( SELECT seq, finding FROM brokkr_queue_latches ",
            "WHERE entry_id = e.id AND released_at IS NULL ORDER BY seq DESC LIMIT 1 ) l ON TRUE ",
            $tail
        )
    };
}

macro_rules! merges {
    () => {
        "(EXISTS (SELECT 1 FROM brokkr_queue_merges m WHERE m.entry_id = e.id))::int"
    };
}
macro_rules! active_filter {
    () => {
        "e.status NOT IN ('dropped', 'claimed') OR (e.status = 'claimed' AND (COALESCE(e.run_id, '') = '' OR e.spawned_at IS NULL))"
    };
}
macro_rules! norm_queue_entry {
    ($merged:expr) => {
        norm_queue_snapshot_sql!(
            concat!($merged, ", (SELECT COUNT(*) FROM brokkr_queue_entries q WHERE (q.status IN ('pending', 'held', 'launching') OR (q.status = 'claimed' AND COALESCE(q.run_id, '') = '')) AND q.realm IS NOT DISTINCT FROM e.realm AND (q.priority > e.priority OR (q.priority = e.priority AND q.id < e.id)))"),
            "WHERE e.id = $1::bigint"
        )
    };
}
const SELECT_QUEUE_ENTRY_WITH_MERGES: &str = norm_queue_entry!(merges!());
const SELECT_QUEUE_ENTRY_NO_MERGES: &str = norm_queue_entry!("0");
macro_rules! norm_list_queue {
    ($merged:expr, $filter:expr) => {
        norm_queue_snapshot_sql!(
            concat!($merged, ", marks.latest"),
            concat!("LEFT JOIN (SELECT realm, MAX(claim_mark) FROM brokkr_queue_entries WHERE claim_mark IS NOT NULL GROUP BY realm) marks(realm, latest) ON marks.realm IS NOT DISTINCT FROM e.realm WHERE ", $filter, " ORDER BY CASE WHEN e.status IN ('pending', 'held', 'launching') OR COALESCE(run_id, '') = '' THEN 0 ELSE 1 END, e.priority DESC, e.id ASC")
        )
    };
}
const LIST_QUEUE_WITH_MERGES: &str = norm_list_queue!(merges!(), "e.status <> 'dropped'");
const LIST_QUEUE_NO_MERGES: &str = norm_list_queue!("0", "e.status <> 'dropped'");
const ACTIVE_WITH_MERGES: &str = norm_list_queue!(merges!(), active_filter!());
const ACTIVE_NO_MERGES: &str = norm_list_queue!("0", active_filter!());

fn active_entry(db: &MockDb, id: i64, e: &super::QueueRow) -> bool {
    !matches!(e.2.as_str(), "dropped" | "claimed")
        || (e.2 == "claimed"
            && (e.5.as_deref().is_none_or(str::is_empty) || !db.queue_spawned_at.contains_key(&id)))
}
const SELECT_AWAITED_WITH_MERGES: &str = concat!(
    "SELECT w.awaits, w.condition, e.status, e.run_id, ",
    "(EXISTS (SELECT 1 FROM brokkr_queue_merges m WHERE m.entry_id = e.id))::int ",
    "FROM brokkr_queue_waits w JOIN brokkr_queue_entries e ON e.id = w.awaits ",
    "WHERE w.entry_id = $1::bigint ORDER BY w.awaits ASC"
);

fn check_merges_table(db: &MockDb, with_merges: bool) -> Result<(), (String, String)> {
    if with_merges {
        require_merges_select(db)
    } else {
        Ok(())
    }
}

fn queue_entry_snapshot_cols(
    db: &MockDb,
    id: i64,
    e: &super::QueueRow,
    with_merges: bool,
    mark_or_ahead: Option<String>,
) -> Vec<Option<String>> {
    let pin = db
        .queue_repins
        .iter()
        .rev()
        .find(|(_, r)| r.0 == id)
        .map(|(seq, _)| seq.to_string());
    let latch = db
        .queue_latches
        .iter()
        .rev()
        .find(|(_, l)| l.0 == id && l.7.is_none());
    let merged = if with_merges {
        merge_col(db, id)
    } else {
        Some("0".into())
    };
    let waits: Vec<_> = db
        .queue_waits
        .range((id, i64::MIN)..=(id, i64::MAX))
        .map(|((_, awaits), word)| (awaits, word))
        .collect();
    vec![
        Some(id.to_string()),
        Some(e.2.clone()),
        Some(e.1.to_string()),
        Some(e.0.clone()),
        Some(e.6.clone()),
        e.5.clone(),
        pin,
        latch.map(|(seq, _)| seq.to_string()),
        latch.map(|(_, l)| l.1.clone()),
        db.queue_realms.get(&id).cloned(),
        merged,
        mark_or_ahead,
        Some(serde_json::to_string(&waits).unwrap()),
    ]
}

fn exec_select_queue_entry(db: &MockDb, params: &[Option<String>], with_merges: bool) -> SqlRes {
    check_merges_table(db, with_merges)?;
    let id = pi64(params, 0);
    let rows = db
        .queue_entries
        .get(&id)
        .map(|e| {
            let realm = db.queue_realms.get(&id).map(String::as_str);
            let ahead = db
                .queue_entries
                .iter()
                .filter(|(&eid, row)| {
                    super::realm_sql::waiting(row)
                        && super::realm_sql::in_realm(db, eid, realm)
                        && (row.1 > e.1 || (row.1 == e.1 && eid < id))
                })
                .count();
            vec![queue_entry_snapshot_cols(
                db,
                id,
                e,
                with_merges,
                Some(ahead.to_string()),
            )]
        })
        .unwrap_or_default();
    Ok((rows, "SELECT".into()))
}

fn exec_list_queue(db: &MockDb, with_merges: bool, active: bool) -> SqlRes {
    check_merges_table(db, with_merges)?;
    let mut items: Vec<_> = db
        .queue_entries
        .iter()
        .filter(|(&id, e)| {
            if active {
                active_entry(db, id, e)
            } else {
                e.2 != "dropped"
            }
        })
        .map(|(&id, e)| {
            let rank = if matches!(e.2.as_str(), "pending" | "held" | "launching")
                || e.5.as_deref().is_none_or(str::is_empty)
            {
                0
            } else {
                1
            };
            (rank, std::cmp::Reverse(e.1), id, e.clone())
        })
        .collect();
    items.sort_by_key(|(r, p, id, _)| (*r, *p, *id));
    let marks = super::realm_sql::claim_marks(db);
    let rows = items
        .into_iter()
        .map(|(_, _, id, e)| {
            let mark = marks
                .get(&db.queue_realms.get(&id).cloned())
                .map(i64::to_string);
            queue_entry_snapshot_cols(db, id, &e, with_merges, mark)
        })
        .collect();
    Ok((rows, "SELECT".into()))
}

pub(super) fn exec_queue_snapshot(
    db: &MockDb,
    norm: &str,
    params: &[Option<String>],
) -> Option<SqlRes> {
    let with_merges = norm == SELECT_QUEUE_ENTRY_WITH_MERGES;
    if with_merges || norm == SELECT_QUEUE_ENTRY_NO_MERGES {
        return Some(exec_select_queue_entry(db, params, with_merges));
    }
    match norm {
        LIST_QUEUE_WITH_MERGES | LIST_QUEUE_NO_MERGES => {
            Some(exec_list_queue(db, norm == LIST_QUEUE_WITH_MERGES, false))
        }
        ACTIVE_WITH_MERGES | ACTIVE_NO_MERGES => {
            Some(exec_list_queue(db, norm == ACTIVE_WITH_MERGES, true))
        }
        _ => None,
    }
}

pub(super) fn exec_awaited_waits(
    db: &MockDb,
    norm: &str,
    params: &[Option<String>],
) -> Option<SqlRes> {
    if norm != SELECT_AWAITED_WITH_MERGES {
        return None;
    }
    if let Err(err) = require_merges_select(db) {
        return Some(Err(err));
    }
    let target = pi64(params, 0);
    let rows = db
        .queue_waits
        .iter()
        .filter(|((e, _), _)| *e == target)
        .map(|((_, a), c)| {
            let awaited = &db.queue_entries[a];
            vec![
                Some(a.to_string()),
                Some(c.clone()),
                Some(awaited.2.clone()),
                awaited.5.clone(),
                merge_col(db, *a),
            ]
        })
        .collect();
    Some(Ok((rows, "SELECT".into())))
}
