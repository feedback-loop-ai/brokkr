# Evidence

The [August 2026 SDD shelf](sdd-2026-08/README.md) preserves the eight retired
hybrid change/feature pairs. They remain historical run evidence while new
spec-driven work uses the realm's OpenSpec tree.

[Decision 0050 against `main`](decision-0050-audit.md) maps each of the
decision's seven rulings to its code and tests, records every shipped
table's measured valuation counts, and lists the questions the operator
ruled on 2026-09-29 when accepting it (#429).

[Brokkr v0.20.x Multi-Track Model & Harness Evaluation Report](eval-2026-12-v020-models.md)
records the December 2026 empirical evaluation across Track A (code review),
Track B (chief synthesis), and Track C (end-to-end delivery) for Agy, Qoder,
Codex (`astra`, `sol`, `terra`), Mistral Vibe (`3.2.7`/`3.2.9`), Claude
(`opus`, `fable`, `sonnet`), Grok, Muse, and DeepSeek, together with
cost-aware recipe seat-chain recommendations.

Redacted exports of journals cited in the project's essays and decisions —
produced by `brokkr export --redact`, which this repository built for itself
([PR #85](https://github.com/feedback-loop-ai/brokkr/pull/85), the wager's
synthesis). Each `.redacted.ndjson` pairs with a manifest that marks the
derivative and names the rule: recorded hashes verify only on the verbatim
export; these copies are evidence of shape, never of authorship.

| Journal | What it witnesses |
|---|---|
| `verify-two-delivered-slices-slic-ffc01c67` | The verify run whose review found a stored XSS in agent-written UI code and stopped the ship (`REVIEW-RESIDUAL-SECURITY`). |
| `implement-decision-0022-reforgin-54a88e9b` | The run that implemented the reforging law — and was stopped by the severity-blind rule it retires: the last guillotine. Its review's medium finding was answered before merge ([PR #87](https://github.com/feedback-loop-ai/brokkr/pull/87)). |
| `brokkr-export-gains-redact-a-san-3d19f5c1` | The wager, crew A (claude, `recipes/fast`): the same commission as crew B, judged by artifacts. |
| `brokkr-export-gains-redact-a-san-c5d011df` | The wager, crew B (codex, `recipes/fast-codex`, parity rigging). The landed feature is the judged synthesis of both. |
| `implement-decision-0023-phase-1--e58706d5` | The first complete reforging arc (decision 0022, exercised end to end): three reviews, two reforgings, two parks, two recorded operator rulings, and a lawful ship — 897 events, one story. |

One honest wrinkle, visible in the evidence itself: two review notes quote the
`file://` carve-out they were flagging, so the generic string `/home/` survives
inside prose *about* the declared bound — with every identity already a
placeholder. The redaction's manifest declares exactly this limit; the evidence
demonstrates its own disclosure.
