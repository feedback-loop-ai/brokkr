# 0038 — How Far Is a Local Self-Adaptive Agent from Frontier Models on Scientific Code?

Source: https://arxiv.org/abs/2612.06859
Authors: Wannita Takerngsaksiri, Manya Mahajan, Scott Barnett (affiliation not printed on the arXiv abs page; the full text was unreachable in this run)
Read: 2026-12-07
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-61063533, 2026-12-07

## Summary

Autonomous research agents now generate the code behind scientific
results, and such code often runs yet is scientifically wrong.
Iterative code refinement, which evolved into self-adaptive agents, is
known to improve results on unit-test benchmarks, but little has been
measured on scientific code; meanwhile open-weight models that run
locally have narrowed the gap to frontier models and are required where
an ongoing study's data must stay in-house. LoopLab is a harness that
runs a self-adaptive coding agent: it executes code, inspects the
outcome, and revises on feedback. The experiment runs LoopLab on 70
AstroVisBench notebooks with two local models, qwen3.5:122b and
qwen3.8:27b, analyzing revision budgets up to 30, and compares each
budget against three single-pass frontier models — Gemini 3.1 Pro,
GPT-6 Sol and Claude Opus 5.

Findings: (1) on output-correct processing tasks, the 122B model
reaches Gemini 3.1 Pro, GPT-6 Sol and Claude Opus 5 within two, three
and five rounds respectively, and by thirty rounds leads all three
significantly; (2) the improvement comes early — both local models
separate from their first pass by the second round, and no increase
after the eighth round is significant; (3) committing the best round
rather than the last increases runs error-free by up to 22.9 percent
and output-correct by up to 15.8 percent. An oracle gap — code that runs
error-free yet is not output correct — spans 8.8 to 35.7 percent
depending on model, task type and budget: the loop cannot supply the
missing scientific knowledge.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Revision loops yield diminishing returns — nothing after round eight is significant here — so the loop is bounded | implemented | decision 0006 and decision 0022: bounded attempts and deadlines per seat, reforges bounded at two, and an exhaustion ladder that halts, parks, or ships as debt by severity |
| 2 | Commit the best measured round, not the last one: shipping the last loses up to 22.9 percent of error-free runs here | implemented | decision 0122: the protected phases and ship are held to the {head, tree} pair verification passed, and drift, a dirty tree, or a missing witness parks instead of shipping a worse last round |
| 3 | Running error-free and being correct are separate facts — the oracle gap here runs 8.8 to 35.7 percent — and the second is judged apart from the first | implemented | decision 0041 and decision 0122; `agents/charters/reviewer.md`: verify proves the suite, review judges whether the change does what the framing says, so passing checks never establish completion alone |
| 4 | A loop on a local model can match single-pass frontier models on some task classes, so a route earns its seats by measurement, not by family reputation | alternative | decision 0036 and decision 0021 and decision 0107: local egress is structural and earns no gate seat, trust tiers and the judge list are the adapter's declared data refused at compile time on violation, and a gate role on an untrusted route opens only by a scoped grant on measured evidence (#1052, unbuilt) |
| 5 | Knowledge the loop cannot supply must ride in declared context, not in iterations | alternative | decision 0081 and decision 0041: the decisions are law and ARCHITECTURE.md is the as-built map seats read, and charters are offices carrying the realm's house rules into every hire, so domain facts arrive framed, not discovered by retry |
| 6 | Measure where in the budget the gains land — round two separates, round eight saturates — and set the loop's cap from that curve | not-planned | |

## Candidates

Finding 6 is a measurement the journal already supports: bounded
retries (decision 0006) and typed endings (decision 0064) let a report
show which retry or reforged round produced the head that shipped, and
whether the second reforge ever pays. That is evidence for or against
today's cap of two under decision 0022, in the spirit of decision
0112's usage reads. I leave the row not-planned and defer to the
operator whether it rides with entries 0033 and 0035's candidates as
one journal-measurement instrument.
