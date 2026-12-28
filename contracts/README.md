# Versioned contracts

**Status**: frozen for the first implementation (delivery-sequence step 1,
under decisions 0003–0005). A frozen contract changes only by a new numbered
version next to the old one, never by editing v1 in place. The Rust
implementation, the Python oracle, and every driver implement these files;
nothing implements a private variant.

| Contract | File | Consumers |
|---|---|---|
| Event envelope | `event-envelope.v1.schema.json` | brokkr-core, brokkr-store, export/verify |
| Event vocabulary + fold semantics | this file, below | brokkr-core |
| Driver protocol | `driver-protocol.v1.schema.json` | brokkr-protocol, every driver |
| Run manifest | `run-manifest.v1.schema.json` | brokkr-store, resume, verify-run |
| Evaluator behavior | `../fixtures/evaluator/corpus.ndjson` | brokkr-core differential tests |

The v1 files above remain frozen. Looper-bound delivery adds, without changing
those bytes:

| Contract | File | Consumers |
|---|---|---|
| Attempt-bound dispatch | `dispatch-envelope.v2.schema.json` | Looper, brokkr-core, Brokkr bridge |
| Looper-bound run manifest | `run-manifest.v2.schema.json` | brokkr-runtime, brokkr-store export/resume, Brokkr bridge |
| Seat record | `seat-record.v1.schema.json` | every driver, brokkr-store append/export/verify, every seat readout (superseded for new runs by `seat-record.v10.schema.json`, below) |

The v2 manifest embeds the complete canonical dispatch envelope. The existing
`runs.manifest` immutability trigger therefore makes Looper correlation,
request grant, recipe/repository pins, budget reference, runtime, producer
registration, bounds, forbidden actions, and callback audience part of the
run's immutable local evidence. A legacy run continues to store and export the
exact v1 shape.

The agent library (decision 0016) adds, again without changing frozen bytes:

| Contract | File | Consumers |
|---|---|---|
| Run manifest with pinned agent resolution | `run-manifest.v3.schema.json` | brokkr-runtime, brokkr-store export/resume |
| Effect provenance payload extension | `effect-provenance.v1.schema.json` | brokkr-runtime, brokkr-view, every readout |

**Two lineages, not one line.** `run-manifest.v1` → `v3` is the local lineage:
v3 is v1's bytes plus one optional `agents` property, absent when no seat
references an agent, so every non-adopting run stores and exports the exact v1
shape. `run-manifest.v2` is the Looper-bound lineage and is unchanged;
`bundle_manifest_from_run` reconstructs a bundle manifest from six named keys
and drops the rest, so an `agents` key would be silently dropped on the v2
round-trip and every adopting Looper-dispatched run would become unresumable
with a diff that blames no file. Rather than widen a contract a counterpart
system reads, `build_run_manifest_v2` **refuses** a bundle manifest carrying
`agents`, naming the limitation. Lifting that needs a jointly agreed
v2-lineage manifest version.

Realms (decision 0023) add two more files and change none of the bytes above:

| Contract | File | Consumers |
|---|---|---|
| The world's map | `realms.v1.schema.json` | brokkr-core (shape), brokkr-runtime (loading), every read surface |
| Run manifest with the world pinned | `run-manifest.v4.schema.json` | brokkr-runtime, brokkr-store export/resume |

`forge.realms/v1` is the minimal shape decision 0023 ruled: the `realms` —
each a name, a path and a default branch — and the world's `journal`. The
loader refuses unknown fields at both levels, so decision 0021's per-realm
driver and egress constraints must arrive as `forge.realms/v2` rather than as
drift inside a file still calling itself v1.

`run-manifest.v4` is `v3` plus one optional `realms` property carrying the
map's `source`, its `sha256` and the map itself. It continues the LOCAL
lineage: absent when a run was invoked with no map, so an unmapped run stores
and exports the exact v1/v3 shape. Two properties make the pin honest. The
digest is over the embedded content's canonical JSON, so a reader holding only
the journal can re-derive it without the file. And the map is workspace data,
not bundle data: `bundle_manifest_from_run` drops `realms` before the resume
comparison, so pinning a world moves no bundle digest and makes no run
unresumable. The event vocabulary needed nothing — the manifest already rides
inside `run/started`, which is exactly why embedding it there answers "what
world did this run believe in?" from the journal alone.

Many hearths (decision 0026) add one more file and change none of the bytes
above — v1's included, which is now pinned by digest alongside the original
frozen five:

| Contract | File | Consumers |
|---|---|---|
| The world's map, with per-realm journals | `realms.v2.schema.json` | brokkr-core (shape), brokkr-runtime (hearths), every fleet read surface |

`forge.realms/v2` is `v1` plus exactly one optional property per realm:
`journal`. A realm that names none falls back to the world's journal, which is
what every v1 realm already resolves to — so a v1 map loads, and every surface
draws it, exactly as before. The vocabulary stays closed at both levels, and
the one new word is refused in a map still calling itself v1: a version is a
promise about what a file may say. Journals never merge (ruling 5): a
many-hearth world is several append-only truths read side by side, so `runs`
groups by realm, `tui` tabs by realm, and `muninn` cites the realm each fact
came from — and no fold ever crosses a journal boundary.

Realm prompt data adds a third map version while leaving v1 and v2 unchanged:

| Contract | File | Consumers |
|---|---|---|
| The world's map, with house and dialect declarations | `realms.v3.schema.json` | brokkr-core (shape), brokkr-runtime (loading and pins), prompt assembly |
| Specification dialect | `dialect.v1.schema.json` | no longer written; read from a run's pin, for the runs that pinned it; bytes frozen |
| Specification dialect, with the install identity | `dialect.v2.schema.json` | no longer written; read from a run's pin, for the runs that pinned it; bytes frozen |
| Specification dialect, with the archive instruction | `dialect.v3.schema.json` | brokkr-runtime (loading, map checks, boxed dialect steps and the smith's fold) |

`forge.realms/v3` adds optional `house` and `dialect` fields per realm. A
house is a repository-relative Markdown file; its content and digest are
pinned inside the run's realms pin and rendered into every seat prompt. A
dialect is a library name or repository-relative path. Its closed v1 shape
maps artifact and judge phases to framework artifacts, instructions,
validators, dependency order and lifecycle commands. The loader checks the
map and pins the resolved JSON content, not merely its declaration. A v2 map
remains byte- and behavior-compatible.

Decision 0042's addendum of 2026-09-06 adds `dialect.v3`, v2 plus one thing:
a dialect that folds a change into a living truth tree declares the
instruction its archive step carries. The archive command's `instructions`
is a dialect-relative Markdown file rendered into the smith's implement
prompt, where it tells the smith to append one `## Provenance` line per
capability the change touched — the archived directory's name and the day it
was folded, appended and never rewritten. A dialect with no truth tree
declares the archive `unsupported` and names no instruction. v1 and v2 are
not edited; their bytes stay frozen beside v3.

A dialect FILE is v3, and only v3: it is written today, so it is written at
the version this build writes, and an older declaration may not be used to
escape what v3 requires. A dialect PIN may be any of the three. A dialect is
not only a file on disk — a run pins its resolved content into the manifest,
and a resume rehydrates that pin — and `realms.json` has declared a dialect
since 2026-09-04, so runs have pinned `brokkr.dialect/v1` and `v2` bodies. A
build that read v3 everywhere would strand every one of them, and would say
so only as an untagged-variant mismatch. So `Dialect::parse` reads a file and
`Dialect::parse_pinned` reads a pin; both refuse a version they do not read
BY ITS VERSION, before the bytes are given a shape, and both hold each read
version to its own shape: `tool.install` is absent at v1 and required from
v2, and the archive command's `instructions` is absent below v3 and required
at v3. An older dialect therefore folds exactly as it did on the day it was
pinned — carrying no provenance instruction, because then there was none.

The Looper-bound `run-manifest.v2` lineage carries no world, for the reason it
carries no `agents`: its round-trip reconstructs the bundle manifest from six
named keys, so the pin would be dropped in silence. `brokkr run` refuses
`--dispatch` together with a map rather than half-honouring it.

Per-realm facts ride in `transition/decided.inputs`, not in the envelope:
`reviewed_heads` is keyed by realm name in a mapped world (the shape the
heritage protocol recorded as "repository name to observed HEAD"), and
`realm_facts` records that realm's head, dirty worktree and drift. Both are
engine-owned; a seat may neither declare nor claim one. Reading accepts BOTH
shapes — a head recorded before any map, under the unkeyed `repo` key, still
answers — so every existing journal folds exactly as it did.

## Event envelope

One JSON object per event. Canonical bytes: JSON with keys sorted
lexicographically at every level, `,`/`:` separators, no insignificant
whitespace, UTF-8. `event_hash` = SHA-256 hex over the canonical bytes of the
envelope **with the `event_hash` member removed**. `previous_hash` is the
`event_hash` of `seq - 1`, or 64 zeros for `seq` 1. `seq` is contiguous from 1
per run. `recorded_at` (RFC 3339 UTC) is evidence and display data only;
reducer decisions never read it.

## Panel carry extension (decision 0093)

`panel-carry.v1.schema.json` publishes optional `tree`, `head` and
`settled_members` evidence on a panel's failed or indeterminate terminal,
`carried` entries naming each source attempt on a carrying `effect/started`,
and `args.members` on `operator/commanded` for `retry`. The fields are absent
by default at event_schema 1 and the fold reads none of them. Result values
remain opaque until the aggregate reads them. Decision 0093, under which
this contract was minted, was accepted by the operator on 2026-10-30.

| Extension | Minting decision |
| --- | --- |
| `panel-carry.v1.schema.json` | 0093 |
| `provider-wait.v1.schema.json` | 0103 |
| `provider-wait.v2.schema.json` | 0106 |
| `park-cause.v1.schema.json` | 0106 |
| `effect-usage.v1.schema.json` | 0112 |
| `effect-refused-after-start.v1.schema.json` | 0170 |

## Provider wait extension (decision 0103)

`provider-wait.v1.schema.json` publishes the optional, absent-by-default
`waits` array on an `effect/failed` (and, from slice 4c2, an
`effect/indeterminate`): one entry per refused site with its journal tag
(absent for an inline seat), provider, route, the provider's bounded words,
its retry-after when given, the length the engine computed under that
entry's own route's bounds, the computed `until` and the episode's `rounds`.
An episode sums the recorded lengths and never recomputes an earlier wait
under a later route's bounds; a terminal event and a resume judge the
maximum from the record, never from the remainder. It also publishes
`probes` on the retry's `effect/started`: an array with one entry per
answered site, each the site (absent for an inline seat), provider, route
and when the one-turn probe answered; a probe that ended without an answer
writes none. The typed `refused` object sits on the failed event beside the
`run/parked` that follows: the cause, the optional `site` (absent for an
inline seat), the provider, the route where one resolved, the provider's
bounded words, the retry-after when given, and the computed length and
declared maximum where the engine reached them. `refused` is written even
where no `waits` entry can be, while a `waits` entry exists only where an
`until` exists. The fields are legal at `event_schema: 1`
under the amended rule above, and `fold` reads none of them: the engine
reads the effect's own events and `RunState` gains nothing. A present entry
that cannot be read refuses by name, never as absent. Decision 0103, under
which this contract was minted, was accepted by the operator on 2026-10-31.

`provider-wait.v2.schema.json` (decision 0106 ruling 2) is v1 plus a held
entry: a `waits` entry may carry `held: true` and `max_seconds`, the
declared maximum that the provider's stated `retry_after_seconds` alone
exceeded. A held wait is not a park. The run stays `running` with its effect
open, its length is not counted in the episode the maximum bounds, and the
event carries no `refused`, which keeps v1's meaning. A held entry with no
maximum, a maximum with no `held`, and a held wait beside `refused` each
refuse by name. v2 reads a v1 entry as not held; a v1 reader refuses a held
entry by its closed key list. v1's bytes do not move. An `effect/indeterminate`
may also carry `wait_unwritten: true`: the engine's settlement of an attempt
whose terminal the store refused for a wait row it did not write, so a replay
that finds no park after it parks `ruled`, as the live path does.

## Event vocabulary (v1)

```
run/started            payload: { feature, manifest }
phase/entered          payload: { phase }
effect/requested       payload: { effect_id, phase, seat, idempotency_key, input_digest }
effect/started         payload: { effect_id, attempt_id, driver }
effect/checkpointed    payload: { effect_id, attempt_id, checkpoint }
effect/succeeded       payload: { effect_id, attempt_id, result }
effect/failed          payload: { effect_id, attempt_id, error }
effect/indeterminate   payload: { effect_id, attempt_id, reason }
transition/decided     payload: { from, result, rule_id|null, next|null, severity|null,
                                  inputs, problem|null }
operator/commanded     payload: { command_id, command, args, operator }
operator/accepted      payload: { command_id, operator, reason }
operator/rejected      payload: { command_id, operator, reason }
run/parked             payload: { reason, evidence }
run/completed          payload: {}
run/stopped            payload: { reason }
```

An unknown event type fails fold closed (error, not skip). Payload fields not
listed here are forbidden in v1 (additionalProperties: false).

**Amended (decision 0016), with its reason.** The previous rule read *"a new
field is a v2 event"*, which is unenforceable as written: it forbids a field a
v1 consumer can safely ignore just as strongly as one it must read, and it
gives a reviewer no test to run. The enforceable rule is:

> Additive payload fields that are optional, absent by default, and published
> as a numbered extension schema are permitted at `event_schema: 1`. A field
> that changes the meaning of an existing field, or that a v1 consumer must
> read to fold to correct state, is a v2 event.

The narrowness is what makes the amendment honest, and the last clause is
machine-checked: `fold` never reads an extension field, `RunState` gains
nothing from one, and a run over a bundle that references no agent journals
byte-identical payloads. Bumping `EVENT_SCHEMA` instead was rejected because
`manifest_for` embeds `"event_schema": EVENT_SCHEMA`, so the bump would move
**every** manifest digest — including the byte-identity witnesses — and violate
`{"const": 1}` in both frozen manifest schemas. The same argument rules out a
new event *type*: the `type` enum is closed under `additionalProperties:
false`.

Proposed decision 0094 adds two `run/started` payload members under this
additive rule. `phases` records the compiled table's phase order on every
start. Optional `entry` is absent unless the operator names an entry:
`{ phase, continues: [{ run_id, feature }] }`. The record's objects deny
unknown members; phase and native run ids have bounded grammars and ids
cannot repeat. The core fold reads neither field. The engine reads entry
for start and resume; the view reads both; the contribution gate reports
the attributed chain without borrowing its verdicts. Their extension schema
waits for the operator's acceptance (decision 0082 ruling 1); frozen
schemas remain unchanged.

Decision 0170 publishes `effect/failed.refused_after_start` in
`effect-refused-after-start.v1.schema.json`. The optional array records
each started site the provider refused, in declared order. Each closed
entry carries the site tag, provider, route, class, bounded words, and
status when available. Candidate selection reads the extension. The
fold ignores it, and it records no cool-down.

Proposed decision 0187 adds the optional `agents_md` object on `effect/started` under this additive rule: `{"status": "present", "sha256": "<64 lowercase hex>", "bytes": <0..=65536>}` when the operated repository's `<workdir>/AGENTS.md` was delivered to the seat, or `{"status": "absent"}` when no `AGENTS.md` existed. The core fold does not read it. Its extension schema waits for the operator's acceptance (decision 0082 ruling 1); frozen schemas remain unchanged.

The extension fields defined so far are in
`effect-provenance.v1.schema.json`: `effect/started.provenance`, and
`effect/failed.start_failure` with `start_failure_sites`; and in
`phase-entered-head.v1.schema.json` (decision 0039): `phase/entered.head`,
the repository head the protected phase was entered at, which the engine
reads back to tell the review's own commits from the ones it judged.
`fold` reads neither file's fields.
Decision 0041 ruling 7 adds `phase-entered-case.v1.schema.json` on the same
additive rule: `phase/entered.case` names the selected strategy case and is
absent when the seat does not select. The fold does not read it; resume
recomputes selection from the journal's `strategy` fact.
Decision 0046 ruling 3 adds `effect-boundary.v1.schema.json` on the same
rule: `effect/started.boundary` is a list with one entry per invocation site
of the attempt — `member`, the site tag checkpoints and provenance already
use; `boundary`, one of the five words or `not applicable` for a site
without hands; `gate`, whether the site is gate class — present only when at
least one site of the attempt declares hands. `fold` never reads it; a run
over a bundle that boxes nothing journals byte-identical payloads. It is a
narrowed reading of ruling 3's "every `effect/started`", named as such: a
field on every start would be a v2 event, and the ruling's "every" is
carried by the seat record instead.
The proposed #403 addendum to decision 0006 adds
`effect-cleanup.v1.schema.json` on the same rule: an attempt whose process
tree is not proven over parks, and its `effect/indeterminate` carries
`received`, the outcome its driver reached, typed, beside `cleanup`, why its
end could not be certified. A panel carries the same pair per member not
proven over, under `unresolved_members`. `fold` never reads them; an attempt
proven over journals byte-identical payloads.

Reforging (decision 0022) adds one more file and changes none of the bytes
above:

| Contract | File | Consumers |
|---|---|---|
| Phase-machine table with the rule-driven park | `phase-machine.v2.schema.json` | brokkr-core, every bundle that parks by rule |

Decision 0043 adds one more manifest version and changes none of the bytes
above:

| Contract | File | Consumers |
|---|---|---|
| Run manifest with the boxed-hands sites | `run-manifest.v6.schema.json` | brokkr-runtime, every bundle whose seats declare `hands` |

Decision 0041 adds two further manifest versions, again beside the frozen
ones:

| Contract | File | Consumers |
|---|---|---|
| Run manifest with strategy-selected cases | `run-manifest.v7.schema.json` | brokkr-runtime, every bundle whose seats declare `select` |
| Run manifest with per-step result vocabularies | `run-manifest.v8.schema.json` | brokkr-runtime, prompt assembly for sequence steps |

The house and dialect pins fit additively inside v7's deliberately open
`realms` object. The manifest version advances because v7 closes each sequence
step and cannot carry a non-final step's new `results` array. Under v8, a
non-final step receives that vocabulary; a final step receives the enclosing
seat's vocabulary.

`forge.phase-machine/v2` is `v1` plus exactly one thing: a rule may rule a
PARK instead of naming a `next` phase. The event vocabulary needs nothing —
a `transition/decided` with the matched `rule_id`, a null `next`, a null
`severity` and the rule's reason as its `problem` is already the shape
`requires_artifacts` writes when its gate blocks an otherwise-matching rule,
and `fold` already parks there. What the version buys is that a park cannot
arrive unannounced: the loader refuses a parking rule in a table that calls
itself `v1`, because a park is not a stop and the difference is the whole
point of the ruling. The park reason the fold builds now names the rule when
one is named (`<rule_id> for (<from>, <result>): <problem>`) and keeps
`no ruling for (…)` for the case that really has no rule.

## Fold semantics (state is derived, never mutated)

`fold(events) -> RunState` with:

- `status`: `running` from `run/started`; `awaiting_operator` on `run/parked`;
  back to `running` on `operator/accepted`; `completed` on `run/completed`;
  `stopped` on `run/stopped`. Terminal statuses accept no further events
  except operator commands.
- `phase`: set by `phase/entered`. A `transition/decided` never moves the
  phase by itself; the engine appends the matching `phase/entered` next.
  (Two facts, one decision: the ruling and its enactment are separate,
  crash-recoverable events.)
- `consecutive_failures[phase]`: incremented when `transition/decided` from
  that phase carries a result in the phase's failure class (`failed`,
  `broken`); reset to 0 on any other decided result from that phase. The
  engine supplies `consecutive_failures = counter + 1` (counting the current
  failure) as the evaluation input, matching the referee
  (`forge-control.py` default 1).
- `visits[phase]`: incremented by every `phase/entered` for that phase — the
  count the graph already renders as `×N`, and the fact the
  `visits_<phase>_gte` predicate reads (decision 0022). Engine-owned like
  every other journal-computed input: the engine supplies it for exactly the
  phases the deciding phase's rules ask about, and a seat may neither declare
  nor claim one.
- `last_result`: the raw result object of the most recent `effect/succeeded`.
  A seat the run RETURNS to (any phase entered more than once) receives it as
  `context.returned_from`, so a review's findings, severities and notes reach
  the implementer who has to answer them. A seat on its first visit receives
  nothing new, so a run that never revisits builds the seat input, and the
  `input_digest`, it always built.
- `reviewed_heads`: replaced by the payload of a review-phase
  `transition/decided` whose inputs carry `reviewed_heads`; consumed by the
  ship gate's drift check.
- `open_effect`: exactly one effect may be outstanding
  (`effect/requested`..`effect/started` without a terminal attempt fact).
  A second `effect/requested` while one is open fails fold closed.
- Attempts within an effect (decision 0006): an `effect/failed` returns the
  open effect to the executable position with its failure counted; the
  engine may start a fresh attempt (`effect/started` again, new
  `attempt_id`) up to the seat's declared limit, or append `run/parked`
  directly from that position when the limit is exhausted. Each attempt
  still carries exactly one terminal fact. An `effect/indeterminate` NEVER
  re-attempts automatically — completion could not be established, so a
  retry could silently duplicate or re-pay for completed work; it always
  parks.
- Replay of the same valid journal is byte-deterministic: same state, same
  pending action.

## Driver protocol — `forge-driver/v1`

NDJSON, one message per line: engine→driver on stdin, driver→engine on
stdout. stdout is protocol-only; stderr is captured as an artifact. Every
message carries `proto: "forge-driver/v1"`, `msg_id`, and `type`. Unknown
message types and schema-invalid messages fail closed (the attempt errors;
nothing is guessed). Message family:

```
engine → driver:  hello · start · resume · cancel · shutdown
driver → engine:  capabilities · accepted · checkpoint · result · cancelled
```

`result.status` is `succeeded | failed`; a driver that exits without a
`result` after `accepted` leaves the attempt `indeterminate` and the run
parks (never converted to success or silently retried as the same attempt).
`resume` is offered only when `capabilities.supports` includes `"resume"`
and the recorded `session_ref` matches.

Decision 0103 adds one extension file and changes none of the bytes above:

| Contract | File | Consumers |
|---|---|---|
| Driver refusal and probe extension | `driver-refusal.v1.schema.json` | brokkr-protocol (the driver and the transport), every driver that classifies a pre-session refusal |

`driver-refusal/v1` publishes the optional, absent-by-default additions to
`forge-driver/v1`. A `result` may carry one typed `refusal` object: the
closed class `rate_limit | other`, the provider and route the driver
already resolved, the provider's bounded evidence, and an optional HTTP
status and `retry_after_seconds`. A `capabilities` message and a `start`
may each carry `probe: true` — the driver's advertisement that it can run a
one-turn probe, and the engine's request for one. The protocol word stays
`forge-driver/v1` (`brokkr_protocol::PROTO`), and no manifest moves: the
family gains optional fields an old reader ignores. The advertisement is
never a `supports` entry — that list is closed by the frozen v1 schema to
`resume`, `checkpoint` and `cancel`. An unresolved route is the explicit
`null`, never a missing key, and a present object that cannot be read
refuses by name instead of reading as no refusal.

## Run manifest

Pins the exact bundle a run executes: engine version, `event_schema`,
`database_schema`, `driver_protocol`, and a `sha256` digest per bundle file
(policy, seats, roles, result schemas, driver commands). Resume refuses a
digest mismatch with a diagnostic; it never "helpfully" picks up edited
files. Friendly names are display metadata; digests are identity.

## Evaluator behavior corpus

`tools/generate_evaluator_corpus.py` derives
`fixtures/evaluator/corpus.ndjson` from the production table and the 0004
oracle. For every `(phase, result)` rule group it enumerates the full domain
of every input the group's conditions reference (unreferenced inputs cannot
affect the outcome, so coverage over referenced-input assignments is
exhaustive over behavior classes), plus novel-result, unknown-phase, and
mistyped-input park cases. Expected `problem` strings are diagnostic
evidence, not contract: differential tests compare rule id, next phase,
severity, and park-vs-rule (including whether `problem` is set), never the
prose.

Decision 0021's witness (the reforging of run `implement-decision-0021` ruled
remedy ii) adds one more file and changes none of the bytes above:

| Contract | File | Consumers |
|---|---|---|
| Run manifest with the authorising adapters pinned | `run-manifest.v5.schema.json` | brokkr-runtime, brokkr-store export/resume |

`run-manifest.v5` is `v4` plus one optional `drivers` property: invocation
site → driver name → the sha256 of the adapter declaration that authorised an
inline gate or binding seat. Unlike `realms`, this key IS bundle data — a tier
demoted in `adapters/` moves the digest of every bundle whose gates it stood
behind, which is the point of the witness. A bundle that consulted no
declaration carries no key and keeps the exact v4 shape and identity. Agent
sites are not recorded twice: their `agents` resolution records already pin
every adapter the chain consulted.

The Looper-bound `run-manifest.v2` lineage cannot carry `drivers`, for the
reason it carries no `agents`: the v2 round-trip reconstructs the bundle
manifest from six named keys and would drop the pin in silence, leaving the
run unresumable with a diff that blames no file. `build_run_manifest_v2`
refuses `agents` by name and now refuses EVERY key beyond the six it can
round-trip — fail closed, so the next witness key added to the local lineage
is refused loudly on the day it lands rather than dropped quietly.

Decision 0035 adds one more file and changes none of the bytes above:

| Contract | File | Consumers |
|---|---|---|
| Seat record with the hire's effort and the reasoning it spent | `seat-record.v2.schema.json` | every driver, brokkr-store export/verify, every seat readout |

`seat-record.v2` is `v1`'s vocabulary plus two optional properties on the
per-turn checkpoint, the finishing checkpoint and the successful result:
`effort`, the configured effort as the harness echoes it back, and
`reasoning_output_tokens`, the reasoning subset of `output_tokens`. `v1` is
not edited — its bytes are pinned by the embedded-copy test in
`crates/brokkr-store/src/seat_record.rs` and did not move — and it remains
the contract for every record already written under it.

The two versions are not interchangeable and nothing guesses between them:
**a record is validated against the version its run's engine wrote**, read
from the `engine` string in the `run/started` manifest that every lineage
carries. A run from an engine older than the one v2 landed in is validated
against v1, so a journal written before this decision stays readable exactly
as decision 0034 ruling 5 requires, and a v2-only field on such a record is
refused rather than quietly admitted. `effort` is CONFIGURATION and says so
in the schema: it is the harness's own echo of the value applied after every
profile and plugin layer, never the bundle's pin read back, and never a
measurement of what the model did. `reasoning_output_tokens` is a reported
subset, on exactly the terms `cache_read_tokens` already had — a view shows
it and never adds it to a total a second time — and it is absent, never
zero, where a harness reports no figure for that record.

Decision 0034's second addendum (ruled 2026-09-05) adds one more file and
changes none of the bytes above:

| Contract | File | Consumers |
|---|---|---|
| Seat record with the dialect step's state | `seat-record.v3.schema.json` | every driver, brokkr-store append/export/verify, every seat readout |

`seat-record.v3` is `v2`'s vocabulary plus one optional property on the
successful result: `state`, the output of the dialect's own state command,
which the exec driver has captured beside `notes` since decision 0042's
first slice. It is admitted to the **typed report** — the family of
`result`, `inputs` and `notes` — and not to the accounting vocabulary: this
contract admits the name and governs none of the content, exactly as it
already does for `notes`, which carries the same command's stdout and
stderr. The accounting fields are unchanged and remain what decision 0034
froze: an accounting record, never a transcript.

`v2` is not edited; its bytes are pinned by the embedded-copy test and did
not move. The engine boundary for v3 is the same 0.8.0 line v2 landed in,
because `engine` is the crate version and carries no position within a
line: both landed after the 0.8.0 tag and cannot be told apart by it. Within
a line the newest contract wins, which refuses nothing a v2 record could
have carried — v3 adds an optional property and takes none away. Naming the
unreleased line instead would judge every record this engine writes under
v2 and refuse the `state` field it is already writing, which is the defect
this addendum fixes.

Decision 0046 (the boundary is named) adds four files and changes none of
the bytes above:

| Contract | File | Consumers |
|---|---|---|
| The world's map, with the boundary each realm's boxed hands stand behind | `realms.v4.schema.json` | brokkr-core (shape), brokkr-runtime (loading and the per-site resolution), `brokkr doctor` |
| Run manifest with the boundary pinned per hands site | `run-manifest.v9.schema.json` | brokkr-runtime, brokkr-store export/resume, every bundle whose seats declare `hands` |
| Seat record with the boundary that stood | `seat-record.v4.schema.json` | the engine's stamp, brokkr-store append/export/verify, every seat readout |
| Effect boundary payload extension | `effect-boundary.v1.schema.json` | brokkr-runtime, brokkr-view, every readout that renders *unboxed* |

`forge.realms/v4` is `v3` plus exactly one optional property per realm:
`boundary`, one of `namespace`, `seatbelt`, `container`, `harness` or `open`
— the mechanism that stands between a boxed seat's hands and that realm's
machine, named for what varies and never for the operating system (ruling
1). Absent, it reads `namespace`, which is what every bundle meant before
the word existed, so a v3 map loads and resolves exactly as before. The
enumeration is frozen the way a contract is: a new boundary is a new
decision. The boundary is the realm's fact because the machine a realm runs
on is the realm's fact; a bundle never names it, and the site parser refuses
a `boundary` key in any site or `hands` object naming the realm as its home.

`run-manifest.v9` is `v8` plus one optional `boundary` property: a map from
hands site label to the realm's one resolved word, present exactly when the
manifest has a `hands` key and absent with it — the schema's `dependencies`
bind the two both ways — so a bundle that boxes nothing keeps its exact v8
identity, and a run under `seatbelt` and a run under `namespace` are two
identities, as decision 0043 ruling 4 requires. Like `drivers`, this key IS
bundle data: it moves the digest, which is the point of the pin.

`seat-record.v4` is `v3`'s vocabulary plus one optional property on the
checkpoint and the successful result: `boundary`, the five words or decision
0031's sentinel `not applicable` for a site without hands. The engine stamps
it, never the driver — it is the only party that knows which boundary it
built, and a driver's value never survives the stamp: a record that names a
`model` carries `boundary` beside it, a record that names none carries no
`boundary`. `v3` is not edited; its bytes are pinned by the embedded-copy test
and did not move. The store dispatches the 0.9 engine line and later to v4
and the 0.8 line to v3, on the same rule v2 and v3 stated: a record is
validated against the version its run's engine wrote, and journals from the
tagged 0.9.0 and 0.9.1 engines validate under v4 because it is additive. The
data carries the plain word; every readout renders the adjective *unboxed*
for a run whose gate stood under `harness` or `open`, and a record written
before the word existed renders an explicit absence, never a default.

`effect-boundary.v1` is the extension-field schema described under the event
vocabulary above. Rulings 3 and 6 of the decision name the seat-record file
`v3`; the decision's erratum records that v3 already existed and the field
therefore lands as v4, nothing else renumbered.

Decision 0047 adds one more file and changes none of the bytes above:

| Contract | File | Consumers |
|---|---|---|
| Operator ending args | `operator-ending.v1.schema.json` | brokkr-runtime (the verb), brokkr-core (the ending reading), the fleet dossier |
| Operator supersede args | `operator-supersede.v1.schema.json` | brokkr-runtime (the verb), brokkr-view, the fleet dossier |
| Operator repair args | `operator-repair.v1.schema.json` | brokkr-runtime (the verb), brokkr-core (the fold reading), brokkr-view, the fleet dossier |
| Operator settle args | `operator-settle.v1.schema.json` | brokkr-runtime (the verb and the broker's release proof) |

`operator-supersede.v1` is a payload schema over `operator/commanded.args`
for `command: "supersede"` and nothing else. The v1 event envelope, the
`type` enum and every witness digest are unmoved, and deliberately: `command`
is already an open string in the vocabulary above and `args` an already-legal
open object the reducer never reads, so a new command word with structured
`args` is a v1 event byte for byte. The annotation is written only on a run
that has gone `completed` or `stopped`, where `fold` admits an operator
annotation that changes nothing, and no `operator/accepted` follows it —
there is nothing to execute, and an acceptance after a terminal is exactly
what `fold` refuses.

The amended rule's last clause needs no argument here: `fold` does not read
the field, `RunState` gains nothing, and a terminal run folded with the
annotation present is byte-identical to the same run folded without it. What
reads it is `brokkr_view::residual_findings`, which marks the named findings
as superseded and leaves them in the journal and in every readout — a
superseded finding is closed, never deleted.

Decision 0064's 2026-11-03 addendum adds one more file and changes none of
the bytes above either:

`operator-ending.v1` is a payload schema over `operator/commanded.args` for
the operator's typed ending, and for nothing else. `cause` is required and is
one of ruling 4's six operator-owned words; `by` (a `realm` and a `run_id`)
goes with `superseded` and is refused elsewhere; `ref` goes with
`delivered-elsewhere` and is refused elsewhere; `reason` carries the
operator's sentence for `classify`, which has no acceptance to carry it. The
annotation is written only on a run that has gone `stopped` (a `stop` carries
it in the command that ends its run); a `completed` run is never classified,
because its ending is `shipped` or `shipped-flagged` by ruling 6's
ending-implies-status table. `fold` admits an operator annotation that changes
nothing, and no `operator/accepted` follows it.
`brokkr_core::ending::operator_ending` reads the latest one; the fold reads
none of it, and a finished run folded with the annotation present is
byte-identical to the same run folded without it.

Decision 0108 ruling 4, in the shape its 2026-11-13 erratum gives it, adds
one more file and changes none of the bytes above:

`operator-repair.v1` is a payload schema over `operator/commanded.args` for
`command: "repair"` and nothing else. The envelope is unmoved for the same
reason `operator-supersede.v1` states: `command` is already an open string
and `args` an already-legal open object. The annotation is written only on a
run that has already reached a terminal event and has a late tail above it —
an event a newer engine, or an older one, left after the conclusion. It
names exactly that tail: `first_seq` is the event after the terminal one,
`last_seq` is the head the repair was written at less one, `terminal_seq` is
the terminal event, and `event_types` names every event in the range in
order. `reason` carries the operator's sentence.

Unlike every annotation before it, the fold DOES read this one. Before it
applies events it reads the run's repairs, and an event inside a repaired
range folds as *late*: kept and shown by `inspect` and `brokkr runs`, never
applied. The run reads as its terminal status with "a late tail of N events,
repaired by <operator>". The range is checked when it is written and again
when it is folded; a repair that names any other range, or that stands
before the terminal event, is refused by name. An unrepaired late tail still
fails the fold as it did before, and the hash chain is untouched: nothing is
edited or deleted.

Decision 0108 ruling 3, in the same erratum shape, adds one more file and
changes none of the bytes above either:

`operator-settle.v1` is a payload schema over `operator/commanded.args` for
`command: "settle"` and nothing else. It is written only on a run that has
already reached a terminal event, and only after `brokkr operator settle`
re-checks the release's facts: the run is acknowledged (or repaired), its run
lock is free or absent, and every attempt the broker's reservation names is
proven ended by the broker's own settlement records or, for each driver those
records do not prove, by that driver's own recorded process group being gone
from the host. `run` names the run, `attempts` names each standing attempt
and how it was proven — with the `groups` that proved any driver the records
did not — and `reason` carries the operator's sentence. Whether a lock file
stood is not a fact about the run, so the record states none.

Nothing folds this one, and it is deliberately not read by the fold: the
run's worktree only needs the record, and a run this verb exists for does not
fold at all. The broker's exclusion reads it by type after the same guarded
journal read the settlement proof uses — a journal no participant's writer
could reach — and honours it as the proof for that run. A record that names
an attempt the reservation does not name, or one whose process group the
host still shows alive, does not release. No `operator/accepted` follows it.

Proposed decision 0056 (same-instance session resumption) adds one file and
changes none of the bytes above:

| Contract | File | Consumers |
|---|---|---|
| Seat record with the confirmed root and the engine's two structural stamps | `seat-record.v5.schema.json` | the adapters' launch lifecycle, the engine's stamp, brokkr-store append/export/verify, every seat readout |

`seat-record.v5` is `v4`'s vocabulary plus three optional properties on the
checkpoint — `site_ref` and `instance_ref`, the engine's structural site and
owner digests, and `root_session`, the closed object naming the
provider-confirmed root a rejoin stands on (its `kind`, its complete `id`,
the `harness_version` OBSERVED when it opened, an optional `wrapper_digest`,
and whether it is `persistent`) — plus five refusal tokens beside v4's five:
`unsupported-resume`, `unverified-harness`, `restrictions-unavailable`,
`instance-changed` and `nonpersistent-session`. `launch` keeps its two words
and `sandbox` keeps codex's three classes; a permission mode from another
provider is not admitted there. `v4` is not edited; its bytes are pinned by
the embedded-copy test and by `frozen_contracts.rs`, and did not move.

The store dispatches the 0.10 engine line and later to v5, the 0.9 line to
v4 and the 0.8 line to v3, on the same rule every version before it stated:
a record is validated against the version its run's engine wrote, at append,
export, import verification and offline verification alike. That boundary
covers rows the shipped 0.10.0 engine ALREADY wrote — the codex launch row
carrying `launch: resumed` with no root among them — so v5's two new
conditions are scoped on `site_ref`, the one within-row fact only an engine
enacting 0056 writes: a *stamped* row that says it resumed carries its root,
and a *stamped* row names a refused offer only beside the cold launch that
refusal produced. An unstamped row keeps its v4 meaning exactly. The
unconditional form of both binds where the records are produced, in the
adapter's launch lifecycle, because one validator judges third-party driver
checkpoints as well as this tree's.

Decision 0057 (the crossing) adds one more file and changes none of the
bytes above — `realms.v1` through `realms.v4` included, whose bytes are now
all pinned by digest:

| Contract | File | Consumers |
|---|---|---|
| The world's map, with the crossings its realms publish and consume | `realms.v5.schema.json` | brokkr-core (shape and refusals), brokkr-runtime (map loading and the resolution of every published crossing) |

`forge.realms/v5` is `v4` plus exactly two optional properties per realm.
`publishes` is a list of `{name, path}`: the crossings this realm offers,
each a FILE the realm owns, named repository-relative on the same terms
`house` and `dialect` are named, its bytes the contract. `consumes` is a
list of `{name, realm, sha256}`: a crossing this realm depends on, named by
its publishing realm and pinned by a lowercase hex sha256 over the published
file's RAW bytes — never over a canonical form, because a crossing may be a
JSON schema, a `.proto` or a Markdown document and only the publisher's own
format knows what canonicalising would mean. The map's own pin is unchanged
and stays canonical JSON over the map (decision 0023 ruling 4); the two
digests answer for two different objects.

Absent both properties a v5 map reads exactly as a v4 map, and every earlier
map keeps loading unchanged, so a world that never drew a crossing notices
nothing. Absent is the property being left out, and only that: both lists are
typed `array` here, so a written `null` is refused by this file and refused by
the loader too, rather than read as though the word had never been written.
The vocabulary is closed inside the new entries as it is at every
level above them: an unknown field there is refused, so a content type, a
compatibility relation or any fetch configuration would have to arrive as
`forge.realms/v6`. `brokkr-core` performs no I/O (decision 0003), so the
digest is judged as a shape only — 64 lowercase hex characters — and the
published file is neither read nor resolved by this contract's landing
slice; a `consumes` entry is checked against the world's own realms and
their `publishes` lists, and a realm consuming its own crossing is refused
because a crossing is between realms.

Decision 0057's recording half adds one manifest version and changes none
of the bytes above — `run-manifest.v9`'s included, which is now pinned by
digest beside the frozen files:

| Contract | File | Consumers |
|---|---|---|
| Run manifest with the crossings the run stood on | `run-manifest.v10.schema.json` | brokkr-runtime, brokkr-store export/resume |

`run-manifest.v10` is `v9` plus one optional `crossings` property: per
publishing realm, per crossing name, the resolved source path and the
sha256 the loader observed on disk at run start. It continues the LOCAL
lineage on decision 0023 ruling 4's terms — the manifest already rides
inside `run/started`, which is exactly why embedding the pin there answers
"what contracts did this run stand on?" from the journal alone, forever,
without opening either repository. The event vocabulary needed nothing;
a new event type would have been the wrong instrument for the same reason
it was for the map. The property is absent when no realm of the world
publishes or consumes a crossing, so every world without one stores and
exports the exact v9 shape.

**Declaration and observation are two facts, kept apart.** A consuming
realm's DECLARED pin already rides into the manifest inside the map
itself (`realms.map.realms[i].consumes[j].sha256`, unchanged since v4),
so `crossings` is deliberately not a second copy of it: it is what the
machine OBSERVED when it loaded the world, keyed by the realm that
PUBLISHES the file rather than by the realm that pinned it. A reader
comparing `realms.map…consumes[j].sha256` against
`crossings[<declared realm>][<declared name>].sha256` sees the difference
between what a world claimed and what it stood on. Every crossing any
realm publishes is recorded, consumed or not — the property answers for
the world's contracts, not for one realm's dependencies.

`crossings` is WORKSPACE data, exactly like `realms` and unlike `drivers`
or `boundary`: it must NOT move a bundle digest. This is the same trap
`agents` has on the v2 Looper-bound lineage, named here by name.
`bundle_manifest_from_run` reconstructs a bundle manifest from six named
keys and drops the rest, so a key it cannot round-trip is dropped in
silence and every adopting run becomes unresumable with a diff that
blames no file. `crossings` is therefore dropped in the SAME removal as
`realms`, before the resume comparison — pinning a crossing moves no
bundle digest and makes no run unresumable. On the Looper-bound lineage
nothing changes: `brokkr run` refuses `--dispatch` together with a map,
so a v2-schema manifest never carries `crossings` any more than it
carries `realms`, and `build_run_manifest_v2` would refuse the key by the
fail-closed guard it has held over the whole key space since decision
0021's witness — loudly, on the day it arrived, rather than quietly.

Decision 0065 (slice one) adds three files and changes none of the bytes
above — `realms.v5`'s and `run-manifest.v10`'s included, which are now
pinned by digest beside the frozen files:

| Contract | File | Consumers |
|---|---|---|
| The world's map, with the capabilities each realm grants | `realms.v6.schema.json` | brokkr-core (shape and refusals), brokkr-runtime (grant validation and resolution), brokkr-cli (doctor) |
| Tool dialect: one abstract capability bound to one implementation kind | `tool-dialect.v1.schema.json` | brokkr-runtime (loader; an embedded copy held byte-equal by test) |
| Run manifest with the capability authority the bundle compiled under | `run-manifest.v11.schema.json` | brokkr-runtime, brokkr-store export/resume |

`forge.realms/v6` is `v5` plus exactly one optional property per realm:
`capabilities`, a map from an abstract capability name to the grant that
makes it concrete in that realm — the tool dialect that serves it, an
optional `tools` subset, an optional `offices` scope, and the dialect's
own restriction keys, which the dialect's embedded schema defines and the
engine passes through without interpreting. Absent and `{}` both grant
nothing. The two optional lists keep absence apart from emptiness
because they mean opposite things: no `offices` reaches every requesting
office and `[]` reaches none; no `tools` admits the dialect's whole set
and `[]` admits none. The word is refused under every older label **even
written empty**, because presence is what a version gate judges, and a
v6 map additionally refuses a key written twice. Every older version
keeps loading and grants nothing: there is no grandfathering (ruling 4).
**Only a realm grants.** A recipe and an agent request, by abstract name,
`requires` or `wants`; neither carries a catalogue, a server definition or
a dialect choice.

`brokkr.tool-dialect/v1` is a closed discriminated shape: `serves` names
the abstract capability, and `kind` is exactly one of `provider-native`
(a capability a harness already has, addressed by `provider` and the
`adapter_key` of that adapter's `native_capabilities`), `mcp` (exactly one
connection form — a stdio `argv` or a `url` without userinfo — the named
tools, a pinned `version`, the decision-0012 binding names it needs and an
optional `retained` declaration) and `hands` (reserved for decision 0043's
workspace tool, which does not move). A dialect's `classes`, when written,
assert equality with the operator's abstract definition under
`capabilities/<name>.json` and never supply or override it; its `egress`
is decision 0036's separate vocabulary and absent reads `uncontracted`.
The `mcp` kind is whole as DATA in this slice and refused as a grant:
brokers, gate rules, checkpoint attribution and retained results are
decision 0065's slice two. Brokkr ships dialect files for provider-native
capabilities only, and no MCP server. Slice two built those on Linux and
left this file's bytes alone: since U9b1a an `mcp` grant compiles there,
on a seat its broker can serve, and still refuses on macOS. A v1 `argv`
that holds a declared secret reference stays valid data but is not
executed ("MCP connection argv cannot contain secret references; declare
environment bindings in secrets"), a `url` connection is refused as
unbuilt ("MCP URL connections are not implemented in decision 0065 slice
two"), and the `retained` property's own description, "built by a later
slice", is history: slice two built retention
([security model](../docs/security-model.md#mcp-capabilities-through-the-broker)).

`run-manifest.v11` is `v10` plus one REQUIRED property, `capabilities`:
the operated realm, every grant it declares (used or not, restrictions as
written), every abstract definition and tool dialect the compile consulted
with the sha256 of its raw bytes, and per executable site the office, what
it asked for, what it subtracted and one record per provider candidate —
held, not held and why, the notices for wants it lost, and the native
controls composed for it. It is written even where nothing is granted and
nothing is asked: "this realm grants nothing and this seat holds nothing"
is a fact about the bundle. Unlike `realms` and `crossings` this key is
BUNDLE identity — `bundle_manifest_from_run` keeps it — so a changed
grant, scope, tool subset, restriction, definition or dialect byte moves
the bundle digest and is refused by the resume comparison. Sources are
relative to the operator's configuration directory; no host path, expanded
argv or secret value is recorded. An ancestor layer's own digest carries
no such section: a layer is compiled in no realm and holds nothing.

The Looper-bound `run-manifest.v2` lineage cannot carry the key, and says
so: `build_run_manifest_v2` refuses `capabilities` by the fail-closed
guard it has held over the whole key space since decision 0021's witness,
before any run row, rather than the authority being stripped to make the
round-trip fit. Since every compiled bundle now pins its authority, a
`--dispatch` start of a compiled bundle is refused until a jointly agreed
v2-lineage version carries it.

Proposed decision 0075 ruling 5 (the provisional tier) adds one more file
and changes none of the bytes above — `realms.v6`'s included, which is now
pinned by digest beside the frozen files:

| Contract | File | Consumers |
|---|---|---|
| The world's map, with the offices a provisional model may hold | `realms.v7.schema.json` | brokkr-core (shape and refusals), brokkr-runtime (the compile-time tier check), `brokkr doctor` |

`forge.realms/v7` is `v6` plus exactly one optional property on the WORLD,
not on a realm: `provisional_offices`, the agents by name a model its
adapter marks `"tier": "provisional"` may be seated in. Agents and adapters
are workspace data, so the list that rules between them is too. A gate is
never admitted, whatever the list says. Absent or empty, a provisional
model is seated nowhere; a written `null`, an empty name or a name listed
twice is refused by this file and by the loader alike, and the word is
refused under every older label, written empty or not. A v7 map that does
not name the list reads exactly as a v6 map, grants included, and keeps
v6's refusal of a key written twice. The list rides into a run manifest
inside the map's own pin, so a resume judges against the list the run
started under.

Decision 0065's slice two (SC2 and CR1, the retention veto) adds one more
file and changes none of the bytes above — `realms.v7`'s included, which
is now pinned by digest beside the frozen files:

| Contract | File | Consumers |
|---|---|---|
| The world's map, with the realm's retention veto | `realms.v8.schema.json` | brokkr-core (shape and refusals, `realms/grants.rs`) |

`forge.realms/v8` is `v7` plus exactly one reserved key on a GRANT:
`retain`, whose only legal value is `false`. A dialect declares whether
its responses are retained; the realm may veto that, never require it, so
`true`, `null`, a string, a number or an object is refused by this file and
by the loader alike, the loader naming the realm and the capability.
Leaving `retain` out inherits the dialect's declaration. Under v8 the
engine owns four keys of a grant — `dialect`, `tools`, `offices` and
`retain` — and a veto never reaches the dialect as a restriction, while the
grant as written, and so the manifest's pin of it, keeps `retain: false`.
Under v6 and v7 the engine still owns three keys, and a written `retain`
of any value stays the dialect's restriction, exactly as before: an older
map never acquires the veto by spelling alone, and moving to v8 is an
explicit edit that changes the pinned grant. A v8 map that writes no
`retain` reads exactly as the same map under v7, `provisional_offices`
and v6's refusal of a key written twice included. The runtime now reads
the veto into a run's held capability (`Retention`,
`capabilities/binding.rs`), and refuses a v8 grant whose dialect's
restriction schema names `retain` directly: "tool dialect '<dialect>'
restriction schema redefines reserved grant key 'retain'"
(`capabilities/dialect.rs`).

Decision 0126 (rulings 1 to 5) adds one grant form beside the one that
v8 writes. v1 to v8 stay frozen, with v8's bytes pinned by digest:

| Contract | File | Consumers |
|---|---|---|
| The world's map, with a tool dialect for each provider of a grant | `realms.v9.schema.json` | brokkr-core (shape), brokkr-runtime (binding) |

A `forge.realms/v9` grant writes exactly one of `dialect` and `dialects`.
The latter is a non-empty object keyed by provider name, with one tool
dialect name at each key. A per-provider grant may also write `offices`
and the `retain: false` veto. The schema and loader refuse both forms
written together, neither form, an empty map, an invalid name, or
`tools` or any other restriction key on a per-provider grant. Each
dialect serves the granted capability, and a native dialect belongs
under its own provider's key. A seat holds the dialect under its own
key, and the manifest's realms pin carries the grant as written. A v9
grant with `dialect` reads as it does in v8. Under v6 to v8 a written
`dialects` stays the selected dialect's restriction.

Decision 0065's slice two (SC3 and CR1, U5f) adds one more file and changes
none of the bytes above — `run-manifest.v11`'s included, which is now
pinned by digest beside the frozen files:

| Contract | File | Consumers |
|---|---|---|
| Run manifest with what implements and retains each holding | `run-manifest.v12.schema.json` | brokkr-runtime (`capabilities/manifest.rs`), brokkr-store export/resume |

`run-manifest.v12` is `v11` with each candidate's held record closed over
two more REQUIRED records, and no other clause moved. `implementation`
names what carries the capability: `provider-native` with its `provider`
and `adapter_key`, or `mcp` with the `server` it is carried under
(`cap-<capability>`), its one `connection` form as the dialect wrote it,
its pinned `version` and the decision-0012 binding NAMES in `secrets`.
`retention` pins the dialect's `declared` retention, the realm's
disposition (`veto` where a v8 grant writes `retain: false`, `inherit`
otherwise, a v6 or v7 grant included, since it cannot veto) and the
`effective` result, true exactly where the dialect retains and the realm
does not veto. A provider-native holding declares false and is
effectively false. No resolved secret value, ledger path, process id or
call id is recorded, so none is identity. The key stays BUNDLE identity,
so a changed declaration moves the digest even under a veto that keeps
the effect false. A manifest whose candidates hold nothing reads the same
under v11 and v12, and a v11 holding is not a v12 one: a run pinned under
v11 with a holding meets the existing resume refusal, which names
capabilities, and is never rewritten. Until slice two's enabling unit
every `mcp` grant refused the compile, so only provider-native holdings
were written; since U9b1a an `mcp` holding is written on Linux, and on
macOS, where the grant still refuses, provider-native holdings remain the
only ones.

Decision 0065's slice two (CC3 and SC4, capability-call attribution) adds
one more file and changes none of the bytes above — `seat-record.v5`'s
included, which is now pinned by digest beside the frozen files:

| Contract | File | Consumers |
|---|---|---|
| Seat record with a capability call's attribution | `seat-record.v6.schema.json` | brokkr-store append/export/verify (an embedded copy held byte-equal by test), every seat readout |

`seat-record.v6` is `v5` plus five optional properties on the checkpoint,
which travel as one group with the existing `tool`: `capability` and
`dialect` in the realm-name grammar up to 128 bytes, `call_id` an ASCII
identifier up to 128 bytes, `call_state` and `response_sha256`. Any one of
them requires `capability`, `dialect`, `tool`, `call_id` and `call_state`
together. `call_state` is exactly `observed`, for a native call the harness
reported, which claims no completion, or one of a broker call's settled
outcomes `succeeded`, `failed`, `refused` and `interrupted`; a broker's
private `started` record is never a public checkpoint and is refused here.
`response_sha256` is 64 lowercase hex characters and rides only beside
`succeeded` or `failed`. This file judges the shape alone: the engine
writes a digest only once it has established the holding's effective
retention and published the artifact the digest names, after the
attempt's processes are proven settled (`engine/capability_calls.rs`). A private observation, a partial group or any other key is
refused by the closed checkpoint.

Both widenings are scoped on the group, so every valid v5 record is a valid
v6 record and none is back-filled. An attributed `tool` may reach 256 bytes
in v5's vocabulary, never truncated to fit, while an unattributed one keeps
v5's 80. v5's tool-to-turn dependency stands for every old-shaped and
native `observed` row; only a settled broker checkpoint, owned by its
attempt and call identity, may omit a turn no measured correlation
supplied, and it keeps a real correlated turn when there is one. Nothing
invents a turn or usage to satisfy the dependency.

The store dispatches the 0.12 engine line and later to v6, and the 0.10 and
0.11 lines to v5, at append, export, import verification and offline
verification alike. 0.12 is the development line on main after the 0.12.0
tag when v6 landed; `engine` carries no position within a line, and the
tagged 0.12.0 engine wrote no attribution field, so every row it wrote reads
under v6 exactly as it did under v5. A pre-release or build of a line is
that line, and a malformed or missing engine reads as v1, as before.
Drivers keep writing legacy rows for unattributed tools, and those append,
export and verify unchanged; the engine writes one settled attributed
checkpoint, `capability-call-settled`, per brokered call it folds.

Decision 0068's capacity half (#430's third slice, the operator's ruling
of 2026-10-10, option B) adds one file and changes none of the bytes above:

| Contract | File | Consumers |
|---|---|---|
| The machine's host configuration | `host.v1.schema.json` | brokkr-runtime (`admission/host.rs`, the loader; held to this file by test), `brokkr queue list` and `judge` |

`forge.host/v1` is a machine's, never a realm's: it is read from
`$XDG_CONFIG_HOME/brokkr/host.json`, else `$HOME/.config/brokkr/host.json`,
and the tracked realms map gains nothing. It declares a concurrency ceiling
per provider and per route under it, each route `cloud` or `shared-local`;
a non-empty list of free-space floors in bytes, each naming exactly one
place — `seat-scratch`, the queued run's own `.forge/scratch` in the
repository it operates, or `temp`, the host's temp directory — or an
absolute path, no place or path twice (the operator's ruling of
2026-10-10, option c); and the boxed-build ceiling. Every object is
closed, every ceiling is an integer from 1 to 4294967295 and every floor
one from 1: zero, a negative and an
overflowing value are refused, never read as unlimited. Cool-down bounds
are not part of v1; they arrive as a later version.

Decision 0103 ruling 3 (#430's fourth slice, accepted 2026-10-31) adds
`forge.host/v2` beside the frozen v1, whose bytes did not move. It is v1
plus one OPTIONAL closed `cooldowns` block and one OPTIONAL closed
`containment` field, and it changes no other clause:

| Contract | File | Consumers |
|---|---|---|
| The machine's host configuration with cool-down bounds and containment | `host.v2.schema.json` | brokkr-runtime (`admission/host.rs`, the loader; held to this file by test) |

The `cooldowns` block holds `default_seconds` and `max_seconds`, required
when the block is present, and optional `providers.<name>` and
`providers.<name>.routes.<route>` overrides of either number. A route
without its own number takes its provider's, and a provider without its
own takes the block's. Every named provider or route must already be
declared under the capacity block's `providers`, so one file names one
vocabulary; every object is closed, and every number is a positive
integer no greater than 7200, with `default_seconds` no greater than
`max_seconds`. The loader refuses a name the capacity block does not
declare, a default above its maximum, a maximum past 7200 and a zero,
each by its own line; JSON Schema cannot say the first two. A v1 file
read by the same loader declares no cool-downs, so a rate-limit refusal
parks as today. `containment` is decision 0080 ruling 6's closed enum,
`best-effort` by default; v2 carries it so 0080 need not mint a version of its own. The
loader reads `best-effort` and refuses `required` with decision 0080's
own line, because 0080 is not built yet (#472): a host never believes it
holds containment it does not get.

Decision 0104 ruling 1(a) (#430's fifth slice, accepted 2026-11-08)
adds `forge.host/v3` beside the frozen v2, whose bytes did not move. It is
v2 plus one OPTIONAL property on a route, `timeout_floor_seconds`, and it
changes no other clause:

| Contract | File | Consumers |
|---|---|---|
| The machine's host configuration with a shared-local deadline floor | `host.v3.schema.json` | brokkr-runtime (`admission/host.rs`, the loader; held to this file by test), `brokkr doctor` |

`timeout_floor_seconds` is a whole number from 1 to 7200, valid only on a
route whose `class` is `shared-local`; the loader refuses it on a `cloud`
route, at zero, past 7200, as a fraction, and in a v1 or v2 file, each by
its own line. An attempt that launches a candidate on the route runs under
the larger of the seat's own `timeout_seconds` and the floor, so a floor
never shortens an authored limit. The 7200 cap is the fleet's attempt
deadline (`brokkr-view`'s `ATTEMPT_DEADLINE_SECONDS`), the number the
fleet's staleness bound is built on: a longer floor would let a live
attempt read as a dead engine, and the shipped-deadline test would no
longer hold. A v1 or v2 file declares no floor, and the loader reads all
three versions.

Decision 0110 ruling 7 (#430's sixth slice, 6d; accepted 2026-11-16)
adds `forge.host/v4` beside the frozen v3, whose bytes did not move. It is
v3 plus one REQUIRED object, `runs`, and it changes no other clause:

| Contract | File | Consumers |
|---|---|---|
| The machine's host configuration with a run ceiling | `host.v4.schema.json` | brokkr-runtime (`admission/host.rs`, the loader; held to this file by test), `brokkr queue list` and `judge`, `brokkr doctor` |

`runs` is closed and holds one key, `ceiling`, an integer of at least 1:
the most runs that may read `running` in the journal a pass judges,
counted as the census counts them, direct `brokkr run` runs included and
an unstarted run counted against nothing. An entry that would take the
count past it waits as `runs_full`, and a claim's re-check holds it to the
same ceiling. The loader refuses a v4 file without `runs`, a ceiling of
zero or below, and any other key under `runs`, and a v1, v2 or v3 file
that writes `runs`. A v1, v2 or v3 file declares no run ceiling: it still
reads, and every entry the capacity checks would judge waits as
`runs_undeclared` until the operator declares one, which `brokkr doctor`
names. This amends decision 0068 ruling 3.

Decision 0125 ruling 7 (#1193) adds `forge.host/v5` beside the
frozen v4, whose bytes did not move. It is v4 with `runs` and
`boxed_builds` each OPTIONAL, and one OPTIONAL object, `demand`:

| Contract | File | Consumers |
|---|---|---|
| The machine's host configuration sized by demand | `host.v5.schema.json` | brokkr-runtime (`admission/host.rs`, the loader, and `admission/host/demand.rs`; held to this file by test), `brokkr queue list` and `judge`, `brokkr queue dispatch`, `brokkr doctor` |

`demand` is closed, and every key in it is optional: `window_runs`, from 1
to 1000 (20 when absent), how many of a recipe's latest runs that carry
`effect-usage/v1` its demand averages; `margin_percent`, from 0 to 1000
(25 when absent), the margin added over that average; and `recipes`, a
recipe name to its declared `peak_memory_bytes` and
`peak_load_millicores`, each at least 1, read only while the recipe's
window supplies no measured profile, which takes a completed run
(decision 0125 ruling 3). An absent `boxed_builds` declares no boxed-build
ceiling. Where the machine's availability is measured (Linux), an absent
`runs` holds nothing; where it is not, every entry the capacity checks
would judge waits as `runs_undeclared`, as under v1 to v3. The loader
refuses a v1 to v4 file that writes `demand` or leaves out
`boxed_builds`, each naming its version, and a window or margin out of
range; every v1 to v4 file reads with the defaults.

Run `brokkr system host upgrade --check` to preview the change to v5.
Run `brokkr system host upgrade` to change the schema while preserving
every declared value.

The same slice adds one more file and changes none of the bytes above —
`run-manifest.v12`'s included, which is now pinned by digest beside the
frozen files:

| Contract | File | Consumers |
|---|---|---|
| Run manifest with what each capability candidate is served on | `run-manifest.v13.schema.json` | brokkr-runtime (`bundle/pins.rs` writes, `admission/capacity.rs` reads), brokkr-store export/resume |

`run-manifest.v13` is `v12` with each capability candidate closed over one
more REQUIRED record, `model_pins`, and no other clause moved. It is
either `{"read": [{"id": ..., "route": ...}]}`, the concrete model ids the
compile read for the candidate, primary first — an agent candidate's the
id its adapter maps its model to, an inline built-in model driver's its
`--model` pin and any `--fallback-model`, and none for a driver that takes
no model — or `{"unreadable": [...]}`, the flags on which an inline pin
could not be read as one concrete id. Each id carries the route its
driver serves it on, from the rule the driver itself reads
(`brokkr-protocol`'s `adapters/served_route.rs`): the id's prefix before
its first `/`, else the driver's default route, which only dsh has (a
bare id is served on `deepseek-official`); `route` is absent where the
driver serves the id on none.
Admission counts a running run by these pins and never resolves an
abstract model again through the adapters of whichever workspace admits
beside it; a run whose candidates carry no pin, a v12 run included, or an
unreadable one, cannot be measured, and the entry waits naming it. The key
stays BUNDLE identity, so every compiled bundle's digest moved once with
this version, and a run pinned under v12 meets the existing resume
refusal rather than being rewritten.

Decision 0095 ruling 5 (#430's dispatcher, accepted 2026-10-23) adds one
file and changes none of the bytes above — `run-manifest.v13`'s included,
which is now pinned by digest beside the frozen files:

| Contract | File | Consumers |
|---|---|---|
| Run manifest with the queue claim a dispatched run was started under | `run-manifest.v14.schema.json` | brokkr-runtime (`engine/start.rs` writes at start), brokkr-store export/resume |

`run-manifest.v14` is `v13` with one OPTIONAL property, `queue_entry`,
and no other clause moved. It is `{"entry": <id>, "claim": <seq>}`, the
queue entry's id and the seq of the `claim` command its dispatcher took,
each an integer from 1 as the journal's queue stores it, and closed over
those two. It is written only into the manifest of a run the dispatcher
starts, which 0068 ruling 1 asks ("a run started from the queue carries
its entry id in its manifest"), and the claim makes the run a
reconciliation adopts unambiguous across a reclaim. A direct `brokkr run`
writes none, so every manifest it writes is a v13 one as before. The
claim is pinned at start beside `realms` and `crossings`, never compiled
into a bundle: it moves no bundle digest, and resume drops it before its
manifest comparison as it drops those two, so a dispatched run resumes
with no drift.

## Evidence archive (decision 0105)

Decision 0105 ruling 2 mints `brokkr.evidence-archive.v1` for the
inventory `brokkr evidence retire --archived-to <dir>` writes last into an
archive directory, after every artifact a historical evidence root holds
has been verified, copied to `sha256/<hex>`, and verified again. It names
the root, every digest and its bytes, the total, the engine version and
when. A directory that holds copies and no inventory is an interrupted
archive. Reading archived bytes back is not part of this contract.

| Contract | File | Consumers |
|---|---|---|
| The evidence archive's inventory | `evidence-archive.v1.schema.json` | Read by brokkr-runtime (`engine::evidence::read_archive`); written by `brokkr evidence retire --archived-to <dir>`. `brokkr evidence list` reads the retirement, not this inventory. |

## Park cause extension (decision 0106)

`park-cause.v1.schema.json` publishes the optional, absent-by-default
`cause` object on `run/parked`: one closed word — `ruled`, `attempt-cap`,
`infrastructure` or `provider-limit` — with exactly the fields that word
has. `ruled` carries the `rule_id` where a rule matched; `attempt-cap`
carries the last attempt's `failure_class`; `infrastructure` carries
`retryable` and its detail; `provider-limit` carries its provider and one
`refusal` variant per decision 0103's cause, with the route, `until`,
`seconds` and `max_seconds` each present exactly where that variant has
it. `reason` and `evidence` stay byte for byte, `fold` reads none of the
object, and `RunState` gains nothing. An absent cause reads `unknown`,
a word no writer states, and a present object that does not read refuses
by name, never as absent. The field is legal at `event_schema: 1` under
the amended rule above. Decision 0106, under which this contract was
minted, was accepted by the operator on 2026-11-16.

## Effect usage extension (decision 0112)

`effect-usage.v1.schema.json` publishes the optional, absent-by-default
`usage` object on `effect/succeeded`, `effect/failed` and
`effect/indeterminate`: what the attempt's process tree used, as the
engine measured it on its tracker's 100 ms tick from spawn to settlement.
A single seat carries its six measures — `peak_memory_bytes` and
`mean_memory_bytes` (the tree's summed resident set, upper estimates),
`peak_load_millicores` (the busiest one-second window) and
`mean_load_millicores` (CPU time over wall time), `cpu_ms` (exited
descendants included) and `wall_ms`; a panel carries `members`, one entry
per member a tick measured, and a sequence carries `members` too, one
entry per step driver a tick measured, keyed `<step>` or
`<step>:<member>` as its checkpoints are. An attempt no tick read carries none, and
its ending keeps its v1 bytes. Every field is a non-negative integer. The
field is legal at `event_schema: 1` under the amended rule above; `fold`
reads none of it, `RunState` gains nothing, and nothing that settles,
kills, retries or admits an attempt reads it. `brokkr recipes usage`
reads it, counting an ending without it as unmeasured, never as zero.
Decision 0112, under which this contract was minted, was accepted by the
operator on 2026-11-20.

## Seat record with a gate's report (decision 0109)

Decision 0109's first slice (0109a1, ruling 1) adds one file and changes
none of the bytes above — `seat-record.v6`'s included, which is now pinned
by digest beside the frozen files:

| Contract | File | Consumers |
|---|---|---|
| Seat record with a gate's findings, follow-ups and covered identity | `seat-record.v7.schema.json` | brokkr-store append/export/verify (an embedded copy held byte-equal by test), `brokkr inspect`'s findings and covered lines, every seat readout |

`seat-record.v7` is `v6` with its definitions kept under `$defs` and four
optional properties on the successful result: `findings`, `follow_ups`,
`covered` and `checked_head`. A finding is closed: `site` (the 64-hex digest of the compiled
structural site that reported it), `id` (`^[a-z0-9][a-z0-9._-]*$`, at most
64 bytes), a repository-relative `file` (non-empty, at most 4096
characters, never absolute and with no `..` component, exactly what the
engine's reader admits), an optional positive `line` (absent for a whole
file; a present `null` is refused), a non-empty `summary`, a `severity` in `none < info < low < medium < high <
critical` and a boolean `security`. Its key is `(site, id)` (ruling 3); the
rest is the record. `follow_ups` has the same shape. `covered` is closed
and tagged by `kind`: `head` with exactly one of `head` (a commit id) or
`head_digest` (the SHA-256 of the protected phase's decide-time head
string), beside `dirty`, and no `base`; or `artifacts` with at least one
`{path, sha256}`. `checked_head` is a commit id: the head the protected
phase's effect's stable-head check accepted, journaled with its result
(and with a protected sequence gate step's checkpoint) so decide records
it as `reviewed_heads` from the journal, and a resumed engine decides on
the same head with no HEAD read of its own. A protected result without
one, or whose `covered` does not project it, is refused at decide.

A checkpoint may carry `authored: "engine"`: the engine's own record of a
sequence step's finish or a panel member's, written beside a verdict. It
is engine-written. The engine refuses a driver's live checkpoint that
carries it or names either marker's `step` word, and passes a live
checkpoint's nested `result` through the same admission a successful
result passes, so a reader admits a checkpoint as a verdict by
`authored` alone, never by its `step` word.

`covered`, `follow_ups`, `checked_head` and each finding's `site` are the engine's: the
engine refuses a seat result that carries any of them before this
contract is asked, and stamps them itself (rulings 1 and 3). In this
slice the engine writes `findings` where a gate site reports them, each
with its own site, and refuses a work site's result that carries any; it
writes `covered` on a gate-produced result in the `head` arm only, from
the head its span's stable-head check accepted; the `artifacts` arm and `follow_ups` are admitted and written by no
path until slices 0109c and 0109d, and every `dirty` is `true` until
0109b's tree check proves a worktree clean.

A checkpoint's nested `result` is an object, as v6 admits it, unless the
checkpoint carries `authored`; then it is the same closed result a
successful result is, and the fence reads its findings through the
engine's typed reader. The scope is `authored` because only this
contract's writer emits it and v6's closed checkpoint refuses it.

The store dispatches the 0.14 engine line and later to v7, and the 0.12
and 0.13 lines to v6, at append, export, import verification and offline
verification alike. The tagged 0.14.0 and 0.15.0 engines are v6-era
writers in that line: they wrote none of the five fields, and every new
refusal is scoped on `authored`, so every row they wrote reads under v7
exactly as it did under v6. Since seat-record v8 (below) stands at this
same line, dispatch chooses v8 for these lines and v7 for none.

## Seat record with open kinds (decision 0075 ruling 2)

Decision 0075 ruling 2, with its addendum of 2026-11-21, adds one file and
changes none of the bytes above — `seat-record.v7`'s included, which is
now pinned by digest beside the frozen files:

| Contract | File | Consumers |
|---|---|---|
| Seat record whose transcript and root session kinds its harness's adapter declares | `seat-record.v8.schema.json` | brokkr-store append/export/verify (an embedded copy held byte-equal by test), every seat readout |

`seat-record.v8` is `v7` with two members opened and nothing else:
`transcript.kind` and `root_session.kind` are each one lowercase word of
letters, digits and single inner hyphens, `^[a-z][a-z0-9]*(-[a-z0-9]+)*$`,
at most 40 characters, where v7 listed `claude-session`, `codex-thread`,
`dsh-session` (and, for a transcript, `none`). Every listed kind fits the
grammar, so every valid v7 record is a valid v8 record. `none` keeps its
meaning for a transcript, whose `locator` and `home` are then empty, and
is refused as a root session kind, as v7's list already refused it: a
root session is a confirmed provider session or it is absent.

The schema admits the grammar; the engine's writer narrows it. Where the
engine appends a driver's checkpoint or successful result, it refuses a
kind, at any place the record names one, that the seat's own harness
does not declare — its adapter's or its built-in driver's, never
another adapter's — naming the kind and the seat, and the attempt fails
on that refusal. An adapter declares
its kinds in the optional `record_kinds` member, a `transcript` kind and,
where the harness confirms one, a `root_session` kind. Beside a
`root_session` kind, and only there, `resume_shape` names the shape — or
a non-empty list of distinct shapes — of the adapter's `resume` its seats
rejoin by (a single string and a one-member list parse to the same
declaration and behave the same in the loader, offer, compile and driver,
but an adapter's digest is of its source bytes, so the two spellings pin
differently and a run started under one does not get its offer under the
other; every named shape must be declared in `resume`, and `resume_shape`
is never serialized). The built-in
drivers declare the kinds they write, so no shipped adapter carries the
member, and `none` needs no declaration. Verifiers — export, import
verification and offline verification — judge a record by this schema
alone, so an exported journal verifies without the adapters that wrote
it. A reader acts on a kind only at one of the three places v8 defines (a
checkpoint's `transcript` and `root_session`, and a result's
`transcript`) and only where the kind was judged, as item 3 of decision
0075's 2026-11-21 addendum states: a seat readout renders a kind it does
not know as its kind, locator and home, and acts on nothing of it.

v8 stands at v7's own engine line: the store dispatches the 0.14 through
0.16 lines to v8, and the 0.12 and 0.13 lines to v6. As with v2, no engine
string selects v7; it stays published, pinned and nameable.

### Seat record v9 (cache-write tiers and bounded per-model accounting)

| Contract | File | Consumers |
|---|---|---|
| Seat record with cache-write tier breakdown and bounded per-model `model_usage` | `seat-record.v9.schema.json` | brokkr-store append/export/verify (an embedded symlink held byte-equal by test), every seat readout |

`seat-record.v9` leaves `v1` through `v8` untouched and adds only optional
accounting members to checkpoints and results in the draft-07 JSON Schema:

- `cache_write_5m_tokens` and `cache_write_1h_tokens`: positive integers
  (absent when zero) naming the 5-minute and 1-hour ephemeral cache-write
  subsets of `cache_write_tokens`. Neither may appear without
  `cache_write_tokens`, and their sum must never exceed
  `cache_write_tokens`.
- `model_usage`: a bounded object (`1..=16` entries) keyed by valid
  `$defs/model` identifiers whose values are closed per-model accounting
  objects (`input_tokens`, `output_tokens`, `cache_read_tokens`,
  `cache_write_tokens`, `reasoning_output_tokens`, and non-negative finite
  `cost_usd`, with at least one property present). Within each entry,
  `cache_read_tokens <= input_tokens` and
  `reasoning_output_tokens <= output_tokens`.

Integer-encoded `v8` records written by built-in `v0.17.0` drivers validate
under `v9` without back-filling, while the Rust `v9` validation fence enforces
strict `u64` integer decoding on all count fields for `0.17`+ records —
deliberately refusing JSON float-encoded integers such as `5.0` (including
hypothetical tagged `v0.17.0` custom `exec`-script float counts), per Decision
0035's `2026-12-05` addendum (accepted `2026-12-06`). The store dispatches the
`0.17` through `0.19` engine lines to `v9`, and pre-`0.17` lines (`0.14`
through `0.16` to `v8`, earlier lines to `v1`..`v6`) remain on non-strict
`v1`..`v8`.

### Seat record v10 (credits, billed requests and the context usage ratio)

| Contract | File | Consumers |
|---|---|---|
| Seat record with a harness's own credits, billed requests and context usage ratio | `seat-record.v10.schema.json` | brokkr-store append/export/verify (an embedded symlink held byte-equal by test), every seat readout |

`seat-record.v10` leaves `v1` through `v9` untouched and adds only optional
members:

- `credits` and `original_credits`, on a checkpoint beside its `turn`: what
  that turn's billed request cost in the harness's own unit, and what it
  would have cost before a discount. Numbers above zero.
- `total_credits`, on a checkpoint or a result: the credits of every request
  the launch was billed for. A number above zero.
- `billed_requests`, on a checkpoint or a result: a positive integer.
- `context_usage_ratio`, on a checkpoint or a result: the share of the model's
  context window in use, above 0 and at most 1.
- `credits` in a `model_usage` entry: that model's share. A number above zero.

A credit is the harness's unit and is never converted to dollars. Each member
is absent where the harness reported zero or nothing. The fence keeps `v9`'s
strict `u64` decoding and applies it to `billed_requests` too. The store
dispatches the `0.20` engine line and later to `v10`, under
[decision 0179](../docs/decisions/0179-qoder-credits-context-ratio-quota-refusal-and-unreported-tokens.md).

## Work order (decision 0116)

| Contract | File | Consumers |
|---|---|---|
| Work order JSON header | `work-order.v1.schema.json` | brokkr-core's work order reader and Markdown renderer |

The CLI validates references against six shipped trackers (Azure DevOps,
GitHub, GitLab, Jira, Linear and ZenHub) and adopter definitions in
`.brokkr/trackers/` for a found folder or `./trackers/` for a recipe library.
Each `.json` file holds one definition with the same shape as a shipped file
under `crates/brokkr-cli/trackers/`. Adopter files extend the shipped set
in filename byte order. A duplicate tracker word, invalid definition or
unreadable path refuses the command. Bare workspaces use the shipped set.

## Effect replay safety and identity delivery (decision 0006 2026-10-11 addendum, #434; decision 0140)

Three additive contract files land beside the frozen v1 family and `run-manifest.v14` (which is now pinned by digest beside the frozen files):

| Contract | File | Consumers |
|---|---|---|
| Driver replay identity extension | `driver-replay.v1.schema.json` | brokkr-protocol, brokkr-drivers (`exec`), brokkr-runtime |
| Effect replay safety evidence | `effect-replay.v1.schema.json` | brokkr-core (`replay`), brokkr-runtime (`engine/effect_replay.rs`) |
| Run manifest with pinned replay declarations | `run-manifest.v15.schema.json` | brokkr-runtime (`bundle/replay.rs`, `engine/start.rs`), brokkr-store export/resume |

`driver-replay/v1` publishes the optional `idempotency_key` field on `start`,
`resume`, and `accepted` under `forge-driver/v1`. `effect-replay/v1` publishes
the optional `replay` evidence object at `event_schema: 1` (never read by
`fold`), recording the typed replay-safety basis for every automatic retry and
replay-safety park. `run-manifest.v15` is `v14` plus one optional `replay` map
from single-body `exec` site name to `"deduplicates"`, absent when no site
declares `deduplicates` so non-adopting bundles keep their v14 digest byte for
byte.

## The machine's host configuration with per-realm worktree roots (decision 0138 ruling 2)

Decision 0138 ruling 2 mints `forge.host/v6` beside the frozen v5, whose
bytes did not move. It is v5 with one OPTIONAL object, `worktrees`:

| Contract | File | Consumers |
|---|---|---|
| The machine's host configuration with per-realm worktree roots | `host.v6.schema.json` | brokkr-runtime (`admission/host.rs`, `admission/host/worktrees.rs`, and `worktree.rs`; held to this file by test), `brokkr doctor` |

`worktrees` is closed and holds an optional `roots` map from non-empty
realm name to absolute directory path (`<root>/<key>`). A realm omitted
from `worktrees.roots` defaults to `$XDG_STATE_HOME/brokkr/worktrees/<realm>`
(else `$HOME/.local/state/brokkr/worktrees/<realm>`). A root on `tmpfs`,
under `/tmp`, or inside any Git worktree is refused by name at `doctor`
and when a tree is made. The loader refuses a v1 to v5 file that writes
`worktrees`, naming its version; every v1 to v5 file reads with no
per-realm overrides.

Under the additive payload rule (decision 0016), dispatcher-claimed starts
also record an optional `checkout` string on `run/started` naming the
operated checkout path (absent on direct runs and never read by `fold`), so
read-only inspection over event-only port stores resolves external per-run
state alongside `secrets_store` and `queue_entry` (decision 0138 ruling 4).

## Gate read provenance (decision 0109 ruling 8; amended by proposed decision 0154)

Accepted decision 0109 ruling 8 mints `gate-read/v1` as an optional,
absent-by-default additive payload extension at `event_schema: 1` (never read
by `fold`), with Slice 1's compact `gate_read` payload shape amended by
proposed decision 0154:

| Contract | File | Consumers |
|---|---|---|
| Gate read provenance | `gate-read.v1.schema.json` | brokkr-core (`gate_read`), brokkr-runtime (`engine/gate_read.rs`), brokkr-view (`gate_reads.rs`) |

`gate-read/v1` publishes the optional `gate_read` object on `effect/requested`
for gate seats opting into delta return reads, recording `mode` (`full` or
`delta`), the closed whole-read `trigger` and optional `worktree_dirty` boolean
on `full`, `since_head`/`current_head`, bounded `changed_files` and
`changed_files_total`, and `standing_findings` `(site, id)` references on
`delta`. Absent on non-adopting runs.


### Gate read provenance v2 (decision 0109, Slice 2)

`gate-read.v2.schema.json` extends the optional `effect/requested` payload
at `event_schema: 1`. Every v1 record still reads. Whole reads can also
record `unkeyed_result`, `clean_prior`, `standing_security`,
`unplaceable_finding` or `outside_threshold`. A delta's optional
`carried_findings` lists each prior finding's key and its line in
`current_head`, when the engine could establish the locator. The engine
rebuilds the carry from those references and the prior settled verdict.
Only findings within the delta are offered for re-judgement in new
requests. The existing seat-record v7 `follow_ups` field holds the carry.
