# Driver authoring — the `forge-driver/v1` wire contract

A **driver** is the process a seat runs. Brokkr ships adapters for
Claude Code, Codex, DSH, LaneTally and a generic `exec`, but nothing
about the engine is tied to those: a driver is any program, in any
language, that speaks `forge-driver/v1` over stdio.

This guide is that contract, written for someone outside this
repository. The normative sources are
[`contracts/driver-protocol.v1.schema.json`](../../contracts/driver-protocol.v1.schema.json)
for transport and
[`contracts/seat-record.v1.schema.json`](../../contracts/seat-record.v1.schema.json)
for the checkpoint and successful-result record, and the protocol section of
[`contracts/README.md`](../../contracts/README.md); where the shipped
engine is narrower than the schema, this guide says so.

- [Transport](#transport)
- [The message family](#the-message-family)
- [The exchange, in order](#the-exchange-in-order)
- [What the engine actually sends](#what-the-engine-actually-sends)
- [`resume` — rejoining the session you opened](#resume--rejoining-the-session-you-opened)
- [`accepted` is the load-bearing message](#accepted-is-the-load-bearing-message)
- [Checkpoints](#checkpoints)
- [Results](#results)
- [The result-file contract](#the-result-file-contract)
- [Deadlines and kills](#deadlines-and-kills)
- [A minimal driver, in prose](#a-minimal-driver-in-prose)
- [The conformance suite is the acceptance test](#the-conformance-suite-is-the-acceptance-test)
- [Wiring it into a bundle](#wiring-it-into-a-bundle)

The shipped verifier and shipper are not agents or bespoke wire
implementations. Their inline commands dispatch through the generic
`exec` driver and declare workspace hands, so under the `namespace`
boundary the engine runs the whole script through `brokkr hands exec`.
Under `harness` and `open` (decision
[0046](../decisions/0046-the-boundary-is-named.md) ruling 4) the same
`exec` dispatch runs with no verb of Brokkr's around it: the site is
admitted only because its command is the bundle's own pinned `./`
script, it starts in a fixed environment cleared of everything but a
stated table, and on Linux the engine attempts a network narrowing
around it with `unshare` where the kernel permits — attempted, never
stated as off. At every unboxed spawn, as before every boxed one (#832),
the engine re-walks the script's
declaring layer against the identity the manifest pins, and a pinned
byte that moved refuses the gate naming the layer and the key; the
residual is the interval between the re-walk and the `exec`. The
`hands` subcommand gains no verb for any of this. Either way the script
reads the staged prompt only for journal context and the result path,
then writes the ordinary typed result file.

## Transport

NDJSON over stdio, one JSON object per line.

- **engine → driver on your stdin.**
- **driver → engine on your stdout.**
- **stdout is protocol-only.** Any line that is not a valid protocol
  message fails the attempt closed. Do not print banners, progress bars
  or logs there.
- **stderr is captured, and never journaled.** Put your logging there.
  A failed or indeterminate outcome names it in the journal by
  content-free evidence alone: its length, the class of its first byte
  and a SHA-256 prefix (decision 0012's addendum of 2026-11-20). Its
  tail goes to the engine's own stderr, each line under the attempt id:
  the terminal under `brokkr run`, the driver log under `brokkr queue
  dispatch`. A built-in driver masks declared secret values in it on raw
  bytes before any string exists, so an echoed token is not printed there.

Every message, in both directions, carries three keys:

```json
{ "proto": "forge-driver/v1", "msg_id": "<unique string>", "type": "<kind>" }
```

Unknown message types and schema-invalid messages fail closed: the
attempt errors and nothing is guessed at.

## The message family

```
engine → driver:  hello · start · resume · cancel · shutdown
driver → engine:  capabilities · accepted · checkpoint · result · cancelled
```

| Message | Direction | Required fields beyond the base three |
|---|---|---|
| `hello` | → driver | `engine_version` |
| `capabilities` | → engine | `driver`, `version`, `supports` (array; items from `resume`, `checkpoint`, `cancel`) |
| `start` | → driver | `effect_id`, `attempt_id`, `seat`, `input` (object) |
| `accepted` | → engine | `effect_id`, `attempt_id`; optional `session_ref` (string or null) |
| `checkpoint` | → engine | `effect_id`, `attempt_id`, `data` (object) |
| `result` | → engine | `effect_id`, `attempt_id`, `status` (`succeeded` \| `failed`); optional `result` (object or null), `error` (string or null) |
| `resume` | → driver | `effect_id`, `attempt_id`, `session_ref` |
| `cancel` | → driver | `effect_id` |
| `cancelled` | → engine | `effect_id` |
| `shutdown` | → driver | — |

## The exchange, in order

<!-- illustrative version -->

```
engine → { "type": "hello", "engine_version": "0.5.0" }
driver → { "type": "capabilities", "driver": "my-driver", "version": "1.0.0", "supports": [] }
engine → { "type": "start", "effect_id": "fx", "attempt_id": "a1",
           "seat": "implement", "input": { … } }
driver → { "type": "accepted", "effect_id": "fx", "attempt_id": "a1", "session_ref": null }
driver → { "type": "checkpoint", "effect_id": "fx", "attempt_id": "a1", "data": { … } }
driver → { "type": "result", "effect_id": "fx", "attempt_id": "a1",
           "status": "succeeded", "result": { "result": "complete", "notes": "…" } }
engine → { "type": "shutdown" }
```

Rules over that sequence:

- **`capabilities` must be your first message.** The engine sends
  `hello` and then reads exactly one message. Anything other than
  `capabilities` fails the attempt with `expected capabilities, got …`.
- **Exactly one `result` per `start`.** The engine returns as soon as it
  reads one.
- **Every `effect_id` you send back must match the one from `start`.**
  An `accepted`, `checkpoint` or `result` naming a different effect
  fails the attempt.
- **Any message type other than `accepted`, `checkpoint` or `result`
  after `start` fails the attempt.**

## What the engine actually sends

The subprocess transport
(`crates/brokkr-protocol/src/process.rs`) is narrower than the schema,
and you should build against the narrower shape:

For model-backed built-in adapters, `input` becomes a prompt in three blocks:
the charter loaded from `role_path`; optional `house_rules`, rendered exactly
once under `## House rules`; and the run context plus result contract rendered
from `result_path` and `allowed_results`. Drivers should treat
`allowed_results` as invocation data. In a sequence it is the non-final step's
own vocabulary, while the final step receives the enclosing seat's.

- **`hello`, an optional `resume`, and `start` are the only messages
  sent before your result.**
- **`shutdown` is sent once, after your result or after EOF**, followed
  by the engine closing your stdin. Treat both as "stop now"; exit
  cleanly on either.
- **`cancel` is defined and honored by the built-in adapters, but the
  engine does not currently send it.** Cancellation happens as a process
  kill on deadline expiry, not as a protocol message. Implement
  `cancel` → `cancelled` if you want the contract covered; do not rely
  on receiving one.
- **`supports` is read on exactly one axis: `resume`.** The engine will
  not offer a session to a driver that did not declare it can rejoin
  one. Nothing else in `supports` is branched on — the built-in adapters
  emit checkpoints and answer `cancel` whatever they list. Fill it in
  honestly anyway.

## `resume` — rejoining the session you opened

The engine may hand a seat back the session that seat's own earlier
attempt opened, so a retry or a phase-machine re-entry continues a warm
provider session instead of paying for a cold one (decision 0030; the
measured effect on codex is a cache-read ratio of ~74% cold against ~88%
on the resumed attempt).

<!-- illustrative version -->

```
engine → { "type": "hello", "engine_version": "0.7.0" }
driver → { "type": "capabilities", "driver": "my-driver", "version": "1.0.0",
           "supports": ["resume"] }
engine → { "type": "resume", "effect_id": "fx", "attempt_id": "a2",
           "session_ref": "<the id you reported earlier>" }
engine → { "type": "start", "effect_id": "fx", "attempt_id": "a2",
           "seat": "implement", "input": { … } }
```

What a driver has to do to participate:

- **Advertise `"resume"` in `supports`.** Without it the engine never
  sends the message, and every attempt starts cold.
- **Report the transcript.** Use the common `session_meta.transcript`
  shape described below. For a resumable harness its `locator` is the
  session or thread id. Capture it as soon as your harness announces
  one, not only when the session ends — an attempt killed on its
  deadline is exactly the attempt whose retry wants the id. The
  built-ins capture it there and *send* it with the attempt's first work
  checkpoint, because a checkpoint before that point would put a
  provider's pre-session refusal on the mid-session side of the
  fallback boundary (decision 0053 ruling 1). The trade is a real one
  and ruling 8 names it: a kill in the window between your harness's
  announcement and its first turn journals no locator, and the retry
  after it starts cold.
- **Handle `resume` as a modifier on the `start` that follows it.** It
  arrives BEFORE that `start` and carries no `seat` and no `input`: it
  is the session handle for the attempt the next `start` describes, and
  nothing else. One offer belongs to one seat; a `start` with no
  `resume` in front of it is a cold start.
- **Correlate it, and consume it once** (proposed decision 0056 ruling
  4). The message carries `effect_id` and `attempt_id`; compare them
  with the `start` that follows. An offer whose correlation does not
  match, a second offer before one `start`, a `resume` before
  `capabilities` were negotiated, a `resume` to a driver that did not
  advertise `resume`, or an envelope with no handle at all
  is a **poisoned exchange**: launch no provider, and do not repair it
  into a cold execution — a cold run there is work the engine did not
  ask for, on an attempt whose instructions were already confused. Send
  a bounded protocol failure where the correlation is known, and discard
  pending state on cancel, shutdown and EOF. The built-ins answer
  `resume exchange refused: <what was wrong>`, which the engine reads as
  an ordinary driver defect.
- **Advertising `resume` is receipt, not capability.** It says you know
  what a handle is, will correlate it, and will decide it — including
  deciding to decline it and say why. Claude, Lanetally, Codex, Dsh, OpenCode,
  Agy, pi, Qoder and Vibe advertise receipt. Actual rejoin requires a supported
  shape. Exec, Grok Build and Muse Code have no resume receipt and refuse an
  offer before start.
- **Rejoin that session itself.** What you resume is your provider's own
  session, by the id you captured — never a fork, a copy, or a new
  session seeded with the old transcript. A session belongs to the
  credential and client that opened it; resuming it from anywhere else
  is a terms violation with the account at the end of it, not a clever
  optimisation.
- **Re-express everything the seat declared.** If your harness's
  resume path drops a sandbox class, a permission mode or a tool
  allow-list, put it back explicitly: the sandbox class and permission
  mode bound the seat, and a claude `--allowedTools` list, which
  pre-approves and removes no tool, is carried so the resumed argv says
  what the fresh one did. Where you cannot, start cold and
  say why in a checkpoint. A resumed attempt that runs with more power
  than its seat declared is the failure this whole mechanism is fenced
  against — the codex adapter translates its seat's `--sandbox <class>`
  into `-c sandbox_mode="<class>"` for exactly this reason.
- **Treat a refused resume as a cold spawn, not a failure.** An unknown
  or expired session is not the attempt's fault: start cold, journal the
  refusal, and carry on.
- **Journal this attempt's spend, not the session's.** A harness that
  restores its session's running cost and per-model breakdown on a resume
  reports both cumulatively inside every `result` after it. Claude Code
  writes the session's cumulative `totalCostUSD` and `modelUsage` to its
  transcript as a `cost-state` record and restores the newest one on
  `--resume`. The claude driver reads that record before it launches and
  subtracts it once from the latest cumulative `result` (never summing
  cumulative `modelUsage` across queued results). On a resumed launch, it
  fails closed by omitting both `total_cost_usd` and `model_usage` when
  the prior `cost-state` record is absent, ambiguous, corrupt, or lacks a
  valid `totalCostUSD` (or when cumulative `total_cost_usd` regresses);
  when `totalCostUSD` reconciles cleanly while `modelUsage` is malformed,
  incomplete (such as an unlisted model when `hasUnknownModelCost` is not
  absent/`false`), or regressed, only `model_usage` is omitted and the
  independently verified `total_cost_usd` delta is retained. Incremental
  `result.usage` tokens stay intact in both cases.

What the ENGINE checks before it offers you anything (decision 0030
ruling 4, generalised by proposed decision 0056 rulings 1 and 2). Every
one of these is a refusal — the offer is made only when all of them
agree:

- the same run and the same **site**: a retry of that site, or a
  re-entry into it. A site is the outer seat, the selected case and the
  full member/step path — a single seat, a panel member, a sequence
  model step, or a member of a sequence panel — taken from the compiled
  walk, never from the flat `<step>:<member>` display tag. A label
  reused under a different parent is a different site and is offered
  nothing;
- **work class only.** Every gate-class invocation starts fresh, at
  every topology, on retry and re-entry alike: decision 0042 ruling 2
  requires the next judge to be fresh and blind and to read prior
  answers from the artifacts. A judge is not offered its own previous
  conversation, and a work author whose output a later step judges still
  is;
- the same driver binary and the same resolved model, provider and agent
  as the attempt that opened the session. A decision-0016 chain fallback
  to another model gets nothing;
- the same pinned bundle: an edited adapter declaration, a rewritten
  charter or an upgraded engine moves the run's pin, and a moved pin
  offers nothing;
- the same machine and the same account: the journal is still where it
  was when it started the run. A run adopted from elsewhere (decision
  0027), a journal file carried to another host, or an installation that
  cannot identify itself at all — each gets nothing. This one is not
  read out of the chain, because 0027 makes an adopted run deliberately
  indistinguishable inside it; the store answers it from bookkeeping an
  export does not carry. On PostgreSQL and on a journal reached through
  `brokkr serve`, the bookkeeping is the origin the engine that started
  the run stated, kept beside the run; an `fs:` journal keeps none, and
  its seats get nothing.

And what the engine does NOT check, because it cannot: **whose
credential your provider will bill.** It compares journaled facts and
one local fingerprint. It does not hold your API key, cannot ask your
provider who owns a session, and cannot tell that two attempts a second
apart ran with a re-pointed `CODEX_HOME` or a rotated token. Everything
above narrows the offer to one seat of one run on one machine; the last
step — "and this session is really mine to rejoin" — is yours. Fail
closed on a handle your harness does not recognise, and treat the
provider's refusal as the answer it is (a cold spawn), not as an error
to work around.

The engine journals nothing about the offer itself: whether it made one
is a function of the journal a reader already has, plus whether that
journal is still at home. What you DID with it — rejoined, or started
cold and why — is yours to journal, in a checkpoint, and it is the only
record of it there will be. Send one.

Send exactly one, and send it when your provider has confirmed which
session you are in (proposed decision 0056 ruling 7). `launch: resumed`
is published only after provider evidence names the exact root you were
offered, before any work; `launch: cold` only when you actually took the
fresh-session path. A resume flag, a preassigned id, a known old handle,
surviving edits, replayed transcript rows and an exit status of zero are
none of them evidence — the built-ins publish the row at the same moment
they record the locator, because that is the moment the harness says
which session it opened. If your harness never says, publish nothing for
a rejoin: neither word would be true, and an unconfirmed resume is
uncertain rather than cold. A `resume_refusal` appears exactly beside the
cold launch a declined offer produced; no offer, no reason.

## `accepted` is the load-bearing message

`accepted` is the single bit the engine uses to tell two failures apart,
so **when** you send it decides which side of decision 0016's boundary
your attempt stands on. A built-in driver withholds it until a checkpoint
proves the harness began work — the first record that is neither the
transcript locator nor the harness launch row — and a provider refusal
recorded before that point is reported as `result: failed` with **no
`accepted` and no checkpoint** (decision 0053). That is the engine's
structural fail-to-start shape, so the chain falls to the next model
exactly as it does for a driver the machine cannot reach.

| What happened | Outcome | What the engine does |
|---|---|---|
| You send `result: failed` with no `accepted` and no checkpoint | `failed` | A **fail-to-start**: the next model in the chain is hired (decision 0016). |
| Your process exits **without** `accepted` and without a result | `indeterminate`, reason `driver exited before accepting the attempt` | The run **parks**. |
| Your process exits **after** `accepted` and without a result | `indeterminate`, reason `driver exited after accepting, before a result — attempt cannot be established as complete` | The run **parks**. |
| You send `result` with `status: "failed"` | `failed` (worktree-only reach) or `indeterminate` (beyond worktree) | After `accepted`, retries automatically inside `max_attempts` on the SAME model ONLY when the pinned manifest proves worktree-only reach (boxed hands, `hands.network == false`, no writable `rw` host binds, no `writes` capability); every other seat — including an unboxed `deduplicates` `exec` that exited nonzero or reported `failed` — parks `indeterminate` (decision 0006's 2026-10-11 addendum; decision 0140). |
| You violate the protocol in the handshake, before `start` | `failed` (driver defect) | A retry is a new attempt: nothing began. |
| You violate the protocol after `start`: a foreign id, a message out of place, an unreadable line, a wrong `proto` | `indeterminate`, the violation's own words followed by `; no result was read after start, and what the attempt did is unknown` | The run **parks**: no result was read, so what the attempt did is unknown (decision 0006's 2026-10-11 addendum). |
| You send `result` with `status: "succeeded"` and no `result` payload | `indeterminate`, reason `succeeded result carried no payload; no result was read after start, and what the attempt did is unknown` | The run **parks**, as for any end after `start` with no result read; a line the engine refused past a limit outranks it (decision 0079 ruling 3). |
| The engine's deadline watchdog kills you | `indeterminate`, reason `attempt exceeded its Ns deadline and was killed; its process tree is gone, and what it did is unknown` | The run **parks**, whatever attempts are left and whether or not you had accepted: the kill proves your process tree gone, never what you did (decision 0006's 2026-10-11 addendum, ruling 6). |

The reason indeterminacy always parks rather than retrying is decision
0003: the engine cannot distinguish "did nothing" from "already opened a
billed session and lost the pipe." A silent retry could duplicate — or
re-pay for — completed work, so it never happens automatically. Only an
operator's `retry` command moves a parked run.

Practical consequence: **an `accepted` you send too early turns a
provider's refusal to start into a mid-session failure** and strands the
chain on an exhausted model; **an `accepted` you send and then abandon is
a park**. Send `accepted` when the harness has begun a turn, not when you
have spawned it, and send a `result: failed` with an `error` string for
any failure you can name. A determinate failure is strictly better for
the operator than an indeterminate one.

The schema requires `accepted` before checkpoints and results as the
protocol's shape, and the withheld-`accepted` drivers keep it: the
pre-session rows they buffer are flushed **after** `accepted`, so the
engine never sees a checkpoint first. The shipped transport does not
currently reject a `result` that arrives without one — but it records
`accepted: false` on the attempt report, and that bit is what the
fail-to-start fallback predicate reads. Send it — and, when the provider
refuses before your first turn, send the failure without it.

Three rules go with the withholding, all of them the built-ins':

- **Classify from machine-readable records, and bound what you quote.**
  The token and any prose excerpt come off your harness's stream, so
  collapse their whitespace, drop control characters and clamp them (80
  characters for the token, 160 for the excerpt) before they reach a
  record the journal keeps forever.
- **Name the transcript in the reason.** A refused attempt sends no
  checkpoint, so the locator it would have carried goes in the failure
  string — `[transcript claude-session/<id>]`. It is the only pointer a
  reader has at the prose that explains the refusal.
- **Do not stop reading.** A harness that errs and then works has not
  refused to start: keep folding the whole stream, and let the fact that
  work began decide. The turns behind the error are the seat's served
  model, its usage and its resumable session id.

## Checkpoints

A checkpoint is a bounded fact about progress. Send as many as you like;
the engine journals each one as `effect/checkpointed`.

**The journal is evidence, not transcript.** The closed
[`seat-record/v2`](../../contracts/seat-record.v2.schema.json) vocabulary is
the definition of a seat's per-turn checkpoint, finishing checkpoint, and
successful result. It is `v1`'s vocabulary plus the two fields decision
0035 added — `effort` and `reasoning_output_tokens`, both below — and
[`v1`](../../contracts/seat-record.v1.schema.json) is unedited and
remains the contract for every record written under it: a record is
validated against the version its run's engine wrote, never against
whichever is newest. Checkpoints may carry only:

- bounded turn / tool / usage fields — turn counts, token counts, cost,
  exit codes, a step name, a tool name;
- or a **file-path-only** target.

They must **not** carry prose, commands, or reasoning. A model's output,
a shell command line, a diff, a rationale: none of these belong in a
seat record. Numeric accounting is absent when a harness does not report it;
zero and string sentinels are not measurements and must not be written.
The journal enforces this at the write (decision 0034, ruling 6; amended
by decision 0140): a checkpoint or result outside the vocabulary
is refused before it is sealed. When every executed site is proven
worktree-only (or a pinned `deduplicates` single `exec` whose driver succeeded
echoes its `idempotency_key` with settled cleanup, recorded with
`received.status = "refused"`), the attempt ends as `effect/failed`
with the refusal as its error so bounded retry applies; on any seat not
proven worktree-only, the attempt parks `effect/indeterminate` with typed
`replay` evidence instead of re-executing an unboxed session. A seat's
own result file is part of this — a key the contract does not name,
written beside `result`, `inputs` and `notes`, is refused the same way.
Before export the Looper bridge hashes targets and withholds
transcript locators outright (only `observed-redacted` leaves), and the
full session transcript stays wherever your harness put it.

Two field names are read by `brokkr stats costs` if you supply them:
`num_turns` (summed into the seat's turn count) and `total_cost_usd`
(summed into its cost). A third, `model`, is the provider-reported model
id displayed by every read surface (decision 0031). Put it on every
turn checkpoint. If the harness cannot report it, write the literal
`not reported`; never copy the configured pin or adapter default into
this evidentiary field. A model-free driver writes `not applicable`.

**`model` is the provider's claim, not proof.** No harness discloses
quantization, hardware routing, or a substitution made at peak load, and
the same model string comes back whichever of those happened. It is the
best-attested name available and worth strictly more than a pin — which
is why decision 0031's rule stands unchanged and nothing may write a
pin, an adapter default, or an abstract agent name into it — but it is
testimony from the party being audited, and this ledger does not call
testimony proof (decision 0035 ruling 2). What survives that scrutiny is
not a name but a meter: tokens, money and elapsed time are costly to
fabricate and are what settle a dispute. Label the field accordingly in
anything you build on it; every built-in readout does.

**`effort` is configuration, and it is a fourth field to put on every
turn.** It is the effort the model was configured with, as *the harness
itself echoes it back* — the value that applied after every profile and
plugin layer, which is strictly better evidence than reading back our
own bundle's pin, and is the reason this is read rather than copied.
Claude, Codex and dsh report it per turn, so a thread that changes effort
mid-seat says so turn by turn; Antigravity CLI prints no effort on its stream,
so its driver reads the echoed effort from the kept transcript after the turn
ends, leaving per-turn `seat-turn` rows at `not reported` and recording the
agreed level on the finishing checkpoint and successful result. It is never dressed as a
report of what the model did: a configured effort is worth recording and
is not worth trusting, and `deepseek-v4-flash` is the lane that proves
it — measured on 2026-09-03, it spent roughly a *seventh* as much
reasoning at `high` as at `low`. The configuration said one thing, the
meter said another, and only the meter could say so.

The two sentinels are decision 0031's, reused rather than reinvented,
and the distinction between them is load-bearing:

- `not reported` — the harness echoed no level for this row. This was
  every dsh row until 2026-09-05; since decision 0035's addenda the
  dsh driver forwards the pin on the `agent-default-model` row, which
  dsh 0.2 reads, and through a settings document of the seat's own,
  which dsh 0.1 reads, and it reads the level back from the
  `request/header` dsh echoes. So on a dsh row the sentinel now means a
  row written before the first request went out, a release that echoes
  nothing, or a header whose level is the adapter's default
  (`adapterDefaults.reasoningEffort: true`), which is never the seat's.
  On an Antigravity CLI seat, per-turn `seat-turn` rows carry `not reported`,
  and the finishing record carries `not reported` whenever the transcript is
  not kept, this invocation added no `PLANNER_RESPONSE` row, an unparseable row
  appears beside a `PLANNER_RESPONSE` row, or a row's `model` slug is
  malformed, masked, mismatched, invalid, or disagreed.
- `not applicable` — the driver has no model turn at all. This is `exec`.
  Since decision 0035's 2026-09-11 addendum it is also a dsh seat whose
  lane resolves to a route the adapter lists as effortless: no level to
  forward, none to echo, on every row from `harness-started` on.

A control that exists but goes unreported is not a control that does not
exist, and the record must not blur the two.

A level is one bounded word: up to forty characters of ASCII
alphanumerics, `-`, `_`, `.` and `:`, starting with an alphanumeric —
`seat-record.v2`'s `effort` pattern exactly. Clamp what your harness
echoes against that shape *at the boundary*, as the built-in folds do,
and record no effort for a turn whose echo fails it. The value crosses
into an append-only journal: an echo journaled unclamped is refused
later at export, and the cost of that refusal is not one turn's missing
field but the whole run's export.

**`reasoning_output_tokens` is a reported subset of `output_tokens`,**
in exactly the way `cache_read_tokens` is a subset of `input_tokens`,
and it is never added to a total a second time. The three built-in
harnesses meter it at three different granularities and the field admits
all three without inventing the others: codex reports it per turn (from
`turn.completed.usage`), claude only in its result (from
`output_tokens_details.thinking_tokens`), and a dsh lane's providers
report it per call though the `headless` profile discards it before
brokkr sees it. **Where a harness reports no figure for a record, the
field is absent — never zero, and never back-filled from the run
total.** Zero is a measurement, and a harness that stayed silent did not
make it.

**Every driver speaks per turn, not only at exit.** This is the standard
a new driver is held to. The claude and codex drivers meet it; the dsh
driver folds its turns from the session file it tails, and whether they
arrive per turn on a live seat is unverified
([#281](https://github.com/feedback-loop-ai/brokkr/issues/281)); `exec`
has no turns. The standard: every
assistant turn becomes at least one checkpoint while the process is
still running; the turn count and the harness's usage ride in
`num_turns` and `total_cost_usd` (token counts in `input_tokens`,
`output_tokens`, `cache_read_tokens`, `cache_write_tokens`) accumulated across the whole
session, not overwritten per turn; and the harness's transcript locator
lands in `session_meta` the moment the harness reveals it, not at exit.
`brokkr watch`, the tui and the seat cost surfaces all read
checkpoints, so a driver that speaks only at the end is invisible to
every one of them while it works. Report nothing you were not told:
a harness that reports no cost leaves `total_cost_usd` absent rather
than claiming zero. Where the harness offers no event stream on stdout,
follow whatever it writes as it goes — the dsh driver pins its own
per-seat session-transcript root through the launcher's `--patch`
overlay and tails the one file that appears there, which is
unambiguous by construction and never a scan for the newest file.
And however you watch it, **conclude**: a driver that cannot tell
whether its child is still alive reports the failure and exits. Treating
a failed `wait` as "not finished yet" reproduces the silent seat this
standard exists to prevent, by a longer road.

**A tailed file is a weaker source than a pipe.** Stream-json on a pipe
can only have come from the child; a session log on disk sits where the
seat's own agent can append to it, and the driver publishes its path in
the shared transcript row. Fold such a file only under the clamps above
— a bounded id, a bounded tool name, numeric counts — and never derive a
path to execute, a command, or a control decision from it. The journal
then holds, at worst, a number a compromised seat chose; it never holds
anything that acts.

**`input_tokens` is inclusive of `cache_read_tokens`.** Harnesses split
that count both ways — codex reports `input_tokens: 14830` beside
`cached_input_tokens: 11264`, dsh reports the same step as `inputTokens:
94, cacheReadTokens: 7` from a `prompt_tokens: 101` — so a driver
normalizes to the inclusive form before journaling, and reports the
cache read separately in `cache_read_tokens` as the subset it is. A harness
that reports cache creation writes it as `cache_write_tokens`; it is shown
separately and is not part of the input-plus-output total.
`brokkr stats costs` and the seat surfaces sum `input_tokens` and
`output_tokens` only; adding the cache read would double-count it. One
journal key means one thing across every driver, not whatever its
harness happened to mean.

**The sum rules, stated once and in full.** Every read surface derives
the same way, and a driver that journals under these names gets that
derivation for free:

| Field | Relationship | Summed into the total? |
|---|---|---|
| `input_tokens` | Inclusive of `cache_read_tokens` | **Yes** |
| `output_tokens` | Inclusive of `reasoning_output_tokens` | **Yes** |
| `cache_read_tokens` | A reported subset of `input_tokens` | No — shown beside it |
| `reasoning_output_tokens` | A reported subset of `output_tokens` | No — shown beside it |
| `cache_write_tokens` | Neither an input nor an output; its own axis | No — shown beside it |
| `cache_write_5m_tokens` | The 5-minute ephemeral subset of `cache_write_tokens` | No — shown beside it |
| `cache_write_1h_tokens` | The 1-hour ephemeral subset of `cache_write_tokens` | No — shown beside it |

`cache_write_5m_tokens` and `cache_write_1h_tokens` are absent when zero,
never appear without `cache_write_tokens`, and satisfy
`cache_write_5m_tokens + cache_write_1h_tokens <= cache_write_tokens`
(dropped fail-closed by the driver fold if a stream reports inconsistent
tier sums). Finishing checkpoints and results may also carry bounded
per-model `model_usage` (at most 16 `$defs/model` keys, each with
optional positive token counts and non-negative finite `cost_usd`) when
the harness reports secondary or subagent model spend beside the primary
model.

**A harness that bills in its own unit journals that unit.** Write a
turn's charge in `credits`, and in `original_credits` where the harness
states the price before a discount. Write the whole session's in
`total_credits`, and a model's share in its `model_usage` entry's
`credits`. `billed_requests` counts the requests charged, and
`context_usage_ratio` is the share of the context window in use, above 0
and at most 1. Leave out any of them the harness reports as zero. Put one
request's charge on exactly one checkpoint: `brokkr stats costs` adds
turn credits up wherever no session total was written, and reads the
total alone where one was. Never convert credits to `total_cost_usd`.

So `total_tokens` is exactly `input_tokens + output_tokens`, and the
subset/adjacent fields are displayed and never re-added. A surface
that summed a subset a second time would inflate the figure the wager
compares seats on, which is why the rule lives here rather than in each
surface.

The cache hit is the one share that reads `cache_write_tokens`: it is
`cache_read_tokens` over `input_tokens + cache_write_tokens`. A written
token is a prompt token the provider read uncached, which is a miss.
Claude reports a few uncached input tokens a call and puts nearly every
miss in its writes, so over `input_tokens` alone every Claude seat read
about 100%. A harness that reports no writes is unchanged.

The efforts are not summed at all: `effort` is one configured value per
record, and a seat whose members ran at different levels reports all of
them rather than reducing to one. The view carries the plan's **pin** and
the harness's **applied** value as two separate cells, labels both as
configuration, and fills neither from the other — a run journaled before
decision 0035 shows two visible absences rather than one borrowed answer
(ruling 6).

**Every transcript is the operator's, and it stays.** Every driver sends
a `checkpoint` whose `data.step` is `transcript`, and repeats the same
object in its finishing `session_meta`:

```json
{"kind":"codex-thread",
 "locator":"019c…",
 "home":"/home/operator/.codex"}
```

The locator is always a path or id clamped to 80 characters. The closed
kinds and their homes are shared by the built-in base:
`claude-session` uses `~/.claude/projects`, `codex-thread` uses
`$CODEX_HOME` or `~/.codex`, and `dsh-session` uses `$DSH_HOME` or
`~/.dsh`. Claude and Codex put their session or thread id in `locator`.
DSH stages and retains one root below
`<dsh-home>/sessions/brokkr/<seat>/` and records its forward-slashed
path relative to the separately recorded home. A driver with no
transcript, including `exec`, reports `kind: "none"` with empty
`locator` and `home` rather than omitting the row.

The shape, clamp, retention, and journal row are shared; an adapter arm
supplies only its harness locator. Drivers never delete transcripts.
They record paths or ids only, never prompts, tool arguments, tool
results, or other prose: paths in, prose out (decision 0032).

## Results

Exactly one `result` per `start`.

```json
{ "type": "result", "effect_id": "fx", "attempt_id": "a1",
  "status": "succeeded",
  "result": { "result": "complete", "inputs": { "fixes_applied": true },
              "notes": "…" } }
```

- `status: "succeeded"` **must** carry a `result` object. A succeeded
  result with a null payload carries no result of the executor's, so it
  ends `indeterminate`, reason `succeeded result carried no payload; no
  result was read after start, and what the attempt did is unknown`, and
  the run **parks** (decision 0006's 2026-10-11 addendum).
- `status: "failed"` should carry an `error` string; the engine
  substitutes `driver reported failure` if you omit it.

The `result` object you send is what the phase machine rules on, and it
has its own shape:

| Key | Meaning |
|---|---|
| `result` | **Required string**, and it must be one of the seat's declared `results`. Anything else — a non-object payload, a missing `result` string, or a string outside the vocabulary — fails schema validation and **parks** the run with the raw evidence attached. It is never repaired, coerced, or handed to a model to fix. |
| `inputs` | Optional typed facts for the table. Only the seat's **declared** inputs survive; engine-owned keys and undeclared claims are dropped before evaluation and never enter the journal record (decision 0007). |
| `notes` | Optional human summary. Display and evidence only. |
| `model` | The provider-reported served model, under the same rules as checkpoint `model` — the provider's claim, not proof; required of new driver results by decision 0031 even though the result object remains extensible for wire compatibility. |
| `effort` | The effort configured for that model, as the harness echoed it, under the same rules and the same two sentinels as checkpoint `effort`. Configuration, never a report (decision 0035 ruling 3). |
| `reasoning_output_tokens` | The reasoning subset of `output_tokens` for the whole session. This is the only place claude can report one; absent, never zero, where the harness reported none. |

Your driver does not decide the next phase and should not try to. It
reports a typed result; the pinned policy table rules.

## The result-file contract

The built-in adapters do not ask the agent to speak the protocol. They
put the shape into the prompt and read a file back — and any driver
wrapping an interactive agent CLI will want the same pattern.

The `start` message's `input` object carries, for a single seat:

```json
{
  "feature":         "the run's feature text",
  "phase":           "implement",
  "seat":            "implement",
  "role_path":       "<abs path to the seat's charter .md>",
  "workdir":         "<abs path the seat works in>",
  "result_path":     "<state>/results/<effect_id>.json",
  "allowed_results": ["complete", "broken", "blocked"],
  "context":         { "run_id": "…", "last_decision": { … } }
}
```

`<state>` is the run-local directory: `.brokkr/state` in an adopter's
repository, or `<workdir>/.forge` in a recipe library (decision 0083).

Panel seats carry a `members` object instead of `role_path`/`result_path`
(one `role_path` + `result_path` per member); sequence seats carry a
`steps` array in execution order. A seat with declared secret bindings
additionally carries `secrets` (the **names**) and `secrets_file` (the
store path) — never values.

`context` also carries `returned_from` when the run has entered this
phase more than once: the phase and result that sent it back, so a
reforged implementer reads the review findings it has to answer.

The adapters then:

1. Read the charter at `role_path`, append the feature, phase, workdir,
   the pretty-printed `context`, and a **Result contract** block naming
   `result_path` and the `allowed_results` vocabulary verbatim.
2. Spawn the agent CLI with that prompt (on stdin, or written to a file
   and passed as `{prompt_file}`).
3. Enrich the parsed result object with the served `model` learned from
   the harness; the agent-authored file does not supply this field.
4. On exit: a nonzero exit code is a `failed` result naming the code,
   because the command reported it. A command that exits 0 with no
   result file, ends by a signal, or meets an invocation error after it
   was spawned (a prompt it never read, say) left no result of its own,
   so the adapter sends **no** result and ends: the engine reads the
   result as lost, and parks. Why is on the adapter's stderr, such as
   `seat wrote no result file (the result contract was not met), so no
   result is sent`. A refusal before anything was spawned is still a
   `failed` result. A signal or an unconfirmed rejoin is read before a
   provider's refusal is, and a rejoin a signal ended is never replaced
   by a cold spawn: either may have acted, so it ends lost too. An
   unparseable result file is
   reported as a succeeded result whose payload is
   `{"__unparseable_result_file__": "<parse error>"}` — which then fails
   schema validation and parks with the evidence, because adapters
   repair nothing.

The prompt states plainly that the file is the only channel the engine
reads, that printing the JSON instead of writing it counts as producing
no result, and that the object carries exactly `result`, `inputs` and
`notes` at the top level — a typed fact goes inside `inputs`, and since
decision 0034 rulings 6 and 7 a record with any other top-level key is
refused where it is sealed, which loses the attempt. When the site's
hands are boxed (decision 0043, under a boundary that builds a box) the
engine adds `"hands": "boxed"` to the input, and the contract then names
the one tool that can write — `mcp__brokkr__workspace` — and says that
the harness's own shell runs outside the box and cannot. The first
astra-judged gate wrote its verdict through codex's native shell twice
and met no contract; that sentence is the remedy. Reuse that framing; it
is the difference between a seat that works and a seat that parks every
run.

## Deadlines and kills

The seat's `limits` in the bundle bound every attempt:

- **`timeout_seconds`** (default 3600). The engine arms a watchdog at
  spawn. On expiry it **kills your process tree** and reports the
  attempt as `indeterminate`: `attempt exceeded its <N>s deadline and
  was killed; its process tree is gone, and what it did is unknown`.
  The kill proves that the processes ended, not what they did first, so
  the run parks for the operator (decision 0006's 2026-10-11 addendum).
  You will not receive a `cancel` first.
- **`max_attempts`** (default 1). A pre-session refusal known to precede
  your executor's work, a post-acceptance failure on a seat whose pinned
  manifest proves worktree-only reach, or a deduplicated uncertain end
  under `replay: "deduplicates"` and `driver-replay/v1` may be retried,
  with the same `effect_id` and `idempotency_key` and a fresh
  `attempt_id`, up to this limit. Exhausting it parks the run.

Brokkr does not promise exactly-once execution. It promises three
things (decision 0006's 2026-10-11 addendum, ruling 6):

- an attempt known not to have begun may be repeated;
- an attempt whose result was not read is repeated only on a single-body
  `exec` site pinned `replay: "deduplicates"` in `run-manifest/v15`
  whose command names `{idempotency_key}`, whose cleanup is settled,
  which hit no transport limit, and whose `accepted` message echoed the
  effect's exact `idempotency_key` (`driver-replay/v1`); never after a
  transport-limit end, an unresolved cleanup, or an engine restart;
- every other uncertain end is the operator's to judge.

A settled cleanup proves that the local process tree ended. It is never
a rollback of anything the attempt did, locally or remotely: an agent
session's remote actions, a push made from inside a session and provider
usage already paid for are outside what Brokkr can observe, and a retry
may repeat them. So send `failed` only for a failure your executor
reported, or for a refusal before it began, and end with no result when
your executor left none: the engine reads that as a lost result and
parks.

What this asks of you: do your own cleanup on process exit, and do not
assume you will be told the deadline is near. If your work has a natural
checkpoint boundary, emit a checkpoint at it — a killed attempt's
checkpoints are already in the journal, and they are what the operator
reads to see how far it got.

## A minimal driver, in prose

A "hello world" driver for a seat that always resolves. No code here on
purpose — the sequence is the whole thing, and it is short in any
language.

1. **Set up.** Read stdin line by line. For each line, parse JSON;
   ignore anything that does not parse (the engine speaks the protocol,
   so noise on your stdin is not yours to interpret). Write every
   outgoing message as one compact JSON line to stdout, then flush —
   the engine reads line-by-line and a buffered write looks like
   silence. Generate a fresh `msg_id` per outgoing message.

2. **On `hello`.** Emit `capabilities` immediately: `proto`, a fresh
   `msg_id`, `"type": "capabilities"`, your `driver` name, your
   `version`, and `supports` — `[]` is honest for a first driver.

3. **On `start`.** Read `effect_id`, `attempt_id`, `seat` and `input`
   out of the message and hold them; every message you send from here
   carries the first two.

   a. Emit `accepted` **when the harness begins its first turn** — not
      when you spawn it — with `effect_id`, `attempt_id`, and
      `session_ref` — your harness's session handle if it has one,
      otherwise `null`. Buffer any pre-session row (the transcript
      locator, a launch row) and flush it after `accepted`. A provider
      that refuses before that first turn is a determinate failure to
      start (decision 0053): send `result: failed` with the reason and
      **no** `accepted`, and the chain falls to the next model.

   b. Do the work. If you are wrapping an agent CLI, this is where you
      compose the prompt from `input.role_path` and the result contract
      naming `input.result_path` and `input.allowed_results`, then spawn
      it in `input.workdir`.

   c. Emit one or more `checkpoint` messages as you go, each with a
      `data` object of bounded fields only — a step name, a turn count,
      an exit code, `num_turns`, `total_cost_usd`. No prose.

   d. Emit exactly one `result`. On success: `"status": "succeeded"` and
      a `result` object whose `result` field is one of
      `input.allowed_results` — for the always-resolving driver, the
      first entry. On any failure you can name: `"status": "failed"`
      with an `error` string. Never both, never neither.

4. **On `shutdown`, or on stdin EOF.** Exit 0.

5. **On `cancel` (optional).** Emit `cancelled` with the `effect_id` and
   exit. The engine does not send this today, but the contract has it.

The two ways this goes wrong, both worth testing deliberately: writing
anything non-JSON to stdout (fails the attempt closed), and exiting
after `accepted` without a `result` (parks the run).

## The conformance suite is the acceptance test

`crates/brokkr-cli/tests/driver_conformance.rs` is how the built-in
adapters are proved, and it is the pattern to copy. It does not mock the
engine: it drives the real binary.

The shape of each case:

1. Write a **shim** — a small shell script standing in for the agent CLI
   — and point the adapter at it with an env override. Eight stand for
   an agent CLI, and each one pins a different property (the rest of the
   file's shims are adversarial: a lane that lies about its usage, a
   seat that echoes a secret):
   - `OBEDIENT_SHIM` finds the result path in the prompt and writes a
     typed result there — the happy path and the result-file contract.
   - `CLAUDE_STREAM_SHIM` emits `stream-json` including a deliberate
     non-JSON noise line the adapter must drop, and two `tool_use`
     blocks in one message — checkpoint extraction under realistic
     streams.
   - `CODEX_JSON_SHIM` emits Codex's thread/turn/item events including a
     command execution with output — proving the adapter reports usage
     totals and does **not** put the command or its output into a
     checkpoint.
   - `DSH_USAGE_SHIM` prints dsh's headless answer and its usage line —
     the arm that has no structured stream to fold at all.
   - `SILENT_SHIM` consumes stdin and produces nothing — the
     no-result-file failure path.
   - the refusal shims (`CLAUDE_REFUSAL_SHIM`, `CODEX_REFUSAL_SHIM`)
     emit each harness's machine-readable pre-session refusal — a
     `rate_limit` `assistant`/`result` record for claude, an `error`
     event before any `turn.started` for codex — proving the attempt is
     a determinate failure to start: no `accepted`, no checkpoint, one
     `result: failed` carrying the reason (decision 0053).
   - `REFUSING_STDERR_SHIM` is their negative: a rejection with no
     machine-readable shape at all, only stderr prose and a non-zero
     exit. dsh and exec must NOT classify it — sniffing that prose is
     the read decision 0001 forbids — so they accept and then fail
     mid-session, and the chain does not descend.

2. Spawn the driver as a subprocess and write three lines to its stdin:
   `hello`, `start` (with a fully-formed `input` including
   `result_path`, `allowed_results` and `workdir`), and `shutdown`.

3. Collect stdout, parse **every line** as JSON — a line that does not
   parse is itself the failure — and assert:
   - a `capabilities` message came first;
   - an `accepted` arrived for the right `effect_id` on every path that
     began work — and on the refusal path it did **not**, and no
     checkpoint did either;
   - checkpoints, if any, carry only bounded fields;
   - **exactly one** `result` arrived, with the expected `status`;
   - on the obedient path, the result payload is the typed JSON the shim
     wrote to `result_path`.

Replicate that harness against your own driver and you have covered the
contract. Two properties worth adding cases for, because they are the
ones outside drivers get wrong: a non-JSON line on stdout must be
treated as a defect by your own test (the engine will fail the attempt),
and an abandoned attempt after `accepted` must produce the park you
expect rather than a silent success.

**This suite is `#![cfg(unix)]`**, because its shims are `/bin/sh`
scripts. That covers every host: Linux and macOS are the hosts, and on
Windows a driver runs under WSL2, which is Linux (decision
[0063](../decisions/0063-windows-is-not-a-host.md)).

## Wiring it into a bundle

A seat names your driver as argv:

```json
"implement": {
  "role": "roles/implementer.md",
  "results": ["complete", "broken", "blocked"],
  "limits": { "max_attempts": 2, "timeout_seconds": 5400 },
  "driver": { "command": ["./drivers/my-driver", "--flag", "value"] }
}
```

A `./`-prefixed entry is resolved relative to the bundle directory.
`{brokkr}` expands to the engine's own executable, which is how the
built-in adapters are named: `["{brokkr}", "driver", "<kind>", …]` with an
optional `--` directly behind `<kind>` (for example
`["{brokkr}", "driver", "claude", "--", …]`). The kind must be written in
the adapter's `driver` array, not supplied or altered by a flag, an argument,
or placeholder expansion — `library compile` refuses a bundle in which the
declaration's reading and the composed command's reading differ, or in which
an inline seat dispatches a built-in driver beside a library adapter of that
kind's name whose declared `driver` reads differently. Any other
spelling of the `driver` verb (such as an escape before `<kind>`, or two
leading `--` escapes where the adapter's payload would differ from the engine
reader's tail) is refused when the seat starts before any harness process
launches.
The manifest records driver names, never resolved argv, because the
expansion is machine-local.

There is no per-driver confinement key. `driver.confine` (decision 0008's
`image`, `network`, `mounts`) is refused by the compiler naming the
`container` boundary and decision 0046 ruling 5: what stands around a
seat's hands is the realm's `boundary`, declared in `realms.json` (and
configured via `.brokkr/container.json` under `boundary: container`,
decision 0142) and never in a bundle (a seat without hands has none). A
driver that wants walls declares `hands` on its site and lets the realm
name the boundary; `namespace` builds a bubblewrap box, `container`
relies on the outer container with explicit attestation, scrubbed
environments, and full-tree read-only hashing (decision 0142). Under
`container`, every Codex seat runs with its sandbox off and approvals
never. See the [quickstart](quickstart.md) for container checkout setup
and the ledger exemption. `harness` and `open` build no box, and `seatbelt` refuses at start.

Then check it before you run it:

```
brokkr doctor --bundle my-bundle    # is the driver actually reachable here
brokkr library compile --bundle my-bundle   # does the bundle hold together
```

If your driver does not need a protocol implementation at all — you just
want to run a command and have it honor the result-file contract — the
built-in `exec` adapter already speaks `forge-driver/v1` on your behalf:
`["{brokkr}", "driver", "exec", "--", "bash", "./my-script.sh",
"{prompt_file}"]`. The exec command is the recipe author's own argv,
which no harness grammar judges, even when it runs Codex.
Dialect-owned validate and check sites use the same boxed
exec path, with their argv supplied by the realm's pinned dialect — and,
because that argv is the dialect's tool rather than the bundle's own
script, they compile under a boxed boundary only until a decision admits
them under `harness` or `open`.

## See also

- [`contracts/driver-protocol.v1.schema.json`](../../contracts/driver-protocol.v1.schema.json)
  — the normative message schema.
- [`contracts/README.md`](../../contracts/README.md) — the protocol
  section and the fold semantics that consume your results.
- [recipe-authoring.md](recipe-authoring.md) — the seat that names your
  driver.
- [decision 0003](../decisions/0003-native-rust-runtime.md) — why
  indeterminate parks.
- [decision 0006](../decisions/0006-bounded-attempts-and-deadlines.md) —
  attempts and deadlines.
- [decision 0012](../decisions/0012-sealed-secret-bindings.md) — secret
  names on the wire, values never.

### Context for an entered run

Under decision 0094 an entered run hands non-triage seats
`context.entry`: the entry phase and the ordered continued run ids and
their feature text. Continued runs supply no phase results. On a backward
ruling, even a seat's first visit in an entered run receives
`context.returned_from` with the finding it must answer. A forward first
visit receives none. Ordinary runs retain the existing revisit rule;
triage receives no entry or returned finding.
