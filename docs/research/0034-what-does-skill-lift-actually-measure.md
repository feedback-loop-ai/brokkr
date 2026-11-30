# 0034 — What Does Skill Lift Actually Measure? A Source-Code-Level Audit and Noise-Aware Reanalysis of SkillsBench

Source: https://arxiv.org/abs/2611.33943
Authors: Haozhe Zhang (Trine University); Zhen Long (National University of Singapore)
Read: 2026-11-30
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-10107efe, 2026-11-30

## Summary

SkillsBench reports that human-curated skills raise an agent's passing
rate by about 16.6 percentage points on average, and that on some tasks
they lower it; later work has started to gate or drop skills by those
per-task gains. The authors audit the benchmark at source-code level and
reanalyse 7,554 public trials as 1,421 paired (configuration, task)
cells. The audit finds two controlled-verified cases of grader
dependence — the scoring rule lives only in the skill being scored — and
one operational definition gap. The average lift on those three tasks is
74.6 percentage points against 18.7 for the full set, so a third of the
headline is carried by tasks whose grader reads the skill. Four tasks
contain placeholder skill directories, and one execution harness
additionally injects 48 built-in skills in most runs, so the arm called
"no skill" is not one.

The reanalysis then takes the negative cells apart. No task-level
reduction reaches significance in a pooled test with multiple-testing
correction. At most three runs per condition feed a cell, and
arithmetically 58 percent of the cells could not have shown a decrease
at all, so the raw count of negative cells cannot show that skills harm
anything. A gating strategy conditioned on the skill-free score appears
to improve by 2 to 3 percentage points in the logs; after the condition
labels are shuffled across trials, which removes any skill effect by
construction, the same gate still shows 4 to 7 percentage points. On
held-out runs used for neither fitting nor decisions there is no
statistically significant improvement. The permutation nulls run 60
permutations for the forest policies and 2,000 for the model-free rules,
and the held-out trial test keeps the 1,202 cells with at least two
trials per condition and excludes 219. The audit ledger, the analysis
scripts and the reproduction steps are published at
github.com/rrrrr4788/skillsbench-lift-reanalysis.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Run a check's own control arm with the labels shuffled before believing the gain it reports | not-planned | |
| 2 | A grader must not read a rule declared only in the artifact it grades | implemented | decision 0007 and decision 0050; `policy/phase-machine.json`: every evaluation input is engine-computed or seat-declared and everything else is dropped before the table or the record sees it, and the loader refuses presence, order and liveness rather than reading what a run happens to carry |
| 3 | Count what the harness injects that the run never declared: one harness added 48 built-in skills in most runs | implemented | decision 0065 and decision 0066; `realms.json`: everything is off until the realm lists it, provider-native tools included and with no grandfathering, a native capability that cannot be switched off refuses compilation, and a provider known to carry a native power launches only with a valid delivered control for it or is refused |
| 4 | Repeat a measured comparison enough times to separate it from run-sampling noise, and say how many of its cells could not have shown the effect | alternative | decision 0006 and decision 0075: attempts are bounded per seat and a promotion rests on one wager's evidence, so a comparison is run to a verdict rather than to a noise floor, and no cell count is reported against the effects it could not carry |
| 5 | Publish the audit ledger and the scripts that reproduce it beside the claim | implemented | decision 0044; `docs/research/README.md` and `crates/brokkr-cli/tests/research_registry.rs`: every article read is one numbered entry whose index is held equal to the files, whose classification comes from a closed vocabulary and whose citation must resolve |
| 6 | Refuse an artifact that a score names but that does not exist: four tasks carried placeholder skill directories | implemented | decision 0050 and `crates/brokkr-cli/tests/research_registry.rs`: a row that says something carries a citation that resolves, a decision that exists, a path that exists or an issue number, and a citation pointing nowhere is a refusal rather than an opinion |
| 7 | Hold out the runs a gate was fitted on, and report the held-out result as the verdict | not-planned | |

## Candidates

Findings 1 and 7 are one gap and this week's papers measure it three
ways. A gate fitted and scored on the same runs shows 2 to 3 points of
gain that a shuffled-label arm reproduces at 4 to 7 points, and on
held-out runs shows none; entry 0037's authors reach the same conclusion
from the other side, that selecting the best of K candidates on the runs
they were selected on inflates the gain. Brokkr's wagers are the surface
this lands on: `recipes/wager-harness/` declares a comparison and
decision 0075 promotes on its evidence, and nothing in either holds the
evidence apart from the runs that produced it. Two cheap instruments
follow — a declared control arm on any wager that claims an improvement,
and a held-out set of runs the change did not see — and both are recipe
data, not engine work.

Finding 4 is the smaller half of the same problem and it is arithmetic
rather than method: with at most three runs per condition, 58 percent of
the cells could not have shown the effect they were read as showing.
Brokkr's own readouts count runs and findings; a count of the
comparisons a verdict could not have distinguished would keep a
one-run wager from reading as a result, and decision 0112 already
records the per-attempt measurements a variance estimate would need.

Finding 2 is worth the operator's attention as a check on Brokkr's own
gates rather than as a gap. The paper's grader dependence is a scoring
rule that lives only in the thing being scored. Brokkr's verify gate
runs `recipes/brokkr-fast/scripts/verify-seat.sh` from the branch it is
grading, so a branch that edits its verifier edits its own score; what
holds that today is decision 0122's binding of the judged candidate to
the verified one and the review panel reading the whole diff, not an
instrument that refuses the edit.
