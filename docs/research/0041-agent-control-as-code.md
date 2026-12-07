# 0041 — Agent Control as Code: A Declarative Specification for Cross-Plane Agent Governance

Source: https://arxiv.org/abs/2612.03493
Authors: Jun He, Deying Yu (OpenKedge.io)
Read: 2026-12-07
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-61063533, 2026-12-07

## Summary

Autonomous AI systems often scatter operational rules across reasoning
harnesses, authorization gateways, coordination services, and execution
targets; the normative fragmentation breaks cross-plane alignment,
causing authority drift (admitting unauthorized actions) or discretion
loss (blocking delegated ones). Agent Control as Code (ACaC; 24 pages,
4 figures, 16 tables) is an implementation-independent contract over
four primitives — hard policies, mandates, defeasible tenets, and
post-action obligations — unifying partial-observability correctness,
compositional coverage, and scoped reasoning reuse with AST-derived
contrastive refusals. Under stated assumptions the authors prove
commitment-boundary coverage, draining safety, unified mode-indexed
global safety, and conditional behavioral autonomy-loss reduction under
preflight envelopes.

The verification is heavy. Native Cedar evaluation matches across 6,144
bounded states and catches 5 of 5 planted defects, corroborated per
policy via Z3 SMT; Python and TLA+/TLC model checking verify revocation,
split-store recovery, draining, and global composition with zero
violations across 11,114 distinct TLC states, killing 9 of 9 Python and
5 of 5 TLC mutants; a four-process loopback execution records zero
safety violations. A live LLM study replayed from retained logs carries
the governance contrast: prose-only rules triggered unnecessary
escalations in 19 of 25 replays on GPT-5.6 and 6 of 25 on claude-fable-5,
structured preflight eliminated them at 0 of 25, and cumulative feedback
reached 60 of 60 authorized resolutions against 11 of 60 for the
baseline (10 of 59 excluding one outlier). The reference implementation
kedgespec compiles one versioned declaration — a typed Normative
Intermediate Representation — into agent guidance and native Cedar and
OPA artifacts under plan and apply, binds supported actions to their
provider's checks and receipts in Normative Execution Contracts, and
links judgment records to source rules, evidence, and outcomes in a
Normative Reasoning Ledger. The authors are the same pair as ruled
entry 0009.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Governance rules are typed declarations compiled into enforcement artifacts, not prose the model is asked to obey | implemented | decision 0004 and decision 0002 and `policy/phase-machine.json`: the production table is data a pure core evaluates strictly, every condition fails closed, and loader refusals — presence, order, liveness — prove the table before it runs |
| 2 | Prose-only rules triggered unnecessary escalations in 19 of 25 replays; a structured preflight eliminated them at 0 of 25 | implemented | decision 0106 and decision 0092 and decision 0071: every park names its typed reason and facts, an environment block parks for the operator while a work block routes as before, and the deterministic gates hold every rule a gate can hold |
| 3 | Separate the normative vocabulary by strength — hard rules, mandates, defeasible preferences, post-action duties | alternative | `docs/decisions/README.md` and decision 0081: Brokkr separates normative force across numbered decisions as law, policy-table rules as hard closed endings, and charters as judgment, and a ruling enforceable deterministically must name its enforcement binding or call itself judgment-guidance |
| 4 | A committed effect carries its receipt and its recovery duty: obligations belong to the contract, not to afterthought | implemented | decision 0028 and decision 0141 and decision 0100: a keep-ref plants by itself at every conclusion for each cited SHA, recovery bundles capture the manifest, artifacts and git anchor with the inventory written last, and backups ship one consistent snapshot with a versioned inventory |
| 5 | Model-check the governance machine and kill mutants of the checker itself — 11,114 TLC states, 14 of 14 mutants here | alternative | decision 0050 and decision 0071: Brokkr proves stated properties over every shipped table and requires every new test to bind, so a compiling mutation that removes the behaviour must fail it — but runs no temporal model checker over the phase machine |
| 6 | Every judgment record links back to the source rules, the evidence, and the outcome it governed | implemented | decision 0034 and decision 0109 and decision 0047: the seat record is a frozen contract, findings are seat-written with covered identities engine-written, and an operator supersession names the finding sequence closed and the ruling that closed it |
| 7 | A refusal is contrastive: it names the rule and the fact it read, so a denial is checkable | implemented | decision 0094 and decision 0040 and decision 0066: every entry refusal names its first fact, a model-flag refusal names the flag it read, and a launch refusal names the control that was missing |

## Candidates

The live-study numbers — 19 of 25 unnecessary escalations under prose,
0 of 25 under a structured preflight — are a receipt for a measurement
Brokkr can run on itself: how many parks are unnecessary. The journal
already records the operator closing or retrying a park with no new fact
(decision 0064's operator endings, decision 0047's supersessions). A
Muninn read counting parks whose reason the operator reversed without a
fact change would say whether a seat-facing preflight digest — what this
seat may do, must check, and cannot touch, assembled from the grants the
run manifest already pins — is worth building under decision 0065's
slice work. I flag the measurement first and leave every row as
classified.
