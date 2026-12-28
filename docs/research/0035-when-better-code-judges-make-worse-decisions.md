# 0035 — When Better Code Judges Make Worse Decisions: Correlated Errors, Docstring Bias, and Cross-Modal Peer Prediction for Live RL

Source: https://zenodo.org/records/24898968
Authors: Alexander Richard Towell (Southern Illinois University Edwardsville)
Read: 2026-12-28
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-accc4414, 2026-12-28

## Summary

Published on Zenodo 2026-12-06, version 1.0.0: a 4-page two-column
workshop paper with LaTeX, figure source and audited raw JSON summaries
(EXP-013 through EXP-035) pinned to GitHub commit dfac17a in
queelius/big-probs. RL for code often relies on partial execution tests
and ensembles of LLM judges when complete suites are unavailable; the
paper shows both standard defenses break under realistic optimization
pressure. First, cross-family open-weight judges (Qwen2.5-7B-Instruct,
Llama-3.1-8B-Instruct, Phi-4-14B) do not fail independently: switching
from raw completion to native chat prompting improves individual accuracy
yet drives the Qwen2.5-7B versus Phi-4-14B error correlation up to
+0.774 on real MBPP stealth bugs, collapsing three model families to
1.25 Kish effective votes. Second, holding the executable Python body
strictly identical and toggling only an authoritative docstring shifts
Qwen2.5-7B chat by +4.88 log-odds on structured stealth bugs (+1.56 on
real MBPP stealth bugs) while lowering its score on clean correct code
(-1.72). Against both, the author pairs a deterministic partial-test
gate with three mechanisms: zero-cost mixed-format judge panels that cut
cross-family error correlation by -0.091 to -0.098; calibration-adaptive
K=4 Multi-Null Peer Prediction that removes 85 to 95 percent of
within-body docstring bias and achieves top minimax Best-of-8 accuracy
across reversed, balanced and confounded style regimes (86.7 percent
controlled, 76.4 percent official MBPP); and a 2 percent randomized
regret-CUSUM spot-audit monitor. In live low-KL GRPO (beta 0.001) across
three seeds on official Google Research MBPP (60 train, 40 strictly
unseen tasks), partial tests alone degrade unseen greedy accuracy below
the untrained base model (39.2 +/- 3.3 percent versus 43.3 +/- 0.8),
while strictly train-only cross-modal K=4 Peer Prediction leads every
accuracy mean (46.0 +/- 2.3 unseen sampled, 49.2 +/- 2.2 unseen greedy)
and cuts 2 percent regret-CUSUM alarms on 3 of 3 seeds (22.8 +/- 2.7
versus 38.8 +/- 4.1 raw Qwen2.5-7B), holding from a self-rollout 50/50
docstring-primed policy (50.0 versus 42.5 unseen greedy; 10.0 versus
26.5 alarms). The deposit is an archival citation, not formal peer
review; AI assistance is disclosed.

Read at the depth of the Zenodo record's description, which is the
author's extended abstract; the PDF was not parsed in this run.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Measure judge error correlation across families before counting votes: better individual judges correlated up to +0.774 and collapsed three families to 1.25 effective votes | alternative | decision 0041, decision 0045, `docs/research/0009-illusion-of-independent-quorums.md`: Brokkr requires two model families on every panel and crosses the vendor line at first hire (both rulings built) — diversity by construction, while the effective number of independent votes is never measured |
| 2 | Mix verdict formats within a panel to decorrelate judge errors at zero cost (-0.091 to -0.098) | not-planned | |
| 3 | An authoritative docstring alone, over a strictly identical body, swings a judge by +4.88 log-odds for and -1.72 against | not-planned | |
| 4 | Pair every LLM judge with a deterministic partial-test gate; judges alone under optimization pressure degraded results below the untrained base | implemented | decision 0041, `recipes/brokkr-fast/scripts/verify-seat.sh`: the deterministic verify office — formatter, linter with warnings denied, the whole suite, a bundle compile — runs beneath every judge, and judges never fix or waive it |
| 5 | Spot-audit the judge at a randomized rate with a regret-tracking monitor (2 percent regret-CUSUM) | not-planned | |
| 6 | Do not train code models on partial tests or judge scores alone: live RL on them degraded unseen accuracy below the base model | declined | decision 0001, decision 0021: Brokkr trains no model and admits no control-plane verdict by model output — reward design sits outside what the product builds, by mission |

## Candidates

Findings 2, 3 and 5 are one program: instrument the panel Brokkr
already runs. Every lane verdict, its findings and its vendor are
journaled, so two reads are cheap and neither rules anything. First, an
effective-votes read: compute pairwise error correlation and Kish
effective votes across lanes and vendors over real runs, the way the
paper does over MBPP — it would say whether decision 0045's vendor-line
crossing buys the independence it was ruled for, or whether the lanes
are 1.25 votes wearing five hats. Second, a docstring-probe wager: plant
body-identical variants that differ only in an authoritative comment and
measure verdict flips per lane; the mutation gate's own logic (a check
that cannot fail checks nothing) applies to judges too. The 2 percent
randomized spot-audit is the smallest third step: re-judge a random
slice of settled verdicts with a cross-vendor seat and track regret over
time, in the manner of Muninn (proposals only).
