# 0136 — Composable recipes: crews bound at launch, chains, junctions, and deploy targets

Status: proposed
Date: 2026-12-03

Built: partial (#1336) — Slice 1 (crews bound at launch: typed crew schema and library loader, `--crew` and `--seat` flags, typed-tree resolution over agent/seat structures, manifest digest pinning, `resume` pin verification and drift refusal, queue support, and run listing / run view crew visibility), Slice 2 (recipe outlines with typed `needs`/`endings`, ordered multi-stage `stages` chains, compile-time inter-stage outline verification, hierarchical chain-in-chain flattening, per-stage crew bindings and namespaced top-level `--crew`/`--seat` overrides, protected-phase enforcement on every stage, `manifest["chain"]` pinning and `resume` drift refusal, and `RunView` / `brokkr runs inspect` chain metadata), and Slice 3 (closed-table `junction` / `on_ending` inter-stage routing, strict DAG and reachability verification, total ending coverage, eager per-arm crew compilation and diamond specialization, topological must-analysis outline derivation, deterministic `transition/decided` `inputs["junction"]` recording, `manifest["chain"]` junction pinning and `resume` drift refusal, and `RunView` / `brokkr runs inspect` junction visibility) are built; Slice 4 (deploy targets and vested authority) remains unbuilt

## Context

Decision 0017 gave recipes single-inheritance `extends`, and #360 added
one-level agent overlays (`agents/gpt-flash-*.json`) so model substitutions
stopped copying full charters. Even so, running the same delivery strategy
under a different crew of models — for example, running `panel-review` with a
fast model crew versus a frontier crew — still forces operators to maintain
parallel recipe overlays and fleets of `agents/<profile>-*.json` wrapper files
that differ only in `models`, `efforts`, and `limits`.

Beyond crew substitution, larger deliveries compose multiple recipes in
sequence, route between stages on typed outcomes, and target explicit
deployment environments (#1336). Doing any of those dynamically at run time
would break Brokkr's core pinning guarantee (decision 0017 ruling 3): a run
must never discover an unverified recipe, crew, target, or route mid-flight.

## Rulings

1. **Lazy until launch, eager from launch on.** Recipes stay pure reusable
   strategies, and agent definitions stay pure reusable roles and charters,
   until launch time. At launch — before any journal row is written or any
   seat spawns — every recipe, crew, deploy target, and reachable route is
   resolved, validated, and pinned by digest into one flat compiled bundle
   (preserving decision 0017 ruling 3). A binding never weakens any recipe
   invariant: protected review phases (decision 0005), model-pinning refusals
   (decision 0031), gate/judge eligibility and trust tiers (decision 0021),
   provisional-model office law (decision 0075 ruling 5), secret bindings and
   egress rules (decisions 0012 and 0036), boxed hands and boundary rules
   (decisions 0043 and 0046), and capability authority (decision 0065) all
   run on the fully resolved bundle.

2. **Four-slice delivery order (operator-ruled).** #1336 lands in four
   ordered slices:
   - **Slice 1 — Crews bound at launch** (built here): named crew files and
     per-seat CLI overrides bound onto a recipe at compile/launch time,
     pinned in the manifest, enforced on `resume`, carried through the queue,
     and surfaced in run listings and run views.
   - **Slice 2 — Recipe outlines and chains** (built here): typed recipe
     outlines (`needs` and `endings`) and ordered multi-stage chains
     (`stages`) verified and flattened into one pinned bundle before launch.
   - **Slice 3 — Junctions** (built here): closed-table routing between stages
     (`junction.on_ending`) where a junction arm may route to another stage
     (optionally overriding that stage's crew) or to a chain terminal ending,
     with every reachable arm validated, compiled, and pinned before launch
     (deploy-target keys remain closed until Slice 4).
   - **Slice 4 — Deploy targets and vested authority** (unbuilt): typed
     deploy-target bindings and vested authority checks pinned before launch
     so no target privilege is discovered dynamically.

3. **Crew grammar, library location, and fail-closed parsing (Slice 1).**
   - Named crew files live under `<library>/crews/<name>.json` — that is,
     `.brokkr/crews/<name>.json` in an adopter folder workspace or
     `<workspace>/crews/<name>.json` in a recipe library workspace (decision
     0083), sibling to `agents/` and `adapters/`.
   - `--crew <NAME_OR_PATH>` resolves an explicit filesystem path when the
     argument contains a path separator (`/` or `\`), starts with `.`, or
     ends with `.json`; otherwise it validates `<name>` against
     `NAME_GRAMMAR` (`^[a-z][a-z0-9-]*$`) and loads `<crews_dir>/<name>.json`.
   - A crew JSON file is parsed strictly (`parse_strict` rejecting duplicate
     keys) with `deny_unknown_fields`: optional `name` (validated against
     `NAME_GRAMMAR` when present, and must match the filename stem when
     loaded by library name; when omitted on an explicit path, the crew label
     falls back to the trimmed UTF-8 filename stem provided it is non-empty
     and free of control characters), optional `description`, and required
     non-empty `seats` mapping seat/site address to a `CrewSeatSpec`.
   - Per-seat CLI overrides use repeatable `--seat <SEAT>=<SPEC>`, accepting
     a bare valid agent name (`implement=fast-implementer`), comma-separated
     key-value pairs (`agent=...`, `models=a+b` or `model=a`,
     `efforts=a:high+b:medium` or `effort=high`, `max_attempts=N`,
     `timeout_seconds=N`), or a strict JSON object (`implement={"models":["flash"],"efforts":{"flash":"high"}}`).
   - Unknown keys, unknown seat/site names, malformed specs, empty bindings
     (`{}`), missing crew files, duplicate JSON keys, and duplicate `--seat`
     flags for the same target refuse fail-closed before any run starts.

4. **What a crew binding may specify and which seats may be bound (Slice 1).**
   - Each `CrewSeatSpec` specifies at least one of:
     - `agent`: swap the target seat/site to a named library agent;
     - `models` and/or `efforts`: bind a model preference chain and effort
       map onto the seat's existing base agent and charter (or onto the
       swapped `agent` if both are present), retiring cloned
       `agents/<profile>-*.json` wrappers;
     - `limits`: override `max_attempts` and/or `timeout_seconds` on a
       top-level seat.
   - When `models` is provided, it replaces the base agent's `models` chain
     and `efforts` replaces the base agent's `efforts` (absent means no
     efforts, refusing cleanly if an adapter requires one); when only
     `efforts` is provided, every effort key must appear in the base agent's
     `models` chain (and a bare `effort=<level>` CLI shorthand applies to
     every model in the effective chain).
   - Every declared seat or addressable site in the recipe (`<seat>`,
     `<seat>:<member>`, `<seat>:<step>`, `<seat>:<step>:<member>`,
     `<seat>:<case>`) may be bound. Binding `models`/`efforts` without
     `agent` onto an inline (non-agent) site is refused; binding `limits`
     onto a panel member, sequence step, or select case is refused; binding
     `agent`/`models`/`efforts` onto a container seat (`panel`, `sequence`,
     `select`) instead of its addressable member/step/case is refused. Every
     protected-phase, gate/judge, model-pin, trust-tier, provisional-tier,
     hands, boundary, and capability check runs on the resolved seat and can
     never be bypassed.

5. **Composition with `extends` and explicit override precedence (Slice 1).**
   Precedence is strictly linear with no implicit field-by-field recursive
   merge surprises:

       base recipe  <  extends chain  <  --crew file  <  --seat CLI flags

   When a `--seat` CLI flag targets the same site address as an entry in
   `--crew`, the `--seat` binding replaces the `--crew` binding for that
   site wholesale, and its recorded origin is `"cli"`.

6. **Typed-tree compilation (`#349` alignment, Slice 1).**
   Crew bindings are applied over typed `Agent`, `SiteCompiler`, and `Seat`
   structures in `brokkr-runtime` (applying overlays onto a private clone of
   the resolved `Agent` beside site-level `tools` narrowing, and validating
   matched/unmatched sites after seat compilation) rather than adding new
   raw `serde_json::Value` tree walks in `bundle/compose.rs`.

7. **Manifest pinning, `resume` drift refusal, queue support, and run visibility (Slice 1).**
   - The crew-bound recipe compiles into one flat bundle whose
     `manifest_digest()` pins the run. When any crew or `--seat` binding is
     active, `bundle.manifest["crew"]` records `base_recipe_digest` (the
     base recipe's structural digest independent of crew bindings), the crew
     `name` and `source` (`kind`: `"library"` or `"path"`, `reference`,
     `sha256` of raw file bytes) when loaded from a crew file, and the
     sorted `bindings` map recording each resolved binding and its `origin`
     (`"crew"` or `"cli"`).
   - Unbound bundles omit `manifest["crew"]` completely so existing
     manifests and digests remain byte-identical and `run-manifest/v14`
     valid. Under decision 0082 ruling 1, a new `run-manifest.v15.schema.json`
     contract file is not minted while this decision is `proposed`; it will
     be minted beside `v14` once the operator accepts this decision.
   - `brokkr resume` compiles with the supplied `--crew` and `--seat` flags
     against the pinned manifest and refuses any crew drift (missing crew,
     added crew, changed bindings, different origin, or edited crew file on
     disk) via `EngineError::ManifestMismatch` naming the crew difference.
   - `QueuedLaunch` carries an optional `crew` request (omitted when absent,
     keeping existing `queued-launch/v1` payloads byte-identical) with
     explicit crew file paths anchored to the workspace, and queue admission
     compiles with the crew so provider/route/box measurements reflect the
     bound seats.
   - One pure derivation in `brokkr-core::crew` produces the crew summary
     label and structured view carried through `brokkr-store`
     (`run_summary.crew`, bounded to `CREW_BYTES = 128` bytes at a UTF-8
     character boundary by `CrewLabel`), `brokkr-view` (`RunRow.crew`,
     `Summary.crew`, `RunView.crew`), and `brokkr-cli` (`brokkr runs` and
     `brokkr runs inspect`), clearly distinguishing two runs of the same
     recipe under different crews while leaving unbound run outputs unchanged.
   - `run_summary` carries `crew TEXT` beside its nullable stamp column
     `crew_folded_seq INTEGER`, written in the same statement as `folded_seq`,
     covered by `run_summary_realm` and `columns::stale`, and guarded by the
     `run_summary_crew` trigger (matching decisions 0102 and 0108). A writer
     from before the crew columns omits `crew_folded_seq`, so the trigger (or
     a read-only `lane` check after an upsert or dropped trigger) sends the
     row behind and the next writable open refolds it. Every existing summary
     table that lacks `crew` or `crew_folded_seq` falls back to whole reads
     (`Pages::Kept`, which still carries `RunRow.crew`) on read-only open and
     is dropped, remade, and refolded at the first writable open;
     `DATABASE_SCHEMA` does not move.

8. **Recipe outlines (`outline`, Slice 2).**
   - Any recipe — standalone or composed chain — may declare a top-level
     `outline` object (`deny_unknown_fields`, non-empty when present):
     - `needs`: ordered, deduplicated list of typed requirement/artifact
       identifiers (`^[a-z][a-z0-9._-]*$`) required before the recipe starts.
     - `endings`: map from terminal phase name to `{ "outputs": [...] }`
       (deduplicated typed output/artifact identifiers produced on that
       ending).
   - Every ending declared in `outline.endings` must be a terminal phase of
     the recipe's compiled phase machine; when `outline.endings` is non-empty,
     every non-`stop` terminal phase must be accounted for in `outline.endings`.
   - A standalone recipe that omits `outline` keeps its manifest and digest
     byte-identical and presents an implicit outline with empty `needs` and
     empty `outputs` on each of its machine's terminals.
   - A composed chain exposes the exact same `RecipeOutline` interface as a
     standalone recipe, enabling hierarchical (chain-in-chain) composition.
     When a chain declares an explicit `outline`, its `needs` must cover its
     first stage's `needs`, its `endings` must match its flattened machine's
     terminals, and every declared ending output must actually be produced
     along the stage path reaching that ending. When a chain omits `outline`,
     its effective outline is derived from its first stage's `needs` and the
     outputs accumulated along the stage path to each terminal ending (the union
     of every predecessor stage's `continue_on` ending outputs plus the
     terminating stage's own ending outputs, so an outer chain or caller sees
     every artifact produced along the path).

9. **Ordered chains (`stages`) and eager flattening (Slice 2).**
   - An ordered chain recipe declares `name`, optional `description`, `cost`,
     and `outline`, and `stages` (at least two stages) in `bundle.json`,
     parsed strictly (`parse_strict`, `deny_unknown_fields`); mixing `stages`
     with `policy`, `seats`, or `extends` is refused fail-closed.
   - Each stage entry is `{ "id", "recipe", "crew"?, "continue_on"? }`:
     - `id` matches `NAME_GRAMMAR` (`^[a-z][a-z0-9-]*$`) and is unique within
       the chain;
     - `recipe` resolves from the recipe library under the same shelf and
       containment rules as `extends`, refusing missing recipes, escapes
       outside the library, cycles, and nesting deeper than 8;
     - `continue_on` names the predecessor's non-`stop` ending that transitions
       into the successor's initial phase (default `"done"`; forbidden on the
       final stage; `"stop"` is always forbidden as `continue_on` so hard stops
       halt the entire chain and never bypass a protected phase);
     - optional `crew` binds a named crew or explicit crew path onto that
       stage's local seat addresses.
   - At every adjacent joint `stage[i-1] -> stage[i]`, compile-time verification
     checks that `continue_on` names a declared ending of `stage[i-1]` and that
     every item in `stage[i].outline.needs` is produced by the immediate
     predecessor's `stage[i-1].outline.endings[continue_on].outputs` (not by
     transitively borrowing outputs from earlier stages). Keeping joints
     immediate-predecessor local ensures every stage's `outline` stays
     self-contained — a stage that carries an earlier artifact onward declares
     it in its own `continue_on` ending's `outputs` — whereas the chain's own
     resolved `outline` (ruling 8) accumulates outputs along each path to its
     terminals for outer callers. Any missing ending or unsatisfied need refuses
     fail-closed before any journal row is written or any seat spawns.
   - All stages flatten eagerly into one deterministic `Bundle`: stage phases,
     rule IDs, `visits_<phase>` predicates, seats, sites, hands, drivers,
     agents, dialect prompts, and protected phases are namespaced by
     `<stage_id>__<name>`, non-final `continue_on` transitions are rewired to
     the successor's namespaced initial phase, `"stop"` from any stage routes
     to the chain's `"stop"` terminal, and non-`stop` uncontinued terminals of
     earlier stages remain `<stage_id>__<terminal>`.
   - Every recipe invariant runs on every resolved stage AND on the flattened
     machine: protected review phases (decision 0005) are enforced on every
     stage (both structurally at compile time and at run time via per-stage
     protected-phase tracking), along with model-pinning (decision 0031),
     trust tiers (decision 0021), secret bindings (decisions 0012 and 0036),
     boundaries (decisions 0043 and 0046), capability authority (decision
     0065), and Decision 0050 table completeness.
   - **Per-stage strategy isolation.** In an ordered chain, each stage's
     `triage` ruling (recorded per flattened triage phase in
     `RunState::phase_strategies`, while `RunState::strategy` keeps the latest
     ruling run-wide for summary display) scopes strictly to phases within that
     same stage — queried via `RunState::strategy_for(phase)` for both policy
     `computed_inputs` and every runtime seat `select` body/gate selection
     (phase entry, `phase/entered` case reporting, seat input, dispatch,
     carry, cool-down probes and cap refusals, word binding, and protected
     verdict observation). A stage that has not yet passed its own `triage`
     ruling — or has no `triage` office at all — evaluates with
     `strategy = None` (dispatching `default` when declared, or parking with
     `SELECT-NO-DEFAULT` when none is declared), never inheriting an earlier
     stage's strategy. Standalone recipes (`stage_index.is_empty()`) keep the
     run-wide `RunState::strategy` lookup unchanged.
   - Top-level `--crew` and `--seat` overrides passed to a chain target the
     flattened namespaced seat addresses (`<stage_id>__<seat>`) with strictly
     linear precedence (`stage recipe < stage extends < stage.crew < top-level
     --crew < top-level --seat`), refusing unknown or unprefixed targets
     fail-closed.

10. **Chain manifest pinning, `resume` drift refusal, and visibility (Slice 2).**
    - A compiled chain bundle pins `manifest["chain"]` recording its resolved
      `outline` and ordered `stages` list — each stage's `id`, `recipe`,
      `base_recipe_digest`, `stage_digest`, optional `continue_on`, optional
      `crew_name` and `crew_digest`, namespaced `phases`, and namespaced
      `protected_phases`.
    - Non-chain bundles omit `manifest["chain"]` completely, preserving 100%
      byte-identical manifests, digests, and `run-manifest/v14` compatibility.
    - `brokkr resume` verifies the compiled chain manifest against the pinned
      manifest and refuses any stage recipe, stage crew, stage order, outline,
      or top-level crew drift via `EngineError::ManifestMismatch` naming the
      chain difference.
    - One pure derivation in `brokkr-core::chain` reads `manifest["chain"]`
      from `run/started` into `brokkr-view::ChainView` on `RunView` and renders
      the chain line in `brokkr runs inspect`, leaving standalone runs
      unchanged.

11. **Closed-table recipe junctions (`junction`), strict DAG verification, arm-scoped crews, journaled branch selection, and visibility (Slice 3).**
    - Any stage inside a chain's `stages` array may declare a closed `junction`
      object (`deny_unknown_fields`, mutually exclusive with `continue_on`)
      containing a non-empty `on_ending` map from stage ending name to a closed
      arm (`deny_unknown_fields`, deferring Slice 4 deploy-target keys):
      - `{ "stage": "<stage_id>", "crew"?: "<name_or_path>" }` — routes that
        ending to the target stage's initial phase, optionally overriding the
        target stage's crew wholesale for that arm (linear precedence:
        `stage recipe < stage extends < stage.crew < arm.crew < top-level --crew < top-level --seat`);
      - `{ "end": "<terminal>" }` — concludes the chain on the named non-`stop`
        terminal (`^[a-z][a-z0-9_-]*$`, max 64 bytes, never `"stop"`, never
        containing `__`; declaring `crew` on an `end` arm is refused).
    - **Fail-closed graph, coverage, and outline verification before launch:**
      - Hard-stop `"stop"` always halts the chain and is forbidden as a
        `junction.on_ending` key or `end` target (preserving decision 0005).
      - Every non-`stop` ending in a junction stage's verified `outline.endings`
        must be explicitly mapped in `on_ending` (total coverage — zero silent
        fallthrough), and every key in `on_ending` must be a declared ending of
        that stage. Duplicate JSON keys in `on_ending` fail strict parsing.
      - When any stage in a chain uses `junction`, every non-final stage must
        declare either `junction` or explicit `continue_on`; implicit
        fallthrough into the next array element is refused. Pure Slice 2 linear
        chains without `junction` keep their manifests and digests
        byte-for-byte, except that explicit `"continue_on": null` and positional
        JSON arrays for stage/junction/arm entries are rejected as
        `ParseChainDoc` (while `"crew": null` remains accepted as unbound).
      - Top-level `--seat <outer>__<stage>__<site>` overrides addressed to a
        logical stage fan out across all crew-specialized instances of that
        stage while still allowing instance-specific targeting.
      - Inter-stage routing is a **strict DAG** rooted at `stages[0]`:
        self-loops (`stage -> stage`), multi-stage cycles (`a -> b -> a`), and
        unreachable dead stages are refused at compile time. Intra-stage
        reforging loops remain bounded inside each stage's own phase machine
        via `visits_<phase>_gte` (decision 0022).
      - Every reachable arm — including every arm-scoped `crew` — is resolved
        and compiled eagerly before launch. When multiple incoming edges target
        the same stage with distinct effective crews, each distinct crew
        compiles as a deterministic collision-free specialized instance
        (`<stage_id>_arm1`, `<stage_id>_arm2`, ...) pinned under the stage's
        `instances` list, while identical crews share one instance;
        crew-specialized instances exit on their logical stage id (never
        `_armN`), so the chain's public outline never leaks specialization
        suffixes.
      - Immediate-predecessor `needs`/`outputs` verification runs on every
        reachable stage-to-stage edge (junction arms and explicit `continue_on`
        steps). The chain's derived `outline` computes guaranteed terminal
        outputs by exact topological must-analysis (the intersection across all
        DAG paths reaching each terminal), so explicit chain outlines cannot
        promise an output produced on only one branch.
    - **Eager flattening, runtime recording, manifest pinning, `resume` drift refusal, and visibility:**
      - `Machine::compose_junction_chain` lowers the validated DAG into one
        flat `Machine` and enforces decision 0050 completeness; leaf
        `protected_phases` are enforced across every compiled instance
        (decision 0005), `RunState::strategy_for` keeps per-stage/instance
        triage strategies isolated, and `manifest["replay"]` (decision 0140)
        pins every flattened `deduplicates` exec site.
      - **Verified-candidate duty across junctions and non-stop hard rules
        (narrowing decision 0122 ruling 1):** a `severity: "hard"` transition is
        exempt from verified-candidate binding/hold only when it actually stops
        the run (`sequence::stops_run`: terminal `"stop"`, never a working seat
        named `"stop"` or a non-stop transition such as a junction recovery
        arm). When a `verify` phase routes directly by junction into a
        protected phase (or onward into `ship`) in a stage that has no sibling
        `verify` seat, the destination holds to the admitting `verify`
        witness from the journal.
      - The engine registers `junction` (`brokkr_core::policy::JUNCTION_SELECTION`)
        as an engine-owned `InputKind::Record` (cannot be declared or spoofed
        by a seat). When an advancing non-`stop` `transition/decided` event
        crosses one or more declared junction arms — including a
        `severity: "hard"` rule advancing to a non-`stop` target — the engine
        records the typed `JunctionSelection` under `payload.inputs["junction"]`
        as a single object when one junction fires or an ordered inner-to-outer
        array when nested junctions share one flattened rule id, within
        `event_schema: 1` (preserving decision 0084's closed 7-field `Decision`
        contract and leaving linear/standalone journals untouched).
      - `manifest["chain"]["stages"][*]` carries optional `junction` and
        optional `instances` (omitted when absent, preserving Slice 2 manifest
        bytes and `run-manifest/v14`/`v15` compatibility while decision 0136
        remains `proposed` under decision 0082 ruling 1). `brokkr resume`
        refuses any drift in junction arms, targets, arm crews, or specialized
        instances via `EngineError::ManifestMismatch`.
      - One pure derivation (`brokkr_core::chain::taken_junctions` and
        `ChainManifestRecord::label`) projects the junction graph and taken
        branches into `brokkr-view::ChainView` (`RunView.chain.taken_junctions`,
        omitted when empty) and `brokkr runs inspect`.

## Consequences

- Operators can run any existing recipe under named crews or ad-hoc per-seat
  overrides without cloning recipe directories or proliferating
  `agents/<profile>-*.json` wrapper files.
- Existing library recipes and agents are untouched by Slice 1; unbound
  compiles, manifests, digests, and run readouts remain byte-identical.
- Every gate, model-pin, trust-tier, boundary, and capability refusal
  enforces its invariants on the crew-resolved seats before launch.
- Operators can compose multi-stage delivery pipelines (including nested
  chains) with compile-time outline verification, per-stage crews, and
  one pinned flat manifest.
- Operators can route deterministically between stages on typed outcomes
  with arm-scoped crews and strict DAG, coverage, outline, and protected-phase
  proofs before launch, while linear chains remain byte-identical.
- Slice 4 builds on this closed junction grammar and eager-pinning seam to
  add typed deploy targets and vested authority.
