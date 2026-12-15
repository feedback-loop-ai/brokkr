# 0039 — Preserving Developer Intent in AI-Assisted Software Engineering: A Vision and a Research Roadmap

Source: https://arxiv.org/abs/2612.14807
Authors: Fabio Palomba, Simone Scalabrino, Vittorio Cortellessa, Fabio Calefato, Davide Falessi, Alessandro Margara, Gemma Catolino, Dario Di Nucci, Rocco Oliveto, Daniele Di Pompeo, Michele Tucci, Luca Traini, Federico Di Menna, Marcello M. Bersani (no affiliation printed on the arXiv abstract page)
Read: 2026-12-15
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-aaad1528, 2026-12-15

## Summary

Submitted 2026-12-09 (cs.SE; vision and roadmap paper, PDF only — no
arXiv HTML rendering at read time). AI coding agents are changing what
developers produce: instead of code, developers increasingly express
intent — goals, requirements, constraints and trade-offs — that agents
turn into software. Intent thus becomes the system specification, the
source of oracles for judging the agents' work, the memory of why the
system is as it is, and the basis for accountability. Yet it is still
handled as a prompt lost when the session ends, or at best as free text
against which nothing is checked. The authors motivate the cost of this
"intent debt" with a real incident in which agents destroyed production
data despite a rule sitting in their context, plus a critical analysis
of the state of the art: prompt and context engineering improve how
intent is phrased and persisted, but not what happens to it after it has
been expressed.

The proposal is intent engineering: a discipline that treats intent as a
first-class, versioned artifact against which the plans, code and
actions of AI agents are continuously verified and validated, under the
governance of its owners. The paper characterizes the discipline through
the intent artifact and five principles organizing its lifecycle, and
derives a roadmap of seven research challenges, each framed by one open
question. As a vision paper it reports no measurements; its numbers are
the artifact's structure (five principles, seven challenges).

Read at the depth of the arXiv abstract page; the full text was not
fetched in this run.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Keep intent as a first-class versioned artifact, never as a prompt that dies with the session | implemented | decision 0081, decision 0116: the decisions are the law and a ruling is never edited into a different meaning, and a work order is one typed document — intent, acceptance, rulings, open asks, constraints — whose every change is journaled and which outlives its runs |
| 2 | Verify the plans and the code against the intent artifact continuously, not once at authoring | implemented | decision 0042, decision 0109: the specify/design/tasks artifacts each end in the framework's own validator as a boxed exec gate, the clarify and analyze loops exit only at zero, and a gate's re-visit carries the findings that still stand against what changed |
| 3 | Make intent the source of oracles for judging the agents' work | implemented | decision 0116, decision 0122: a commission is rendered from its work order's acceptance when it is queued, and what is judged and shipped is the verified candidate that verification passed |
| 4 | Govern the artifact by its owners: intent changes only under the owner's authority | implemented | decision 0047, `docs/decisions/README.md`: only the operator accepts a decision and only an operator command closes a finding, cited — the constitution's door is open to proposals and shut to acceptance by anyone else |
| 5 | Treat a rule in context as no enforcement at all: their motivating incident destroyed production data despite a rule sitting in the agent's context | implemented | decision 0043, decision 0066: the box keeps credential and network outside the model's hands whatever its context says, and a provider launches only with a valid delivered control for its native powers — a denial is something the launch proves, absent or unreadable controls refused |
| 6 | Verify and validate the shipped, running system against its intent artifact continuously, past the delivery gate | not-planned | |

## Candidates

Finding 6. Brokkr's half of intent engineering is built — the versioned
artifact (decisions, work orders), the oracles (verify, judges held to
the candidate), the owner governance (the operator alone). The paper's
open half is the loop after ship: continuously checking the standing
system against its intent, which in this tree is the shape Muninn
already has — it reads everything, rules nothing, and records proposals
with provenance (decision 0020), and decision 0059 extended its dossier
to the crossings the map draws. An intent-drift proposal class — a
decision's enforcement binding no longer present in the tree, a work
order's acceptance contradicted by a later ruling, an ARCHITECTURE claim
the code does not hold, in the spirit of entry 0031's map-versus-
territory check — would extend the standing reader from journal facts to
the intent artifact the journal serves, without giving it any authority
the operator has not granted.
