# Architecture

**Status**: the system as implemented. Where this page and a numbered
[decision](docs/decisions/) disagree, the decision wins. The blueprints
it grew from are kept, superseded, in [docs/history/](docs/history/).

Brokkr is a deterministic process manager wrapped around stochastic,
fallible effects. You hand it a feature and a **recipe**: a delivery
strategy as reviewable data, identified by content digest. The engine
drives agent sessions through the recipe's phases and rules on each
typed result with a pinned first-match-wins table. Sessions are
leaves; only the table selects a transition. Unknowns never advance:
schema violations, unmatched results, exhausted retries and security
findings park or stop the run with the raw evidence attached. Every
claim — done, verified, parked, stopped, paid — is a journaled fact
that replays byte for byte, and the operator's judgment enters only as
journal events. They are hash-chained and unsigned (decision 0008
defers signing): a verified chain detects an edit that left the hashes
stale, not a rewrite that recomputed them, nor who wrote it.

## The shape

```mermaid
flowchart TB
  operator([operator]) -- "run · resume · retry · stop" --> cli
  subgraph binary["the brokkr binary — how far a delivery advances"]
    cli["brokkr-cli<br/>commands · embedded UI · driver entry"]
    runtime["brokkr-runtime<br/>engine loop · bundles · recovery · the boundary"]
    core["brokkr-core — PURE<br/>envelope · hashing · fold · policy"]
    store[("brokkr-store<br/>SQLite journal, hash-chained")]
    store-pg[("brokkr-store-pg<br/>PostgreSQL storage backend")]
    store-http[("brokkr-store-http<br/>HTTP storage backend and its server")]
    protocol["brokkr-protocol<br/>forge-driver/v1 over stdio · the capability grammar"]
    hands["brokkr-hands<br/>the sandbox: the box · secrets · the broker's records"]
    provider-io["brokkr-provider-io<br/>private OpenCode seat state · host-only Vibe OIDC refresh"]
    drivers["brokkr-drivers<br/>the built-in harness drivers"]
    view["brokkr-view — PURE<br/>one display derivation"]
    bridge["brokkr-bridge<br/>Looper dispatch over verified journals"]
    cli --> runtime & view & bridge & core & store & store-pg & store-http & protocol & hands & drivers & provider-io
    provider-io --> drivers & core
    runtime --> core & store & protocol & hands
    view --> core
    bridge --> core & store & runtime & protocol
    store --> core
    store-pg --> core & store
    store-http --> core & store
    protocol --> core
    hands --> protocol
    drivers --> core & protocol & hands
  end
  drivers -- "NDJSON" --> harness([Claude Code · Codex · dsh · LaneTally · Qoder CLI · Antigravity CLI · opencode · pi · exec<br/>capability, as leaf effects])
  seatbelt-probe["brokkr-seatbelt-probe<br/>test-support"]
```

Every edge is a declared dependency, every `[dependencies]` entry between
workspace crates is an edge, and every crate is drawn (decision 0037).
`brokkr-cli` acts as the composition root owning `StoreTarget` backend selection
and the concrete `brokkr-store-pg` and `brokkr-store-http` dependencies, keeping `brokkr-runtime`
backend-agnostic against `brokkr_store::ports` traits (decision 0128; Slice 2
wires `Engine`, `launch`, and `dispatch` generically against those ports,
decisions 0131 and 0148).

`brokkr-core` performs no I/O, clock reads, randomness or process execution,
so state and ruling replay exactly; effects sit above, journaled.
`brokkr-view`, equally pure, renders one answer, HTML or terminal text, from
`brokkr-core`, `serde`, `serde_json` and `unicode-width` alone (decision 0013). Gates hold both
against mistakes, not adversaries (decision 0071 ruling 1): `clippy.toml`,
`deny.toml` bans, `brokkr-cli/tests/layering/`.

Brokkr decides how far delivery advances. Product priorities are decided above
it; costs are measured beside it from seat ids and checkpoints; harnesses below
supply capability. None overrides another layer's authority.

## The journal is the run

```mermaid
flowchart LR
  e1["seq 1<br/>run/started"] --> e2["seq 2<br/>phase/entered"] --> e3["seq 3<br/>effect/requested"] --> en["seq n<br/>…"]
  e2 -. "previous_hash" .-> e1
  e3 -. "previous_hash" .-> e2
  en -. "previous_hash" .-> e3
  en ==> fold{{"fold(events)"}} ==> state["RunState<br/>phase · control status · protocol cursor · counters"]
```

Every event is a hash-chained envelope
([contracts/event-envelope.v1.schema.json](contracts/event-envelope.v1.schema.json)):
`seq` contiguous from 1, `previous_hash` chaining, `event_hash` over the
canonical bytes, `causation_id` naming the event that caused it. The
fold derives everything, and an event impossible at the current cursor
fails it closed: a journal that violates the protocol is corrupt, not
reinterpretable. Replay is byte-deterministic. Resume is replay.

```mermaid
flowchart LR
  db[("forge.db<br/>append-only triggers · chain built inside the append transaction")]
  db -- "export" --> ndjson["canonical NDJSON + pinned manifest"]
  ndjson -- "verify-run" --> offline["chain · envelopes · fold — offline"]
  ndjson -- "import" --> other[("another journal<br/>byte-identical · run-id collision refused · never merged")]
  db -- "anchor" --> ref["refs/forge/‹run›<br/>tamper evidence, unsigned"]
```

A concurrent writer conflicts instead of forking history. Import
relocates one run; journals never merge (decision 0027). The anchor is
evidence, not proof: the ref is unsigned, and decision 0008 defers the
signing service.

`journal backup` takes one consistent snapshot of the whole journal
(decision 0100). With `--bundle`, a `brokkr.recovery-bundle.v1` adds
each run's pinned manifest and, where `--artifacts-root` or `--repo`
names their source, the cited artifacts within a size bound and the
referenced Git objects and `refs/forge/*` anchors, sealed by a
`bundle.json` written last; `journal restore` verifies every byte before it
publishes anything, `journal prune` applies retention, and `journal
restore-drill` rehearses a restore offline (decision 0141). Credentials
and harness transcripts are never copied. `--sign-key` adds a detached
Ed25519 signature over `bundle.json`, and `--verify-key` on `restore`,
`restore-drill` and `journal verify-backup` checks it offline; an
unsigned bundle stays integrity-only and byte-identical (decision 0145).

`brokkr-store` reaches its three concerns — the run event log, the
rebuildable projections and the queue's coordination — through three
synchronous ports, with one `Journal` facade holding the domain rules
over any backend (decision 0128). Alongside monolithic `forge.db`, the
local split backend (per-run event files, `index.db` and `queue.db`),
`brokkr-store-pg` and `brokkr-store-http` implement those ports (decisions
0128 and 0156). `brokkr-store-http` holds the synchronous `HttpStore` and
the thin `Server` that serves any backend of the three ports over one
closed `/v1` JSON contract; `brokkr serve` serves `sqlite:`, `fs:` or
`postgres://` over authenticated HTTPS with scoped `read`, `worker` and
`admin` bearer tokens, certificate files for non-loopback listeners, and
the journal's dispatch lock held while it serves (decision 0156,
[#1463](https://github.com/feedback-loop-ai/brokkr/issues/1463)).
`brokkr-cli` selects a backend via `--store` (`sqlite:`, `fs:`,
`postgres://`, or `https://` with loopback `http://`) or
`BROKKR_STORE_URL` for `run`, `resume`, `runs`, `runs list`, `runs
inspect`, `runs conclude`, every `runs operator` command, `doctor`,
`queue add`, `list`, `cooldowns`, `repin`, `merged` (PostgreSQL) and
`queue dispatch` (`--once` and the standing `--every`) (decisions 0131,
0148 and 0156, #1455 Slices 1 to 2B). `BROKKR_STORE_TOKEN` resolves
through the secrets resolver and `--secrets-file` selects the store on
every `--store` verb; the token has no `Display`, a redacted `Debug`, and
never appears in a URL, log line or error (decision 0012). Every backend
holds a real per-run lock and a per-store dispatch lock (a canonical
`flock` on SQLite and `fs:`, a session advisory lock on a dedicated
PostgreSQL connection, connection-held lock proofs on HTTP), fences its
cooldowns and reconciles a dispatcher's stranded claims. A SQLite journal
with more than one hard link is refused by name at every open and lock
acquisition, because SQLite gives each name its own WAL; the canonical
path is the single lock identity. PostgreSQL moves from schema 4 to
schema 7 on its next writable open: version 5 adds per-realm queue
columns and the additive `brokkr_queue_merges` table, version 6 adds
session and route fences, event-log bindings and lock fences, and version
7 adds `brokkr_runs.origin_host`. That column holds the fingerprint of the
machine and account a run is driven from, as the driving engine states it;
SQLite keeps the same fact in `runs.origin_host`, and a served journal
records its caller's, never the server's own. A seat rejoins a kept
session only where the recorded origin equals this host's: another host's
origin, a `NULL` one (an imported or older run) and a backend that keeps
none (`fs:`) spawn cold. On
PostgreSQL, probe holds, cooldown rounds and provider lifts are still not
stored: a probe hold or a lift refuses with a typed error before anything
is appended, and a cooldown round comes back `Ok(RoundAppend::NoTable)`
unwritten, on which the engine parks the run; an HTTP store refuses probe
holds the same way. `runs operator acknowledge` and `settle` refuse on a
decoupled backend (decision 0148 ruling 2). `journal reindex` accepts
`--store` / `BROKKR_STORE_URL` for `fs:`, `postgres://` and `https://`
(refusing `sqlite:`), and `journal migrate` copies via `--from` and
`--to` without reading `BROKKR_STORE_URL` (SQLite to an absent or empty
`fs:` directory or a PostgreSQL database that passes `migrate`'s
emptiness check, or `fs:` to a PostgreSQL database that passes it;
decision 0130). The check probes eight tables (runs, events, the two
projections, queue entries and waits, provider cooldowns and, since
decision 0138 slice 1, `brokkr_worktrees`); they are the tables a
migration fills, not the whole schema, which at version 7 also holds
coordination tables such as `brokkr_queue_repins`,
`brokkr_queue_merges`, `brokkr_fence_epochs`, `brokkr_event_log_bindings`,
`brokkr_coordination_binding` and `brokkr_lock_fences`.

Queue entries carry a first-class `realm` column (SQLite queue storage
version 9, PostgreSQL schema version 5), read once from the launch and
filled for older entries by an additive idempotent migration; an unmapped
launch has realm `NULL`, never a sentinel, and a re-pin never moves an
entry to another realm (proposed decision 0152,
[#1587](https://github.com/feedback-loop-ai/brokkr/issues/1587)). A place
and `queue move` stand within one realm's queue; the claim and listing
walk the realms in turns by their latest claim while priority orders only
within a realm, and every candidate still passes the one global admission
judge. `--after ENTRY:CONDITION` waits cross realms. `queue list`,
`judge` and `move` cover the active realm (`--realm`, `--repo` or the
working directory) unless `--all-realms`, labelling each entry with its
realm and reporting `realm` in `--json`; a realm's hold and release
(ruling 6) is specified and unbuilt. `queue judge|move|hold|release|drop`
accept `--store` (conflicting with `--db`, with the same precedence over
`BROKKR_STORE_URL` as `queue list`) and act on the SQLite journal only
(decision 0131 R5,
[#1531](https://github.com/feedback-loop-ai/brokkr/issues/1531)):
`sqlite:<path>` names that journal and `fs:`/`postgres://`/`https:` fails
closed as `JournalOnly` before opening any store. `queue merged` records
merges on SQLite and PostgreSQL with the same entry-state refusals and
remains SQLite-journal-only on `fs:` and `https:`. Each entry-changing or
judging queue command names the resolved journal or store target
(`sqlite:<path>`, `fs:<dir>`, redacted `postgres://…` or `https://…`) on
`stderr`, and backend `queue list` warns on `stderr` that its entry ids
are not accepted by SQLite-journal-only commands. `queue sweep`, `runs
rerun`, the other `journal` commands (except `journal verify-backup`,
which verifies the backup directory it is given offline and opens no
journal), `stats`, `watch` and `tui` still open `forge.db`
([#1455](https://github.com/feedback-loop-ai/brokkr/issues/1455)).

Decision 0138's first two slices
([#1445](https://github.com/feedback-loop-ai/brokkr/issues/1445))
build the store's side of dispatcher worktrees and the boxed seat's
private Git. Slice 1 (rulings 1 to 4) adds an additive `worktrees`
record in SQLite and PostgreSQL, `queue add` fixing each entry's base
commit (`--base <rev>`, else the head of the realm's default branch),
per-realm worktree roots in `forge.host/v6` that `doctor` checks, and a
dispatched run's state resolved outside its checkout. Slice 2 (ruling 7,
decision 0153) gives a `namespace`-boxed seat in a linked worktree a
private Git common directory holding only its own branch, the run's
anchors and read copies of the default branch, and promotes its commits
to the host branch in one compare-and-swap ref transaction when the
attempt settles, keeping the private store for recovery when promotion
is refused. The dispatcher does not yet make, hand out or remove a
tree; that is the decision's later slices.

## Every effect, in order

```mermaid
stateDiagram-v2
  direction LR
  [*] --> requested: effect/requested committed
  requested --> started: effect/started durable, then the driver spawns
  started --> started: effect/checkpointed
  started --> succeeded: effect/succeeded
  started --> failed: effect/failed
  started --> indeterminate: effect/indeterminate · crash · driver vanished · in flight at restart
  succeeded --> [*]: typed result to the table
  failed --> requested: attempts < max_attempts
  failed --> parked: run/parked · attempts exhausted
  indeterminate --> parked: run/parked · never auto-retried
  parked --> [*]: awaiting_operator, raw evidence attached
```

The order is the durable outbox: the request is committed before
execution, the start is durable before the driver spawns, checkpoints
land as they arrive, and each attempt ends in exactly one terminal
fact. A crash at any boundary recovers without losing a committed fact
and without turning an uncertain effect into a success. Seat input is a
pure function of the journal and the pinned bundle; recovery rebuilds
it and refuses to execute anything whose digest differs from what was
requested.

Autonomy is bounded (decision 0006). A failure known to come before
the executor began work retries up to `max_attempts`. Once a driver has
accepted the work, a failure it reports retries only
where the pinned manifest proves every executed site could reach the
worktree alone (under `namespace`, `seatbelt` or `container`, with
`network: false`, no writable bind and no `writes` capability); anywhere else it is `indeterminate` and parks. A timeout,
deadline kill or lost result is `indeterminate` and never retries,
because a retry could duplicate or re-pay for finished work, except on
a single `exec` site the operator pinned `replay: deduplicates`, whose
driver echoed the effect's `idempotency_key` and whose cleanup settled
(decision 0140). Every such ruling is journaled with its `replay`
basis, and no general exactly-once promise is made. Exhaustion, schema violations, unmatched results and unknown
anything park the run with the raw evidence attached — never repaired,
coerced, or handed to a model to fix (decision 0001). Operator commands
are journal events, not prose. `runs operator supersede` records the named
residual findings an operator closes, with the actor and optional closing-run
citation (decision 0047); it does not rewrite a past verdict or resume a
completed run.

## Policy is data

```mermaid
flowchart LR
  result["typed result<br/>from the seat"] --> inputs
  engine["engine-owned inputs<br/>consecutive_failures · drift_detected · dirty_worktrees · reviewed_heads<br/>strategy · fixes_docs_only · verified_candidate · realm_facts · junction · visits_‹phase›"] --> inputs
  declared["inputs the seat declared"] --> inputs
  other["anything else"] -- "dropped before the table or the record" --> bin["nothing"]
  inputs["evaluation inputs"] --> table{{"policy.json<br/>first match wins · closed vocabulary"}}
  table --> next["next phase"]
  table --> park["park → awaiting_operator"]
  table --> stop["stop"]
  table -- "nothing matched" --> park
```

The strict core evaluates the table first-match-wins (decision 0004).
The condition vocabulary is closed and checked at load, so a misspelt
key refuses to load rather than silently never firing. An absent input
never satisfies a condition; an unreadable one parks. Provenance is
compile-time (decision 0007): engine-owned inputs overlay anything a
seat claims, declared inputs pass, everything else is dropped before it
reaches the table or the record.

The outer machine is a linear state machine by constitution (decision
0002): one active phase, a totally ordered journal. This is the `fast`
recipe's table, the one the front page runs:

```mermaid
stateDiagram-v2
  direction LR
  [*] --> implement
  implement --> implement: broken, once
  implement --> verify: complete
  implement --> review: docs-only returned fix
  verify --> review: pass
  verify --> implement: fail, bounded by visits_implement
  review --> ship: clean · low/info residual as named debt
  review --> implement: residual above low, bounded by visits_implement
  implement --> parked: blocked by its environment
  review --> parked: reforging exhausted
  ship --> ship: ready
  ship --> review: HEAD drifted
  ship --> done: shipped
  implement --> stop: blocked by the work · broken twice
  verify --> stop: fail at exhaustion
  review --> stop: security-hold · above-medium residual at exhaustion
  ship --> stop: dirty tree
  parked --> [*]: awaiting_operator
  done --> [*]
  stop --> [*]
```

`brokkr library compile` rejects any table where the protected review phase can
be skipped on a path to a non-stop terminal. The way back is bounded in
the machine's own vocabulary (decision 0022): a rule may read
`visits_<phase>_gte`, the same count the graph renders as `×N`, and a
rule may rule a park instead of a phase. The seat a run returns to
receives the result that sent it back as `context.returned_from`.

The world is chosen at invocation (decision 0023): `realms.json` names
the repositories a run may see and the journal they share, is pinned by
content hash into the run manifest, and `resume` rehydrates it from that
pin rather than from the disk. A **crossing** is a file one realm
publishes and another pins by its bytes, verified at world load
(decision 0057).

## A bundle, resolved

```mermaid
flowchart LR
  base["recipe: base"] -- "extends" --> leaf["recipe: derived<br/>differences only · override / remove markers"]
  leaf --> compose{{"compose — pure, leaf-first"}} --> flat["ONE flat bundle<br/>policy · seats · charters"]
  flat --> resolve{{"resolve"}}
  agents["agents/‹name›.json<br/>charter · model chain · limits · inputs · tools"] --> resolve
  adapters["adapters/‹provider›.json<br/>model ids · permissions · trust_tier · egress class per route"] --> resolve
  resolve --> checks{"gate site → trusted tier?<br/>secret bindings → route class ≥ minimum?<br/>every declaration expressible?"}
  checks -- "no" --> refuse["compile refuses, naming agent · provider · capability"]
  checks -- "yes" --> manifest["run manifest<br/>digest pins recipe, chain and adapters<br/>resume uses exactly this or refuses"]
```

A bundle is reviewable text: policy, one seat per phase, pinned by
content digest. A seat is a single session or a **panel**: members fan
out inside one effect, join as a barrier in declared order, and a
closed-vocabulary aggregate produces the one typed result the machine
sees. On a parked panel, `runs operator retry --member <tag>` re-runs the named
members and carries settled verdicts from their original attempts only when
the reviewed head, clean tree, pinned bundle and inputs still match, at both
command and execution time (decision 0093). A sequence member uses
`<step>:<member>`; only a first-step panel can carry. The same aggregate and
policy route the joined result. The journal and view name each carried
verdict's source attempt; plain retry runs every member. A run driven with
`--secrets-file` uses the same store on the member retry.

Composition (decision 0017) is a pre-pass over recipe sources that
resolves the chain into one flat bundle before anything is parsed: no
inheritance at run time, no dynamic lookup. Named things merge by name,
redefining needs the marker, removal fails if its target is absent, and
the constitutional lint runs on the resolved table.
Two later forms resolve the same way, at compile (decision 0136,
[#1336](https://github.com/feedback-loop-ai/brokkr/issues/1336), slices
1 to 3): a crew (`--crew`, `--seat`) swaps agents or overlays models,
efforts and limits onto a recipe's seats at launch, and a chain recipe's
`stages`, each checked against its predecessor's typed `outline`, flatten
into one bundle with stage-namespaced phases. A stage's closed-table
`junction.on_ending` routes each of its non-`stop` endings to another
stage or a non-`stop` end, checked at compile as an acyclic, reachable
graph that covers every such ending (`stop` is never routed and still
stops the run); the engine journals the arm it took as `inputs["junction"]`. All
are pinned in the manifest, and `resume` refuses drift. Deploy targets
and vested authority (slice 4) are not built.

Two opt-in seat and phase rules also compile into the bundle. A gate
seat's `gate_read` may let a return visit read only the delta since the
head it last reviewed, falling back to a full read on any closed trigger
it cannot prove safe and journaling which it took as `gate-read/v1`
(decision 0154). A recipe's `approvals` map holds a phase until a quorum
of digest-bound, single-use operator approvals for the current candidate
is in the journal (`brokkr runs operator approve`, decision 0147).

Agents and adapters are data (decision 0016). Unsupported capabilities are
explicit refusals. Each driver-bearing site declares `work` or `gate`; gates
require a trusted adapter. Secret bindings require the resolved route to meet
the bundle's `egress_minimum` (decisions 0021 and 0036).

Egress classes are `local`, `contracted` and `uncontracted`, declared for the
adapter's destination and separately for each route it serves. Unknown tiers
are untrusted; unknown classes and routes are uncontracted. A local endpoint
gets no gate authority merely by being local. Fallback is bounded to failure
before acceptance; sessions cannot switch models midway. Authorising adapters
are pinned, so a changed trust declaration changes bundle identity.

## Triage, the council and the SDD route

`recipes/triage` opens with a chief-grade **triage** gate that rules a
closed delivery class: `chore`, `feature`, `design`, `engine` or
`escalate`. The fold keeps it as the engine-owned `strategy`, and
`select` bodies read it to seat the later offices (decision 0041).
`design` and `engine` take the spec-driven route of decision 0042:
specify, clarify, design, tasks and analyze, then implement. The
**council** is Brokkr's: position seats argue as a panel and a chief
architect drafts. The **dialect** is the realm's: `realms.json` names
one, such as OpenSpec, whose validate and check tools Brokkr pins and
runs as boxed exec gates; the dialect's own workflow never drives the
machine. Returns are bounded by `visits_<phase>`: a spec defect goes
back to specify, an oversized implementation back to triage.

A dialect's artifacts track one slice of work and are never the realm's
living truth (decision 0081): the decisions rule, this page maps what is
built, and the code and tests are the executable contract. This repository
speaks OpenSpec. A change under `openspec/changes/` is a slice in flight;
`openspec/specs/` is the tool's record of the requirements archived slices
left, not a contract, and where it disagrees with a decision or the code,
the decision and the code win. A change is archived by the dialect's archive
step when every task in its `tasks.md` is ticked, and a test refuses a
finished change left in place. An evidence ledger belongs in
`docs/evidence/` or a run's `refs/forge` anchor, not in a change directory.

## Drivers

```mermaid
sequenceDiagram
  participant E as engine
  participant D as brokkr driver ‹kind›
  participant H as harness
  E->>D: hello
  D-->>E: capabilities
  opt the driver supports resume
    E->>D: resume — the session it opened
  end
  E->>D: start — seat prompt, result path, deadline
  D->>H: spawn on the host
  D-->>E: accepted
  loop each turn
    H-->>D: session stream
    D-->>E: checkpoint — bounded: turns · tools · usage · cost
  end
  H-->>D: exit, typed result file
  D-->>E: result
  E->>D: shutdown
  opt answered by the adapters, never sent · a deadline kills the process
    E->>D: cancel
    D-->>E: cancelled
  end
  Note over E,D: unknown message types fail closed · a driver that vanishes after accepted leaves the attempt indeterminate
```

Drivers speak `forge-driver/v1`
([contracts/driver-protocol.v1.schema.json](contracts/driver-protocol.v1.schema.json)):
NDJSON over stdio, stdout protocol-only, stderr captured and never
journaled: the journal names it by content-free evidence alone.
The adapters for Claude Code, Codex, dsh, LaneTally's Claude Code wrapper,
Qoder CLI, Antigravity CLI (`agy`), pi, opencode, Grok Build, Muse Code and
any prompt-in/result-file-out harness (`exec`) are built in as
`{brokkr} driver <kind>` (decision 0009).
Inside `brokkr-drivers`, the built-in `AdapterKind` variants use the modules
under `drivers/`. Claude and LaneTally share `claude.rs`. The other kinds
each have a module. The crate-private `HarnessDriver` trait is dispatched
statically over `AdapterKind`, with `SeatArgv` / `ArgvBuilder` and a
shared held-stream loop (decision 0133), bound
by the cross-crate harness-dispersion layering gate
(`brokkr-cli/tests/layering/harness_dispersion.rs`). Before a model
driver spawns a session it refuses an installed harness whose major
version differs from any version its adapter measured (decision 0149).
Qoder, agy, pi, opencode, Grok Build and Muse Code ship their adapter
declarations as examples under `docs/examples/adapters/`; the last two,
like opencode and pi, are provisional level-one harnesses listed under
`provisional_offices` and never gates (decisions 0075, 0165, 0166, 0172
and 0173).
The protocol stays language-neutral for third-party drivers. What stands around a seat's
hands is the realm's **boundary** (decision 0046): `namespace`,
`seatbelt`, `container`, `harness` or `open`, pinned per site, rendered
*unboxed* under `harness` or `open`; hands-less seats get none. Decision 0008's `driver.confine` is refused
(0046 ruling 5); container configuration lives in the realm and
its optional container profile (decision 0142).

Built today: `namespace` (Linux/WSL2, bubblewrap), `container`
(unprivileged outer-container execution, decision 0142),
`harness` and `open`; `seatbelt` refuses at start. Harness gates need a measured
adapter fragment, so not every shipped recipe runs under `harness`
([status](docs/status.md)). The manifest pins the selected boundary, and
CLI, TUI and web readouts retain that fact.

## Verification, in layers

| Layer | What it pins |
|---|---|
| Differential corpus | A frozen 97-case corpus in [fixtures/](fixtures/) pins the evaluator: contract data, never regenerated. |
| Machine proof | End-to-end scenarios drive the real binary and real subprocess protocol through success, retries, stops, parks, crash recovery at every durable boundary, panels, boxed hands and bundle pinning. |
| Self-delivery | `recipes/self` lets the engine deliver changes to this repository; `shipped` is the sole entry into `done`, and the operator keeps push and merge. |
| Brokkr verification | `recipes/verify` examines a delivered change with a verify seat `namespace` boxes and an unboxed review seat under the operator's Claude Code permissions ([security model](docs/security-model.md)). It has hard-stopped its author's work on a real security finding. |

## The operating surface

Every verb, flag and [exit code](docs/reference/cli.md#exit-codes) is
in the [CLI reference](docs/reference/cli.md), rendered from the
binary's own definitions.
`brokkr system ui`, `brokkr tui` and `brokkr runs inspect` are three renderers over
the same `brokkr-view` models (decision 0014): read-only, no operator
command, nothing written to the journal. `brokkr stats costs` reports per-seat
attempts, turns and USD from journal checkpoints, keyed by the stable
seat ids a cost ledger can join on.

## Release preparation

`release-manager` prepares versions, commit-derived notes, documentation and
organization-profile patches. Its charter is portable; the realm's house file
supplies extensible configuration, covered by the existing house digest and
prompt assembly. Configuration describes required work and evidence; it does
not execute commands or add checks to a gate.

`recipes/release` combines the manager and library reviewer with `fast`'s policy
and `namespace`-boxed exec gates. The shipped verifier is Rust-specific; another stack
replaces it through recipe composition. External patches and base commits are
reviewed in the handoff. Publication and cross-repository application are
verified separately from local run completion.

### Run-level gate entry

Decision 0094 keeps entry out of the bundle manifest. One typed
admission module checks the compiled table and whole-gate assessments;
the engine reads the journaled entry at its start cursor and rechecks it
on resume. Core owns the direction predicate, reachability walk and entry
reader. Runtime observes continued runs; view derives the header sentence
and rail order. The CLI, TUI and browser only paint those facts (decision
0071 rulings 1, 3, 5 and 7).
