# 0136 — Composable recipes: crews bound at launch, chains, junctions, and deploy targets

Status: proposed
Date: 2026-12-03

Built: partial (#1336) — Slice 1 (crews bound at launch: typed crew schema and library loader, `--crew` and `--seat` flags, typed-tree resolution over agent/seat structures, manifest digest pinning, `resume` pin verification and drift refusal, queue support, and run listing / run view crew visibility) is built; Slices 2 (recipe outlines and chains), 3 (junctions), and 4 (deploy targets and vested authority) remain unbuilt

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
   - **Slice 2 — Recipe outlines and chains** (unbuilt): composing ordered
     multi-stage recipes into one pinned delivery outline with verified
     inter-stage contracts.
   - **Slice 3 — Junctions** (unbuilt): closed-table routing between stages
     where a junction arm may bind a crew and a deploy target as well as the
     next recipe, with every reachable arm validated and pinned before launch.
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

## Consequences

- Operators can run any existing recipe under named crews or ad-hoc per-seat
  overrides without cloning recipe directories or proliferating
  `agents/<profile>-*.json` wrapper files.
- Existing library recipes and agents are untouched by Slice 1; unbound
  compiles, manifests, digests, and run readouts remain byte-identical.
- Every gate, model-pin, trust-tier, boundary, and capability refusal
  enforces its invariants on the crew-resolved seats before launch.
- Slices 2, 3, and 4 build on the same "lazy until launch, eager from launch
  on" foundation and typed compilation seam established here.
