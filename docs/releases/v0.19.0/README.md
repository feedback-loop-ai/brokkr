# v0.19.0 “Gungnir”: release preparation handoff

This directory is the release manager's handoff for v0.19.0. It records
what the candidate holds, what was checked and what is still pending.
Tagging, publication, channel updates and the organization-profile edit
are the operator's.

## Version and commits

| | |
|---|---|
| Version | `0.19.0` (tag `v0.19.0`), named “Gungnir” |
| Previous published release | `v0.18.0` “Svalinn”: tag object `0d8371a970`, commit `04b438747cf48b809e18e49827b3cf036023afcd`, published on GitHub 2026-12-09, not a draft or prerelease |
| Base of the candidate | `28252c4d28397f9c59cb78835f806d482014d2c2` (`main` after #1676) |
| Notes range | `v0.18.0..28252c4d28`, 21 commits, 2026-12-08 to 2026-12-12 |
| Candidate | the one commit on `28252c4d28` that adds this file |
| Release notes | [`docs/releases/v0.19.0.md`](../v0.19.0.md) |

At preparation, `main` on `feedback-loop-ai/brokkr` had moved past the
base (`28252c4d28` is an ancestor of it), and no `v0.19.0` tag existed
on the remote. Commits merged after `28252c4d28` are not in these notes.

## What the candidate changes

- **Version sources.** `Cargo.toml`'s workspace package and its nine
  path-dependency versions move from `0.18.0` to `0.19.0`;
  `cargo update --workspace --offline` moved only the eleven local
  package entries in `Cargo.lock`: the ten published crates and the
  unpublished `brokkr-seatbelt-probe` (`publish = false`), which shares
  the workspace version. No registry dependency changed.
- **Re-blessed digests.** The engine version is part of a compiled
  manifest's identity, so every bundle digest moves with the bump and
  nothing else does:
  - `crates/brokkr-runtime/tests/witnesses.json`: the 19 `bundles`
    digests, measured from the 0.19.0 compiler. The `tables` digests do
    not include the engine version and are unchanged.
  - `crates/brokkr-runtime/tests/chains.rs`: the golden standalone
    manifest's canonical JSON (`"engine":"0.19.0"`) and its digest. The
    fixture's shape comes from `b0d6f05a9b` (engine 0.17.0); its pinned
    bytes and digest carry the current engine version, and the comment
    above them now says so.
- **Notes.** `docs/releases/v0.19.0.md`, and `docs/releases/unreleased.md`
  reset to empty sections for the release after it.
- **Documentation**, reconciled below.
- **Organization profile patch**, [`organization-profile.patch`](organization-profile.patch).

No product code, frozen contract bytes, fixtures, `reference/`,
`policy/phase-machine.json` or decision rulings change.

## Documentation audit

| Target | Result | Evidence |
|---|---|---|
| `README.md` | changed | The "New in" link and the release-notes card name v0.19.0 “Gungnir”. The harness list and claims still hold. |
| `ARCHITECTURE.md` | changed | The PostgreSQL migration text names its eight tables as `migrate`'s emptiness probes, not the whole schema; `journal verify-backup` is excluded from the commands that still open `forge.db`. The harness diagram and driver section name opencode and pi (nine `AdapterKind` variants in eight driver modules, matching `crates/brokkr-drivers/src/drivers/`); the store section states the Slice 2B `--store` reach, locks and PostgreSQL schema 4 and what still opens `forge.db`; decision 0138's slice 2 (private Git), signed recovery bundles, junctions, gate delta reads, approvals and the harness major-version refusal are described. |
| `CONTRIBUTING.md` | unchanged | No version references and no removed command spellings. |
| `docs/guides/quickstart.md` | changed | `brokkr --version` and `doctor` samples print 0.19.0. |
| `docs/guides/versioning.md` | changed | Current-version statements say 0.19.0 and link these notes. "Tagged `v0.17.0` and `v0.18.0` both wrote `seat-record/v8`" is history and stays. |
| `docs/guides/dispatching.md` | changed | The private-Git section no longer says the dispatcher creates worktrees; decision 0138's later slices build that. Recovery now says which commands take `--store <target>` on `fs:` and `postgres://` (`queue dispatch`, `runs`, `resume`, `queue list`) and that `queue dispatch status`, `set-bound` and `queue sweep` act on a SQLite journal only (their arguments carry no `--store`). |
| `docs/guides/dsh-console.md` | changed | The bundled console (`extensions/dsh/brokkr-console/lib/host/brokkr.js`) still calls the flat spellings #1639 removed, first `realms --json`; the guide now warns that it does not work against 0.19.0 until the plugin migrates. The plugin itself is not changed by this candidate. |
| Other `docs/guides/` | unchanged | The feature pull requests already document `--sign-key`/`verify-backup` (journal-and-verification), `junction` and `gate_read` (recipe-authoring), and opencode and pi (provider-adapters). No other guide tells the reader to type a removed flat spelling; the quickstart's "none of … the old flat spellings" about completions stays true. |
| `packaging/README.md` | unchanged | Its versions are "live from" history (decision record), not the current release. |
| `recipes/release/README.md` | changed | Its example commission names v0.19.0. |

A search of the configured targets for `0.18.0`, `0.18` and “Svalinn”
after these edits finds only the historical `versioning.md` sentence
above.

## Checks

| Check | Status | What ran |
|---|---|---|
| format | **passed** | `cargo fmt --all -- --check` |
| clippy | **passed** | `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` |
| tests | **pending** | `cargo test --workspace --all-features --locked` has not yet passed in one full run on the candidate; CI's full run on the final head, or a host run, is required before tagging. Recorded separately, and not a substitute: (1) before the candidate was committed, the run's verify phase ran `cargo test --workspace` over the candidate tree and passed (46 test-result summaries, none failing); (2) every package and test target was run with `--all-features --locked` in per-package invocations, doctests included, and passed, except one test in each of two `it` binaries under full parallel load (`journal_ports_parity::slice2b_b5::b6_item4_zero_row_lift_round_scoping_live_wait_reload_and_typed_readers` in brokkr-runtime, `route_overlay_driver::a_compiled_declaring_adapter_binds_its_route_overlay_at_the_private_context` in brokkr-cli); each passed alone, and each whole binary then passed on its own (brokkr-runtime `it`: 365 passed; brokkr-cli `it`: 1424 passed, 5 ignored). The brokkr-runtime `it` binary exercises both re-blessed witnesses (`witnesses.json` and the `chains.rs` golden manifest), so its passing run covers them. (3) After this round's documentation edits, `bash scripts/docs-lane.sh run`, the tests that read documentation, passed (258 and 22 passed, 0 failed). |
| self bundle | **passed** | `cargo run --locked -p brokkr-cli -- library compile --bundle recipes/self` (policy sweep: 48 valuations, 0 unruled) |
| verify bundle | **passed** | `cargo run --locked -p brokkr-cli -- library compile --bundle recipes/verify` (policy sweep: 16 valuations, 0 unruled) |
| release binary | **passed** | `cargo build --release --locked -p brokkr-cli`; `brokkr --version` prints `brokkr 0.19.0`. The size gate is CI's: only the pinned glibc-floor build is comparable to the 80 MB ceiling in `quality/binary-size.json`. |
| exact coverage | **pending** | `bash scripts/coverage-exact.sh`, in CI or host validation, on the final candidate. Required before tagging; the gate is not lowered. |
| remote CI | **pending** | All applicable jobs on the final pull-request head: Linux, MSRV, licenses, audit, packaging and exact coverage, and the macOS build. The macOS test shards are waived for this release by the operator (2026-12-11); they fail on `main` since at least `b41e37d0cb`, and the notes' Known issues name them. The release workflow's own dependency on them is a pending operator issue: see [macOS shards and the release workflow](#macos-shards-and-the-release-workflow). |

## Extensions

### Workflow toolchain agreement: passed

`rust-nightly-version.txt` holds `nightly-2026-09-05`. The coverage
jobs in `.github/workflows/ci.yml`, the release admission's `exact
release coverage` job in `.github/workflows/release.yml` and
`scripts/coverage-exact.sh` each read the toolchain from that file; none
of the four files changed between `v0.18.0` and `28252c4d28`. The
stable compiler (`rust-toolchain.toml`, 1.98.0) and the MSRV (1.89.0)
are separate pins and also unchanged.

### Frozen contracts: passed

`git diff v0.18.0 28252c4d28` over `contracts/`, `fixtures/`,
`policy/phase-machine.json` and `reference/`:

- Added: `contracts/gate-read.v1.schema.json` (#1656, decision 0154) and
  `contracts/seat-record.v9.schema.json` (#1630, decision 0035's
  addendum).
- Modified: `contracts/README.md` only, gaining the sections for those
  two files and moving the "superseded for new runs by" pointer from
  `seat-record.v8` to `v9`.
- No existing schema, fixture, `reference/` file or byte of
  `policy/phase-machine.json` changed.

Migration: `gate-read/v1` is optional provenance on `effect/requested`
at `event_schema` 1, written only when a seat declares `gate_read`.
`seat-record/v9` is what new records are written as; `v8` and the older
readers still decode. The notes' "Upgrade and compatibility" section
states both.

## Organization profile

- Repository `feedback-loop-ai/.github`, path `profile/README.md`, base
  commit `ef82b3a8531e0a558b59512bf9b38a6abaa00ea5` (its default
  branch's head at preparation).
- Patch: [`organization-profile.patch`](organization-profile.patch). It
  changes the Brokkr row's state from “v0.18.0 “Svalinn”” and its tag
  link to v0.19.0 “Gungnir”. `git apply --check` accepts it on the base.
- Checked and left unchanged: the whole file's other Brokkr references
  — the intro, the quickstart command (`brokkr run … && brokkr runs
  inspect`, nested spellings), the quickstart and decision-record links
  to `main`, the Homebrew tap row, the retired Scoop row and the
  "drives `claude`, `codex`, `dsh`, or `agy`" line, which names
  representative harnesses rather than all of them (opencode and pi are
  provisional and never a gate). Other projects' rows are untouched.
- Apply only after publication is verified.

## macOS shards and the release workflow

The operator's 2026-12-11 ruling waives the macOS test shards for this
release, the tag included. `.github/workflows/release.yml` does not
read that ruling: its `test (macos-latest)` verdict job (`macos-tests`)
passes only when every macOS shard succeeded, `build` needs
`macos-tests`, and `publish` needs both `build` and `macos-tests`. With
the shards failing as they do on `main`, a `v0.19.0` tag would build no
archive and publish nothing.

**Pending operator issue:** decide how the release workflow honours the
waiver for this tag, for example by a reviewed change to its admission,
or by making the shards pass. This candidate changes no workflow. Any
check of the shards on the merged commit belongs after the merge and
before the tag (step 3 below).

## GitHub release description

`release.yml` publishes the GitHub release with
`generate_release_notes: true` and a fixed generic `body`, so the
published release carries neither the “Gungnir” title nor this
release's description. After the workflow publishes, the operator
applies them (step 5 below): the release title `v0.19.0 “Gungnir”`, and
as its description the text of `docs/releases/v0.19.0.md`, the
"Removed" migration table of old and new command spellings included,
with its repository-relative links made absolute to the tag
(`https://github.com/feedback-loop-ai/brokkr/blob/v0.19.0/docs/…`) so
they resolve on the release page. Then check the published page shows
that title, the migration table and working links.

## Remaining steps, in order

All pending; none has been done by this preparation.

1. Open the pull request for the candidate commit, signed, and let
   every applicable remote CI job pass on its final head, exact coverage
   and the full workspace test run included (macOS test shards waived).
2. Merge it.
3. Resolve the release workflow's macOS admission (the pending operator
   issue above), and run any check of the merged commit you require
   there, before tagging.
4. Tag `v0.19.0` on the merged commit (the operator has approved the
   release and the tag).
5. Let the release workflow publish the GitHub release; check its four
   platform archives, Linux deb and rpm packages, `SHA256SUMS` and
   signed build provenance. Then apply and verify the title and
   description (see [GitHub release description](#github-release-description)).
6. Check that crates.io serves 0.19.0 for all ten published crates.
7. Check that the signed apt and rpm Pages repositories index the new
   packages.
8. Merge the generated Homebrew and Nix channel pull requests and check
   their versions and digests against the release manifest.
9. Apply `organization-profile.patch` to `feedback-loop-ai/.github`
   (rebasing it if its base moved) and check the live profile shows
   v0.19.0 “Gungnir”.
