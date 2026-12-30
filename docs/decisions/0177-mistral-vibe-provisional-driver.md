# 0177 — Mistral Vibe is a provisional driver at levels 1 to 3

Status: proposed
Date: 2026-12-19
Built: built

## Context

The [Mistral Vibe 3.2.7 record](../evidence/adapters/mistral-vibe-3-2.md)
measures a headless streaming CLI with a structured `export.json` on every
exit, OIDC or `MISTRAL_API_KEY` credentials, session continuity through
`--resume`, and a bundled workspace MCP server for boxed hands.

## Rulings

1. Under decision 0075, the example adapter and driver qualify at levels 1
   to 3. All three aliases are provisional and judges are empty. A realm
   lists the eligible provisional offices. The adapter requires no
   provisional-only office gate beyond the provisional model tier, and a
   gate never hires a provisional model.
   **Enforcement binding:** the adapter loader and provisional-tier
   compiler tests walk `docs/examples/adapters/vibe.json`.
2. The driver owns one exact launch in `drivers/vibe/`: it validates the
   model and its per-model thinking levels before spawn, accepts no authored
   options, stages a private `VIBE_HOME` outside the seat's paths, and
   passes `--workdir`, `--trust`, `--model`, `--thinking`, the session
   selector, `--output streaming`, `--output-dir` and `--prompt-file`.
   **Enforcement binding:** the driver tests assert the exact argv, model
   effort refusal and rejection of authored options.
3. Credential staging is fail-closed. The driver accepts either
   `MISTRAL_API_KEY` or the operator's `~/.vibe/oidc_tokens.json`, refuses
   before launch when neither exists, copies only `auth_mechanism.json`,
   `oidc_tokens.json` and `model_catalog_cache.json` with mode `0600` (never
   symlinking or sharing `~/.vibe`), and writes the strict isolation
   `config.toml`. It refuses an OIDC-backed seat without boxed hands before
   staging any credential, because an unboxed seat's native read tools could
   read the tokens. A seat secret binding that would displace `VIBE_HOME`,
   `VIBE_CWD`, `VIBE_TOKEN_STORE`, `HOME`, `XDG_*` or `MISTRAL_API_KEY` is
   refused. OIDC token strings and `MISTRAL_API_KEY` join the attempt's
   masking set. Before removing an ephemeral `VIBE_HOME`, read-only Vibe
   files are made user-writable so cleanup cannot fail with `EACCES`.
   **Enforcement binding:** launch and staging unit tests assert the copied
   file set, modes, config contents, cleanup of `0555` directories,
   credential-mode refusals and binding refusals.
4. Level 1 and unboxed level 2 accept `export.json` and streaming NDJSON as
   closed typed edges. Every stream row must name the exact launched UUID
   and a valid role/type/content combination; every exit requires
   `export.json` with schema 1 and version `3.2.7`, a session id equal to
   the launched UUID, an outcome matching the process exit code, a
   consistent usage object, a non-negative finite cost, and an
   `active_model` equal to the pinned served id. Input tokens, output
   tokens and cached input tokens are journaled; a zero cost with token
   usage is recorded as not reported, and a positive cost as USD. Provider
   refusal words are bounded and masked; the outcome and exit mapping is
   typed.
   **Enforcement binding:** the fold and export tests pin every outcome to
   its exit code, reject mismatched session/model/usage and mask a planted
   secret.
5. Level 2 keeps an unboxed work seat's session in a keyed `VIBE_HOME`
   under the engine's kept-session tree. A cold visit writes an identity
   marker and `--session-id`; a rejoin validates the declared transcript
   and root kind, sealed isolation, standing, exact version and owned target
   before passing `--resume`, and declines cold with a recorded token when
   any qualification fails or the observed installed version drifts from
   `3.2.7`. Boxed seats are cold only and refuse an offer.
   **Enforcement binding:** kept-session tests exercise cold creation,
   rejoin confirmation, identity mismatch and version drift.
6. Level 3 configures one engine workspace MCP server in
   `VIBE_HOME/config.toml` and passes `--auto-approve --enabled-tools
   'brokkr*'`. The launch uses the existing shared boxed-hands binding and
   refuses an unsealed boxed intent. The driver accepts only the engine's
   workspace server and reports brokered-capability carriage unsupported.
   **Enforcement binding:** the boxed launch tests assert the generated
   TOML, the MCP argv and `NotSealed` for a boxed site with no admitted
   hands set.
7. The driver and adapter follow decision 0071 rulings 2, 3, 8 and 10.
   Public Rust API additions are limited to `AdapterKind::Vibe`,
   `ServingShape::Vibe`, `TranscriptKind::VibeSession`,
   `DeclaredTranscriptKind::VibeSession`, `brokkr_core::seat::VIBE_TRANSCRIPT_KIND`,
   `RebuildRefusal::UnmodelledVibe` and `Override::VibeBin`. No frozen
   contract, policy table or reference schema changes.
   **Enforcement binding:** the public-API snapshots and frozen-contract
   diff check hold the delta; the layering harness-dispersion gate holds
   `AdapterKind::Vibe` out of crates other than protocol and drivers.

## Consequences

The adapter example remains provisional and outside the default adapter
library. Unboxed seats need `MISTRAL_API_KEY`; OIDC-backed seats run boxed
hands only. Boxed rejoin and macOS remain unmeasured and are recorded as
limitations.

## 2026-12-28 addendum — host-only OIDC refresh (#1821)

Status: proposed

A boxed seat gets a private access credential. Brokkr removes the refresh
token from the flat object or the JSON string at `cli-oidc:v1:tokens` and
leaves unrelated store entries on the host. A nonblank access token is
required. Before discarding other entries, Brokkr collects the refresh
tokens from all entries and nested objects. If the entries map or any of
its JSON strings cannot be decoded, staging fails. Brokkr refuses a
projection if the serialized file, a decoded key or a string value contains
any such token, including inside a longer string. An API-key launch reads
an incidental OIDC file only to mask its contents and does not open the
writable refresh lock. The [3.2.7 evidence](../evidence/adapters/mistral-vibe-3-2.md)
documents the envelope. Acceptance of an absent refresh field by the live
CLI still needs confirmation. No placeholder is supplied.

All lanes use Vibe's host refresh lock. The access expiry alone opens the
five-minute window. A missing or invalid access expiry disables proactive
exchange. After an exchange the window covers at most the last fifth of
the observed lifetime, with at least 60 seconds between redemption attempts.
Brokkr samples the clock after taking the host lock. A discovery failure
or invalid HTTPS endpoint starts the shared cooldown without reserving
the token. A discovery failure updates only the cooldown time (`at`).
Immediately before the POST, Brokkr atomically records the token digest,
attempt time and lifetime start (`issued_at`) in the private host file
`.oidc_tokens.json.brokkr-refresh`. It retains the latest 4,096 reservations
across restarts, including any digest from the previous single-token
format. An uncertain outcome keeps the reservation because replay could
revoke the family. A lost rotation can require `vibe --setup`. If the
endpoint responds with HTTP 200 and either omits the refresh token or
echoes it unchanged, Brokkr releases that reservation only after committing
the updated host file. The cooldown still applies.

Before replacing the host credential, Brokkr checks the seat projection
against both the old and new refresh tokens and rechecks the host digest
under the lock. Each seat checks its staged digest before publishing
the stripped update. The watcher registers masks before publication and
the stream reader absorbs them before each row and after watcher shutdown.
The watcher and verifier share the published digest and the first integrity
failure under one mutex. Equivalent JSON formatting changes are harmless.
A substitution, rollback or unreadable staged file refuses the turn and
stops publication even if the child restores the current bytes. Brokkr
checks for these failures after turn preparation and before spawning. Values
observed in child edits contribute only to redaction.

## Addendum 2026-12-28 — Scoped OIDC turns (#1815)

Status: proposed

The CLI supplies `brokkr-provider-io`'s `VibeOidc` through `DriverServices`.
Hosts that omit the service can still launch API-key seats. A selected
OIDC credential requires the service before preview or launch.

The driver owns the private home, the credential checks and the attempt
mask. Preview reads the credential without opening or creating a lock.
Preparation takes the host refresh lock, reads the credential again,
publishes the access-only projection and returns a turn handle. The
handle starts preflight and the watcher before spawn. Preflight waits
for the host lock. A background poll skips a busy lock so a sibling
cannot prevent shutdown.

On normal completion, error, an unstarted plan or a signal that terminates
only the Vibe child, `ScopedTurn::drop` calls `Turn::finalize` once. After
the watcher joins, the verifier drains the last masks and preserves the
first violation. Only then does `StageDir` make the private launch tree
writable for `UltraStageDir` to remove with `remove_dir_all`.

A watchdog or engine shutdown that sends `SIGKILL` to the driver process
group skips all three destructors. The kernel releases the host `flock`
on `.oidc_tokens.json.refresh.lock` when the last descriptor closes.
The lock file can remain without blocking the next turn. Host updates
use atomic rename, so interruption leaves a complete credential file.
No exit path copies child edits back to the host. The refresh token stays
on the host.

The engine selects Vibe staging from the built-in adapter kind in the
launch command (decision 0071 rulings 2, 3 and 10). A capability label
such as an exec driver's `BROKKR_EXEC_NAME` cannot request staging.
Before sending `start` to a Vibe driver, the engine creates a fresh
mode-0700 parent under host `/tmp`. It keeps the open descriptor in the
live attempt registry and supplies the path as `vibe_stage_root`.
The driver verifies the launch directory against that parent and the
seat's mounts. It refuses an unusable bound root without falling back
to scratch. Kept sessions remain separate. A standalone driver without
this engine binding still owns its own cleanup.

After ending the process tree, both the attempt finish path and the
engine's handled stop signals wait for the same removal outside the
driver group. The engine checks the parent's device and inode against
its descriptor and removes entries relative to open directories without
following links. The walk retains names and directory identities across
descent so the number of open descriptors stays bounded. The engine
rechecks the parent identity before removing the empty directory
non-recursively. A settled attempt leaves no staged
access credential, even when the watchdog kills the group after
publication. A failed removal leaves cleanup unresolved. Killing the
engine itself with `SIGKILL` is outside this guarantee.

The driver and publisher share one digest history (decision 0071 rulings
2, 5 and 9). The overlap and ordering tests cover shutdown in the driver.
The CLI tests exercise sibling rotation and refusal of a forgery on child
termination. The subprocess test kills preparation under the host lock
and checks host bytes, lock release and the next turn. The CLI watchdog
test waits for the fake harness to read the access-only credential,
then checks that the group kill leaves neither home nor parent behind.

## 2026-12-29 addendum — Boxed work sessions (#1826)

Status: proposed

The [Linux 3.2.9 controls](../evidence/adapters/mistral-vibe-3-2.md#vibe-329-boxed-rejoin)
extend ruling 5 to namespace work seats with boxed hands. Both standings
require the exact measured version for rejoin. A cold export may use a
later release of the same major with schema 1. Every launch omits `--trust`
to keep project MCP servers out. Only a new session takes `--model` and
`--thinking`. A resume checks both pins, boxed status, UUID and working
directory against the kept identity. A mismatch starts a new session
under the current restrictions. The export must still confirm the model.

Each boxed turn rewrites the hands command and stages the current
credential. After the verifier drains, the driver unlinks the staged OIDC
files and keeps the journal. An `integrations_unavailable` warning or
a failed connection to the brokkr MCP server refuses even a finished turn.
The boxed driver tests cover both launches, refusal and cold fallback.
