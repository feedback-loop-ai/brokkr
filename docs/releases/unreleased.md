# Unreleased

Changes merged since v0.16.1 that the next release's notes carry.

## Added

- **Antigravity CLI `--conversation` rejoin launch built (not switched on)**
  (#1227, decision 0075 addendum of 2026-11-27, proposed). `brokkr driver agy`
  now declares `resume` offer receipt and rejoins a kept conversation through
  the shared resume machinery (`resume_gate`, `version_qualifies`,
  `LaunchPlan`, `LaunchHold`, `Confirmation`, and `LaunchTerminal`) when an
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
  `docs/examples/adapters/agy.json` keeps `resume.stream-work-site.status` at
  `"unsupported"` and the engine offers agy seats no session by default until a
  live rejoin through the driver is measured (slice 3)
  ([provider adapters](../guides/provider-adapters.md#antigravity-cli-a-trusted-harness)).

- **Antigravity CLI work seats keep rejoin state and record `root_session`**
  (#1227, decision 0075 addendum of 2026-11-26, proposed). `docs/examples/adapters/agy.json`
  now declares `record_kinds.root_session: "agy-conversation"` with
  `resume_shape: "stream-work-site"` (status still `"unsupported"`). After a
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
  seats are unchanged, and every offered session is still
  refused before launch because `--conversation` rejoin is not built yet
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
