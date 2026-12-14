use super::{pi64, pstr, CooldownDbRow, MockDb, ProjEventRow, SqlRes};

pub(super) fn exec_event_log(db: &mut MockDb, norm: &str, params: &[Option<String>]) -> SqlRes {
    if norm
        == "SELECT setval(pg_get_serial_sequence('brokkr_runs', 'list_order'), $1::bigint, true)"
    {
        let next = pi64(params, 0);
        db.run_next_order = next;
        return Ok((vec![vec![Some(next.to_string())]], "SELECT 1".into()));
    }
    if norm.starts_with("INSERT INTO brokkr_runs") {
        return exec_insert_run(db, params);
    }
    if norm == "SELECT feature, created_at, list_order FROM brokkr_runs WHERE run_id = $1" {
        let run_id = pstr(params, 0);
        let rows = db
            .runs
            .get(run_id)
            .map(|(_, f, c)| {
                let order = db.run_orders.get(run_id).copied().unwrap_or(0);
                vec![vec![
                    Some(f.clone()),
                    Some(c.clone()),
                    Some(order.to_string()),
                ]]
            })
            .unwrap_or_default();
        return Ok((rows, "SELECT 1".into()));
    }
    if norm.starts_with("SELECT manifest_json FROM brokkr_runs") {
        let rows = db
            .runs
            .get(pstr(params, 0))
            .map(|(m, _, _)| vec![vec![Some(m.clone())]])
            .unwrap_or_default();
        return Ok((rows, "SELECT 1".into()));
    }
    if norm == "SELECT 1 FROM brokkr_runs WHERE run_id = $1" {
        let rows = if db.runs.contains_key(pstr(params, 0)) {
            vec![vec![Some("1".into())]]
        } else {
            Vec::new()
        };
        return Ok((rows, "SELECT 1".into()));
    }
    if let Some(res) = exec_event_selects(db, norm, params) {
        return res;
    }
    if norm.starts_with("INSERT INTO brokkr_events") {
        return exec_insert_event(db, norm, params);
    }
    if norm.starts_with("UPDATE brokkr_runs SET created_at") {
        let entry = db.runs.get_mut(pstr(params, 0)).expect("existing run");
        entry.2 = pstr(params, 1).into();
        if !pstr(params, 2).is_empty() {
            entry.1 = pstr(params, 2).into();
        }
        return Ok((vec![], "UPDATE 1".into()));
    }
    if norm == "SELECT run_id FROM brokkr_runs ORDER BY run_id ASC" {
        let rows = db.runs.keys().map(|k| vec![Some(k.clone())]).collect();
        return Ok((rows, "SELECT".into()));
    }
    exec_proj(db, norm, params)
}

fn json_doc(raw: &str) -> Option<serde_json::Value> {
    serde_json::from_str::<serde_json::Value>(raw).ok()
}

fn jsonb_event_type(db: &MockDb, run_id: &str, seq: i64) -> Option<Option<String>> {
    let raw = db
        .events_jsonb
        .get(&(run_id.to_string(), seq))
        .and_then(Option::as_deref)?;
    Some(json_doc(raw).and_then(|doc| {
        doc.get("type")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    }))
}

fn exec_event_selects(db: &MockDb, norm: &str, params: &[Option<String>]) -> Option<SqlRes> {
    if norm.starts_with(
        "SELECT stats.cnt, stats.min_seq, t.seq, t.event_hash, t.envelope_json FROM brokkr_runs r CROSS JOIN ( SELECT COUNT(*) AS cnt, MIN(seq) AS min_seq FROM brokkr_events WHERE run_id = $1 ) stats LEFT JOIN",
    ) {
        let run_id = pstr(params, 0);
        if !db.runs.contains_key(run_id) {
            return Some(Ok((vec![], "SELECT 0".into())));
        }
        let range: Vec<_> = db
            .events
            .range((run_id.to_string(), i64::MIN)..=(run_id.to_string(), i64::MAX))
            .collect();
        let count = range.len() as i64;
        let min_seq = range.first().map(|((_, seq), _)| seq.to_string());
        let tip: Vec<_> = range.iter().rev().take(2).collect();
        let rows = if tip.is_empty() {
            vec![vec![Some(count.to_string()), min_seq, None, None, None]]
        } else {
            tip.into_iter()
                .map(|((_, seq), (_, hash, _, _, env))| {
                    vec![
                        Some(count.to_string()),
                        min_seq.clone(),
                        Some(seq.to_string()),
                        Some(hash.clone()),
                        Some(env.clone()),
                    ]
                })
                .collect()
        };
        return Some(Ok((rows, "SELECT".into())));
    }
    if let Some(res) = exec_event_canonical_probes(db, norm, params) {
        return Some(res);
    }
    if norm.starts_with("SELECT seq, event_hash, envelope_json FROM brokkr_events") {
        let run_id = pstr(params, 0);
        let rows = db
            .events
            .iter()
            .filter(|((r, seq), (etype, _, _, _, _))| {
                r == run_id
                    && (!norm.contains("event_type IN (")
                        || matches_candidate_type(db, norm, run_id, *seq, etype))
            })
            .map(|((_, seq), (_, hash, _, _, env))| {
                vec![Some(seq.to_string()), Some(hash.clone()), Some(env.clone())]
            })
            .collect();
        return Some(Ok((rows, "SELECT".into())));
    }
    None
}

fn select_run_event_envelopes(
    db: &MockDb,
    run_id: &str,
    reverse: bool,
    mut pred: impl FnMut(i64, &str) -> bool,
) -> SqlRes {
    let range = db
        .events
        .range((run_id.to_string(), i64::MIN)..=(run_id.to_string(), i64::MAX));
    let mut rows: Vec<_> = range
        .filter(|((_, seq), (etype, _, _, _, _))| pred(*seq, etype))
        .map(|((_, seq), (_, _, _, _, env))| vec![Some(seq.to_string()), Some(env.clone())])
        .collect();
    if reverse {
        rows.reverse();
    }
    Ok((rows, "SELECT".into()))
}

fn matches_candidate_type(db: &MockDb, norm: &str, run_id: &str, seq: i64, etype: &str) -> bool {
    match jsonb_event_type(db, run_id, seq) {
        None => norm.contains("envelope IS NULL"),
        Some(jtype) => {
            jtype.is_some_and(|t| norm.contains(&format!("'{t}'")))
                || norm.contains(&format!("'{etype}'"))
        }
    }
}

fn exec_event_canonical_probes(
    db: &MockDb,
    norm: &str,
    params: &[Option<String>],
) -> Option<SqlRes> {
    if norm.starts_with(
        "SELECT seq, envelope_json FROM brokkr_events WHERE run_id = $1 AND (envelope IS NULL OR (envelope->>'type') IN (",
    ) {
        let run_id = pstr(params, 0);
        return Some(select_run_event_envelopes(db, run_id, true, |seq, etype| {
            matches_candidate_type(db, norm, run_id, seq, etype)
        }));
    }
    if norm == "SELECT envelope_json FROM brokkr_events WHERE run_id = $1 AND seq = 1" {
        let key = (pstr(params, 0).to_string(), 1);
        let rows = db
            .events
            .get(&key)
            .map(|(_, _, _, _, env)| vec![vec![Some(env.clone())]])
            .unwrap_or_default();
        return Some(Ok((rows, "SELECT".into())));
    }
    if norm
        == "SELECT seq, envelope_json FROM brokkr_events WHERE run_id = $1 AND (envelope IS NULL OR (envelope->>'type') = 'run/started' OR event_type = 'run/started') ORDER BY seq ASC"
    {
        let run_id = pstr(params, 0);
        return Some(select_run_event_envelopes(db, run_id, false, |seq, etype| {
            match jsonb_event_type(db, run_id, seq) {
                None => true,
                Some(jtype) => jtype.as_deref() == Some("run/started") || etype == "run/started",
            }
        }));
    }
    exec_checkpoint_and_nul_probes(db, norm, params)
}

fn exec_checkpoint_and_nul_probes(
    db: &MockDb,
    norm: &str,
    params: &[Option<String>],
) -> Option<SqlRes> {
    if norm.starts_with(
        "SELECT seq, envelope_json FROM brokkr_events WHERE run_id = $1 AND (envelope IS NOT NULL AND ((envelope->>'type') = 'effect/checkpointed' OR event_type = 'effect/checkpointed')) AND (md5(COALESCE(",
    ) {
        let run_id = pstr(params, 0);
        let attempt_key = pstr(params, 1);
        let mut rows: Vec<_> = db
            .events
            .range((run_id.to_string(), i64::MIN)..=(run_id.to_string(), i64::MAX))
            .filter(|((_, seq), (etype, _, _, _, _))| {
                let Some(raw) = db
                    .events_jsonb
                    .get(&(run_id.to_string(), *seq))
                    .and_then(Option::as_deref)
                else {
                    return false;
                };
                json_doc(raw).is_some_and(|doc| {
                    let is_cp = doc.get("type").and_then(serde_json::Value::as_str)
                        == Some("effect/checkpointed")
                        || etype == "effect/checkpointed";
                    let att = doc
                        .pointer("/payload/attempt_id")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or("");
                    is_cp && att == attempt_key
                })
            })
            .map(|((_, seq), (_, _, _, _, env))| vec![Some(seq.to_string()), Some(env.clone())])
            .collect();
        for (seq, raw) in &db.force_checkpoint_extra_rows {
            rows.push(vec![Some(seq.to_string()), Some(raw.clone())]);
        }
        return Some(Ok((rows, "SELECT".into())));
    }
    if norm
        == "SELECT seq, envelope_json FROM brokkr_events WHERE run_id = $1 AND envelope IS NULL ORDER BY seq ASC"
    {
        let run_id = pstr(params, 0);
        return Some(select_run_event_envelopes(db, run_id, false, |seq, _| {
            db.events_jsonb
                .get(&(run_id.to_string(), seq))
                .and_then(Option::as_deref)
                .is_none()
        }));
    }

    None
}

fn exec_proj(db: &mut MockDb, norm: &str, params: &[Option<String>]) -> SqlRes {
    if norm.starts_with(
        "SELECT feature, bundle_name, created_at, head_seq, head_hash FROM brokkr_projected_runs",
    ) {
        let rows = db
            .proj_runs
            .get(pstr(params, 0))
            .map(|(f, b, c, s, h)| {
                vec![vec![
                    Some(f.clone()),
                    Some(b.clone()),
                    Some(c.clone()),
                    Some(s.to_string()),
                    Some(h.clone()),
                ]]
            })
            .unwrap_or_default();
        return Ok((rows, "SELECT".into()));
    }
    if norm == "SELECT COUNT(*) FROM brokkr_projected_events" {
        return Ok((
            vec![vec![Some(db.proj_events.len().to_string())]],
            "SELECT 1".into(),
        ));
    }
    if norm.starts_with("SELECT COUNT(*) FROM brokkr_projected_events") {
        let run_id = pstr(params, 0);
        let limit = pi64(params, 1);
        let in_range = norm.contains("seq >= 1");
        let cnt = db
            .proj_events
            .keys()
            .filter(|(r, s)| r == run_id && ((1..=limit).contains(s) == in_range))
            .count();
        return Ok((vec![vec![Some(cnt.to_string())]], "SELECT 1".into()));
    }
    if norm.starts_with("SELECT event_hash FROM brokkr_projected_events") {
        let key = (pstr(params, 0).to_string(), pi64(params, 1));
        let rows = db
            .proj_events
            .get(&key)
            .map(|row| vec![vec![Some(row.4.clone())]])
            .unwrap_or_default();
        return Ok((rows, "SELECT".into()));
    }
    if norm == "SELECT run_id, seq, event_id, event_type, attempt_id, member, event_hash, recorded_at, payload_json FROM brokkr_projected_events ORDER BY run_id, seq" {
        let rows = db
            .proj_events
            .iter()
            .map(|((r, s), row)| {
                let mut columns = vec![Some(r.clone())];
                columns.extend(projected_event_columns(*s, row));
                columns
            })
            .collect();
        return Ok((rows, "SELECT".into()));
    }
    if norm == "SELECT seq FROM brokkr_projected_events WHERE run_id = $1 ORDER BY seq ASC LIMIT 1"
        || norm
            == "SELECT seq FROM brokkr_projected_events WHERE run_id = $1 ORDER BY seq DESC LIMIT 1"
    {
        let run_id = pstr(params, 0);
        let mut range = db
            .proj_events
            .range((run_id.to_string(), i64::MIN)..=(run_id.to_string(), i64::MAX));
        let edge = if norm.contains("DESC") {
            range.next_back()
        } else {
            range.next()
        };
        let rows = edge
            .map(|((_, seq), _)| vec![vec![Some(seq.to_string())]])
            .unwrap_or_default();
        return Ok((rows, "SELECT".into()));
    }
    if norm.starts_with(
        "SELECT seq, event_id, event_type, attempt_id, member, event_hash, recorded_at, payload_json FROM brokkr_projected_events",
    ) {
        let run_id = pstr(params, 0);
        let (start, limit) = (pi64(params, 1), pi64(params, 2));
        let rows = db
            .proj_events
            .range((run_id.to_string(), start)..=(run_id.to_string(), limit))
            .map(|((_, s), row)| projected_event_columns(*s, row))
            .collect();
        return Ok((rows, "SELECT".into()));
    }
    exec_proj_writes(db, norm, params)
}

/// A projected event's columns from `seq` on, as both stream queries select
/// them.
fn projected_event_columns(seq: i64, row: &ProjEventRow) -> Vec<Option<String>> {
    vec![
        Some(seq.to_string()),
        Some(row.0.clone()),
        Some(row.1.clone()),
        row.2.clone(),
        row.3.clone(),
        Some(row.4.clone()),
        Some(row.5.clone()),
        Some(row.6.clone()),
    ]
}

fn exec_proj_writes(db: &mut MockDb, norm: &str, params: &[Option<String>]) -> SqlRes {
    if norm.starts_with("INSERT INTO brokkr_projected_events") {
        let key = (pstr(params, 0).to_string(), pi64(params, 1));
        db.proj_events_jsonb.insert(key.clone(), params[8].clone());
        db.proj_events.insert(
            key,
            (
                pstr(params, 2).into(),
                pstr(params, 3).into(),
                params[4].clone(),
                params[5].clone(),
                pstr(params, 6).into(),
                pstr(params, 7).into(),
                pstr(params, 9).into(),
            ),
        );
        return Ok((vec![], "INSERT 0 1".into()));
    }
    if norm.starts_with("INSERT INTO brokkr_projected_runs") {
        db.proj_runs.insert(
            pstr(params, 0).to_string(),
            (
                pstr(params, 1).into(),
                pstr(params, 2).into(),
                pstr(params, 3).into(),
                pi64(params, 4),
                pstr(params, 5).into(),
            ),
        );
        return Ok((vec![], "INSERT 0 1".into()));
    }
    if norm == "SELECT run_id FROM brokkr_projected_runs UNION SELECT run_id FROM brokkr_projected_events" {
        let ids: std::collections::BTreeSet<_> = db.proj_runs.keys()
            .chain(db.proj_events.keys().map(|(run_id, _)| run_id))
            .collect();
        return Ok((ids.into_iter().map(|id| vec![Some(id.clone())]).collect(), "SELECT".into()));
    }
    if norm == "SELECT run_id, feature, created_at FROM brokkr_projected_runs" {
        let rows = db
            .proj_runs
            .iter()
            .rev()
            .map(|(id, (f, _, c, _, _))| vec![Some(id.clone()), Some(f.clone()), Some(c.clone())])
            .collect();
        return Ok((rows, "SELECT".into()));
    }
    if norm == "SELECT run_id, feature, bundle_name, created_at, head_seq, head_hash FROM brokkr_projected_runs"
    {
        let rows = db
            .proj_runs
            .iter()
            .rev()
            .map(|(id, (f, b, c, seq, h))| {
                vec![
                    Some(id.clone()),
                    Some(f.clone()),
                    Some(b.clone()),
                    Some(c.clone()),
                    Some(seq.to_string()),
                    Some(h.clone()),
                ]
            })
            .collect();
        return Ok((rows, "SELECT".into()));
    }
    if norm == "DELETE FROM brokkr_projected_events" {
        db.proj_events.clear();
        return Ok((vec![], "DELETE 0".into()));
    }
    if norm == "DELETE FROM brokkr_projected_runs" {
        db.proj_runs.clear();
        return Ok((vec![], "DELETE 0".into()));
    }
    exec_coord(db, norm, params)
}

fn exec_coord(db: &mut MockDb, norm: &str, params: &[Option<String>]) -> SqlRes {
    if norm == "SELECT 1 FROM brokkr_queue_entries WHERE id = $1::bigint" {
        let rows = if db.queue_entries.contains_key(&pi64(params, 0)) {
            vec![vec![Some("1".into())]]
        } else {
            Vec::new()
        };
        return Ok((rows, "SELECT".into()));
    }
    if norm.starts_with("INSERT INTO brokkr_queue_entries") {
        if db.force_empty_returning {
            db.force_empty_returning = false;
            return Ok((vec![], "INSERT 0 0".into()));
        }
        db.queue_next_id += 1;
        let id = db.queue_next_id;
        db.queue_entries.insert(
            id,
            (
                pstr(params, 0).into(),
                pi64(params, 1),
                "pending".into(),
                None,
                None,
                None,
                pstr(params, 2).into(),
            ),
        );
        return Ok((vec![vec![Some(id.to_string())]], "INSERT 0 1".into()));
    }
    if norm.starts_with("INSERT INTO brokkr_queue_waits") {
        db.queue_waits
            .insert((pi64(params, 0), pi64(params, 1)), pstr(params, 2).into());
        return Ok((vec![], "INSERT 0 1".into()));
    }
    if norm.starts_with("SELECT e.id, e.status, e.priority, e.payload, e.added_at, e.run_id,")
        && norm.ends_with("WHERE e.id = $1::bigint")
    {
        let id = pi64(params, 0);
        let rows = db
            .queue_entries
            .get(&id)
            .map(|e| vec![queue_entry_snapshot_cols(db, id, e)])
            .unwrap_or_default();
        return Ok((rows, "SELECT".into()));
    }
    if norm == "SELECT awaits, condition FROM brokkr_queue_waits WHERE entry_id = $1::bigint ORDER BY awaits ASC" {
        let id = pi64(params, 0);
        let rows = db
            .queue_waits
            .iter()
            .filter(|((entry_id, _), _)| *entry_id == id)
            .map(|((_, awaits), cond)| vec![Some(awaits.to_string()), Some(cond.clone())])
            .collect();
        return Ok((rows, "SELECT".into()));
    }
    if norm.starts_with("SELECT e.id, e.status, e.priority, e.payload, e.added_at, e.run_id,")
        && norm.contains("WHERE e.status <> 'dropped'")
    {
        let mut items: Vec<_> = db
            .queue_entries
            .iter()
            .filter(|(_, e)| e.2 != "dropped")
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
        let rows = items
            .into_iter()
            .map(|(_, _, id, e)| queue_entry_snapshot_cols(db, id, &e))
            .collect();
        return Ok((rows, "SELECT".into()));
    }
    exec_coord_claims(db, norm, params)
}

fn queue_entry_snapshot_cols(db: &MockDb, id: i64, e: &super::QueueRow) -> Vec<Option<String>> {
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
    ]
}

fn exec_coord_claims(db: &mut MockDb, norm: &str, params: &[Option<String>]) -> SqlRes {
    if norm.starts_with("SELECT entry_id, awaits, condition FROM brokkr_queue_waits") {
        let rows = db
            .queue_waits
            .iter()
            .map(|((e, a), c)| vec![Some(e.to_string()), Some(a.to_string()), Some(c.clone())])
            .collect();
        return Ok((rows, "SELECT".into()));
    }
    if norm.starts_with("SELECT w.awaits, w.condition, e.status, e.run_id") {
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
                ]
            })
            .collect();
        return Ok((rows, "SELECT".into()));
    }
    // Answered, as the claim walk below is, only for SQL that states the
    // predicate applied here.
    if norm.contains("status = 'launching' AND run_id IS NULL AND claimed_by = $1") {
        let lease = pstr(params, 0);
        let rows = db
            .queue_entries
            .iter()
            .find(|(_, e)| e.2 == "launching" && e.5.is_none() && e.3.as_deref() == Some(lease))
            .map(|(&id, _)| vec![vec![Some(id.to_string())]])
            .unwrap_or_default();
        return Ok((rows, "SELECT".into()));
    }
    // The mock applies the keyset and the order below from the params, so it
    // answers only SQL that states the very predicate and order it applies
    // (decision 0071 ruling 9): a changed comparison falls to the
    // unhandled-SQL refusal, never silently served.
    let claim_walk = "priority < $1::bigint OR (priority = $1::bigint AND id > $2::bigint)) \
                      ORDER BY priority DESC, id ASC FOR UPDATE SKIP LOCKED";
    if norm.contains(claim_walk) {
        let after = params[0]
            .as_ref()
            .map(|_| (pi64(params, 0), pi64(params, 1)));
        let rows = db
            .queue_entries
            .iter()
            .filter(|(id, e)| {
                e.2 == "pending"
                    && !db.locked_queue_ids.contains(id)
                    && !db
                        .queue_latches
                        .values()
                        .any(|l| l.0 == **id && l.7.is_none())
            })
            .filter(|(&id, e)| after.is_none_or(|(p, i)| e.1 < p || (e.1 == p && id > i)))
            .min_by_key(|(&id, e)| (std::cmp::Reverse(e.1), id))
            .map(|(&id, e)| (std::cmp::Reverse(e.1), id, e.clone()))
            .map(|(_, id, e)| {
                let pin = db
                    .queue_repins
                    .iter()
                    .rev()
                    .find(|(_, r)| r.0 == id)
                    .map(|(seq, _)| seq.to_string());
                vec![vec![
                    Some(id.to_string()),
                    Some(e.0),
                    Some(e.1.to_string()),
                    Some(e.6),
                    pin,
                ]]
            })
            .unwrap_or_default();
        return Ok((rows, "SELECT".into()));
    }
    exec_coord_claim_updates(db, norm, params)
}

fn exec_coord_claim_updates(db: &mut MockDb, norm: &str, params: &[Option<String>]) -> SqlRes {
    if norm.starts_with("UPDATE brokkr_queue_entries SET status = 'launching'") {
        let e = db
            .queue_entries
            .get_mut(&pi64(params, 0))
            .expect("claimed queue entry");
        e.2 = "launching".into();
        e.3 = Some(pstr(params, 1).into());
        e.4 = Some(pstr(params, 2).into());
        return Ok((vec![], "UPDATE 1".into()));
    }
    if norm.starts_with("UPDATE brokkr_queue_entries SET status = 'claimed'")
        && norm.contains("AND claimed_by = $3")
    {
        let run_id = pstr(params, 0);
        let id = pi64(params, 1);
        let lease = pstr(params, 2);
        let updated = match db.queue_entries.get_mut(&id) {
            Some(e) if e.2 == "launching" && e.5.is_none() && e.3.as_deref() == Some(lease) => {
                e.2 = "claimed".into();
                e.5 = Some(run_id.into());
                1
            }
            _ => 0,
        };
        return Ok((vec![], format!("UPDATE {updated}")));
    }
    if norm.starts_with("UPDATE brokkr_queue_entries SET status = 'pending'")
        && norm.contains("claimed_by = $2")
    {
        let id = pi64(params, 0);
        let lease = pstr(params, 1);
        let updated = match db.queue_entries.get_mut(&id) {
            Some(e) if e.2 == "launching" && e.5.is_none() && e.3.as_deref() == Some(lease) => {
                e.2 = "pending".into();
                e.3 = None;
                e.4 = None;
                1
            }
            _ => 0,
        };
        return Ok((vec![], format!("UPDATE {updated}")));
    }
    exec_cooldowns(db, norm, params)
}

pub(super) fn cooldown_core_cols(c: &CooldownDbRow) -> [Option<String>; 5] {
    [
        Some(c.3.clone()),
        Some(c.4.clone()),
        Some(c.5.to_string()),
        Some(c.6.clone()),
        c.7.map(|v| v.to_string()),
    ]
}

fn exec_cooldowns(db: &mut MockDb, norm: &str, params: &[Option<String>]) -> SqlRes {
    if norm.starts_with("SELECT seq, site, provider, route, until_at, reason")
        && norm.contains("WHERE until_at >")
    {
        let now = pi64(params, 0);
        let rows = db
            .cooldowns
            .iter()
            .filter(|(_, c)| c.5 > now)
            .map(|(&seq, c)| {
                let mut row = vec![Some(seq.to_string()), Some(c.2.clone())];
                row.extend(cooldown_core_cols(c));
                row.push(Some(c.8.to_string()));
                row.push(Some(c.9.to_string()));
                row
            })
            .collect();
        return Ok((rows, "SELECT".into()));
    }
    if norm.starts_with("INSERT INTO brokkr_provider_cooldowns") {
        if db.force_zero_cooldown_insert {
            db.force_zero_cooldown_insert = false;
            return Ok((vec![], "INSERT 0 0".into()));
        }
        let key = (
            pstr(params, 0),
            pi64(params, 1),
            pstr(params, 2),
            pi64(params, 8),
        );
        let dup = db
            .cooldowns
            .values()
            .any(|c| (c.0.as_str(), c.1, c.2.as_str(), c.8) == key);
        if dup {
            return Ok((vec![], "INSERT 0 0".into()));
        }
        db.cooldown_next_seq += 1;
        let seq = db.cooldown_next_seq;
        db.cooldowns.insert(
            seq,
            (
                pstr(params, 0).into(),
                pi64(params, 1),
                pstr(params, 2).into(),
                pstr(params, 3).into(),
                pstr(params, 4).into(),
                pi64(params, 5),
                pstr(params, 6).into(),
                params[7].as_deref().map(|s| s.parse().unwrap()),
                pi64(params, 8),
                pi64(params, 9),
                params
                    .get(10)
                    .and_then(|v| v.as_deref())
                    .map(|s| s.parse().unwrap()),
                params
                    .get(11)
                    .and_then(|v| v.as_deref())
                    .map(|s| s.parse().unwrap()),
            ),
        );
        return Ok((vec![], "INSERT 0 1".into()));
    }
    if norm.starts_with(
        "SELECT provider, route, until_at, reason, retry_after_seconds, recorded_at, held, max_seconds FROM brokkr_provider_cooldowns",
    ) {
        let rows = db
            .cooldowns
            .values()
            .find(|c| {
                (c.0.as_str(), c.1, c.2.as_str(), c.8)
                    == (pstr(params, 0), pi64(params, 1), pstr(params, 2), pi64(params, 3))
            })
            .map(|c| {
                let mut row = cooldown_core_cols(c).to_vec();
                row.push(Some(c.9.to_string()));
                row.push(c.10.map(|v| v.to_string()));
                row.push(c.11.map(|v| v.to_string()));
                vec![row]
            })
            .unwrap_or_default();
        return Ok((rows, "SELECT".into()));
    }
    if let Some(res) = super::worktree_sql::exec_worktrees(db, norm, params) {
        return res;
    }
    super::dispatch_sql::exec_dispatch_and_reconcile(db, norm, params)
}

fn exec_insert_run(db: &mut MockDb, params: &[Option<String>]) -> SqlRes {
    let run_id = pstr(params, 0).to_string();
    if db.runs.contains_key(&run_id) {
        return Err(("23505".into(), "duplicate run_id".into()));
    }
    let order = if params.len() >= 6 {
        pi64(params, 5)
    } else {
        db.run_next_order += 1;
        db.run_next_order
    };
    db.run_orders.insert(run_id.clone(), order);
    db.runs_jsonb.insert(run_id.clone(), params[1].clone());
    db.runs.insert(
        run_id,
        (
            pstr(params, 2).into(),
            pstr(params, 3).into(),
            pstr(params, 4).into(),
        ),
    );
    Ok((vec![], "INSERT 0 1".into()))
}

fn exec_insert_event(db: &mut MockDb, _norm: &str, params: &[Option<String>]) -> SqlRes {
    if let Some(err) = db.force_insert_event_error.take() {
        return Err(err);
    }
    let key = (pstr(params, 0).to_string(), pi64(params, 1));
    if db.events.contains_key(&key) {
        return Err(("23505".into(), "duplicate event".into()));
    }
    if let Some(jsonb_raw) = params[6].as_deref() {
        if jsonb_raw.contains("\\u0000") {
            return Err(("22P05".into(), "unsupported Unicode escape sequence".into()));
        }
    }
    db.events_jsonb.insert(key.clone(), params[6].clone());
    db.events.insert(
        key,
        (
            pstr(params, 2).into(),
            pstr(params, 3).into(),
            pstr(params, 4).into(),
            pstr(params, 5).into(),
            pstr(params, 7).into(),
        ),
    );
    Ok((vec![], "INSERT 0 1".into()))
}
