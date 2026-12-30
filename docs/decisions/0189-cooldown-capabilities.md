# 0189 — Cooldown reconciliation, probe holds and provider lifts

Status: proposed
Date: 2026-12-29
Built: built

## Context

A reaper settles attempts whose trees have ended. An operator lift grants
a probe or records that a prior grant covers the command. HTTP forwards
lifts but refuses to acquire holds and checks settlement without clearing
a local hold. These service contracts can vary independently (#1812).

## Rulings

1. Following decision 0188, `CooldownPorts` borrows one `CoordinationStore`.
   It lends three object-safe persistence interfaces (decision 0071 ruling 2).
   `ProbeHolds` owns acquisition, ending, checking and settlement.
   `ProviderLifts` owns effect grants, the watermark, granting, recording
   satisfaction and checking satisfaction. `CooldownStore` owns the eight
   reconciliation and round operations below.
2. Keep the original implementor contract. Each adapter call forwards once,
   including the caller's scope and pending-event loader. Backend defaults
   stay on the original contract (decision 0071 ruling 5). A journal keeps
   one coordination owner and checks composition before lending it. Checked
   append retains decision 0156 ruling 4's owner and delegated lock checks.
3. The reaper presents only settled attempts and preserves a backend refusal.
   Acceptance and recovery share a lift writer. It persists one batch or
   marks a covered command handled. The journal still commits the command
   and disposition under the deciding head before this write.

## Disposition of the 19 cooldown, sync and fence declarations

The inventory follows `CoordinationStore` at `049ec643a4f4`, the issue's
reference revision. Retained operations appear on `CooldownStore`.
Compatibility-delegated operations remain on the original backend contract
for journal and service adapters. The internalized lock decision belongs to
the checked append introduced by #1811.

| Declaration | Disposition | Responsibility |
|---|---|---|
| `active_cooldowns` | retained | Read routes still cooling at the supplied instant. |
| `apply_cooldowns` | retained | Apply committed waits idempotently. |
| `cooldown_rounds` | retained | Read the site's recorded rounds. |
| `cooldown_held_rounds` | retained | Read the held kinds for those rounds. |
| `append_round` | retained | Persist a round and its optional hold ending together. |
| `append_clear_fenced` | compatibility-delegated | Keep the original route-fenced callback for backend implementations. |
| `append_clear_fenced_checked` | compatibility-delegated | Preserve the backend's lock check at fence entry. |
| `fenced_append_handles_cooldown_lock` | internalized | The backend selects its lock strategy inside `append_fenced_checked`. |
| `apply_cooldowns_counted` | retained | Return insertion and held-row counts from one application. |
| `mark_cooldown_pending` | compatibility-delegated | Support legacy split-store markers. |
| `mark_cooldown_pending_writer` | compatibility-delegated | Identify the writer and its target sequence. |
| `clear_cooldown_pending_writer` | compatibility-delegated | Clear only the refusing writer's marker. |
| `lock_cooldown_append` | compatibility-delegated | Hold a split writer's lock across append. |
| `sync_pending_cooldowns` | retained | Reconcile all pending writers through the backend. |
| `preflight_sync_cooldowns` | compatibility-delegated | Check session routing and lock liveness before mutation. |
| `sync_pending_cooldowns_for` | retained | Preserve the verified run scope and loader. |
| `sync_pending_cooldowns_checked` | compatibility-delegated | Check the delegated proof at the backend's lock boundary. |
| `clear_cooldown_pending` | compatibility-delegated | Clear through the verified head only. |
| `pending_cooldown_runs` | compatibility-delegated | Enumerate marker targets for backend recovery. |
