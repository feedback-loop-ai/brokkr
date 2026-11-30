# 0041 — Partial Routing: Trace-Tuned Delegation for Resource-Efficient Agentic Workflows

Source: https://arxiv.org/abs/2611.33402
Authors: Siddharth Arya (University of Toronto; Georgian); Kshitij Jain (Georgian)
Read: 2026-11-30
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-10107efe, 2026-11-30

## Summary

Routing usually picks one model per task, on the theory that many requests
need only a fraction of a frontier model. An agentic task is not one
request: it combines easy and difficult subtasks, so a single model choice
for the whole rollout either spends frontier prices on routine work or
exposes the hard subtasks to a cheap model's failures. Partial routing
keeps a frontier lead and guides it to delegate suitable subtasks to a
cheaper worker. Nothing is trained. An LLM annotator identifies recurring
subtasks in both models' past solo rollouts, an LLM judge scores each
model's work on each subtask, and the measured costs and quality gaps
compile into delegation guidance carrying one parameter, δ, for how much
work is delegated; the lead receives the guidance in its prompt and
chooses the scope and timing of each hand-off during execution.

The evaluation is on held-out tasks from two benchmarks built from real
workloads: ViBench, where an agent builds a full-stack web application
from a production requirements document drawn from Replit traces, and
Terminal-Bench 4.0, where an agent works command-line tasks in runs of up
to eight hours. At δ=0.75 partial routing raises the lead's ViBench score
from 70.2 to 78.5 at 19 percent lower cost, and its Terminal-Bench pass
rate from 54 to 61 percent at similar cost. Two results matter more than
the headline. Unguided delegation — the lead spawning workers on its own
judgment, as a vendor subagent tool already allows — gains 5.3 points over
the lead alone on ViBench and none on Terminal-Bench. And the subtask
breakdown with no worker at all, given to the lead as a plan, cuts the
lead's cost by 39 percent on ViBench and 16 percent on Terminal-Bench at a
similar or higher score, so most of the saving is knowing the shape of the
work rather than handing it to a cheaper model. Profiling costs about $30
on ViBench, the profiles are stable across repeated runs, and the
baselines are a hindsight oracle router, an off-the-shelf description-based
router (Jev), solo models and unguided delegation. The authors disclose
that Replit is a Georgian portfolio company. Appendices cover the profiler
checks and cost, profile stability, profiling under data-retention
restrictions, guidance examples, run limits and a second pair of models.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Delegate by measured subtask quality and cost from your own past runs, rather than by one model choice for the whole task | alternative | decision 0041 and decision 0035: the library is the roster with one hire per office and an effort per office, two model families on every panel and adapters declaring which models may judge, so the model a run uses is fixed by the office a seat holds and not re-chosen per subtask inside a visit |
| 2 | Give the lead the shape of the work before it starts: the plan alone, with no cheaper model, cut cost 39 and 16 percent at a similar or higher score | not-planned | |
| 3 | Unguided delegation gained on one benchmark and nothing on the other, so measure a mechanism before trusting the harness that offers it | implemented | decision 0075 and decision 0031: a new harness or model starts provisional, never a gate and never a sole implementer, priced before its first seat and promoted by the operator on a wager's evidence, and drivers record the provider-reported served model so no run is read as a model it was not |
| 4 | Keep the policy in data and the weights untouched, so it applies to proprietary models and survives model churn | implemented | decision 0071 and `recipes/`: ruling 2 makes anything an operator extends data under the libraries, validated and digested, and a recipe that differs from another by a model, a seat or an entry is an overlay rather than a copy |
| 5 | An LLM judge that scores each model's subtask work is itself unmeasured | alternative | decision 0041 and decision 0120: judges are seats held to a charter with two model families on every panel and a gate that parks rather than descends, and a residual member whose safety fact is unreadable leaves the joined fact unknown, so a judge's error is bounded by the panel's join rather than measured against an outcome |
| 6 | One declared knob for how much work goes to the cheaper model, set by the operator and not by the lead | alternative | decision 0021 and decision 0065: model policy is the law with operator-granted driver trust tiers and egress rights compile-refused when violated and a park rather than a substitution, and only the realm grants, scopes offices and narrows tools, so the trade is fixed per realm and per office rather than per run |
| 7 | Price the profiling itself, and disclose the workload's provenance and the evaluator's interest | implemented | decision 0034 and decision 0044: the seat record carries per-turn model, usage, cost, session, transcript, tool and target evidence with the journal refusing a violation at append, and an entry in this registry carries its source, authors, affiliation and intake with every classification proposed until the operator rules |
| 8 | Derive a recipe's demand from its own measured history rather than from a declaration | implemented | decision 0125 and decision 0112: an entry starts only when its recipe's measured demand, beside what running runs still reserve, fits what the machine has now, the demand being the largest of its phases' mean attempt peaks over its last 20 measured runs across every journal of the realms map plus a 25 percent margin, both overridable, with unmeasured attempts counted apart |

## Candidates

Finding 2 is the cheapest result in the paper and the one that does not
need a second model. Handing the lead the subtask breakdown it would
otherwise discover by working cut cost 39 and 16 percent on two benchmarks
at a similar or higher score, with no worker, no router and no training.
Brokkr has already ruled this in and not built it: decision 0067 makes the
tasks artifact a typed graph that analyze judges and implement runs as
fresh visits per task group with a handoff note, each visit under token,
turn and context ceilings the engine enforces by asking for a clean
handoff, and it is unbuilt under #463 with the measurement that motivated
it in its own context — one session carrying a 43-task repair from 10,236
to 605,072 tokens of context and 257 million input tokens. This paper is
independent evidence for the same ruling from the other direction: the
plan is worth most of the saving, and the delegation is the smaller part.

Finding 1 is the row the operator may want against #224 and the roster.
Partial routing's whole instrument is a per-subtask quality-and-cost
profile compiled from the house's own past runs, which is what decision
0125 already does for memory and cores and what decision 0034's record
could do for tokens and cost per phase. What is missing is the read: no
surface today says which phases of which recipes cost what and were worth
it, so a roster pin is set by ruling and not by measurement. A `recipes
usage` extended to cost per phase would be the same derivation, once, in
`brokkr-view`.

Finding 5 repeats entry 0033's candidate from the routing side: an LLM
judge scoring subtask work is the instrument the whole policy rests on,
and its error is never measured. Three papers this week — 0033, 0034 and
this one — use a model to grade work and none of the three measures the
grader, which is the argument for the finding-precision readout entry 0040
proposes.
