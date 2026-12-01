# 0029 — The fenced append: a writer commits onto the head it folded

Status: accepted — operator ruled 2026-09-01
Date: 2026-09-01

Built: built

## Context

`Store::append_next` derives an envelope's identity — `seq`,
`previous_hash` — from the journal head *inside* its own transaction, and
an `INSERT OR IGNORE` on `(run_id, seq)` turns a genuine race for the
same seq into `AppendConflict`. That much is sound: two writers cannot
fork the chain.

What it does not do is check that the head it is appending onto is the
head the caller **folded**. Every writer above the store reads the
journal, folds it, decides from the resulting cursor, and then appends —
and between the fold and the append the journal may have moved. The
appended event is perfectly well-formed and perfectly chained. It is
simply an answer to a question about a state that no longer holds.

Against a run that another process is actively driving, this is durable:

- `Engine::resume` on a fresh process takes the no-live-driver branch,
  closes the in-flight attempt `effect/indeterminate`, and drives on —
  while the real driver is still holding that attempt.
- `conclude` (this slice) does the same without even the manifest gate
  to slow it down: `operator/commanded` and `operator/accepted` (which is
  sanctioned — `brokkr operator stop` is a live kill switch by design),
  then `effect/indeterminate` for an attempt genuinely in flight
  elsewhere, then `run/stopped`.

The live driver's subsequent `effect/succeeded` then lands *after* a
`run/stopped`, out of any position the fold admits, and the run's journal
becomes permanently unfoldable. That is worse than a wrong state: it is
the loss of the audit record, and the audit record is the only thing this
system claims is authoritative.

`conclude` did not introduce this class — it inherits it from `resume`,
and it is why the review that surfaced it ruled the residual low rather
than blocking. But `conclude` raises the stakes, because its whole
purpose is to be reached for on runs an operator *believes* are already
dead. A verb whose reason to exist is the mistaken-liveness case is the
wrong place to keep an unfenced write.

The primitive is already here and already used: `Store::head_hash` is
documented as "cheap identity for fencing and anchors," and
`apply_fenced_operator_command` fences the Looper producer bridge on
`(expected_seq, expected_hash)`, journaling a `stale_cursor` rejection
when the head has moved. What the bridge does at one narrow boundary,
nothing else does anywhere.

## Decision

1. **A write states the head it read.** `Store` gains a fenced append —
   `append_next` carrying an expected `(seq, hash)`, or a
   `append_next_fenced` beside it — that refuses inside the same
   transaction when the journal head is not the one the caller folded.
   The refusal is a distinct `StoreError`, not an `AppendConflict`: a
   losing race and a stale fold are different accidents and read
   differently in a log.

2. **Every control-plane writer uses it.** `Engine::append` and
   `conclude` both pass the head their most recent fold was taken from.
   Neither carries a caller-supplied cursor to do it — the fence is a
   hash, which is derived, so law 2 is untouched.

3. **A stale fold refuses; it never guesses.** The fenced writer does not
   re-fold and retry on its own. It surfaces the drift, because every
   case where the head moved under a control-plane writer is a case where
   two processes believe they are driving one run, and picking a winner
   automatically is exactly the judgment the second law forbids.
   `conclude` in particular must say *this run is being driven by someone
   else* rather than close it.

4. **The fence, not a lease.** The rejected alternative is a driver
   heartbeat that `conclude` and `resume` consult for liveness. It closes
   strictly more — it would refuse *before* the operator events, not
   between them — but it puts authoritative mutable state outside the
   journal, invents an expiry policy, and makes a crashed driver's run
   unclosable until its lease lapses, which is the exact stranding this
   slice exists to end. An optimistic fence adds no state, no clock, and
   no new failure mode; a run whose driver is genuinely dead concludes on
   the first try, and a run whose driver is alive refuses.

5. **Not this slice.** `conclude` ships fenceless and inherits the class,
   because retrofitting the fence touches `Store`'s append signature and
   every `Engine` write path — the two verbs must move together or the
   unfenced one silently keeps the hazard for both. Landing it is its own
   slice against this ruling.

## Consequences

The window does not close entirely and this ruling should not pretend it
does: a driver that is alive but has not appended since the concluding
process folded still passes the fence. What the fence buys is that an
*active* driver — one appending at all — makes a concurrent `conclude` or
`resume` refuse instead of writing a conclusion over live work, and it
buys it without a clock or a lease. The residual case is a driver holding
a long-running effect in silence, which is also the case where a stop
riding to the attempt boundary is the operator's legitimate right.

The built tail keeps one carve-out, which the operator ruled on
2026-10-09 (#477): the engine's fence disarms at `effect/started`,
because the checkpoint sink moves the head mid-attempt, and an armed
fence would refuse the attempt's own checkpoints. So a quiet live
holder's own terminal event can still land after a fresh resumer's or
`conclude`'s fenced settlement, where fold refuses it as out of place.
That is the residual silent-driver case above, narrowed by every fold
that is now fenced. Fencing the holder's settlement against the sink's
last head is #609.

Until this is accepted and implemented, `conclude`'s documentation says
plainly that it writes without checking for a live driver, and names
`brokkr runs` as the way to look before closing. A hazard an operator can
read is a smaller hazard than one only the reviewer knows about.

## Erratum — 2026-09-01, at the landing bench

Renumbered from the run's draft 0024: that number is reserved for the
OSS-core scope decision, and three parallel fires claiming consecutive
numbers mid-burn is the collision the decision record cannot tolerate
(the wave's recorded pattern; a reservation step is queued).

Scope moved while this run was parked. The concurrent-writers slice
landed the primitive this decision asks for (`append_next_if_head`,
compare-and-append) and fenced the operator verbs; under the operator's
park ruling (2026-09-01, resuming this run's REVIEW-REFORGE-EXHAUSTED-
UNFIXED park), `conclude` was fenced at the landing bench with that
primitive — its stop command's refusal ends the conclusion, and both
closing appends land only on the head just folded. What remains for
this decision to rule is the tail: `resume`'s fresh-process branch, and
whether every remaining control-plane `append_next` moves behind the
fence. The identity residual (a self-asserted `$USER`) is decision
0025's, not this one's.


## Addendum — 2026-09-27, a retry before any phase is refused by name (#344), operator ruling

#344 moved the operator verbs into one module and gave the acceptance
rule one home, `brokkr_core::fold::acceptance_refusal`. Both doors, the
CLI's `brokkr operator` and the bridge's fenced command, and `fold`
itself now call it, where the engine used to keep a hand-written mirror
of `fold`'s rule. Making it one rule exposed a state the mirror had
wrong. A run can park before it enters any phase:
`Engine::enter_phase` appends `run/parked` (`SELECT-NO-DEFAULT`) before
any `phase/entered`, and `fold` admits that park. A `retry` there used
to be journaled as `operator/accepted`, which `fold` then refused as
out of place, so the journal stopped folding for good.

Ruled 2026-09-27: such a retry is refused with the refusal word
`no_phase_to_retry` (`Refusal::NoPhaseToRetry`). Both doors journal the
command as `operator/commanded` and then refuse it as
`operator/rejected` with that reason, so the journal keeps what the
operator asked; only the acceptance is never written. A `stop` is still
accepted in that state. The word joins the refusal vocabulary as a new,
additive `operator/rejected` reason. `contracts/` leaves that reason an
open string, so no frozen byte moves. Every other refusal word and
payload is unchanged. The operator ruled the typed `OperatorCommand`,
`Refusal` and `acceptance_refusal` into brokkr-core's public surface,
and `CommandWord` and `FencedCommand` into brokkr-runtime's, in the
same ruling. The fence's `Head` stays private to brokkr-runtime's
`engine/operator.rs`.

## Addendum — 2026-09-28: a peer's lock in flight settles the attempt within a bound (#394)

Status: accepted — operator ruled 2026-09-28: the bounded settlement stands (three settling patiences, three for a terminal event, three in the lawful end, the 16 MiB hold); the spill went to #433.

Ruling 3 says a stale fold refuses and is never retried. A peer that only
holds the journal's write lock is a different accident:
`StoreError::Contended` wrote nothing, so the same append made later is
the same call. #394 found that such a lock, held past the store's one
patience while a seat was working, ended the engine and threw the
attempt away. The wait measured was 42 s, against a 30 s patience. The
fix changes what the journal shows, and this addendum states the rule:

1. A working seat's checkpoints that meet the lock are held in order and
   retried each time the seat hands over another. No append waits on
   the lock while the seat works, so the thread reading the seat's pipe
   never stalls and the seat is never stopped. The hold is bounded at 16 MiB of serialized checkpoints
   (`HELD_BYTES`), plus the one row that finds it empty.
2. When the seat stops, held checkpoints get three settling patiences
   (`SETTLING_PATIENCES`). A terminal event gets three, and if the lock
   outlasts them the engine holds that outcome and tries it three more
   times in the lawful end. Each marker the engine journals for a panel
   member or a sequence step gets three of its own. Every other event
   gets one.
3. Evidence lost to a full hold, or stranded when the lock outlasts the
   settlement, settles its site `effect/indeterminate` with the count
   named. It is never read as the driver's success.
4. A stopped attempt with no outcome held is settled at `EffectInFlight`
   by `effect/indeterminate` naming the lock, then `run/parked` names it
   too, so the next resume finds nothing open.
5. Past the bound nothing is writable. The engine hands the typed
   contention back with the attempt open, and the next `resume` settles
   it as restarted and parks.

The operator ruled on 2026-09-28 that this bound is accepted as designed.
Its acceptance criterion "never an unsettled attempt" cannot be met while
nothing is writable, and was ruled out of scope. A spill file and an
attempt-wide bound are #433's; the remaining refinements are #464's. No
contract, event type or frozen byte moves.

## Addendum — 2026-10-07: the held rows are retried on a timer, drained as one chain, and counted when a refusal keeps them out (#464)

Status: accepted — operator ruled 2026-10-07 on PR #582, with its consequence under decision 0034 ruling 6 (a panel whose member is refused parks once another member checkpoints after the refusal).

This refines the #394 addendum's first and third rules. The bound it
states (16 MiB held, three settling patiences, three for a terminal
event, three in the lawful end) and the seat-record fence are unchanged.

1. A working seat's held checkpoints are retried, still without waiting
   on the lock, each time any site hands over another checkpoint and
   whenever the seat stays quiet for one second (`RETRY_INTERVAL`). This
   holds after a refusal has latched too: what was held before a refused
   call still lands while the seats work, not only at settlement.
2. What is held drains in one transaction, each row caused by the one
   before it. The fence still judges every row at the seq it would take.
   The rows before a refused row commit, nothing after it is written, and
   any other error rolls the whole chain back. Each row's event payload is
   built only once that transaction holds the lock, so an attempt the lock
   refuses copies nothing of the hold.
3. After the fence or the engine refuses one site's checkpoint, no later
   checkpoint is journaled. Every one of another site's checkpoints that
   is held behind the refused row, or offered after it, is counted against
   that site, which settles `effect/indeterminate` with the count named.
   It is never read as its driver's success. The refused site fails on the
   refusal, as decision 0034 ruling 6 rules. The first refusal keeps its
   site: a held row of another site that the fence refuses after it is
   counted as kept out, and that later verdict's own text is not reported.
4. Only a checkpoint that joins a non-empty hold is serialized to be
   measured against the bound, so an uncontended append costs no extra
   serialization. A checkpoint that finds the hold empty is held whatever
   its size, as it was under #394, so the hold can pass 16 MiB by that one
   row. The driver protocol's reader caps no single line, so nothing else
   bounds that row today.
5. A driver, or a panel's members, hand checkpoints to the sink over a
   handoff of 64. A sink that falls behind makes the driver wait, and so
   the seat's pipe and the seat, as the reader did before #464. What the
   sink has not yet taken never grows beside the bounded hold.

Rule 3 has a consequence for panels that the operator should rule on
under decision 0034 ruling 6. Once one member is refused, any other
member that checkpoints afterwards settles indeterminate. So the panel
parks for the operator instead of failing retryable on the refused
member alone. A ticket on the lock file to order contending writers was
considered and not built. No contract, event type or frozen byte moves.

## Addendum — 2026-10-13: the transport's checkpoint limit bounds the hold, and there is no spill file (#433)

Status: accepted — operator ruling 2026-10-13 on #433: no spill file; the contention hold is bounded by the transport's own checkpoint limit.

This amends the #394 addendum's rule 3, and the bound its rule 1 states.
Decision 0079 has since held every driver to a bounded transport. The
transport counts each checkpoint by its stdout line and hands one to
the engine only within 100,000 checkpoints and 64 MiB of lines for the
attempt (`CHECKPOINTS`, `CHECKPOINT_BYTES`). Every row the hold keeps is
one the transport admitted, kept until it lands, so the hold is already
bounded in the transport's own unit.

1. The hold keeps no limit of its own, and measures nothing. The 16 MiB
   bound (`HELD_BYTES`) is gone, and with it the #464 addendum's rule 4,
   which measured a row only when it joined a non-empty hold. Below the
   transport's limit no checkpoint is ever lost to a peer's lock. Past
   it, the driver is already cut off and its attempt ends indeterminate
   (decision 0079).
2. Rule 3 now reads: evidence stranded when the lock outlasts the
   settlement settles its site `effect/indeterminate` with the count
   named, and is never read as the driver's success. A full hold no
   longer exists to lose a row, so its reason text is retired.
3. #433 owns no spill file. Nothing is written to disk beside the
   journal, so there is no file to clean up and no reaper to run after a
   killed owner.
4. What one site holds of its driver's checkpoints, in line bytes, is
   the sum of the transport's stdout queue (64 lines of at most 16 MiB),
   the handoff to the sink (64 checkpoints), the hold, and the report,
   which keeps every checkpoint up to 64 MiB beside 1 MiB of stderr. The
   handoff and the hold together stay within 64 MiB, since no row is in
   both. A panel multiplies each term by its members. The module
   documentation of `engine/checkpoints.rs` states the same sum by the
   constants' names.

The hold is a second copy of rows the report keeps, and the heap a
parsed row takes beside its line is #342's to measure. Host-configured
limits and the stdout queue, bounded only by its count of lines, remain
open. No contract, event type or frozen byte moves, and rows journaled
under contention match a run without it byte for byte.

### Erratum (#433 slice 4)

Status: accepted — operator ruled in chat 2026-10-13 (#433 slice 4,
#666), with the stdout queue's byte bound at 64 MiB. Rule 4 above stands
as it was accepted; this corrects its sum without rewriting it.

Rule 4's sum understated the transport and overstated a panel. The
transport holds two lines in flight beside its queue: the one its reader
has read and not yet queued, and the one the attempt loop parses, each
at most `FRAME_BYTES` (16 MiB) and its newline. Its queue is now bounded
in bytes too, by `STDOUT_BYTES` (64 MiB of lines before their newlines,
four frames' worth) beside its 64 lines (`STDOUT_LINES`), so it holds at
most 64 MiB and one newline for each of its lines, not 64 lines of
16 MiB. That term holds while `STDOUT_BYTES` is at least `FRAME_BYTES`,
since a line heavier than the queue's bound passes alone into an empty
queue; #662 keeps the relation or restates the term. `FRAME_BYTES` excludes the newline, so a row's line is at most
`FRAME_BYTES` and one byte. A panel's members feed one shared handoff of
64 rows, and each member holds at most one more while it waits on a full
handoff; the handoff does not multiply by members. The corrected sum for
one site, in line bytes:

- the transport's two lines in flight, at most `FRAME_BYTES` and a
  newline each, beside its reader's fixed 8 KiB read-ahead;
- its stdout queue, at most `STDOUT_BYTES` and a newline for each of at
  most `STDOUT_LINES` lines;
- the handoff, the row its driver holds while waiting on it, and the
  hold, together at most `CHECKPOINT_BYTES` (64 MiB), since every row in
  them is one the transport admitted and no row is in two of them;
- the report, at most `CHECKPOINT_BYTES` of checkpoints beside
  `STDERR_BYTES` (1 MiB) of stderr.

A panel multiplies the transport's terms, its lines in flight, its queue
and its report, by its members. The handoff, its waiting rows and the
hold are bounded by `CHECKPOINT_BYTES` for each member, since every row
in them is one its member's transport admitted. The module documentation
of `engine/checkpoints.rs` states the same sum by the constants' names.

The #464 addendum's rule 5 closes on what the sink has not yet taken
never growing "beside the bounded hold". That clause cites the 16 MiB
bound rule 1 above retired; the hold is bounded now by the transport's
checkpoint limit alone, and the handoff is bounded with it. The
addendum's closing paragraph lists the stdout queue, bounded only by its
count of lines, as open: this erratum's queue term closes it, and only
host-configured limits remain open, in #662. No contract, event type or
frozen byte moves.

## Addendum — 2026-11-13: nothing but an annotation is written after a terminal event (#440)

Status: accepted by the operator's ruling on #440 of 2026-11-13 ("prioritize it … complete #440"; "go with all recommended"), with each recommendation below taken as written.

The fence narrows a race but cannot close the case it was named for. Its
own carve-out disarms it at `effect/started`, so an attempt that settles
after a conclusion still lands (shape (A), 2026-09-26); and an operator
verb journaled its command before judging the run, so a second stop after
a conclusion still lands (shape (B), 2026-11-12). Either leaves an event
after `run/stopped`, and `fold` refuses the run from that seq on forever.

1. **One home for the rule.** `brokkr_core::fold::lawful_after_terminal`
   reads the transition relation's terminal column (`ROWS`). Nothing
   else in the tree names the set of annotations: the store, the operator
   verbs and `fold` all read that function or the relation it reads.
2. **The store refuses inside the write transaction.** Every append seals
   through `chain::seal_and_insert`, which refuses a non-annotation on a
   run that has reached a terminal event with `StoreError::AfterTerminal`,
   naming the run, its status and the refused type. Nothing is written —
   no event, no cool-down row, no projection. An annotation still lands.
   An event type a newer engine adds is refused until the relation admits
   it.
3. **The read is bounded, and fails closed on every journal.** The
   summary's fold answers first while it stands at the head; a terminal
   status is absorbing and answers wherever it stands. A row absent,
   behind or wordless falls back to an index read of the run's terminal
   events (`event_index_terminal`, a partial index on `events`), not a
   walk of the tail: the answer is whether the run has *any* terminal
   event, so a pre-#440 journal whose terminal event sits under later
   non-annotation events is still refused instead of read as live. The
   terminal types are brokkr-core's one list. The check measured 38 VM
   steps on a run with ten events and 38 on one with ten thousand; the
   index costs 2,040 B of SQLite's schema memory on a fresh journal
   (`SQLITE_DBSTATUS_SCHEMA_USED`, before and after, under the bundled
   SQLite 3.54.1), well under ruling 9's cap.
4. **Operator commands judge before they write.** In `disposed` — the
   path `stop` and `retry` share — a concluded run is refused before the
   first append with `EngineError::AlreadyConcluded`, whose type carries
   core's `Status` and `OperatorCommand` and whose words the view reads
   from `concluded_command_text`: `run '…' is already concluded (stopped);
   stop appends nothing`. Nothing is written, not even
   `operator/commanded`, and the view's offer says the same thing rather
   than that the refusal was journaled. The annotations (`classify`,
   `supersede`, and `acknowledge`, which writes no event) keep working on
   a terminal run. `conclude`'s `AlreadyConcluded` is unchanged, and a run
   concluded in its own fence window now reaches that same refusal rather
   than journaling a second command.
5. **A late driver ends, on every append path.** When an engine append
   meets the store's refusal it ends with `EngineError::ConcludedBeneath`,
   whose type carries the conclusion's `Status`, the refused `EventType`
   and the attempt whose report is lost: the settlement, the checkpoint
   sink's flush and settle, and the broker calls settled behind them all
   map the store's refusal here. It names the conclusion and says the
   attempt's report is lost because the conclusion already closed it
   `effect/indeterminate`. It writes nothing more, retries nothing and
   folds no further.

The fence's carve-out still stands: an attempt's own checkpoints and
settlement are journaled unfenced while it is open. What changes is that
they can no longer land after the run is over. A driver that was alive but
silent when the conclusion was written now stops at its next write with
the conclusion named, instead of corrupting the journal.

Out of this unit, named for the PR: unit 2 makes `conclude` and `operator
stop` refuse while a live driver holds the run, which needs a per-run
liveness signal and a short decision; unit 3 stops a quarantined run from
holding its worktree and repairs an already-broken run. No contract, event
type or frozen byte moves.

## Addendum — 2026-12-01: a live wait's fence moves over a lift-only tail (#1035, decision 0106 ruling 3)

Status: accepted — operator ruled in chat 2026-12-01 ("accept the 0029 addendum"), asked in PR #1517 for decision 0106 slice 0106c3b and recorded on #1035 (c-7318397111).

An engine waiting in a cool-down may advance its armed fence over a tail
made entirely of `operator/commanded` events for `lift` and
`operator/accepted` or `operator/rejected` events for commands of that
same kind. The engine carries the run's account through the new head
before moving the fence. Any other event in the tail keeps the fence
where it was, so the engine's next fenced append refuses `JournalMoved`.

Decision 0106 ruling 3 lets the live engine see a lift and probe while
the ordinary wait is in progress. The grant rows and the lift's acceptance
are written in the same fenced transaction. This lets the waiting engine
observe the operator's authority without carrying another writer's facts
past the fence.

`Engine::advance_fence_over_lifts` applies this rule from `take_cooldown`.
`an_indeterminate_panels_retried_wait_is_lifted_on_its_waited_effect` pins
the advance and must fail with `JournalMoved` when the advance is removed.
`a_non_lift_peer_append_during_wait_keeps_the_engines_fence` and
`a_lift_and_an_annotation_during_a_live_wait_keep_the_engines_fence` pin
the refusal for a non-lift tail and a mixed tail.
