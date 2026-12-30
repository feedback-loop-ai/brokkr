# 0148 — Slice 2B store ports: real locks, fenced cooldowns, reconciled dispatch, and operator `--store` parity

Status: accepted — operator ruled in chat 2026-12-12
Date: 2026-12-06

Built: built
Amends: 0131
Superseded in part by: 0183

## Context

Decision 0131 staged the runtime's storage ports into Slice 2A (the judged
`CoordinationStore::claim_next` and read/add/list/cooldowns CLI surfaces) and
Slice 2B (routing `Engine`, `launch`, `resume`, `operator`, `conclude`, and
`queue dispatch` across `sqlite:<path>`, `fs:<dir>`, and `postgres://`).

An initial Slice 2B cutover left fail-open shims on decoupled backends:
uncanonicalized `fs:` and symlinked `--db` run locks and no PostgreSQL run
lock; stubbed cooldown rounds, probe holds, and lift grants; an unfenced
synchronous port dispatcher with hardcoded `"dispatch"` worker leases, constant
PostgreSQL generation `1`, no stranded `launching` or unspawned `claimed`
reconciliation, no durable realm latches, and no standing `--store` loop;
operator verbs (`acknowledge`, `repair`, `settle`, `classify`, `supersede`,
`retry --member`, `release`, `lift`) silently falling through to workspace
SQLite or skipping preflight and `--by-realm` citation checks; two-transaction
SQLite appends; and O(N) full-stream reads or unbounded `tip.json` growth on
`FsEventLog` appends.

This decision records the exact Slice 2B contract that closes those gaps and
names the remaining explicit fail-closed boundaries on decoupled backends.

## Decision

### Ruling 1 — Real per-run locks on every backend and `conclude` enforcement

1. Both monolithic SQLite (`--db`) and `fs:<dir>` canonicalize their store root
   before deriving lock paths so symlinked `--db` paths, `fs:<dir>`, and
   `fs:<dir>/` always contend on the same `flock` file.
2. `postgres://` takes a real per-run session advisory lock
   (`pg_try_advisory_lock`) on a dedicated PostgreSQL connection held for the
   lifetime of the driver (`RunLock::Remote`) and released on drop or process
   exit.
3. `conclude_in_journal` takes the run's lock before appending, refusing with
   `ConcludeRefusal::Driven` when a driver holds the run (decision 0108
   ruling 2), preserves the exact typed `Refusal` from `dispatch_command_typed`
   (including `ConcludeRefusal::StopRefused { refusal: Refusal::EmptyReason }`
   for empty/whitespace-only reasons), and appends a `classify` annotation when
   an existing stop named another cause (decision 0064 choice 4a).

### Ruling 2 — Real cooldown rounds, probe holds, lift grants, and atomic route-cooldown fencing

1. Decoupled `EngineStore` ports carry no fail-open cooldown or probe stubs.
   `SqliteCoordinationStore` (`fs:<dir>/queue.db`) persists real cooldown
   rounds, held-cooldown metadata (`held`, `max_seconds`), probe holds,
   `provider_lifts` grant rows (`grant_lifts` / `lift_high_water`), and
   route-fenced start checks (`CoordinationStore::append_clear_fenced`).
2. Co-located PostgreSQL (`PgStore`) upgrades its schema from v3 to v4
   (`CURRENT_SCHEMA_VERSION = 4`), adding `brokkr_runs.claim_lease`,
   `brokkr_queue_entries.spawned_at`, `brokkr_queue_latches.{released_by,
   released_reason,released_at}`, and `brokkr_queue_repins` plus an idempotent
   v3 → v4 `ALTER TABLE ... ADD COLUMN IF NOT EXISTS` migration (covering
   `brokkr_provider_cooldowns.{held,max_seconds}`, `brokkr_runs.claim_lease`,
   `brokkr_queue_entries.spawned_at`, and `brokkr_queue_latches.{released_by,
   released_reason,released_at}`) inside the serialized
   `init_schema_tx` writer path while `verify_schema_read_only` continues to
   refuse unmigrated v3 databases with `IncompatibleSchema`. `PgStore` commits
   derived cooldown rows (including `held` and `max_seconds`) inside the same
   database transaction as `EventLog::append_envelopes`, and serializes route
   writes/checks with transaction advisory locks (`pg_advisory_xact_lock`).
3. Before appending a wait-bearing batch to `events.ndjson`, a decoupled
   `fs:<dir>` writer marks its target sequence in `queue.db` with
   `mark_cooldown_pending_writer`. After an append error it may clear its
   own marker only after observing that the stream ends below the target.
   Projection lag and unreadable heads leave the marker for recovery.
   Legacy rows of the form `meta['pending_cooldown:<run>'] = '<run>'` use
   target sequence zero after full-stream verification. Unrecognized marker
   values fail closed with `InvalidData`.
   `Journal::append_clear_fenced` passes a pending-event loader into
   `CoordinationStore::append_clear_fenced` so `SqliteCoordinationStore`
   re-checks and syncs pending peer cooldowns inside its `IMMEDIATE`
   transaction before evaluating the route-clear fence, refusing
   `effect/started` with `QueueRefusal::StartHeld` whenever any peer still has
   an unresolved pre-append marker (`head_seq < target_seq`).
   Flock-based cleanup applies only to writer-tagged rows written under that
   lock. Legacy rows remain until their target is observed. An abandoned
   writer's incomplete final NDJSON record is discarded from cooldown
   catch-up only when the verified prefix ends before its target and includes
   the bytes recorded by the tip. Regular reads continue to report the damage.
4. Post-append port cooldown persistence runs outside `Engine::fence`'s retry
   loop so contention retries never duplicate a committed terminal event;
   `apply_cooldowns_counted` tracks `inserted`, `active_held`, and
   `newly_inserted_held` so `Engine` distinguishes `HeldDrive::Written` from
   `HeldDrive::AlreadyMaterialized` while ending quietly on either; and
   `Replay::caught_up` passes only newly loaded delta suffixes to
   `sync_run_cooldowns`, skipping hashing and DB work when no event carries
   `waits`.
5. Explicit PostgreSQL boundary: PostgreSQL does not yet carry SQLite's
   probe-hold, cooldown-round, or `provider_lifts` tables. On PostgreSQL,
   `append_round` returns `Ok(RoundAppend::NoTable)`, `hold_probe` fails closed
   with `QueueRefusal::ProbeHoldUnstorable`, and `lift_high_water` returns
   `Ok(None)` while `grant_lifts` fails closed with
   `QueueRefusal::LiftUnstorable` before any operator lift event is appended.

### Ruling 3 — Reconciled, host-admitted, detached port dispatcher and monotonic PostgreSQL leases

1. `brokkr queue dispatch` (both `--once` and standing `--every`) honours
   `--store` / `BROKKR_STORE_URL`, holds a real per-store dispatch lock
   (canonical `flock` on `fs:`, dedicated-connection session advisory lock on
   `postgres://`), issues a monotonic `Generation(n)` persisted in
   `brokkr_dispatch_holders`, and uses a unique per-dispatcher worker token
   formatted through the single shared `ports::lease_text` helper.
2. Every port dispatch pass reconciles stranded `launching` entries and
   unspawned `claimed` entries before claiming new work:
   - A `launching` entry is adopted and linked only when a run manifest carries
     both `queue_entry.entry` and the entry's exact `queue_entry.claim`
     generation AND the run's local provenance (`EventLog::run_claim_lease`:
     `<run-dir>/claim_lease` on `FsEventLog`, `brokkr_runs.claim_lease` on
     PostgreSQL v4, `meta[run_claim_lease:<run_id>]` on SQLite) matches the
     entry's active lease (`CoordinationStore::queue_entry_claim_lease`),
     preventing runs imported from unrelated queues from hijacking local
     stranded entries without modifying frozen `run-manifest/v14`; otherwise it
     is reclaimed to `pending`.
   - During pre-link reconciliation (`queue_reconcile_link`), both SQLite and
     PostgreSQL transfer the entry's active claim lease to the adopting
     dispatcher `(worker, generation)` (fenced against the latest holder
     generation), and `reconcile_port` hands that adopting `generation` to the
     spawned driver (`--claim`) and `queue_spawn_port`.
   - A linked `claimed` entry whose `spawned_at` handoff fact has not yet been
     recorded (`!CoordinationStore::queue_entry_spawned(entry)`) and whose run
     is still `Running` with no live run lock has its active claim lease
     atomically transferred to the adopting dispatcher via
     `CoordinationStore::queue_adopt_port` (CAS on the prior lease and
     unspawned state, fenced against the latest holder generation) before it is
     returned in `report.adopted` under the adopting `generation`. Both SQLite
     and PostgreSQL enforce the exact same spawn fence in `queue_spawn_port`:
     the caller must both hold at least the latest holder generation AND match
     the entry's active claim lease `(worker, generation)`, so stale earlier
     generations and wrong workers are always refused with
     `QueueRefusal::Superseded`. Once a detached driver has been spawned and
     recorded immediately after spawn succeeds, quiet held-wait exits are not
     re-adopted on subsequent standing ticks.
   - If `start_claimed_entry` fails after `run/started` already committed (for
     example on `StoreError::ProjectionLag`), `settle_claimed` adopts and links
     the committed run instead of reclaiming and relaunching a duplicate.
3. `Journal::start_run_fenced` creates the run and its initial `RunStarted`
   event atomically (`EventLog::create_run_with_events_fenced`), stamping
   `queue_entry` in the manifest and enforcing the active `launching` claim
   lease inside the same PostgreSQL transaction (`SELECT 1 FROM
   brokkr_queue_entries ... FOR UPDATE`) on co-located backends (and via
   `claim_lease_stands` before event creation on decoupled logs). Failed starts
   are counted via `queue_fail_port` and placed `held` once the bound is
   reached.
4. Port admission judges waits, `candidate.cooling`, `--dispatch` holds,
   durable realm latches (`queue_latches` on SQLite, `brokkr_queue_latches` on
   PostgreSQL), and host `host.json` run/provider/route/boxed ceilings and
   free-space floors. `ClaimCandidate` carries the exact `Seen` pin/latch
   revision read inside `claim_next`'s transaction; realm drift observed inside
   `judge_candidate` returns `Judgement::Latch(finding)` and is persisted
   durably inside `claim_next`'s own transaction against that exact measured
   `Seen` BEFORE `Deferred` or `Claimed` returns (so a crash immediately after
   `claim_next` returns never loses a measured latch, and benign latch refusals
   never abort before `settle_claimed` links a `Claimed` entry). PostgreSQL
   `list_queue` and `queue_entry` read entry payload, pin revision, and latch
   in one single-snapshot `REPEATABLE READ READ ONLY` query so a concurrent
   `queue repin` can never pair an older payload with a newer `Seen` pin token.
   `brokkr queue repin --store <fs:|postgres://>` routes through
   `admission::release_in_coordination` and `CoordinationStore::queue_repin`,
   persisting operator `by`, `reason`,
   timestamp, and pin revision in `brokkr_queue_repins` and marking released
   rows in `brokkr_queue_latches.{released_by,released_reason,released_at}`
   without deleting latch history on PostgreSQL.
   `Capacity::Unmeasured` is always refused (never bypassed), and
   `port_live_runs` censuses live runs once per pass and fails closed on any
   unreadable, corrupt, or unfoldable run.
5. Port `queue dispatch --once` and standing `queue dispatch` spawn detached
   `brokkr queue dispatch drive` child processes (`setsid()`, driver logs
   opened as decision 0110's driver log is — never through a link, closed on
   exec, this user's own mode-0600 file of one link in a directory of mode
   0700 — at `<root>/drivers/<run>.log` for `fs:` and at
   `<state root>/brokkr/drivers/<run>.log` for PostgreSQL, refused where that
   would stand inside the operated tree (decision 0138 ruling 4), and
   `BROKKR_STORE_URL` passed only via environment on
   PostgreSQL while `display_flag` emits passwordless `hint_url()` without
   `***`) after releasing the started `Engine`'s run lock. `dispatch drive`
   verifies `--claim` against `queue_entry_claim_generation` (formatting
   missing generations cleanly as `none`) before resuming, and `run_tick`
   records `queue_spawn_port` only after spawn succeeds.

### Ruling 4 — Operator `--store` parity, shared preflight, and interactive `run_view`

1. `brokkr runs operator`, `brokkr runs conclude`, `brokkr run`, and
   `brokkr resume` resolve `--store` / `BROKKR_STORE_URL` before routing any
   subcommand so no verb silently falls through to workspace SQLite.
2. Port `resolve_run_in_journal` delegates to `selector::resolve` (refusing
   empty `--run ""` as `Blank`). Port operator commands share
   `disposition::input_refusal` (`EmptyReason`/`EmptyOperator`, including on
   `OperatorCommand::Stop`), verify `--by-realm` against the world map on
   `stop`, `conclude`, `classify`, and `supersede`, reuse shared broker
   settlement checks on `release` (when a local store path is present),
   validate and execute `retry --member`, run `lift::preflight_events` and
   check `lift_high_water` before committing `retry`-promoted or direct `lift`
   commands (persisting `provider_lifts` grant rows — and durable zero-row
   satisfaction markers via `CoordinationStore::mark_lift_handled` when an
   existing grant already covers every site — idempotently on SQLite,
   passing the captured round scope directly into grant planning (single
   derivation) and recording typed wait/round scope plus planned grant sites
   (`planned_sites`, including `[]` for zero-row lifts) in
   `operator/commanded.args` (with backwards-compatible deserialization for
   legacy/monolithic SQLite `args`), best-effort persisting on `ProjectionLag`,
   and reloading newly appended suffixes via `Journal::load_after` inside
   `sync_port_lifts` with typed `brokkr-core` command/acceptance readers so
   live `fs:` waits immediately honor crashed lifts without replaying zero-row
   or prior-round lifts),
   and commit `[operator/commanded, operator/accepted|rejected]` atomically in
   one `append_envelopes_if_head` batch.
3. Operator verbs that depend exclusively on monolithic SQLite local tables or
   host quarantine/broker state (`acknowledge`, `settle`, and remote/PostgreSQL
   `release`) fail closed explicitly on decoupled/remote store backends rather
   than falling back to workspace SQLite.
4. `brokkr run` and `brokkr resume` on decoupled backends open `run_view` on
   interactive terminals unless `--no-view` is set, and operator continue
   instructions include `--store <target>`.

### Ruling 5 — Single-transaction SQLite atomicity, O(1) `FsEventLog`, and explicit port boundaries

1. Default monolithic SQLite `EngineStore::append_fenced` and `append_checked`
   route directly through SQLite's single-transaction `Store` methods
   (decision 0089 ruling 3, proved by `BEFORE UPDATE OF folded_seq ON
   run_summary` and cooldown `BEFORE INSERT` trigger `ABORT` rollback tests);
   split-backend `StoreError::ProjectionLag` is handled explicitly in
   `Engine::append_clear_of`.
2. `FsEventLog::append_envelopes_with`, `head`, and empty-suffix
   `read_stream(run_id, from_seq)` (when `from_seq > tip.head_seq`, matching
   SQLite/PostgreSQL incremental `Journal::load_after` polling) operate in O(1)
   using constant-size `tip.json` metadata (tail-verified for seq, hash, and
   terminal status; storing `(status, seq, offset)` on `tip.terminal` while
   backwards-compatibly accepting legacy string-valued `terminal` on terminal
   tails in O(1) and by verifying the annotation suffix on legacy concluded
   runs). Missing or inconsistent terminal evidence requires full verification.
   Versioned `v2` per-attempt marker files live under
   `<run-dir>/marked/<sha256(attempt_id)>.json` and refuse symlinks.
   A missing marker is initialized from verified stream evidence, including
   when a repeated `effect/started` uses that attempt ID. An empty stream or a
   verified sole `run/started` requires no scan to establish that no checkpoint
   precedes the attempt. Legacy unversioned markers are rebuilt before use.
   Decoupled `fs:` pending-cooldown markers use versioned `v2:<target_seq>:<writer_id>` values under isolated
   per-`(run_id, writer_id)` keys guarded by a shared/exclusive per-store
   cooldown-append `flock` so concurrent `HeadMoved` writers never clear a
   peer's live marker, numeric run IDs never collide with sequence cleanup, and
   crashed pre-append writers are recovered and cleared cleanly without wedging
   unrelated routes. Full prefix tamper detection is
   always performed by `read_stream(run_id, 1)` / `Journal::load_verified`. If
   `events.ndjson` sync succeeds and persisting `marked/` or `tip.json` fails
   (e.g. `ENOSPC`), `append_envelopes` returns non-retryable
   `StoreError::ProjectionLag` while leaving `tip.json` at the prior
   `events_len` so the next `head` or append lazily rebuilds without
   double-appending.
3. Two host-local SQLite hooks remain explicit fail-closed boundaries on
   decoupled ports: `EngineStore::started_here` returns `Ok(false)` (never
   claiming local-origin proof for a remote/decoupled run), and
   `EngineStore::record_seat_tree` is a no-op because local scratch-tree
   tracking lives in the monolithic SQLite host store.

## Consequences

- Every Slice 2B storage backend (`sqlite:`, `fs:`, `postgres://`) enforces
  real exclusion locks, fenced cooldowns, host-admitted reconciled dispatch,
  atomic operator dispositions, and fail-closed refusals on unsupported
  SQLite-only verbs.
- Monolithic SQLite keeps its single-transaction atomicity and zero behavior
  change for existing workflows.

## 2026-12-28 addendum to ruling 4 (proposed)

[Decision 0190](0190-member-retry-disposition.md) applies the port command
batch to member retries on both journal paths and specifies how a moving
head affects a plan already checked against a panel.
