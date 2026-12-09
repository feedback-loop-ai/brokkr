//! Mock PostgreSQL handlers for dispatch holder generations, queue reconciliation,
//! refusal counting, and cooldown round queries (`#1455` Slice 2B).

use super::store_sql::cooldown_core_cols;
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
    if norm == "LOCK TABLE brokkr_dispatch_holders IN SHARE MODE" {
        return Ok((vec![], "LOCK TABLE".into()));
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
    if norm == "SELECT COUNT(*) + 1 FROM brokkr_queue_entries WHERE (status IN ('pending', 'held', 'launching') OR (status = 'claimed' AND COALESCE(run_id, '') = '')) AND (priority > $1::bigint OR (priority = $1::bigint AND id < $2::bigint))" {
        let prio = pi64(params, 0);
        let id = pi64(params, 1);
        let ahead = db
            .queue_entries
            .iter()
            .filter(|(&eid, row)| {
                let active = matches!(row.2.as_str(), "pending" | "held" | "launching")
                    || (row.2 == "claimed" && row.5.as_deref().unwrap_or("").is_empty());
                active && (row.1 > prio || (row.1 == prio && eid < id))
            })
            .count() as i64;
        return Ok((vec![vec![Some((ahead + 1).to_string())]], "SELECT 1".into()));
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
    if norm == "UPDATE brokkr_queue_entries SET status = 'claimed', run_id = $1, claimed_by = $3 WHERE id = $2::bigint AND status = 'launching' AND run_id IS NULL" {
        let run_id = pstr(params, 0).to_string();
        let id = pi64(params, 1);
        let lease = pstr(params, 2).to_string();
        let affected = if let Some(row) = db.queue_entries.get_mut(&id) {
            if row.2 == "launching" && row.5.is_none() {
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
    if norm == "UPDATE brokkr_queue_entries SET status = 'pending', claimed_by = NULL, claimed_at = NULL WHERE id = $1::bigint AND status = 'launching' AND run_id IS NULL" {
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
    if norm == "SELECT DISTINCT ON (entry_id) entry_id, seq, finding FROM brokkr_queue_latches WHERE released_at IS NULL ORDER BY entry_id ASC, seq DESC" {
        let mut latest: std::collections::BTreeMap<i64, (i64, String)> = std::collections::BTreeMap::new();
        for (&seq, row) in &db.queue_latches {
            if row.7.is_none() {
                latest.insert(row.0, (seq, row.1.clone()));
            }
        }
        let rows = latest
            .into_iter()
            .map(|(eid, (seq, finding))| {
                vec![Some(eid.to_string()), Some(seq.to_string()), Some(finding)]
            })
            .collect();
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
    if norm == "SELECT entry_id, MAX(seq) FROM brokkr_queue_repins GROUP BY entry_id" {
        let mut latest: std::collections::BTreeMap<i64, i64> = std::collections::BTreeMap::new();
        for (&seq, row) in &db.queue_repins {
            latest.insert(row.0, seq);
        }
        let rows = latest
            .into_iter()
            .map(|(eid, seq)| vec![Some(eid.to_string()), Some(seq.to_string())])
            .collect();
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

fn exec_provenance_repin_and_spawn(
    db: &mut MockDb,
    norm: &str,
    params: &[Option<String>],
) -> SqlRes {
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

fn exec_adopt_and_spawn(db: &mut MockDb, norm: &str, params: &[Option<String>]) -> SqlRes {
    if norm == "UPDATE brokkr_queue_entries SET claimed_by = $3 WHERE id = $1::bigint AND status = 'claimed' AND run_id IS NOT NULL AND spawned_at IS NULL AND claimed_by = $2" {
        let id = pi64(params, 0);
        let old_lease = pstr(params, 1);
        let new_lease = pstr(params, 2);
        let spawned = db.queue_spawned_at.contains_key(&id);
        let affected = match db.queue_entries.get_mut(&id) {
            Some(row)
                if row.2 == "claimed"
                    && row.5.is_some()
                    && !spawned
                    && row.3.as_deref() == Some(old_lease) =>
            {
                row.3 = Some(new_lease.into());
                1
            }
            _ => 0,
        };
        return Ok((vec![], format!("UPDATE {affected}")));
    }
    if norm == "UPDATE brokkr_queue_entries SET spawned_at = COALESCE(spawned_at, $2) WHERE id = $1::bigint AND status = 'claimed' AND run_id IS NOT NULL AND claimed_by = $3" {
        let id = pi64(params, 0);
        let ts = pstr(params, 1);
        let lease = pstr(params, 2);
        let affected = match db.queue_entries.get(&id) {
            Some(row)
                if row.2 == "claimed"
                    && row.5.is_some()
                    && row.3.as_deref() == Some(lease) =>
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

fn transition_launching(
    db: &mut MockDb,
    id: i64,
    expected_lease: Option<&str>,
    next_status: &str,
) -> SqlRes {
    let affected = match db.queue_entries.get_mut(&id) {
        Some(row)
            if row.2 == "launching"
                && row.5.is_none()
                && expected_lease.is_none_or(|lease| row.3.as_deref() == Some(lease)) =>
        {
            row.2 = next_status.into();
            row.3 = None;
            row.4 = None;
            1
        }
        _ => 0,
    };
    Ok((vec![], format!("UPDATE {affected}")))
}
