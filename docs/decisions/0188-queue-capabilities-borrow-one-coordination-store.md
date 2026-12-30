# 0188 — Queue capabilities borrow one coordination store

Status: proposed
Date: 2026-12-28
Built: built

## Context

Decision 0128 gives the journal a single coordination port. A queue listing
needs only reads, while a claim needs the backend that can check the offer
and commit its lease. Requiring every consumer to depend on the full port
couples both to cooldowns, probes and lifts (#1810).

## Rulings

1. Expose four object-safe persistence seams under the store's ports
   (decision 0071 ruling 2). QueueRead carries dispatch order, entry
   lookups and claim history. QueueWrite carries enqueue, entry changes
   and fenced transitions. QueueClaims carries both claim operations and
   the standing lease check. CoordinationLocks carries holder generations
   and run and dispatch locks. When #1792 adds list_active_queue, it belongs
   on QueueRead.
2. QueuePorts borrows one CoordinationStore. The original implementation
   contract and the four capabilities share declarations and defaults.
   Existing implementors can supply the borrowed adapter directly. Journal
   construction still checks the three port identities under decision 0156.
3. Forward claim_next_checked once with both callbacks. The backend owns
   the transaction. The HTTP client screens one offer and the server
   rechecks it inside the committing claim. A refused check leaves the
   queue untouched. A changed offer can lose the race before commit.

### Addendum — 2026-12-29

[Decision 0189](0189-cooldown-capabilities.md) applies ruling 2's
single-backend borrow to cooldowns, probe holds and provider lifts.
