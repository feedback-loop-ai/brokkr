# 0037 — From Tasks to Projects: Long-Horizon Software Engineering Agents

Source: https://arxiv.org/abs/2612.21569
Authors: Yanlin Li, Tianjie Ju, Kaixin Li, Yuchen Tian, Shidong Cao, Zhiyong Huang, Yanyu Chen, Xiangru Jian, Yan Yang, Pengfei Zhou, Meng Luo, Ziyang Luo, Hongzhan Lin (no affiliation printed on the arXiv abstract page; project page LongHorizonSWE.github.io)
Read: 2026-12-28
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-accc4414, 2026-12-28

## Summary

Submitted 2026-12-14 (cs.SE, cs.AI); 126 pages, 13 figures, 17 tables.
Software engineering agents can navigate repositories, run tests and
resolve many real GitHub issues, but most evaluations score each issue
in isolation and discard the agent's patch afterward, whereas real
projects accumulate: today's changes constrain tomorrow's work. The
paper examines what changes when an agent must keep working on software
it has already produced, and compares evaluation protocols on two axes:
who produces the state that the next request starts from, and whether
behavior accepted earlier is checked again. The axes separate settings
that otherwise look alike. Controlled comparisons show agents succeed
markedly less often when they build on their own earlier work, and that
retaining the earlier conversation does not close this gap. Along the
axes the authors organize runtime mechanisms, training methods and
evaluation practice, and find training remains almost entirely within
single requests while evaluation lacks a common way to report what is
kept across them. They propose measures of retained functionality and of
conformance to active requirements, both defined over a record of
obligations, and outline open problems centered on selective revision:
keeping useful code and knowledge while correcting what later changes
invalidate.

Read at the depth of the arXiv abstract page; the 126-page PDF was not
parsed in this run, so the entry carries the paper's claims and no
numbers beyond the abstract's.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Evaluate agents on state the agent itself produced, because success drops markedly when an agent builds on its own earlier work | alternative | decision 0041, decision 0051: Brokkr does not evaluate on a discarded patch — the reviewer judges the whole branch since its merge-base on real history, and landing merges into the same tree every next commission starts from, so accumulation is the production condition itself |
| 2 | Retaining the earlier conversation does not close the own-state gap; carry structured state between requests instead | alternative | decision 0154, decision 0047: a gate's re-visit reads the delta from its own last read and findings close by name, so the evidence between visits is typed and journaled, never conversational — the handoff notes that would extend it are ruled and unbuilt (decision 0067, #463) |
| 3 | Check behavior accepted earlier again when later changes land | implemented | decision 0122, decision 0038: evidence follows content — every new head needs a fresh verified candidate at its head and tree, and the whole suite runs under it again, so nothing accepted earlier stays accepted by inertia |
| 4 | Keep a record of obligations over which retained functionality and conformance to active requirements become measurable | alternative | decision 0116, decision 0047: the work order carries intent, acceptance, rulings and open asks as one typed document (slice 1 built) and the findings ledger closes by name — but nothing computes a retained-functionality or conformance score over them |
| 5 | Practice selective revision: keep useful code and knowledge while correcting what later changes invalidate | alternative | decision 0022, `agents/charters/reviewer.md`: reforge is bounded to the returned finding and at most two attempts, and invalidation of earlier work by a later change is a reviewer's finding on the branch — no engine fact derives it |

## Candidates

Finding 4 is the one Brokkr can measure on what it already keeps. The
journal holds every head, every verified candidate and every suite
result; a retained-functionality read over a run sequence — which tests
that passed at an earlier accepted head fail at a later one, which
public items an earlier head shipped are gone — is computable without a
model in the loop, and `quality/public-api/` already snapshots the
surface for one leg of it. It would give the operator a drift number per
sequence of runs, in the spirit of the paper's obligation record, and
decision 0116's later slices (#1272) are where an obligation read would
naturally live.

On finding 2, the paper's controlled result is evidence for the shape
decision 0067 already ruled and has not built: a handoff note is
structured state, not a retained conversation, and the gap the paper
measures is exactly the one a note is meant to close. That is an
argument for #463's priority, not a new one.
