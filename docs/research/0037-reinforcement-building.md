# 0037 — Reinforcement Building: Toward Self-Improving Harnesses for Defensive Software Security Agents

Source: https://arxiv.org/abs/2611.36559
Authors: Amine Lbath (National Institute of Standards and Technology; Université Grenoble Alpes, CNRS), Aurelien Delaitre, Vadim Okun (National Institute of Standards and Technology), Massih-Reza Amini (Université Grenoble Alpes, CNRS)
Read: 2026-11-30
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-10107efe, 2026-11-30

## Summary

Agents now find and exploit vulnerabilities with little human
intervention, which widens an asymmetry that already favours an attacker
who needs one overlooked flaw against a defender who must find and fix
them all. Each model generation gets a hand-built multi-agent harness
that beats a single-agent baseline, and each of those harnesses is tuned
to the model it was built for, bringing smaller gains or degradation on
the next one; rebuilding by hand per generation does not scale.
Reinforcement Building (RB) builds the harness for a given model
automatically. In each round the current harness runs on training
vulnerabilities and an execution oracle grades every patch; an optimizer
model then proposes edits to the harness's agents, tools, delegation
edges and memory, and a validation gate keeps an edit only if it strictly
improves the harness. No weights are updated.

The measured effect is large. On three held-out benchmarks — SEC-bench,
CyberGym-E2E and PatchBench — RB raises the repair success rate of two
open-weight models, Gemma-4-31B and Gemma-4-E4B, by 58 to 750 percent
relative to the base harness, which is 8.5 to 36.1 percentage points; the
base harness scores 45.5 percent on SEC-bench with Gemma-4-31B. On
SEC-bench RB beats ContraFix, the state-of-the-art harness builder for
vulnerability repair, by 21 percent relative for both models. Against
reinforcement learning with verifiable rewards on the same data, RB
needs 7.4 times fewer training episodes to reach the same success rate on
Gemma-4-31B. Success is the share of tasks for which the oracle accepts
the patch, averaged over three passes; differences are paired by task
with 95 percent confidence intervals from 10,000 bootstrap resamples,
and an asterisk marks an interval that excludes zero. Training episodes
count only episodes whose traces or rewards a method learns from, and all
methods except the base harness learn from the same ARVO pool. Six
research questions cover the comparison with harness builders and weight
updates, learning efficiency and build dynamics, changes in agent
behaviour, the contribution of each harness component, the role of the
optimizer and of the target model, and transfer across models; the
appendices print the base harness, the harness built for each model and
the typed edits. The optimizer is Anthropic's Claude Code running Claude
Opus 5.5, a vendor product with no stated financial tie, under NIST's
trade-name disclaimer.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Treat the harness as data an optimizer can edit — agents, tools, delegation edges and memory — rather than code a person rewrites per model | implemented | decision 0071 and `recipes/`: ruling 2 makes anything an operator extends data under the libraries, validated and digested, and a recipe that differs from another by a model, a seat or an entry is an overlay rather than a copy; the agent library does not yet accept an overlay and #360 builds it, so an agent variation lives at the seat that hires it |
| 2 | Grade every candidate with an execution oracle, never with a model's opinion of it | implemented | decision 0122 and `recipes/brokkr-fast/scripts/verify-seat.sh`: verify's ruling binds an engine-owned head and tree pair read from a worktree that reports clean and parks on anything uncommitted, and the gate itself runs the formatter, the linter with warnings denied, the whole test suite and a bundle compile |
| 3 | Keep an edit only if it strictly improves on held-out tasks, paired by task with a bootstrap interval | alternative | decision 0075 and `recipes/wager-harness/`: a new harness or model starts provisional, is priced before its first seat and is promoted by the operator on a wager's evidence, so the improvement is ruled on rather than gated by a statistic, and no interval is computed over the comparison |
| 4 | Confirm a chosen edit on fresh runs, because selecting the best of K candidates on the runs they were selected on inflates the gain | not-planned | |
| 5 | A harness tuned to one model can degrade another, so measure the harness against the model it will run | implemented | decision 0075 and decision 0031: a harness is a declarative spec whose every adapter fact a conformance probe measures and whose eligibility is derived from those measurements, and the served model is evidence recorded from the provider's own report with every model seat compile-refused unless pinned |
| 6 | Edit a harness through typed, enumerated operations rather than a free-text diff | implemented | decision 0071 and decision 0034: rulings 2 and 3 make a closed set an enum matched exhaustively with no wildcard arm deciding behaviour and parse harness data once into a type at the edge, and the seat record is one frozen contract whose violation the journal refuses at append |
| 7 | An optimizer's own validation gate is not an acceptance: the edit lands only when the operator rules it in | declined | decision 0044 and `docs/decisions/README.md`: the classification of a research row and the acceptance of a decision are the operator's alone, a proposal the operator declines stays in the pull-request record and out of the tree, and decision 0001 keeps a model's output from deciding a control-plane transition at all |

## Candidates

Finding 4 is the instrument this entry most wants the operator to
consider, and it is the same one entries 0033 and 0034 ask for from
their own directions. RB's gains are large enough that selection bias is
worth naming: the optimizer proposes several candidates per round and the
validation gate keeps the one that scored best on the training
vulnerabilities, so part of any measured gain is the maximum of several
noisy draws rather than an effect. Brokkr's equivalent moment is a wager
whose recipe is chosen after the runs that chose it are read. A rule
that the promoting evidence comes from runs started after the change was
fixed would close it, and it is a line in a recipe, not engine work.

Finding 3 is the honest gap behind the paper's headline. RB's gate is a
strict improvement test with a paired bootstrap interval over 10,000
resamples; Brokkr's is an operator reading a wager. Neither is wrong —
decision 0075 puts promotion in the operator's hands on purpose — but the
paper shows what the statistic buys: 7.4 times fewer episodes than
weight updates on the same data, with the comparison paired by task so a
per-task fluke does not read as a win. Where a wager's arms are run
counts rather than a single pair, the same interval is computable from
the journal's seat records.

Finding 7 records a refusal rather than a gap, and it is worth stating
plainly because RB is a good system. Brokkr's self-forging runs through
a linear machine whose transitions pure code computes, a judged landing
and an operator's ruling; an optimizer that keeps its own edits because
its own gate improved would put a model's output on the control-plane
side of that line. The transferable part of RB is the rest: typed edits,
an execution oracle, and a per-model harness measured rather than
assumed — all three of which this tree already does.
