# v0.17.0 release handoff

Release description: [v0.17.0.md](../v0.17.0.md).

## Version and comparison range

- **Target version:** `0.17.0` “Mjölnir” (tag `v0.17.0`), a minor release:
  queue storage moves from version 6 to 8, the workspace gains three
  published crates (`brokkr-store-pg`, `brokkr-hands` and
  `brokkr-drivers`), published Linux binaries drop from glibc 2.39 to a
  recorded 2.28 floor, and the release adds backend selection, route
  credential delivery, commands and features. The operator ordered the
  preparation on 2026-11-30. Tagging, pushing, publication, channel
  merges and live profile edits remain operator actions.
- **Previous published release:** `v0.16.1` (annotated tag
  `1e7d09fa283fe75d00b25aacb13a83dcafe2a032`, commit
  `1a14c5c3d81e98f899b7a9d1e8daf4cfd2e8d048`, published
  `2026-11-26T16:28:54Z`), verified in Round 2 against `git ls-remote
  origin` and GitHub's releases API (no network in Round 3 or Round 4's
  box).
- **Default branch and release range:** `main` at
  `97641de4933d0957d066ed33d8313be4c0fb5e4b`, **71 commits** after
  `v0.16.1` (2026-11-26 to 2026-12-02) — Round 3's 70 commits through
  `481a8a313` plus `97641de493` (#347 / #1535, proposed decision 0133).
  This branch (`release-0170-mjolnir-r4`) starts from Round 3's head
  `a477a019ff` (with the operator-ruled README opening above line 24
  left verbatim) and merges `97641de493` (`d6e080a5c6`).
- **Review range:** `git diff 97641de49 HEAD`, less the `README.md`
  lines above the release paragraph (lines 1–23, ruled out of range by
  the operator and byte-identical, SHA-256 `90cf6b7e…`). Nothing outside
  `v0.16.1..97641de49` is described as product change. The release pull
  request records the final head and its remote CI.

## Round 4 reconciliation from Round 3

- **Merged `main` (`97641de493` via `d6e080a5c6`):** clean merge with no
  conflicts; `docs/releases/unreleased.md` stays reset, `Cargo.toml`
  and `Cargo.lock` hold `0.17.0` across every workspace member after
  `cargo update --workspace --offline` (zero lockfile or registry diff),
  and `witness_digests::` (6 tests) confirms all 19 bundle digests hold.
- **Per-harness `HarnessDriver` refactor (`97641de493`, #347, #1535,
  proposed decision 0133):** updated commit count (`70` → `71`) and
  added full commit-bound coverage in `docs/releases/v0.17.0.md` (title
  clause `drivers crates with per-harness modules`, opening paragraph & crate-split bullet,
  **Workspace crate split and driver architecture**, **Decisions since
  v0.16.1**, and `brokkr-drivers` public API note), `ARCHITECTURE.md`
  (Drivers section), `docs/guides/repository-layout.md` (`brokkr-drivers`
  row), and `README.md` (release paragraph only, lines 1–23 untouched).
  Recorded: six per-harness modules under
  `crates/brokkr-drivers/src/drivers/` covering all seven built-in
  `AdapterKind` variants behind crate-private `HarnessDriver`,
  `SeatArgv`/`ArgvBuilder`, `spawn_fed`/`FedChild`, `run_held` /
  `run_held_on`, total static `Driver::of(AdapterKind)`, Agy's `session
  + probe` single-source MCP admission fix, fake fifth-harness locality
  proof, `shipped_argv.rs` NUL-delimited launch argv assertions against
  the expected argv strings pinned in that test file across all seven
  shipped recipe harness shapes plus resume/gate shapes (rather than a
  pre-refactor binary diff), zero
  public API movement (`git diff 481a8a313..97641de49 --
  quality/public-api/` is empty), decision 0133 status (`proposed`,
  `partial (#347)` with ruling 6 descriptor-table unification unbuilt),
  and the new standing cross-crate harness-dispersion layering gate
  (`crates/brokkr-cli/tests/layering/harness_dispersion.rs`).
- **Round 3 last review findings answered (prose only, zero behaviour
  change):**
  - **C1 (medium):** carried an absolute `--db <abs-path>` journal
    selector through every cutover observation, recovery or conclusion,
    backup, and restart command in `docs/releases/v0.17.0.md` (**Upgrade
    and compatibility → Before you upgrade**, with an upfront selector
    rule, `db=$(realpath team.db)` resolution before any `cd`, and the
    multi-hearth `--realms` distinction — `runs list --realms` reads all
    hearths while `dispatch`, `dispatch status`, `dispatch drive`,
    `queue list`, `resume`, `runs conclude` and `journal backup` resolve
    only `World::journal`, so a multi-hearth map repeats steps 1–4 per
    journal with each journal's absolute `--db <abs-path>`, while a
    single-hearth map may pass `--realms <abs-file>` — and **Install or
    upgrade**) and in this handoff; verified `JournalArgs` (`--db`,
    `--realms`) on every printed verb in both v0.16.1 and HEAD.
  - **C2 (medium):** added the v0.16.1 recovery paths in
    `docs/releases/v0.17.0.md` (**Upgrade and compatibility → Before you
    upgrade** and **Install or upgrade**) and this handoff: (a) if
    `dispatch status` names an entry `launching` or `linked with no
    spawn row` (`queue dispatch drive` refuses unspawned entries with
    `Unspawned` and `resume`/`runs conclude` write no `spawn` row),
    start v0.16.1 `brokkr queue dispatch [--db <abs-path>]` so its first
    pass reconciles, stop it, wait for any started driver to exit, and
    re-check Step 2; (b) if `dispatch status` is clear of those and a
    run still reads `running` or `stopping` with no live driver, finish
    it under v0.16.1 via the dispatcher's `driver exited:` / `spawn
    failed:` recovery command `brokkr queue dispatch drive
    --entry=<entry> --claim=<claim> --db=<abs-path>`, or (without that
    line) `brokkr queue list --json --db <abs-path>` + `brokkr resume
    --run <id> --db <abs-path>` from the entry's `launch.workspace` (for
    a directly started run, which has no queue entry, `brokkr resume
    --run <id> --db <abs-path>` from its original workspace with its
    original flags), or — if you do not want to finish it and no driver
    process is alive — close it from its journal alone with `brokkr runs
    conclude --run <id> --cause operator-stopped --reason "<why>" [--db
    <abs-path>]` (noting `--by-run` / optional `--by-realm` for
    `superseded` and `--by-ref` for `delivered-elsewhere`; verified in
    v0.16.1 `conclude_racing` and `ConcludeArgs`).
  - **C3 (low):** stated the destination emptiness requirement and
    operator refusal text for every `brokkr journal migrate` destination
    — absent or empty `<dir>` / `fs:<dir>` (`migration destination
    '<dir>' is not empty`, `TargetNotEmpty`; symlinks and
    non-directories also refused, `crates/brokkr-cli/src/verbs/split.rs`)
    and PostgreSQL with Brokkr's seven tables empty (`EMPTINESS_PROBES`
    in `crates/brokkr-store-pg/src/migrate.rs`; any row in those seven
    tables is refused with `migration destination PostgreSQL database
    '<target>' is not empty`, `PgTargetNotEmpty`, while populated
    unrelated tables in the same database are not checked) — in
    `docs/releases/v0.17.0.md`, `docs/guides/journal-and-verification.md`
    (table and prose), and `ARCHITECTURE.md`.
  - **C4 (low):** qualified the `queue hold 1` collision example to
    state its precondition — succeeds against SQLite entry `1` whenever
    that journal holds an entry `1` admitted by `hold`'s own checks
    (otherwise refuses as missing or not eligible), and every other
    SQLite-only mutation (`move`, `release`, `repin`, `drop`, `merged`)
    likewise acts on the SQLite entry id only when its own checks admit
    it (`judge` takes no entry id, decision 0131 R5) — in
    `docs/releases/v0.17.0.md`, `docs/guides/journal-and-verification.md`,
    and `ARCHITECTURE.md`.
  - **C5 (low):** replaced `decision 0130 Slice 1` in
    `docs/guides/journal-and-verification.md` (and narrowed the combined
    citation in `ARCHITECTURE.md`) to cite `#1455` Slice 1 / decision
    0131 for read commands' `--store` selection, keeping decision 0130
    solely for the PostgreSQL migration transaction.
  - **C6 (info):** expanded step 5's Linux-leg failure guidance below to
    confirm from `.github/workflows/release.yml` that `publish`,
    `crates`, `pages`, and `channels` all wait on `build` (so nothing is
    published when a Linux leg fails even though the signed `v0.17.0`
    tag is already pushed), while `build` runs with `fail-fast: false`
    and each passing leg runs `actions/attest` on `dist/*` before
    `publish` — and to lay out the operator's two options and their
    costs (moving the signed tag `v0.17.0`, which also leaves the failed
    run's never-released attestations under `v0.17.0`, vs leaving
    `v0.17.0` unpublished and cutting `v0.17.1`), noting that the house
    rules do not prescribe one and the choice is the operator's.
- **Round 4 returned implement visit (review of `77f5619416`):**
  answered all 14 candidate-scoped findings (3 medium, 7 low, 4 info) in
  `README.md` (line 33 only; lines 1–23 untouched), `ARCHITECTURE.md`,
  `docs/guides/journal-and-verification.md`, `docs/releases/v0.17.0.md`
  and this handoff: multi-hearth `--realms` vs per-journal absolute
  `--db` cutover; resolving relative `--db` before `cd`; unspawned-link
  reconciliation via v0.16.1 dispatcher restart; explicit provenance of
  `driver exited:`/`spawn failed:` lines, `queue list --json`, and
  directly started run resume; `conclude` `--by-run`/`--by-ref` cause
  requirements; single `brokkr-drivers` crate with six modules serving
  seven `AdapterKind`s (`lanetally` shares `claude.rs`); PG seven-table
  emptiness probe scope and exact operator refusal texts; `hold`
  explicit-override eligibility precondition and `Launching` refusal;
  `shipped_argv.rs` pinned-expectation phrasing; `build` `fail-fast:
  false` per-leg attestation cost; and re-ran validations (now passing
  `release binary` and `quality/ratchet.sh api`, removing the inaccurate
  `~30 s` timeout claim). Left `docs/status.md:169` untouched (main's
  stale `adapters.rs` note from `#1535`, outside this candidate's
  changed lines and configured documentation targets).

## Round 3 reconciliation from Round 2

- **Merged `main` (`481a8a3139`):** kept `docs/releases/unreleased.md`
  reset, kept all workspace package and path-dependency versions at
  `0.17.0`, verified `cargo update --workspace --offline` leaves
  `Cargo.lock` unchanged with all eleven workspace packages at `0.17.0`,
  and re-verified all 19 bundle witness digests in
  `crates/brokkr-runtime/tests/witnesses.json` pass unchanged.
- **Linux glibc 2.28 floor (`481a8a3139`, #1530, #1534):** promoted to a
  headline in `docs/releases/v0.17.0.md` and added a **Packaging and
  distribution** subsection plus **Supported platforms** and **Known
  issues** notes covering the offline `manylinux_2_28` build, recorded
  floor check (`packaging/glibc-floor.txt`, `scripts/glibc-floor.sh`),
  container smoke checks (`scripts/linux-release.sh verify` in
  `ubuntu:22.04` and `almalinux:8`), CI parity on hosted `ubuntu-24.04`,
  `x86_64`-only measurements (`--version` on Ubuntu 20.04/22.04, Debian
  12, Rocky Linux 8/9; full container smoke checks in `ubuntu:22.04` and
  `almalinux:8`), unmeasured `aarch64` (first built at tag), absence of
  a static musl build, and the four open low review findings in `#1532`.
- **Route credential delivery (`f03fd7e7d3`, #1461 item 5, #1524):**
  added to **Secrets and hands**, **Decisions since v0.16.1** (0012 and
  0040 addenda accepted 2026-12-02), **Upgrade and compatibility** (R8
  fail-closed transcript read masking on unreadable/over-wide stores),
  `README.md` (release paragraph only), and `docs/status.md` (`dsh`
  row). Recomputed public-API line counts and added new symbols from
  `git diff --numstat v0.16.1..HEAD -- quality/public-api/`
  (`brokkr-hands` +589/−0, `brokkr-drivers` +310/−0, `brokkr-protocol`
  +421/−791, `brokkr-runtime` +176/−62).
- **Round 2 second review findings answered (prose only, zero behaviour
  change):**
  - **H1 (high, security):** rewrote the `queue
    judge|move|hold|release|repin|drop|merged` paragraphs across
    `docs/releases/v0.17.0.md` (opening, Storage, Upgrade and
    compatibility, Known issues),
    `docs/guides/journal-and-verification.md` and `ARCHITECTURE.md` to
    distinguish what `BROKKR_STORE_URL` guards when `--db` and
    `--realms` are omitted (`JournalOnly` / `sqlite:` routing; explicit
    `--db` or `--realms` outranks the variable) from what one-shot
    `--store` on `queue list`/`queue add` does **not** guard (small
    integer entry ids collide across stores when `BROKKR_STORE_URL` is
    unset, e.g. `queue hold 1 --reason "<why>"`, excluding `judge` which
    takes no entry id), citing `#1531` prominently before any action.
  - **M1:** listed the three working `brokkr journal migrate` source →
    destination combinations explicitly and stated that `--from fs:<dir>
    --to <dir>`/`fs:<dir>`, `--from postgres://`, and `--to sqlite:` are
    refused, in both `docs/releases/v0.17.0.md` and
    `docs/guides/journal-and-verification.md`.
  - **M2:** expanded the upgrade cutover instructions in
    `docs/releases/v0.17.0.md` (**Upgrade and compatibility** and
    **Install or upgrade**) to stop `brokkr queue dispatch`, wait until
    no v0.16.1 run reads `running` or `stopping` (`brokkr queue dispatch
    status` and `brokkr runs list --hide-settled`, with `--db <path>` or
    `--realms <file>` carried on every command and the v0.16.1
    dead-driver recovery/`runs conclude` path added in Round 4 C1–C2)
    and every `driver pid` printed on stop and any directly started
    v0.16.1 `brokkr` process on that journal has exited, and explained
    in one sentence why (a running v6 writer after v8 migration lands
    its terminal event without a `provider_cooldowns` row on provider
    refusal).
  - **M3:** clarified in `docs/releases/v0.17.0.md` and
    `docs/guides/journal-and-verification.md` that `queue list --store
    sqlite:<path>` is judged while `fs:`/`postgres://` listings are
    unjudged, and that `queue add --store fs:<dir>`/`postgres://` with
    `--reason` succeeds without journaling `--reason` (printing on
    `stderr` only that `--reason` is not journaled and no dispatcher
    reads that queue yet).
  - **L1:** replaced every `decision 0130 ruling 5` citation with
    `decision 0131 R5` (noting once that the command's own refusal text
    still cites 0130, `#1531`), and restored `brokkr queue sweep` beside
    `brokkr queue dispatch` (takes no `--store` or entry id, ignores
    `BROKKR_STORE_URL`, opens `forge.db`) across
    `docs/releases/v0.17.0.md`, `docs/guides/journal-and-verification.md`,
    `ARCHITECTURE.md`, `README.md` and this handoff.
  - **I1:** fixed the `recipes/preflight/README.md` citation below from
    "line 12" to "lines 12–13 (`GATE-CHANGED-TREE` on line 13)".

## Candidate edits and derived identities

- **Version files:** `Cargo.toml` holds `[workspace.package].version =
  "0.17.0"` and all nine `brokkr-*` entries in `[workspace.dependencies]`
  at `"0.17.0"` (`brokkr-core`, `brokkr-store`, `brokkr-store-pg`,
  `brokkr-protocol`, `brokkr-hands`, `brokkr-drivers`, `brokkr-runtime`,
  `brokkr-bridge`, `brokkr-view`). `cargo update --workspace --offline`
  verified all eleven workspace packages in `Cargo.lock` (the ten
  published crates plus `brokkr-seatbelt-probe`, `publish = false`) are
  at `0.17.0` with zero registry changes.
- **Release configuration (`docs/house-rules.md`):** Round 2 updated the
  stale "six path-dependency versions" and "All seven workspace crates
  serve the new version" to "nine" and "ten" to match `Cargo.toml` and
  `.github/workflows/release.yml` (net −1 byte, no prompt budget moved).
  Unchanged in Round 3.
- **Witness digests (`crates/brokkr-runtime/tests/witnesses.json`):**
  re-pinned in Round 2 (19 bundle digests moved for the `0.17.0` engine
  version plus the `docs/house-rules.md` and `recipes/release/README.md`
  inputs). Re-measured in Round 4 after merging `97641de493` and
  finishing all documentation edits: `witness_digests::` passes all 6
  tests with zero further drift. These bundle digests are the
  configuration's "compose manifest digests"; there is no other pin.
- **Notes and changelog:** `docs/releases/v0.17.0.md` updated for the
  71 commits in `v0.16.1..97641de49` and Round 3's review (C1–C6);
  `docs/releases/unreleased.md` kept reset for `v0.17.0`.

## Documentation audit

| Target | Disposition | Evidence |
|---|---|---|
| `README.md` | updated | Lines 1–23 untouched (SHA-256 `90cf6b7e…`, verified byte-identical; 135 lines total, under 150). Release paragraph (lines 24–41) updated in Round 4 to describe `wire, hands and drivers crates (with per-harness modules in brokkr-drivers)` (#347 / #1535) alongside Round 3's storage, glibc 2.28 (#1530), dsh route-credential (#1461), and `queue sweep` updates. |
| `ARCHITECTURE.md` | updated | Added the six `HarnessDriver` modules serving the seven built-in `AdapterKind` variants (`claude.rs` serving both `claude` and `lanetally`) and `harness_dispersion` layering gate to the Drivers section (decision 0133, #347 / #1535); narrowed backend-selection citation from `decisions 0130, 0131` to `#1455 Slice 1, decision 0131` (C5), stated absent/empty `fs:` and seven-Brokkr-table empty PostgreSQL requirements on `journal migrate` (C3), and added the per-verb admission precondition on SQLite id collisions (C4). |
| `CONTRIBUTING.md` | unchanged | Reconciled in the range (#1460, #1494, #1441). Twelve required checks match `.github/branch-protection.json`. No stale version or crate count. |
| `docs/guides/journal-and-verification.md` | updated | Added absent-or-empty `<dir>`/`fs:<dir>` and seven-Brokkr-table empty PostgreSQL destination requirements with exact operator refusal strings (`TargetNotEmpty`, `PgTargetNotEmpty`) to the `journal migrate` table and prose (C3); qualified the `queue hold 1` collision example (including `launching`) and sibling mutations with their per-verb admission precondition (C4); replaced `decision 0130 Slice 1` with `#1455 Slice 1, decision 0131` for read commands' `--store` selection (C5). |
| `docs/guides/quickstart.md` | merged + verified | Carried Round 2's `0.17.0` samples (`doc_samples` passes) and ten-crate `cargo-binstall` note, plus `481a8a3139`'s Linux glibc 2.28 floor paragraph. |
| `docs/guides/secrets.md` | merged + verified | Updated by `f03fd7e7d3` with the Route credentials section and pinned-store fail-closed transcript masking (R8). |
| `docs/guides/contributing-by-hand.md` | merged + verified | Updated by `481a8a3139` for `scripts/linux-release.sh` and `scripts/glibc-floor.sh` under `release-binary`. |
| `docs/guides/versioning.md` | carried (Round 2) | Current-version references at `0.17.0`; contract table lists `provider-wait/v2`. |
| `docs/guides/repository-layout.md` | updated | Updated `brokkr-drivers` row to reflect the per-harness built-in drivers (`#347` / `#1535`). |
| `docs/guides/dsh-console.md` | carried (Round 2) | Flat-spelling note cites `#1169` instead of stale "until 0.17". |
| other `docs/guides/` | unchanged | `provider-adapters.md`, `read-surfaces.md`, `recipe-authoring.md`, `driver-authoring.md` match the tree. |
| `packaging/README.md` | merged + verified | Carried Round 2's ten-crate `cargo binstall` update plus `481a8a3139`'s "Linux runtime floor" section and file-tree entries for `packaging/glibc-floor.txt` and `packaging/linux-release-images.txt`. |
| `docs/status.md` | updated | Clarified the `dsh` "Secrets delivered" cell to distinguish seat `secrets` (local routes only at default minimum) from declared route credentials delivered from the kept store to boxed `dsh` hands seats without the egress bar (decision 0012 addendum, #1524); `status_pages` passes. |
| `recipes/release/README.md` | carried (Round 2) | Sample command feature at `v0.17.0`. |

Stale-reference search after editing: `0.16.1` across `README.md`,
`ARCHITECTURE.md`, `CONTRIBUTING.md`, `packaging/`, `docs/guides/`,
`docs/status.md` and `recipes/release/` matches only historical lines
(`README.md` link to v0.16.1 and "seven until v0.16.1" in the install
and packaging tables). `0130 Slice 1` has zero matches outside this handoff's C5 audit notes; `0130 ruling 5` in docs
matches only the explicit quote of the command's existing refusal
message tracked in `#1531`.

Checked and left unchanged: `recipes/preflight/README.md` **lines 12–13**
(`GATE-CHANGED-TREE` is on **line 13**) already document both
`GATE-MOVED-HEAD` and `GATE-CHANGED-TREE` ("The engine parks a gate that
moves `HEAD` (`GATE-MOVED-HEAD`) or leaves changes to tracked files when
HEAD reads at both ends (`GATE-CHANGED-TREE`)").

## Validation results on the candidate

Run in this Round 4 worktree on the merged candidate with
`TMPDIR=/var/tmp`, `--test-threads=16`, and `timeout 280` around each
workspace-tool call. The lane tool directory was present and supplied
`actionlint`, `cargo-crap`, `cargo-public-api`, `jscpd`, `lychee`,
`openspec`, `shellcheck` and `typos` (none of the excluded binaries in
that directory were invoked).

| Check | Status | Notes |
|---|---|---|
| format | passed | `cargo fmt --all -- --check`, exit 0. |
| clippy | passed | `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`, exit 0. |
| tests | partial (no failure seen; whole workspace UNVERIFIED here) | `cargo test --workspace --all-features --locked -- --test-threads=16` returned `[timed out]` (`exit code: 124`) from the workspace tool (not retried, reported **UNVERIFIED** here; must pass in `verify` and remote CI). Verified clean on this merged tree: `brokkr-core` 468 + 32 (`it`); `brokkr-store-pg` 53 + 2 (`it`, 1 ignored); `brokkr-protocol` 282 (1 ignored); `brokkr-bridge` 23; `brokkr-view` 470 (3 ignored) + 19 (`it`); `brokkr-seatbelt-probe` 99 (2 ignored); `brokkr-hands` 512 (11 ignored) + 7 (`hands_exits`) + 1 (`secret_drop`) + 1 doc-test; `brokkr-store` `it` 9; `brokkr-runtime` `it` `witness_digests::` 6; `brokkr-cli` `decisions`, `doc_truth`, `doc_samples` and `layering` 109 passed, 0 failed. `target/release/brokkr --version` prints `brokkr 0.17.0`. |
| self bundle | passed | `library compile --bundle recipes/self`: `policy sweep (decision 0050): 48 valuations over 11 groups, 0 unruled`. |
| verify bundle | passed | `library compile --bundle recipes/verify`: `policy sweep (decision 0050): 16 valuations over 5 groups, 0 unruled`. |
| exact coverage | pending | `scripts/coverage-exact.sh` requires creating a namespace that the workspace box deliberately refuses to nest; runs in CI (`exact coverage gate`) and the release workflow. |
| release binary | passed (glibc-floor container check pending CI) | `cargo build --release --locked -p brokkr-cli`, exit 0 (`target/release/brokkr --version` prints `brokkr 0.17.0`). Container glibc-floor verification runs in remote CI (`release binary artifact`, inside the pinned `manylinux_2_28` container). |
| remote CI | pending | Candidate is not pushed and has no remote checks on this merged head. Required checks are the twelve in `.github/branch-protection.json`. |

Additional gates (with the lane tool directory on `PATH`):

- `typos --hidden`: exit 0, no findings.
- `bash scripts/lint-non-rust.sh --seat`: `lint-non-rust: 5 of 6 lints ran clean` (including `lychee`: 4761 total, 0 errors); `zizmor --offline` not run (`zizmor is not on PATH`; CI's `non-Rust lints` runs it).
- `quality/ratchet.sh files`: `ratchet: file size holds`.
- `quality/ratchet.sh clones`: `ratchet: duplication holds`.
- `quality/ratchet.sh api`: `ratchet: public API holds` (exit 0, 20s).
- `git diff --check 97641de49 HEAD`: exit 0.
- Targeted `brokkr-cli` integration filters (`decisions`, `doc_truth`, `doc_samples`, `layering`): passed (`109 passed; 0 failed; 0 ignored`).

## Extensions

1. **Workflow toolchain agreement: holds.** `rust-nightly-version.txt` pins
   `nightly-2026-09-05`. `.github/workflows/ci.yml` (lines 436, 438, 523,
   525), `.github/workflows/release.yml` (lines 80, 82) and
   `scripts/coverage-exact.sh` (line 224) read it; no workflow or script
   names a nightly of its own.
2. **Frozen contracts: one additive version, zero frozen bytes changed.**
   `git diff v0.16.1..97641de493` over `contracts/`, `fixtures/`,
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
  carried unchanged from Round 2 (verified there with `git apply --check`
  against that base; no network in Round 3 or Round 4's box to
  re-fetch). It changes only Brokkr's State cell, from
  `[v0.16.1](…/releases/tag/v0.16.1)` to
  `[v0.17.0 “Mjölnir”](…/releases/tag/v0.17.0)`. Nothing in
  `f03fd7e7d3`, `481a8a3139` or `97641de493` invalidates the rest of
  the profile.
- **When:** pending; apply only after v0.17.0 publication is verified.

## Before tagging: one decision for the operator

**The 0.15 flat command spellings are still in this candidate.** Decision
0113 ruling 6 (accepted) says "The aliases are removed in 0.17", and the
v0.16.0 and v0.16.1 notes repeat it; `crates/brokkr-cli/src/cli_args/moved.rs`
still answers each flat name with "the old spelling goes in 0.17" (and
`extensions/dsh/brokkr-console/README.md` still says the console moves in
0.17 when the aliases go). The removal (#1169) is not in
`v0.16.1..97641de49`, and this preparation changes no behaviour. The
notes say plainly that the aliases remain. The operator chooses: ship
0.17.0 with them and re-date the promise in a later change, or land the
removal (keeping `dispatch drive`, as ruling 6 requires) before tagging
and prepare again.

## The configuration behind the tree

In Round 2, `docs/house-rules.md`'s Release configuration still said
"six path-dependency versions" and "All seven workspace crates serve the
new version." Since v0.16.1, `#1456` added `brokkr-store-pg` and `#1509`
split `brokkr-protocol` into `brokkr-protocol`, `brokkr-hands` and
`brokkr-drivers`, so `Cargo.toml` has nine path-dependency entries and
`.github/workflows/release.yml` publishes ten crates (out of eleven
workspace members, since `brokkr-seatbelt-probe` is `publish = false`).
Round 2 updated those two words in `docs/house-rules.md` (net −1 byte,
no prompt budget moved) and re-pinned `witnesses.json`; Round 3 and Round 4 verified
the tree and configuration still match.

## Remaining operator steps (ordered, all pending)

1. **Decide the alias question above.**
2. **Open the release pull request** from `release-0170-mjolnir-r4` onto
   `main` and require every required check on the final head, including
   `test (ubuntu-latest)` (covering the full workspace test suite,
   including the tests UNVERIFIED inside this bounded workspace box),
   `build (macos-latest)`, `MSRV (1.89)`, `dependency licenses
   (cargo-deny)`, `RustSec dependency audit`, `non-Rust lints` (with
   `zizmor`), `baseline ratchets`, `release binary artifact` (which
   builds and checks `x86_64` at the glibc 2.28 floor and checks the
   50 MB size budget), `exact coverage gate`, and the `packaging
   channels` job.
3. **Before tagging — check new crate-name availability and
   `CARGO_REGISTRY_TOKEN`:** **three** crate names are first
   publications to crates.io — `brokkr-store-pg`, `brokkr-hands` and
   `brokkr-drivers`. Re-verify right before tagging that all three still
   return HTTP 404 on `https://crates.io/api/v1/crates/<name>` (Round 2
   verified 404s, but a name claimed since then must be caught before
   the GitHub release goes live). Also verify that `CARGO_REGISTRY_TOKEN`
   is set in repository secrets and holds scopes for publishing **new**
   crates: a token scoped only to updates or to an old crate-name
   pattern fails at `brokkr-store-pg`, and `.github/workflows/release.yml`
   lines 306–309 exit `0` with only a `::warning::` when
   `CARGO_REGISTRY_TOKEN` is unset (leaving the `publish the crates` job
   green without publishing; step 7's crates.io verification catches
   that, and checking beforehand prevents a silent skip).
4. **Squash-merge it and push the signed tag `v0.17.0`** on the merge
   commit. The squash merge is the signed commit `main` requires; the
   candidate's commits are unsigned seat commits.
5. **Watch `.github/workflows/release.yml` — macOS shards, the first
   tagged run of the changed Linux glibc-floor legs, and `publish the
   crates`:**
   - **`publish the crates`:** publishes `brokkr-core`, `brokkr-store`,
     `brokkr-store-pg`, `brokkr-protocol`, `brokkr-hands`,
     `brokkr-drivers`, `brokkr-view`, `brokkr-runtime`, `brokkr-bridge`
     and `brokkr-cli` in that order via `cargo publish -p <crate>
     --locked`, skipping any version already served. Be ready for
     crates.io's new-crate rate limit (re-running the job picks up where
     it stopped), and afterwards give `brokkr-store-pg`, `brokkr-hands`
     and `brokkr-drivers` the same owners as `brokkr-core`.
   - **macOS test shards (#1383):** the workflow runs the macOS test
     shards and `test (macos-latest)` before `build` and `publish`.
     **If a macOS shard fails, re-run that shard before concluding
     anything else**; publication waits on it. Known macOS flakes:
     `#1309` (open), and watch for any recurrence of `#1374` (closed
     2026-11-27) or `#1484` (closed 2026-12-01).
   - **First tagged run of the changed Linux legs (#1530):** `v0.17.0`
     is the **first run** of the `manylinux_2_28` Linux release build
     legs in `release.yml`, and specifically the **very first build and
     check of `aarch64-unknown-linux-gnu`** (CI's `release-binary` only
     exercises `x86_64`). Both Linux legs fail closed in `verify glibc
     floor and older distributions` **before** `package`, `package
     (linux .deb and .rpm)` and `attest packaged binary and checksum`:
     `scripts/glibc-floor.sh` exits non-zero if any ELF `.gnu.version_r`
     `GLIBC_*` need exceeds `GLIBC_2.28`, if any non-numeric `GLIBC_*`
     need appears, or if `readelf` or `packaging/glibc-floor.txt` fails;
     `scripts/linux-release.sh verify` exits non-zero if the binary
     fails `--version`, `init`, `library compile`, `queue sweep` or
     `runs` inside pinned `ubuntu:22.04` or `almalinux:8` under
     `--network none`. In `.github/workflows/release.yml`, `publish` has
     `needs: [build, macos-tests]`, and `crates`, `pages`, and `channels`
     each have `needs: publish`. A failure on either Linux leg of `build`
     therefore prevents every publication step — no GitHub release,
     crates.io upload, Pages repo update, or Homebrew/Nix channel PR runs
     — even though the signed tag `v0.17.0` is already pushed to the
     remote. However, `build` sets `strategy.fail-fast: false`, and each
     passing matrix leg runs `attest packaged binary and checksum`
     (`actions/attest` on `dist/*`) before `publish`, so passing legs
     still record GitHub artifact attestations for their never-released
     artifacts under that `v0.17.0` run. **What to do if a Linux leg
     fails:** inspect the failing leg's `build (linux at glibc floor)`
     or `verify glibc floor and older distributions` log. Re-run the job
     only for a transient runner or container-image pull failure
     (`quay.io`/`docker.io`). For a genuine glibc-floor refusal or
     container verification failure, **never lower or bypass
     `packaging/glibc-floor.txt`**. Because no release or package
     channel has been published, after fixing the cause on `main` the
     operator has two ways forward for the already-pushed signed
     `v0.17.0` tag:
     - **Move the signed `v0.17.0` tag to the fixed commit on `main`**
       (delete and force-push the signed tag to trigger `release.yml`
       for `v0.17.0` again): keeps the `0.17.0` version number and
       release notes intact, at the cost of rewriting a public git tag
       ref (any clone or mirror that already fetched the old `v0.17.0`
       tag sees a moved tag) **and** leaving the failed run's passing
       legs as a second, never-released set of attested artifacts
       recorded under `v0.17.0` alongside the re-run's attestations.
     - **Leave `v0.17.0` untouched (unpublished) and cut `v0.17.1`**
       from the fixed commit: preserves git tag immutability and keeps
       any never-released attestations isolated to the unpublished
       `v0.17.0` tag (giving `v0.17.1` a single clean attestation set),
       at the cost of burning `v0.17.0` as an unreleased tag and running
       a new patch-release preparation (`Cargo.toml`, `Cargo.lock`,
       witness digests, release notes, handoff, and profile patch for
       `0.17.1`).
     The house rules do not prescribe one option over the other; the
     choice is the operator's.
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
