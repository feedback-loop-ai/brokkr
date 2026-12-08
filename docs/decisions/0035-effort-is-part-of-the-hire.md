# 0035 — Effort is part of the hire: every model pin carries one, and the record carries it

Status: accepted (ruled 2026-09-03)
Date: 2026-09-03

Built: built

## Context

Decision 0031 ruled that the served model is evidence and that every
model seat is pinned. It closed the gap between the plan ("which model
did we ask for") and the report ("which model the provider says
answered"). It left two things open. The smaller one is that its word
"evidence" claimed more than a provider's self-report can carry, which
ruling 2 below refines. The larger one is that decision 0034 then froze
the seat record around that word without closing the gap underneath it:
the model name alone does not identify the worker.

A reasoning model is not one worker. `gpt-5.6-sol` at minimal effort
and `gpt-5.6-sol` at xhigh differ in latency, in price, and in what
they can finish — as different from each other as two models are. A
record that reports the name and withholds the effort reports half a
hire, and the half it withholds is the half that moves the bill.

This is not hypothetical, and the first instance is already in the
journal. Run `the-seat-record-is-a-contract-th-fab25c33` — the run that
built decision 0034's own contract — was served by `gpt-5.6-sol` at
**xhigh**. Its thread says so on every turn. Its seat record cannot say
so at all, because there is no field for it to say it in. The wager
compares seats by cost and outcome; two wager runs at different efforts
are not comparable, and nothing in the journal would tell a reader
which one they were reading.

What the three model harnesses report, measured on 2026-09-03 against
codex-cli 0.153.0, `claude -p --output-format stream-json`, a real dsh
seat session, and live calls to the dsh routes' own providers — rather
than assumed:

| Fact | codex | claude | dsh |
|---|---|---|---|
| input | `input_tokens` | `input_tokens` | `inputTokens` |
| output | `output_tokens` | `output_tokens` | `outputTokens` |
| cache read | `cached_input_tokens` | `cache_read_input_tokens` | `cacheReadTokens` |
| cache write | `cache_write_input_tokens`, **dropped by the fold** | `cache_creation_input_tokens` | **dropped** |
| reasoning | `reasoning_output_tokens`, per turn | `output_tokens_details.thinking_tokens`, **result only** | **dropped** |
| cost | none | `total_cost_usd` | none |
| **effort** | **transcript only** | **transcript only** | **nowhere** |

Read that table as three separate findings, because they need three
different remedies.

Neither codex nor claude puts effort on the stream its adapter folds.
Both record it in the transcript instead — codex as `turn_context.effort`
and `thread_settings_applied.reasoning_effort`, claude as a top-level
`effort` beside each assistant record, both written per turn, so effort
can change inside one seat. Decision 0032 already retains the locator
that reaches either file, so the fact is addressable today without a new
mechanism.

Dsh is different in kind, and the difference is not the harness's models
being simple. Its providers report *more* than codex does: a live call
to `deepseek-v4-flash` returns `completion_tokens_details.reasoning_tokens`,
`prompt_tokens_details.cached_tokens`, and DeepSeek's own
`prompt_cache_hit_tokens`/`prompt_cache_miss_tokens`; `qwen3.8-flash`
through Model Studio returns reasoning and cached counts too. The dsh
session record this seat wrote keeps `inputTokens`, `outputTokens` and
`cacheReadTokens`, and discards the rest before brokkr can see any of
it.

That narrowing is the profile's, not the harness's, and the distinction
decides who fixes it. Dsh is plugin-based: a profile is an ordered stack
of cordis plugin bundles, and the ecosystem already covers this ground —
`@deepseek-ai/dsh-session-telemetry` is a first-party seam for
"session-event capture, projection, redaction, and handoff to a
reporting backend", and community plugins such as
`@laoyuehanni/dsh-token-usage` persist per-request model token usage
from a live hook. The `headless` profile brokkr boots simply loads none
of them. So the thin dsh record is a profile brokkr controls, not a
limit dsh imposes, and widening it is a change to our own profile rather
than a request to somebody else's harness.

Effort on those same dsh lanes is a real control that nothing reports
back. `qwen3.8-flash` honours it exactly — `enable_thinking: false`
returns no reasoning tokens at all, and `thinking_budget: 32` returns
precisely 32. `deepseek-v4-flash` accepts `reasoning_effort` and
consistently acts on it, but not in the direction its name implies:
over four samples of one prompt, `high` spent 24, 14, 14 and 18
reasoning tokens while `low` spent 160, 56, 100 and 167 — a sevenfold
inversion, reproducible, and unexplained here on purpose, because this
decision records measurements rather than theories about them. Neither
provider echoes the effort back in its response, and neither does dsh.

That inversion is the sharpest argument in this document. An operator
reading `--effort high` on a deepseek lane would conclude the seat
thought harder; the meter says it thought roughly a seventh as hard. A
pin is a request, and on at least one live lane the request does not
mean what it says. Only a reported number settles it, which is why
ruling 4 is not a nicety beside ruling 5 but the check that makes ruling
5 auditable.

Three alternatives were weighed and rejected. Filling `effort` from the
pin repeats exactly the move decision 0031 refused for the model:
internally tidy, evidentially false, and silent when a thread changes
effort mid-run. Waiting for the harnesses to put effort on the streams
their adapters fold leaves the fact unrecorded for as long as that
takes, and the journal is append-only — the window cannot be repaired
afterwards. Amending v1 in place is not available at all: contracts are
frozen by construction, which is why ruling 7 adds a file rather than a
field.

The operator ruled in chat on 2026-09-03: "the information is
meaningless without effort", "if we have a model, we need effort as
well", and "we do version / SHA pinning, explicit model, effort,
reasoning — that is core to our ledger and modus operandi."

## Ruling — 2026-09-03, operator: accepted as proposed

Accepted the day it was proposed, without amendment. The seven rulings
and their enforcement bindings stand as written and are the commission
of the enactment slice, fired on acceptance. The finding the
consequences leave unruled — that the dsh `headless` profile loads no
plugin capturing what its providers return — stays unruled here; it
wants its own decision.

## Rulings

1. **Explicit over implicit is the ledger's rule, stated once.**
   Brokkr pins what it depends on and records what came back: release
   versions and their digests, bundle and recipe digests, the concrete
   model, and — by this decision — the effort configured for it and the
   reasoning it spent. A fact that decides an outcome or a price is
   named in the plan and carried in the record, whether the record
   holds it as claim, as configuration, or as meter. Nothing that moves
   a bill is left to a default.

   **Enforcement binding:** none of its own — this ruling is
   judgment-guidance, the general rule the specific bindings below
   implement. It supersedes nothing and is cited where an implicit
   default would otherwise be argued for.

2. **A served value is the provider's claim, not a proof — decision
   0031's word "evidence" is refined here.** No harness discloses
   quantization, hardware routing, or a substitution made at peak load,
   and the same model string comes back whichever of those happened.
   `model` is the best-attested name available and remains worth more
   than a pin, so 0031's rule stands untouched: a pin, an adapter
   default, or an abstract agent model is never written into it. What
   changes is only what the field may be claimed to be. It is testimony
   from the party being audited, and this ledger does not call testimony
   proof.

   What survives that scrutiny is not a name but a meter. Tokens, money
   and elapsed time are costly to fabricate and are what settle a
   dispute; a label is free to assert. Decision 0034 froze the meters
   the record already had, ruling 4 adds the one it lacked, and ruling 3
   records beside it the configuration that meter audits. That is why
   they are load-bearing here rather than decorative.

   **Enforcement binding:** no code changes for this ruling, and no
   mechanism can refuse a violation of it: it is judgment-guidance. It
   governs how the `model` field is described in
   `docs/guides/driver-authoring.md` and in every readout that labels
   it, and it is the ruling cited when a future decision is tempted to
   treat a provider's self-report as settled fact.

3. **The record carries the configured effort, labelled as
   configuration.** A new `contracts/seat-record.v2.schema.json` adds
   `effort` to the per-turn checkpoint, the finishing checkpoint and the
   successful result. There is no served effort anywhere to carry
   instead: what codex writes as `turn_context.effort`, and claude
   beside each assistant record, is each harness echoing its own
   setting, not a measurement of what the model did. The field is
   therefore a configured fact, named as one and never dressed as a
   report — the way decision 0031 ruling 3 labels a selected model a
   selection.

   It is read from the harness's own echo where one exists, through the
   decision 0032 locator, because that echo is the effective value after
   every profile and plugin layer has applied — strictly better than
   reading back our own bundle, which is the move 0031 refused. Each
   writes it per turn, so either may change mid-thread. Dsh reports
   `not reported`: its lanes carry a real effort control, but neither
   the harness nor the providers behind it echo any value at all, so
   there is nothing to read — an absence the operator ruled on
   2026-09-03 after those lanes were measured, not one assumed from a
   thin record. Exec reports `not applicable`. The two sentinels are
   decision 0031's, reused rather than reinvented, and the distinction
   between them is exactly the one dsh makes visible: a control that
   exists but goes unreported is not a control that does not exist.

   A configured effort is worth recording and is not worth trusting.
   `deepseek-v4-flash` is the lane that proves it, spending roughly a
   seventh as much reasoning at `high` as at `low`: the configuration
   said one thing and the meter said another, and only the meter could
   say so.

   **Enforcement binding:** the built-in folds in
   `brokkr-protocol::adapters`, driver conformance, the `brokkr-store`
   validator, and the shared `brokkr-view` derivation.

4. **The record carries the reasoning it paid for.** v2 adds
   `reasoning_output_tokens`, a reported subset of `output_tokens` in
   the way `cache_read_tokens` is a subset of `input_tokens`, and is
   never added to a total a second time. The three harnesses report it
   at different granularities and the field admits all three without
   inventing the others: codex reports it per turn, claude only in its
   result, and a dsh lane's providers report it per call though the
   profile discards it. Where a harness reports no per-turn figure the
   turn's value is absent, never zero and never back-filled from the
   run total. The codex fold additionally maps the
   `cache_write_input_tokens` it already receives onto the
   `cache_write_tokens` v1 defines and no codex record fills today.

   **Enforcement binding:** the codex fold and its conformance shim;
   the view sums exactly as documented in
   `docs/guides/driver-authoring.md`.

5. **Every model pin carries an effort pin.** Where decision 0031
   ruling 2 requires a concrete `--model`, an effort-bearing driver
   also requires a concrete effort. In the agent library (decision
   0016) an agent's `models` chain gains a companion effort per
   candidate, so a charter names the effort it hires exactly as it
   names the model. Exec and effortless harnesses need no pin.

   **Enforcement binding:** bundle compilation scans the fully composed
   seat tree, reports every unpinned seat/member/step in one refusal
   alongside the existing model refusal, and gives the repair.
   `brokkr doctor --bundle` exposes the same refusal.

6. **The pin and the effective configuration remain separate facts,**
   as decision 0031 ruling 3 separates the selected model from the
   served one. The pin is what a bundle asked for; `effort` is what the
   harness echoes as the value applied, after every layer. Both are
   configuration — neither is a measurement of what the model did, and
   ruling 4's reasoning count is the only figure in the record that is.
   Existing journal rows are not rewritten and their absence stays
   visibly absent.

   **Enforcement binding:** the view carries the pin and the applied
   effort as separate cells, labels both as configuration, and derives
   old-journal absence without fallback.

7. **v1 is not edited.** Contracts are frozen: v2 is a new file beside
   v1, and v1 remains the contract for every record already written
   under it. Records are validated against the version their run's
   engine wrote.

   **Enforcement binding:** `crates/brokkr-runtime/tests/frozen_contracts.rs`
   and the `contracts/README.md` table.

## Consequences

A reader of a seat record can tell who was hired and, as far as its
harness reports, what the work cost: the model claimed, the effort
configured for it, the reasoning actually spent, and the money. The
first is a claim and the second a configuration; the last two are
meters, and the record now says which is which. The wager becomes a
comparison between stated hires rather than between names that say
nothing about the effort behind them.

Bundle and recipe digests move where effort pins are added, and
descendants whose base changed move with them. Frozen evaluator
fixtures and historical journals do not.

The wire protocol does not change: `effort` and
`reasoning_output_tokens` are additive payload facts under
`forge-driver/v1`, like `model` before them.

One finding here is left deliberately unruled. A dsh seat's record will
stay thinner than a codex or claude seat's even after v2, because the
`headless` profile loads no plugin that captures what its providers
return. That is a profile change of ours — dsh already ships the seam
and the ecosystem already ships the plugins — and it is a different
question from what this contract admits. Naming it is not fixing it: it
wants its own ruling, and this decision deliberately declines to make
that ruling here.

The cost of this ruling arriving late is one version. Decision 0034's
v1 was frozen on 2026-09-03 knowing effort was missing, because the
operator ruled that the seat's work should land as it was built rather
than be amended in flight. Every record written between that merge and
v2's landing names a model without its effort, and cannot be repaired
afterwards — the journal is append-only. That window is the reason this
decision is worth its own number rather than a footnote.

## Addendum — 2026-09-05, the operator's ruling: the effort reaches dsh

Ruling 3 recorded dsh's lanes as `not reported` on the strength of a
measurement: neither the harness nor the providers behind it echoed a
level, and the one place a level could be imposed was a profile row
this decision left unruled. On 2026-09-05 the operator ruled in chat
that the pin should reach dsh, and the seam was measured the same day
on 0.1.2-rc.1 before anything was written:

- **The composition row cannot carry it.** `agent-default-model`, the
  row the seat overlay already writes to pin provider and model, keeps
  `reasoningEffort` out of its config by that package's own design: a
  selection that clears a level must stay cleared rather than
  re-inherit one. A `reasoningEffort` written into that row was
  ignored without a word (a headless turn ran; its header carried the
  route's default).
- **The settings layer does carry it, per document.** The same package
  reads its `agent-default-model` *settings* section as a complete
  selection — provider, model, `reasoningEffort` — that wins over the
  composition entry, and `@deepseek-ai/dsh-settings-file`'s whole
  config is the document's `path`. A settings document naming the
  pinned model with `reasoningEffort: low`, pointed at by an overlay
  row replacing `settings`, put `"reasoningEffort":"low"` on the wire
  over a route whose own `reasoning:` said `xhigh`.
- **The harness echoes it.** dsh's `request/header` event carries the
  applied level in `data.header.config.reasoningEffort` — the value
  after every profile, plugin and settings layer, which is exactly the
  echo ruling 3 asks a fold to read and dsh was recorded as lacking.

**Rulings.** The dsh driver forwards a seat's `--effort` by writing a
settings document of the seat's own — the pinned selection restated
whole, with the level on it — and pointing the `settings` row at it in
the same overlay that pins the model; a real dsh reads a level from
that layer and from nowhere else. An effort pinned with no model beside
it is refused at spawn, not dropped: the driver does not read the
profile's default back to invent a selection. The fold reads the level
from the request header, never from the pin, and the rows written
before the first header say `not reported`, which is now what that
sentinel means on a dsh row. The seat reads no operator settings
document while it runs, and that is the point of the design rather
than a cost of it: a seat's level is the seat's.

**Enforcement binding:** `invoke_dsh_with`, `dsh_seat_overlay_in`,
`dsh_effort_settings_in`, `dsh_settings_row` and the `request/header`
arm of `fold_dsh_event` in `brokkr-protocol::adapters`; their unit
tests; driver conformance, whose dsh shim reads the level off the
document the overlay names and fails on an `--effort` in its argv.
Ruling 3's text above is left as written, since it was true when
written; this addendum is what a dsh row means from here.

## Addendum — 2026-09-08, proposed: a custom dsh route states its levels

The addendum above carried the research lane's `--effort high` to dsh
for the first time, and the first sweep that reached the wire with it
(workflow run 34115364530, 2026-09-07, Research issue #234) died in one
second: `UNSUPPORTED_REASONING_EFFORT: provider "dashscope" model
"qwen3.8-max" does not support reasoning effort "high"`. Measured on
0.1.2-rc.1 and re-measured on 0.1.3-alpha.2, identically:

- **A custom entry without levels has none.** dsh resolves a custom
  provider's model entry that declares no `reasoningEfforts` against
  its installed catalog under the same provider key. No catalog ships
  for `dashscope`, so the entry materialised as a non-reasoning model
  and every effort was refused, not only `high`.
- **`high` is not a level this model has.** dsh's bundled Qwen catalog
  lists Qwen3.8-Max with `low`, `medium` and `xhigh`; `high` and `max`
  are pinned unsupported. The ruled level could never have been sent.

**Rulings.** A custom dsh route states its model's `reasoningEfforts`
on the entry, each declared level carrying its wire value and every
undeclared level staying refused; the research lane's overlay states
`low`, `medium` and `xhigh` for `qwen3.8-max`, the levels dsh's own
catalog lists. The lane pins `xhigh`, the nearest declared level to
the `high` of decision 0044 ruling 5's hire; the level is the
operator's to change, and a change moves the recipe's witness digest.
Evidence, 2026-09-08, the operator's session: a one-turn driver call
with `--effort xhigh` and the patched overlay passed dsh's validation
and echoed `xhigh` on the request header, then failed on the provider
with `QUOTA: 429 insufficient_quota` — the token-plan weekly quota is
spent until 2026-09-12 14:37 UTC, so the weekly workflow cannot succeed
before that reset regardless of this fix.

**Enforcement binding:** `recipes/research-dsh/drivers/research-web.yml`
and `recipes/research-dsh/bundle.json`, held by the
`recipes/research-dsh` row of
`crates/brokkr-runtime/tests/witness_digests.rs`.
## Addendum — 2026-09-11, accepted: effort capability is per provider route, and a route that refuses every level is effortless

Status: accepted (operator ruled in chat, 2026-09-11 — "ok, approved"). Drafted from wager evidence; binds from this ruling.

### Context

The 09-05 addendum assumed every dsh route takes a level: the driver
forwards a seat's `--effort` unconditionally, and the fold reads the
echo. Measured 2026-09-11 on dsh 0.1.5-rc.1, one route refuses all of
them. `spark/qwen3.8-flash` (DGX Spark, SGLang, alive — `/v1/models`
lists it) fails at spawn with
`UNSUPPORTED_REASONING_EFFORT: provider "spark" model "qwen3.8-flash"
does not support reasoning effort "low"`, and again with `"none"`
(runs `task-framing-doctor-warns-when-a-088cb62b` and
`...-b2b4fdc4`: implement failed 2/2 attempts, zero turns, zero spend).
The lane is reachable, declared in the profile, and served — it simply
has no effort control the wire will carry.

The mirror case is Muse, and it confirms the axis is the provider's,
not the seat's: the profile states Muse always reasons, `none` is
refused, `off` deliberately absent. Spark is the opposite end of the
same axis: every level refused. Between them sit the ordinary routes,
which take levels. Effort support is therefore a fact about a route at
a dsh version — measured, driftable (0.1.2 accepted what 0.1.5
refuses, or the reverse next release), and exactly the kind of fact
this tree keeps in adapter data rather than in code.

Requiring a pin where no pin can mean anything would be the move
ruling 1 refuses: a fiction in the plan, ignored on the wire, recorded
as configuration. The 09-05 addendum's mechanism is kept for every
route that takes a level; this addendum names the route that takes
none.

### Rulings

1. **Effort capability is declared per provider route, in adapter
   data.** `adapters/dsh.json` gains the list of routes measured as
   refusing every reasoning level, each entry carrying the dsh version
   measured and the run that measured it — `spark` as the first entry,
   with 0.1.5-rc.1 and the two runs above. Adding or removing a
   provider or a route's standing is a file edit, not a release, as
   provider adapters already are.
2. **Ruling 5 is amended for effortless routes only.** A seat whose
   concrete lane resolves to a listed route needs no `--effort` pin;
   compilation accepts the model-only seat. Every other model seat
   still requires both pins, refused exactly as today. Effortlessness
   is a property of the route, never of the seat: a bare id keeps the
   standing of the adapter default it resolves to.
3. **The driver sends no level where none exists.** For an effortless
   route the driver writes no `reasoningEffort` — no settings key, no
   fallback value, no silent `low`. The fold keeps reading the header
   and never the pin, so there is nothing for it to misread; what the
   header does not carry, the record does not claim.
4. **The record carries `not applicable` on those seats.** Ruling 3's
   own distinction decides it: `not reported` is a control that exists
   but goes unreported; a control the provider refuses at every level
   does not exist, which is the `exec` sentinel, reused rather than
   reinvented.
5. **Standing is re-measured, never assumed.** When a dsh version
   accepts effort on a listed route — a headless turn with the level
   echoed in the request header, journaled — removing the entry
   re-arms the pin requirement: bundles still pinning model-only then
   fail compile. That refusal is intended, digests move with it, and
   old journals keep their absence visibly absent.

### Enforcement binding

`effortless_routes` in `adapters/dsh.json` with its loader (`agents`
`Adapter`, `load.rs` route-grammar parsing, absent-is-empty);
`enforce_model_pins` (the ruling-5 exemption, route-resolved through
the seat's own adapter, with the answering digest witnessed into the
manifest beside decision 0021's); the agent candidate resolver (the
same exemption for abstract hires); `invoke_dsh_with` (a seat arriving
with no `--effort` pin seeds `not applicable`, which a header level —
never present on an effortless route — would overwrite, and says so
from `harness-started`); their unit tests; driver conformance (a spark
seat with no `--effort` spawns and records `not applicable`; a `spark`
seat WITH one keeps failing closed at the provider, never silently).
`dsh_effort_settings_in` is untouched: with no pin there is no
document to write, which is the existing `(model, None)` arm.

### Consequences

The `spark-flash` alias becomes drivable: `wager-spark-flash`
recompiles model-only and its digest moves, descendants with it. No
other seat changes standing — Muse still requires its level, ordinary
routes behave exactly as the 09-05 addendum says. Ruling 5's text
above is left as written, since it was true when written; this
addendum governs effortless routes from its ruling. Tracked as
[brokkr#263](https://github.com/feedback-loop-ai/brokkr/issues/263);
the wager runs above are its evidence.

### Operational evidence (2026-09-12, recorded, not ruled)

Enacted and measured the same night. A spark seat on the fixed
binary spawns, works, and reads `not applicable` from
`harness-started` (run `task-framing-doctor-warns-when-a-05b3e343`);
an earlier full spark implement delivered the doctor-routes task as
commit `a72d31a` (769 lines, diff and journal exported, tree reset
after). Two measurements for the ledger-minded:

- **Metering is absent on these dsh lanes.** Deepseek, muse and
  spark implements report no usage into the record — against the
  2026-09-05 verification that the contributor route meters. The
  opus-5/low reference on the same task reported $2.82 over 61 turns
  (3.51M cached input tokens). A wager that prices dsh arms is
  pricing the incumbent only until the profile seam from this
  decision's consequences lands.
- **Local qwen is slow.** The validation implement died twice on the
  90-minute attempt deadline; the one full implement took ~1.5h wall.
  Spark suits patient batch work, not interactive loops — hire it
  where elapsed time is cheap and the meter is zero.

Enactment erratum, kept here rather than silently fixed: the
finishing record does not read the seed through the boundary clamp —
the clamp's alphabet has no space and the sentinel does — so
`applied_harness_effort` matches the source-literal seed before
clamping anything else. Harness-written values cross the clamp
exactly as before.

## Addendum — 2026-10-17, proposed: on dsh 0.2 the level rides the composition row

Status: proposed (the operator accepts at PR time). Drafted from the
controller's measurements in
[brokkr#728](https://github.com/feedback-loop-ai/brokkr/issues/728).

### Context

DeepSeek-V4.1-Flash-1017 serves as `deepseek-flash`, the id the `flash`
alias already names, and dsh 0.2.1-rc.2 (npm `next`, 2026-10-17) is the
release that supports it. The controller measured the following on
2026-10-17, on an isolated 0.2.1-rc.2 install with its own `DSH_HOME`,
driven by a release build of main `ddffa2aa` through `brokkr driver
dsh`:

- **The settings channel is gone.** On 0.2 the `settings` row is
  `@deepseek-ai/dsh-settings`, which has no configuration fields, so
  the overlay's `settings.path` row points at nothing. The 2026-09-05
  addendum's channel no longer carries a level.
- **The composition row carries it.** `@deepseek-ai/dsh-agent-default-model`
  reads `reasoningEffort` as a live composition field on 0.2. In 0.1
  that field was kept out of the row on purpose.
- **A dropped pin is replaced by the adapter's default, and says so.**
  A seat pinned `--effort low` on `deepseek-flash` sent the header
  `{"config":{"provider":"deepseek-official","model":"deepseek-flash","maxTokens":256000,"reasoningEffort":"high"},"adapterDefaults":{"reasoningEffort":true,"maxTokens":true}}`.
  Main's fold read `config.reasoningEffort` alone and recorded
  `effort: high` on every seat-turn checkpoint and on the result. On a
  custom route (`dashscope/glm-5.3 --effort high`) no effort reached the
  wire at all.
- **Both channels together work on both releases.** With
  `reasoningEffort` on the overlay's `agent-default-model` row, 0.2.1
  sent the pinned level with `adapterDefaults` `{"maxTokens":true}`:
  `low`, `high` and `max` on `deepseek-flash`, `high` on
  `deepseek-v4-pro`, `low` on `meta-contributor`. 0.1.5-rc.1 ignored the
  row key without a word, as this decision's 2026-09-05 addendum
  measured, and kept reading the settings document.
- **The research route needs a compat flag.** pi-ai 1.0.2+ in dsh 0.2
  sends a `developer`-role message to a reasoning model, and Model
  Studio refuses it: `INVALID_REQUEST: 400 … developer is not one of
  ['system', 'assistant', 'user', 'tool', 'function']`. With
  `compat.supportsDeveloperRole: false` beside `thinkingFormat:
  deepseek`, `qwen3.8-max` answered at `xhigh` and at `low`.

### Rulings

1. **Both channels.** The dsh driver writes a seat's pinned level on
   the overlay's `agent-default-model` row, where 0.2 reads it, and in
   the seat's settings document, where 0.1 reads it. Both carry the
   same scalar, clamped by `effort_token` and single-quoted. An effort
   with no model beside it is still refused at spawn.
2. **An adapter-defaulted level is never the seat's.** When a
   `request/header` says `adapterDefaults.reasoningEffort: true`, the
   fold leaves the seat's effort as it stood: `not reported` for a
   pinned seat, the `not applicable` seed for a pin-less one. A header
   the fold cannot read records no level.
3. **The research route states `supportsDeveloperRole: false`.**
   `recipes/research-dsh/drivers/research-web.yml` carries it under the
   `dashscope` provider's `compat:`, and the weekly sweep installs
   `@deepseek-ai/dsh@0.2.1-rc.2`.

### Recorded, not ruled: the level vocabulary

DeepSeek's levels on 0.2.1 are `off`, `low`, `high` and `max`. `medium`
and `xhigh` refuse loudly: `UNSUPPORTED_REASONING_EFFORT: provider
"deepseek-official" model "deepseek-flash" does not support reasoning
effort "medium"`. The adapter's vocabulary is `low`, `medium`, `high`
and `xhigh`. Every live pin today is `flash` at `high`, which both
vocabularies name. Which vocabulary the adapter states is the
operator's next ruling.

### Enforcement binding

`dsh_effort::pinned_level`, `dsh_effort::model_row` and
`dsh_effort::applied_level` in `brokkr-protocol::adapters`, reached from
`dsh_seat_overlay_in`, `dsh_effort_settings_in` and the `request/header`
arm of `fold_dsh_event`. Their tests in `adapters/dsh_effort_tests.rs`:
`a_pinned_level_rides_the_model_row_and_the_settings_document`,
`a_header_whose_adapter_defaulted_the_level_leaves_the_seat_effort_standing`,
`a_header_that_applied_the_pin_is_the_seat_effort_on_either_release` and
`a_header_the_reader_cannot_read_records_no_level`. Driver conformance,
whose dsh shims read the level from the overlay's `agent-default-model`
row and from the document the `settings` row names, and fail when the
two disagree. The `recipes/research-dsh` row of
`crates/brokkr-runtime/tests/witnesses.json` holds ruling 3. The
2026-09-05 addendum's text above is left as written, since it was true
when written. On dsh 0.2 this addendum is what a dsh row means.

## Addendum — 2026-12-05, operator ruled: seat-record v9 cache-write tiers and per-model accounting

Addendum status: accepted (operator, 2026-12-06)

### Context

Claude Code separates cache creation into 5-minute (`ephemeral_5m_input_tokens`)
and 1-hour (`ephemeral_1h_input_tokens`) billing tiers and reports per-model
breakdowns (`modelUsage`) when subagents run on secondary models beside the
primary model. On `--resume`, Claude Code reports cumulative session
`total_cost_usd` and `modelUsage` across visits and persists its pre-launch
baseline in transcript `cost-state` records.

### Rulings

1. **`seat-record/v9` (`contracts/seat-record.v9.schema.json`).** Adds optional
   accounting properties beside `seat-record/v8` (whose bytes remain frozen),
   dispatched for the `0.17` engine line and later (`V9_ENGINE = (0, 17, 0)`,
   keeping workspace `Cargo.toml` on `0.17.0` per operator ruling `2026-12-06`).
   Built-in `v0.17.0` drivers emit Rust `u64` integers and validate under `v9`.
   Under `V9_ENGINE = (0, 17, 0)`, `v9` deliberately refuses JSON float-encoded
   integer counts (such as `output_tokens: 5.0`) on every `0.17`+ record —
   including hypothetical tagged `v0.17.0` custom `exec`-script records carrying
   float-encoded counts that the non-strict `v8` fence previously admitted (and
   `brokkr-core`'s `as_u64()` reader already ignored). Pre-`0.17` engine lines
   (`< 0.17.0`) remain dispatched to `v1..v8` with legacy non-strict validation
   unchanged.
2. **Cache-write tier subsets.** Optional `cache_write_5m_tokens` and
   `cache_write_1h_tokens` (`positive_count`, absent when zero) never appear
   without `cache_write_tokens` and satisfy
   `cache_write_5m_tokens + cache_write_1h_tokens <= cache_write_tokens`.
   Violations are refused at the `v9` validation fence and dropped fail-closed
   by folding readers.
3. **Bounded per-model `model_usage` and fail-closed `--resume` delta.**
   Optional `model_usage` maps 1..=16 valid `$defs/model` keys to positive token
   counters and non-negative finite `cost_usd`. Resumed Claude launches subtract
   the newest valid pre-launch `cost-state` baseline once across queued `result`
   rows: when the baseline is absent, corrupt, ambiguous, or regressed, or when
   cumulative `total_cost_usd` regresses, both `total_cost_usd` and
   `model_usage` are omitted fail-closed; when `hasUnknownModelCost` is not
   absent/`false` and an unlisted model appears (or when `modelUsage` regresses
   while `total_cost_usd` stays independently reconciled against `totalCostUSD`),
   `model_usage` is omitted fail-closed while the independently verified
   `total_cost_usd` delta is retained.
4. **Strict `u64` count decoding on `v9` (operator ruling `2026-12-06`).**
   Every integer count field of a `v9` seat record (`input_tokens`,
   `output_tokens`, `cache_read_tokens`, `cache_write_tokens`,
   `cache_write_5m_tokens`, `cache_write_1h_tokens`, `reasoning_output_tokens`,
   `turn`, `num_turns`, `inner_checkpoints`, and every `model_usage.*` count)
   must decode as `u64`; JSON float-encoded integers (`1.0`, `5.0`, `10.0`) are
   deliberately refused on every `0.17`+ record — including hypothetical tagged
   `v0.17.0` custom `exec`-script records carrying float-encoded counts — while
   pre-`0.17` engine lines remain on `v1..v8` with legacy non-strict validation
   unchanged.

### Enforcement binding

`SeatRecordVersion::V9` and strict `u64_count` validation in
`brokkr-store::seat_record::validation`, Claude stream folding in
`brokkr-drivers::adapters::claude_fold`, per-attempt/per-member accounting and
settled cache-tier metering in `brokkr-core::seat::{costs, meter}`, and
`docs/guides/versioning.md`'s lifecycle table.
