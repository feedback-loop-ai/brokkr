# Unreleased

Changes merged since v0.20.0 that the next release's notes carry.

## Added

- **Gemini Helium on pi's Google AI Ultra adapter.** The example `pi`
  adapter adds the provisional alias `pi-gemini-helium` for
  `google-ai-ultra/gemini-helium`, requiring boxed hands and accepting the
  same `low`, `medium`, `high` and `xhigh` thinking levels as Neon and
  Hydrogen.
- **The `agy` example adapter adds Gemini Helium as a provisional model.**
  `docs/examples/adapters/agy.json` maps `agy-helium` to `gemini-helium` at
  `low`, `medium`, `high` and `xhigh` effort; Antigravity CLI 1.6.1 refuses
  `max` for it
  ([evidence](../evidence/adapters/agy-cli-1-5.md#seventeenth-measurement-on-161-gemini-helium-2026-12-18)).
  The alias starts provisional under decision 0075 ruling 5: it holds only
  the offices `realms.json` lists in `provisional_offices` and never a gate
  or `judges` entry
  ([provider adapters](../guides/provider-adapters.md#antigravity-cli-a-trusted-harness)).

## Changed

## Fixed
