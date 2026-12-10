//! The mock's answers to the provider cool-down statements: the cool-downs
//! in force, a cool-down's insert with its once-per-round refusal, and one
//! cool-down's read. A statement this module does not answer falls through
//! to the worktree and dispatch answers.

use super::{pi64, pstr, CooldownDbRow, MockDb, SqlRes};

pub(super) fn cooldown_core_cols(c: &CooldownDbRow) -> [Option<String>; 5] {
    [
        Some(c.3.clone()),
        Some(c.4.clone()),
        Some(c.5.to_string()),
        Some(c.6.clone()),
        c.7.map(|v| v.to_string()),
    ]
}

pub(super) fn exec_cooldowns(db: &mut MockDb, norm: &str, params: &[Option<String>]) -> SqlRes {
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
