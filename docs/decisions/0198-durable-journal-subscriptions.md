# 0198 — Durable journal subscriptions

Status: proposed
Date: 2026-12-29
Built: built

## Context

A live view can miss commits while disconnected. Keeping a queue per
viewer would couple writers to readers and duplicate the durable journal.
Decision 0074 places this read-only interface outside core. A run already
has a contiguous sequence, so no global commit counter is required.

## Rulings

1. An event log can lend a subscription opener. The reader arms its wake
   before catching up and holds no transaction while waiting or sending.
   SQLite observes the WAL with inotify or kqueue. A write can precede
   publication, so a reader checks for a generation change after
   a wake. PostgreSQL uses a dedicated LISTEN session and best-effort
   notification after commit. Only committed rows advance the reader.
   The SQLite and mock PostgreSQL subscription tests bind these paths.
2. `Cursor::bounds` and `delivery` read the prior anchor when present,
   eight successive envelopes and one row of lookahead. Check links
   before filtering by the optional event type. Report lag when lookahead
   exists and immediately resume at the last scanned sequence. Views
   can coalesce a backlog into a single frame. Text watch also checks
   sequence and hash on its fallback timer, ten seconds by default.
3. Decision 0156 authentication and body limits apply to
   `POST /v1/event-log/subscribe`. All tokens include read access.
   The closed JSON body accepts `{"run_id":"r","after":0,"event_type":"run/parked"}`.
   Omit the type for all events and the exclusive sequence to start at zero.
   A single decimal `Last-Event-ID` overrides `after`. The client keeps
   the same run and filter on reconnect.
4. The response is `text/event-stream`. A `journal` event carries the
   existing envelope as JSON and its sequence as ID. A `cursor` event
   records trailing filtered rows with the scanned sequence as data and
   ID. A `lag` event gives the resume sequence as data without changing
   the ID. Comments carry no state. The HTTP subscription tests bind
   admission, lag, reconnect and the reservation of connection slots
   for ordinary requests.

## Consequences

The client persists the last fully consumed ID and reconnects on EOF.
Replaying an older ID intentionally replays subsequent rows. Memory per
reader is bounded by the page and envelope sizes. Stream writes have
the server's per-page deadline. The server reconciles idle streams every
ten seconds. Backends without an opener answer 404. No subscriber state
is written to the journal. Team features remain extensions.

## Addendum to rulings 1 and 4 (2026-12-29, #775)

Status: proposed

On attach, check the event log's binding token and prove that the
reader shares the owner's live server. A reader cannot create a binding.
Each PostgreSQL writing session starts a delivery worker on demand.
One pending hint covers all preceding commits. A full mailbox or a
delivery failure leaves the committed result unchanged.

A SQLite subscription checks `PRAGMA data_version` at short intervals
for two seconds after WAL activity to detect delayed publication.
Both backends retry interrupted waits within the original timeout.
While the WAL is absent, retry registration within that timeout.
The first successful registration wakes the reader because the creating
write can precede the watch. If registration stays unavailable, the
wait times out without a wake.

Reader verification borrows the PostgreSQL writer only for its own
queries. On the first notification, snapshot the queued byte count.
Coalesce complete frames in that prefix into one wake, even if a
deadline moves part of the drain to the next wait or query. A frame
completed by later bytes can wake the reader again. Leave later arrivals
for the next read so a busy channel cannot postpone catch-up or shutdown.
An interrupt at the WAL wait deadline leaves the watch installed.

At most half the HTTP connections may stream. Reserve capacity for
held locks, at least one run lock and an append. A two-connection
server therefore refuses streams. Dispatch and cooldown leases consume
connections without satisfying the run lock reservation in either
admission order. A backend that always returns `Unneeded` for cooldown
appends, such as PostgreSQL, reserves no lease for that request.
Check capacity under the backend mutex before acquiring
a lock and register it before releasing the mutex. A capacity refusal
must leave the backend lock and its fence epoch untouched.
Authenticated stream replies
advertise the configured body limit. Shutdown gets a fresh deadline
to flush the TLS close alert after an idle wait.
