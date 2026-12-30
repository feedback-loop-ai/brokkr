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
    let whole = norm.starts_with("SELECT r.run_id, k.kept_json, k.folded_seq");
    let heads = norm.starts_with("SELECT r.run_id, h.seq, h.event_hash");
    if !heads && !whole && !norm.starts_with("SELECT r.run_id, k.row_json, k.folded_seq") {
        return None;
    }
    let named: Option<Vec<String>> = params.get(usize::from(!heads)).map(|value| {
        serde_json::from_str(value.as_deref().unwrap()).expect("the named runs are JSON")
    });
    let rows = db
        .runs
        .keys()
        .filter(|run_id| named.as_ref().is_none_or(|named| named.contains(run_id)))
        .map(|run_id| {
            let mut events = db
                .events
                .range((run_id.clone(), i64::MIN)..=(run_id.clone(), i64::MAX));
            let last = events.next_back();
            let head = last.map(|((_, seq), row)| (*seq, &row.1));
            if heads {
                return Ok(vec![
                    Some(run_id.clone()),
                    head.map(|h| h.0.to_string()),
                    head.map(|h| h.1.clone()),
                ]);
            }
            let kept = db.kept_runs.get(run_id).filter(|kept| {
                kept.0 == pi64(params, 0)
                    && head.is_some_and(|head| head == (kept.1, &kept.2))
                    && (!norm.contains("octet_length(k.row_json) <=")
                        || kept.3.len() <= crate::kept_runs::FLEET_ROW_BYTES)
            });
            let text = kept.map(|kept| if whole { &kept.4 } else { &kept.3 });
            let mut row = vec![
                Some(run_id.clone()),
                text.cloned(),
                kept.map(|k| k.1.to_string()),
                kept.map(|k| k.2.clone()),
            ];
            if norm.contains("CASE WHEN k.folded_seq IS NOT NULL AND") {
                let wait = last.filter(|_| kept.is_some()).map(|(key, event)| {
                    let index = db.events_jsonb.get(key).and_then(Option::as_deref);
                    wait_head(&event.4, index)
                });
                return wait.transpose().map(|head| {
                    row.push(head.flatten());
                    row
                });
            }
            Ok(row)
        })
        .collect::<Result<_, _>>();
    Some(rows.map(|rows| (rows, "SELECT".into())))
}

fn wait_head(text: &str, index: Option<&str>) -> Result<Option<String>, (String, String)> {
    let indexed = index
        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .is_some_and(|event| event.pointer("/payload/waits").is_some());
    if !indexed && (index.is_some() || !text.contains("\"waits\"")) {
        return Ok(None);
    }
    let mut event = match serde_json::from_str::<brokkr_core::EventEnvelope>(text) {
        Ok(event) => event,
        Err(error) if error.is_data() => return Ok(Some(String::new())),
        Err(error) => return Err(("22P02".into(), error.to_string())),
    };
    let Some(waits) = event.payload.get("waits") else {
        return Ok(indexed.then(String::new));
    };
    let mut payload = serde_json::json!({"waits": waits});
    if event.payload.get("refused").is_some() {
        payload["refused"] = true.into();
    }
    event.payload = payload;
    event.causation_id = None;
    event.attempt_id = None;
    event.correlation_id.clear();
    event.event_id.clear();
    event.recorded_at.clear();
    event.previous_hash.clear();
    let body = serde_json::to_string(&event).unwrap();
    Ok(Some(if body.len() <= crate::kept_runs::FLEET_WAIT_BYTES {
        body
    } else {
        String::new()
    }))
}
