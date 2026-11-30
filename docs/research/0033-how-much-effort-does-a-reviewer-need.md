# 0033 — How Much Effort Does an AI Code Reviewer Need? Evidence from Claude 5.5 Models on Plausible-but-Wrong Patches

Source: https://arxiv.org/abs/2611.33639
Authors: Zax Shen, Hanling Zhang (Trust My Bot); Zixu Wang (Independent Researcher)
Read: 2026-11-30
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-10107efe, 2026-11-30

## Summary

A reasoning model's reviewer can buy diligence with an effort setting,
so the paper asks what effort is actually needed to catch a
plausible-but-wrong patch: one that passes the benchmark's tests and
fails stronger ones. Claude Opus 5.5 (preregistered), Sonnet 5.5 and
Haiku 5.5 (exploratory) each reviewed the same 90 agent-written Django
patches from SWE-bench Verified at low, medium and high effort, 810
reviews in all. Strengthened SWE-ABS tests label 55 of the 90 wrong and
35 correct, so the graded event is a reviewer accepting a patch the
stronger tests refute.

High effort accepted fewer wrong patches than low in every model: false
success .45 against .67 for Opus, .49 against .65 for Sonnet and .51
against .78 for Haiku, a supported difference for Opus and Haiku. For
Opus, medium was non-inferior to high within a preregistered 15
percentage points (difference .018, 95% CI [-.065, .108]) and cost 20
percent less, short of the preregistered 30 percent. For Sonnet and
Haiku, medium cost 39 and 51 percent less than high but was not shown
non-inferior. Opus at medium or high agreed best with the labels; Haiku
at high cost about 8 percent as much per review as Opus at medium, with
the accuracy difference unresolved. Exploratory coding of the rejections
found most of them named the defect the strengthened test checks, and
effort added such rejections.

The result the authors put first is the one that matters to a harness:
no setting is a strong gate, since each accepted at least 45 percent of
wrong patches. And the labels themselves are soft — for 32 of the 55
wrong patches the issue may not require the behaviour the failing test
checks, and without those 32 neither accuracy hypothesis holds for any
model. Two deviations are recorded in the method: a memory probe, in
which the model writes the official fix from the issue text alone, ran
before the main run as planned but the run record did not report it and
the plan's spend left out its $2.67, and the two probe runs put 9 of 67
issues in different recall groups; and the coding of whether an issue
requires what its test checks was done only after the Opus run, by one
Claude Opus 5.5 coder that saw no per-patch verdict but knew the overall
results. Preregistered at osf.io/r8q2m; 18 pages, 7 figures; data and
code at github.com/trustmybot/research-artifacts.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Measure a judge's false-success rate against an outcome the judge cannot reach before treating its verdict as a gate | alternative | decision 0041 and decision 0122; `recipes/brokkr-fast/scripts/verify-seat.sh`: a verify gate runs the branch's own suite, the linter and a bundle compile, and the review panel then judges the diff, but nothing scores either verdict against an outcome held outside the run, so the panel's acceptance rate on wrong work is unmeasured |
| 2 | Effort is part of the hire: pin it per seat and record the tokens it measured beside the verdict | implemented | decision 0035, decision 0041 and decision 0034: every model pin carries an effort pin, one hire per office with an effort per office, and the seat record carries the configured effort, the measured reasoning tokens, the model and the cost |
| 3 | Price the effort ladder on your own work before paying for the top rung: medium matched high for one model at 20 percent less | not-planned | |
| 4 | Preregister the comparison, its margin and its spend, and record every deviation from the plan beside the result | alternative | decision 0075 and `recipes/wager-harness/`: a wager declares the comparison before it runs and the operator promotes on its evidence, but no margin is preregistered and a deviation from the declared comparison is not recorded as one |
| 5 | The tests that grade the work are weaker than the contract it is judged against, so strengthen them or the labels are wrong | alternative | decision 0122 and `fixtures/`: what is judged and shipped is the candidate verification passed, and the evaluator corpus is frozen and versioned rather than strengthened per change, so the branch's own suite is the graded contract |
| 6 | Report cost beside accuracy for every arm, and count the spend of the probes that were run but excluded | implemented | decision 0034 and decision 0112: the seat record carries per-turn usage and cost and the journal refuses a violation at append, and every attempt records the CPU and memory its process tree used, read per recipe and per phase |
| 7 | Code the rejections, not only the verdicts: a rejection that names the defect is evidence, and a score is not | implemented | decision 0109 and decision 0047: a verdict's word is bound to its findings and a passing word over a blocking finding is refused, and a stopped run's residual is closed only by an operator command that cites the run and names the finding seqs it closes |

## Candidates

Finding 3 is the cheapest wager in this entry and it is one Brokkr can
run on its own journal. Decision 0035 already records the configured
effort and the measured reasoning tokens for every seat, and decision
0034 records the cost, so the review panel's effort ladder is priced
today without a new instrument. What is missing is the paired
comparison: the same branch reviewed at the rung below its pin, with
the findings each rung returned and what the reforge did with them. The
paper's shape of result — the middle rung non-inferior for one model and
not for two others, at 20 to 51 percent less — says the answer is per
model and per office, which is exactly the grain a roster pins.

Finding 1 is the same gap entry 0030 finding 2 and entry 0032 finding 3
recorded, now with a number attached to the judge rather than to the
implementer: at least 45 percent of wrong patches accepted at every
effort, by three models of one family, on patches a benchmark's own
tests passed. Brokkr's review panel is two model families
(decision 0041) and its verdict is bound to its findings
(decision 0109), which is stronger than a bare score, but no held-out
outcome ever grades it. A strengthened-test arm on a sampled set of
landed branches would say what the panel's acceptance of wrong work
costs, and `fixtures/` is where a corpus that the implementer cannot
reach would live.

Finding 4's second half is the smaller of the two and the more portable:
the paper's own deviations table records a probe whose spend was left
out of the plan's total and a coding pass run after one arm finished. A
wager recipe that carried a deviations row would cost one field and
would keep an operator from reading a clean comparison that was not one.
