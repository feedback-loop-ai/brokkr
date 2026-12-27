# 0186 — Run-time declared-model overrides on a seat compare as one recipe

Status: proposed
Date: 2026-12-25
Built: built

## Context

Evaluations run one recipe across several models (issue #764, epic #766).
Decision 0136 Slice 1 added `--crew` and `--seat` launch bindings and pinned
`manifest["crew"]["base_recipe_digest"]`, yet two gaps remained for eval
matrices:

1. **No bounded run-time model pin.** `--seat <SEAT>=model=<M>` replaces an
   agent's `models` chain with any adapter model and clears `efforts`, forcing
   callers to restate effort flags and offering no check that `<M>` is within
   the seat agent's declared models.
2. **Comparison still compared full manifest digests.** `brokkr runs compare`
   computed `same_recipe` as `one.manifest.sha256 == two.manifest.sha256`, so
   two runs of the same recipe under different model overrides (or an
   overridden run against an unbound run of the same recipe) reported
   `same_recipe: false` and omitted the journaled crew/override summary.

## Rulings

1. **`--model <SEAT>=<MODEL>` pins one declared model on a named seat.**
   Repeatable `--model <SEAT>=<MODEL>` is accepted wherever launch crew flags
   are accepted (`brokkr run`, `brokkr resume`, `brokkr runs rerun`,
   `brokkr queue add`, and `brokkr library compile`). At compile time — before
   any journal row is written or seat spawned — the compiler requires `<MODEL>`
   to belong to the seat agent's declared `models` list, pins a single-model
   chain (`[<MODEL>]`, no silent fallback), and inherits only `<MODEL>`'s
   declared effort from the agent's `efforts` map. Undeclared models,
   duplicates, conflicts with `--seat` or a `--crew`/stage/arm crew binding
   for the same seat, inline seats, container seats, and unknown seats refuse
   fail-closed. Every existing policy
   check (decisions 0021, 0031, 0035, 0036, 0046, 0065, and 0075) runs
   unchanged on the resolved single-model seat.

2. **The override is journaled under `manifest["crew"]` with origin `"model"`.**
   Each `--model` binding pins `CrewBindingOrigin::ModelFlag` (`"model"`), its
   pinned single-element `models` list, its inherited `efforts` map (when
   non-empty), and `base_recipe_digest` into `manifest["crew"]`. `brokkr
   resume` refuses crew or model drift, `QueuedLaunch` carries `models`
   through queue admission, and `brokkr runs` / `brokkr runs inspect` render
   the override through the shared `CrewManifestRecord::label` derivation.
   Unbound bundles omit `manifest["crew"]` unchanged; under decision 0082
   ruling 1 no new schema file is minted while this decision is `proposed`.
   A future per-realm model allowlist in `realms.json` remains a separate
   accepted ruling.

3. **Runs of one base recipe compare with `same_recipe: true` while keeping
   distinct manifest digests and first-class model divergence.**
   `brokkr_core::crew::base_recipe_digest` is the single canonical structural
   recipe digest shared by bundle compilation (including post-compile container
   profile pinning via `Bundle::pin_container_profile`) and comparison. At the
   comparison read edge, each manifest is parsed once into the closed typed
   `brokkr_core::crew::RecipeIdentity` (re-exported by `brokkr-view`). When
   neither compared run carries `manifest["crew"]`, `same_recipe` continues to
   compare full manifest digests. When either run carries a pinned `crew` or
   `--model` override, `RecipeIdentity::of_manifest` requires `files` to be
   present and verifies `crew.base_recipe_digest` against
   `base_recipe_digest(manifest, chain)` so stale, empty, or mismatched pinned
   digests fail closed; verified bound manifests and unbound manifests then
   compare by their structural base recipe digest. `brokkr runs compare` keeps
   each run's distinct `manifest.sha256`, surfaces its `crew` override via
   `brokkr_view::crew_of_manifest` (omitted when unbound), and continues to
   report the model difference unconditionally in `resolution_divergence`.
   Present-but-unparseable `crew` or `chain` manifest sections (including
   unknown future fields) fail closed and never match in `same_recipe`.

**Enforcement binding:** `crates/brokkr-core/src/crew.rs`
(`CrewBindingOrigin::ModelFlag`, `CrewManifestRecord::of_manifest`,
`base_recipe_digest`, `RecipeIdentity`),
`crates/brokkr-runtime/src/agents/crew.rs` (`CrewAgentOverlay::DeclaredModel`),
`crates/brokkr-runtime/src/bundle/crew/`,
`crates/brokkr-runtime/src/container.rs` (`Bundle::pin_container_profile`),
`crates/brokkr-view/src/crew.rs` (`crew_of_manifest`),
`crates/brokkr-cli/src/compare.rs`, and the unit/integration tests in
`crates/brokkr-core/src/crew/tests.rs`,
`crates/brokkr-runtime/tests/crews.rs`,
`crates/brokkr-cli/src/compare/tests.rs`, and
`crates/brokkr-cli/tests/crews.rs`.
