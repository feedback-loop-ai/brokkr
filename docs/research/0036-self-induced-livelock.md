# 0036 — Self-Induced Livelock in LLM Agent Harnesses

Source: https://arxiv.org/abs/2612.29384
Authors: Xin Xu (Carnegie Mellon University), Yuxiang Liu (San Francisco State University), Yang Liu (San Francisco State University), Jiayu Lu (Carnegie Mellon University)
Read: 2026-12-28
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-accc4414, 2026-12-28

## Summary

Submitted 2026-12-17 (cs.SE, cs.AI); 50 pages, 17-page main text. A
coding agent can read the right files yet never see them together: the
harness replaces older messages with a summary, the summary discards a
file the next step needs, and reading it again triggers another
compaction that discards a different one. The authors replace the model
with a scripted cooperative model — read missing files, act as soon as
all are present — and call a cycle that traps even that script a
self-induced livelock. Their model treats the ledger (the fixed prefix
of every request) as growing monotonically and gives certificates C1 to
C5 for when a summary's completed steps leave too little space for the
next one: the next step's inputs do not fit under the compaction
threshold, the floor exceeds the threshold, summaries fail to shrink,
size estimates are inaccurate, corrective actions are unbounded.
Livelock depends only on harness parameters, task structure and ledger,
not on token content. A worked example on the pi harness: context
40,000 tokens, reserve 16,384, trigger 23,616; a five-file working set
makes each request 25,322 tokens — never compacted under the trigger,
never fitting under the cap; the observed run logged 2,731 compactions,
2,730 re-reads and 40,850 tool calls in 180 seconds at about 136.2k
tokens per round. Predictions registered before testing matched 60 of 62
outcomes. Loops reproduce in six released harnesses at selected
settings: four kept looping until timers expired (180 seconds in pi;
also Hermes, opencode, OpenClaw), and two hit step or retry limits after
oversized requests (Codex CLI, the OpenHands agent SDK); one Hermes run
sent 132 million input tokens without a result. A governor watching for
new text from unseen tool calls or writes with a new tool-and-arguments
combination stopped all 48 scripted loops on held-out settings, let all
48 controls finish, and forwarded 86.8 to 99.8 percent fewer tokens than
unguarded loops. Varying pi's compaction size around a reference,
GPT-5-mini looped until stopped in 11 of 40 runs below it and none of 40
above. Field study across 20 harnesses: of 6,011 GitHub issues an LLM
classified 2,452 as loop-related at 85.0 percent broad and 61.7 percent
strict precision against 200 manually labeled; the rate per 10,000 issues
rose from 34.6 (2025Q1) to 88.3 (2026Q3), with compaction loops 2.5 to
18.2 and retry loops 2.5 to 27.0, while repeated identical calls fell
54.2 to 35.0 during the rollout of identical-call detectors. After each
of 46 changes to loop limits with at least three weeks of follow-up,
users reported the targeted loop type again.

Read at the depth of the arXiv HTML full text; the fetch truncated in
the empirical-study section, and the model and governor numbers are read
from the abstract and sections 1 to 3.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Treat livelock as a harness-parameter failure, not a model failure: check floor against threshold and working-set fit from configuration and measured request sizes before blaming the model | alternative | decision 0006, decision 0075: Brokkr does not model a harness's compaction parameters — it bounds a trial from outside with deadlines and attempt caps and probes the harness's live wire at onboarding, so a livelocked configuration ends as an exhausted trial rather than being predicted |
| 2 | Bound loop damage from outside: a wall-clock trial deadline and an attempt cap end a looping seat in a typed outcome | implemented | decision 0006, decision 0064: bounded trials and deadlines end an attempt, and the run tells how it ended in typed words — a looping seat cannot outlive its trial, and the ending is never a silent success |
| 3 | Run a loop-onset governor over the event stream: new text only from unseen tool calls, or a repeated tool-and-arguments pair, stops the loop early and saved 86.8 to 99.8 percent of tokens | not-planned | |
| 4 | Bound tokens, not only wall-clock: one Hermes run burned 132 million input tokens inside a single task without a result | alternative | decision 0179, decision 0067: the seat record carries per-turn usage where the harness reports one and never zeroes an unreported number, but the visit budgets that would cap a turn's spend are ruled and unbuilt (#463) — today the deadline is the only hard stop |
| 5 | A guard change redistributes loop types rather than removing loops: after each of 46 guard changes users reported the targeted type again, and identical-call reports fell while compaction and retry reports rose | alternative | decision 0149, decision 0036: Brokkr refuses an unproven harness major and reads each driver's own live wire, so loop behavior is re-probed when a pinned version moves — but no standing watch counts loop reports per pinned fleet |
| 6 | Record each pinned harness version's livelock-onset configuration (thresholds, reserves, working-set fit) as an onboarding fact, since three of the six reproduced harnesses are ones Brokkr drives | not-planned | |

## Candidates

Finding 3 is the cheapest strong idea in this sweep. The checkpoints a
seat emits are already journaled as data (decision 0055), so a
deterministic watcher in the runtime — no model in the loop, per
decision 0001 — can apply the paper's two signatures (new text only from
unseen tool calls; a repeated tool-and-arguments pair) and park the
trial as indeterminate long before decision 0006's deadline burns the
budget. The paper measured it: 48 of 48 loops stopped, 48 of 48 controls
untouched. It is harness-agnostic, which matters because the
reproduction names pi, opencode and Codex CLI — three of Brokkr's ten
drivers — and entry 0029 of this registry already found these harnesses
recover badly in public.

Finding 6 belongs beside it: the onboarding probe (decision 0075)
already refuses a harness whose own tool loop does not close; a
livelock-onset check — the paper's certificates computed from the
harness's configured threshold and reserve against a measured working
set — extends that probe with a prediction instead of an outcome, and
decision 0149's version floors give it a natural refresh trigger. The
60-of-62 pre-registered prediction accuracy is the paper's own measure
of how decidable the check is.
