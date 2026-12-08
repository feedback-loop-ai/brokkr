# v0.18.0 release handoff

Release description: [v0.18.0.md](../v0.18.0.md).

## Version and comparison range

- **Target version:** `0.18.0` “Svalinn” (tag `v0.18.0`), a minor
  release: new features, commands and flags, four additive contract
  versions (`driver-replay/v1`, `effect-replay/v1`, `forge.host/v6`,
  `run-manifest/v15`), a changed retry rule (decision 0140), refusals of
  some configurations 0.17.0 accepted, and public API changes in eight
  crates, four of them source-breaking. No frozen contract byte moves; queue
  storage stays 8 and `database_schema`, `event_schema` and
  `driver_protocol` stay 1. Tagging, pushing, publication, channel
  merges and the live profile edit are operator actions.
- **Previous published release:** `v0.17.0` (annotated tag
  `7c52e1b97417595e7f6b0f792ae2b68e8a394b14`, commit
  `751caf8b58f9b68561b1250b7116a5fd21b31c6a`), verified on the remote
  with `git ls-remote origin` and GitHub's releases API (published
  `2026-12-03T20:30:24Z`, not a draft, 9 assets). crates.io serves
  `0.17.0` as the newest version of all ten published crates.
- **Default branch:** `main` at `f59ee841d96b77426d7d6232ec317f2a758ab352`
  on the remote (`git ls-remote origin refs/heads/main`), **38 commits**
  after `v0.17.0`, merged 2026-12-03 to 2026-12-08. No `v0.18.0` tag
  exists on the remote.
- **Review range:** `f59ee841d9..HEAD` on signed branch
  `pr-release-v0.18.0-signed` (prepared by `recipes/release` run
  `prepare-release-v0-18-0-svalinn--8dcb75a3` at `095f7fb479`, then
  rebased onto `f59ee841d9` to fold merged PRs #1596, #1618, #1615 and
  #1624, re-bless `witnesses.json`, and remove four markdown boilerplate
  clones against `v0.17.0`). Nothing outside `v0.17.0..f59ee841d9` is
  described as product change.

## Candidate edits and derived identities

- **Version files:** `Cargo.toml` holds `[workspace.package].version =
  "0.18.0"` and all nine `brokkr-*` entries of
  `[workspace.dependencies]` at `"0.18.0"`. `cargo update --workspace
  --offline` moved exactly the eleven workspace packages in `Cargo.lock`
  (ten published crates plus `brokkr-seatbelt-probe`,
  `publish = false`) from 0.17.0 to 0.18.0 and no registry package.
- **Witness digests (`crates/brokkr-runtime/tests/witnesses.json`):**
  re-blessed after every documentation edit by
  `witness_digests::pinned_bundles_keep_their_recorded_digest` under
  `BROKKR_BLESS=1` (with the box's `CI` unset for that one command, since
  the bless mode refuses under `CI`). All 19 `bundles` rows move, because
  the engine version is part of each bundle's identity; `recipes/release`
  also moves for its `README.md` sample command. The 19 `tables` and 23
  `charters` rows do not move. `witness_digests::` then passes 6 of 6.
  These bundle digests are the configuration's "compose manifest
  digests".
- **A second version pin:** `crates/brokkr-runtime/tests/chains.rs`
  (`non_chain_baseline_manifest_and_digest_remain_byte_identical`,
  added by #1585 after v0.17.0) pins a standalone bundle's canonical
  manifest, whose `"engine"` field is the workspace version. It failed
  at 0.18.0 with the measured digest
  `52b19b25d3b2791b54d5f6c8026f437c4ca5d00fe198bea27b6a581aa1ecc4c4`,
  which is the SHA-256 of the old canonical bytes with only `"engine"`
  moved to `0.18.0`; both constants are re-pinned to that measurement.
  The other `"engine": "0.17.0"` literals in tests are fixture data that
  no comparison binds to the workspace version (they pass unchanged).
- **Notes:** `docs/releases/v0.18.0.md` from the 38 commits, their pull
  requests, the decisions and the tree; `docs/releases/unreleased.md`
  reset to the empty skeleton for changes after v0.18.0 (every entry it
  held, including #1240 / #1615, #226 / #1596 and #1624, is carried into
  the notes).
- **Not changed:** no product code, no frozen contract, no decision, no
  `docs/house-rules.md` (its Release configuration still matches the
  tree: nine path dependencies, ten published crates), and no
  deprecation notice (operator ruling: both 0.17 notices carry forward).

## Documentation audit

| Target | Disposition | Evidence |
|---|---|---|
| `README.md` | updated | The "New in" jump link and the Release notes card name v0.18.0 “Svalinn”. Hero, install, quickstart and the month-of-runs drawing are product-true and pinned by `rename_guard` and `diagrams` (both pass); 129 lines. |
| `ARCHITECTURE.md` | updated | Recovery bundles, prune and restore drill (decision 0141); dispatcher worktrees slice 1 and what it does not do yet (decision 0138); the retry rule now matches decision 0140 (the old text said deadline kills retry, which has been untrue since #663); crews and chains as compile-time forms (decision 0136); `journal migrate` checks **eight** PostgreSQL tables (`brokkr_worktrees`, `crates/brokkr-store-pg/src/migrate.rs` `EMPTINESS_PROBES`). Crate diagram unchanged (no crate or edge added). `status_pages::no_living_doc_says_a_tool_list_bounds_an_unboxed_seat` passes after wording the reach rule by boundary. |
| `CONTRIBUTING.md` | unchanged | Twelve required checks match `.github/branch-protection.json` (12 contexts); no version, crate count or stale command. |
| `docs/guides/quickstart.md` | updated | `brokkr --version` and the `doctor` contracts line read 0.18.0 (`doc_samples` checks the first against the built binary). The ten-crate and glibc 2.28 lines are historical ("from v0.17.0") and stay. |
| `docs/guides/versioning.md` | updated | Current version, release-notes link, "Today, at …" and "load-bearing at …" read 0.18.0; the `doctor` sample reads 0.18.0. "landing line 0.17" is decision 0082's fixed landing line (`LANDING_LINE` in `contract_lifecycle/windows.rs`), not the current version, and stays. |
| `docs/guides/journal-and-verification.md` | updated | `journal migrate`'s PostgreSQL emptiness check names eight tables, `brokkr_worktrees` added. Recovery bundles, prune and restore-drill were documented by #1600. |
| `docs/guides/recipe-authoring.md` | updated | The `hands` row documents `max_cpus` (#1572), which no guide named (`HandsSpec::parse` accepts `kind`, `network`, `binds`, `max_cpus`). `outline`, `stages`, `snapshot`, `replay` were documented by their pull requests. |
| other `docs/guides/` | unchanged | `provider-adapters.md` (per-model overlays, agy `search_web`, multi-standing Claude resumption #1596, `doctor` unmeasured harness version checks #1615), `driver-authoring.md` (`idempotency_key`, retry table), `secrets.md`, `contributing-by-hand.md`, `repository-layout.md` (`host.v1` to `v6`, new contracts) were updated by their pull requests; `doc_truth`, `status_pages`, `contributing` pass. No guide states a crew file's shape: the CLI reference (`--crew`, `--seat`) and decision 0136 do. Recorded as a gap, not filled here. |
| `packaging/README.md` | unchanged | No packaging change in the range; "Starting with v0.17.0" (glibc floor) and "ten from v0.17.0" (crates) are historical. |
| `docs/status.md` | unchanged | Rendered from the shipped adapters and dialects by `status_pages` (updated by #1596 for Claude's unmeasured `work-site` resume row); agy is an example adapter, so its new `web-search` entry is not a status row. |
| `recipes/release/README.md` | updated | The sample command prepares v0.18.0 (moves the `recipes/release` witness). |
| `docs/reference/cli.md`, `extensions/dsh/brokkr-console/README.md` | unchanged, by ruling | Both still say the flat aliases go "until 0.17"/"in 0.17", as the code's notice does; the operator ruled the 0.17 notices stay as they are, and the notes say the aliases carry into 0.18.0. Outside the configured targets. |

Stale-reference search after editing (`0.17.0`, `Mjölnir` across the
configured targets, `docs/status.md`, `recipes/release/`,
`docs/reference/`, `docs/security-model.md`, `extensions/`): only the
historical lines above and the two ruled alias lines remain.
`doc_truth::versions` passes.

## Validation results on the candidate

The `recipes/release` implementation pass (`9f0059a908` on `095f7fb479`)
ran the full workspace suite in batches (zero failures) and `verify` ran
`verify-seat.sh` cleanly through `fmt`, `lint-non-rust.sh --seat`,
`clippy -D warnings`, `brokkr-bridge` (23), `brokkr-cli` lib (1,895),
`driver_conformance` (28), `heap_agy`, `heap_claude`, `heap_codex`,
`heap_costs`, `heap_dsh`, `heap_fleet` (3), `heap_open` (1) and 6 of 7
`heap_run_view` tests before sequential debug-mode `cargo test
--workspace` exceeded the 3,600 s seat deadline (pinned to 24 dedicated
CPUs on retry). Post-rebase checks on `f59ee841d9..HEAD` (#1624 is docs
and tests only, touching no crate public API, bundle witness or release
binary code):

| Gate | Outcome | Evidence |
|---|---|---|
| Rust formatting | clean | `cargo fmt --all -- --check` exited 0. |
| Workspace lints | clean | `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` exited 0. |
| Non-Rust lints & typos | clean | `typos` reported 0 findings; `scripts/lint-non-rust.sh --seat` passed 5 of 6 (`zizmor` absent on host; CI runs it). |
| Baseline ratchets | clean | `quality/ratchet.sh files`, `clones` (after rewording 4 boilerplate passages), and `api` all held. |
| Diff hygiene | clean | `git diff --check f59ee841d9 HEAD` exited 0. |
| Targeted tests | clean | Re-blessed and verified `witness_digests::` (6/6) and `chains::` (21/22 parallel, 1/1 solo rerun) in `brokkr-runtime`'s `it` suite, plus 247/247 doc/contract checks and 42/42 `layering::` checks in `brokkr-cli`'s `it` suite (`doc_truth::`, `decisions_index::`, `frozen_contracts::`, `contract_lifecycle::`, `contributing::`, `status_pages::`, `doc_samples::`, `diagrams::`, `rename_guard::`, `packaging::`, `layering::`). Full sharded workspace suite (`test (ubuntu-latest)`) and macOS shards run in remote CI. |
| Shipped bundle compiles | clean | Both `recipes/self` (48 valuations, 11 groups, 0 unruled) and `recipes/verify` (16 valuations, 5 groups, 0 unruled) compiled via `brokkr library compile`. |
| Exact coverage | CI-gated | Runs in remote CI (`exact coverage gate`); candidate changes no product code. |
| Release binary size | host & CI clean | `cargo build --release --locked -p brokkr-cli` reports `brokkr 0.18.0`. Host binary size: `49,834,968` bytes (`165,032` bytes under the `50,000,000`-byte ceiling in `quality/binary-size.json`); PR CI container build (`release binary artifact`, run `48059492294`) measured `49,812,248` bytes (`187,752` bytes headroom). |
| Remote PR CI | pending | Re-running on `f59ee841d9..HEAD`. Base `5f2e90c3b6` push CI (run `48036666728`) passed every applicable job, and #1624 merged green above it (`f59ee841d9`). |

## Extensions

1. **Nightly toolchain pin matches across workflows.** Every workflow
   and coverage entry point reads `nightly-2026-09-05` from
   `rust-nightly-version.txt` rather than hardcoding its own version:
   `.github/workflows/ci.yml` (lines 436, 438, 523, 525, plus cache keys
   at 462 and 549), `.github/workflows/release.yml` (lines 80 and 82)
   and `scripts/coverage-exact.sh` (line 224).
2. **Contract freeze holds (four additive schemas, zero frozen edits).**
   Across `v0.17.0..f59ee841d9`, the only changes under `contracts/`,
   `fixtures/`, `policy/phase-machine.json` and `reference/` are four
   new schema files — `contracts/driver-replay.v1.schema.json`,
   `contracts/effect-replay.v1.schema.json`,
   `contracts/host.v6.schema.json` and
   `contracts/run-manifest.v15.schema.json` (decisions 0140 and 0138) —
   together with `contracts/README.md` (documenting those schemas and
   optional `run/started.checkout`). `fixtures/`, `reference/` and
   `policy/phase-machine.json` are byte-identical to v0.17.0, and this
   release PR touches none of them. Compatibility: `driver-replay/v1`
   adds an optional `idempotency_key` a v1 driver may ignore (forgoing
   automatic replay); `effect-replay/v1` is an additive payload object
   the fold ignores; `run-manifest/v15` is emitted only when a site
   declares `deduplicates`, leaving other bundles at v14 byte for byte;
   `host/v6` adds optional `worktrees.roots`, every v1–v5 host file
   still reads, and a v1–v5 file naming `worktrees` is refused. Decision
   0143 extends nine expired 0.17 reader windows through 0.19 in
   `docs/guides/versioning.md` only.

## Organisation profile patch

- **Target:** `feedback-loop-ai/.github`, `profile/README.md`, the whole
  file read.
- **Base commit:** `33f3a1080b24cab9ad63da1eeb0197fd7551a885`
  (`main`, "profile: brokkr's row names v0.16.1"), cloned into the
  ignored scratch directory.
- **Patch:** [`organization-profile.patch`](organization-profile.patch)
  (SHA-256 recorded in the result notes), checked with `git apply
  --check` against that base. It changes only Brokkr's State cell, from
  `[v0.16.1](…/releases/tag/v0.16.1)` to `[v0.18.0 “Svalinn”](…/releases/tag/v0.18.0)`.
  Other rows and prose are untouched.
- **v0.17.0's patch was never applied:** the live row still names
  v0.16.1, so this patch's base is v0.16.1, and it supersedes
  `../v0.17.0/organization-profile.patch`.
- **Other Brokkr references on the page, left unchanged:** the
  "Start here" command (`brokkr run --recipe fast --repo . …`), the
  quickstart link ("install to a shipped run in sixty seconds") and the
  decision-record and `CONTRIBUTING.md` links carry no version. The
  front page now leads with `brokkr init .`; whether the profile's
  "Start here" should follow it is prose for the operator, not a
  release fact.
- **When:** pending; apply only after v0.18.0 publication is verified.

## For the operator

- **Decision 0138 has five slices.** Only slice 1 (rulings 1 to 4) is
  built; slices 2 to 5 (the fifth is the code-host merge witness after
  #1093) remain open.
- **Binary size headroom.** PR CI's `0.18.0` container build (run
  `48059492294`) sits 187,752 bytes under the 50 MB ceiling
  (`49,812,248` bytes; #1624 adds no binary code); watch
  `release binary artifact` on the final head.
- **Retry behaviour change.** Decision 0140 makes an unboxed seat's
  post-acceptance failure park instead of retrying. The notes put it
  first under Upgrade and compatibility.

## Remaining operator steps (ordered, all pending)

1. **Open the release pull request** from `pr-release-v0.18.0-signed`
   onto `main` and require every applicable check on the final head:
   the twelve required checks of `.github/branch-protection.json`
   (`delivered by brokkr`, `MSRV (1.89)`, `format, clippy, contracts`,
   `test (ubuntu-latest)`, `build (macos-latest)`, `exact coverage gate`,
   `dependency licenses (cargo-deny)`, `non-Rust lints`, `baseline
   ratchets`, `RustSec dependency audit`, `release binary artifact` with
   its 50 MB budget, and `mutants in the diff: brokkr-core`), plus
   `packaging channels`, `nix flake check` and the macOS test shards.
2. **Before tagging, confirm `CARGO_REGISTRY_TOKEN`** is set; no crate
   name is new, so update scope suffices.
3. **Squash-merge and push the signed tag `v0.18.0`** on the merge
   commit.
4. **Watch `.github/workflows/release.yml`:** both Linux legs at the
   glibc 2.28 floor, the macOS shards (re-run a failed shard once
   before concluding; #1309 and #1586 are known macOS test issues), and
   `publish the crates`.
5. **Verify the GitHub release:** four platform archives, Linux `.deb`
   and `.rpm`, `SHA256SUMS` and signed build provenance, with
   `docs/releases/v0.18.0.md` as the description.
6. **Verify crates.io:** all ten crates serve `0.18.0`.
7. **Verify apt and rpm:** the signed Pages repositories index the
   `0.18.0` packages.
8. **Merge the Homebrew and Nix channel pull requests** and verify their
   versions and digests match the release manifest (`flake.nix` reads
   `0.17.0` until then).
9. **Apply the organisation profile patch** on `feedback-loop-ai/.github`
   after step 5 is verified, and check the live profile page.
