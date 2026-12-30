# 0131 — The runtime's store ports arrive in two slices, and a PostgreSQL claim is judged, leased and skips locked rows

Status: proposed
Date: 2026-11-30

Built: built
Amends: 0128
Amended by: 0148, 0193

## Context

Decision 0128 ruling 1 gave `brokkr-store` three synchronous ports and ruling
5 promised that PostgreSQL would serve `queue` coordination with
`SELECT ... FOR UPDATE SKIP LOCKED`, "requiring zero changes to
`brokkr-core` or `brokkr-runtime`". Slice 1 of #1455 (decision 0130) built
the PostgreSQL backend's migration and read surfaces. Two things are still
missing before several workers can share one PostgreSQL database:

1. The ports carry no claim. `PgStore` held an inherent `claim_next_entry`
   that took the first `pending` row and marked it `launching` with no
   judgement at all: it skipped admission (decision 0068 ruling 3, decision
   0125, decision 0103) for every caller, and nothing in the type system
   asked it to do otherwise.
2. The dispatcher's claim (decision 0095) is a protocol of the SQLite
   `Store`: a holder row fences a generation, one entry launches at a time,
   and the judge reads waits, the census and the cool-downs inside the claim's
   own transaction. None of that reaches a port, so a second backend can only
   either copy the protocol or skip it.

This decision rules what the ports carry, how a claim is judged through them
on each backend, and which operations belong to Slice 2A and which to 2B.

## Rulings

1. **R1 — The claim is a method of `CoordinationStore`, and it takes a
   judge.** `CoordinationStore::claim_next(&self, ask, judge)` claims the
   first pending entry, in dispatch order (priority, higher first, then
   place), that `judge` admits, inside one transaction. `ask` is a
   `ClaimRequest { worker, generation, now }`; `judge` is a closure
   `&mut dyn FnMut(&ClaimCandidate) -> Judgement`, a seam in decision 0071
   ruling 2's sense, handed in by the caller and never defaulted. The
   judge reads, for each candidate offered, its id, priority, payload, the
   state of each entry it awaits, and every provider cool-down in force at
   `ask.now`, all read inside the claim's transaction. It is offered no
   census: the SQLite dispatcher's claim also reads, in its transaction, the
   runs moved past the journal's high-water mark, the journal's id and the
   entries launching and claimed, and none of those is on the port in 2A
   (ruling 7). It answers `Admit` or `Defer`. The store never admits by
   itself: an entry the judge was not
   offered is not claimed, and an entry it deferred is left as it was. The
   outcome is typed: `Empty` (no pending entry was offered), `Deferred` (so
   many were offered and each was deferred), or `Claimed` (the entry now
   stands `launching` under the worker's lease). A blank worker is refused
   with `QueueRefusal::BlankWorker` and an instant that is no RFC 3339 time
   with `StoreError::Clock`, both before any write. The one loop that walks
   the queue and offers each entry to the judge lives once, in
   `brokkr_store::ports::screen`; a backend only reads the next pending entry
   and writes the claim. The judge must not call back into the store that is
   claiming, which holds its transaction until the judge returns: PostgreSQL
   refuses a queue or cool-down call made back on the claiming thread with
   `QueueRefusal::Reentered`, since its connection lock is not reentrant and
   the call would otherwise wait for its own claim, while a call from any
   other thread waits for the connection, so a judge that waits on one never
   returns.

2. **R2 — Admission is the caller's, and no backend weakens it.** The
   runtime's admission (decision 0068, 0095, 0103, 0125) stays in
   `brokkr-runtime`, which does not gain a dependency on `brokkr-store-pg`:
   it supplies the judge, and a backend supplies facts. A refusal the SQLite
   claim makes on its own stays a refusal on every backend that can state it:
   an entry the operator holds is not `pending` and is never offered, and a
   blank worker is refused, on both; a claim by a generation that is not the
   journal's latest holder is refused on SQLite alone, since PostgreSQL has
   no holder row. A refusal a backend cannot yet state is named, not
   dropped, in ruling 7. The unjudged `PgStore::claim_next_entry`, its `ClaimedEntry`
   result and `PgError::EmptyWorkerId` are removed in the same change, since
   a public method that claims without a judge is the failure R1 closes, and
   `brokkr-store-pg` is unreleased.

3. **R3 — On SQLite the claim keeps decision 0095's fences.**
   `SqlitePorts` and `SqliteCoordinationStore` run one `Immediate`
   transaction that is refused with `QueueRefusal::Superseded` unless
   `ask.generation` is the journal's latest holder (ruling 2 of decision
   0095), refused with `QueueRefusal::InFlight` while another entry stands
   launching with no run linked (ruling 7), and that offers the judge only
   entries that are queued and carry no latch. It journals a `claim` command
   by the worker and writes the `queue_claims` row with the request's
   generation and the digest `port-claim`. No dispatcher holds the token of
   that claim, so none starts the entry: until it is settled, a
   dispatcher's own claim is refused with `QueueRefusal::InFlight`, and the
   next dispatcher's reconciliation (decision 0095 ruling 3) finds it
   launching with no run and returns it to its place by an uncounted
   `reclaim`. No manifest digest reads as `port-claim`, so were the entry
   ever started under `claim_stands` it would be refused as a moved bundle.
   An entry the port claimed is never started as admitted by a pass that did
   not admit it. The cool-down rows are read inside the transaction. On a
   split `fs:<dir>/queue.db` the same holder fence holds and no code writes
   the holder: `Store::dispatch_hold` writes `dispatch_holders` in the
   journal's own database, and `SqliteCoordinationStore` offers no such
   write. Every claim on a split store is therefore refused with
   `QueueRefusal::Superseded`, whatever generation it carries, until Slice
   2B writes `dispatch_holders` there. The split claim fails closed and is
   not live; its tests plant the holder row themselves.

4. **R4 — On PostgreSQL the claim is leased per worker and skips locked rows.**
   The claim opens one transaction and reads the cool-downs in force at
   `ask.now`. It then reads pending entries one at a time with
   `SELECT ... WHERE status = 'pending' ORDER BY priority DESC, id ASC FOR
   UPDATE SKIP LOCKED LIMIT 1`, keyset-paged past the last entry offered
   (`priority < $1 OR (priority = $1 AND id > $2)`): a row another worker's
   claim holds is skipped and never waited on, so concurrent workers claim
   disjoint entries with no lock wait; a row this claim locked and the
   judge deferred is released when the claim commits, so a deferred entry is
   out of other workers' reach only for the length of this claim. An admitted
   entry is updated to `launching` with `claimed_by` and `claimed_at`. The
   lease is `<generation>:<worker>`, written once in `claimed_by`, escaped as
   every PostgreSQL text is. There is no journal-wide holder to fence
   against, so the fence is the exact lease: a claim is refused with
   `QueueRefusal::InFlight` while an entry stands `launching`, with no run,
   under the same lease text, which keeps decision 0095 ruling 7's one start
   at a time per lease; distinct leases, a new generation or another worker,
   claim at once. The generation is recorded in the lease and never
   compared: a successor that takes a higher generation does not wait for,
   and does not reclaim, a predecessor's `launching` row, which is Slice
   2B's (ruling 6). A lease belongs to one connection.
   `brokkr_queue_waits` is read joined to the awaited entry's status and run,
   so the judge sees an awaited entry as queued, held, launching, claimed
   with its run, or dropped. The schema is unchanged and its version stays 3.

5. **R5 — `brokkr queue add`, `list` and `cooldowns` take a store target.**
   `--store` takes `sqlite:<path>`, `fs:<dir>` or `postgres://<user>@<host>/<db>`,
   and without `--store`, `--db` and `--realms`, `BROKKR_STORE_URL` names
   one, resolved by the same `StoreTarget` that `brokkr runs` resolves with
   (decision 0130's Slice 1). A realms map names journals and no store
   target, and `BROKKR_STORE_URL` is the one environment variable that names
   one. `sqlite:<path>` and no target keep the SQLite journal's own path
   unchanged. `fs:<dir>` reaches `<dir>/queue.db` through
   `SqliteCoordinationStore`, and `postgres://` reaches `PgStore`, both
   through `CoordinationStore`; a directory that does not exist is refused,
   never created, and `add` starts a queue only in a directory that holds an
   event log (`runs/`) or already a queue, or that is empty, so a mistyped
   directory is not made a store. `list` and `cooldowns` open nothing for
   writing. Three facts of the backend path are said aloud and not hidden:
   `list` shows the queue as the backend stores it and says on stderr that
   admission is not judged there, since the verdicts read the SQLite journal
   until Slice 2B, and that no command changes those entries; each entry that
   waits there carries the admission standing `unjudged` with no reasons, so
   a null `admission` still means the entry no longer waits;
   `add` journals no operator reason there, because the port's `enqueue`
   carries no attribution, and says so, and says too that no dispatcher
   reads that queue yet, since `queue dispatch` and `judge` read the SQLite
   journal only (an entry queued by `BROKKR_STORE_URL` alone is stranded
   until 2B, and the operator is told); and `cooldowns` is the one new verb:
   it lists each provider cool-down in force, from the journal or the port.
   A password in a target is never echoed: every refusal names the target by
   its redacted URL. The other queue commands (`judge`, `move`, `hold`,
   `release`, `repin`, `drop`, `merged`, `dispatch`, `sweep`) take no
   `--store` and stay on the SQLite journal until Slice 2B. Of those, the
   seven that change or judge an entry (`judge`, `move`, `hold`, `release`,
   `repin`, `drop`, `merged`) resolve `BROKKR_STORE_URL` as `list` does when
   neither `--db` nor `--realms` is given: `sqlite:<path>` names the journal
   they act on, and an `fs:` or `postgres://` target is refused, naming it,
   so an id a listing printed is never changed in another store. `dispatch`
   and `sweep` take no entry id from the operator and do not read the
   variable. `brokkr-cli` stays the one composition root that names
   `brokkr-store-pg`; `brokkr-runtime` and `brokkr-core` do not.

6. **R6 — The port set grows in two slices.**

   | Slice | Operations that reach a port | Why here |
   | --- | --- | --- |
   | 2A (this decision) | `CoordinationStore::claim_next`; the queue's enqueue, listing and active cool-downs, now read by `brokkr queue`; `SqliteCoordinationStore::list_queue_read_only` | The claim and the queue's read and write surface are self-contained: one transaction, no run |
   | 2B | `EventLog::append_next_if_head` (the engine's sealed append under an expected head); the run lock; the seat trees; `Engine`, `launch` and `resume` generic over the ports; the queue's `link`, `spawn`, `reclaim`, `hold`, `release`, `move`, `drop`, `merged`, `repin` and `latch`; admission and `dispatch` over ports, with the claim's census on the candidate and a PostgreSQL serialisation point (ruling 7); an attribution on `enqueue` | These share the event log's head fence and a run's lifetime; moving them together keeps one fence per run, and the PostgreSQL queue gains the columns and tables they need under schema version 4 |

   Slice 2B owns the PostgreSQL columns for the claim's generation and
   digest and the link, spawn and reclaim steps that a port claim's lease
   fences (a successor lease reclaims a stale `launching` row by a
   compare-and-set on its `claimed_by` and `claimed_at`).

7. **R7 — What Slice 2A does not state.** PostgreSQL has no latch, pin,
   merged record or command journal, so its candidate carries none, its
   awaited entries never read as merged, and an entry that waits on
   `ENTRY:merged` there is never admitted by a state that is not there. A
   judge that must refuse realm drift or an unrecorded merge cannot be
   served by PostgreSQL until 2B, and the CLI's `list` says so. A claim's
   locks on a deferred row are held only until the claim commits. A lease is
   one connection's: two connections that share one lease can each pass the
   per-lease check; the worker is the dispatcher. Five further facts of the
   port claim are said aloud:

   - **No holder writer on a split store.** Nothing in 2A writes
     `dispatch_holders` to an `fs:<dir>/queue.db`, so `claim_next` there
     claims nothing: it is refused with `QueueRefusal::Superseded` (ruling
     3) until Slice 2B writes the holder with the dispatch lock.
   - **Capacity and demand.** `SKIP LOCKED` keeps two workers off one entry;
     it does not serialise two workers over a count. The candidate carries
     waits and cool-downs, which are facts about the entry and the provider,
     and no census of what is launching or claimed. Two PostgreSQL claims
     that each read none launching can each admit an entry over a ceiling of
     one, and on SQLite a run that moves between a judge's census and the
     claim is not seen. A judge that enforces a ceiling, a demand or a moved
     bundle therefore cannot be served over the port in 2A. Slice 2B adds
     the census to the candidate, read in the claim's transaction, and a
     serialisation point for PostgreSQL (a realm-wide transaction lock taken
     before the census is read), before any caller supplies such a judge.
     `CoordinationStore::claim_next` has no production caller in 2A, so no
     admission a dispatcher makes today is weakened by it.
   - **Generation on PostgreSQL.** The generation is recorded, not fenced
     (ruling 4): the one-start-at-a-time check matches the exact lease, and
     there is no `Superseded` refusal, no reclaim and no successor rule
     until 2B's compare-and-set (ruling 6).
   - **An ambiguous commit.** Should the connection fail at `COMMIT`, after
     the claim's `UPDATE` was sent, the caller is told of an error while the
     row may stand `launching` under the lease, which then refuses a later
     claim under it as in flight until 2B reclaims it.
   - **No re-offer guard.** The walk relies on a backend's read advancing
     past the entry it was last given (the PostgreSQL keyset, the SQLite
     list's order); a backend that re-offers an entry would loop inside its
     open transaction. Both backends advance by construction, and the mock
     refuses SQL whose keyset or order was changed.

## Tests

Offline, in every crate that changes: the claim's conformance against an
in-memory port, `SqlitePorts` and `SqliteCoordinationStore` (admit, defer,
empty, generation fence, in-flight refusal, held and latched entries never
offered, cool-downs read, the claim row written); PostgreSQL against the mock
server (the same, keyset paging, a row another worker holds skipped, per-lease
in-flight, disjoint claims by distinct workers, awaited states and cool-downs
read in the transaction, blank worker and bad instant refused before any
statement); and `brokkr queue add`, `list` and `cooldowns` over `fs:<dir>`,
`sqlite:<path>` and the mock PostgreSQL, including the listing's stdout, the
refusal of a backend by each command that changes an entry, and that no
refusal echoes a password. One `#[ignore]` live test, gated on `BROKKR_TEST_PG_URL`, runs in a
schema of its own: several workers on their own connections enqueue and claim
against one shared database and claim disjoint entries, with no run exported
or imported.

## Addendum — 2026-12-04, proposed (#1531): the journal-only queue commands accept `--store` and fail closed on a backend

Addendum status: proposed

This addendum amends ruling R5's sentence stating that `judge`, `move`,
`hold`, `release`, `repin`, `drop` and `merged` take no `--store`:

- Those seven commands now accept `--store <TARGET>` with the same
  meaning, precedence over `BROKKR_STORE_URL` and `--db` conflict as
  `queue list`.
- `--store sqlite:<path>` acts on the SQLite journal at `<path>`,
  matching `BROKKR_STORE_URL=sqlite:<path>`.
- `--store fs:<dir>` and `--store postgres://…` are refused with a
  non-zero exit before any journal or backend is opened, using the same
  `JournalOnly` refusal as `BROKKR_STORE_URL`: naming the backend as the
  listing names it (with any PostgreSQL password redacted), stating the
  command acts on the SQLite journal only, citing decision 0131 R5, and
  saying whether `--store` or `BROKKR_STORE_URL` named the backend.
- None of those seven commands gains a backend form before Slice 2B, and
  `brokkr queue dispatch` and `brokkr queue sweep` still take no
  `--store` and do not read `BROKKR_STORE_URL`.

## Addendum — 2026-12-25, proposed (#1531): queue entry commands name the store they changed, and backend listings state their entry ids are not accepted by SQLite-only commands

Addendum status: proposed

This addendum closes the remaining operator-visibility gap in #1531 when a
`--store` flag passed to `brokkr queue list` is omitted on a later command:

- Every queue command that changes or judges entries (`judge`, `move`,
  `hold`, `release`, `repin`, `drop` and `merged`) names the resolved store
  or SQLite journal target (`sqlite:<path>`, `fs:<dir>`, password-redacted
  `postgres://<user>:***@<host>/<db>`, or `https://…`) in its `stderr`
  confirmation line, sanitized through `Safe`. An operator who listed a
  backend with `--store` and omitted `--store` on a follow-up `hold`
  immediately sees `in sqlite:<path>` instead of an unqualified entry id.
- `brokkr queue list --store <backend>` states on `stderr` that its listed
  entry ids are not accepted by the backend's SQLite-journal-only commands
  (`judge`, `move`, `hold`, `release`, `drop`, and `merged` on `fs:` /
  `https:`; `judge`, `move`, `hold`, `release` and `drop` on `postgres://`).
