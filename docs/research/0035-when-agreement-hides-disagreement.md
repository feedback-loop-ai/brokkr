# 0035 — When Agreement Hides Disagreement: Are We Evaluating LLM Judges Fairly?

Source: https://arxiv.org/abs/2611.40719
Authors: Junda He, Xiangyu Shan, Jieke Shi, Yunbo Lyu, Gou Tan, Xiuwei Shang, Zhou Yang, Christoph Treude, David Lo (affiliation not printed on the arXiv abs page; the full text was unreachable in this run)
Read: 2026-12-07
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-61063533, 2026-12-07

## Summary

Software engineering studies often evaluate LLM judges by agreement with
a single pooled human label; when human raters disagree, interpreting
that score requires knowing how closely a human would agree with the
rest of the panel, and prior NLP work observed judges apparently
outperforming humans most on the items humans dispute most. This paper,
accepted to ICSE 2027, examines how much of that apparent advantage
survives a comparable human baseline. Consensus-Sensitive Judge
Evaluation (CSJE) groups items by human agreement and compares the judge
with a held-out human within each group. Across three benchmarks —
code summarization, commit message generation, and code readability —
the best judges reported by the original studies score below the matched
human baseline overall. On contested commit messages, matching the
baseline reduces GPT-4's apparent advantage in judging how well a
message explains a change; on contested code summaries, a human-only
control reproduces GPT-4-turbo's apparent advantage in judging content
adequacy. Pooling human ratings and selecting items by disagreement can
thus manufacture conclusions about judge performance. Three frontier
models (Claude Opus 4.8, Gemini 3.1 Pro, GPT-5.5) and two multi-agent
methods (CodeVisionary, SE-Jury) yield no consistent gain over the
released judges. For comparisons needing a single score, the authors
introduce Human-Ceiling Agreement (HCA), summarizing proximity to
individual ratings against random and human references, and recommend
reporting it alongside performance and matched human agreement in each
consensus stratum.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Evaluate a judge against a matched baseline, stratified by how much the reference raters agree, never against a single pooled label | alternative | decision 0045 and decision 0020: Brokkr's scorecard for a judge is its own journal — the first gates a vendor served, then every verdict against the run's outcome — read by an overseer that proposes and never rules |
| 2 | Multi-agent judging ensembles showed no consistent gain over single released judges on these three benchmarks | alternative | decision 0041 and decision 0120: Brokkr keeps multi-family panels as a reasoned wager whose join reads members' unreadable safety facts as unknown, so the panel's worth rests on residual dominance and the operator's supersession, not on agreement scores |
| 3 | Run the control before believing a judge-quality claim: a human-only baseline reproduced the judge's apparent advantage on contested summaries | not-planned | |
| 4 | Report one calibration summary against individual raters — the paper's HCA — beside every judge score, and read contested items separately from consensual ones | not-planned | |

## Candidates

Findings 1, 3 and 4 converge with entry 0033's candidate into one
instrument: a stratified, controlled read of Brokkr's judges on its own
journal. The operator's rulings are the human reference this paper says
evaluators lack — supersessions name the finding sequence closed and
the ruling that closed it (decision 0047), and every run carries a typed
ending (decision 0064) — so gate verdicts can be grouped by whether the
run later needed the operator, panels compared against settled single
members where decision 0093 carried a verdict, and over-refusal counted
beside under-refusal. Entry 0027, ruled, already reads verdicts against
outcomes for transport safety; this would extend the same read to
calibration per gate office, produced by Muninn as a report, never as an
engine change.
