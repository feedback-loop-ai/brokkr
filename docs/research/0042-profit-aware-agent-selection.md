# 0042 — Profit-Aware Agent Selection and Verification for Networked Agentic AI Services

Source: https://arxiv.org/abs/2612.06999
Authors: Duong The Do, Arash Baharvandi, Duong Tung Nguyen (Arizona State University)
Read: 2026-12-07
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-61063533, 2026-12-07

## Summary

Agentic AI workflows can meet quality requirements using stronger
primary agents or cheaper agents augmented with verification;
verification adds costs, resource demands, and dependencies, so locally
economical choices may reduce system-wide profit. This paper formulates
a mixed-integer linear program maximizing provider profit by jointly
optimizing workflow admission, primary-agent selection, optional
verification, placement, and scheduling under workflow-level quality and
deadline requirements, shared-resource capacities, and communication
delays in heterogeneous clouds. It establishes NP-hardness, shows
optimal verification usage is nonincreasing in uniform positive
verifier-model charges but can vary nonmonotonically with quality
requirements even without resource contention or admission changes,
derives sufficient conditions for lossless decoupling of capability
allocation and scheduling, and proves decoupling can otherwise incur
arbitrarily large additive profit losses even when both stages are
solved exactly.

The proposed PQGS is a profit- and QoS-aware greedy scheduler with joint
primary-verifier placement, bounded configuration search, and deadline
repair; a randomized multi-policy restart extension (PQGS-R) guarantees
profit no lower than Basic PQGS. Simulations with trace-derived
workflows and controlled agent profiles show profit gains of 2.83,
26.43, and 20.53 percent over verification-free, mandatory-verification,
and premium-only policies respectively; joint optimization remains
profitable under tight deadlines where decoupled optimization admits no
workflows. Both schedulers handle up to 50 workflows and 535 tasks, and
PQGS-R improves profit by up to 17.47 percent over Basic PQGS in at most
4.23 seconds.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Verify-always and verify-never both lose money — mandatory verification forfeits 26.43 percent here — so the verification level is a per-workflow choice | implemented | decision 0039 and decision 0051: a review whose fixes were docs-only ships without buying a full verify again, and landing enters at a classify gate that sends prose to review and code to verify |
| 2 | Optimize selection, verification, and scheduling jointly per workflow against profit | declined | decision 0021: model policy is laws not scorecards — the work and gate seats, the trust tiers and the judge list are the operator's, parks rather than substitutions keep the law, and economics stays with LaneTally |
| 3 | A cheaper primary behind a verifier can beat a premium primary — premium-only forfeits 20.53 percent here | alternative | decision 0060 and decision 0022: review-first wagers one named forced crew where Astra judges and Muse remediates on return, and reforges hand a security residual back to the implementer bounded at two — cheap-behind-judge is a recipe wager in Brokkr, never an engine optimization |
| 4 | Admission checks deadlines, capacities, and shared resources jointly before a workflow starts | implemented | decision 0068 and decision 0110 and decision 0125: admission tests provider and route capacity, cooldowns, and host headroom before a dispatch, the pass rules one queue at a time, and on Linux an entry starts only when its recipe's measured demand fits beside reserved running runs |
| 5 | Verification demand varies nonmonotonically with the quality bar: measure the price of verifying instead of assuming it | alternative | decision 0112 and decision 0035 and decision 0075: attempts record CPU, memory and usage, seat records carry model, effort and usage per turn, and promotions ride wagers — the instruments exist, and no per-recipe verification level has been priced with them |

## Candidates

Findings 3 and 5, with ruled entry 0032's second candidate, are one
ask: price the verification levels on Brokkr's own journal. The seat
record (decision 0034) and the usage reads (decision 0112) already carry
cost per hire and phase, and recipes review-first and brokkr-fast differ
precisely in who remediates behind a judge. A wager comparing them on
matched commissions would test this paper's cheap-primary-behind-
verifier effect and entry 0032's tier-down-reforge hypothesis with no
new machinery. The 26.43 percent mandatory-verification number is also
worth keeping as an external receipt for decision 0039's docs tier.
