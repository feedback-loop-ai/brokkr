# 0034 — Coding Agents (Don't) Adhere to Process Requirements

Source: https://arxiv.org/abs/2612.12229
Authors: Zipeng Ling, Dayi Lin, Prachi Patel, Summer Davies, Sarah Payne, Judge Hiciano, Gemma Garriga, Zhou Yang (no affiliation printed on the arXiv abstract page)
Read: 2026-12-15
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-aaad1528, 2026-12-15

## Summary

Submitted 2026-12-08 (cs.SE). Software development runs on shared
processes — reproduce a bug before editing it, check it again after the
repair — and as coding agents take over tasks they inherit those
process requirements. Current evaluation checks a patch against tests
and so never establishes that the agent followed the process it was
given. The authors extract 771 process requirements from 51 instruction
sources, then mutate them by changing their semantics (removing a
requirement from the prompt, or reversing it), and run four models under
mini-SWE-agent on 100 SWE-bench Pro tasks under the original and the
mutated requirements.

The measured adherence is low: even under the original requirements the
four models follow only 38.4%–52.5% of the evaluated requirements on
average. The mutations separate instruction-following from prior:
removing a requirement lowers adherence to it, but agents still adhere
at 28.2%–42.4%, far above zero — so part of the apparent compliance is
the model's training prior, not the instruction — while reversing a
requirement lowers adherence to its revised version. The authors read
this as motivation for training agents to follow process requirements
and for correcting violations during agent runtime, and their mutation
design is itself an adoptable instrument: it measures whether behaviour
tracks the text at all.

Read at the depth of the arXiv abstract page; the full text was not
fetched in this run.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Establish process adherence as its own evaluation surface, apart from patch-against-tests correctness | implemented | decision 0050, decision 0041: the machine proves stated properties over its own shipped tables, and the engine holds its process rules mechanically — no gate changes the tree and the engine parks a gate that moved the head, judges never fix |
| 2 | Enforce a process requirement in the machine wherever it is decidable, because prompt-level adherence measured 38.4%–52.5% | implemented | decision 0043, decision 0122, `policy/phase-machine.json`: the model's hands run in an empty-root box that keeps credential and network outside, ship is held to the verified candidate verify passed, and the phase table is data a strict fold evaluates (decision 0004) |
| 3 | Mutation-test the instruction text itself: removing or reversing a requirement measures whether behaviour tracks the instruction or the training prior | implemented | decision 0071 ruling 9: every new test must be shown to bind — a compiling mutation that removes the behaviour must make it fail, and the behaviour is restored and the failing test recorded |
| 4 | Correct adherence violations at runtime, not only in training: a violation found should return to the worker as the work it owns | implemented | decision 0022, decision 0047: a security residual returns the run to implement with the finding as a declared input, bounded at two reforgings, and every finding has a way back and is closed only by an operator command that cites what closed it |
| 5 | Never credit silent compliance: with a requirement removed, adherence stayed at 28.2%–42.4% from the prior, so adherence must be observed, not assumed | implemented | decision 0034, decision 0007: the seat record is a sealed contract the journal refuses a violation of at append, and every evaluation input is engine-computed or seat-declared — everything else is dropped before the table or the record sees it |
| 6 | Train agents to follow process requirements | alternative | decision 0041: Brokkr trains no weights; for the same end it makes a charter an office — the realm's house rules plus an engine-rendered contract — and holds the decidable half of those rules in fences and gates at runtime |
| 7 | Audit the product's own instruction corpus the way the paper audits 51 sources: extract every process requirement, and measure per-requirement adherence of the seats that read it | not-planned | |

## Candidates

Finding 7. Brokkr's charters under `agents/charters/` and its house
rules are exactly the instruction sources this paper measures, and its
own number — under half of stated process requirements followed even
when present — says a charter line is a hypothesis until a gate holds
it. A sweep that classifies every charter rule as decidable (a gate can
hold it; decision 0071 already rules the split) or judgment (a judge
reads it), then wagers the judgment half with the paper's mutation
instrument (remove or reverse a rule and see whether behaviour moves),
would tell the operator which house rules are decoration. The mutation
runs are cheap: the same suite, one weakened charter per arm, compared
by run id (decision 0010).
