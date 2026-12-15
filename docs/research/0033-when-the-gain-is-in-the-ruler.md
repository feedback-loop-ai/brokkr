# 0033 — When the Gain Is in the Ruler: Criteria, Sampling, and Models: Quantifying Measurement Sensitivity in Post-Training and Agent Evaluation

Source: https://arxiv.org/abs/2612.16742
Authors: Jiawei Xin, Minjie Chen (no affiliation printed on the arXiv abstract page)
Read: 2026-12-15
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-aaad1528, 2026-12-15

## Summary

Submitted 2026-12-10 (cs.CL; 35 pages, 14 figures). In industrial
post-training, evaluation scores govern operational decisions — collect
data, revise a recipe, deploy a checkpoint — so the authors audit the
evaluation instrument itself, on a production multi-document audit agent
and its post-training stack, where initial conclusions reversed once the
ruler was checked. They name four recurring measurement failure modes
with numbers. (1) Scoring-criterion artifacts: relaxing strictness from
L0 to L3 on 213 tool-calling items raises base-model hits from 127 to
168 (+32.3%) against a 0–4 item spread between methods, and reorders
the top checkpoints. (2) Label-attribution artifacts: rebuilding
attribution from per-call execution logs reverses which internal model
ranks highest across 13 projects. (3) Observation-window sensitivity: in
a 340-step GRPO run, an unadjusted linear reward trend gives t = +2.91
over the first 200 steps but t = +0.15 over the full trajectory.
(4) Reference-label instability: revising the adjudication rubric flips
46.8% of 760 paired votes, 89.6% in one direction, and reverses majority
alignment on contested items from 17.6% to 70.0%.

On a matched 396-item subset, disagreement follows criterion (39.4%),
far ahead of sampling (13.1%) and model family (12.1%). Controlled
fine-tuning shows the criterion is written into weights: two LoRA
adapters differing only in the rubric version behind their supervision
disagree on 74.8% of held-out items, against 4.6% for a seed change
(exact McNemar p = 4.0e-28). Models amplify the inherited majority-class
prior by 1.10x–1.73x relative to held-out priors (1.03x–1.48x relative
to training priors), decreasing monotonically with scale. Because the
production pipeline carries no expert sign-offs (expert_signatures = 0),
reported accuracies are agreement rates with an active ruler; the paper
proposes a three-layer reference architecture — programmatic facts,
silver standard, multi-family agreement — to make evaluation
sensitivity explicit.

Read at the depth of the arXiv abstract page; the full text was not
fetched in this run.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Audit the evaluation instrument before trusting a score delta: criterion strictness, label attribution, the observation window and reference-label stability each reversed a production conclusion here | implemented | decision 0050, `fixtures/`, `quality/`: stated properties are proved over every shipped policy table, the evaluator corpus is frozen and versioned rather than regenerated, and the quality gates run against measured baselines, not remembered ones |
| 2 | Order evaluation in layers — programmatic facts first, a fixed corpus second, multi-family model agreement last — so no model judgment is the first word | implemented | decision 0041, decision 0045, `recipes/brokkr-fast/scripts/verify-seat.sh`: the deterministic verify gate (formatter, linter with warnings denied, full test suite, bundle compile) runs before any judge reads, and review panels carry two model families across the vendor line |
| 3 | Pin the judging criteria as versioned, digested data, because criterion drift (39.4% of disagreement on the matched subset) dominates model-family drift (12.1%) | implemented | decision 0016, decision 0017: an agent is one library file and a recipe's extends and overrides compile to one flat bundle recorded in the run manifest, so the ruler a run was judged by is a pinned digest, never a memory |
| 4 | Attribute every measured outcome to the call that produced it, from execution logs: rebuilding attribution from per-call logs reversed the top-model ranking across 13 projects | implemented | decision 0096, decision 0034: the driver transport admits evidence only when the effect id and attempt id are the pair the invocation carried, and the sealed seat record binds per-turn model, usage and tool evidence to the seat that produced it |
| 5 | Read a progress trend only over its whole matched window: an unadjusted reward trend read t = +2.91 over 200 of 340 steps and t = +0.15 over the full trajectory | implemented | decision 0064, decision 0112: a ledger drawn from the journal excludes runs whose work was never judged and says how many, and the usage readout counts unmeasured attempts apart instead of folding them into the average |
| 6 | Keep a calibration ledger that reads judge verdicts against downstream outcomes, because without expert sign-off a reported accuracy is only an agreement rate with the active ruler | not-planned | |
| 7 | Treat the judging criterion as part of the worker's identity: two adapters differing only in the rubric behind their supervision disagreed on 74.8% of held-out items against 4.6% for a seed change | alternative | decision 0035, decision 0031: Brokkr trains nothing, but holds the same rule at the hiring boundary — a model name alone does not identify the worker, so every pin carries an effort pin and the record carries the provider-reported served model and measured reasoning tokens |

## Candidates

Finding 6. The journal already holds both sides of a calibration: every
gate verdict, sealed with its findings (decision 0109 binds a verdict's
word to them), and every run's typed ending (decision 0064), plus the
operator's cited closures of residual findings (decision 0047). Nothing
reads one against the other. A calibration ledger — did runs a judge
passed ship without reforging, do findings a judge raised recur after
the fix, which judge seats park most — derived once in brokkr-view
(decision 0013) and queued as Muninn proposals (decision 0020: proposes,
never rules), would answer the commission's calibration topic from
Brokkr's own evidence. The paper's reversal numbers are the argument for
building the ruler-audit before trusting any scorecard, including
decision 0045's.
