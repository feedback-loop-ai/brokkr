# 0036 — Harness/Model Co-Design at the Architectural Level via Programmable Latent Context

Source: https://arxiv.org/abs/2612.15697
Authors: Amadou Latyr Ngom, Tim Kraska (no affiliation printed on the arXiv abstract page)
Read: 2026-12-15
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-aaad1528, 2026-12-15

## Summary

Submitted 2026-12-09 (cs.AI). Agent harnesses talk to models through the
text token channel, and current harness/model co-design leaves that
channel fixed, forcing the harness to flatten every value into native
tokens and to truncate at the critical points: long trajectories are
compacted into summaries, subagents return only their final answers, and
retrieval shows only a few candidates. The authors propose co-design at
the architectural level instead: the harness dynamically programs
specialized sub-models that turn arbitrary information into Activation
Contexts — latent values written into the frozen model as input-layer
embeddings, hidden-layer residuals, or directly ingested key-value
pairs — so previously elided or summarized information becomes visible
without overflowing the context window.

Evaluated on four workloads with the model frozen and only its inputs
trained: in retrieval question answering it matches or exceeds text
accuracy with 9–19x fewer tokens; in corpus compression on LongHealth it
matches the full corpus's 79.5% accuracy with 10x fewer tokens and
reaches 81.5% with further training, where Cartridges at the same size
reaches 69% despite about 100x more training tokens; when resuming
compacted agent trajectories it preserves the information of the full
context — needing fewer continuation tokens on the hardest tasks — while
compacting 5.6x faster than text summarization; and in multi-agent
synthesis it lets a parent agent read its subagents' trajectories,
picking a correct run on 86.6% of DeepMath-103K problems where only some
subagents are right, against 76.5–77.2% for text-based synthesis.

Read at the depth of the arXiv abstract page; the full text was not
fetched in this run.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Give the parent seat more than the subagent's final answer: reading subagent trajectories raised correct-run selection from 76.5–77.2% to 86.6% | alternative | decision 0055, decision 0120: Brokkr keeps one bounded local projection of every retained transcript, readable by participant on every surface, and a review panel joins its members' typed facts with an unreadable safety fact joined as unknown, never as safe |
| 2 | Program the model's latent state (input embeddings, hidden residuals, ingested KV pairs) as a harness-to-model channel | declined | decision 0003, decision 0016: the production runtime is one native binary with no services, and a provider adapter is data across a process boundary — what a provider cannot express is written down and fails compilation, and a latent channel no provider CLI exposes is exactly that |
| 3 | Resume a compacted trajectory without lossy re-encoding: latent resumption kept full-context information, needed fewer continuation tokens on the hardest tasks, and compacted 5.6x faster than text summarization | alternative | decision 0030, decision 0056: Brokkr's resume rejoins the provider's own session instead of re-encoding anything, with the cache win measured (a ~75% cold plateau to 92–96%) and the session's class re-imposed, and every work site is offered its own run/site/instance session |
| 4 | Train per-source sub-models that compress information into latent context for a frozen model | not-planned | |
| 5 | Bound the context a long trajectory consumes as a harness-enforced budget, not a hope | alternative | decision 0034, decision 0067 (#463): the seat record carries per-turn usage and measured reasoning tokens today, and the ruled task graph gives every visit token, turn and context ceilings the engine enforces by asking for a clean handoff — never a kill |

## Candidates

None flagged from this entry. The paper's mechanism needs serving-layer
control Brokkr deliberately does not hold (finding 2's citations), and
its transferable results — finding 1's trajectory-reading advantage and
finding 3's compaction-is-lossy evidence — support machinery already
ruled: decision 0055's transcript projections are what a chief or
Muninn reads when a member's summary is not enough, and decision 0067's
handoff-note visits are the text-channel answer to the same truncation
the paper measures. The 86.6% number is worth carrying into the 0067
build as an argument for handoffs that name evidence by reference rather
than by restatement.
