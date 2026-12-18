# v0.20.0 “Bilskirnir”: release preparation handoff

This handoff records the release candidate prepared for v0.20.0 and what
remains for the operator. The candidate is prepared in this worktree only;
tagging, publication, channel updates and the organization-profile edit
have not been done.

## Version and commits

| | |
|---|---|
| Target | `0.20.0`, named “Bilskirnir”, tag `v0.20.0` when published |
| Previous published release | `v0.19.0` “Gungnir”: annotated tag object `45f207e1ee8f4c7d2db2ff1edc78970c5d350e0c` peeling to commit `59bd15dc72a2b0af2b3b7b0b4e48bce37bcdf7e8`; GitHub release id 481470919, `draft: false`, `prerelease: false`, `published_at: 2026-12-14T11:29:39Z` |
| Repository default branch | `main` on `feedback-loop-ai/brokkr`, at `6d62a1e22760a9d9dfcc7f081b51272d3ce702f5` at preparation |
| Candidate base | `6d62a1e22760a9d9dfcc7f081b51272d3ce702f5` (`main` after #1732) |
| Notes review range | `59bd15dc72a2b0af2b3b7b0b4e48bce37bcdf7e8..6d62a1e22760a9d9dfcc7f081b51272d3ce702f5`, 9 commits from 2026-12-14 to 2026-12-18 |
| Candidate | three commits on `6d62a1e22760a9d9dfcc7f081b51272d3ce702f5`: `4a9fecfcf5a75dc5c8d2d2fc50981f7af7403c76` (version bump, witness re-bless, release notes, handoff, organization-profile patch and reconciled guides), its follow-up commit adding decision 0174 and the reader-window reconciliation, and a docs-only follow-up correcting this handoff's test command so the layering test-target gate can read it |
| Release description | [`docs/releases/v0.20.0.md`](../v0.20.0.md) |

Remote state checked with the workspace tool: `git ls-remote origin
refs/heads/main` returned the base commit, `git ls-remote --tags origin`
carried `v0.19.0` as annotated tag object `45f207e1…` and no `v0.20.0`
tag, and the GitHub API showed the v0.19.0 release published (not draft,
not prerelease). The local checkout had no `v0.19.0` tag until it was
fetched for this preparation.

## What the candidate changes

- **Version sources.** `Cargo.toml` moves `[workspace.package].version`
  and all ten internal path-dependency version entries (the workspace lists
  twelve packages: eleven published crates and unpublished
  `brokkr-seatbelt-probe`) from `0.19.0` to `0.20.0`. `cargo update
  --workspace --offline` moved only the twelve local package entries in
  `Cargo.lock`; no registry dependency changed.
- **Re-measured derived identities.**
  - `crates/brokkr-runtime/tests/witnesses.json`: all 19 `bundles` digests
    were re-blessed with `BROKKR_BLESS=1` against the 0.20.0 compiler. The
    engine version enters every compiled manifest; `recipes/release` also
    moves because its `README.md` example commission now says v0.20.0. The
    `tables` and `charters` sections did not move.
  - `crates/brokkr-runtime/tests/chains.rs`: the golden standalone
    manifest's canonical JSON now carries `"engine":"0.20.0"` and its
    digest is `b51aa11dad32fe624aa410c1aa000d6dd17b37b2d5896672228ba8aa6a4cdeff`;
    the comment above says the current engine version is 0.20.0. The
    fixture files' own hashes are unchanged.
  - No other derived identity moved. Older literal engine strings in store
    test fixtures are historical inputs, not version-derived digests.
- **Notes and handoff.** Added `docs/releases/v0.20.0.md`; reset
  `docs/releases/unreleased.md` to the clean post-release sections
  (`Added`, `Changed`, `Fixed`) for changes merged since v0.20.0.
- **Reader-window lifecycle extension (decision 0174).** The follow-up
  commit adds
  `docs/decisions/0174-extend-seat-record-dialect-and-provider-wait-reader-windows-to-0-21.md`
  as accepted and built under the operator's 2026-12-18 ruling, extending
  all eleven `0.19`-expiring journal reader windows (`seat-record` v1–v8,
  `brokkr.dialect` v1–v2 and `provider-wait/v1`) through `0.21`. Decision
  0143 gains `Superseded in part by: 0174` and its nine `Extends the reader
  of:` lines move to 0174's eleven lines, so no extension header is unused.
  `docs/decisions/README.md` gains the 0174 row, and
  `docs/guides/versioning.md` moves all eleven `Reader until` cells and the
  `seat-record/v8` prose to `0.21 (decision 0174)`. The release notes record
  decision 0174 and the preserved journal readability in the upgrade and
  contracts sections.
- **Documentation reconciliation**, listed in the audit below.
- **Organization profile patch**, [`organization-profile.patch`](organization-profile.patch).

No file under `contracts/`, `fixtures/`, `policy/phase-machine.json` or
`reference/` changed. No product source under `crates/*/src/` changed, and
no host or operator path was written into the tree. Decision files changed
only by adding 0174 and by the 0143 back-pointer with its superseded
extension header lines; no decision status changed.

## Reader-window lifecycle extension (decision 0174)

At workspace version 0.20.0,
`contract_lifecycle::windows::every_reader_window_and_retirement_obeys_ruling_three`
failed with 11 findings, one for each journal reader row still stating
`Reader until 0.19` in `docs/guides/versioning.md`:

- `contracts/seat-record.v1.schema.json` through `seat-record.v8.schema.json`
  (eight rows);
- `contracts/dialect.v1.schema.json` and `dialect.v2.schema.json`;
- `contracts/provider-wait.v1.schema.json`.

The operator ruled on 2026-12-18 to extend all eleven reader windows through
`0.21` by a docs-only decision under decision 0082 ruling 3, matching
decision 0143's precedent (`0.17 -> 0.19` ahead of `v0.18.0`). Decision 0174
is accepted and built; no frozen contract byte and no product source changed.
On this candidate the `contract_lifecycle` tests pass with zero findings.

## Documentation audit

Every target named by the Release configuration was checked against the
implementation and the v0.19.0 baseline; the table says what the candidate
changed and why.

| Target | Action | Evidence |
|---|---|---|
| `README.md` | edited | Navigation label and release-notes card now point at `docs/releases/v0.20.0.md` and name “Bilskirnir” with the HTTPS server, per-realm queues and harness headline. |
| `ARCHITECTURE.md` | edited | Storage section now describes `brokkr-store-http` and `brokkr serve`, HTTPS store selection and token resolution, SQLite queue v9 and PostgreSQL schema 6 (realm columns, queue merges table, fence and binding tables), hard-link refusal, per-realm turn order and scoped queue verbs, and realm hold as unbuilt. The driver list and examples now include Grok Build and Muse Code and the provisional decisions. The architecture diagram and composition-root sentence already carried `brokkr-store-http` from #1731. |
| `CONTRIBUTING.md` | audited, unchanged | No version references, no removed spellings and no release-specific claim changed in the range. |
| `docs/guides/quickstart.md` | edited | `brokkr --version` and `brokkr doctor` samples print 0.20.0; the stale “until the dispatcher is built” sentence now states the dispatcher's capacity cap and that direct `brokkr run` commands are uncapped. |
| `docs/guides/versioning.md` | edited | Current-version statements and the release-notes link say 0.20.0; the eleven journal reader rows now say `Reader until 0.21 (decision 0174)` and the `seat-record/v8` prose names decision 0174. |
| `docs/guides/dispatching.md` | edited | Added `https://` to the `--store` command list and recovery notes, and stated that `brokkr serve` holds the journal dispatch lock so a local dispatcher stops before the server starts. The per-realm order and scope text was already updated by #1713. |
| `docs/guides/journal-and-verification.md` | edited | Added `https://…` to the storage-target note, replaced the stale “planned through `https://` HttpStore” sentence with the `brokkr serve` / remote-journal reference, and extended the journal-only refusal list to HTTPS. The PostgreSQL merge and notice text was already updated by #1718. |
| `docs/guides/dsh-console.md` | edited | The feature commit already moved the console's verb list and 0.20.0 requirement; the candidate also corrected two stale claims that starting a queued run waits for an unbuilt dispatcher, naming `brokkr queue dispatch` instead. |
| `docs/guides/read-surfaces.md` | edited | The `brokkr queue list` section now states per-realm turn order, active-realm scope, `REALM` labelling and the `--json` `realm` field. |
| `docs/guides/provider-adapters.md` | audited, already current | #1704, #1703, #1720, #1723 and #1732 updated OpenCode 2.5.1, Google AI Ultra, Grok Build, Muse Code and agy 1.5.30 sections, alias tables and options. No stale 0.19-only statement remained. |
| `docs/guides/agent-library.md` | audited, already current | Muse Code's pre-session refusal row was added by #1732; other rows match the adapters. |
| `docs/guides/driver-authoring.md` | audited, already current | Resume-receipt paragraph names OpenCode, pi, Grok Build and Muse Code as #1732 wrote it. |
| `docs/guides/repository-layout.md` | audited, already current | `crates/` row lists `brokkr-store-http`; layout tests confirm every workspace crate and recipe is present. |
| `docs/guides/remote-journal.md` | audited, already current | Added by #1731; checked against `brokkr serve` options, scopes, TLS, `BROKKR_STORE_CA`, `BROKKR_STORE_TOKEN`, dispatch lock and the SQLite-only queue verbs. |
| `docs/guides/recipe-authoring.md` | audited, unchanged | No provisional example adapters are installed there; the resume matrix covers the shipped `adapters/` files and the wager recipes, and its text still matches. |
| Other `docs/guides/` | audited, unchanged | No current-release version, removed spelling or stale feature status found. |
| `packaging/README.md` | audited, already current | #1463 updated the crate count to eleven from v0.20.0 and the publish loop to include `brokkr-store-http`. Verified twelve workspace members with `brokkr-seatbelt-probe` publishing `false` and eleven published crates; `.github/workflows/release.yml` lists `brokkr-store-http` once. |
| `recipes/release/README.md` | edited | Example commission asks to prepare v0.20.0. |
| `docs/releases/unreleased.md` | edited | Reset to the clean post-v0.20.0 template with empty `Added`, `Changed` and `Fixed` sections. |

A follow-up search of the configured living documentation for `0.19.0`,
`v0.19`, `Gungnir`, `0.18.0` and `Svalinn` found no stale current-release
reference outside historical release/evidence/decision records and the
intentional flake-release-history statements noted above. The decision 0174
follow-up rechecked the same targets: only `docs/guides/versioning.md`
changed, moving the eleven reader-window cells and the `seat-record/v8`
prose to `0.21 (decision 0174)`.
The v0.19.0 notes, evidence recordings and released handoff were left as
written.

## Checks

| Release-configuration check | Status | What ran locally or remains pending |
|---|---|---|
| format | **passed** | `cargo fmt --all -- --check` |
| clippy | **passed** | `cargo clippy --workspace --all-targets --locked -- -D warnings` and `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings` on `4a9fecfcf5`; the decision 0174 follow-up changes documentation only |
| tests | **pending** | The commissioned targeted gates pass on the candidate: `contract_lifecycle` and `decisions_index` (61 passed), `cargo test -p brokkr-cli --test it --locked -- --test-threads=16 contract_lifecycle:: decisions_index:: doc_truth:: doc_samples:: private_hosts:: contributing:: ratchets:: suppressions:: workflow_digests::` (235 passed, 0 failed, 1 ignored by design), `witness_digests::` (6 passed) and `chains::` (22 passed). The `layering::test_targets` gates pass on the final candidate as well. The full `cargo test --workspace --all-features --locked` run is left to verification and remote CI per the commission; `contract_lifecycle::windows::every_reader_window_and_retirement_obeys_ruling_three` now passes with zero findings under decision 0174. |
| self bundle | **passed** | `cargo run --locked -p brokkr-cli -- library compile --bundle recipes/self` (policy sweep: 48 valuations, 0 unruled) |
| verify bundle | **passed** | `cargo run --locked -p brokkr-cli -- library compile --bundle recipes/verify` (policy sweep: 16 valuations, 0 unruled) |
| exact coverage | **pending** | `bash scripts/coverage-exact.sh` must run in CI or host validation outside the workspace box before tagging; boundary tests need a namespace the box refuses to nest. The gate is not lowered. |
| release binary | **passed** | `cargo build --release --locked -p brokkr-cli`; `target/release/brokkr --version` prints `brokkr 0.20.0`. The size ceiling is CI's glibc-floor build gate. |
| remote CI | **pending** | All applicable jobs on the final pull-request head, including Linux and both macOS jobs/shards, MSRV, licenses, cargo-deny/audit, packaging, workflow digests and exact coverage. No candidate commit has been pushed. |

Additional local gates run with the release tools on `PATH`:

- `typos --hidden`: passed (no findings).
- `bash scripts/lint-non-rust.sh --seat`: passed (6 of 6 lints clean; shellcheck-actions 8 scripts clean, zizmor clean, 5220 total links checked with 0 errors).
- `quality/ratchet.sh files`: passed.
- `quality/ratchet.sh clones`: passed after rewording repeated release-note prose in the first commit and the copied context prose in decision 0174.
- `git diff --check`: passed.

## Required extensions

### Workflow toolchain agreement: passed

`rust-nightly-version.txt` contains `nightly-2026-09-05`. The two coverage
jobs in `.github/workflows/ci.yml` read it into their toolchain output and
`RUSTUP_TOOLCHAIN`; the `exact release coverage` job in
`.github/workflows/release.yml` does the same; `scripts/coverage-exact.sh`
reads the same file and invokes `cargo +$nightly`. None of those files
changed in content between v0.19.0 and the base except `release.yml`'s
crate-publish list, which added `brokkr-store-http` in #1731; the toolchain
selection code is unchanged. The stable compiler pin (`rust-toolchain.toml`
1.98.0), the CI stable jobs and the MSRV check (`Cargo.toml` `rust-version`
1.89) agree.

### Frozen contracts: passed

`git diff 59bd15dc72a2b0af2b3b7b0b4e48bce37bcdf7e8..6d62a1e22760a9d9dfcc7f081b51272d3ce702f5`
over `contracts/`, `fixtures/`, `policy/phase-machine.json` and
`reference/` is empty. No additive contract version was added, no frozen
byte changed, and no migration note for contract bytes is required. The
candidate changes none of those paths either. Decision 0174 is a docs-only
reader-lifecycle extension under decision 0082 ruling 3; it changes no
contract byte and no product source.

## Organization profile

- Repository: `feedback-loop-ai/.github`, path `profile/README.md`.
- Base commit: `ef82b3a8531e0a558b59512bf9b38a6abaa00ea5`, the head of that
  repository's `main` at preparation (confirmed through the GitHub API and
  an isolated clone under `.forge/release/org-profile`).
- Real-file finding: the remote profile row still read “v0.18.0 “Svalinn””;
  the v0.19.0 profile patch in the previous handoff was never applied there.
  The new patch therefore moves the Brokkr row directly to “v0.20.0
  “Bilskirnir”” and link `https://github.com/feedback-loop-ai/brokkr/releases/tag/v0.20.0`,
  superseding that unapplied patch.
- Whole-file audit: the intro, Brokkr sizing sentence, homebrew-tap row
  (no version), retired scoop row (`v0.10.0` is historical), MCP server
  rows, quickstart command and links to `main`, the representative harness
  list `claude`, `codex`, `dsh`, or `agy` (includes dsh), “Brokkr builds
  Brokkr”, principles, working rules, commitments and footer were checked
  and left unchanged. Other projects' rows and all unrelated prose are
  untouched.
- Patch: [`organization-profile.patch`](organization-profile.patch); verified
  with `git apply --check` on the base commit.
- Apply only after publication is verified; the profile must not announce
  v0.20.0 before the release is live.

## Remaining steps, in order

All of these are pending; none has been done by this preparation.

1. **Open the release pull request** for the two-commit candidate (signed)
   and let every applicable remote CI job pass on its final head, including
   both supported operating systems and the macOS test shards, MSRV,
   licenses, audit, packaging, workflow digests and exact coverage.
2. **Merge** the pull request after review and green remote checks.
3. **Tag `v0.20.0`** on the merged commit; the release is approved by the
   operator, but tagging is the operator's action.
4. **Let the release workflow publish the GitHub release.** Verify the four
   platform archives, Linux `.deb` and `.rpm` packages, `SHA256SUMS` and
   signed build provenance. Then set the release title to `v0.20.0
   “Bilskirnir”` and its body to the text of `docs/releases/v0.20.0.md`,
   making repository-relative links absolute to the `v0.20.0` tag so they
   resolve on the release page.
5. **Verify crates.io** serves `0.20.0` for all eleven published crates:
   `brokkr-core`, `brokkr-store`, `brokkr-store-pg`, `brokkr-store-http`,
   `brokkr-protocol`, `brokkr-hands`, `brokkr-drivers`, `brokkr-view`,
   `brokkr-runtime`, `brokkr-bridge` and `brokkr-cli`.
6. **Verify the signed apt and rpm Pages repositories** index the new
   packages built from the release.
7. **Merge the generated Homebrew and Nix channel pull requests** and check
   their versions and digests against the release manifest.
8. **Apply the organization-profile patch only after verified publication**
   to `feedback-loop-ai/.github` (rebase it if `main` moved), then check
   the live profile row shows v0.20.0 “Bilskirnir”.
