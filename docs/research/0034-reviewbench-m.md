# 0034 — ReviewBench-M: Evaluating Repository-Level Maintainability Agents from Real Code Reviews

Source: https://arxiv.org/abs/2612.07307
Authors: Peiyang Liu, Liang Wang, Nan Yang, Furu Wei, Xi Wang, Wei Ye (affiliation not printed on the arXiv abs page; the full text was unreachable in this run)
Read: 2026-12-07
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-61063533, 2026-12-07

## Summary

LLMs increasingly write production code, yet most benchmarks only check
expected test outputs; selected on test pass rates, models grow strong
at passing tests while code maintainability goes unmeasured. In real
pull requests, reviewers ask authors to decouple modules, clean up APIs,
simplify logic, or remove duplicate code on branches where tests already
pass. ReviewBench-M is a benchmark of 100 code-review tasks across 91
GitHub repositories, 13 languages, and 7 offline Docker lanes spanning
modularity, API design, duplication, complexity, testability, and
readability. In offline containers without later Git history, agents
edit code to address the review. Patches that compile and pass existing
tests are graded by three LLM judges from distinct model families — each
given the downstream callers and the human merged fix, to check
completeness while allowing alternative designs — and by static
complexity and duplication checks.

Across 13 models and 1,300 runs, 90.1 percent of patches compile and
keep existing tests passing. Yet keeping tests green does not resolve
the review: 51.9 percent of test-passing patches fail maintainability
review through partial migrations, thin wrappers, or silent bugs on
untested paths. Only 43.3 percent of runs earn unanimous three-judge
approval, led by Claude Fable 5.2 at 72 percent and GPT-6.1 Terra at
71 percent, while open-weight Kimi-K3 reaches 40 percent — and models
that keep tests green on over 95 percent of tasks score as low as
26 percent.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Green tests do not resolve a review — half the passing patches here fail maintainability — so a judged review stage sits behind the suite, on the whole branch | implemented | decision 0122 and decision 0041; `agents/charters/reviewer.md`: verify proves the platform suite and binds the candidate, and review judges correctness, simplicity and design, and security on everything since the merge-base |
| 2 | Seat the grading judges across distinct model families so no vendor grades its own output | implemented | decision 0041 and decision 0045: two model families on any panel, and the last judge before ship is hired across the vendor line from the smith |
| 3 | Give judges a completeness reference — downstream callers and the human merged fix — while allowing alternative designs | alternative | decision 0007: a Brokkr judge reads what the engine computed and what seats declared — the framing, the tree, returned findings — and nothing else reaches the table, so no reference answer is among the declared inputs |
| 4 | Static complexity and duplication checks run beside the LLM judges, not inside them | implemented | decision 0071 and `quality/`: the measured baselines — clone gate, complexity ceilings, file lines — are held by the gates, and where a gate holds a rule the gate is the authority |
| 5 | Name the structural failure classes a reviewer audits — here partial migrations, thin wrappers, silent bugs on untested paths | implemented | `agents/charters/reviewer.md` and decision 0041: the reviewer audits four named structural failure classes rather than leaf edge cases alone, and its simplicity dimension asks what is overbuilt or duplicated |
| 6 | Keep the graded run from seeing the future: the benchmark strips later Git history so the merged fix cannot be copied | alternative | `fixtures/` and decision 0033: Brokkr's own evaluation corpus is frozen and versioned rather than hidden per task, and landed work is vouched by a completed run's journal, not by a blind patch |

## Candidates

No new capability is proposed. Two receipts are worth the operator's
notice. First, the 51.9 percent number is the week's strongest external
measurement for the verify-then-review split decisions 0041 and 0122
already rule: a suite that passes says nothing about whether the review
is resolved. Second, the benchmark's leaders — Claude Fable 5.2 at
72 percent, GPT-6.1 Terra at 71 percent — are the same two vendor lines
decision 0045 hires first and across, which is consistency rather than
proof, but it is consistency measured on 1,300 runs.
