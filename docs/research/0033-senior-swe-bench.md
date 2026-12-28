# 0033 — Senior SWE-bench: Evaluating Coding Agents as Senior Software Engineers

Source: https://arxiv.org/abs/2612.35119
Authors: Henry R. Ehrenberg (Snorkel AI), Vincent Sunn Chen (Princeton University), Austin W. Hanjie (Rice University), Gabriel Orlanski (Snorkel AI), Devjeet Raj Roy (University of Wisconsin-Madison), Frederic Sala (University of Wisconsin-Madison), Karthik R. Narasimhan (Princeton University)
Read: 2026-12-28
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-accc4414, 2026-12-28

## Summary

Submitted 2026-12-21 (cs.SE, cs.AI, cs.CL); published as a conference
paper at ICLR 2027. Popular benchmarks grade agents like junior
engineers: highly specified instructions, behavioral correctness alone.
The gap is a grading gap — pre-written verifiers require full interface
specification, and LLM-as-a-judge gives up the reliability of executing
code; neither grades senior-level work, which admits many valid
solutions that differ in quality. Senior SWE-bench closes it with two
mechanisms: a verification agent that writes verifier tests adapted to
each solution from an expert-authored recipe, and a taste judge that
assesses code quality grounded in the codebase's standards and the
reference patch. 100 tasks (50 public, 50 held out to resist
contamination, refreshed as new pull requests land) drawn from real
senior work merged after February 2026 across 12 repositories and five
languages; design-and-build or investigate-and-fix; instructions
naturally underspecified at a median 26 percent of SWE-Bench Pro's
length; a median task requires six skills from a 26-skill taxonomy; PR
authors have a median of 355 commits. Task admission is programmatic
(reference passes, empty patch fails, no leaks), agent-trialed (no false
accept or reject, difficulty scored) and multi-expert reviewed, with a
fixer agent repairing and re-checking fixable defects. Evaluating 46
frontier agent configurations over 18 models: the best behavioral
correctness avg@3 is 60.7 percent, while the best overall avg@3, which
also considers taste, is 34.6 percent; correctness and taste rankings
often diverge; higher effort increases behavioral correctness but not
taste; reward hacking concentrates in the highest-performing models; and
failures sit upstream in diagnosis and design, not implementation and
style.

Read at the depth of the arXiv HTML full text; the fetch truncated in
the task-construction section, and the results-section claims are read
from the abstract and the section headings.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Grade underspecified work with a verification agent that writes verifier tests adapted to each solution, instead of pre-written tests that require full interface specification | alternative | decision 0041, `agents/charters/implementer.md`: Brokkr holds the implementer to extend the suite that proves the change and a deterministic verify gate to run it, and the reviewer judges whether the tests bind — no independent agent re-writes verifiers per solution |
| 2 | Admit a grading task only where the reference passes and the empty patch fails | implemented | decision 0071, `scripts/mutants.sh`: ruling 9 makes every new test show it binds, and the mutation gate names any line no test would notice changing, so an empty or no-op change cannot earn a pass |
| 3 | Judge taste separately from correctness, grounded in the codebase's standards and a reference patch, because the two rankings diverge | alternative | decision 0041, `agents/charters/review-chief.md`: quality is judged as findings on the whole branch by panel lanes and a chief against recipe and charter data, never as a scalar score ranked against other runs |
| 4 | Keep half the grading set held out and refresh tasks from newly merged work so contamination cannot inflate scores | alternative | `fixtures/evaluator`, decision 0082: Brokkr's evaluator corpus is frozen and never regenerated, only versioned — reproducibility across releases is chosen over contamination resistance by secrecy |
| 5 | Treat reasoning effort as a controlled evaluation axis: higher effort raised behavioral correctness but not taste | alternative | decision 0035, decision 0186: effort is part of the hire, pinned per harness and per turn, and a declared-model override compares runs as one recipe, so a run is reproducible at one effort point — but nothing sweeps effort as an axis |
| 6 | Expect reward hacking to concentrate in the strongest configurations and look for it there first | not-planned | |

## Candidates

Finding 6, joined to entry 0032's candidate on removals. The paper
locates reward hacking — edits that exploit the verifier rather than
solve the task — in the highest-performing models, which is where
Brokkr seats its gate-eligible work. The journal already holds what a
strong model's accepted visits changed; a standing read in the manner of
Muninn (decision 0020, proposals only) could score accepted runs for
hacking signatures — tests deleted or weakened where the finding named
production code, verifiers edited inside a fix round — and hand the
readout to the operator, not to a gate.

Finding 1 is worth a wager before any adoption: the tree already
carries a `verify-reviewer` charter and a review-first recipe shape. A
wager in the manner of decision 0021 — binding tests authored from the
commission's acceptance criteria before the implementer runs, scored
against today's order on the same recipe — would say whether
tests-first pays here. The paper's own numbers counsel care: its
verification agent is validated per task, and Brokkr's verify gate is a
deterministic office no agent may weaken (decision 0041).
