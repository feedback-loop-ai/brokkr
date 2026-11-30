# 0035 — ClawShiftBench: Measuring Cross-Contract Conclusion Portability in Skill-Dependent Agent Evaluation

Source: https://arxiv.org/abs/2611.35510
Authors: Yang Zhao, Zhuo Chen, Xubo Yang (Shanghai Jiao Tong University)
Read: 2026-11-30
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-10107efe, 2026-11-30

## Summary

Some agent tasks are decided by an external, reusable rule that the
agent must combine with evidence in its workspace, and the score comes
out of an executable harness. The paper's question is what a cheap
reference harness is worth: a prompt-visible Proxy contract can rank
models or configurations before anyone pays for evaluation under the
target harness, but does the ranking survive the move? ClawShiftBench
holds 50 controlled tasks in which case evidence and an external
operational rule jointly determine one structured answer, so a checker
scores the answer rather than a transcript.

The suite first proves the tasks depend on the rule's content. Under the
Proxy contract the mean success is 0.413 with no skill, 0.418 with a
wrong skill and 0.988 with the correct one — the wrong-skill arm is
indistinguishable from having nothing, and only the correct rule lifts
the score. Seven model-family representatives are then run under three
exposure configurations (Single, one selector-chosen skill; Shortlist, up
to four selector-ranked skills; Full Pool, the whole 16-item task-scoped
candidate pool) and four execution contracts, 12,600 matched episodes,
with scores averaged over three composite exposure configurations and
three seeds.

The portability result is negative in a specific way. Neither a global
nor a contract-specific additive correction removes the difference: both
leave substantial cell-level error. Local model orders change across
contracts, and so does the preferred exposure configuration — the paper's
winner table has GPT-5.4 moving from Single under Proxy to Shortlist
under all three target contracts, GLM-5.1 from Single to Full Pool under
two of them, and Qwen3.5 from Shortlist to Single under one target and
Full Pool under another. The authors' conclusion is that reference
scores, model selections and configuration choices must be validated
against target-contract outcomes rather than carried over from a
reference run. 15 pages including appendices.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | A score measured under one execution contract does not carry to another, so re-derive the selection against the contract that will run the work | implemented | decision 0046, decision 0065 and decision 0075: the boundary is named and pinned in the manifest, every effect and readout says which boundary stood and a run whose gate stood unboxed reads so on the pull request, the grant is in the manifest and every comparison says what each side held, and eligibility for a seat is derived from measured facts rather than assumed from a reference run |
| 2 | Prove content-dependence with no-input, wrong-input and correct-input arms before trusting any measured lift | not-planned | |
| 3 | Where a wrong input scores like an absent one, the check is not reading the rule: keep absent and wrong apart in the record | implemented | decision 0120 and decision 0121: a residual member whose safety fact is absent, null or mistyped leaves the joined fact unknown rather than safe, and a panel's scope and fixes flags are read as written, with a mistyped value joining as unknown instead of a constant |
| 4 | Match seed, checker and semantics across arms, and report the matched episode count with the result | implemented | decision 0031 and decision 0034: the served model is evidence recorded from the provider's own report and every model seat is compile-refused unless pinned, and the frozen seat record carries the model, usage, cost, session, transcript, tool and target evidence for each turn |
| 5 | What a seat may see is a compiled grant, not a choice it makes at run time, because exposure alone moves the result | implemented | decision 0065 and `dialects/tools/`: an office asks for abstract capabilities with a class of reads, writes or egress, a dialect binds one to a server and its named tools or to a provider-native tool, only the realm grants, narrows and scopes, and the seat holds the intersection with the compiler failing closed |
| 6 | Score the structured answer against a checker rather than a transcript, so the outcome is decidable | implemented | decision 0071 and decision 0034: wire, file and harness data are parsed once into a type at the edge with no untyped value carried into state, and the seat record is one frozen contract whose violation the journal refuses at append |
| 7 | A cheap reference measurement may rank candidates but must not select them | implemented | decision 0075: a new harness or model starts provisional, never a gate and never a sole implementer, is priced before its first seat, and is promoted by the operator on a wager's evidence rather than on a reference score |

## Candidates

Finding 2 is this week's third source for one instrument. Entry 0034
measures a gate that still shows 4 to 7 points of gain with its
condition labels shuffled, and entry 0033 measures reviewers accepting
at least 45 percent of patches a stronger test refutes; this paper
supplies the cheapest form of the control, three arms on the same tasks
that differ only in whether the input is absent, wrong or right. Its
wrong-skill arm scoring 0.418 against 0.413 for no skill is the whole
argument: without it a lift of 0.575 over the same baseline would have
looked like the rule was read rather than that the task was guessable.
For Brokkr the arms are recipe data — a wager that runs the same
commission with a charter withheld and with a charter contradicted — and
finding 3's ruling already keeps the two apart in a panel's join.

Finding 1 is the row the operator may want to read against the roster.
Brokkr's answer to a contract shift is measurement and a named boundary,
and decision 0075 makes a provisional harness ineligible to judge; what
the paper adds is that the shift is not only between harnesses but
between exposure configurations inside one harness, where the preferred
setting moves from one skill to the whole pool depending on the contract
and the model. A wager that changes a realm's grant or a recipe's
exposure is changing the contract in the paper's sense, and its evidence
does not carry to the next one.
