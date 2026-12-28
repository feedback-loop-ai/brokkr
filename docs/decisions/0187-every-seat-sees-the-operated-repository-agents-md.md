# 0187 — Every seat sees the operated repository's AGENTS.md under every harness, boxed and unboxed, and the journal records its digest

Status: proposed
Date: 2026-12-25
Built: built
Amends: 0150, 0172

## Context

An operated repository tells every agent how work is done there in one
`AGENTS.md` file. Issue #1735 records that only two of Brokkr's harnesses read the operated
repository's `AGENTS.md`: `grok` read it inside the driver with a 64 KiB cap
and passed `--rules=<text>`, while `opencode` passed `<workdir>/AGENTS.md`
through its `instructions` config entry. Every other harness (`claude`,
`lanetally`, `codex`, `dsh`, `agy`, `pi`, `muse`, `qoder`, `vibe`) did nothing
uniform, so seats under those harnesses worked blind to the repository's rules,
harnesses that read a different native filename (`CLAUDE.md`) missed `AGENTS.md`,
and the journal never recorded which `AGENTS.md` (or none) a seat was given.

## Rulings

1. **`AGENTS.md` at the operated repository's workdir root is the one canonical
   file.** The engine reads only `<workdir>/AGENTS.md`. It never walks up parent
   directories, never reads operator or installation directories (`HOME`,
   `XDG_CONFIG_HOME`, environment variables), and never falls back to a
   harness-native filename such as `CLAUDE.md`. A repository keeps one
   `AGENTS.md` and never keeps parallel copies per harness.
2. **Missing, oversize, and unsafe files follow one fail-closed rule across
   every model harness.**
   - When `<workdir>/AGENTS.md` does not exist — including when only a
     harness-native file such as `CLAUDE.md` exists — model seats receive no
     repository-rules section and the journal records `absent`.
   - Whenever an attempt or cool-down probe runs at least one site that
     receives `AGENTS.md`, the engine opens `<workdir>/AGENTS.md` with
     `O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC` and requires a regular file of at
     most 64 KiB (65,536 bytes), valid UTF-8, and free of NUL bytes.
   - Any violation (symbolic link, directory/FIFO/non-regular file, size over
     65,536 bytes, NUL byte, invalid UTF-8, or read error) refuses dispatch (or
     parks a cool-down probe) fail-closed before any driver spawns. The engine
     never silently truncates.
   - Pure-`exec` and dialect-only attempts never receive `AGENTS.md`, so they
     skip reading `<workdir>/AGENTS.md` (an invalid file never blocks an
     exec-only seat such as `ship`).
3. **One engine-owned delivery path serves every model harness, boxed and
   unboxed, cold and resumed, and never injects repository content into `exec`
   prompts.** Once validated, the engine stamps the exact text onto the driver
   input under the private `agents_md_text` key (outside the durable
   `input_digest`), clearing any pre-existing key first, and forwards it only
   to receiving model sites (never to `exec` panel members, `exec` steps, or
   dialect steps). Cool-down probes prepare `AGENTS.md` through this same path
   before admitting or spawning a probe. `render_prompt` renders
   `## Repository rules (AGENTS.md)` beside `## House rules` verbatim without
   trimming whenever `agents_md_text` is present (including leading/trailing
   whitespace, whitespace-only files, and zero-byte files) for every model
   harness, and suppresses it for `AdapterKind::Exec` (whose host script reads
   `{prompt_file}` as structured input — such as parsing JSON fences — rather
   than model prose, matching how hands and capabilities are suppressed for
   `Exec`). Because every model harness driver receives its prompt through
   `render_prompt` on its user-input path, every model harness — boxed or
   unboxed, cold or warm rejoin (including harnesses whose system prompt is
   snapshotted across resume) — receives the exact bytes whose digest was
   journaled. This amends decision 0150 ruling 1 (`opencode` no longer injects
   a separate `instructions` path while keeping project config disabled) and
   decision 0172 ruling 2 (`grok` no longer re-reads `<workdir>/AGENTS.md` or
   emits `--rules`).
4. **The journal records which `AGENTS.md` each receiving seat attempt was
   given, or that there was none.** On `effect/started`, whenever at least one
   executing site receives `AGENTS.md`, the engine writes the additive
   `agents_md` object (`{"status": "present", "sha256": "<64 lowercase hex>",
   "bytes": <0..=65536>}` or `{"status": "absent"}`). Pure-`exec` and
   dialect-only attempts omit `agents_md` so the journal never makes a false
   delivery claim. Mixed panels and sequences (containing both receiving model
   sites and suppressed `exec`/dialect sites) additionally record
   `agents_md_sites` naming only the receiving site tags. `fold` does not read
   either field, so `RunState` is unchanged and v1 consumers fold identically.
   Its contract schema waits for operator acceptance under decision 0082
   ruling 1.
5. **One derivation in `brokkr-view`.** `brokkr-view` derives each participant's
   `agents_md` cell once from `effect/started`: carried panel members read the
   record of their own carried source attempt (`carried[].attempt_id`), while
   active participants read their effect's latest `effect/started` payload
   (omitted on pre-0187 journals, pure-`exec` sites, suppressed members outside
   `agents_md_sites`, and cleared whenever a newer `effect/started` such as a
   retry `start_refusal` carries no valid `agents_md` record). CLI and TUI
   surfaces paint that single derived cell.

## Measurement status

- **Automated unit, integration, and driver-conformance tests (verified in
  repo):**
  - `brokkr-core`, `brokkr-runtime`, `brokkr-view`, and `brokkr-cli` suites
    verify canonical discovery, fail-closed refusals, pure-`exec` skip and
    provenance omission, mixed-panel site scoping, cool-down probe preparation
    and fail-closed parking, fold invariance, carried-member and retry-refusal
    view derivations, and CLI/TUI rendering.
  - `brokkr-cli` driver-conformance launch tests (`driver_conformance::agents_md_launch`)
    spawn the real `brokkr driver <kind>` binary with executable CLI shims
    across all 12 built-in harnesses (`claude`, `lanetally`, `codex` cold and
    resumed, `dsh`, `agy`, `qoder`, `pi`, `opencode`, `grok`, `muse`, `vibe`
    unboxed and boxed, and `exec` `{prompt_file}` + stdin), proving byte-for-byte
    SHA-256 parity of the prompt bytes delivered to each spawned harness CLI
    process and verifying removal of `grok --rules` and `opencode`
    `instructions` as well as `exec` suppression.
- **Pending host measurements (outside the workspace box):**
  - Live third-party CLI provider confirmation recordings — running
    authenticated third-party provider binaries (`claude`, `codex`, `dsh`,
    `agy`, `pi`, `muse`, `qoder`, `vibe`, `grok`, `opencode`) boxed and unboxed
    against live models to confirm end-to-end model observance of the delivered
    `AGENTS.md` bytes — cannot execute inside the network-less,
    credential-less workspace box and remain pending host execution.
