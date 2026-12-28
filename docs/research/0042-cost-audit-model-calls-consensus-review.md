# 0042 — A Cost Audit of Model Calls, Consensus and Review in an Open-Source Agent System

Source: https://arxiv.org/abs/2612.40969
Authors: Aaron Shen (Department of Computer Science, University of California, Los Angeles), Alfred Shen (Amazon Web Services)
Read: 2026-12-28
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-accc4414, 2026-12-28

## Summary

Submitted 2026-12-22 (cs.MA, cs.AI, cs.CL); 19 pages, 2 figures, 19
tables; accepted to the AAAI-27 workshop WMAC 2027. The authors audit
their own open-source system, STEM-Agent (TypeScript, seven packages, a
gateway pattern with A2A-style Tasks and artifacts, audited at revision
b097eae; research archive ashen-321/stem-agent-cost-audit), asking what
its additional model calls contribute and whether several agents
collaborating are worth their cost. Measured on 960 MMLU-Pro questions
(multiple choice, without tools) with Claude, GPT and Kimi models, each
group run once: an agent costs 1.3 to 2.9 times the direct call to the
same model and is not detectably more accurate (differences -0.1 to
+0.5 points, intervals including zero). The source explains it: of the
three to four model calls of a request, exactly one produces the reply,
and it receives no text from the others; the planning calls' JSON output
is dropped when parsing fails — silently, never counted as an error. A
consensus of three agents or a review of one agent by another costs 3.5
to 4.5 times the direct Claude call; the 95 percent intervals of their
differences from a single Claude call (87.1 percent correct on average
over six runs, spanning 86.7 to 87.7) include zero and exclude a gain
above 1.9 points; any two of the five agents disagree on 4.2 percent of
questions on average. A Claude reviewer raises a Kimi agent from 80.0 to
87.7 percent — but reaches 87.3 percent without the Kimi reply, so the
reviewer's own answer does the work. On 95 two-statement questions split
between two agents the pair answers 92.6 percent against 93.7 for one
call holding both statements, at 5.7 times the cost (11.12 against 1.97
cents). With two of three model configurations the system cannot use its
chain-of-thought call's output and reports no error; after a member
fails, the consensus pattern reports success even when the two remaining
members disagree. Per unit: a direct call 0.48 cents and 4.1 seconds, a
Claude agent 0.62 cents (1.3 times) and 9.8 seconds, consensus about
2.16 cents (4.5 times). The recommendations: reports on agent systems
should state what reaches the prompt that produces the reply, give cost
per phase, compare a review with the reviewer alone, and test the
failure of a member.

Read at the depth of the arXiv HTML full text; the fetch truncated in
the results section, and the remaining numbers are read from the
abstract.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | State what reaches the prompt that produces the reply: silently dropped scaffold calls make both the cost read and the accuracy read lie | implemented | decision 0007, decision 0034: a seat's inputs are declared or engine-computed with everything else discarded, and the sealed seat record carries the per-turn model, usage, cost where reported and the checkpoints — the record shows what the answering turn was given, with the transcript leg partial (#434) |
| 2 | Give cost per phase, not only per run | implemented | decision 0179, decision 0112: tokens, time and rework per step, per model and per run read back from the journal with cost where the provider reports it and an unreported number never zeroed, and a trial adds its measured CPU and memory facts (slice 1 built) |
| 3 | Compare a review with the reviewer alone before paying for the pair: the Claude reviewer reached 87.3 percent without the reviewed reply against 87.7 with it | not-planned | |
| 4 | Test the failure of a member: a consensus that reports success after a member failed while the rest disagree is a fail-open join | implemented | decision 0093, decision 0120: a panel's join reads each member's record typed or not at all, a by-member retry carries the settled verdicts, and a residual member's unreadable safety fact joins as unknown — the panel cannot pass on a member it could not read |
| 5 | Price the whole collaboration against the direct-call baseline; the scaffold cost 1.3 to 2.9 times for no measurable gain | alternative | decision 0021, decision 0179: economics stays out of the engine by ruling — promotion and pricing follow the operator's reading of wager evidence from the journal, and no standing baseline prices a seat's shape against a bare call |
| 6 | A cheap model lifted by a strong reviewer can match the strong model alone at a fraction of the cost; measure the lift on your own tasks before seating a tier | alternative | decision 0021, decision 0186: the model policy pins one model per office and a declared-model override compares runs as one recipe, so the tier question is a wager the operator can run — and this registry's ruled entry 0032 carries its cross-tier cost leg at #224 |

## Candidates

Finding 3, joined to finding 5 and to entry 0032's ruled candidate on
tier pricing (#224). The audit's sharpest number is a shape Brokkr runs
every day: a review whose verdict a strong reviewer could have produced
alone. The wager is cheap and needs no new machinery — one recipe arm
runs the review lanes on the framing without the implementer's output,
the other runs today's order, both price from the seat records
(decision 0179) and both are judged by the same gates, as one recipe
under decision 0186's comparison rule. If the lanes-alone arm holds its
verdicts at a fraction of the cost, the panel's shape changes by
ruling; if it does not, the pair earns its 3.5 to 4.5 times and the
registry records that too. Either outcome is a number the operator can
rule on, which is more than the paper's system ever measured about
itself.
