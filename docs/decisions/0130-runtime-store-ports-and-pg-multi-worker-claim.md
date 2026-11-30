# 0130 — The runtime's store ports arrive in two slices, and a PostgreSQL claim is judged, leased and skips locked rows

Status: proposed
Date: 2026-11-30

Built: partial (#1455) — Slice 2A is built: the judged `claim_next` on `CoordinationStore` for the SQLite, split and PostgreSQL backends, and `brokkr queue add`, `list` and `cooldowns` over `--store`; Slice 2B (`Engine`, `launch`, `resume`, the dispatch lock, the seat trees, and the queue's other commands) is not
Amends: 0128

## Context

Decision 0128 ruling 1 gave `brokkr-store` three synchronous ports and ruling
5 promised that PostgreSQL would serve `queue` coordination with
`SELECT ... FOR UPDATE SKIP LOCKED`, "requiring zero changes to
`brokkr-core` or `brokkr-runtime`". Slice 1 of #1455 (decision 0129) built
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
   `ask.now`, all read inside the claim's transaction. It answers `Admit` or
   `Defer`. The store never admits by itself: an entry the judge was not
   offered is not claimed, and an entry it deferred is left as it was. The
   outcome is typed: `Empty` (no pending entry was offered), `Deferred` (so
   many were offered and each was deferred), or `Claimed` (the entry now
   stands `launching` under the worker's lease). A blank worker is refused
   with `QueueRefusal::BlankWorker` and an instant that is no RFC 3339 time
   with `StoreError::Clock`, both before any write. The one loop that walks
   the queue and offers each entry to the judge lives once, in
   `brokkr_store::ports::screen`; a backend only reads the next pending entry
   and writes the claim.

2. **R2 — Admission is the caller's, and no backend weakens it.** The
   runtime's admission (decision 0068, 0095, 0103, 0125) stays in
   `brokkr-runtime`, which does not gain a dependency on `brokkr-store-pg`:
   it supplies the judge, and a backend supplies facts. A refusal the SQLite
   claim makes on its own stays a refusal on every backend that can state it:
   an entry the operator holds is not `pending` and is never offered; a
   blank worker is refused; a claim by a generation that is not the holder
   is refused. A refusal a backend cannot yet state is named, not dropped, in
   ruling 7. The unjudged `PgStore::claim_next_entry`, its `ClaimedEntry`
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
   generation and the digest `port-claim`. No manifest digest reads as
   `port-claim`, so a dispatcher that finds the entry and starts it under
   `claim_stands` refuses it as a moved bundle and reclaims it: an entry the
   port claimed is never started as admitted by a pass that did not admit
   it. The cool-down rows are read inside the transaction.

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
   against, so the fence is the lease: a claim is refused with
   `QueueRefusal::InFlight` while an entry stands `launching`, with no run,
   under the same lease, which keeps decision 0095 ruling 7's one start at a
   time per dispatcher; distinct leases claim at once. A successor worker
   takes a higher generation; a lease belongs to one connection.
   `brokkr_queue_waits` is read joined to the awaited entry's status and run,
   so the judge sees an awaited entry as queued, held, launching, claimed
   with its run, or dropped. The schema is unchanged and its version stays 3.

5. **R5 — `brokkr queue add`, `list` and `cooldowns` take a store target.**
   `--store` takes `sqlite:<path>`, `fs:<dir>` or `postgres://<user>@<host>/<db>`,
   and without `--store`, `--db` and `--realms`, `BROKKR_STORE_URL` names
   one, resolved by the same `StoreTarget` that `brokkr runs` resolves with
   (decision 0129's Slice 1). `sqlite:<path>` and no target keep the SQLite
   journal's own path unchanged. `fs:<dir>` reaches `<dir>/queue.db` through
   `SqliteCoordinationStore`, and `postgres://` reaches `PgStore`, both
   through `CoordinationStore`; a directory that does not exist is refused,
   never created. `list` and `cooldowns` open nothing for writing. Three
   facts of the backend path are said aloud and not hidden: `list` shows the
   queue as the backend stores it and says on stderr that admission is not
   judged there, since the verdicts read the SQLite journal until Slice 2B;
   `add` journals no operator reason there, because the port's `enqueue`
   carries no attribution, and says so; and `cooldowns` is the one new verb:
   it lists each provider cool-down in force, from the journal or the port.
   A password in a target is never echoed: every refusal names the target by
   its redacted URL. The other queue commands (`judge`, `move`, `hold`,
   `release`, `repin`, `drop`, `merged`, `dispatch`, `sweep`) take no
   target and stay on the SQLite journal until Slice 2B. `brokkr-cli` stays
   the one composition root that names `brokkr-store-pg`; `brokkr-runtime`
   and `brokkr-core` do not.

6. **R6 — The port set grows in two slices.**

   | Slice | Operations that reach a port | Why here |
   | --- | --- | --- |
   | 2A (this decision) | `CoordinationStore::claim_next`; the queue's enqueue, listing and active cool-downs, now read by `brokkr queue`; `SqliteCoordinationStore::list_queue_read_only` | The claim and the queue's read and write surface are self-contained: one transaction, no run |
   | 2B | `EventLog::append_next_if_head` (the engine's sealed append under an expected head); the run lock; the seat trees; `Engine`, `launch` and `resume` generic over the ports; the queue's `link`, `spawn`, `reclaim`, `hold`, `release`, `move`, `drop`, `merged`, `repin` and `latch`; admission and `dispatch` over ports; an attribution on `enqueue` | These share the event log's head fence and a run's lifetime; moving them together keeps one fence per run, and the PostgreSQL queue gains the columns and tables they need under schema version 4 |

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
   per-lease check; the worker is the dispatcher.

## Tests

Offline, in every crate that changes: the claim's conformance against an
in-memory port, `SqlitePorts` and `SqliteCoordinationStore` (admit, defer,
empty, generation fence, in-flight refusal, held and latched entries never
offered, cool-downs read, the claim row written); PostgreSQL against the mock
server (the same, keyset paging, a row another worker holds skipped, per-lease
in-flight, disjoint claims by distinct workers, awaited states and cool-downs
read in the transaction, blank worker and bad instant refused before any
statement); and `brokkr queue add`, `list` and `cooldowns` over `fs:<dir>`,
`sqlite:<path>` and the mock PostgreSQL, including that no refusal echoes a
password. One `#[ignore]` live test, gated on `BROKKR_TEST_PG_URL`, runs in a
schema of its own: several workers on their own connections enqueue and claim
against one shared database and claim disjoint entries, with no run exported
or imported.
