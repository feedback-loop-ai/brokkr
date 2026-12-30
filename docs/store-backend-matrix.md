# Store behavior matrix

The tests exercise the coordination ports before the split in #1802.
[Decisions 0148](decisions/0148-slice-2b-store-ports-locks-dispatch-and-operator-parity.md),
[0156](decisions/0156-http-store-and-brokkr-server.md) and
[0183](decisions/0183-a-runs-origin-host-is-stated-by-its-driver-and-kept-by-postgresql-and-served-journals.md)
govern the differences. The [suite](../crates/brokkr-cli/src/verbs/delivery/tests/matrix.rs)
uses a fresh journal per column. Each cell's test identifier is its column
heading under `verbs::delivery::tests::matrix`. The row names the assertion
method within that test. The HTTP columns use a loopback server and an admin
client. Each column has a second connection to the backing store to check
rows and the verified event stream.

Run the matrix and the engine's parking case together.

```sh
cargo test --locked --workspace --lib -- verbs::delivery::tests::matrix no_table_after_a_probe
```

The PostgreSQL columns always use the stateful PostgreSQL wire fixture.
Set `BROKKR_TEST_PG_URL` to repeat both columns against a live database with
permission to create and drop a private schema per column. A blank URL skips
the live run. When the URL omits a password the suite reads `PGPASSWORD`.

| Operation and assertion | SQLite `sqlite` | `fs:` `fs` | PostgreSQL `pg` | HTTP SQLite `http_sqlite` | HTTP `fs:` `http_fs` | HTTP PostgreSQL `http_pg` |
| --- | --- | --- | --- | --- | --- | --- |
| Stale head `stale_head` | HeadMoved | HeadMoved | HeadMoved | HeadMoved | HeadMoved | HeadMoved |
| Lost writer proof `lost_writer` | LockProofLost | LockProofLost | Appends | LockLost | LockLost | Appends |
| Lost claim `claims` | Superseded | Superseded | Superseded | Superseded | Superseded | Superseded |
| Duplicate claim, same lease `claims` | InFlight | InFlight | InFlight | InFlight | InFlight | InFlight |
| Duplicate claim, other worker `claims` | InFlight | InFlight | Empty | InFlight | InFlight | Empty |
| Duplicate run under a standing claim `claims` | RunExists | RunExists | RunExists | RunExists | RunExists | RunExists |
| Pending cooldown `pending_cooldown` | Recovers 1 | Recovers 1 | Atomic | Recovers 1 | Recovers 1 | Atomic |
| Probe hold `probe_hold` | Holds and ends | Holds and ends | ProbeHoldUnstorable | ProbeHoldUnstorable | ProbeHoldUnstorable | ProbeHoldUnstorable |
| Held cooldown round `round` | Written | Written | NoTable | Written | Written | NoTable |
| Lift grant `lifts` | Granted | Granted | LiftUnstorable | Granted | Granted | LiftUnstorable |
| Operator retry on a held wait `operator_lift` | Lift accepted | Lift accepted | LiftUnstorable | Lift accepted | Lift accepted | LiftUnstorable |
| Acknowledge `operators` | Acknowledged | RequiresMonolithicSqlite | RequiresMonolithicSqlite | RequiresMonolithicSqlite | RequiresMonolithicSqlite | RequiresMonolithicSqlite |
| Settle `operators` | Committed, BadRepair | RequiresMonolithicSqlite | RequiresMonolithicSqlite | RequiresMonolithicSqlite | RequiresMonolithicSqlite | RequiresMonolithicSqlite |
| Invalid batch `rollback` | BadHash | BadHash | BadHash | BadHash | BadHash | BadHash |
| Fenced active route `fenced_rollback` | StartHeld | StartHeld | StartHeld | StartHeld | StartHeld | StartHeld |
| Fenced clear route `fenced_rollback` | Sqlite (SQLITE_ERROR), monolithic rollback `sqlite_rollback` | ProjectionLag | FencedAppendRolledBack | Remote (append-envelopes) | ProjectionLag | ProjectionLag |
| Committed projection lag `projection_failure` | ProjectionLag | ProjectionLag | ProjectionLag | ProjectionLag | ProjectionLag | ProjectionLag |
| Caller origin `origin_host` | Retained | Cold | Retained | Retained | Cold | Retained |

## Reading the outcomes

- `HeadMoved` leaves the peer's event at sequence 2. `BadHash` at sequence 3
  rejects the whole batch, including the valid sequence 2. A lost cooldown
  append proof stops SQLite and split stores before the write. HTTP reports
  `HttpStoreError::LockLost("append-envelopes")`. PostgreSQL takes route
  locks and has no cooldown append lock to check.
- `InFlight` names the launching entry. A second worker on PostgreSQL sees
  an empty offer because its lease differs. Linking the run ends the
  launching claim. A subsequent fenced start under that lease returns
  `QueueRefusal::Superseded` and creates no run.
- The pending writer publishes a wait through the event log and leaves
  recovery to the next sync. PostgreSQL commits the wait and its cooldown
  together. All six columns end with one cooldown, no pending marker and a
  second sync that inserts zero rows.
- A local probe hold blocks settlement of its named attempt until ended.
  HTTP refuses new holds even on SQLite. `RoundAppend::NoTable` leaves only the original
  round. The engine's [parking test](../crates/brokkr-runtime/src/engine/cooldown/tests/probe_rounds.rs)
  `engine::cooldown::tests::probe_rounds::no_table_after_a_probe_parks_without_renewing_or_releasing`
  induces that result after a probe holds its route. The engine parks with the
  provider's words, leaves the hold standing and makes no retry.
- `lifts` checks the grant table and handled marker directly. `operator_lift`
  sends `retry` on a separate run with a held wait. On success the journal
  contains `operator/commanded` for `lift` and `operator/accepted`, both
  linked to the grant by command ID. PostgreSQL refuses before either event
  and leaves the five original events and empty grant table intact.
- Under decision 0148 the CLI refuses `acknowledge` and `settle` on ports
  before writing. `OperatorRefusal::RequiresMonolithicSqlite` carries the
  verb and backend. The suite also checks the local SQLite journal for
  accidental fallback. On monolithic SQLite the
  acknowledgement names the exact head. Settlement commits one
  `operator/commanded` and the acknowledgement lapses. The CLI then reports
  `FoldError::BadRepair` while interpreting the settlement as a repair for
  its skipped-annotation report. This existing reporting issue is a follow-up.
- All six paths refuse the active route before appending. On a clear route
  the split store and PostgreSQL face a divergent projection. Direct
  PostgreSQL rolls back the append in the shared transaction. The split
  store and both served paths commit sequence 2 before projection fails.
- SQLite's port fence and the append use one connection. The nested
  transaction fails before writing. HTTP SQLite reports that failure as
  `HttpStoreError::Remote` for `append-envelopes`. This is a follow-up.
  The monolithic engine uses `Store::append_clear`. A trigger fails the
  head update after insertion with `SQLITE_CONSTRAINT_TRIGGER`, and the
  transaction rolls back the event.
- The ordinary lag case checks the committed event on all six paths.
  SQLite's summary has head 2 and folded sequence 1. The split and
  PostgreSQL projections retain their conflicting event.
- A retained caller origin makes a same-host start eligible for reuse.
  Unplaced and foreign starts are cold on every backend. The file log
  retains no origin, including when served.

## Member retry transcripts (#1813, 2026-12-28)

The [runtime retry tests](../crates/brokkr-runtime/src/engine/operator/retry/tests.rs)
start with a panel parked at sequence 6. The committed tests use SQLite and
`fs:`. For this measurement, a temporary harness ran the same assertions
across the six columns above with a second connection to each backing store.
The PostgreSQL runs used the wire fixture. The three race tests passed
(`bash .forge/matrix.sh`, 3 passed, 0 failed). The IDs below are the
observed command IDs, shared by both events in each pair.

| Journal | Accepted at 7–8 | Lost fence at 9–10 | Terminal tip and refusal |
| --- | --- | --- | --- |
| SQLite | `88c5a451-506d-4517-8764-88b899323fb1` | `361998d7-5616-45ee-842b-e671349da8d9` | 9, `AfterTerminal` |
| HTTP SQLite | `f9917583-9810-452e-9674-bfa372e61dec` | `ad1fd5d7-e7a8-4cb6-a438-497748a8c885` | 9, `AfterTerminal` |
| `fs:` | `2cbfd3cf-ee0d-4405-abe7-8e7506f9925d` | `b89994f9-5683-44f8-bd01-e8e088030e49` | 9, `AfterTerminal` |
| HTTP `fs:` | `5b54cb7f-b084-409d-bd21-0a44d9500e7e` | `7a1d4687-9038-44e0-bf9c-2cd4cfade90d` | 9, `AfterTerminal` |
| PostgreSQL fixture | `e333e77a-42a5-4e48-a6b2-dca8a5aaadce` | `4cf3422e-4402-4f20-a99d-48ae370e0950` | 9, `AfterTerminal` |
| HTTP PostgreSQL fixture | `baed0d75-8309-4a63-a05e-a9052544b9b5` | `3e12e59e-a0a8-418c-9283-f0093b8b58fd` | 9, `AfterTerminal` |

- With no peer, `operator/commanded` for member `b` at 7 caused
  `operator/accepted` at 8 with reason `again`.
- When the peer retry took 7–8, the member command at 9 caused
  `operator/rejected` at 10 with reason `lost_fence`. Both attempts used
  the same member command ID. With a peer moving the head on every attempt,
  only the four peer events landed. The last conflict reported
  `JournalMoved` with expected sequence 9 and observed sequence 10.
- When the peer stop took 7–8 and `run/stopped` at 9 recorded `enough`,
  both the racing retry and a fresh retry refused without appending.
