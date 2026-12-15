# 0035 — Remembering Is Not Being Right: Long-Horizon Agents Hold State but Do Not Check It

Source: https://arxiv.org/abs/2612.11030
Authors: Haoyu Wang, Zhiyu Yang, Zhen Wang, Hanqing Wang, Kaichen Huang, Shuo Wang, Bo An (no affiliation printed on the arXiv abstract page)
Read: 2026-12-15
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-aaad1528, 2026-12-15

## Summary

Submitted 2026-12-07 (cs.CL; 36 pages, 10 figures, 27 tables; code at
github.com/R0k1e/vendor-onboarding). Language agents now hold work that
runs far past one context window, and harnesses hold the state — what
has been received, decided and promised — by compacting context and by
letting the agent write files. Whether held state stays correct is hard
to study: in existing long-horizon benchmarks a failure may come from a
hard step or from wrong state, and worlds that react to the agent leave
no matched runs to compare. The authors build Vendor Onboarding, a
controllable testbed in which every step is easy on its own, the amount
of state is set by parameters, and a fixed stream of events gives every
action a reference.

Evaluating four frontier models in four agent harnesses, they find two
failure patterns: one model misses required actions as its context
grows, and the others act on wrong values — some from records and
programs the agents wrote themselves. Controlled interventions show
compaction ends the missing-actions pattern but leaves the wrong-values
pattern, and that an agent follows its own record even after the record
is silently edited. The conclusion is the title: holding state is not
checking it, and harnesses should check the state an agent holds against
its source, not only preserve it.

Read at the depth of the arXiv abstract page; the full text was not
fetched in this run.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Check the state the worker holds against its source, not only preserve it: preservation without a correctness check left the wrong-values pattern untouched | implemented | decision 0029, decision 0122: a control-plane writer states the head its fold was taken from and is refused when the journal has moved, and the protected phase and ship are held to the verified candidate pair, parking on drift or a dirty tree |
| 2 | Make a silent edit to a record detectable, because an agent follows its own record even after it is edited | implemented | decision 0029, decision 0057, decision 0028: the journal's append is fenced against a moved head, a crossing a realm consumes is pinned by a sha256 over its raw bytes with a moved pin raised as a finding, and every SHA a run cites gets a keep-ref that outlives the branch |
| 3 | Do not treat compaction as a state fix: it ended missed actions but left agents acting on wrong values | alternative | decision 0067 (#463), decision 0006: Brokkr's ruled answer to context growth is fresh bounded visits over a typed task graph with a handoff note (unbuilt), where today bounded attempts and deadlines cap the exposure and the harness's own compaction stays the provider's |
| 4 | Isolate state correctness from step difficulty when measuring a harness: easy steps, parameterised state volume, and a fixed event stream that gives every action a reference | not-planned | |
| 5 | Keep the state that decisions rest on engine-owned, since the observed wrong values came from records and programs the agents wrote themselves | implemented | decision 0007, decision 0084: every evaluation input is engine-computed or seat-declared and everything else is dropped, and the fold reads a ruling payload once, as its contract closes it, refusing a field the contract does not list |

## Candidates

Finding 4. Decision 0075 starts every new harness and model provisional
— never a gate or sole implementer — and promotes it only on a wager's
evidence, and the conformance probe measures adapter facts. State
fidelity across a long run is an axis nothing in that ladder measures
today, and this paper shows it varies by model and harness in kind, not
just degree: one model loses track as context grows, others confabulate
from their own notes. A parameterised testbed in the spirit of Vendor
Onboarding — every step easy, the state volume dialled, a fixed event
stream as the reference — would give the operator a comparable number
per harness release for the promotion wagers, and would also measure
whether decision 0067's handoff notes carry correct state once they
land.
