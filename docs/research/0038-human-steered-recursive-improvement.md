# 0038 — Human-Steered Recursive Improvement in a Month-Long Virtual Cell Research Campaign

Source: https://arxiv.org/abs/2611.37759
Authors: Zhiyu Wang, Jin Li (Sapient Intelligence); Jinling Yuan, Bingxin Zhou (Shanghai Jiao Tong University)
Read: 2026-11-30
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-10107efe, 2026-11-30

## Summary

Autoresearch systems — agents that run experiments and improve their own
results — have advanced mostly where every attempt can be scored quickly
and cheaply, in runs of days and with no people after launch. Real
research differs on all three counts: it runs for months, its true
evaluation is expensive and rare, and people take part throughout. The
paper asks whether improvement can be sustained over a month, whether it
works when the true evaluation is rationed, and what human involvement it
needs. Its answer is human-steered recursive improvement, built as
Praxist-RA, which couples a general human-interaction harness to the
Praxist autoresearch harness: a human team steers and edits both
harnesses while the agent harness maintains an evolving local proxy that
stands in for the scarce official evaluation.

The campaign ran a month on the Virtual Cell Challenge 2026, whose hidden
validation grader allows two submissions a day and whose held-out test
grader scores each team's final entry once, when the challenge closes.
The resulting model, VenusCell, raised the official validation score from
0.1041 to 0.2342, and its final entry ranked in the top 8.4 percent
(123 of 1,458) on the validation leaderboard and the top 12.6 percent
(102 of 807) on the test leaderboard, for an estimated $7,703. The local
proxy for the rationed grader turned out to be learnable: its correlation
with the official score rose from 0.24 to about 0.8, and improving the
proxy and the harness is what sustained the rise in score. Human
involvement is analysed systematically rather than anecdotally, with two
results: interpreting the official results helped more than proposing
methods, and a few short messages a day were enough to steer the
campaign. 30 pages, 10 of them main text, 10 figures, 19 tables. Praxist
is a Sapient Intelligence product, published at
github.com/sapientinc/praxist, and two of the four authors are Sapient
affiliates, so the system is evaluated by its own makers on a
leaderboard whose test grader ran once.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Where the true evaluation is rationed, keep a local proxy and track its correlation with the real grader as both improve | not-planned | |
| 2 | A scarce external grader is a budget: build the loop around the two submissions a day it allows | implemented | decision 0006, decision 0067 and decision 0106: attempts and deadlines are bounded per seat and an indeterminate outcome always parks, every visit carries token, turn and context ceilings the engine enforces by asking for a clean handoff rather than by a kill, and a park names its cause, its held wait and the retry budget the dispatcher spends |
| 3 | Keep the person in the loop at a low rate, and record what their input changed | implemented | decision 0106 and decision 0047: a held wait an operator can lift keeps the effect's identity and is consumed by the one probe it authorizes, and a stopped run's residual is superseded only by an operator command naming the finding seqs it closes and the realm, run and ruling that closed them |
| 4 | Spend the scarce human input on interpreting results rather than on proposing methods | implemented | decision 0041 and decision 0044: triage is a chief-grade gate ruling a closed strategy class, judges never fix and every finding has an edge back, and the researcher proposes while the operator rules, so a person's input is spent on verdicts and classifications and the methods are the seats' work |
| 5 | Report the whole campaign's cost beside its score | implemented | decision 0034 and decision 0112: the seat record carries per-turn model, usage and cost with the journal refusing a violation at append, and every attempt records the CPU and memory its process tree used, read per recipe and per phase as minimum, average and maximum |
| 6 | Two harnesses edited live by the team steering the run | alternative | decision 0002 and decision 0075: the outer machine is linear with one active phase at a time and a totally ordered journal, and a harness is a declarative spec whose adapter facts a conformance probe measures, so a harness change is a measured edit that lands through a judged run rather than a live edit by the people steering it |
| 7 | Record the evaluator's interest in what it evaluates beside the result | implemented | decision 0044 and `docs/research/README.md`: an entry carries its source, its authors and their affiliation, the date it was read and the intake that brought it, and every classification in it is a proposal until the operator rules |

## Candidates

Finding 1 is the row this entry asks the operator to weigh, and the
paper's own numbers say why it is not a nicety. The proxy started at a
0.24 correlation with the grader that mattered — close to no signal — and
reached about 0.8 only because the campaign kept improving it beside the
work it was proxying for. Brokkr runs the same shape: a verify gate and a
review panel stand between an implementer's result and a landed branch,
and the outcome that would grade them is what the operator rules and what
survives afterwards. Nothing measures the correlation. The journal holds
both sides — every gate verdict and finding under decision 0109, and
every landing and supersession under decision 0047 — so a readout in
`brokkr-view` could report, per recipe and per gate, how often a passing
verdict was followed by a finding of the kind the gate exists to catch.
A proxy nobody measures is a gate nobody has checked, and entry 0033
puts a number on what that costs: at least 45 percent of wrong patches
accepted at every effort setting.

Finding 4 is the one place this paper argues for what the tree already
does, with a month of evidence behind it. The steering that paid was
reading the official results, not proposing methods, and a few short
messages a day were enough. That is the operator's seat in Brokkr's
grammar: rulings on verdicts, findings and classifications, with methods
left to the seats that hold them.

Finding 5's $7,703 is worth carrying into the release and wager surfaces
rather than into the engine. A month-long campaign priced as one number
is the grain an operator decides at, and decision 0125 already derives a
recipe's demand from the mean attempt peaks of its last 20 measured runs;
the same read could carry cost per run beside memory and cores.
