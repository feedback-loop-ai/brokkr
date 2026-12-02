# v0.17.0 release handoff

Release description: [v0.17.0.md](../v0.17.0.md).

## Version and comparison range

- **Target version:** `0.17.0` “Mjölnir” (tag `v0.17.0`), a minor release:
  queue storage moves from version 6 to 8, the workspace gains three
  published crates (`brokkr-store-pg`, `brokkr-hands` and
  `brokkr-drivers`), and the release adds backend selection, commands
  and features. The operator ordered the preparation on 2026-11-30.
  Tagging, pushing, publication, channel merges and live profile edits
  remain operator actions.
- **Previous published release:** `v0.16.1` (annotated tag
  `1e7d09fa283fe75d00b25aacb13a83dcafe2a032`, commit
  `1a14c5c3d81e98f899b7a9d1e8daf4cfd2e8d048`, published
  `2026-11-26T16:28:54Z`), verified against `git ls-remote origin` and
  GitHub's releases API.
- **Default branch and base commit:** `refs/heads/main` on `origin` was
  at `89f5f096906eb4c1481b8609fa2e5ff30e74ffe2`, 68 commits after
  `v0.16.1` (2026-11-26 to 2026-12-02), including 14 commits merged
  after Round 1's base `2bfee6331d2a1f19f8ba8eb1a5c069e42d8af8c7`.
  This branch (`release-0170-mjolnir-r2`) starts at
  `955d3a1f445830549aa8336c6d1f626777500e2d` (`main` at `89f5f0969` plus
  two README front-page opening commits `22f68d0102` and `955d3a1f44`,
  70 commits after `v0.16.1`; the README opening is outside the review
  range, untouched and not described in the release notes).
- **Review range:** `955d3a1f4..HEAD`. Nothing outside `v0.16.1..89f5f0969`
  is described as product change. The release pull request records the
  final head and its remote CI.

## Round 2 reconciliation from Round 1

Built afresh from `955d3a1f4` (Round 1's `f54a1e25b` was read for prose
only, never merged). Statements carried from Round 1 were updated for
the 14 commits in `2bfee6331..89f5f0969` and to close Round 1's three
review lows:

- **Crate split (#1509, decision 0132):** updated crate counts, path
  dependencies, public-API listings, install/packaging tables,
  `docs/house-rules.md` and crates.io first-publication steps from 8
  published crates to 10 (`brokkr-store-pg`, `brokkr-hands`,
  `brokkr-drivers` are all new).
- **Storage backend selection (#1507, decisions 0130 & 0131):** replaced
  Round 1's claim that no command selects a backend with what 0.17.0
  actually wires (`--store` / `BROKKR_STORE_URL` across `sqlite:`, `fs:`
  and `postgres://` on `runs`, `runs list`, `runs inspect`, `doctor`,
  and `queue add|list|cooldowns`; `--store` / `BROKKR_STORE_URL` on
  `journal reindex` for `fs:` and `postgres://`, refusing `sqlite:`;
  `journal migrate` via `--from`/`--to` without reading `--store` or
  `BROKKR_STORE_URL`), noted `brokkr-store-pg`'s plain-TCP/no-TLS and
  cleartext/trust auth limits, noted `queue
  judge|move|hold|release|repin|drop|merged` route
  `BROKKR_STORE_URL=sqlite:<path>` and fail closed on `fs:`/`postgres://`
  (`JournalOnly`, decision 0130 ruling 5), and named what remains on
  `forge.db` (`run`, `resume`, `dispatch`, the other journal commands,
  `operator`, `stats` and the engine loop, Slice 2B of #1455).
- **Provider waits (#1505, #1517, decision 0029 addendum):** expanded
  from four slices to six; operator `retry` now lifts a waiting run's
  cool-down, leaving provider-wide `lift` (slice `0106c4`), the
  dispatcher's infrastructure retry budget (slice `0106d`, insertion
  point marked in `dispatch/pass.rs`) and optional `dsh` classification
  (slice `0106e`) unbuilt.
- **Antigravity CLI rejoin (#1511, #1526):** updated from unboxed-only
  on 1.5.19 to both unboxed and boxed work seats on 1.5.20, replaced
  `AGY_REJOIN_STANDING` with `AGY_REJOIN_STANDINGS`, removed Round 1's
  "a boxed seat does not rejoin" limit, and stated the limits from
  decision 0075's addenda of 2026-12-01.
- **macOS, hands, doctor and contributing (#1502, #1503, #1506, #1508,
  #1513, #1521, #1522, #1523):** added macOS `/` system-link traversal
  and `mktemp` limit, namespace box `RLIMIT_NOFILE` raise to 65536,
  doctor's version-probe reporting, non-skippable audit job, CI fixture
  exclusion, schema symlinks, macOS canonical-path tests and dsh
  deadline-kill retries; noted `#1374` and `#1484` are closed and main's
  macOS shards passed at `7ec64b198` (run 46685205301).
- **Round 1 review lows fixed:** (1) added decision 0107's re-statement
  (#1441) to the notes' Decisions section; (2) checked
  `recipes/preflight/README.md` and recorded below that line 12 already
  documents `GATE-CHANGED-TREE` beside `GATE-MOVED-HEAD`; (3) recomputed
  all public-API line counts directly from
  `git diff --numstat v0.16.1..HEAD -- quality/public-api/`.

## Candidate edits and derived identities

- **Version files:** `Cargo.toml` moves `[workspace.package].version` and
  all nine `brokkr-*` entries in `[workspace.dependencies]`
  (`brokkr-core`, `brokkr-store`, `brokkr-store-pg`, `brokkr-protocol`,
  `brokkr-hands`, `brokkr-drivers`, `brokkr-runtime`, `brokkr-bridge`,
  `brokkr-view`) from `0.16.1` to `0.17.0`. `cargo update --workspace
  --offline` updated the eleven workspace packages in `Cargo.lock` (the
  ten published crates plus `brokkr-seatbelt-probe`, `publish = false`)
  and zero registry packages.
- **Release configuration (`docs/house-rules.md`):** the configuration
  behind the tree still read "six path-dependency versions" and "All
  seven workspace crates serve the new version." Updated those two words
  to "nine" and "ten" to match `Cargo.toml` and
  `.github/workflows/release.yml` (net −1 byte, keeping every site in
  `quality/prompt-bytes.json` within its committed ceiling; `budgets`
  passes unchanged).
- **Witness digests (`crates/brokkr-runtime/tests/witnesses.json`):**
  measured before re-pinning — the version bump alone moved exactly the
  19 bundle digests because the engine version participates in bundle
  identity (`witness_digests::pinned_bundles_keep_their_recorded_digest`).
  Editing `docs/house-rules.md` (two words) and `recipes/release/README.md`
  (`v0.16.1` to `v0.17.0`) also enters bundle inputs. All 19 bundle
  digests were re-pinned last with `BROKKR_BLESS=1` (`CI` unset). No
  table or charter digest moved. These bundle digests are the
  configuration's "compose manifest digests"; there is no other pin.
- **Notes and changelog:** `docs/releases/v0.17.0.md` written from the
  commits; `docs/releases/unreleased.md` reset for `v0.17.0`.

## Documentation audit

| Target | Disposition | Evidence |
|---|---|---|
| `README.md` | updated | Untouched above line 24 (front-page opening preserved verbatim; 130 lines, under 150). Release paragraph updated to v0.17.0 “Mjölnir” (storage ports, `--store` scope for reads and `queue add|list|cooldowns`, `journal reindex` and `--from`/`--to` `journal migrate`, crate split, provider waits and retry lift, candidate-bound verify, host secrets, `stats graph`, boxed and unboxed agy 1.5.20 rejoin); cargo-binstall row updated for ten crates from v0.17.0. Historical "live from" labels kept. |
| `ARCHITECTURE.md` | updated | Crate diagram and composition-root paragraph already showed all eleven crates including `brokkr-store-pg`, `brokkr-hands` and `brokkr-drivers` (#1507, #1509). Added one paragraph under "The journal is the run" covering the three synchronous ports, `StoreTarget` (`--store` / `BROKKR_STORE_URL`) scope on reads and `queue add|list|cooldowns`, `journal reindex` (`fs:`/`postgres://`), `journal migrate` (`--from`/`--to`), `JournalOnly` on the remaining `queue` verbs and #1455 Slice 2B. |
| `CONTRIBUTING.md` | unchanged | Reconciled in the range (#1460, #1494 section 7, #1441). Twelve required checks match `.github/branch-protection.json`. No stale version or crate count. |
| `docs/guides/quickstart.md` | updated | `brokkr --version` and `brokkr doctor` samples moved to `0.17.0` (bound by `doc_samples`); cargo channel row updated to ten crates from v0.17.0. Historical v0.9.1 sentence kept. |
| `docs/guides/versioning.md` | updated | Five current-version references and the release-notes link moved from `0.16.1` to `0.17.0`. Contract table already lists `provider-wait/v2` (#1418). |
| `docs/guides/journal-and-verification.md` | updated | Added "Storage backends, split copies and PostgreSQL": three ports (0128), `journal migrate` (`--from`/`--to`, no `--store`/`BROKKR_STORE_URL`) into split or empty PostgreSQL (0130), `journal reindex` (`fs:`/`postgres://`, refusing `sqlite:`), `brokkr-store-pg`'s plain-TCP/no-TLS and auth limits, `--store` / `BROKKR_STORE_URL` on `runs`, `runs list`, `runs inspect`, `doctor` and `queue add|list|cooldowns` (0131), `JournalOnly` on the remaining `queue` verbs, and Slice 2B of #1455. |
| `docs/guides/repository-layout.md` | updated | Added `brokkr-store-pg` to the `crates/` listing beside `brokkr-store`, `brokkr-hands` and `brokkr-drivers`. |
| `docs/guides/dsh-console.md` | updated | Replaced stale "until 0.17" flat-spelling wording at line 15 with "while the 0.15 aliases remain (until #1169 removes them)", because #1169 has not landed in 0.17.0 (`extensions/dsh/brokkr-console/README.md` still names 0.17 alongside `moved.rs`). |
| other `docs/guides/` | unchanged | `provider-adapters.md` (agy 1.5.20 unboxed & boxed rejoin #1511/#1526; dsh native web #1441), `read-surfaces.md` (waiting #1431; `stats graph` #1180), `secrets.md` (#1482), `recipe-authoring.md` (`verified_candidate` #1294), `driver-authoring.md` and `contributing-by-hand.md` match the tree. `0.16.0` references in `provider-adapters.md` are historical measurement records. |
| `packaging/README.md` | updated | `cargo binstall` row updated to ten crates from v0.17.0 (`brokkr-store-pg`, `brokkr-hands`, `brokkr-drivers`). Publish snippet at line 299 already listed all ten (#1509). |
| `docs/status.md` | updated | "Resume is live for one shape" updated to three shapes (Codex harness work seat plus unboxed and boxed agy 1.5.20 work seats on Linux). Reconciled the stale dsh native-web limitation bullet with the page's own native-powers table (#1441, decision 0126). |
| `recipes/release/README.md` | updated | Sample command feature moved from `v0.16.1` to `v0.17.0`. |

Stale-reference search after editing: `0.16.1`, `v0.16` and `0.16.0`
outside `docs/releases/v0.1[0-6]*` and `docs/evidence/` match only
historical lines (the README's link to v0.16.1, "seven until v0.16.1" in
the install/packaging rows, historical test manifest strings in
`pg_store_e2e.rs`/`pg_live.rs`/`coverage_edges.rs`, measurement records
in `provider-adapters.md`, decision 0021's citation, `hashbrown 0.16.1`
in `Cargo.lock`/`deny.toml`/`quality/duplicate-skips.txt`, and
`flake.nix`, which the post-release Nix PR updates).

Checked and left unchanged: `recipes/preflight/README.md` line 12
already documents both `GATE-MOVED-HEAD` and `GATE-CHANGED-TREE` ("The
engine parks a gate that moves `HEAD` (`GATE-MOVED-HEAD`) or leaves
changes to tracked files when HEAD reads at both ends
(`GATE-CHANGED-TREE`)").

## Validation results on the candidate

Run in this worktree with `TMPDIR=/var/tmp` and `--test-threads=16`.

| Check | Status | Notes |
|---|---|---|
| format | passed | `cargo fmt --all -- --check`, exit 0. |
| clippy | passed | `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, exit 0. |
| tests | partial: no failure seen; not run whole | The full workspace test command cannot finish inside one bounded workspace tool call, so the whole command as written is UNVERIFIED here. Every library crate passed in full: `brokkr-core` 468 + 32 (`it`); `brokkr-store` 981 (in 3 parts: 333 + 641 + 7) + 9 (`it`) + 5 (`summary_heap`); `brokkr-store-pg` 53 + 2 (`it`, 1 ignored); `brokkr-protocol` 282 (1 ignored); `brokkr-hands` 508 (11 ignored) + 7 (`hands_exits`) + 1 (`secret_drop`) + 1 doc-test; `brokkr-drivers` 1,232; `brokkr-view` 470 (3 ignored) + 19 (`it`); `brokkr-bridge` 23; `brokkr-seatbelt-probe` 99 (2 ignored); `brokkr-runtime` 2,936 (1,365 + 1,571, 3 ignored) + 77 (`capability_launch`) + 181 (`it`) + 1 (`operated_repo`) + 8 (`queued_launch`); all crate doc-tests passed. `brokkr-cli` unit tests: 1,646 passed (699 + 876 + 71); `fleet::kept_tests::a_refresh_reads_what_landed_since_the_last_one_and_not_the_journal` (500,000-event journal) and `run_pages::` (135 tests with large-journal pagination cases) exceeded the per-call debug timeout and are UNVERIFIED here, not failed. See [the `brokkr-cli` integration runs](#the-brokkr-cli-integration-runs). |
| self bundle | passed | `library compile --bundle recipes/self`: 48 valuations over 11 groups, 0 unruled. |
| verify bundle | passed | `library compile --bundle recipes/verify`: 16 valuations over 5 groups, 0 unruled. |
| exact coverage | pending | `scripts/coverage-exact.sh` requires creating a namespace that the workspace box deliberately refuses to nest; runs in CI (`exact coverage gate`) and the release workflow. |
| release binary | passed | `cargo build --release --locked -p brokkr-cli`; `target/release/brokkr --version` prints `brokkr 0.17.0`. |
| remote CI | pending | Candidate is not pushed and has no remote checks. For context only (not a pass): `main` at `89f5f0969` had push-triggered checks green (with one coverage shard in progress when queried and macOS test shards skipped on push), and `main` at `7ec64b198` had `macOS tests` run 46685205301 green. Required checks are the twelve in `.github/branch-protection.json`. |

Additional gates (lane tool directory present and on `PATH`):

- `typos --hidden`: exit 0, no findings.
- `bash scripts/lint-non-rust.sh --seat`: `lint-non-rust: 5 of 6 lints ran clean`; `zizmor --offline` not run (`zizmor is not on PATH`; CI's `non-Rust lints` runs it).
- `quality/ratchet.sh files`: `ratchet: file size holds`.
- `quality/ratchet.sh clones`: `ratchet: duplication holds`.
- `quality/ratchet.sh api`: `ratchet: public API holds`.
- `git diff --check 955d3a1f4 HEAD`: exit 0.
- `brokkr-cli` `it` documentation and layering modules (`decisions_index`, `doc_truth`, `doc_samples`, `layering`): 103 passed; `rename_guard`, `status_pages`, `packaging`: 43 passed.

### The `brokkr-cli` integration runs

- `it` (all 83 modules, 1,275 tests): ran in four slices (293, 210 with 1 ignored, 347 with 2 ignored, 434 with 2 ignored; slight overlap on `private_hosts`), every test passed, 0 failed. A first run of slice 3 failed `private_hosts::no_tracked_file_names_a_private_host_or_address` on a `postgres://` ellipsis placeholder in `docs/guides/journal-and-verification.md`; both that file and `docs/releases/v0.17.0.md` were changed to `postgres://<user>@<host>/<db>` and the slice re-ran clean. No known flaky test failed.
- `driver_conformance` (28), `transcript_surfaces` (22), `heap_agy` (1), `heap_claude` (1), `heap_codex` (1), `heap_dsh` (1): passed.
- `heap_costs`, `heap_fleet`, `heap_open`, `heap_run_view`, `heap_seat_view`: exceeded the per-call debug timeout and are UNVERIFIED here, not failed; CI runs them.

## Extensions

1. **Workflow toolchain agreement: holds.** `rust-nightly-version.txt` pins
   `nightly-2026-09-05`. `.github/workflows/ci.yml` (lines 436, 438, 523,
   525), `.github/workflows/release.yml` (lines 80, 82) and
   `scripts/coverage-exact.sh` (line 224) read it; no workflow or script
   names a nightly of its own.
2. **Frozen contracts: one additive version, zero frozen bytes changed.**
   `git diff v0.16.1..955d3a1f4` over `contracts/`, `fixtures/`,
   `policy/phase-machine.json` and `reference/` touches only
   `contracts/provider-wait.v2.schema.json` (new, decision 0106, #1418)
   and `contracts/README.md` (its row/section from #1418 and multi-shape
   `record_kinds.resume_shape` prose from #1526). No frozen contract
   file, no fixture, nothing under `reference/` and no byte of
   `policy/phase-machine.json` changed. Commit `7137e21a3b` (#1508)
   replaced nine duplicated schema copies under `crates/brokkr-store/src/`
   and `crates/brokkr-runtime/src/` with symlinks to `contracts/`,
   modifying zero bytes under `contracts/`. Migration: `provider-wait/v2`
   reads a v1 entry as not held; a v1 reader (v0.16.1) refuses a held
   entry by its closed key list.

## Organisation profile patch

- **Target:** `feedback-loop-ai/.github`, `profile/README.md`.
- **Base commit:** `33f3a1080b24cab9ad63da1eeb0197fd7551a885`
  (`refs/heads/main`; "profile: brokkr's row names v0.16.1").
- **Patch:** [`organization-profile.patch`](organization-profile.patch),
  verified with `git apply --check` against that base. It changes only
  Brokkr's State cell, from `[v0.16.1](…/releases/tag/v0.16.1)` to
  `[v0.17.0 “Mjölnir”](…/releases/tag/v0.17.0)`. The entire file was
  inspected: all other rows, the harness list (`claude`, `codex`, `dsh`,
  `agy`), the start-here command and surrounding prose remain true for
  0.17.0.
- **When:** pending; apply only after v0.17.0 publication is verified.

## Before tagging: one decision for the operator

**The 0.15 flat command spellings are still in this candidate.** Decision
0113 ruling 6 (accepted) says "The aliases are removed in 0.17", and the
v0.16.0 and v0.16.1 notes repeat it; `crates/brokkr-cli/src/cli_args/moved.rs`
still answers each flat name with "the old spelling goes in 0.17" (and
`extensions/dsh/brokkr-console/README.md` still says the console moves in
0.17 when the aliases go). The
removal (#1169) is not in `v0.16.1..89f5f0969`, and this preparation
changes no behaviour. The notes say plainly that the aliases remain. The
operator chooses: ship 0.17.0 with them and re-date the promise in a
later change, or land the removal (keeping `dispatch drive`, as ruling 6
requires) before tagging and prepare again.

## The configuration behind the tree

`docs/house-rules.md`'s Release configuration still said "six
path-dependency versions" and "All seven workspace crates serve the new
version." Since v0.16.1, `#1456` added `brokkr-store-pg` and `#1509`
split `brokkr-protocol` into `brokkr-protocol`, `brokkr-hands` and
`brokkr-drivers`, so `Cargo.toml` now has nine path-dependency entries
and `.github/workflows/release.yml` publishes ten crates (out of eleven
workspace members, since `brokkr-seatbelt-probe` is `publish = false`).
Updated those two words in `docs/house-rules.md` (net −1 byte, no prompt
budget moved) and re-pinned `witnesses.json` last.

## Remaining operator steps (ordered, all pending)

1. **Decide the alias question above.**
2. **Open the release pull request** from `release-0170-mjolnir-r2` onto
   `main` (after or alongside the README opening PR so the two do not
   collide) and require every required check on the final head, including
   `test (ubuntu-latest)` (covering the debug-slow `run_pages::`,
   500,000-event refresh and `heap_*` tests), `build (macos-latest)`,
   `MSRV (1.89)`, `dependency licenses (cargo-deny)`,
   `RustSec dependency audit`, `non-Rust lints` (with `zizmor`),
   `baseline ratchets`, `release binary artifact`, `exact coverage gate`,
   and the `packaging channels` job.
3. **Squash-merge it and push the signed tag `v0.17.0`** on the merge
   commit. The squash merge is the signed commit `main` requires; the
   candidate's commits are unsigned seat commits.
4. **Before the release workflow reaches `publish the crates`:**
   **three** crate names are first publications to crates.io —
   `brokkr-store-pg`, `brokkr-hands` and `brokkr-drivers` (each verified
   HTTP 404 on `crates.io/api/v1/crates/<name>`). The job runs
   `cargo publish -p <crate> --locked` for `brokkr-core`, `brokkr-store`,
   `brokkr-store-pg`, `brokkr-protocol`, `brokkr-hands`, `brokkr-drivers`,
   `brokkr-view`, `brokkr-runtime`, `brokkr-bridge` and `brokkr-cli` in
   that order with `CARGO_REGISTRY_TOKEN`, skipping any version already
   served. Check that `CARGO_REGISTRY_TOKEN` holds scopes for publishing
   **new** crates (a token scoped only to updates or to an old crate-name
   pattern will fail at `brokkr-store-pg`), and be ready for crates.io's
   new-crate rate limit (re-running the job picks up where it stopped).
   Afterwards give `brokkr-store-pg`, `brokkr-hands` and `brokkr-drivers`
   the same owners as `brokkr-core`.
5. **Wait for `.github/workflows/release.yml`.** It runs the macOS test
   shards and `test (macos-latest)` before `build` and `publish` (#1383).
   **If a macOS shard fails, re-run that shard before concluding anything
   else**; publication waits on it. Known macOS flakes: `#1309` (open),
   and watch for any recurrence of `#1374` (closed 2026-11-27) or
   `#1484` (closed 2026-12-01).
6. **Verify the GitHub release:** four platform archives, Linux `.deb`
   and `.rpm`, `SHA256SUMS` and signed build provenance, using
   `docs/releases/v0.17.0.md` as the description.
7. **Verify crates.io:** all ten published workspace crates serve `0.17.0`.
8. **Verify apt and rpm:** the signed Pages repositories index the
   `0.17.0` packages.
9. **Merge the Homebrew and Nix channel pull requests** and verify their
   versions and digests match the release manifest (`flake.nix` stays at
   `0.16.1` until then).
10. **Apply the organisation profile patch** on `feedback-loop-ai/.github`
    after step 6 is verified, and verify the live profile page.
