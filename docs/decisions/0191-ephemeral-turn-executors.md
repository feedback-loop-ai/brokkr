# 0191 — An optional microVM executes one remote driver turn

Status: accepted (operator ruled in chat, 2026-12-28)
Date: 2026-12-28
Built: built
Amends: 0046

## Context

A driver attempt can run off the host. For #605 and #1609 Slice B,
the engine still owns the durable record. A report of an outer wall
(#217) describes where Brokkr already runs. Decision 0142 relies on that outer container for
local execution. Neither observation nor attestation provisions an
ephemeral runner or proves that it was destroyed.

## Rulings

1. A realm may select `"boundary": "microvm"` in `forge.realms/v10`.
   Earlier versions retain their vocabulary. Every hands site pins the
   resolved word. Even a turn without workspace hands requires an
   executor. Only this selection adds the following closed
   `run-manifest/v16` member, with its exact values.

   ```json
   {"turn_executor":{"boundary":"microvm","protocol":"forge-driver/v1","cleanup":"verified"}}
   ```

   The manifest pins the contract. Machine availability stays outside
   the digest. The start event uses `effect-boundary/v2` for sites with
   hands. The same extension carries host evidence beside the closed
   seat checkpoint on `effect/checkpointed`. An omitted boundary still
   resolves to namespace. Existing realms acquire no service dependency,
   additional pins or background process.
2. The host must have a bound control service that can allocate an
   isolated runner, enforce the attempt budget and verify reclamation.
   `doctor` distinguishes an unconfigured service from a missing backing
   runtime. A tool on PATH, a device node or a reported outer wall cannot
   authorize launch. Run, resume, rerun and dispatched starts refuse
   before creating a run or appending events when unavailable. No local
   driver or less restrictive boundary may substitute.
3. The host owns the request, attempt ID and durable start. Each
   allocation is keyed by that attempt, including a partially completed
   boot. The service carries a fresh `forge-driver/v1` hello and
   capabilities exchange, then a single start naming effect, attempt,
   site, feature and input digest. Only correlated accepted and successful
   result frames with a declared result word can finish the turn.
   This subset has no guest checkpoint, session, model record or rejoin.
   Ambiguous delivery or a malformed response leaves the attempt
   indeterminate. Local worktree evidence cannot establish remote replay
   safety. The driver protocol itself stays at v1.
4. Only the host opens the journal and owns authoritative patches and
   artifacts. The guest has no mount, path, journal handle, credential
   or authority to publish. The reply carries optional patch bytes and
   artifact bytes. After cleanup the host computes their SHA-256 names,
   enforces the retained artifact limit, publishes durably through the
   existing content store and checkpoints the digests. A returned patch
   is evidence. Applying it requires separate host authority.
5. The host requests destruction on every exit, including a failed
   handshake, timeout or lost result. Both successful destruction and
   independent control-plane inspection showing no remaining allocation
   or resources are required. The host checkpoints `VERIFIED` or
   `UNVERIFIED`. Unverified cleanup withholds publication and success
   and records an indeterminate attempt. Optional snapshot and suspend
   are unavailable in this contract and both are recorded as `SKIPPED`.

## Scope and proof

This slice implements the contract, readiness refusal and single-turn
engine path. The in-process control service exists only in tests. No
KVM, Firecracker, daemon, remote endpoint or operator runtime binding
ships here. A real binding needs its own pinned runtime and image
identity, authenticated transport, bounded input and output, policy and
network enforcement, crash recovery and independent teardown evidence
before activation. The fake demonstrates protocol and host behavior
only. It cannot certify native isolation or make a remote gate eligible.

Decision 0071 rulings 1–3 keep realm interpretation pure and put the
multi-operation service seam in hands. Rulings 5 and 9 bind returned
bytes to the existing host artifact store and exercise dispatch through
the journal with a deterministic fake.
