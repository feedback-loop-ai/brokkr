---
name: brokkr-driver-onboarding
description: >-
  Onboard, upgrade, or debug harness drivers in feedback-loop-ai/brokkr
  (Claude, Codex, DSH, agy, Qoder, Vibe, Grok, Muse, pi, opencode) following
  decision 0075 levels 1-3, live wire recordings, schema-equals-record tests,
  and version compatibility rules. Use when touching crates/brokkr-drivers.
---

# Brokkr Harness Driver Onboarding & Upgrades

Repository-specific runbook for working on `crates/brokkr-drivers`.

## 1. Decision 0075 Levels

Onboard and promote each harness level by level:
- **Level 1**: cold headless turn execution, strict wire/transcript parsing, refusal classification, token/cost extraction, secret masking.
- **Level 2**: kept sessions, readable transcripts, provider-confirmed warm rejoin (with clean cold fallback when a rejoin cannot be confirmed).
- **Level 3**: boxed hands (native tools disabled, Brokkr's MCP server active inside the workspace box, host credentials isolated).

## 2. Live Wire Evidence & Schema Discipline

- **Capture real wire rows**: never invent wire payload shapes from guesses. Run the real CLI against a scratch directory, capture the exact NDJSON/JSON rows (including per-tool error payloads), and scrub all tokens/paths/emails.
- **Store evidence**: add scrubbed recordings under `docs/evidence/adapters/<harness>-<major>-<minor>/` and update the corresponding `docs/evidence/adapters/<harness>-*.md` record.
- **Schema-equals-record tests**: keep wire schemas tight and per-tool (avoid bloating shared error schemas or using `Schema::Uncaptured` where a typed `Schema::Map` / variant belongs). Verify `*_schema_equals_the_record` and `live_wire_tests` pass.
- **Diagnostic `Error::Row` errors**: include non-secret structural context (payload type, failing key/check) — never leak raw prompt/secret values into error strings.

## 3. Version Compatibility & Secret Hygiene

- **Measured versions**: check how the driver validates harness/export versions (e.g. `export_version_compatible` for same-major schema-v1 compatibility vs hard refusal on major bumps or prereleases). Keep `ProbeVersion` checks intact.
- **Secret masking order (Z1)**: mask bound secret values *before* truncating refusal strings to `REFUSAL_TEXT_LIMIT` so partial secret bytes can never survive truncation.
- **Boxed credential staging**: never allow an unboxed seat to read host OIDC/auth files copied into a staged home; sync rotated tokens back under lock on all exit paths (including timeout/cancel).

## 4. Verification

```bash
umask 022
cargo fmt --check
cargo clippy -p brokkr-drivers --all-targets --locked -- -D warnings
cargo test -p brokkr-drivers --lib --locked -- <driver_name>
./quality/ratchet.sh files
```
