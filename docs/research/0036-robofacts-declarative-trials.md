# 0036 — RoboFACTS: A Declarative Experiment Design Framework for Multi-Robot Trials in Simulation and on Hardware

Source: https://arxiv.org/abs/2611.35798
Authors: Alejandro Lorite-Mora (IT University of Copenhagen; alternate affiliation Novo Nordisk A/S)
Read: 2026-11-30
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-10107efe, 2026-11-30

## Summary

Multi-robot results come from trials whose conditions are usually
tracked by hand, so a trial that did not run as declared can still count
as evidence and move the reported result without anyone noticing.
RoboFACTS makes the trial a declared object: the researcher states the
factors, their levels and the fields every trial must record; the
framework plans the trials still missing, checks the setup before each
one and the recording after it, and counts only the trials that pass, in
simulation and on hardware. Its stated invariant is the interesting part
— a counted trial can be wrong only in a factor no working check covers,
and every failure the authors observe becomes a new check.

Four studies with ROS 2, on a quadruped, on small drones and in
simulation. In the laboratory the checks rejected trials whose software
had exited normally, and counting them would have raised the measured
error of one condition by 7 percent. With faults injected on real robots
and in simulated teams of up to 20 robots, the checks refused every
faulty attempt, and in the teams the record named the faulty robot in
almost every case; faults that no working check covered were counted and
did change the result. The share of laboratory recordings with a complete
record rose from 6.3 to 86.2 percent, in part because no contract existed
before the framework. In a fourth study, large language models matched
the requested design in every declaration but not in every free-form
script, and an LLM coding agent declared and ran a new experiment from
the documentation alone. The core needs only a command that starts the
experiment, a recorder and a script per check. Open source at
github.com/Lorite/robofacts; accepted at SAC '27, IRMAS track; 9 pages,
2 figures, 5 tables, 2 listings. The author evaluates his own tool and
carries an industry alternate affiliation.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Declare the fields every trial must record, and count only the trials whose record is complete | implemented | decision 0034 and decision 0007: the seat record is one frozen, privacy-bounded contract carrying the model, usage, cost, session, transcript, tool and target evidence, the journal refuses a violation at append and export refuses one written before that fence, and an input that is neither engine-computed nor seat-declared is dropped before the table or the record sees it |
| 2 | Check the setup before the run and the recording after it, in the machine rather than in the operator's head | implemented | decision 0046 and decision 0066: a boundary the machine cannot build refuses rather than degrading and doctor says which it can build, a denial is something the launch proves, so absent, legacy, unreadable or malformed adapter data and an unmeasured OFF are refusals, and each optional-notice proof fails on its own removal |
| 3 | A process that exited normally but ran no work is not evidence, and counting it moves the result | implemented | decision 0006 and decision 0064: a deadline kill or any end after start with no result the executor read is indeterminate and parks rather than reading as a failure, and every terminal run carries a typed ending from a closed vocabulary, so a ledger drawn from the journal excludes runs whose work was never judged and says how many |
| 4 | Name the faulty member in the record when a team trial fails | implemented | decision 0112 and decision 0120: an attempt records the CPU and memory its process tree used with one entry per member for a panel, and a panel joins each member's safety fact typed or not at all, so a member's silence is unknown and never safe |
| 5 | Every failure observed becomes a new check, so the set of covered factors only grows | alternative | decision 0022 and decision 0071: a finding returns to implement as declared input bounded at two reforgings, and ruling 9 holds every fix to a test that binds it, so a repaired defect leaves a check behind; decision 0118 would make a repeated failure decidable data by listing a known flake under `quality/`, and it is unbuilt (#1093) |
| 6 | Report the factors no working check covers beside the result, since that is the only place a counted trial can still be wrong | not-planned | |
| 7 | Take a model's output as a declaration the machine validates, not as a script it wrote | implemented | decision 0071 and decision 0067: a closed set is an enum matched exhaustively and anything an operator extends is data under the libraries, validated and digested, and the tasks artifact becomes a typed graph the dialect declares and analyze judges, with an oversized plan refused at analyze |

## Candidates

Finding 6 is the paper's own invariant turned into a readout. RoboFACTS
can say what it counts and why the count is trustworthy only up to the
checks that ran, because the factors are declared and the checks are
named scripts; a fault no check covered was counted and did change a
result, and the framework says so. Brokkr has the same shape without the
same sentence: a verify gate runs a fixed command list
(`recipes/brokkr-fast/scripts/verify-seat.sh`), a review panel judges
what its charter names, and `docs/security-model.md` already carries the
holes the machine has not closed — the worktree-config hole and the
uncommitted gate edit among them. What no surface carries is the
complement: the factors of a run that no check covers at all. A run
readout that named the declared inputs no gate read, or the phases whose
evidence nothing verifies, would be derived in `brokkr-view` from the
journal it already holds, and it would keep a green run from reading as
a proof.

Finding 5 is the cheaper half and it is already ruled in: decision 0118
turns a failure GitHub proves was not the change's into a `quality/`
entry that gates the next re-run, which is exactly "this failure is now
a check". It is unbuilt under #1093. The paper's number for what the
absence costs is 7 percent of measured error in one condition, from
trials whose software had exited normally.

Finding 3 is worth carrying into the release configuration rather than
into the engine. The paper's rejected trials are runs that ended cleanly
and proved nothing, and decision 0064 already separates a judged ending
from an unjudged one; the release handoff records remote CI, publication
and live-profile verification as pending until their results exist, which
is the same refusal at the other end of the tree.
