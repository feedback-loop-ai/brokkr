//! Provider cool-down lifts and probe records in the queue (decision 0106
//! ruling 3, slice 0106c1): two append-only tables beside
//! `provider_cooldowns`, added in queue storage version 8.
//!
//! `provider_lifts` records each authorized lift grant — one row per
//! authorized `(run, effect, site, round, probe)` under one operator command,
//! naming the provider, route, wait end, operator and reason.
//! `provider_lift_probes` records every probe's start — carrying
//! `cleared_through_seq`, the latest `provider_cooldowns.seq` read in the
//! start's own `Immediate` transaction, and an optional `lift` grant key when
//! the probe consumes a lift — and its answer, naming that start row and
//! `answered_at`. Both tables' instants are Unix seconds (UTC), never text,
//! for the reason version 4's are.

/// Version 8's grant table, by name.
pub(super) const LIFT_TABLE: &str = "provider_lifts";

/// Version 8's probe start/answer table, by name.
pub(super) const LIFT_PROBE_TABLE: &str = "provider_lift_probes";

/// Version 8's unique partial index holding one start per
/// `(probe, site, rounds)`.
pub(super) const LIFT_START_INDEX: &str = "provider_lift_probes_start_once";

/// Version 8's unique partial index holding one start per consumed grant.
pub(super) const LIFT_CONSUMED_INDEX: &str = "provider_lift_probes_lift_once";

/// Version 8's unique partial index holding one answer per start row.
pub(super) const LIFT_ANSWER_INDEX: &str = "provider_lift_probes_answer_once";

/// Version 8's additions (decision 0106 ruling 3, slice 0106c1): append-only
/// `provider_lifts` grant rows and `provider_lift_probes` start and answer
/// rows beside `provider_cooldowns`.
///
/// A grant row authorizes one `(run, effect, site, round, probe)` under its
/// command id, with a unique probe token and a unique `(command_id, run_id,
/// effect_id, site, rounds)` key so one command names a round once. A probe
/// row is either a `'start'` — carrying its probe token, optional consumed
/// `lift` grant, run, effect, site, round, provider, route, the
/// `cleared_through_seq` snapshot taken in its own `Immediate` transaction,
/// and `started_at` — or an `'answer'` naming its `start_seq` and
/// `answered_at`. CHECK constraints tie every column to its kind so an answer
/// carries no snapshot and a start carries no `start_seq`. Three unique
/// partial indexes hold one start per `(probe, site, rounds)`, one consumption
/// per grant, and one answer per start. Both tables are append-only: UPDATE
/// and DELETE raise.
pub(super) const MIGRATION_QUEUE_V8: &str = r#"
CREATE TABLE IF NOT EXISTS provider_lifts (
    seq INTEGER PRIMARY KEY,
    command_id TEXT NOT NULL CONSTRAINT lift_command_named CHECK (length(command_id) > 0),
    run_id TEXT NOT NULL REFERENCES runs(run_id),
    effect_id TEXT NOT NULL CONSTRAINT lift_effect_named CHECK (length(effect_id) > 0),
    site TEXT NOT NULL,
    rounds INTEGER NOT NULL CONSTRAINT lift_rounds_whole
        CHECK (typeof(rounds) = 'integer' AND rounds >= 1),
    probe TEXT NOT NULL UNIQUE CONSTRAINT lift_probe_named CHECK (length(probe) > 0),
    provider TEXT NOT NULL CONSTRAINT lift_provider_named CHECK (length(provider) > 0),
    route TEXT NOT NULL CONSTRAINT lift_route_named CHECK (length(route) > 0),
    until_at INTEGER NOT NULL CONSTRAINT lift_until_is_seconds
        CHECK (typeof(until_at) = 'integer'),
    operator TEXT NOT NULL CONSTRAINT lift_operator_named CHECK (length(operator) > 0),
    reason TEXT NOT NULL CONSTRAINT lift_reason_named CHECK (length(reason) > 0),
    recorded_at INTEGER NOT NULL CONSTRAINT lift_recorded_is_seconds
        CHECK (typeof(recorded_at) = 'integer'),
    UNIQUE (command_id, run_id, effect_id, site, rounds)
);
CREATE TABLE IF NOT EXISTS provider_lift_probes (
    seq INTEGER PRIMARY KEY,
    kind TEXT NOT NULL CONSTRAINT lift_probe_kind_named
        CHECK (kind IN ('start', 'answer')),
    probe TEXT CONSTRAINT lift_probe_token_named
        CHECK (probe IS NULL OR length(probe) > 0),
    lift INTEGER REFERENCES provider_lifts(seq)
        CONSTRAINT lift_probe_lift_whole
        CHECK (lift IS NULL OR (typeof(lift) = 'integer' AND lift >= 1)),
    run_id TEXT REFERENCES runs(run_id),
    effect_id TEXT CONSTRAINT lift_probe_effect_named
        CHECK (effect_id IS NULL OR length(effect_id) > 0),
    site TEXT,
    rounds INTEGER CONSTRAINT lift_probe_rounds_whole
        CHECK (rounds IS NULL OR (typeof(rounds) = 'integer' AND rounds >= 1)),
    provider TEXT CONSTRAINT lift_probe_provider_named
        CHECK (provider IS NULL OR length(provider) > 0),
    route TEXT CONSTRAINT lift_probe_route_named
        CHECK (route IS NULL OR length(route) > 0),
    cleared_through_seq INTEGER CONSTRAINT lift_probe_cleared_whole
        CHECK (cleared_through_seq IS NULL
            OR (typeof(cleared_through_seq) = 'integer' AND cleared_through_seq >= 0)),
    started_at INTEGER CONSTRAINT lift_probe_started_is_seconds
        CHECK (started_at IS NULL OR typeof(started_at) = 'integer'),
    start_seq INTEGER REFERENCES provider_lift_probes(seq)
        CONSTRAINT lift_probe_start_seq_whole
        CHECK (start_seq IS NULL OR (typeof(start_seq) = 'integer' AND start_seq >= 1)),
    answered_at INTEGER CONSTRAINT lift_probe_answered_is_seconds
        CHECK (answered_at IS NULL OR typeof(answered_at) = 'integer'),
    CONSTRAINT lift_probe_columns_match_kind CHECK (
        (kind = 'start'
            AND probe IS NOT NULL
            AND run_id IS NOT NULL
            AND effect_id IS NOT NULL
            AND site IS NOT NULL
            AND rounds IS NOT NULL
            AND provider IS NOT NULL
            AND route IS NOT NULL
            AND cleared_through_seq IS NOT NULL
            AND started_at IS NOT NULL
            AND start_seq IS NULL
            AND answered_at IS NULL)
        OR (kind = 'answer'
            AND probe IS NULL
            AND lift IS NULL
            AND run_id IS NULL
            AND effect_id IS NULL
            AND site IS NULL
            AND rounds IS NULL
            AND provider IS NULL
            AND route IS NULL
            AND cleared_through_seq IS NULL
            AND started_at IS NULL
            AND start_seq IS NOT NULL
            AND answered_at IS NOT NULL)
    )
);
CREATE UNIQUE INDEX IF NOT EXISTS provider_lift_probes_start_once
    ON provider_lift_probes (probe, site, rounds) WHERE kind = 'start';
CREATE UNIQUE INDEX IF NOT EXISTS provider_lift_probes_lift_once
    ON provider_lift_probes (lift) WHERE lift IS NOT NULL;
CREATE UNIQUE INDEX IF NOT EXISTS provider_lift_probes_answer_once
    ON provider_lift_probes (start_seq) WHERE kind = 'answer';
CREATE TRIGGER IF NOT EXISTS provider_lifts_append_only_update
    BEFORE UPDATE ON provider_lifts
    BEGIN SELECT RAISE(ABORT, 'provider lifts are append-only'); END;
CREATE TRIGGER IF NOT EXISTS provider_lifts_append_only_delete
    BEFORE DELETE ON provider_lifts
    BEGIN SELECT RAISE(ABORT, 'provider lifts are append-only'); END;
CREATE TRIGGER IF NOT EXISTS provider_lift_probes_append_only_update
    BEFORE UPDATE ON provider_lift_probes
    BEGIN SELECT RAISE(ABORT, 'provider lift probes are append-only'); END;
CREATE TRIGGER IF NOT EXISTS provider_lift_probes_append_only_delete
    BEFORE DELETE ON provider_lift_probes
    BEGIN SELECT RAISE(ABORT, 'provider lift probes are append-only'); END;
"#;

#[cfg(test)]
mod tests;
