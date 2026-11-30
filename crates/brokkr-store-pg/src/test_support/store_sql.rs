use super::{pi64, pstr, CooldownDbRow, MockDb, SqlRes};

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
    if norm.starts_with("SELECT seq, event_hash, envelope_json FROM brokkr_events") {
        let run_id = pstr(params, 0);
        let rows = db
            .events
            .iter()
            .filter(|((r, _), _)| r == run_id)
            .map(|((_, seq), (_, hash, _, _, env))| {
                vec![Some(seq.to_string()), Some(hash.clone()), Some(env.clone())]
            })
            .collect();
        return Ok((rows, "SELECT".into()));
    }
    if norm.starts_with("INSERT INTO brokkr_events") {
        if let Some(err) = db.force_insert_event_error.take() {
            return Err(err);
        }
        let key = (pstr(params, 0).to_string(), pi64(params, 1));
        if db.events.contains_key(&key) {
            return Err(("23505".into(), "duplicate event".into()));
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
        return Ok((vec![], "INSERT 0 1".into()));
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
                vec![
                    Some(r.clone()),
                    Some(s.to_string()),
                    Some(row.0.clone()),
                    Some(row.1.clone()),
                    row.2.clone(),
                    row.3.clone(),
                    Some(row.4.clone()),
                    Some(row.5.clone()),
                    Some(row.6.clone()),
                ]
            })
            .collect();
        return Ok((rows, "SELECT".into()));
    }
    if norm.starts_with(
        "SELECT seq, event_id, event_type, attempt_id, member, event_hash, recorded_at, payload_json FROM brokkr_projected_events",
    ) {
        let run_id = pstr(params, 0);
        let limit = pi64(params, 1);
        let rows = db
            .proj_events
            .iter()
            .filter(|((r, s), _)| r == run_id && *s <= limit)
            .map(|((_, s), row)| {
                vec![
                    Some(s.to_string()),
                    Some(row.0.clone()),
                    Some(row.1.clone()),
                    row.2.clone(),
                    row.3.clone(),
                    Some(row.4.clone()),
                    Some(row.5.clone()),
                    Some(row.6.clone()),
                ]
            })
            .collect();
        return Ok((rows, "SELECT".into()));
    }
    exec_proj_writes(db, norm, params)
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
    if norm.starts_with(
        "SELECT id, status, priority, payload, added_at, run_id FROM brokkr_queue_entries",
    ) {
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
            .map(|(_, _, id, e)| {
                vec![
                    Some(id.to_string()),
                    Some(e.2),
                    Some(e.1.to_string()),
                    Some(e.0),
                    Some(e.6),
                    e.5,
                ]
            })
            .collect();
        return Ok((rows, "SELECT".into()));
    }
    exec_coord_claims(db, norm, params)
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
            .filter(|(id, e)| e.2 == "pending" && !db.locked_queue_ids.contains(id))
            .filter(|(&id, e)| after.is_none_or(|(p, i)| e.1 < p || (e.1 == p && id > i)))
            .min_by_key(|(&id, e)| (std::cmp::Reverse(e.1), id))
            .map(|(&id, e)| (std::cmp::Reverse(e.1), id, e.clone()))
            .map(|(_, id, e)| {
                vec![vec![
                    Some(id.to_string()),
                    Some(e.0),
                    Some(e.1.to_string()),
                    Some(e.6),
                ]]
            })
            .unwrap_or_default();
        return Ok((rows, "SELECT".into()));
    }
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
    exec_cooldowns(db, norm, params)
}

fn cooldown_core_cols(c: &CooldownDbRow) -> [Option<String>; 5] {
    [
        Some(c.3.clone()),
        Some(c.4.clone()),
        Some(c.5.to_string()),
        Some(c.6.clone()),
        c.7.map(|v| v.to_string()),
    ]
}

fn exec_cooldowns(db: &mut MockDb, norm: &str, params: &[Option<String>]) -> SqlRes {
    if norm.starts_with("SELECT seq, site, provider, route, until_at, reason") {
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
            ),
        );
        return Ok((vec![], "INSERT 0 1".into()));
    }
    if norm.starts_with(
        "SELECT provider, route, until_at, reason, retry_after_seconds, recorded_at FROM brokkr_provider_cooldowns",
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
                vec![row]
            })
            .unwrap_or_default();
        return Ok((rows, "SELECT".into()));
    }
    Err(("42601".into(), format!("unhandled mock sql: {norm}")))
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
