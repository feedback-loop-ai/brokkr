# 0034 — The Goodhart mirage: how frontier benchmarks distort rankings and inflate optimization gains

Source: https://arxiv.org/abs/2612.39507
Authors: Fidian Team: Ahmad Beirami, Mert Cemri, Hubert Chen, I-Ju Lin, Ali Parandeh, Reza Pourabolghasem, Mike Watts (Fidian)
Read: 2026-12-28
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-accc4414, 2026-12-28

## Summary

Submitted 2026-12-23 (cs.AI, cs.LG, stat.ME); 73 pages, 20 figures, 39
tables. Frontier leaderboards and optimization pipelines assume official
benchmark verifiers measure task success accurately. The authors audit
that assumption across 20 frontier agent benchmarks and 17 frontier
models over roughly 50,000 rollouts, against a reference Oracle (agentic
verification with human-in-the-loop expert review, about 94 percent
accurate). Official grading rejects 31 percent of valid solutions (69
percent recall) while 20 percent of accepted solutions are invalid (80
percent precision), and only 5 of 20 benchmarks meet all three of the
paper's thresholds (precision 80 percent, recall 80 percent, pairwise
rank fidelity 0.50). Ranking and optimization fail under different
verifier errors. In static evaluation, leaderboard order depends not on
average error rates but on how each model's recall-to-precision ratio
varies across models: high-precision benchmarks can still reverse
rankings, noisy ones can preserve order. These model-correlated errors
produce 39 statistically significant pairwise reversals across the 20
benchmarks (25 on Harvey LAB alone, inverting its leaderboard), mask 37
of 43 significant model differences on SWE-bench Pro to create false
saturation, and remove the two highest-accuracy models from the reported
cost-performance Pareto frontier. In optimization, false positives
distort test-time scaling: under Best-of-n selection on DeepSWE 1.1,
scaling from 1 to 32 attempts raises DeepSeek V4.1 Flash's official pass
rate from 68 to 97 percent while true Oracle accuracy rises only from 12
to 15 percent — a Goodhart mirage. Targeted manual test patching on
Terminal-Bench 4.1 and DeepSWE 1.1 reduces net errors on fresh rollouts
but leaves half to two-thirds of official grading errors unresolved and
introduces new regressions, so static test repair alone cannot close the
verification gap.

Read at the depth of the arXiv abstract page; the 73-page full text was
not fetched in this run.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Audit the grader against a reference oracle before trusting its scores, and report its precision, recall and rank fidelity beside them | alternative | decision 0071, `scripts/mutants.sh`: Brokkr audits its deterministic grader — the mutation gate names every line no test would notice changing and the exact-coverage gate proves every line runs — while no oracle audit reads its LLM judges' verdicts |
| 2 | Verifier error that correlates with the model reverses rankings even at low average error rates, so never read a close ranking as a fact | alternative | decision 0021: model policy is the law, not the scorecard — promotion follows the operator's ruling on a wager's journal evidence, and a human reading is the rank-fidelity check |
| 3 | False-positive grading inflates selection under Best-of-n: an official 68 to 97 percent climb over a true 12 to 15 percent one | alternative | decision 0122, decision 0109: nothing ships on a maximum over attempts — landing is held to a verified candidate at the head and tree its gates actually passed, and a passing word is bound to its findings, so a selection cannot outlive the evidence under it |
| 4 | Test patching alone leaves half to two-thirds of grading errors and adds regressions; re-audit on fresh rollouts after any repair | implemented | decision 0038, decision 0122: evidence follows content — a repaired test is new content, so the old evidence is void and the new head is verified and judged whole again |
| 5 | Report a cost-performance frontier only over audited grading: verifier error removed the two most accurate models from the reported one | not-planned | |

## Candidates

Findings 1 and 5 meet at the same missing read on the judge side.
Brokkr's deterministic gates have their audits (the mutation and
coverage baselines under `quality/`), but its judges' verdicts have no
measured precision or recall against anything. The journal holds both
legs of such a measure: every gate and judge verdict with its findings
(decision 0109) and every run's typed ending (decision 0064), and, where
landing ran, what actually merged (decision 0051). A standing read in
the manner of Muninn — proposals only, never a gate — could answer two
questions the paper makes decidable: did passing verdicts predict
outcomes that held, and did a judge's findings survive to their named
closure at later heads. Entry 0024 of this registry carries the same
worry from the inside; this paper supplies the metric shape (precision,
recall, rank fidelity against an oracle) and the warning that averaging
hides model-correlated error.
