# Unreleased

Changes merged since v0.17.0 that the next release's notes carry.

## Added

- **Antigravity CLI (`agy`) seats can be granted native `web-search`**
  ([#1269](https://github.com/feedback-loop-ai/brokkr/issues/1269), slice 1):
  granting `web-search` to an `agy` seat in `realms.json` through the new
  `agy-native-search` tool dialect (`dialects/tools/agy-native-search.json`,
  also embedded in `brokkr-cli`) together with the updated `web-search` entry
  from `docs/examples/adapters/agy.json` appends `search_web` to the seat's
  `PreToolUse` gate hook list (both unboxed and boxed, with no `--settings`
  permission rule). Without the grant, the gate's command stays byte for byte
  unchanged, and any plan attempting to admit a tool other than `search_web`
  for `agy` is refused before any hook document is written. `web-fetch` stays
  `unsupported` because Antigravity CLI 1.5.14 and 1.5.25 give the model no
  URL-fetching tool in print mode. An existing `adapters/agy.json` copied from
  the earlier example keeps `web-search` switched off until it takes the new
  `web-search` entry; an `adapters/agy.json` with no `web-search` entry at all
  (or an unmeasured inventory) is now refused at launch because `web-search` is
  a known native power of `agy` on the known-power floor. The example's
  flagless `selection` ON entry for `web-search` holds only for `brokkr driver
  agy`: an adapter that runs `agy` through a wrapper command of its own is
  refused at load with `'native_capabilities' key 'web-search' uses a selection
  control, but the adapter declares no 'selection' list flags to express it
  with`, and must declare `web-search` ON as `unsupported` or `unmeasured`
  instead (or declare `native_capabilities` as `unmeasured`, or supply
  top-level `selection` list flags if the wrapper accepts them). Search-query
  journaling is slice 2 and is not part of this change.

- **Per-model route overlays on an adapter route** (#1588): a `dsh` adapter's
  route object may now declare per-model `overlays` keyed by plain model id
  (the concrete pin after the route's leading segment) beside `egress`, as an
  alternative to the single route-wide `overlay`. Each model on the route
  composes its own `--patch` bound to its own SHA-256 digest while keeping the
  measured route name unchanged. Load refuses declaring both `overlay` and
  `overlays`, non-object or empty `overlays`, non-plain model keys (in fixed
  words without echoing the key), and any entry failing the single-overlay
  checks. Catalogue aliases on an `overlays` route with no entry still load,
  while hiring one anywhere in a seat's model chain refuses at composition,
  naming the adapter, route and model.

- **Multi-standing Claude session resumption** (#226, decision 0056 addendum):
  `brokkr_protocol::adapter_data::CLAUDE_REJOIN_STANDINGS` is now the single
  home pairing Claude's three boxed work standings (`namespace`, `seatbelt`,
  `container` with `boxed` → `boxed-workspace`) and its unboxed work standing
  (`not applicable` with `none` → `work-site`). `brokkr driver claude`
  enforces fail-closed sealed standing-to-hands and MCP isolation binding
  (mirroring decision 0075 R6) before any rejoin, proved end-to-end by hermetic
  `Engine` + `ClaudeDriver` reforge tests. `brokkr init`
  (`crates/brokkr-cli/src/init/adapters.rs`) continues to scaffold both
  `boxed-workspace` (`boundaries: ["namespace", "seatbelt", "container"]`) and
  `work-site` (`boundaries: ["not applicable"]`) at `status: "unmeasured"`
  with unknown identity until the operator qualifies their installed Claude
  CLI, while the shipped `adapters/claude.json` promotes both shapes on Linux
  at `2.1.336` (below).

- **Claude Code `2.1.336` session resumption qualified on Linux** (#226):
  `adapters/claude.json` now declares both `resume.boxed-workspace` (Linux
  `namespace` boundary only; `container` — built per decision 0142 — and
  unbuilt macOS `seatbelt` stay omitted: the engine refuses boxed `seatbelt`
  runs with `EngineError::UnbuiltBoundary` before launch, while invocations
  reaching the driver on an omitted boundary, including fresh `container`
  visits, retain no root and launch cold with no offer and no refusal token,
  and a previously kept root offered to the driver declines cold with
  `resume_refusal: "restrictions-unavailable"`)
  and
  `resume.work-site` (`not applicable`, `hands: "none"`) at
  `status: "supported"` for Claude Code `2.1.336`, with matching `mcp.shapes`
  resume rows backed by the 4-axis live qualification record in
  `docs/evidence/adapters/claude-resume-2-1-336.md` (`brokkr init` scaffolds
  keep both shapes `unmeasured`).

## Changed

- **Plaintext `postgres://` is restricted to local and private hosts** (#1516,
  decision 0137): `brokkr-store-pg` now refuses non-private/non-local IP
  literals, non-canonical `inet_aton` IPv4 spellings (integer, shorthand, octal,
  and hex forms), trailing-dot hosts, and any hostname that resolves (in whole
  or in part) outside loopback (`127.0.0.0/8`, `::1`), RFC 1918 private
  (`10/8`, `172.16/12`, `192.168/16`), RFC 6598 shared (`100.64/10`), RFC 4193
  unique-local (`fc00::/7`), or link-local (`169.254/16`, `fe80::/10`, with
  RFC 6874 `%25<zone>` interface identifiers supported for link-local IPv6;
  IPv4-mapped IPv6 `::ffff:0:0/96` is unwrapped against the IPv4 allowlist).
  Query parameter `sslmode` is explicitly refused. Remote or public PostgreSQL
  servers must be reached through a local TLS tunnel or proxy today (remote
  multi-host access is planned via `https://` `HttpStore`, #1463).
- **Antigravity CLI seats record the harness-echoed applied effort from their
  kept transcript** (#1324, decision 0035 rulings 3 and 6): after an
  Antigravity CLI turn whose `transcript.jsonl` is kept, the driver reads this
  invocation's own `PLANNER_RESPONSE` rows from the kept copy (skipping prior
  turns' restored rows on a confirmed rejoin) and records the agreed applied
  effort on the finishing `agy-cli-session-finished` checkpoint and successful
  result, where `brokkr stats costs` now shows it and the run view's seat row
  shows it beside the pinned effort without comparing or refusing on mismatch.
  Per-turn `seat-turn` checkpoints still carry `not reported`, and the finishing
  record still carries `not reported` when no transcript is kept (probes,
  refusals to start, undeclared transcript kinds, or keep refusals), when this
  invocation added no `PLANNER_RESPONSE` row, when an unparseable row appears
  beside a `PLANNER_RESPONSE` row, or when a row's `model` slug is malformed,
  matches a bound secret, does not begin with `<base_model>-`, has a hyphenated
  or `effort_token`-refused remainder, or disagrees with another row of the
  same invocation (each such case reports a typed notice on stderr that
  withholds the transcript's `model` slug so no seat-chosen content or bound
  secret reaches stderr).
- **The journal-only queue commands accept `--store` and fail closed on a
  storage backend** (#1531, decision 0131 R5): `brokkr queue judge`, `move`,
  `hold`, `release`, `repin`, `drop` and `merged` now accept `--store <TARGET>`
  (conflicting with `--db`, with the same precedence over `BROKKR_STORE_URL` as
  `queue list`). Passing `--store sqlite:<path>` acts on that SQLite journal;
  passing `--store fs:<dir>` or `--store postgres://<user>@<host>/<db>` exits
  non-zero before opening any journal or backend, naming the redacted backend
  and whether `--store` or `BROKKR_STORE_URL` named it and citing decision 0131
  R5. The `queue add --store` stderr notice also cites decision 0131 R5.
- **The reserved secret names grow to the loader and start-up classes**
  (#1461, decision 0012 R1): a name is never bindable if it is `PATH`, `IFS`,
  `BASH_ENV`, `ENV` or `NODE_OPTIONS`, or starts with `LD_`, `DYLD_` or
  `BROKKR_`. An operator whose bundle or adapter already declares such a name,
  for example `LD_AUDIT` or `NODE_OPTIONS`, sees it refused at compile or load,
  and `brokkr system secrets set` refuses to store one. No shipped adapter or
  agent declares one.

## Fixed

- Antigravity CLI (`brokkr driver agy`) now settles its temporary directory and
  `HOME` once at the driver's edge and masks its signed-out stderr notice
  ([#1325](https://github.com/feedback-loop-ai/brokkr/issues/1325)): an
  operator whose environment supplies a relative `HOME` or a relative temporary
  directory now sees the launch refused before any symbolic link is written,
  any kept conversation is touched, or the CLI is started, with a typed refusal
  naming which root is relative and withholding the path value; unset or empty
  `HOME` still refuses as signed out, and absolute roots (including those
  containing symbolic links) are passed down unchanged. On a signed-out turn,
  the withheld sign-in notice now passes through the seat's secret mask (alone
  or beside a keep notice), so a bound value matching a word of the notice is
  never printed in clear while the signed-out verdict still reads the unmasked
  output.
- Antigravity CLI (`brokkr driver agy`) keeper and restorer cleanup on two
  failure paths now reports errors and leaves no empty staging file
  ([#1432](https://github.com/feedback-loop-ai/brokkr/issues/1432)): when
  opening a newly created kept directory fails and removing it through
  `unlink_if_same` also fails, the keep notice now reports both the open and
  cleanup errors instead of discarding the removal result; and when `fchmod`
  fails on the temporary staging file created while replacing a kept
  `transcript.jsonl` after a confirmed rejoin, the empty staging sibling is
  removed through the same inode-checked cleanup while the previous transcript
  stays intact and persistence still declines. Clarifying the v0.17.0 notes: a
  declined offer records `resume_refusal` when its cold turn is not refused
  before work (a cold turn refused before work, such as when cold `init` names
  a substitute model, emits no `harness-started` checkpoint).
- A built-in driver now runs only under the one spelling the engine's
  reader reads as that same driver (`{brokkr} driver <kind>`, with an
  optional `--` directly behind `<kind>`, and the same tail on both
  sides); any other spelling of the `driver` verb — such as
  `{brokkr} driver -- <kind>`, two leading `--` escapes on an adapter
  whose payload drops the second, or a dialect or tail beginning with
  `--` behind the escape — is refused on standard error with a non-zero
  exit when the seat starts, before any harness process is launched,
  file is written, or protocol line is emitted
  ([#1481](https://github.com/feedback-loop-ai/brokkr/issues/1481)).
  An adapter author must also declare the driver kind directly in the
  adapter's `driver` array rather than supplying or altering it during
  composition (such as via `model_flag`, placeholder expansion, or hands
  transport expansion): `library compile` refuses a bundle in which an
  adapter's declared `driver` and a seat's composed command read as
  different dispatches, naming the adapter, the seat, both readings, and
  the step that changed it, and likewise refuses an inline seat
  dispatching a built-in driver when a loaded library adapter of that
  kind's name declares a `driver` that reads differently. A two-token
  custom adapter whose second token is the literal `driver` (reading as
  a raw command on its own, then as a built-in dispatch once composition
  appends token 2) now meets that compile refusal unless its `driver`
  array carries an additional token or wrapper so declaration and
  composition read the same. The adapter loader is unchanged: there is no
  load-time check for alternate `driver` spellings because the engine
  token is never matched on.
