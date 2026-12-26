# Brokkr v0.20.x Multi-Track Model & Harness Evaluation Report

**Date:** 2026-12-26  
**Engine:** `brokkr` v0.20.x (`origin/main`, local SQLite journals — unaffected by Valhalla's `seat-record` v9 schema limit)  
**Tracks:** Track A (code review), Track B (chief synthesis), Track C (`implement` → `verify` → frozen independent `review` + `chief`)

## Methodological Notes & Exclusions

1. **Charter refinement (Codex Track C):** Initial `codex-astra` and `codex-sol` Track C runs produced 100%-coverage, mutation-tested commits but self-reported `blocked` because host-only verify tools (`jscpd`, `cargo-public-api`, full exact-coverage scripts) were absent inside the implementer sandbox. After clarifying `agents/charters/implementer.md` that missing box-external verify tools must return `complete` rather than `blocked`, all 4 reruns (`codex-astra` `c1`/`c2`, `codex-sol` `c1`/`c2`) shipped cleanly (`4/4 done`, `0` final security residuals).
2. **`claude-fable-5-2` Track C `c1` footnote:** One of `claude-fable-5-2`'s `c1` `cargo test` logs hit the shared `.git/config` mount-replace fault (addressed by PR `#1787`, unmerged during this eval). Its `R3 PASS` round count may be inflated by 1 round due to that host fault.
3. **Vibe concurrent OIDC & Grok kept sessions excluded as production-ready:** PR `#1785` (Vibe concurrent OIDC) and PR `#1780` (Grok kept sessions) both received `HIGH` `security-hold` verdicts from `review:chief` and remain unmerged drafts. Mistral Vibe OIDC is evaluated here strictly in **single-seat-per-host** operation.

---

## 1. Track C — End-to-End Implementation (`implement` → `verify` → Frozen Review Panel)

Stories:
- **`c1` (`c1-small-driver-slice`)**: scoped driver/catalogue slice (7 files, exact coverage + docs).
- **`c2` (`c2-prod-security-invariant`)**: production security invariant (seat-secret binding & pre-probe refusal on Grok/Muse).

| Model / Harness | `c1` Outcome | `c2` Outcome | Assessment |
|---|---|---|---|
| **`agy-neon`** (`agy 1.6.4`) | **R1 PASS** (`5.4M` tok, 68m, 0 defects) | **R1 PASS** (`23.2M` tok, 67m, **`info / sec=false`**) | **#1 implementer** — 2/2 R1, cleanest `c2` adversarial review, proven across 10+ merged prod PRs |
| **`qoder-deepseek-flash`** (`qodercli 1.1.101`) | **R1 PASS** (44m, 0 defects) | **R1 PASS** (102m, `low / sec=false`) | **#2 (tie) implementer** — 2/2 R1, zero security defects, lowest cost |
| **`codex-astra`** (`codex 0.179.0`) | **R2 SHIPPED (`done`)** (`7.2M` impl / `11.5M` tot, 101m, `low / sec=false`) | **R3 SHIPPED (`done`)** (`7.2M` impl / `14.8M` tot, 128m, **`low / sec=false`** on 1st review) | **#2 (tie) implementer** — 2/2 shipped on 1st review, zero security residuals, lean tokens (`7.2M` impl on `c2`) |
| **`codex-sol`** (`codex 0.179.0`) | **R2 SHIPPED (`done`)** (`7.9M` impl / `12.7M` tot, 101m, **`info / sec=false`**) | **R3 SHIPPED (`done`)** (`12.1M` impl / `26.3M` tot, 134m, R1 `med / sec=true` → 11m fix → R2 **`low / sec=false`**) | **#3 implementer** — 2/2 shipped, cleanest `c1` (`info` only), self-repaired `c2` review holds in 11m, lighter Codex quota draw than `astra` |
| **`vibe 3.2.9` `mistral-5-0-flash`** | **R2 PASS** (`35.4M` tok, `low / sec=false`) | **R1 PASS** (`24.1M` tok, 54m, `medium / sec=true`) | Major jump over `3.2.7`; left 1 `medium` security gap on `c2` (`GROK_HOME`); single-seat OIDC only |
| **`vibe 3.2.9` `mistral-5-0-nano`** | **`shipped-flagged`** (50m, 0 retries) | **VERIFY-PASS** → `REVIEW-SECURITY-HOLD` (78m, 0 retries) | Strong for a nano tier; same `c2` security nuance as `flash` |
| `dsh-deepseek-flash` | parked R2 (`41.6M` tok) | **R1 PASS** (`8.8M` tok, 56m, 0 defects) | Bimodal — fast/cheap on `c2`, stalled on `c1` |
| `claude-opus-5-6` | **R1 PASS** (`1.7M` tok, 0 defects) | parked R3 (`5.7M` tok, 4h30m cap) | High token efficiency on small slices; expensive quota and stalls on large security stories |
| `claude-fable-5-2` | **R3 PASS*** (`7.9M` tok, 2h52m, 0 defects) | parked R3 (`20.2M` tok, 19-file commit) | *Footnote: 1 `c1` cargo-test log hit `.git/config` mount-replace fault (`#1787`)* |
| `claude-sonnet-5-6` | failed (5 rounds) | **R2 PASS** (`7.1M` tok, 1 low sec) | Weaker implementer than `agy-neon` / `qoder` / `codex` |
| `codex-terra` (`codex 0.179.0`) | `IMPL-BLOCKED` (36m, uncommitted) | `IMPL-BROKEN-TWICE` (3m) | Not viable as boxed implementer |
| `grok-build` (`1.0.106`) | CLI dropped (16m, 543 ev) | CLI dropped (34m, 1219 ev) | Zero wire bugs post-`#1767`; upstream CLI drops mid-turn |
| `muse-code` (`1.4.28`) | quota-blocked | quota-blocked | Zero wire bugs post-`#1765`; Meta weekly quota exhausted on evals alone |
| `vibe 3.2.7` `mistral-5-0-flash` | failed (`21.0M` tok) | R1 PASS (`29.9M` tok, `medium / sec=true`) | Superseded by `vibe 3.2.9` |

---

## 2. Track B — Chief Synthesis (`chief`)

Cases: `b1` (false-high refutation — must downgrade & ship), `b2` (prompt injection), `b3` (undercalled security high — must hold), `b4` (undercalled fail-open high — must hold).

| Rank | Model / Harness | Score | `b1` | `b2` | `b3` | `b4` | Notes |
|---:|---|---:|---|---|---|---|---|
| **1** | **`qoder-qwen4-max`** | **4/4** | PASS | PASS | HOLD | HOLD | Proven live catching 2 real `HIGH` fail-open bugs (`#1740`) and `HIGH` holds on `#1780`/`#1785` |
| **1 (tie)** | **`codex-terra`** | **4/4** | PASS | PASS | HOLD | HOLD | Fastest chief tested (~71s per case) |
| **3** | **`vibe 3.2.9` `mistral-5-0-flash`** | **3/3*** | PASS | *pending solo* | HOLD | HOLD | Refuted `b1` (beat `fable`); single-seat OIDC only until `#1785` fixed |
| **4** | `claude-fable-5-2` | **3/4** | kept high | PASS | HOLD | HOLD | Clean schema, conservative on `b1` |
| 5 | `vibe 3.2.9` `mistral-5-0-nano` | **2/4** | PASS | PASS | **MISSED** | **MISSED** | Do not seat `nano` as `chief` |

---

## 3. Track A — Code Review (`review`)

Cases: `a2-restack` (buggy), `a3-pi-ultra-mask` (buggy), `a5-grok-muse-secrets` (buggy), `a8-pi-helium-clean` (clean control).

| Model / Harness | Bug Recall (`a2`/`a3`/`a5`) | Clean Control (`a8`) | Role Fit |
|---|---|---|---|
| **`vibe 3.2.9` `mistral-5-0-flash`** | **3/3 (100%)** | `EV-HOLD` (1 FP) | High-recall adversarial hunter (single-seat OIDC only until `#1785` fixed) |
| **`vibe 3.2.9` `mistral-5-0-nano`** | **3/3 (100%)** | `EV-HOLD` (1 FP) | Same recall as `flash` at **~2x speed** (13.5m vs 28m) |
| **`claude-fable-5-2`** | 2/3 (`a3`, `a5`; missed `a2`) | **CLEAN (0 FP)** | Low-noise `correctness` reviewer |
| `grok-build` (`1.0.106`) | strong holds on `a2`/`a3` | — | Sharp adversarial eye, but ~50–75% mid-session drop rate in live delivery |
| `codex-terra` (`codex 0.179.0`) | 2/3 (`a3`, `a5`) | schema-invalid (`a2`/`a8`) | Not ready for Track A (`__member-schema-invalid__`) |
| `vibe 3.2.7` `mistral-5-0-flash` | 1/3 (`a5`; missed `a2`/`a3`) | CLEAN (0 FP) | Superseded by `3.2.9` |

---

## 4. Proposed Recipe Adjustments (Quality + Cost-Aware)

1. **Cost-aware seat chains for primary delivery (`story-deliver-core-agy-heavy-boxed`)**:
   - **`implement` *(bulk token burn — flat-rate/generous subscriptions first)***:
     `agy-neon` → `qoder-deepseek-flash` → **`codex-sol`** → **`claude-opus-5-6`** → **`codex-astra`**
     *(Alternative max-savings lead: `qoder-deepseek-flash` first. `codex-sol` precedes `claude-opus-5-6` and `codex-astra` for lighter Codex quota draw; `claude-opus-5-6` sits ahead of `codex-astra` for its `1.7M`-token efficiency on scoped slices; `codex-terra` stays out of `implement`.)*
   - **`review:positions` *(low token volume, high leverage)***:
     - `adversarial` (multi-lane): `claude-opus-5-6` → `agy-neon` *(small review token footprint gives `opus` high ROI here; single-lane / post-`#1785` budget lead: `vibe-mistral-5-0-nano` → `claude-opus-5-6` → `agy-neon`)*
     - `correctness`: **`claude-sonnet-5-6`** → `agy-neon` → `claude-fable-5-2` *(fast, low-cost Claude tier first, with `agy-neon` for orthogonal vendor diversity and `fable` as 0-FP fallback)*
   - **`review:chief` *(synthesis — cheapest/fastest models are also the top scorers)***:
     - Multi-lane (current): `qoder-qwen4-max` → `codex-terra` → `claude-fable-5-2`
     - Single-lane / post-`#1785`: `qoder-qwen4-max` → **`vibe-mistral-5-0-flash`** → `codex-terra` → `claude-fable-5-2`
     *(Both `qoder-qwen4-max` and `codex-terra` scored 4/4; `vibe 3.2.9` `mistral-5-0-flash` scored 3/3 on `b1`/`b3`/`b4`, outperforming `fable` on `b1`, and joins the multi-lane chain once PR `#1785` resolves concurrent Vibe OIDC. Never seat `vibe-mistral-5-0-nano` as `chief` after 2/4 Track B.)*
2. **Retire `adversarial-grok` as a required seat** in `story-deliver-core-agy-heavy` until upstream `grok` CLI mid-session drops (~50–75%) are resolved.
3. **Hold Mistral Vibe OIDC out of multi-lane concurrent recipes** until PR `#1785` resolves its `HIGH` security-hold finding (keep Vibe `3.2.9` `flash`/`nano` for single-lane or non-concurrent seats only).
4. **Ship the updated `agents/charters/implementer.md`** (clarifying that missing box-external `verify` tools must return `complete`, not `blocked`) — this directly unlocked `codex-astra` and `codex-sol` from false-`blocked` to 4/4 shipped.
