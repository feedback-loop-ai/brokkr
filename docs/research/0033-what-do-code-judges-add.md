# 0033 — What Do Code Judges Add Beyond Public Tests and Generator Priors?

Source: https://arxiv.org/abs/2612.05399
Authors: Taleb Alhajji, Yonghong He (affiliation not printed on the arXiv abs page; the full text was unreachable in this run)
Read: 2026-12-07
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-61063533, 2026-12-07

## Summary

Code generation systems often write several programs for one problem, run
them on public examples, and must return one. When several pass, the
examples cannot separate them, yet some may fail on untried inputs, so
the last choice matters. The paper asks what a language-model judge adds
at that step beyond the public tests and knowing which model wrote each
program: it holds each candidate pool fixed, changes only the chooser,
and scores every choice on hidden tests no chooser sees, in a
prospective study of 1,450 Codeforces and contest-jury problems
(23 pages, with a protocol supplement as an ancillary file).

DeepSeek judging raises acceptance from about 74 to 78 percent on the
1,057 problems that have a public passer, and part of that gain depends
on the time limit; the gain is small because most pools leave little
choice. Where passing programs include both accepted and rejected ones,
the judge picks an accepted program 87 to 97 percent of the time against
56 to 67 percent for uniform choice. Restricting the choice to public
passers was not worse than judging the whole pool in every collection
where the comparison ran, and unfiltered choice lost up to 17.45
percentage points. On retrospective mixed-generator pools, preferring
the generator with the best public pass rate — no model calls at all —
recovers 61 to 75 percent of the judge gain, and the judges keep a
paired advantage over that rule of about 3 to 4 points. The authors'
recommendation: filter before judging, and read every judge gain next to
the pool's remaining room and, on mixed pools, the generator rule.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Deterministic checks filter the candidates before any model judge chooses among them; a chooser that skips the filter loses up to 17.45 points here | implemented | decision 0122 and decision 0041; `recipes/brokkr-fast/scripts/verify-seat.sh`: the protected phases are held to what verification passed — formatter, linter with warnings denied, the whole suite, a bundle compile — and the judges judge that candidate |
| 2 | Measure a judge's gain against a no-model baseline and next to the pool's remaining room before paying for it | not-planned | |
| 3 | Score the choice on outcomes no chooser sees; Brokkr instead makes the record its graders read unforgeable | alternative | decision 0029 and decision 0034: a writer commits at the head its fold read so a stale fold surfaces as drift, the journal refuses seat-record violations at append, and the graded run cannot edit what grades it |
| 4 | Which generator wrote a candidate is a real selection signal, recovering 61 to 75 percent of the judge gain with no model call | alternative | decision 0002 and decision 0041 and decision 0031: Brokkr keeps no pool to choose from — the linear machine runs one pinned hire per office, a returned finding goes back to the same office, and which model served is evidence on the record, not a chooser's hint |
| 5 | Prospective protocol — fix the pools, change only the chooser, score every choice on hidden outcomes — is how a harness claim gets established | alternative | decision 0075: a new harness or model starts provisional, never a gate or sole implementer, priced before its first seat, and is promoted by the operator on a wager's measured evidence |

## Candidates

Finding 2 is the ask: nothing in Brokkr measures what the judges add
over the deterministic gates alone. The journal already holds both
sides — every gate verdict with its seat-written findings and
engine-written covered rows (decision 0109), every run's typed ending
(decision 0064), and cost per recipe and phase under decision 0112's
usage reads. A standing Muninn report answering "what did review catch,
on candidates verify passed, at what price" would give the operator the
same number this paper computes for choosers. Entry 0035 of this sweep
independently shows pooled judge metrics overstate judges, and ruled
entry 0032 already flagged pricing the fix rounds; the three converge
on one journal-measurement instrument rather than three.
