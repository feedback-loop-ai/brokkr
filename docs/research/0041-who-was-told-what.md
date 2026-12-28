# 0041 — Who Was Told What? A Delivery Ledger for Changing Rules in Coding-Agent Work

Source: https://zenodo.org/records/25055470
Authors: José Luis Latorre Millas (independent researcher)
Read: 2026-12-28
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-accc4414, 2026-12-28

## Summary

Published on Zenodo 2026-12-10, version 1.0: a preprint with the
Constellate open-source workspace (requirements, design documents,
ledger schema, recorded runs) at github.com/joslatorre/constellate.
Coding agents are steered by written rules, and the rules change while
work is under way; instruction files such as CLAUDE.md are loaded as
context, and the documentation the paper checks describes no record of
which session was given which version of a rule — after a change the
answer must be rebuilt from Git history, from a hook log that names the
files loaded but not their words, or from large private session
transcripts. The proposal is to record the issuing of a rule to a
session as a fact of its own — a delivery: this session was issued these
exact words, by this route, at this point in its history. The paper
separates four claims that are easy to conflate: the words were issued;
their arrival was acknowledged; they were in the model's context before
a file was written; and the file follows them. A delivery record
supports the first, and for one route the second; the other two need a
transcript and a checker. The ledger is implemented in a Claude Code
workspace where agents may propose a rule's words but no agent tool can
approve them. One query lists the sessions issued a replaced revision
and no newer one; another walks from a passing check, through the file
and the session that wrote it, back to the approved words that session
was issued. On a recorded run of four Claude Code sessions — a stale
revision planted on purpose as an unapproved assumption, revision 2
reaching only a fresh session — both queries return the expected rows.
A further experiment (mid-task rule change with compaction allowed,
comparing compliance under the ledger against the same words in
CLAUDE.md, and testing whether the ledger finds files made under a
replaced revision better than reconstruction without it) is set out as a
timestamped plan with withdrawal conditions and two pending thresholds;
it has not run. AI assistance is disclosed; no AI system is an author.

Read at the depth of the Zenodo record's description, which is the
author's extended abstract; the PDF was not parsed in this run.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Record the issuing of rule words to a session as a journaled fact of its own: the exact words, the route, the point in history | implemented | decision 0187, decision 0007, decision 0050: every effect journals the SHA-256 digest of the operated repository's AGENTS.md or its absence, a seat's inputs are declared or engine-computed, and the bundle manifest proves a run's bundle, charter, model and effort and is never back-edited — the digest plus the pinned bundle bytes recover the words |
| 2 | Keep four claims apart: issued, arrival acknowledged, in context before the write, and complied with | implemented | decision 0053, decision 0114, decision 0058: turn start is recorded where the driver confirms work started, identity confirmation and bound-word sweeps prove words reached the harness, and what the model did with its context stays the harness's own claim, read as written and never trusted as proof |
| 3 | No agent tool can approve a rule's words; agents may only propose them | implemented | decision 0001, `docs/decisions/README.md`: anyone may propose a decision, acceptance is the operator's alone and recorded in the file by the operator's own ruling, never claimed by the author |
| 4 | Query the ledger for the sessions that were issued a replaced revision and no newer one | alternative | decision 0017, decision 0020: every run's bundle and manifest digests are journaled and Muninn reads journal-derived models to propose and never rule — but no standing read lists the runs that stood on a since-replaced rule |
| 5 | Walk from a passing check, through the file and the session that wrote it, back to the approved words that session was issued | implemented | decision 0122, decision 0038: landing is held to a verified candidate at the head and tree its verify and judges passed, evidence follows content, and the journal binds every head to the seats and the inputs that produced it |
| 6 | Measure whether a delivery record finds the files made under a replaced revision better than reconstruction without it | not-planned | |

## Candidates

Finding 4 is one query over facts Brokkr already journals: bundle and
manifest digests (decision 0017), the per-effect AGENTS.md digest
(decision 0187), realm pins (decision 0023) and the frozen-bytes
crossings a run stood on (decision 0057). "Which runs were issued a
since-replaced rule and no newer one" is decidable without a model in
the loop, and it answers the question the paper poses after every
mid-flight rule change — including changes to the charters and recipes
themselves, which are bundle bytes. In Muninn's shape (decision 0020):
a proposal, never a gate; the operator decides whether a listed run is
re-run, re-judged or left.

Finding 6 deserves an honest note rather than a plan: the paper's own
experiment has not run, and the claim it would test — that a delivery
record beats reconstruction — is exactly the claim decision 0187's
digest already makes inside Brokkr, where the fourth claim (in context
before the write) is unreachable for both systems. Brokkr's bound-word
sweeps (decision 0114) are the closest fact either side has, and the
paper's plan is a useful external check on whether the digest-plus-
sweep pair is enough.
