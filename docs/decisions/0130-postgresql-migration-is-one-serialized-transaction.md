# 0130 — PostgreSQL migration runs in one serialized READ COMMITTED transaction

Status: accepted — operator ruled in chat 2026-12-06
Date: 2026-11-29

Built: built — #1455 (Slice 1: transactional PostgreSQL schema init, READ COMMITTED isolation, 7-table emptiness admission, and pre-commit parity verification)
Amends: 0128

## Context

Decision 0128 ruling 5 introduced `brokkr-store-pg` as a PostgreSQL backend
implementing `EventLog`, `ProjectionStore`, and `CoordinationStore`. When
migrating an existing monolithic SQLite journal (`forge.db`) or local split
store (`fs:<dir>`) into an empty PostgreSQL database via
`brokkr journal migrate --to postgres://<user>@<host>/<db>`, two transactional hazards arise
if schema setup or isolation level are left implicit:

1. Opening `PgStore::connect` before the migration transaction commits DDL,
   `brokkr_pg_schema_meta` rows, and legacy-index drops even when migration is
   subsequently refused (non-empty target) or aborted on parity mismatch.
2. Under a PostgreSQL server or role whose `default_transaction_isolation` is
   `REPEATABLE READ` (or `SERIALIZABLE`), a plain `BEGIN` followed by
   `SELECT pg_advisory_xact_lock(...)` fixes the transaction snapshot *before*
   waiting for the lock. A concurrent second migration with disjoint run IDs
   could therefore observe an empty database after the first migration commits
   and admit a second import.

## Rulings

1. **R1 — Single `READ COMMITTED` transaction with raw connection.**
   `brokkr journal migrate --to postgres://<user>@<host>/<db>` connects via raw
   `PgClient::connect` without committing any upfront DDL and executes the
   entire migration inside one `BEGIN TRANSACTION ISOLATION LEVEL READ COMMITTED`
   transaction serialized by the dedicated migration transaction advisory lock
   (`pg_advisory_xact_lock`). Taking per-statement snapshots after acquiring
   the advisory lock guarantees a waiting concurrent migration always observes
   any preceding committed migration.

2. **R2 — In-transaction schema initialization and 7-table emptiness admission.**
   Schema creation, compatibility checks, legacy-index cleanup, exclusive table
   locks across all seven Brokkr tables (`brokkr_runs`, `brokkr_events`,
   `brokkr_projected_runs`, `brokkr_projected_events`, `brokkr_queue_entries`,
   `brokkr_queue_waits`, `brokkr_provider_cooldowns`), and the 7-table
   emptiness probe all execute inside the migration transaction. Any non-empty
   table refuses with `PgTargetNotEmpty` and rolls back all DDL, metadata, and
   index changes cleanly.

3. **R3 — Pre-commit projection rebuild, cooldown sync, and parity refusal.**
   Run import, projection rebuild, provider cooldown catch-up, and full parity
   verification (manifest JSON, verified event stream, canonical NDJSON,
   persisted `brokkr_projected_events` row count, and deterministic listing
   order) run inside the same transaction before `COMMIT`. Any parity mismatch
   or error rolls back the entire transaction, leaving zero committed tables,
   metadata, or rows.
