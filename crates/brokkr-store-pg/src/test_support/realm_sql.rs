//! The mock's answers to decision 0152's statements: each entry's realm and
//! claim mark, the realms waiting and their latest claims, and schema
//! version 5's fill. Each is answered only for the exact SQL that states
//! the predicate applied here, so a changed statement falls to the
//! unhandled-SQL refusal rather than being silently served.

use super::{pi64, MockDb, QueueRow, SqlRes};

/// Is `row` waiting: pending, held, launching, or claimed with no run?
pub(super) fn waiting(row: &QueueRow) -> bool {
    matches!(row.2.as_str(), "pending" | "held" | "launching")
        || (row.2 == "claimed" && row.5.as_deref().is_none_or(str::is_empty))
}

/// Does entry `id` stand in the realm `realm` names, `None` for none?
pub(super) fn in_realm(db: &MockDb, id: i64, realm: Option<&str>) -> bool {
    db.queue_realms.get(&id).map(String::as_str) == realm
}

pub(super) fn exec_realms(
    db: &mut MockDb,
    norm: &str,
    params: &[Option<String>],
) -> Option<SqlRes> {
    let rows = match norm {
        "SELECT realm, MAX(claim_mark) FROM brokkr_queue_entries WHERE claim_mark IS NOT NULL GROUP BY realm" => {
            let mut latest = std::collections::BTreeMap::new();
            for (id, mark) in &db.queue_claim_marks {
                let realm = db.queue_realms.get(id).cloned();
                let at = latest.entry(realm).or_insert(*mark);
                *at = (*at).max(*mark);
            }
            latest
                .into_iter()
                .map(|(realm, mark)| vec![realm, Some(mark.to_string())])
                .collect()
        }
        "SELECT realm, MIN(id), MAX(id) FROM brokkr_queue_entries WHERE status IN ('pending', 'held', 'launching') OR (status = 'claimed' AND COALESCE(run_id, '') = '') GROUP BY realm" => {
            let mut bounds = std::collections::BTreeMap::new();
            for (&id, _) in db.queue_entries.iter().filter(|(_, row)| waiting(row)) {
                let (_, newest) = bounds.entry(db.queue_realms.get(&id).cloned()).or_insert((id, id));
                *newest = id;
            }
            bounds
                .into_iter()
                .map(|(realm, (oldest, newest))| vec![realm, Some(oldest.to_string()), Some(newest.to_string())])
                .collect()
        }
        sql if sql.starts_with("SELECT e.id, e.payload, latest.payload, original.finding ") => {
            return Some(migration_rows(db, sql));
        }
        "UPDATE brokkr_queue_entries SET realm = $2 WHERE id = $1::bigint" => {
            let realm = params[1].clone().expect("a filled realm");
            db.queue_realms.insert(pi64(params, 0), realm);
            return Some(Ok((vec![], "UPDATE 1".into())));
        }
        _ => return None,
    };
    Some(Ok((rows, "SELECT".into())))
}

/// The claim's mark: one past every mark written.
pub(super) fn mark_claim(db: &mut MockDb, id: i64) {
    let next = db.queue_claim_marks.values().max().copied().unwrap_or(0) + 1;
    db.queue_claim_marks.insert(id, next);
}

fn migration_rows(db: &MockDb, sql: &str) -> SqlRes {
    let ordering = sql.split_once(
        "AND released_by = first_pin.operator AND released_reason = first_pin.reason ORDER BY seq ",
    );
    let newest_first = match ordering.map(|(_, tail)| tail) {
        Some("ASC LIMIT 1 ) original ON TRUE WHERE e.realm IS NULL ORDER BY e.id ASC") => false,
        Some("DESC LIMIT 1 ) original ON TRUE WHERE e.realm IS NULL ORDER BY e.id ASC") => true,
        _ => return Err(("0A000".into(), format!("unhandled realm migration: {sql}"))),
    };
    let rows = db
        .queue_entries
        .iter()
        .filter(|(id, _)| !db.queue_realms.contains_key(id))
        .map(|(&id, row)| migration_row(db, id, &row.0, newest_first))
        .collect();
    Ok((rows, "SELECT".into()))
}

fn migration_row(db: &MockDb, id: i64, payload: &str, newest_first: bool) -> Vec<Option<String>> {
    let mut pins = db.queue_repins.values().filter(|pin| pin.0 == id);
    let first = pins.next();
    let latest = pins.next_back().or(first);
    let finding = first.and_then(|pin| {
        let mut released = db.queue_latches.values().filter(|latch| {
            latch.0 == id
                && latch.5.as_ref() == Some(&pin.2)
                && latch.6.as_ref() == Some(&pin.3)
                && latch.7.as_ref() == Some(&pin.4)
        });
        if newest_first {
            released.next_back()
        } else {
            released.next()
        }
    });
    vec![
        Some(id.to_string()),
        Some(payload.to_string()),
        latest.map(|pin| pin.1.clone()),
        finding.map(|latch| latch.1.clone()),
    ]
}
