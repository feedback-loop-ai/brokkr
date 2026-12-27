# 0183 — A run's origin host is stated by the process that drives it, and PostgreSQL and served journals keep it

Status: proposed
Date: 2026-12-26
Built: built
Amends: 0030, 0156
Supersedes in part: 0148

## Context

Decision 0030 offers a seat the session its own earlier attempt opened
only where the run is still driven from the machine and account that
started it. The store answers that from `runs.origin_host`, a column
beside the chain that `create_run` writes and an import leaves `NULL`.

Decision 0148 ruling 3 then made the answer a constant on every backend
but monolithic SQLite: `EngineStore::started_here` returned `Ok(false)` for
`fs:`, `postgres://` and, since decision 0156, `https://`. It was the safe
boundary to ship Slice 2B behind, and it has a price that issue #1795
reports: no seat of a run journaled in PostgreSQL or behind `brokkr serve`
ever rejoins a session. Every retry and every re-entry spawns cold, on the
plateau decision 0030 measured at about 75% cached input against 88–96%
on a rejoined thread.

Reading the code for #1795 found a second fact. `SqlitePorts`, the port a
served `sqlite:` journal is reached through, asked for the fingerprint of
its own process when it created a run. Behind `brokkr serve` that process
is the server, so a run a remote worker started was recorded as started on
the server's host. An engine on that host driving the same run through
`--db` would have been told the run was its own and offered a session
opened on another machine.

The alternatives weighed:

- **Leave the constant.** Safe, and the cost above stays on every
  PostgreSQL and served run.
- **Answer `true` on a decoupled backend.** A PostgreSQL store is shared by
  many hosts by design, so this hands one host's session to another. It is
  the failure decision 0030 ruling 4 exists to prevent.
- **Journal the origin in an event.** Decision 0030 already declined this:
  the origin is a fact about where a journal is driven from, not about the
  run, and decision 0027 keeps an adopted run indistinguishable inside the
  chain.
- **Let the backend name the origin** (the connection's peer, or the
  server's own host). Neither is the machine and account that hold the
  provider credential, and the second is the defect described above.
- **Have the driving process state its origin, and keep it beside the
  run.** Chosen.

## Rulings

1. **The process that drives a run states its origin, and a port never
   names one of its own.** `EventLog::create_run_from` creates a run as
   `create_run_with_events` or `create_run_with_events_fenced` does and
   records the origin it is handed, in the same unit of work.
   `Journal::start_run` and `Journal::start_run_fenced`, which only a
   driving engine calls, state this process's fingerprint, asked before the
   backend's unit of work begins. Every other way a run comes to exist
   through a port records none: `create_run`, `create_run_with_events`,
   `create_run_with_events_fenced`, `import_run_stream` and a migration.
   `SqlitePorts` no longer asks for its holder's fingerprint. Monolithic
   SQLite's own `Store::create_run` and `Store::start_run` are unchanged:
   their caller is the driving process.
   **Enforcement binding:**
   `ports::tests::origin::a_journal_records_its_own_origin_and_a_port_records_only_the_one_it_is_told`
   and `a_fenced_start_records_the_lease_and_the_origin_in_one_run_row` in
   `brokkr-store`.

2. **`started_here` is one comparison on every backend.** A run is started
   here only when its recorded origin and this process's fingerprint are
   both known and equal (`origin::same_origin`). `Store::started_here` and
   the new `Journal::started_here` both answer by it, and
   `EngineStore::started_here` asks the journal on a decoupled backend
   instead of answering `Ok(false)`. This is the part of decision 0148
   ruling 3 that is no longer in force; its `record_seat_tree` half stands.
   A backend that keeps no origin answers `None` through the port's
   default, which equals nothing. `fs:` is such a backend today.
   **Enforcement binding:**
   `engine::dispatch::remote_journal_tests::a_retry_over_a_port_journal_rejoins_its_session_only_where_the_run_started`
   in `brokkr-runtime`, which drives a two-attempt seat over a port journal
   and reads what its driver was offered: the session on the host that
   started the run, nothing for another host's run, nothing for a `NULL`
   origin.

3. **PostgreSQL keeps the origin in `brokkr_runs.origin_host`, at schema
   version 7.** The column is nullable text, written inside the transaction
   that inserts the run. The step from version 6 is one
   `ALTER TABLE brokkr_runs ADD COLUMN IF NOT EXISTS origin_host TEXT` on
   the event log's next writable open. A run that predates the column keeps
   `NULL` and spawns cold for the rest of its life: nothing is backfilled,
   because no one can say afterwards where such a run was driven from. As
   at every earlier version step, a read-only open refuses a version 6
   store until a writable open has migrated it, and a brokkr that expects
   version 6 refuses a version 7 store.
   **Enforcement binding:** `origin_tests` in `brokkr-store-pg`:
   `a_run_started_over_postgres_is_started_here_only_for_the_host_that_drives_it`,
   `postgres_records_only_a_stated_origin_and_only_with_its_run`,
   `a_fenced_postgres_start_records_the_lease_and_the_origin` and
   `a_version_6_store_gains_the_origin_column_and_its_runs_stay_unplaced`.

4. **The `/v1` contract gains three operations, and changes none.**
   `event-log/create-run-from` and `event-log/create-run-fenced-from`
   (worker scope) carry `{"create": <the body of the same creation with no
   origin>, "origin_host": "<the caller's fingerprint>"}`, closed;
   `event-log/run-origin-host` (read scope) takes a run and answers its
   recorded origin or `null`. Each touches the lock subjects and rides the
   lock session of its sibling without an origin. The server hands the
   backend the origin the caller stated and never its own, so a proxy
   forwards it unchanged. The published paths, bodies and meanings of
   decision 0156 ruling 2 are untouched, which is why these are additions
   to `/v1` and not a `/v2`.
   A server that predates the operations answers 404 before it reads a body
   or writes anything. The client then creates the run through the
   published operation with no origin, and reads an unanswered
   `run-origin-host` as none. The run starts, and it is offered no session.
   **Enforcement binding:** `tests::origin` in `brokkr-store-http`, with
   `tests::http::an_origin_creation_is_a_closed_body_that_names_its_origin`,
   the scope and lock-subject tables that enumerate every operation, and
   `server_routes_fenced_create_projection_and_cooldown_through_session_ports`.

5. **Everything that cannot prove the same host stays closed.** No session
   is offered when the recorded origin is another host's; when it is
   `NULL` (an imported, migrated or adopted run, a run created before the
   backend kept one, a run created through an operation that carries none,
   a run started through a server that predates ruling 4); when this
   installation cannot identify itself; and on a backend that keeps no
   origin. A cold spawn is the whole cost in every one of these cases.
   **Enforcement binding:** the tests named under rulings 1 to 4 each
   assert the closed answer beside the open one.

## Consequences

- A seat of a run journaled in PostgreSQL, or behind `brokkr serve` over a
  `sqlite:` or `postgres://` journal, rejoins its session on a retry and on
  a re-entry when the engine that continues the run is on the host and
  account that started it. Runs that exist before the upgrade stay cold.
- A served `sqlite:` journal no longer records its server as the place a
  remote worker's run was started.
- The first writable open by this brokkr moves a PostgreSQL store to
  schema version 7. Hosts that share the store upgrade together, as for
  versions 4, 5 and 6.
- **Known and bounded.** The origin is a token its writer states, and the
  check is equality with a local fingerprint. It is not authentication: a
  worker token that may create a run may state any origin for it, as a
  writer of a SQLite journal file always could. And two machines cloned
  with one machine id and one home path compare equal; on a shared
  PostgreSQL store that needs no copied file to matter. Decision 0030's
  last step is unchanged and still the driver's: fail closed on a session
  handle the harness does not recognise.
- `fs:` journals keep no origin and stay cold. Keeping one there is a
  separate change to the split layout's run metadata.

## Questions this leaves with the operator

1. Ruling 4 reads decision 0156 ruling 2's "a change to a published body,
   path or meaning is a `/v2`" as governing changes, not additions. If an
   added operation is also a `/v2`, the three operations move there and
   the fallback in ruling 4 becomes the version negotiation.
2. Whether `fs:` should keep an origin too.
