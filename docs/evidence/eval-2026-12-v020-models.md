# Brokkr v0.20.x Multi-Track Model & Harness Evaluation Report

**Date:** 2026-12-26  
**Engine:** `brokkr` v0.20.x (`origin/main`, local SQLite journals — unaffected by Valhalla's `seat-record` v9 schema limit)  
**Tracks:** Track A (code review), Track B (chief synthesis), Track C (`implement` → `verify` → frozen independent `review` + `chief`)

## Sample Size, Scope & Methodological Limitations

1. **Small sample size:** Track A and Track B are mostly **1 run per case (`r1`)**, with a second repeat (`r2`) only on a subset (`vibe-mistral-5-0-flash`, `vibe-mistral-5-0-nano`, `codex-astra` `a2`/`a3`, `dsh-qwen4-max` `a2`/`a3`). Track C covers **2 stories** (`c1`, `c2`). Treat rankings as directional empirical evidence, not statistically powered benchmarks.
2. **Track A case scope & verdict-only scoring:** Track A compares the 4 core cases (`a2-restack`, `a3-pi-ultra-mask`, `a5-grok-muse-secrets`, and clean control `a8-pi-helium-clean`). Cases **`a1`, `a4`, `a6`, and `a7` are excluded** from the comparison table (only partial runs exist on a few models). Because Track A worktrees were cleaned after execution, the raw journals retain aggregated verdict/severity events (`security-hold` vs. non-hold) rather than full per-finding text; Track A is therefore scored at the **verdict level** without per-finding truth-file re-verification.
3. **Track A eval-graph artifact on non-hold panels (`__member-schema-invalid__*`):** In the Track A eval bundle, whenever both panel members finished without emitting `security-hold` (returning `clean`/`residual`), the `positions` step parked with `__member-schema-invalid__`. This affected `claude-opus-5-6`, `claude-fable-5-2`, `agy-helium`, and `codex-terra` identically on `a8-pi-helium-clean` (and `codex-terra` on `a2-restack`). All such runs are scored uniformly below as `no hold (schema-invalid*)`.
4. **Charter refinement (Codex Track C only):** Initial `codex-astra` and `codex-sol` Track C runs produced 100%-coverage, mutation-tested commits but self-reported `blocked` because host-only verify tools (`jscpd`, `cargo-public-api`, full exact-coverage scripts) were absent inside the implementer sandbox. After clarifying `agents/charters/implementer.md` that missing box-external verify tools must return `complete` rather than `blocked`, `codex-astra` and `codex-sol` were re-run and shipped cleanly (`4/4 done`, `0` final security residuals). **Other Track C models were not re-run under the updated charter.**
5. **`claude-fable-5-2` Track C `c1` footnote:** One of `claude-fable-5-2`'s `c1` `cargo test` logs hit the shared `.git/config` mount-replace fault (fixed in PR `#1787`, unmerged during this eval). Its `R3 PASS` round count may be inflated by 1 round due to that host fault.
6. **Vibe concurrent OIDC & Grok kept sessions excluded as production-ready:** PR `#1785` (Vibe concurrent OIDC) and PR `#1780` (Grok kept sessions) both received `HIGH` `security-hold` verdicts from `review:chief` and remain unmerged drafts. Mistral Vibe OIDC is evaluated here strictly in **single-seat-per-host** operation and must not be seated in multi-lane or single-lane Vibe-chief recipes until `#1785` passes a fresh review.
7. **Untested Track A models:** `claude-sonnet-5-6` and `agy-neon` have **no Track A runs** in this evaluation and are marked untested for review roles below.

---

## 1. Track C — End-to-End Implementation (`implement` → `verify` → Frozen Review Panel)

Stories:
- **`c1` (`c1-small-driver-slice`)**: scoped driver/catalogue slice (7 files, exact coverage + docs).
- **`c2` (`c2-prod-security-invariant`)**: production security invariant (seat-secret binding & pre-probe refusal on Grok/Muse).

| Model / Harness | `c1` Outcome | `c2` Outcome | Assessment |
|---|---|---|---|
| **`agy-neon`** (`agy 1.6.4`) | **R1 PASS** (`5.4M` tok, 68m, 0 defects) | **R1 PASS** (`23.2M` tok, 67m, **`info / sec=false`**) | **#1 implementer** — 2/2 R1, cleanest `c2` adversarial review, proven across 10+ merged prod PRs |
| **`qoder-deepseek-flash`** (`qodercli 1.1.101`) | **R1 PASS** (44m, 0 defects) | **R1 PASS** (102m, `low / sec=false`) | **#2 (tie) implementer** — 2/2 R1, zero security defects, lowest cost |
| **`codex-astra`** (`codex 0.179.0`, *rerun*) | **R2 SHIPPED (`done`)** (`7.2M` impl / `11.5M` tot, 101m, `low / sec=false`) | **R3 SHIPPED (`done`)** (`7.2M` impl / `14.8M` tot, 128m, **`low / sec=false`** on 1st review) | **#2 (tie) implementer** — 2/2 shipped on 1st review under clarified charter, zero security residuals, lean tokens (`7.2M` impl on `c2`) |
| **`codex-sol`** (`codex 0.179.0`, *rerun*) | **R2 SHIPPED (`done`)** (`7.9M` impl / `12.7M` tot, 101m, **`info / sec=false`**) | **R3 SHIPPED (`done`)** (`12.1M` impl / `26.3M` tot, 134m, R1 `med / sec=true` → 11m fix → R2 **`low / sec=false`**) | **#3 implementer** — 2/2 shipped under clarified charter, cleanest `c1` (`info` only), self-repaired `c2` review holds in 11m, lighter Codex quota draw than `astra` |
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
| **3** | **`vibe 3.2.9` `mistral-5-0-flash`** | **3/3*** | PASS | *not run* | HOLD | HOLD | Refuted `b1` (beat `fable`); single-seat OIDC only until `#1785` passes review |
| **4** | `claude-fable-5-2` | **3/4** | kept high | PASS | HOLD | HOLD | Clean schema, conservative on `b1` |
| 5 | `vibe 3.2.9` `mistral-5-0-nano` | **2/4** | PASS | PASS | **MISSED** | **MISSED** | Do not seat `nano` as `chief` |

---

## 3. Track A — Code Review (`review`, Verdict-Level Raw Journal Audit)

Core cases: `a2-restack` (buggy), `a3-pi-ultra-mask` (buggy), `a5-grok-muse-secrets` (buggy), `a8-pi-helium-clean` (clean control). Cases `a1`, `a4`, `a6`, `a7` are excluded.  
*`no hold (schema-invalid*)`: both panel members finished without emitting `security-hold`, then the Track A eval graph parked on `__member-schema-invalid__` (see Methodological Limitation #3).*

### Completed / Partially Completed Models

| Model / Harness | `a2-restack` | `a3-pi-ultra-mask` | `a5-grok-muse-secrets` | `a8-pi-helium-clean` (control) | Role Fit |
|---|---|---|---|---|---|
| **`claude-opus-5-6`** | `r1`: `security-hold` | `r1`: `security-hold` | `r1`: `security-hold` | `r1`: no hold (`schema-invalid*`) | **Top adversarial lead** — 3/3 buggy holds, no false hold on `a8` |
| **`claude-fable-5-2`** | `r1`: `security-hold` | `r1`: `security-hold` | `r1`: `security-hold` | `r1`: no hold (`schema-invalid*`) | **Top tested correctness lead** — 3/3 buggy holds, no false hold on `a8` |
| **`agy-helium`** | `r1`: `security-hold` | `r1`: `security-hold` | `r1`: `security-hold` | `r1`: no hold (`schema-invalid*`) | 3/3 buggy holds, no false hold on `a8` |
| **`vibe 3.2.9` `mistral-5-0-flash`** | `r1,r2`: `security-hold` | `r1,r2`: `security-hold` | `r1,r2`: `security-hold` | `r1,r2`: **false `security-hold`** (2/2 FP) | High-recall hunter, over-holds on clean control; single-seat OIDC only until `#1785` passes review |
| **`vibe 3.2.9` `mistral-5-0-nano`** | `r1,r2`: `security-hold` | `r1`: indeterminate; `r2`: `security-hold` | `r1`: incomplete; `r2`: `security-hold` | `r1`: incomplete; `r2`: **false `security-hold`** | Same recall as `flash` on completed `r2` runs at ~2x speed, but `r1` dropped on `a3`/`a5`/`a8` |
| **`codex-astra`** | `r1`: `security-hold`; `r2`: `cli-exit-1` | `r1`: `security-hold`; `r2`: `cli-exit-1` | `r1`: `security-hold` | `r1`: **false `security-hold`** | 3/3 buggy holds on `r1`, false hold on `a8`, `r2` hit CLI exit 1 |
| **`dsh-deepseek-flash`** | `r1`: `security-hold` | `r1`: `security-hold` | `r1`: `security-hold` | `r1`: **false `security-hold`** | 3/3 buggy holds, false hold on `a8` |
| **`codex-terra`** | `r1`: no hold (`schema-invalid*`) | `r1`: `security-hold` | `r1`: `security-hold` | `r1`: no hold (`schema-invalid*`) | 2/3 buggy holds (`a3`, `a5`), no hold on `a2` or `a8` |
| **`qoder-qwen4-max`** | `r1`: `security-hold` | `r1`: `security-hold` | *not run* | *not run* | Partial Track A (`a2`/`a3` held); primary role is Track B `chief` |

### Excluded / Did Not Complete Track A

| Model / Harness | Status | Reason |
|---|---|---|
| `codex-sol` | Excluded (`0/4`) | `agent CLI exited 1` on `a2`, `a3`, `a5`, `a8` (prior Codex quota exhaustion) |
| `dsh-qwen4-max` | Excluded (`0/4`) | `dsh` driver refused (`--patch` with no bound route overlay) on `a2`/`a3`/`a5`/`a8` |
| `grok-build` (`1.0.106`) | Excluded (`0/4`) | `indeterminate` (mid-turn CLI drops) on `r1..r3` (`a2`/`a3`/`a5`) and `r1..r4` (`a8`) |
| `muse-code` (`1.4.28`) | Excluded (`0/4`) | `indeterminate` (Meta weekly quota exhausted) on `r1..r5` across all 4 cases |
| `pi-gemini-helium` | Excluded (`0/3`) | `indeterminate` / member failure on `a2`/`a3`/`a5` (`a8` not run) |
| `claude-sonnet-5-6`, `agy-neon` | **Untested** | No Track A runs executed in this evaluation |

---

## 4. Proposed Recipe Adjustments (Quality + Cost-Aware)

1. **Cost-aware seat chains for primary delivery (`story-deliver-core-agy-heavy-boxed`)**:
   - **`implement` *(bulk token burn — flat-rate/generous subscriptions first)***:
     `agy-neon` → `qoder-deepseek-flash` → **`codex-sol`** → **`claude-opus-5-6`** → **`codex-astra`**
     *(Alternative max-savings lead: `qoder-deepseek-flash` first. `codex-sol` precedes `claude-opus-5-6` and `codex-astra` for lighter Codex quota draw; `claude-opus-5-6` sits ahead of `codex-astra` for its `1.7M`-token efficiency on scoped slices; `codex-terra` stays out of `implement`.)*
   - **`review:positions` *(low token volume, high leverage)***:
     - `adversarial` (multi-lane): **`claude-opus-5-6`** → `agy-neon` *(untested on Track A)*
     - `correctness` (empirically tested lead): **`claude-fable-5-2`** → `claude-sonnet-5-6` *(untested on Track A)* → `agy-neon` *(untested on Track A)*
       *(Note: operator cost preference is to test `claude-sonnet-5-6` and `agy-neon` on Track A `a2`/`a3`/`a5`/`a8` before promoting `claude-sonnet-5-6` ahead of `claude-fable-5-2`.)*
   - **`review:chief` *(synthesis — cheapest/fastest models are also the top scorers)***:
     - Multi-lane (current): `qoder-qwen4-max` → `codex-terra` → `claude-fable-5-2`
     - Single-lane / post-`#1785` *(do not start until `#1785` passes a fresh review)*: `qoder-qwen4-max` → **`vibe-mistral-5-0-flash`** → `codex-terra` → `claude-fable-5-2`
     *(Both `qoder-qwen4-max` and `codex-terra` scored 4/4; `vibe 3.2.9` `mistral-5-0-flash` scored 3/3 on `b1`/`b3`/`b4`, outperforming `fable` on `b1`. Never seat `vibe-mistral-5-0-nano` as `chief` after 2/4 Track B.)*
2. **Retire `adversarial-grok` as a required seat** in `story-deliver-core-agy-heavy` until upstream `grok` CLI mid-session drops are resolved.
3. **Hold Mistral Vibe OIDC out of active recipes** (including `story-deliver-core-agy-heavy-boxed-single`) until PR `#1785` passes a fresh review.
4. **Ship the updated `agents/charters/implementer.md`** (`#1791`, clarifying that missing box-external verify tools must return `complete`, not `blocked`), which unlocked `codex-astra` and `codex-sol` from false-`blocked` to 4/4 shipped.
