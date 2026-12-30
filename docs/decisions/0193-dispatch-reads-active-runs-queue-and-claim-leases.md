# 0193 — Dispatch reads active runs, active queue entries and local claim leases

Status: proposed
Date: 2026-12-27
Built: built
Amends: 0131, 0156

## Context

A dispatch pass over HTTPS can ask for a verified stream and a claim lease
for each historical run, and a spawn check for each historical claim. Issue
#1792 reports a pass taking over 90 seconds on a journal of roughly 5,351
runs and 2.9 million events. The log and coordination ports can narrow
those reads before sending the results to the dispatcher.

## Rulings

1. `EventLog::list_active_run_ids` lists started runs without a concluding
   event. PostgreSQL selects the first stored row of each nonempty stream
   and possible conclusions in one query. The terminal predicate includes
   rows with a null JSONB envelope. The canonical envelope determines the
   event kind. The capacity census still verifies and folds each candidate
   and counts only `Running` runs. This keeps the admission decision with the
   engine, including the treatment of runs awaiting an operator.

2. `CoordinationStore::list_active_queue` lists pending, held, launching and
   unspawned claimed entries in dispatch order. PostgreSQL reads entries,
   their waits and the realm claim marks under one repeatable-read snapshot.
   The wait filter applies to the entry that owns the wait. Its prerequisite
   may already have spawned. Reconciliation checks the spawn record again for
   each surviving claim because a driver may have started since the listing.

3. `EventLog::find_run_by_claim_lease` returns the IDs of all runs carrying
   the exact local lease in run-list order. A dispatch worker can claim
   several entries in one generation. Recovery still checks the entry and
   generation in each candidate's manifest under decision 0148. PostgreSQL
   adds a partial index on non-null `brokkr_runs.claim_lease` on writable
   initialization. The lookup also works on older read-only journals.

4. The three reads are subjectless read-scope operations under `/v1`.
   A client receiving a 404 for one of these paths uses the original port
   reads for that operation. Other refusals propagate. Backends without
   specialized queries use the same scans. The full listings remain available
   to callers that need journal or queue history.

## Addendum — 2026-12-28, proposed (#1792)

Before a start or conclusion can change the active set, PostgreSQL checks
each candidate's positive sequence and stored hash against the canonical
envelope. It verifies the run ID, schema version and recomputed hash. A
mismatch refuses the listing with a chain error. The index can skip
intervening events, so the capacity census still checks chain continuity
when it reads a candidate's stream.

A claimed row with a null or empty run ID represents a launch. The active
snapshot includes it and its waits even if it carries a spawn timestamp.
Both claim and reconciliation links refuse an empty run ID. A spawn mark
requires a nonempty run ID, including when the caller pins the claim.

## Addendum — 2026-12-28, proposed (#1792)

PostgreSQL verifies the first candidate against the empty head, including
the zero predecessor hash. A scan using the original port reads verifies
each complete chain from the empty head before using a start or conclusion.
This also covers the HTTP fallback for older servers.

The current dispatcher can reconcile a claimed row with a null or empty
run ID just as it reconciles a stranded launch. It links the recovered run
or returns the entry to pending with a null run ID. Both transitions clear
any spawn timestamp because the missing link prevents attributing that mark
to a run. Adoption requires a nonempty run ID with or without a pin.

## Addendum — 2026-12-28, proposed (#1792)

Every nonempty stream must open with a verified run start. The scan and
PostgreSQL use the fold's opening rule and return its refusal for a different
first event. A manifest alone remains outside the active set.

PostgreSQL reads every first row by sequence and selects possible conclusions
with the terminal predicate. One statement supplies each later candidate's
predecessor hash from the same run and snapshot. A missing predecessor or
broken link refuses the listing. The same check applies to sparse seat
candidates. Active IDs follow the database's run order.

Writable opens replace the raw lease index with a fixed-width MD5 key.
Exact lease equality resolves any digest collision. Active queue reads
exclude dropped entries and linked claims with a spawn mark. Other statuses
reach the state decoder. Reconciliation accepts a null or empty link for
both launching and claimed entries.

## Addendum — 2026-12-28, accepted by the operator (#1792)

The operator accepted the following verification boundary for PostgreSQL
`EventLog::list_active_run_ids`. The query takes the minimum stored sequence
of every nonempty stream with `DISTINCT ON (run_id)` ordered by `run_id, seq ASC`.
It unions those keys with the terminal candidates. Each stream must begin
at `seq = 1` with a sealed `RunStarted` linked to the zero hash. A missing
start sequence returns `ChainError::SeqGap` with `expected = 1`.

For each terminal candidate PostgreSQL checks the run ID, schema version,
stored hash and recomputed canonical hash. It checks the link to the stored
hash at `seq - 1` in the same stream and snapshot. For a settled stream
ending at sequence N, the census deliberately skips decoding and rehashing
interior non-terminal envelopes at `seq = 2..N-2` outside the candidate set.
`load_verified` and `brokkr journal verify` check the full chain, including
those interior events. The capacity census calls `load_verified` and folds
every active candidate before counting running runs.

The query returns at most one first row per nonempty stream plus the rows
matching the terminal predicate, including null JSONB envelopes. Remote
dispatch avoids transferring and verifying every settled event. PostgreSQL
can still visit every event key with a `Unique` over a primary-key index scan
or scan the table. The number of rows returned therefore bounds the census
work in Rust. Database work can grow with the total event count.

To measure that work, run `EXPLAIN (ANALYZE, BUFFERS)` on the census query
with a fixed number of settled runs and increasing numbers of ordinary
non-terminal events per run. Compare actual rows and loops below `Unique`,
heap fetches and buffer counts as well as output rows. The plan and timings
remain unmeasured.

A writer that falls back to schema checks after a DDL permission refusal
rejects a stale raw claim lease index. The lease index uses `md5(claim_lease)`
to bound the key size. An `INCLUDE` column carrying the raw lease also makes
the index stale because it stores the full token in each index tuple.
Writable opens use the primary key for first-row selection and omit the
old partial index on `seq = 1`.
