# 0037 — HARNESS-SHIFT: Evidence-Guided Self-Modification of Agent Harnesses Under Workflow Shift

Source: https://arxiv.org/abs/2612.06385
Authors: Muralidhar Kurni, Ramesh Krishnamaneni (affiliation not printed on the arXiv abs page; the full text was unreachable in this run)
Read: 2026-12-07
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-61063533, 2026-12-07

## Summary

In self-evolving agents, edits to the scaffolding around a large
language model can pass the same regression tests yet yield different
decisions under distribution shift. HARNESS-SHIFT is a procedure for
revising decision rules in LLM agents: it acquires outcomes where
admissible edits disagree, saves their consensus with the original
policy as a fallback, characterizes what diagnostic queries can
identify, and bounds accuracy changes by the fraction of inputs on which
an admissible edit can change a decision (10 pages, 1 figure, 13 tables,
ancillary replication files).

Of 24 simulated episodes, 19 had a uniquely identifiable target. A
symbolic decision tree recovered the target in all identifiable episodes
using 54 labels in total; a local language model succeeded in 13
episodes using 59 labels. In an offline reimbursement replay on 4,324
international test prefixes, the policy revised with six targeted labels
corrected ten false negatives for Request Payment as the next activity,
while a source-only shortest-prefix rule matched the active predictions
on the international test set; active revision preserved all 9,576
domestic test predictions. Across six further tasks from loan and
service-ticket logs, active selection improved on passive sampling by
3.99 and 0.33 percentage points on two ticket tasks — the 95 percent
interval for the smaller gain included zero — an earlier-period selector
matched both active accuracies, and random sampling among disagreement
cases accounted for 207 of the 288 additional correct predictions over
passive sampling. The loan mask fixed 99.84 percent of test
predictions, and none changed under active revision. Together the
simulations and replays separate the benefit of choosing diagnostic
cases from the effects of protection and of already-available labels.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | A scaffolding edit that passes regression tests can still flip decisions under shift, so a harness change needs outcome evidence where the old and new rules disagree | implemented | decision 0075 and decision 0031: a new harness or model starts provisional — never a gate or sole implementer, priced before its first seat — and is promoted by the operator on a wager's evidence, with every model pin explicit |
| 2 | Harness rules get revised by a procedure with recorded evidence, never live by the model running under them | implemented | decision 0001 and decision 0020 and decision 0044: a disagreement parks with its raw evidence instead of a model repair, the resident overseer proposes and never rules, and what a finding means and which class it carries is the operator's |
| 3 | Bound a rule change's blast radius to the inputs whose decision it can change, and re-judge only those | alternative | decision 0038 and decision 0109: a rebased head whose recorded patch is byte-equal stays vouched with no re-run, and a finding persists by its key with its covered head engine-written, the identity the diff-bounded revisit rides on (#1088 carries the rest) — Brokkr bounds the re-read by content, not the accuracy change by input fraction |
| 4 | Keep the pre-revision policy as a fallback while a revision is on trial | alternative | decision 0082 and decision 0017: Brokkr changes rules by version, never by edit — a new contract version lands under an accepted ruling with the old reader kept a named window, and a recipe resolves at compile time to one flat bundle its manifest pins |
| 5 | Prove a revision did not move what it did not target: 9,576 domestic predictions and 99.84 percent of masked loan rows survive here unchanged | implemented | decision 0050 and `fixtures/`: stated properties hold over every shipped table at load, and the frozen evaluation corpus is versioned, never regenerated, so the engine's own behaviour is held against every change |
| 6 | Their own controls cut the method — random sampling among disagreements explains 207 of 288 added correct predictions, and an earlier-period selector matches both active accuracies — so an elaborate selection needs its simple control before it is believed | not-planned | |

## Candidates

Finding 6 is a habit more than an ask: the paper's active-selection gain
mostly dissolves under a random-sampling control, which is exactly the
failure mode entry 0035 measures for judges. If the operator takes up
entry 0033's journal-measurement candidate, this entry argues for
building the cheap controls in from the start — the deterministic rule
beside the model rule, the random pick beside the targeted one, the
earlier period beside the new one — under decision 0075's wager grammar,
rather than as a follow-up study.
