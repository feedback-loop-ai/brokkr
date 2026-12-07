# 0036 — Perdura: The Model Decides, the Runtime Keeps State

Source: https://arxiv.org/abs/2612.05288
Authors: Haoyu Wang, Zhen Wang, Zhiyu Yang, Hanqing Wang, Kaichen Huang, Shuo Wang, Bo An (Nanyang Technological University; Nanjing University; University of Texas at Dallas; Shanghai University of Finance and Economics; Tsinghua University)
Read: 2026-12-07
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-61063533, 2026-12-07

## Summary

Language-model agents work inside a harness — the loop that builds the
model's context and executes its actions — and today's harnesses keep a
transcript, a record of what happened, leaving the model to work out at
every step what holds now. This paper (22 pages, 11 figures, 15 tables)
argues a division of labor: the model decides, and the harness keeps the
state of the task. The division holds for any task when actions are
code, as in CodeAct: the state they create is the state of a running
program. Perdura's runtime keeps that state in three parts — an
execution ledger that records and settles every call to tools and
resources, a persistent namespace of values, and a work lifecycle that
waits without model calls until a wake event — and a projection of the
three, not the transcript, builds the model's next context.

Against four widely used harnesses (Claude Code, Codex, Hermes,
OpenClaw) on four benchmarks (Sentinel 100, ToolMaze 400, BEAM 400,
WildClaw 60) with GLM-5.3-Flash and GPT-5.6 Terra, Perdura lies on the
score-cost Pareto frontier in seven of eight model-benchmark settings.
Without any one of its state mechanisms, a strong model holds its score
within run-to-run variation at 11 to 38 percent higher cost. A runtime
killed mid-task resumes from its stored state, and the project reports
five of five mid-task kills resumed with no repeated effect: a call that
may already have run is reported as such and never sent twice.
Published totals on the GPT-5.6 Terra set: Perdura $64.91 per benchmark
set against Codex $77.76, Hermes $87.82, Claude Code $122.08 and
OpenClaw $141.91; Perdura leads ToolMaze 400 on both models (49.17
percent on Flash, 44.00 on Terra), and on GLM-5.3-Flash it costs $9.31
against the cheapest harness's $7.22. Code is Apache-2.0 at
github.com/R0k1e/perdura-agent.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | The runtime keeps the task's state — settled effects, values, unfinished work — and shows the model a projection of it instead of a transcript to re-read | implemented | decision 0002 and decision 0013 and decision 0007: the totally ordered journal and its fold keep what holds now, `crates/brokkr-view` derives one read model that surfaces only paint, and a seat's inputs are engine-computed or declared |
| 2 | A call that may already have run is settled by a stable identity on the ledger and never sent twice | implemented | decision 0140 and decision 0006: the operator pins every single-body exec site as replay none or deduplicates, an idempotency key rides the delivery and its acceptance echo, and a deadline kill with no read result is indeterminate and parks |
| 3 | A runtime killed mid-task resumes from its stored state rather than starting over | implemented | decision 0006 and decision 0108: a resume re-drives the chain from the journal, a run is held by its driver lock, and a broken run is repaired by a record that keeps its tail and never applies it |
| 4 | Waiting is runtime state, not model turns: a lifecycle waits on wake events with no model calls | implemented | decision 0068 and decision 0103: the dispatcher's admission holds an entry while a cooldown or a host lack persists, a probe spends no attempt, and admission never enqueues a second run — the engine waits, no seat burns |
| 5 | Measure a harness on score and cost over matched models and tasks, and ablate each mechanism in cost | alternative | decision 0112 and decision 0075: Brokkr records CPU, memory and usage per attempt and reads cost per recipe and phase, and prices a new harness by probe and wager before promotion — but runs no matched cross-harness Pareto comparison of its own |
| 6 | A projection of state, not truncation of transcript, is what bounds the context a loop carries per step | alternative | decision 0067 and decision 0006: bounded visits with token, turn and context caps are ruled and enforced by clean handoff, still unbuilt (#463); today per-seat attempt caps and deadlines bound the loop |

## Candidates

Nothing to plan; this entry is a convergence record. An independent
CodeAct harness arrives at the journal-and-projection shape decisions
0002, 0013, 0006 and 0140 already rule, and its ablation numbers — score
held, cost up 11 to 38 percent per removed state mechanism — are the
kind of receipt Brokkr's own instruments could produce. If the operator
wants one thing from it, it is the ablation method: a wager that runs
one recipe with one engine mechanism off, so each mechanism's price is
measured on the journal rather than assumed.
