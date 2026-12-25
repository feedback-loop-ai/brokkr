//! The mock's kept page rows (`crate::kept_runs`), and the row types
//! `MockDb` holds whose statements have no module of their own.

use super::{pi64, pstr, MockDb, SqlRes};

/// A queue latch, as the mock holds one.
pub type LatchDbRow = (
    i64,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// A kept row: its format, its folded head, and its two JSON texts.
pub(crate) type KeptDbRow = (i64, i64, String, String, String);

pub(super) fn exec_kept_runs(
    db: &mut MockDb,
    norm: &str,
    params: &[Option<String>],
) -> Option<SqlRes> {
    if norm.starts_with("INSERT INTO brokkr_kept_runs") {
        let row = (
            pi64(params, 1),
            pi64(params, 2),
            pstr(params, 3).to_string(),
            pstr(params, 4).to_string(),
            pstr(params, 5).to_string(),
        );
        let run_id = pstr(params, 0).to_string();
        let ahead = |old: &KeptDbRow| old.0 == row.0 && old.1 > row.1;
        if !db.kept_runs.get(&run_id).is_some_and(ahead) {
            db.kept_runs.insert(run_id, row);
        }
        return Some(Ok((vec![], "INSERT 0 1".into())));
    }
    let whole = norm.starts_with("SELECT r.run_id, k.kept_json FROM brokkr_runs r");
    if !whole && !norm.starts_with("SELECT r.run_id, k.row_json FROM brokkr_runs r") {
        return None;
    }
    let named: Option<Vec<String>> = params
        .get(1)
        .map(|_| serde_json::from_str(pstr(params, 1)).expect("the named runs are JSON"));
    let rows = db
        .runs
        .keys()
        .filter(|run_id| named.as_ref().is_none_or(|named| named.contains(run_id)))
        .map(|run_id| {
            let mut events = db
                .events
                .range((run_id.clone(), i64::MIN)..=(run_id.clone(), i64::MAX));
            let head = events.next_back().map(|((_, seq), row)| (*seq, &row.1));
            let kept = db.kept_runs.get(run_id).filter(|kept| {
                kept.0 == pi64(params, 0) && head.is_some_and(|head| head == (kept.1, &kept.2))
            });
            let text = kept.map(|kept| if whole { &kept.4 } else { &kept.3 });
            vec![Some(run_id.clone()), text.cloned()]
        })
        .collect();
    Some(Ok((rows, "SELECT".into())))
}
