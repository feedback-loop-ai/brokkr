# 0152 — Per-realm logical queues inside a shared journal

Status: proposed
Date: 2026-12-10

Built: partial (#1587) — rulings 1 to 5 and 7 are built; ruling 6 (a realm's hold) is unbuilt
Amends: 0068

## Context

Decision 0068 gave the dispatcher one queue per journal, ordered by priority
and then place. A journal is shared by every realm its map names (decision
0074 ruling 2: one journal per hearth), so one realm's work and another's
wait in that one order. Three things follow, and #1587 names them:

- **Priority crosses realms.** A batch of priority-9 entries queued for one
  repository starts before a single priority-0 entry another repository
  queued an hour earlier, and keeps starting before it for as long as the
  batch lasts. Nothing in decision 0068 bounds that wait.
- **Places cross realms.** `brokkr queue move 7 --to 1` reorders every
  realm's entries, so an operator working in one repository moves work
  queued for another without seeing it.
- **The listing crosses realms.** `brokkr queue list` in one repository
  shows every realm's entries, unlabelled, in one order.

The store kept an entry's launch verbatim and never read it, so the realm an
entry belonged to was known only to the runtime, after decoding it. Three
designs were weighed:

1. **A journal per realm.** It isolates the queues, but decision 0074 rules
   one journal per hearth, and capacity, cool-downs and the run ceiling are
   per machine: separate journals cannot share them without a second
   coordination layer.
2. **A realm-keyed queue table.** A table per realm cannot be declared ahead
   of a map, and a realm added to the map would need DDL at runtime.
3. **A realm column on the one queue**, chosen: each entry carries its
   realm, its place is kept within that realm, and the claim walks the
   realms in turns. Capacity, cool-downs and the run ceiling stay global, as
   decision 0068 ruling 3 and decisions 0103 and 0125 rule them.

## Rulings

1. **An entry's realm is a first-class column, written once.** Queue storage
   version 9 adds `queue_entries.realm TEXT` to the SQLite journal and the
   split coordination store, indexed by `queue_entries_realm (realm,
   priority, position)`. PostgreSQL schema version 5 adds
   `brokkr_queue_entries.realm TEXT` and `claim_mark BIGINT`, indexed by
   `brokkr_queue_entries_realm_idx` and `brokkr_queue_entries_claim_mark_idx`.
   The realm is the one the entry's launch selected when it was queued, read
   by one store function, `realm_of_payload`, from the pinned map the launch
   carries; the insert, the migration and the PostgreSQL store all call it,
   and a runtime test holds it to every map encoding the runtime writes. A
   re-pin never moves an entry to another realm: the realm is fixed where
   the work was queued, and a SQLite trigger (`queue_entries_realm_fixed`)
   refuses an update of it. The migration is additive and idempotent: it
   adds the column only where it is missing, fills it from each entry's
   launch in the same call, and only then installs the trigger, so a second
   run finds the column and changes no row. A binary that knows only
   version 8 refuses the queue verbs on a version 9 journal, as it refuses
   any queue storage it does not know, so no older binary queues an entry
   without its realm.

   *Enforcement binding:* the queue's intact check refuses a journal missing
   the column, the index or the trigger; `queue::tests::realms` and
   `realm_tests` (PostgreSQL) bind the migration and fill.

2. **An unmapped launch has no realm, held as `NULL`, never a sentinel.** A
   launch queued under no map, or under a map that places its repository in
   no realm, has realm `NULL`. Any sentinel string could be a realm's name;
   `NULL` cannot. Every entry with no realm waits in one logical queue of its
   own, compared with `IS` in SQLite and `IS NOT DISTINCT FROM` in
   PostgreSQL, listed as `-` and omitted from `--json` rows.

3. **A place is a place within one realm's queue.** `position` counts from 1
   among the waiting entries of the entry's own realm, in decision 0068's
   order within it: priority, higher first, then place, then id. `queue add`
   puts an entry last among its own priority in its realm. `queue move ENTRY
   --to N` reorders only that realm's queue, refuses a place past either end
   of it, and moves no other realm's place. PostgreSQL holds no stored place;
   it counts an entry's place in its realm by `(priority, id)`.

4. **The realms take turns; priority orders only within a realm.** The
   dispatch order, which the listing shows and every claim walks, is fair
   round-robin across realms. A realm's turn comes by its latest claim: a
   realm never claimed from goes first, then the one claimed from longest
   ago, two that tie by their oldest waiting entry. Each realm then offers
   its next entry, in its own order, round after round, and a realm with
   nothing more to offer leaves the walk. A claim is marked by the seq of
   its `claim` command in SQLite and by `claim_mark`, one past every mark
   written, in PostgreSQL; neither is cleared by a reclaim or a hold, so a
   failed start does not hand its realm another first turn. Every candidate
   still passes the one admission judge (waits, latches, cool-downs,
   provider and route ceilings, the run ceiling, floors and demand), so
   global capacity and provider cool-downs bind across realms as decision
   0068 ruling 3 and decisions 0103, 0110 and 0125 rule; an entry the judge
   defers passes its turn to the next realm's entry. With one realm, or none
   mapped, the order is decision 0068's exactly.

   Least-active arbitration, by the runs each realm has running, was
   weighed: it needs the runs' liveness, which the store does not hold (a
   run's status is a fold of its events), so it would move the order out of
   the claim's own transaction. The latest claim is measurable inside it,
   and it already guarantees no realm waits more than one round per other
   realm. Least-active is left for a later ruling.

   *Enforcement binding:* `queue::fair::tests`, the SQLite port claim tests
   `*_takes_turns_across_realms` and the PostgreSQL `realm_tests` bind the
   order, including a high-priority batch that does not starve another
   realm.

5. **A wait crosses realms.** `--after ENTRY:CONDITION` may name an entry of
   any realm. Waits are per entry and unchanged by the realm order: an entry
   waiting on another realm's entry is judged by that entry's standing, as
   decision 0068 ruling 2 rules.

6. **A realm's queue can be held and resumed as one.** `brokkr queue hold
   --realm NAME --reason TEXT` and `brokkr queue release --realm NAME
   --reason TEXT` record an append-only realm hold, journaled with its
   operator and reason; while it stands, admission holds every waiting entry
   of that realm with a reason naming the realm hold, which only the release
   clears, and the realm takes no turn. An entry's own hold stands beside it.
   This ruling is unbuilt; a later slice of #1587 builds it.

7. **The queue verbs cover the active realm unless told otherwise.** `brokkr
   queue list`, `judge` and `move` cover one realm's queue: the realm
   `--realm NAME` names, else the realm the repository at `--repo PATH`, or
   the working directory, resolves to in the map, consulting worktree records
   as a run's realm is resolved (decision 0138 ruling 4). Where no realm
   resolves, they cover every realm. `--all-realms` covers every realm. A
   listing that covers more than one realm's entries, or that was asked for
   with `--all-realms`, labels each entry with its realm in a `REALM`
   column, and `--json` carries `realm` on each row that has one. A listing
   of one realm says which on stderr. `judge` latches realm drift across
   every realm, as the dispatcher's pass does, and shows its scope. `move` of
   an entry of another realm than the active one is refused, naming the
   entry's realm, unless `--realm` names it or `--all-realms` is given. Over
   a storage backend (`--store fs:` or `postgres://`) only `--realm` scopes
   the listing, as no map is read there.

## Consequences

- The SQLite queue moves to storage version 9 and PostgreSQL to schema
  version 5. Both migrate in place on the first open that may write; a
  strict read-only PostgreSQL open refuses an unmigrated store, as it does
  for version 3.
- Positions printed by `queue list` are per realm, so two entries of two
  realms may both read place 1. A move's refusal names the realm's queue.
- No contract, witness or manifest digest moves: the realm is read from the
  launch the entry already holds.
- PostgreSQL holds no trigger fixing the realm; no statement writes it after
  the insert and the fill. A trigger is a follow-up.

## Slices

1. Rulings 1 to 5 and 7: the column, its fill, per-realm places, the fair
   order in the SQLite and PostgreSQL claims and listings, and the CLI
   scope. This change.
2. Ruling 6: a realm's hold and release.
