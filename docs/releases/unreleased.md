# Unreleased

Changes merged since v0.16.1 that the next release's notes carry.

## Added

- **Antigravity CLI boxed work-seat rejoin switched on beside the unboxed one
  on 1.5.20** (#1492, slice 4 of #1227, decision 0075 addendum of 2026-12-01,
  proposed).
  - *For lane operators:* a boxed Antigravity CLI work seat (`boundary:
    "namespace"`, `hands: "boxed"`) on Linux now continues its kept
    `agy-conversation` on a return visit on Antigravity CLI `1.5.20`, beside
    the unboxed work seat (twelfth measurement, turns `l4-03` to `l4-10`,
    `l4-13` and `l4-14`). The boxed standing does not read network or binds —
    the box's reach is the engine's and is rebuilt on every visit from the
    site, so a boxed seat with toolchain binds rejoins under it — while the
    twelfth measurement ran with no network and no binds, so a boxed rejoin
    with either is not measured. Neither standing is widened to any third
    standing or macOS.
  - *For adapter authors:* `record_kinds.resume_shape` now accepts either a
    single shape name or a non-empty list of distinct declared shape names (a
    string and a one-member list parse to the same declaration and behave the
    same, but an adapter's digest is of its source bytes so the two spellings
    pin differently and a run started under one does not get its offer under
    the other; the loader refuses an empty list, a repeated name, or an
    undeclared name via `RootShapeUnmet`, which gains `Empty` and
    `Repeated(String)`, and `resume_shape` is still never serialized).
    `docs/examples/adapters/agy.json` names both `stream-work-site` and
    `stream-work-site-boxed`, adds `resume.stream-work-site-boxed` (`supported`
    at exact `1.5.20`, `work`, `namespace`, `boxed`, with its own evidence and
    limitations) and its Linux boxed resume MCP isolation row. Version matching
    stays exact per shape, the engine's offer and the drivers' `resume_gate`
    now share one covering check (`brokkr_protocol::adapter_data::resume_shape_covers`,
    checking `classes` for `"work"` beside `boundaries` and `hands`), the
    engine and `agy` driver pair each standing strictly with its own shape name
    and with the launch's actual hands, and for any adapter declaring
    `record_kinds.resume_shape` the engine narrows the driver's resume
    assessment to its named `supported` shapes whatever its driver (rules R5
    and R6): if a built-in driver (`claude`, `codex`, `dsh`, `lanetally`) uses
    an adapter declaring `record_kinds.resume_shape` while also declaring that
    driver's own shape without naming it, the v7 rule still offers its built-in
    root while the narrowed assessment omits that shape so the driver declines
    cold with `unsupported-resume` (failing closed; no shipped adapter is such
    an adapter). As a change from slice 3, because the standing selects which
    shape is asked about, an unlisted standing or absent marker with a
    non-empty assessment now declines cold with `restrictions-unavailable`
    (even when the assessment holds `stream-work-site` at a status other than
    `supported`, where slice 3 journaled `unsupported-resume`), while
    `unsupported-resume` remains the token for an absent or empty assessment
    and for a listed standing whose paired shape is absent or not `supported`.
  - *Breaking change to an unreleased item:*
    `brokkr_protocol::adapter_data::AGY_REJOIN_STANDINGS` (re-exported by
    `brokkr_drivers::adapters`) replaces `AGY_REJOIN_STANDING` at both paths
    (the singular constant had shipped in no release and is removed), pairing
    each measured agy standing with its resume shape name in one place
    ([provider adapters](../guides/provider-adapters.md#antigravity-cli-a-trusted-harness)).

- **The Antigravity CLI example's rejoin moves to 1.5.20** (#1227, decision
  0075 addendum of 2026-12-01, proposed). `docs/examples/adapters/agy.json`
  now stands at Antigravity CLI `1.5.20`: the `stream-work-site` identity, its
  evidence members, the limitation naming the version and the resume MCP row
  rest on the eleventh measurement (`l4-01`, `l4-02`, `l4-11`, `l4-12`, with
  the seventh and ninth measurements the shape already cited). It moves because
  `agy` updated itself from `1.5.19` to `1.5.20` on the measuring host on
  2026-11-30, the day after the tenth measurement, and the version is matched
  exactly, as before: by that rule a `1.5.19` shape is declined there. The
  standing is unchanged: unboxed work seats on Linux.

- **Antigravity CLI unboxed work-seat rejoin switched on, first for 1.5.19**
  (#1227, decision 0075 addendum of 2026-11-29, proposed). The engine now offers an
  Antigravity CLI work seat its own kept `agy-conversation` root only at the
  measured unboxed standing (`boundary: "not applicable"`, `hands: "none"`)
  when the seat's adapter declares `record_kinds.root_session` and a
  `supported` `resume_shape` covering the site's class, boundary, and hands,
  while keeping decision 0030's flat session id and built-in driver root kinds
  closed to agy (and keeping Qoder closed on every road). The unboxed standing
  limit is held by the engine at the offer and by the `agy` driver at the
  launch (rule R6: offered a conversation at any other standing, or with
  either marker absent, the driver declines cold, by whatever command and under
  whatever adapter text it was reached, with `resume_refusal:
  "restrictions-unavailable"` where the assessment itself would have enabled
  the rejoin and with the shared gate's own token where it would not): an adapter's declaration can narrow it
  and does not lift it. At this slice `docs/examples/adapters/agy.json`
  set `resume.stream-work-site` to `"supported"` for Antigravity CLI
  `1.5.19` (`work`, `not applicable`, `none`, Linux), recorded all four evidence
  axes from the tenth measurement (`l3-01` through `l3-06`, with the seventh
  and ninth measurements) plus its `limitations` (the version has since moved,
  entry above), and added the strict MCP
  isolation row for `{"resume": "stream-work-site"}` without hands so bundles
  seating an unboxed agy work seat compile (a boxed agy seat compiled without
  it). At slice 3 only the unboxed standing was switched on (a boxed agy rejoin was
  subsequently measured and switched on by slice 4, entry above); inline
  adapterless seats, older libraries without `record_kinds` or the standing's
  paired `supported` shape, and any third standing are offered nothing and
  launch cold with no notice (while an unlisted standing reached by another
  command is declined cold by the driver with `resume_refusal:
  "restrictions-unavailable"`, rule R6); another installed `agy` version (including
  after a self-update) is declined cold by the driver's gate with
  `unverified-harness` until the new version is measured
  ([provider adapters](../guides/provider-adapters.md#antigravity-cli-a-trusted-harness)).

- **Antigravity CLI `--conversation` rejoin launch built (slice 2; switched on by
  slice 3, above)**
  (#1227, decision 0075 addendum of 2026-11-27, proposed). `brokkr driver agy`
  now declares `resume` offer receipt and rejoins a kept conversation through
  the shared resume machinery (`resume_gate`, `version_qualifies`,
  `LaunchPlan`, `LaunchHold`, `Confirmation`, and `LaunchTerminal`) when,
  since slice 3 (above), the standing is boundary `not applicable` and hands
  `none` (rule R6; a covered standing other than that is declined cold) and an
  enabling assessment covers the site's boundary, hands, MCP isolation, every
  required `owned_target` coordinate (strictly `provider_id`,
  `persistence_locator`, and `persistence_home`), a present non-empty
  `originating_harness_version`, `agy --version`, and unmasked resumed launch
  rows (declining cold with `unverified-harness` before locking or restoring
  if bindings would rewrite either resumed row form): it acquires an exclusive
  advisory lock (`.rejoin.lock`) for the whole of restore, turn, keep, and
  cleanup, restores kept non-empty `conversation.db` and `brain/` whole into
  the fresh engine HOME (operator-only `0700`/`0600`, refusing a zero-byte
  database on both keep and restore, reusing slice 1's bounds and no-symlink
  checks, rolling back partial writes on failure), takes the live `rejoin/`
  out of the live path by one rename before spawn (putting it back by one
  rename only if the rejoin is never confirmed), re-runs workspace admission as
  the last check before spawn, composes all restrictions fresh (HOME, gate
  hook, MCP set, `--settings`), launches with `--conversation <id>`, confirms
  `init.conversation_id` on the first stdout line (stopping on any stray,
  non-UTF-8, malformed, or non-`init` first line immediately as unsettled
  without keeping or recording it), counts only the turn's own `step_update`
  token sums on confirmed rejoins while keeping cold step-row decoding
  unchanged, publishes `persistent: true` only alongside the kept transcript
  address, and after a confirmed rejoin either stages and renames the turn's
  end state whole into the live `rejoin/` path or leaves the live path empty
  (publishing `persistent: false` with `root_session` whenever a confirmed
  rejoin is not refused to start, while a confirmed rejoin refused to start
  because the pinned model was substituted or unconfirmed emits no
  `harness-started` row and keeps nothing; unremoved set-aside directories
  stay under non-live names for `#1323`). Every decline runs cold with no
  `--conversation` and records a bounded `resume_refusal` token.
  At slice 2 `docs/examples/adapters/agy.json` kept
  `resume.stream-work-site.status` at `"unsupported"` and the engine offered
  agy seats no session until a live rejoin through the driver was measured;
  slice 3, above, measured it, set the status to `"supported"` (for 1.5.19
  then, 1.5.20 now) and
  switched the offer on at the unboxed standing
  ([provider adapters](../guides/provider-adapters.md#antigravity-cli-a-trusted-harness)).

- **Antigravity CLI work seats keep rejoin state and record `root_session`**
  (#1227, decision 0075 addendum of 2026-11-26, proposed). `docs/examples/adapters/agy.json`
  now declares `record_kinds.root_session: "agy-conversation"` with
  `resume_shape: "stream-work-site"` (status `"unsupported"` at slice 1;
  slice 3, above, sets it to `"supported"`, now at 1.5.20). After a
  declaring work turn, `brokkr driver agy` keeps `conversations/<id>.db` and
  `brain/<id>/` operator-only (`0700`/`0600`) under
  `~/.local/state/brokkr/agy-conversations/<id>/rejoin/` (bounded at 128 MiB,
  4,096 entries and 16 directory levels) and records a `harness-started`
  checkpoint with `root_session` (`kind: "agy-conversation"`, the conversation
  UUID, the version from `agy --version`, and `persistent: true` only when kept
  whole; an unsuccessful version probe or a masked candidate omits the row
  entirely). When an emitted `root_session`'s rejoin keep fails because a part
  is missing, unreadable, non-regular, over a bound, changed underfoot, or
  carries a bound secret value, rejoin persistence is refused (`persistent: false`
  on that emitted `root_session`, never `persistent: true`) and cleanup of staged
  files is attempted; an unlink I/O failure can leave a partial `rejoin/`
  directory on disk even though persistence is refused. Keeping guards against accidents
  (partial, linked, non-regular, over-bound, secret-bearing, or unpinned state)
  and promises no outcome against a same-user process modifying the engine HOME
  or kept tree during the keep (operator rulings of 2026-11-25 and 2026-11-26).
  Probes, gate seats, turns whose
  `init` did not confirm the pinned model, turns without a UUID, and undeclared
  seats are unchanged. At slice 1 every offered session was still refused
  before launch because `--conversation` rejoin was not built yet; slice 2,
  above, built it and slice 3 switched it on at the unboxed standing
  ([provider adapters](../guides/provider-adapters.md#antigravity-cli-a-trusted-harness)).

- **`brokkr stats graph` draws the recipe's delivery graph above the aligned
  tables** (#1145, decision 0129, accepted 2026-11-28). Without `--json`,
  `brokkr stats graph` now prints the recipe's delivery graph in the run
  rail's grammar first — using the TUI's shared painter, with arrows for
  taken links, return arcs for taken back rules (nested and split across
  folds), roads down to terminals beneath the row, never-fired rules and a
  legend — followed by main's aligned states and rules tables and footer
  lines (#1167) unchanged. Both parts read width once through
  `Width::Stdout`: any positive narrow width is fitted by the drawing (capped
  at 1000, else 100 columns when piped or unreadable) while the tables keep
  their 20-column floor (else 80). A recipe that does not compile and that no
  run carries prints its refusal and empty tables with no drawing above them.
  That fit is exact for the text `tui/width_tests.rs` binds; text whose width
  depends on its neighbours is accepted debt (decision 0129, #1475).
  `brokkr-view` re-exports `Place`, `State`, `Link` and `RuleKind`; `--json`,
  `GRAPH_VIEW_VERSION` and the TUI's snapshots do not change; the shared
  painter clamps a run-rail label by display width alone
  ([the read surfaces](../guides/read-surfaces.md#brokkr-stats-graph--one-recipes-delivery-graph)).

## Changed

- **Decision 0009's `<engine> driver <kind> [--] ...` argv convention now has one canonical parser across protocol, runtime, and CLI** (#1481, #1540). `brokkr_protocol::adapter_data::DriverDispatch::parse` is the single parser shared by protocol pin checks, runtime dispatch, and `brokkr driver`. `<kind>` must be non-empty and must not start with `-`: `brokkr driver -- <kind> ...` and hyphen-prefixed tokens before `<kind>` parse as `Raw` and are refused by the CLI with exit code 2 (control and format characters in the rejected token are escaped in the diagnostic). `brokkr driver --help` and `brokkr driver -h` continue to print driver help and exit 0, while `--help` or `-h` after `<kind>` passes through as driver payload.
- **Published Linux release binaries now run on glibc 2.28 and later** (before, glibc 2.39; #1530). Both Linux legs (`x86_64` and `aarch64`) build offline inside digest-pinned `manylinux_2_28` containers with the pinned Rust toolchain mounted read-only, check the binary against the single recorded floor in `packaging/glibc-floor.txt` (`scripts/glibc-floor.sh`), and exercise it under `--network none` inside pinned `ubuntu:22.04` and `almalinux:8` containers (`scripts/linux-release.sh verify`) before packaging or attestation. On `x86_64`, `--version` was measured on Ubuntu 20.04, Ubuntu 22.04, Debian 12, Rocky Linux 8 and Rocky Linux 9; CI's `release-binary` job runs the same build and checks on hosted `ubuntu-24.04` on every pull request. Not covered here: static musl binaries (deferred to a later story) and a host measurement on `aarch64` (first run at the tag, held there by the release workflow's own floor and container checks).
- **`brokkr doctor` no longer calls a provider's binary "not found" when it is there**:
  a binary that refuses its version probe, prints no version, cannot be started or
  never answers gets a line naming where it was found and what the probe saw, its
  first standard-error line escaped, and only a missing binary keeps the install
  hint (#515).
- **Every namespace box raises its soft open-file limit to 65536, within the
  hard limit it inherited, as it is made** (Linux). A box used to inherit the
  user manager's soft limit, often 1024, and a verifier's `cargo test` inside
  it failed under load with `Too many open files (os error 24)`. The hard limit
  is never touched, no limit is ever lowered, the engine's own process keeps
  its limits, and a box whose limit cannot be raised starts as before (#1239).
- **Workflow, local action, and Renovate configuration files are pinned by SHA-256 digest** (#1417,
  operator ruling 2026-11-27). Every file under `.github/workflows/` and
  `.github/actions/` (with every path component restricted to ASCII
  `[A-Za-z0-9._-]+`, never `.` or `..`), together with `.github/renovate.json5`
  and `.github/renovate-global.json5` (which names `.github/renovate.json5` via
  `configFileNames` so Renovate reads only the pinned repository configuration),
  is recorded in
  `.github/workflow-digests.txt` and checked
  by the `workflow_digests` guard. Contributors editing any workflow, local
  action, or Renovate configuration must refresh `.github/workflow-digests.txt`
  in the same change with `bash scripts/refresh-workflow-digests.sh` and
  describe the change in their pull request
  ([CONTRIBUTING.md](../../CONTRIBUTING.md#7-workflow-closed-form)).
- **A built-in driver that declares no `resume` (exec, Qoder) refuses an offered one** (#1190).
- **`brokkr doctor` names the model id behind each alias** (#1204).
  Provider and agent lines print each alias with its id, and an `info`
  line names an adapter id that differs from the one this release's
  `init` writes; doctor still never edits the adapter file.
- **`brokkr init --cli` names several agent CLIs** (#1203).
  `--cli claude,codex,dsh` hires the seats from the first, writes each
  other one's adapter file as `init --cli <that one>` writes it, and
  refuses a CLI named twice; a single `--cli` writes what it did.
- **`journal backup`'s refusal of an inventory past the bound no longer reads as if the file were already at the destination** (#945).

## Fixed

- **On macOS dead sessions' trees in the engine's temporary directory are
  reaped again** (#1504, decision 0043 addendum of 2026-12-01, proposed).
  The walk to that directory from `/` followed no link, and macOS spells a
  user's temporary directory through `/var`, a system link, so every run
  start, sweep and dry run kept it whole and said so. On macOS that walk now
  passes a link in `/` that root owns, in a `/` that root owns and group and
  others cannot write, and that reads `private/` and its own name; every
  other link refuses as before, and Linux is unchanged. The failure to reap
  never shipped in a release.
