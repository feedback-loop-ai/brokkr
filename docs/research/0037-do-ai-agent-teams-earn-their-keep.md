# 0037 — Do AI Agent Teams Earn Their Keep? What Recursive Collective Intelligence Can Take Over from Human Oversight

Source: https://arxiv.org/abs/2612.09314
Authors: Zihan Chen, Di Zhu, Lei Nico Zheng (no affiliation printed on the arXiv abstract page)
Read: 2026-12-15
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-aaad1528, 2026-12-15

## Summary

Submitted 2026-12-06 (cs.HC; working paper, 23 pages, 4 figures, 7
tables). Multi-agent teams delegate work to other agents while human
oversight stays with the person who delegated. The paper's yardstick,
Recursive Collective Intelligence (RCI), credits a group only when it
beats the same agents working apart at equal budget, and credits a
recursively intelligent group only when it lifts its next generation
through its own output, without a teacher — the collective counterpart
of single-agent recursive self-improvement. It notes that evaluation
practice usually credits a team for merely beating a single attempt, and
that delegation theory lets a team check work only against criteria
already in the system or stated, never those the person has not stated.

The field test applies the equal-budget ladder to 45,471 episodes of
software work by 463 developers whose coding agent can delegate to
subagents, with the developer's next message as the verdict. Delegated
episodes draw about a fifth fewer failure reports than comparable solo
episodes; the gap holds within sessions, at the moment of delegation,
and among episodes matched on time, steps or tokens, and a label audit
finds no differential error. But corrections — how the developer steers
— do not detectably fall, even when subagents' briefs carry more of the
developer's own words; a lone agent the developer asks again resolves
more tasks at the estimated cost of one delegated attempt; the gain does
not depend on whether subagents search, build or review and appears only
after a session's opening requests; and notes agents write for later
sessions do not lift those sessions. The reading: agent teams take over
part of detection, not direction, and the yardstick for teams in
organizations is the person's option to ask again.

Read at the depth of the arXiv abstract page; the full text was not
fetched in this run.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Credit a multi-seat configuration only when it beats the same seats working apart at equal budget, not for beating a single attempt | implemented | decision 0010, decision 0112: recipes are named, swappable data comparable by run id, and every attempt records the CPU and memory its process tree used beside the seat record's token and cost evidence, so an equal-budget comparison is computable from the journal |
| 2 | Leave direction with the person: delegation took over part of detection but developer corrections did not fall, so a team checks work only against criteria the person has stated | implemented | decision 0020, decision 0047: the standing overseer reads everything and rules nothing, recording proposals as evidence, and nothing closes a finding except an operator command that cites the run that closed it |
| 3 | Price the delegated attempt against the cheaper road of asking the same seat again: a lone agent re-asked resolved more tasks at the estimated cost of one delegation | implemented | decision 0093, decision 0006: an operator retry by member re-runs only the named panel members and carries every other member's settled verdict, and bounded attempts retry the determinate before anything escalates |
| 4 | Derive outcome labels from what the human does next, and audit those labels for differential error before trusting the gap | alternative | decision 0064: Brokkr infers no verdict from behaviour — every terminal run carries a typed ending, an operator closure names a typed cause and cites the superseding run, and 15 free-text closures that could not be placed are what made the typing necessary |
| 5 | Measure whether handoff notes actually lift the next session before trusting them: notes agents wrote for later sessions did not lift those sessions | not-planned | |

## Candidates

Finding 5. Decision 0067's implement visits are built on exactly the
mechanism this paper found inert in the field — a handoff note carried
into a fresh visit — and entry 0036's paper measures the same truncation
from the other side. The two together say the note's content, not its
existence, is the variable. When #463 lands, a wager arm that runs the
same task graph with and without the handoff note, scored on the visit's
own gate and priced by the seat record, would settle whether Brokkr's
notes earn their tokens; the equal-budget ladder here is the comparison
shape, and decision 0010's run-id comparability is where the arms would
live.
