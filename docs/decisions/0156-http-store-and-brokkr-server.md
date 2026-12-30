# 0156 — An HTTP+JSON storage backend and the thin authenticated server that serves one

Status: accepted — operator ruled in chat 2026-12-16
Date: 2026-12-10

Built: built — Slice 2 (`--store https://…` and `brokkr serve`) is built, completing the HTTP store and server.
Amended by: 0089, 0183, 0193, 0199

## Context

Decision 0128 split the journal behind three synchronous storage ports,
`EventLog`, `ProjectionStore` and `CoordinationStore`, and decision 0148
made every runtime path reach them, over `sqlite:`, `fs:` and
`postgres://`. Each of those backends needs the caller to reach the store's
own files or its database: a worker on another machine has no way to a
journal but a shared filesystem or a database login of its own.

#1463 asks for a store a remote worker reaches over HTTPS with a token,
and for the server that serves an existing backend that way. The
alternatives weighed:

- **An async HTTP stack** (hyper, axum, reqwest). Rejected: the ports are
  synchronous (decision 0128 ruling 1), and an async runtime would be the
  workspace's first, for one adapter.
- **gRPC or a bespoke binary protocol.** Rejected: new code generation and
  new dependencies, and no operator can read a request with `curl`.
- **A thin HTTP/1.1 + JSON contract over `ureq`**, already linked for
  `brokkr-bridge`, with a server on `std::net` and `httparse`, already in
  the lockfile under `ureq`. Chosen: no new third-party crate, no async
  runtime, and every request a closed JSON body.

The ports carry three things a request cannot: closures (the claim's
judge, the route fence's append, the cool-down sync's loader), lock guards
whose lifetime is the holder's, and a log handed in by reference to rebuild
a projection from. Each needs a rule for how it crosses the wire without
weakening the fence it carries.

## Rulings

### Ruling 1 — One crate, both sides, above the store

`crates/brokkr-store-http` holds the synchronous `HttpStore` client, which
implements all three ports, and the `Server` that serves any backend of
them. Its workspace dependencies are `brokkr-core` and `brokkr-store`.
The client uses `ureq` and the server uses `httparse` and `rustls`. The CLI
links the crate and the release workflow publishes it with the other stores.

Enforcement: the workspace manifest, `deny.toml`'s one-way graph (the crate
is a named wrapper of `brokkr-core`, `brokkr-store`, `ureq`, `time` and `uuid`), and
`quality/crate-count.json`, which `crates/brokkr-runtime/tests/budgets.rs`
holds the lockfile to.

### Ruling 2 — The `/v1` contract maps one operation to one port method

Every storage operation is one `POST /v1/<port>/<name>` (`event-log`,
`projection`, `queue`, `cooldown`, `lift`, `lock`). Its request is a closed
JSON envelope (`deny_unknown_fields`) of `{locks, expected_log_id, body}` —
optional `locks` carrying the client's held lock proofs (ruling 4.4), optional
`expected_log_id` pinning the expected serving log identity on forwarded
rebuild traffic, and `body` carrying the operation's own closed JSON arguments
(`deny_unknown_fields`) — and its result is one JSON value. The table
of operations, with each path and scope, is written once and read by both
sides. A port type `brokkr-store` gives no serde is mirrored field for
field with a total conversion each way; an instant travels as whole Unix
nanoseconds and a wait as its `ENTRY:CONDITION` text, so a value that does
not convert back is refused at decode. An apply with no manifest omits
the field. An explicit JSON null is a supplied manifest and is refused as
`InvalidManifest(NotAnObject)`. This corrects the unpublished draft, which
encoded absence as null.

A rebuild uses the authenticated read-only `event-log/identity` operation to
get a remote source's serving instance identifier (a non-proxy server issues
one per instance that changes when the server restarts, and a proxy forwards
its upstream's). The destination accepts that identifier only when it serves
the same instance, and carries the accepted identifier in `expected_log_id`
through to forwarded served rebuilds and upstream event-log reads whenever its
own event log is remote, so URL aliases, proxies and split HTTP-log targets
rebuild against the accepted instance inside the projection write transaction.
A server whose own event log is local verifies `expected_log_id` against its
own identity without forwarding it to a remote projection, and a shipped
rebuild that carries `expected_log_id` is refused with `400`. When the source
is local, the rebuild ships the source's verified runs whole. When a remote source's per-instance identifier
does not match the destination's, the rebuild is refused rather than run across
servers. A change to a published body, path or meaning is a `/v2`, never an
edit of `/v1`.

Answers: `200` with the result; `409` with a typed store refusal (ruling
3); `400` for a body or request that does not read; `401`, `403`, `404`,
`405`, `411`, `413`, `431` and `503` for the request itself, each with a
`{"refusal": "…"}` body.

Enforcement: `op.rs`'s table, the closed bodies of `body.rs` and the wire
forms of `wire.rs`, held by the crate's parity tests, which run each
operation over HTTP beside the same call on a journal reached directly and
require the same result.

### Ruling 3 — A store refusal crosses as itself

The refusals a caller branches on travel typed and are rebuilt as the same
`StoreError`: `RunNotFound`, `RunExists`, `HeadMoved`, `AfterTerminal`,
`Contended`, `Clock`, `ProjectionLag`, the chain's refusals, a seat-record
refusal with its settled-member tag, an invalid manifest, `UnknownHead`,
`RowBeforeChain`, `AppendConflict`, `DivergentEventLog`, the run-id refusals,
`SchemaMismatch`, `AlreadyAcknowledged`, and the queue's entry, claim,
route-fence and lift refusals, including the standing latch on `LatchMoved`. `Contended` keeps
the full 128-bit wait in milliseconds and names the client's own operation,
so `is_contention` answers over HTTP as it does locally. Any other refusal
travels as its text and is rebuilt as `HttpStoreError::Remote` inside
`StoreError::Io`: still an error, never a success. Transport, status and
decode failures are `HttpStoreError` variants carried the same way, and a
caller reads one by downcasting, never by its text.

Enforcement: the wire round-trip tests, which send every carried variant
through JSON and back and compare variant and text.

### Ruling 4 — Closures and locks cross without loosening their fences

1. **The judged claim.** The server offers the queue as a claim reads it,
   every candidate deferred so nothing is written; the client judges it;
   the server then claims, and honours each judgement only while the
   candidate it offers inside the claim's own transaction is, whole, the
   one judged at that place. From the first that is not, every candidate
   is deferred. Inside the same transaction the server checks that every
   judgement was used against the same candidate. A changed offer aborts
   before any claim or latch is written and the client judges again. A
   queue that moves under eight rounds ends as `StoreError::Contended`.
   A server backed by another HTTP store applies its final check to one
   upstream offer and leaves retrying a moved offer to the initiating
   client. The upstream backend still verifies the offer inside its
   own transaction.
2. **The route fence.** While a fenced append's closure runs, a fence
   stands for its run on the calling thread, and each append the closure
   makes to that run through the store carries it: the server checks the
   routes clear and appends inside the backend's own fence, in one step,
   reading peers' pending cool-downs from its own event log. A closure that
   returns success without appending through the store is refused
   (`FenceUnused`). The fence is removed when the closure returns or
   unwinds and never applies on another thread. Operator ruling, 2026-12-14:
   split PostgreSQL topologies are supported, not refused — the fenced append
   keeps its guarantee wherever the event log and the coordination tables
   live (another schema, another role, a multi-address target, or a cloned or
   restored cluster): once the fence's lock is lost, the event write either
   commits wholly before the next holder's tenure, or it refuses. Sharing the
   fencing transaction is permitted only on a live session-context proof
   between the two connections (same live server, database, schema and role,
   requiring no privilege beyond table grants); everywhere else the event
   write runs on the event connection fenced by a `brokkr_fence_epochs` row
   bumped on fence acquisition and locked `FOR SHARE` inside the append
   transaction. Operator ruling, 2026-12-15: support only real topologies —
   supported is one `PgStore` whose own event log, projection and coordination
   may live on different schemas, roles or servers as its configuration says
   (including the split topologies of the 2026-12-14 ruling as one store builds
   them), `PgStore::into_dyn_journal`, and `brokkr serve`'s pairing of a store
   with its own coordination. Refused with a typed error
   (`StoreError::UnsupportedTopology` / `TopologyRefusal`): `Journal::new`,
   `Server::with_ports`, or any fenced append over any other mix of separately
   opened PostgreSQL handles (a standalone `PgEventLog`, `PgProjectionStore` or
   `PgCoordinationStore` combined with each other or with another store's
   components), and nested route fences on one thread. Each PostgreSQL
   component carries its owning store's instance identity so mixed handles are
   refused at construction where decidable and at the fenced append otherwise.
   Operator ruling, 2026-12-15 (second): one event log per coordination store —
   a coordination store records the identity of the single event log it serves
   (a server-and-database identity proven as this branch already does, plus the
   schema). The first store that links establishes the binding; a store whose
   event log differs is refused with a typed error (`TopologyRefusal::EventLogMismatch`),
   at connect. A fleet shares both the event log and the coordination store,
   through `brokkr serve`.
3. **The cool-down sync** runs on the server over its own event log. A
   relay forwards the exact runs it checked. It sizes each request including
   its lock proofs. Every scoped sync checks all planned chunks before
   writing, even when the caller holds no locks of its own. The relay may
   hold upstream locks. A read-only check can retry after a transport loss.
   A 413 can shrink the plan for the unwritten suffix. An advertised limit
   that would have admitted the refused request cannot justify a retry at
   that size. If a write loses its reply, the sync stops. A later check
   cannot tell whether that write committed. A partial sync reports only
   the number of confirmed events and chunks.
4. **Locks are held by their connection.** An acquired lock is answered
   with a newline-terminated first line and a connection identifier in
   `X-Brokkr-Lock`. Operator ruling, 2026-12-13: a lost lock refuses by its
   subject — losing a lock's connection refuses later calls from that client
   and every clone of it, on any thread, that touch that lock's subject with
   `LockLost` until the guard drops while calls on other subjects go through,
   and thread identity plays no part in lock proofs. Operator ruling,
   2026-12-13 (second): the server decides which subjects a write touches — the
   client sends every lock proof it holds, each labelled with its subject, in
   the request body rather than a header so there is no header-size limit, and
   the server refuses a write only when the transaction actually touches a
   subject whose proof is lost (including the runs whose pending cool-down
   markers an append's transaction or pending sync reconciles and the cool-down
   append lock it try-locks), letting a write that touches no lost subject go
   through whatever other proofs are lost. The server checks the carried
   identifiers under the same mutex that invalidates an identifier and releases
   its lock when the connection closes. A backend whose run and dispatch locks
   are local files has them held by name in the server, which is its remote
   clients' one way to it. The identifiers change across server restarts.

   A legacy port that cannot check its write transaction refuses a carried
   lost proof before invoking the original method. Remote rebuilds forward
   lost run subjects for the serving transaction to check. A caller-supplied
   rebuild callback must run in that transaction or the port returns a typed
   unsupported error.

   Operator ruling, 2026-12-13: on PostgreSQL, a
   remote holder's run-scoped writes go through the session that holds the
   run's advisory lock, and the dispatch lock's claim steps go through the
   dispatch session, so if that session is gone the write fails with
   `LockLost` and commits nothing, and a committed write is never
   misreported as `LockLost`. A lost commit response instead reports
   `CommitIndeterminate`. The server proves that each dedicated session
   shares the owning store’s live coordination database and lends it only
   the ports with matching live session context. A required write port
   outside that session yields `SplitSessionUnsupported`.
5. **Probe holds** are refused as PostgreSQL refuses them
   (`ProbeHoldUnstorable`), so no probe runs on an HTTP store; a hold taken
   elsewhere is not ended through one (`ProbeHoldUnserved`). Settlement
   checks the named attempts read-only and refuses if any hold still stands.

Enforcement: the claim tests (a moved queue judged again; a growing queue
ending contended), the fence tests over split stores (clear routes written,
cooling routes refused `StartHeld` as directly, a bypassing closure
refused, a fence not leaking to another thread), and the lock tests
(contention, release on drop, busy).

### Addendum to ruling 4 — Checked fenced append (#1811, 2026-12-28)

Status: proposed

The journal and the HTTP server enter the route fence through
`CoordinationStore::append_fenced_checked`. This replaces the public
`fenced_append_handles_cooldown_lock` query. The default refuses a lost
cooldown append proof before a forwarding adapter can run the closure.
PostgreSQL uses route locks alone. The checked operation verifies the
event log and coordination owners before acquiring any route epoch. It
refuses mixed handles even when called directly outside a journal. Each
backend prepares the event log inside the fence before invoking the writer.
HTTP clones share the identity of the client that holds the fence. The
thread records that identity and the run until the callback exits. A second
client cannot append to the fenced run, even on the same server. The client
refuses the write before sending a request. Only a successful append reply
counts as use of the HTTP fence. If the callback catches a refusal and
returns success without such a reply, the fence reports `FenceUnused`.
Separate HTTP clients remain valid for reads and projections. The log and
coordination ports must share a client when entering a checked fence.

The checked operation invalidates a shared transaction on callback failure.
PostgreSQL also marks the transaction for rollback at the failing projection
write, including validation failures and sequence gaps, so a callback cannot
catch the error and commit. This applies from fence entry, before the first
write. An envelope for the fenced run also counts when the caller supplies
a different run ID for an append or projection. A PostgreSQL session
lock belongs to one connection. An unrelated run uses its own connection
and lock checks. The fence refuses that run on its locked connection
with `MixedStoreHandles`. Session projection reads, writes and rebuilds
reuse the transaction holding their connection.

Projections colocated with coordination use its open transaction through
run-lock session ports even when the log is separate. Projections on a
separate database wait for the shared transaction to commit. This includes
callbacks that only project earlier events or append an empty batch.
If that projection fails,
`ProjectionLag` carries the cause and no new committed head.
A shared journal returns the original gap as
the rollback cause. Only a durable append can catch up a missing projection
suffix.

On a split PostgreSQL log the event commits independently. A caller that
catches a projection failure can retry through the committed tip inside the
fence. If the failure remains unresolved, closing the fence reports the
landed event. A callback's `ProjectionLag` suffices only when its run,
sequence and hash match the durable tip. Otherwise `FencedAppendLanded`
preserves the tip and the callback error. Deferred projection errors
identify the actual log batch even if the callback returns an earlier event
or one from a different run.

When a projection lags a durable append, `ProjectionLag` carries the
sequence and hash of the batch's final envelope. A peer can advance the
log before recovery. The caller verifies the committed stream and reconciles
pending waits without repeating the append. The v1 request and refusal forms
stay unchanged. The HTTP append client recovers the head from its sealed
request. A v1 refusal without a matching batch has no head to report.
A retry after a lost reply still carries its original head.

### Ruling 5 — Scoped bearer tokens and a bounded, fail-closed server

Each configured token carries a scope: `read` (queries), `worker` (a
driver's or dispatcher's work: run appends and reads, claims and their
steps, cool-downs, lift grants, locks) or `admin` (everything, the
operator's `enqueue`, `repin`, `import-run-stream` and `rebuild-from`
among it), each covering the ones below it. The server compares the
SHA-256 of a presented token with every configured digest in time that does
not depend on where they differ, and checks the token before the path and
the scope, so a caller without one learns nothing of the contract. A
request is one POST with exactly one `Content-Length` and at most one
`Authorization`, never chunked, its head at most 16 KiB and its body at
most the configured bound (64 MiB by default); a request that does not
arrive within one read wait (30 s) for the complete head and body is
dropped, and connections past the bound (64) are answered busy. Before any
backend sees an append or a new stream, the server verifies its hash chain
from the expected head or from
the start, and the backend then makes every check it makes for a local
caller, the `expected_head` fence among them. Authenticated replies
advertise the request limit in `X-Brokkr-Body-Max`, including a `413` for
an admitted token. The client treats a cached limit as a hint and probes
again on a stale plan.

Enforcement: the HTTP tests (each refusal by its status, each scope by
what it reaches), and the test that a chain is refused before a backend
that would refuse any write is reached.

### Addendum to ruling 5 — Journal subscriptions (#775, 2026-12-29)

Status: proposed

[Decision 0198](0198-durable-journal-subscriptions.md) adds a read-scope
SSE response to a single authenticated POST. Each stream has its own
reader, a page bound and a write deadline. At most half the connection
slots may stream. The other routes retain their existing formats.

### Ruling 6 — Transport security and the token's hygiene

`https://` is the store's scheme. Cleartext `http://` is refused unless
the host is loopback (`127.0.0.0/8`, `[::1]`, `localhost`). A store URL
never carries credentials, a query or a fragment. The client follows no
redirect and reads no proxy from the environment, so the token goes to the
store's own host and nowhere else. Under decision 0012 the token travels
only in the `Authorization` header: it has no `Display`, its `Debug` reads
`Token(<redacted>)`, and no refusal, log line or URL of either side holds
it. The CLI resolves `BROKKR_STORE_TOKEN` through the secrets resolver.
The server requires a certificate and key for non-loopback listeners.

Enforcement: the endpoint tests (each refused URL, the redacted `Debug` of
the token and of the store).

### Ruling 7 — Slice 2 wires it

Slice 2 adds `--store https://…` (and loopback `http://`) to the store
selector, with the token resolved as `BROKKR_STORE_TOKEN` through decision
0012's resolver; adds `brokkr serve` as a `Cmd` variant serving a selected
store with scoped tokens, TLS and the journal's dispatch lock held while it
serves, so no local dispatcher runs beside its clients; and adds the crate
to the release workflow's publish list, dropping `publish = false`.
Operator ruling, 2026-12-13: a SQLite journal file with more than one hard
link (`st_nlink > 1`) is refused by name at every open and every lock
acquisition, checked on the opened descriptor (`fstat`), because SQLite
gives each name its own WAL and can corrupt the database; with hard links
refused, the canonical path is the single lock identity with no external
inode lock directory.
Keep the journal and its lock files in place throughout a dispatcher's
tenure. A cross-directory move or the loss of both sidecars can admit a
second dispatcher. The server checks its tenure at commit or rename, but
a change after the last check can still race the write.

## Consequences

- A remote worker reaches any backend (SQLite, split stores, PostgreSQL)
  through one contract, with the same typed refusals it would get locally.
- A co-located SQLite journal (`OwnedSqlitePorts`) cannot run a fenced
  append's closure inside its coordination transaction, over HTTP as
  directly; the fence works over split stores and PostgreSQL. Monolithic
  SQLite callers keep `Store::append_clear`.
- The server serializes requests on one backend lock; locks and their
  connections stand beside it. A half-open connection holds its lock as a
  dead PostgreSQL session would until the kernel ends it.
- A lock the server holds by name does not contend with a local process
  taking the same journal's file lock; ruling 7's `brokkr serve` closes
  that by holding the journal while it serves.

## Proposed addendum, 2026-12-29

Decision 0199 extends store selection to the remaining run readers and
single-run exchange through the existing authenticated operations.
