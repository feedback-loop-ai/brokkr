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
        "SELECT realm, MIN(id) FROM brokkr_queue_entries WHERE status IN ('pending', 'held', 'launching') OR (status = 'claimed' AND COALESCE(run_id, '') = '') GROUP BY realm" => {
            let mut oldest = std::collections::BTreeMap::new();
            for (id, _) in db.queue_entries.iter().filter(|(_, row)| waiting(row)) {
                oldest.entry(db.queue_realms.get(id).cloned()).or_insert(*id);
            }
            oldest
                .into_iter()
                .map(|(realm, id)| vec![realm, Some(id.to_string())])
                .collect()
        }
        "SELECT id, payload FROM brokkr_queue_entries WHERE realm IS NULL ORDER BY id ASC" => db
            .queue_entries
            .iter()
            .filter(|(id, _)| !db.queue_realms.contains_key(id))
            .map(|(id, row)| vec![Some(id.to_string()), Some(row.0.clone())])
            .collect(),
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
