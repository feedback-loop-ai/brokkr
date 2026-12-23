# pi coding agent 1.9 on the Google AI Ultra plan: Gemini 4 Neon, Carbon and Hydrogen through `google-ai-ultra`, measured by hand (addendum)

> Committed copy: the lab's `rec/ultra-*` recordings sit in `pi-cli-1-9/` (stdout renamed `.ndjson`, or `.txt` for plain text), support files in `pi-cli-1-9/support/`, the session in `pi-cli-1-9/sessions/`. Trailing spaces were stripped from the `.cmd` files and `ultra-list-models.txt` for the tree's whitespace check; nothing else was changed.

This addendum to the pi 1.9 record (`record.md`, committed as `docs/evidence/adapters/pi-cli-1-9.md`)
backs three new model aliases for `brokkr driver pi`: `google-ai-ultra/gemini-4-neon`,
`google-ai-ultra/gemini-4-carbon` and `google-ai-ultra/gemini-4-hydrogen`. Every figure was
measured by hand, in the same lab and with the same method as the record. Each turn's files are
in `pi-cli-1-9/` with the prefix `ultra-`: `<turn>.cmd` (argv and environment **names**, never values),
`<turn>.stdout`, `<turn>.stderr` and `<turn>.exit`. Streams are byte for byte as the CLI wrote
them, with one exception: the login name in `ultra-l3-carbon.ndjson`
(`ls -la` owner columns) is replaced by `<redacted>` (60 occurrences). The record's own
`l3-native-slip-attempt.ndjson` was not redacted that way. `pi-cli-1-9/sessions/ultra-l2-session.jsonl` is
the raw level-2 session file. `pi-cli-1-9/support/ultra-*` holds the lab's scripts, prompts, the
level-3 `mcp.json`, the driver's allow-gate as launched, and strace extracts of `auth.json` file
calls. None of those support files is CLI output. For the controller: move them beside the record
as `pi-cli-1-9/ultra-*`.

**Privacy.** No email, name, token, account id or credential value appears in any file of this
addendum. The account is `<account>`. Credential shapes are shown as keys and types only, and
equality as `equal`/`different`. `print-bearer-token` output went to `/dev/null`.
`pi-cli-1-9/support/ultra-secret-scan.py.txt` scanned every `ultra-*` file, the strace logs and the
session file against prefixes of every credential value in the operator's file and the lab
copies, and found 0 hits.

## Provenance

| Figure | Source |
| --- | --- |
| Every live turn | measuring hand, 2026-12-12 (17:12 to 18:05 UTC), Linux workstation, lab `/var/tmp/probe-pi` |
| Seat argv | `crates/brokkr-drivers/src/drivers/pi.rs` at brokkr `origin/main` 53d8ea73b9 (`Controls::command_with`), read, not edited; `allow-gate.js` copied verbatim from the same commit |
| Provider, catalog, OAuth, refresh, lock and write code | the installed package: `pi-coding-agent/dist/bundle/chunks/google-ai-ultra.js` and `google-interactions-DWJVYFJZ.js`, `pi-ai/dist/providers/data/google-ai-ultra.json`, `pi-ai/dist/auth/resolve.js`, `pi-coding-agent/dist/core/auth-storage.js`, `pi-ai/dist/models.js` (`clampThinkingLevel`), read 2026-12-12 |
| File writes on refresh | `strace -f -e trace=openat,rename,renameat2,mkdir,rmdir,unlink,unlinkat` (`pi-cli-1-9/support/ultra-refresh-*.authjson.strace`, `auth.json` lines only) |
| Credential shapes | `pi-cli-1-9/support/ultra-cred.py.txt` (`shape`, `compare`): keys, types, expiry window, inode and mtime; never values |

**Spend.** 25 model invocations reached Google (29 assistant messages), all tiny (about 1.3K
input tokens, under 60 output tokens per message). Four more calls went to Google's token
endpoint and none to the model: two forced refreshes, one natural in-turn refresh, and the
failed refresh of `err-dead-refresh`. No 429, quota or allowance message occurred.

## Host and versions

| Item | Value |
| --- | --- |
| Host | Linux x86-64 (kernel 7.0.0-38-generic). macOS: not measured |
| pi | `@earendil-works/pi-coding-agent` 1.9.0, the record's install (`inst/`) |
| Node | 22.23.2, the record's Volta image binary put directly on PATH |
| Account | the operator's Google AI Ultra plan (`<account>`), signed in by the operator with `pi auth login google-ai-ultra` into `~/.pi/agent/auth.json`; `pi auth check --provider google-ai-ultra` was `ready` before this work. The file holds one entry, `google-ai-ultra` |
| Environment | every turn under `env -i` with only HOME (`$LAB/homes/ultra-<turn>`), PATH (`$LAB/inst/node_modules/.bin:<node bin>:/usr/bin:/bin`), TMPDIR (`$LAB/tmp`), the four XDG names under that HOME, and `PI_CODING_AGENT_DIR` set to the same directory as `--agent-dir` (as the driver does). No key variable. Each turn was wrapped in `timeout` |
| Agent dirs | `$LAB/engine/ultra-agent-<name>/`, mode 0700, holding the driver's `allow-gate.js` (unboxed) or `mcp.json` (boxed) and a staged `auth.json` (below) |
| Working directory | a fresh `$LAB/work/ultra-<turn>/` unless the row says otherwise |
| Prompt | on stdin, as the driver passes it: `ctl/prompt-ready.txt` ("Reply with exactly READY") unless the row says otherwise |

## Seat shapes (the driver's argv, verbatim)

- **L1** (unboxed, no kept home): `pi -p --mode json --no-session --agent-dir D --no-approve --no-extensions --no-mcp --no-skills --no-prompt-templates --no-themes --offline --model <pin> --thinking <effort> --tools read,bash,edit,write -e D/allow-gate.js --allow-bash <grants>`. The driver passes `''` when there is no grant.
- **L2** (kept): the same with `--session-dir H --session-id <id>` (cold) or `--session-dir H --session <file path>` (rejoin) in place of `--no-session`.
- **L3** (boxed): `pi -p --mode json --no-session --agent-dir D --no-approve --no-extensions -e builtin:mcp --no-builtin-tools --no-skills --no-prompt-templates --no-themes --offline --model <pin> --thinking <effort>`, where D's `mcp.json` names one server with `"exposure": "direct"`.

## The turns

| File (`pi-cli-1-9/ultra-…`) | Shape, model, flags beyond the shape | Exit | What it shows |
| --- | --- | --- | --- |
| `list-models` | `--agent-dir <copy> --offline --list-models google-ai-ultra` | 0 | four models: `gemini-3.5-flash-lite`, `gemini-4-carbon`, `gemini-4-hydrogen`, `gemini-4-neon`; 1.0M context, 65.5K max output, thinking and images yes. No network |
| `auth-check-ready` | `auth check --provider google-ai-ultra --json`, agent dir with the entry-only copy | 0 | `{"status":"ready","provider":"google-ai-ultra","authType":"oauth"}` |
| `auth-check-no-credential` | the same, empty agent dir | 1 | `{"status":"not_ready",…,"reason":"credentials_not_configured"}` |
| `l1-neon`, `l1-carbon`, `l1-hydrogen` | L1, `--thinking high` (the driver default) | 0 | answer `READY`; assistant `api` `google-interactions`, `provider` `google-ai-ultra`, `model` the pinned id, `thinkingLevel` `high`, `stopReason` `stop`, `rawStopReason` `completed`, no `responseModel`; usage about 1302 in, 19 to 22 out (17 to 20 of them `reasoning`); every cost field 0, `totalFromProvider: false` |
| `effort-<model>-<level>` (15 turns) | L1 with `--thinking off`, `low`, `medium`, `xhigh`, `max` on each model | 0 | all answered `READY`, no stderr. Served levels are in the efforts table below. Silent clamps, as in the record |
| `tools-neon` | L1, neon, `--allow-bash ls`, prompt `pi-cli-1-9/support/ultra-prompt-tools.txt` | 0 | declared `read, bash, edit, write`; `write probe.txt` ran (file holds `OK`); `bash ls -1` ran; `bash touch blocked.txt` blocked by the gate (`isError: true`, the gate's reason, no `durationMs`); 4 assistant messages (`toolUse` ×3, then `stop` with `DONE`); thinking signatures replayed across the tool calls without error |
| `l3-carbon` | L3, carbon, `--thinking high`, agent dir `mcp.json` = `pi-cli-1-9/support/ultra-engine-agent-l3-mcp.json` (the record's sentinel as `engine-hands`), cwd holds 3 files, prompt "How many entries are in the current working directory? Reply with the number only." | 0 | `toolsAdded` exactly `mcp__engine_hands__engine_ping, mcp__engine_hands__workspace_exec`; the model called `mcp__engine_hands__workspace_exec` once unprompted (`ls -la … && pwd`) and answered `3`. Sentinel log `ultra-l3-carbon.starts`: only `engine` started (`start`, `initialize`, `tools/list`, `tools/call workspace_exec`, `exit`) |
| `err-missing-credential` | L1, neon, agent dir without `auth.json` (pi created `{}`) | **1** | stdout: the `session` row only; stderr `No API key found for google-ai-ultra.` plus `/login` doc pointers. No network call. **This is what the shipped driver's fresh agent dir produces today** |
| `err-truncated-auth` | L1, neon, `auth.json` cut to 40 bytes | **1** | stdout: `session` row only; stderr `Warning: models.json error: Availability refresh: Unterminated string in JSON at position 40 …` then `Credential store read failed for google-ai-ultra: …`. No credential text in stderr |
| `err-dead-refresh` | L1, neon, lab copy with a fake access token, a fake refresh token and an expiry in the past (real DPoP key) | **0** | one assistant message, `stopReason: "error"`, `errorMessage` `OAuth refresh failed for google-ai-ultra: Your Google AI Ultra plan sign-in is no longer valid. Run /login to sign in again.`; usage 0; no model call. pi did not rewrite the file |
| `err-bad-access-token` | L1, neon, lab copy with a fake access token and an expiry 50 min ahead | **0** | Google answered 401: `stopReason: "error"`, `errorMessage` `401 Request had invalid authentication credentials. … Run /login to sign in again.`; usage 0 |
| `err-unknown-model` | L1, `--model google-ai-ultra/gemini-4-nosuch` | **0** | stderr `Warning: Model "gemini-4-nosuch" not found for provider "google-ai-ultra". Using custom model id.`; the id went to Google, which answered 400: `errorMessage` `400 Model gemini-4-nosuch is not supported for per-user quota requests. gemini-4-nosuch is not available on the Google AI Ultra plan. Choose another model.`; assistant `model` `gemini-4-nosuch`, `thinkingLevel` `high` |
| `refresh-copy` | `pi auth print-bearer-token --provider google-ai-ultra --min-expiry 55m`, agent dir holding the entry-only copy; stdout discarded | 0 | forced a refresh (the token had 51.8 min left; a first call with `50m` did not refresh). The copy was **rewritten in place**: same inode, `openat(… O_WRONLY\|O_CREAT\|O_TRUNC, 0600)`, no rename. Shape after: `access` and `expires` different, **`refresh` equal**, `dpopKey` equal, a new key `dpopNonce` (size 734 → 823). Lock directory `auth.json.lock` beside the file |
| `refresh-link` | the same, agent dir whose `auth.json` is a **symlink** to a lab-owned copy of the original entry (taken before `refresh-copy`) | 0 | the refresh **wrote through the link** into the target (target mtime and shape changed; the link is still a link). The lock directory was made **beside the resolved target** (`ultra-credstore/auth.json.lock`), not beside the link. The refresh token was the one `refresh-copy` had already used, and Google refreshed it again: **one refresh token served two independent refreshes**. The two copies now hold different access tokens and the same refresh token |
| `l2-cold-hydrogen` | L2 cold, hydrogen, `--thinking medium`, `--session-id 6a1f0c3e-0000-4000-8000-00000000a001`, agent dir = the snapshot copy (the **pre-refresh** access token, after both refreshes above) | 0 | answered `NOTED`; the expected creation warning on stderr; header `id` the chosen id. The original access token **still worked after two refreshes from other copies** |
| `l2-rejoin-hydrogen` | L2 rejoin, `--session <file path>`, a **different agent dir** (the symlinked one) | 0 | header repeats `id`, `timestamp` `2026-12-12T17:16:37.164Z` and `cwd`; no warning; stream carries only the new user and assistant messages; served `google-ai-ultra/gemini-4-hydrogen`, `thinkingLevel` `medium`; answer `KESTREL`. Session file: `model_change {provider: google-ai-ultra, modelId: gemini-4-hydrogen}`, `thinking_level_change {medium}` |
| `natural-refresh` | L1, neon, `--thinking low`, agent dir = the snapshot copy, run when its token had aged into pi's 5-minute refresh window (not edited); strace on `auth.json` | 0 | the token had 3.6 min left. pi refreshed it **inside the seat turn, under `--offline`**, before the model call, then answered `READY` (`gemini-4-neon`, `low`, `stop`). The copy was rewritten in place (same inode, `O_TRUNC`; lock dir beside it). Its shape went from `expires in 3.6 min`, no `dpopNonce`, to `59.9 min` plus `dpopNonce` (size 734 → 823). stderr empty: a refresh leaves no trace in the stream (`pi-cli-1-9/support/ultra-natural-refresh.authjson.strace`) |

## Facts

- **Provider.** `google-ai-ultra`, api `google-interactions`, base
  `https://generativelanguage.googleapis.com/v1beta`, request `POST …/interactions:createPerUserQuota`
  with `Authorization: Bearer <access>` (source). Catalog: four models, all `reasoning: true`,
  cost 0 for input, output, cache read and cache write. Sign-in is Google OAuth with PKCE and a
  **DPoP-bound** token: scope `openid email profile https://www.googleapis.com/auth/generative-language.peruserquota`.
  The login flow tells the user that "Requests on the Google AI Ultra plan follow Google's Unpaid
  Services terms: Google may log and review prompts and responses" (source, `google-ai-ultra.js`;
  the operator saw this at login, this addendum did not re-run login).
- **The credential entry** (`auth.json` → `google-ai-ultra`): `type` `"oauth"`, `access`,
  `refresh`, `expires` (ms epoch), `dpopKey` (an EC P-256 **private** JWK: `kty, crv, x, y, d`),
  and after the first refresh `dpopNonce`. A copy of the entry carries the refresh token and the
  private key that binds it.
- **Stream.** The record's rows and order. Assistant message keys: `api, content, durationMs,
  model, provider, rawStopReason, responseId, role, stopReason, thinkingLevel, timestamp, usage`.
  `rawStopReason` is Google's interaction status (`completed`). Content is a `thinking` block,
  with an empty `thinking` text and a `thinkingSignature` at these sizes, then the `text` block.
  Tool calls are `toolCall` blocks.
- **Served model.** `provider`/`model` are pi's selected ids. The Google client never sets
  `responseModel` (the chunk has no such field). It does not read a model from Google's
  `interaction.completed` event. So the stream cannot show a Google-side substitution. The
  driver's check `provider/model == pin` passed on every successful turn.
- **Usage.** From Google's `interaction.completed.usage` (source): `input` = `total_input_tokens − total_cached_tokens`,
  **`output` = `total_output_tokens + total_thought_tokens`**, `reasoning` = `total_thought_tokens`
  (**a part of `output`, not in addition to it**), `cacheRead` = cached, `cacheWrite` always 0,
  `totalTokens` from Google. Example `l1-neon`: output 19 = 2 answer + 17 reasoning.
- **Cost.** pi prices every turn on this provider at **0** (`cost.*` 0,
  `totalFromProvider: false`), because the catalog prices are 0. The stream carries no quota or
  spend figure. Consumption is visible only as token counts, and exhaustion only as an error.
- **Exit codes.** As the record: 0 for a completed turn and for every provider-side error in
  JSON mode (401, 400 unknown model, failed refresh); 1 for no credential and for an unreadable
  `auth.json`, both before any model call.
- **Network.** `--offline` did not stop OAuth refreshes. `err-dead-refresh` attempted one inside
  the seat shape, and `natural-refresh` completed one. Source: `--offline` sets
  `PI_OFFLINE`, which gates the catalog refresh, the version check and package installs only.

## Efforts

The catalog's `thinkingLevelMap` for each model, the levels pi therefore supports
(`getSupportedThinkingLevels`: a level mapped to `null` is unsupported), and the measured served
`thinkingLevel` for each requested level. Every clamp was silent: exit 0, no stderr, answer
`READY`.

| Requested | Neon (map: low, medium, high, xhigh) | Carbon (map: low, medium, high) | Hydrogen (map: low, medium, high, xhigh) |
| --- | --- | --- | --- |
| `off` | **low** | **low** | **low** |
| `minimal` | low (source only) | low (source only) | low (source only) |
| `low` | low | low | low |
| `medium` | medium | medium | medium |
| `high` | high | high | high |
| `xhigh` | xhigh | **high** | xhigh |
| `max` | **xhigh** | **high** | **xhigh** |

- `off` is **never served**: all three map `off` to `null`, and pi clamps upward to `low`.
  Thinking is always on.
- Reasoning tokens on the ready prompt: Carbon reported 0 at `off`/`low`/`medium` and about 20
  at `high`; Hydrogen 0 at `low`, 11 at `off` (served `low`), 54 at `max` (served `xhigh`); Neon
  14 to 21 at every level. These are single samples, not a cost model.
- The wire value is `generation_config.thinking_level` = the served level, with
  `thinking_summaries: "auto"` (source, `buildRequest`).
- **Per-model effort table for the driver:** Neon and Hydrogen: `low, medium, high, xhigh`.
  Carbon: `low, medium, high`.

## Credential staging

The driver gives pi a fresh, engine-owned agent dir on every launch, so `~/.pi/agent/auth.json`
is not read. Without a staged `auth.json` the seat fails with `No API key found for google-ai-ultra.`
and exit 1 (`err-missing-credential`).

- **What a turn needs:** an `auth.json` in the agent dir holding the `google-ai-ultra` entry.
  An entry-only copy (`{"google-ai-ultra": {…}}`, mode 0600) served every live turn except `l2-rejoin-hydrogen`. A symlink to
  a file holding the entry served `l2-rejoin-hydrogen`. Nothing else from `~/.pi/agent` was needed
  (`models-store.json` is created by pi).
- **Does pi rewrite `auth.json` on refresh? Yes.** A token with less than 5 minutes left (or an
  explicit `--min-expiry`) is refreshed under a lock (`proper-lockfile`, directory
  `<resolved path>.lock`), and the whole file is rewritten **in place** with `writeFileSync`:
  same inode, `O_TRUNC`, no rename, all other entries kept. The new entry changes `access` and
  `expires` and adds or changes `dpopNonce`. **`refresh` is never rotated:** pi keeps the stored
  refresh token (source: `refresh()` returns `{...credential, access, expires, dpopNonce}`).
  Google accepted the same refresh token twice from two copies, and the pre-refresh access token
  kept working after both.
- **Read-time lock, even without a refresh:** every pi start takes the lock once to read the
  file (`mkdir`/`rmdir` of `auth.json.lock` in both straces). Through a symlink the lock directory
  is made beside the **target**. With a link to the operator's file, every seat would create and
  remove `~/.pi/agent/auth.json.lock`, and concurrent seats would serialise on it. A stale-lock
  timeout is 30 s (source).
- **Copy vs link, as measured:**
  - *Copy:* each seat's copy refreshes itself when needed and writes only its own private file,
    which the engine discards with the agent dir. Because the refresh token does not rotate, a
    stale copy is not a broken copy: its next turn refreshes it. The operator's file is never
    written. Each seat started on an expired operator token makes one token-endpoint call.
  - *Link:* refreshes write through into the operator's file in place, and every start locks
    beside it. The seat and its process get write access to the operator's credential.
  - Neither keeps the credential from an unboxed model: the record shows `read` is not gated,
    and the agent dir's path is in the seat's environment (`PI_CODING_AGENT_DIR`). Not provoked
    here, since the read would put the token in the stream.
- **What this addendum did to the operator's file:** nothing. Before and after, `~/.pi/agent/auth.json`
  kept mtime `19:07:52` local (17:07:52 UTC) and its inode (checked with `stat` only). No link to
  it was ever made: the link case used a lab-owned target.

## Refusals and errors (for the driver's fold)

| Case | Exit | Where it shows | Words |
| --- | --- | --- | --- |
| no credential in the agent dir | 1 | stderr | `No API key found for google-ai-ultra.` |
| unreadable `auth.json` | 1 | stderr | `Credential store read failed for google-ai-ultra: <JSON parse error>` |
| refresh rejected (revoked or bad refresh token) | 0 | assistant `stopReason: "error"` | `OAuth refresh failed for google-ai-ultra: Your Google AI Ultra plan sign-in is no longer valid. Run /login to sign in again.` |
| access token rejected | 0 | assistant `stopReason: "error"` | `401 Request had invalid authentication credentials. … Run /login to sign in again.` |
| model not on the plan or unknown | 0 | stderr warning + assistant `stopReason: "error"` | `400 Model <id> is not supported for per-user quota requests. <id> is not available on the Google AI Ultra plan. Choose another model.` |
| quota exhausted (**not measured**, no 429 occurred) | 0 expected | assistant `stopReason: "error"` | Pi 1.9.0 source, `dist/bundle/chunks/google-interactions-DWJVYFJZ.js`, methods `classifyGoogleInteractionsError` and `classifyRateLimit` (read 2026-12-14). Pi joins `429`, Google's message and any appended hint with single spaces. A retryable per-minute 429 has no hint. A final allowance 429 ends in `Learn more: https://ai.dev/connect`. If Google's text matches `/reached (?:your monthly\|today's) .*?(?:allowance\|limit)/i`, Pi precedes the link with `Resets in <duration>.` only when `retry-after` is at least 300 s. Otherwise Pi precedes the link with `Monthly Google AI Ultra allowance reached[ (resets in <duration>)]. Use a Gemini API key until then.`. A final not-on-plan 429 ends in `<model id> is not available on the Google AI Ultra plan. Choose another model.`. 402/403 give “Your Google account does not have an eligible Google AI Ultra plan…” |

## Level 2 and level 3 notes

- **L2:** rejoin by exact file path works on this provider and keeps the record's identity
  rules: same `id`, creation `timestamp` and `cwd`, no warning, only the new messages on
  stdout. The served model and level on rejoin matched the pin (`gemini-4-hydrogen`, `medium`).
  The session file does not hold the credential, so a rejoin from a fresh agent dir works. That
  is the driver's normal case, since it stages a new private dir per launch. Gemini's thought
  signatures are stored in the session and replayed on rejoin without error. Rejoining a session
  under a different model or provider was not measured.
- **L3:** the boxed shape declared only the MCP server's tools on Carbon, and the model found and
  used the workspace tool unprompted. The credential still has to be in the boxed seat's agent
  dir: pi runs on the host and makes the model calls. Only the hands run in the box.

## What this means for the pi driver's rules

- **Credential staging (blocking):** the shipped driver stages no `auth.json`, so every
  `google-ai-ultra` seat fails at launch (`err-missing-credential`). Its signed-out refusal would
  also name the wrong fix: `fold.rs` `stderr_refusal` says `set DEEPSEEK_API_KEY` for any pin not
  starting with `qwen-token-plan/`. The adapter's `harness_auth` lists env names only, and there
  is no env name for this provider.
- **Effort check:** works and fails closed. Every clamp shows in `thinkingLevel`, so the driver's
  `effort_substituted` refusal fires. With the adapter's single list (`low, medium, high, xhigh,
  max`), `max` on all three and `xhigh` on Carbon would be offered and then refused at the first
  answer. The aliases need per-model efforts (above).
- **Served-model check:** passes (`provider/model` equals the pin), but it can only compare pi's
  own id: there is no `responseModel` on this API.
- **Gate:** works unchanged on Neon (`tools-neon`).
- **Boxing:** works unchanged on Carbon (`l3-carbon`).
- **Rejoin:** works unchanged on Hydrogen (`l2-*`).
- **Usage:** `output` already includes `reasoning` for this API. The fold's `output_tokens` and
  `reasoning_output_tokens` must not be added together downstream.
- **Cost:** 0 from pi. The decision 0151 rule (sum tokens, omit the catalogue price) already
  matches.

## Not measured

- A 429 or any quota or allowance message, so the quota-exhausted shape is from source only. The
  pilot quota's size and reset are unpublished.
- `--thinking minimal` live (clamp to `low` is from source); `gemini-3.5-flash-lite`.
- Concurrent seats refreshing one linked file; lock contention.
- The refresh token's lifetime and revocation. Whether Google ever rotates it: pi would drop a
  rotated token, since it keeps the stored one.
- A Google-side model substitution (invisible to pi on this API).
- Whether an unboxed model can read the agent dir's `auth.json` through `read` (inferred from
  the record's ungated `read`; not provoked, so no token entered a stream).
- Long context, images, compaction, provider retries (`auto_retry_*` rows), a killed turn on this
  provider, macOS.
- `pi auth login` (done by the operator before this work) and the operator's own file being
  refreshed.

## Questions for the operator

1. **Copy or link?** Recommendation: **copy only the `google-ai-ultra` entry into each launch's
   private agent dir (mode 0600) and never link.** Measured: the refresh token does not rotate,
   so copies stay valid and refresh themselves. A link gives every seat write access to your file
   and puts lock directories beside it. Cost: when your file's access token is near expiry or
   expired, each seat makes its own token-endpoint call. Your file is never updated by Brokkr.
2. **Unboxed exposure.** An unboxed (L1/L2) seat's `read` tool can reach the agent dir, so the
   model could read the refresh token and its DPoP private key. That is broader than an API key:
   it is long-lived and bound to your Google account. Recommendation: hire these aliases
   **boxed (L3) by default**, and allow unboxed seats only in offices you accept this for. If
   unboxed stays, ask for a follow-up measurement of whether the gate extension can also refuse
   `read`/`edit`/`write` on the agent dir.
3. **Data terms.** Plan requests fall under Google's Unpaid Services terms: Google may log and
   review prompts and responses. Recommendation: confirm which offices may send repository content
   to these models before hiring them beyond provisional.
4. **Quota.** Nothing in the stream shows remaining quota, and pi prices every turn at 0.
   Recommendation: treat an `errorMessage` starting `429` with the allowance wording as
   quota-exhausted, and stop that provider's seats until the reset. A per-minute 429 is
   retryable. A live sample is still missing.
5. **Pilot end.** The separate third-party quota ends 2027-01-09. Recommendation: keep the three
   aliases `provisional` and put the date in the adapter's evidence line, so they are reviewed
   before then.

## Operator rulings (2026-12-12)

- **Copy, never link** (question 1, adopted as recommended): each launch's private agent dir gets a copy of only the `google-ai-ultra` entry, mode 0600.
- **Boxed by default** (question 2): Neon, Carbon and Hydrogen through pi are hired in boxed (level 3) seats; an unboxed seat only where the operator explicitly allows it.
- **Data terms** (question 3): repository content may go to these models for the wager and provisional seats; decided again before any promotion beyond provisional.
- **Quota** (question 4) and **pilot end** (question 5): adopted as recommended.

## Addendum — Gemini Helium on pi 1.10.0 (2026-12-18)

Measured by hand on Linux with `@earendil-works/pi-coding-agent` 1.10.0 in the
same lab and with the same method as the record above. No host path or token
appears in this addendum.

- **Catalog.** `pi --list-models` lists `google-ai-ultra gemini-helium` with
  1.0M context, 65.5K max output and reasoning yes.
- **Thinking levels.** Live `pi -p --mode json --session ... --provider
  google-ai-ultra --model gemini-helium --thinking <level>` probes served:
  `off` -> `low` (clamped), `low` -> `low`, `medium` -> `medium`, `high` ->
  `high`, `xhigh` -> `xhigh` and `max` -> `xhigh` (clamped). Its supported
  levels are therefore identical to `gemini-4-neon` and
  `gemini-4-hydrogen`: `low`, `medium`, `high` and `xhigh`.
- **Stream.** Completed assistant messages report `provider:
  "google-ai-ultra"`, `model: "gemini-helium"`, `stopReason: "stop"` and
  content `["thinking", "text"]`.
- **Driver rules.** Gemini Helium keeps the same boxed-hands requirement,
  credential staging, quota refusal and cost-not-reported rules as the other
  `google-ai-ultra` models. The example adapter maps it as the provisional
  alias `pi-gemini-helium`; Google's third-party pilot ends 2027-01-09.
