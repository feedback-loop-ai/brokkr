# 0040 — Relay-Router: A Model Routing System for Real-World Agents

Source: https://arxiv.org/abs/2612.10269
Authors: Pengfei Yao, Junhao Yu, Chuanrui Hu, Yunyun Han, Yafeng Deng (no affiliation printed on the arXiv abstract page)
Read: 2026-12-15
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-aaad1528, 2026-12-15

## Summary

Submitted 2026-12-07 (cs.AI). Model routing promises frontier agent
quality at lower inference cost, but routers calibrated on list prices
and static single-turn benchmarks falter in real workflows: task
bottlenecks surface only after environment interaction, so upfront
dispatch is unreliable; frequent mid-task switching triggers costly
prefix-cache rewrites; and weaker models inflate step counts and
multi-turn rework. Relay-Router instead jointly models prefix-cache
billing and usage inflation offline to select partner models by actual
cost under quality constraints. At runtime a fine-tuned 4B discriminative
router uses paired model cards and retrieved same-pair outcomes for
two-stage relay routing: clear routine requests go directly to the weak
model, while remaining tasks run on the strong model for the first three
working steps before a single optional handoff — a bound on
cache-rewrite overhead that adapts to recurring tasks without
retraining. A controlled user simulator grounded in large-scale real
session statistics enables closed-loop multi-turn evaluation of task
quality and actual cost.

Across three model pairs in single-turn, multi-turn and cross-harness
multi-agent evaluations on TwinRouterBench, Relay-Router matches
strong-model pass rates (−0.5% on average, −2.1% at worst) while cutting
mean actual cost by about 42% (up to 62%); at matched cost it
outperforms random routing by 3.0% on average, ahead of eight mainstream
baselines (the runner-up, R2-Router, by 2.4%).

Read at the depth of the arXiv abstract page; the full text was not
fetched in this run.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Price dispatch on measured actual cost — prefix-cache billing and usage inflation included — never on list price | alternative | decision 0030, decision 0034: Brokkr measured the cache effect once where it controls it, the resume lift from a ~75% cold plateau to 92–96%, and the sealed seat record carries per-turn model, usage and cost evidence; economics itself stays out of the engine's routing by ruling |
| 2 | Route requests at runtime between a weak and a strong model under a quality constraint | declined | decision 0021, decision 0031: model policy is the law, not the scorecard — every model-backed invocation is compile-refused unless explicitly pinned, the served model is evidence and never a configured guess, and the engine parks rather than substitutes |
| 3 | Bound the cache-rewrite overhead of handoffs: a strong-model head start of three working steps, then at most one handoff | alternative | decision 0030, decision 0056: Brokkr keeps the cache by rejoining a seat's own session with its class re-imposed — only the instance that opened a session may resume it — and every gate starts fresh, so handoffs sit at phase boundaries, never mid-turn |
| 4 | Put a learned discriminative router (a fine-tuned 4B) in the dispatch path | declined | decision 0001, decision 0004: no control-plane verdict is ever produced by a model, conditions fail closed in the pure core, and admission measures determinate facts — memory, idle cores, declared demand — not a learned score |
| 5 | Evaluate crew economics closed-loop against a simulator grounded in real session statistics | alternative | decision 0075, decision 0058: Brokkr's evidence road is the wager on real runs — a forced crew pins one model per office with no fallback, and a harness or model is promoted only on the wager's journal evidence, with no simulated users anywhere in the loop |
| 6 | Compute actual cost per accepted outcome, decomposed into cache billing and step inflation, as the objective crews are optimized against | not-planned | |

## Candidates

Finding 6. The seat record already carries the raw terms — per-turn
usage, effort, reasoning tokens, and cost where the harness reports one
— and decision 0112's readout aggregates per recipe and per phase, but
nothing prices an accepted change, and the open cost-per-accepted-change
question this registry carried in entry 0032 (finding 2, ruled to #224)
is where this paper's decomposition belongs: a run's actual cost is not
its token bill once session rejoin (decision 0030) and step inflation
from weaker hires enter. Relay-Router's ~42% mean saving is a claim
about its authors' model pairs and benchmark, not a number Brokkr should
adopt — but the accounting shape is portable, and the journal is exactly
the instrument to compute it on. A wager in the manner of decision 0058
(a scoped cheaper crew on one recipe, scored by the gate and priced by
the record) would produce Brokkr's own number; the paper supplies the
hypothesis and the cost model, not the ruling.
