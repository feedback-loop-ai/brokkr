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
