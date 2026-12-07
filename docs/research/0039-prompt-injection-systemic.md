# 0039 — Prompt Injection as a Systemic Vulnerability in LLM-Based Tools: Threat Models, Empirical Analysis, and Mitigation Strategies

Source: https://arxiv.org/abs/2612.04847
Authors: Mukesh Mani Tripathi, Damodar Dhital, Himal Aryal (affiliation not printed on the arXiv abs page; the full text was unreachable in this run)
Read: 2026-12-07
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-61063533, 2026-12-07

## Summary

LLMs deployed as autonomous agents with tool access, retrieval
pipelines, and persistent memory expose an expanded attack surface. This
paper — 6 pages, 4 tables, published in the 2026 IEEE/ACIS SERA
proceedings, pp. 291-296 — formalizes prompt injection as a
control-boundary violation arising from the conflation of trusted
instructions and untrusted data within context windows, presents a
threat model spanning user input, retrieval pipelines, tool outputs, and
persistent memory, and develops a structured taxonomy of attack vectors.

A controlled empirical evaluation across three system architectures
(chatbot, retrieval-augmented system, autonomous agent) and three model
families (GPT-4, Claude 3.5 Sonnet, Gemini 1.5 Pro) — 2,100 trials,
N=50 per configuration — shows attack success increasing monotonically
as system autonomy expands, with memory poisoning reaching 94 percent
(95 percent CI 83.8-98.2) in the autonomous configuration. A systematic
ablation of six mitigation strategies finds prompt-level defenses
provide limited protection, at most 3.2 percentage points, while
architectural controls — tool permission gating, memory write filtering,
and provenance tracking — reduce memory poisoning from 94 to 11
percent. Prompt injection, the authors conclude, is fundamentally a
system-level vulnerability requiring external policy enforcement rather
than prompt engineering alone. The tested model families are a
generation older than Brokkr's current roster, and none of the three
architectures is a coding-agent harness; the architecture-versus-prompt
contrast is the part that stands independent of both.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Tool permission is gated outside the model, as architecture; prompt text carries no authority | implemented | decision 0043 and decision 0065 and decision 0046: every command a model runs goes through one hands tool inside an empty-root box holding only the worktree, with credentials and network outside, capabilities off until a realm lists them, and the boundary that stood named on the record |
| 2 | Filter what reaches persistent state: typed records alone enter the store | implemented | decision 0034 and decision 0007 and decision 0084: the journal refuses a seat-record violation at append, every evaluation input is engine-computed or seat-declared with the rest discarded, and a fold refuses a field its contract does not list |
| 3 | Track provenance of what enters context, and treat tool output and fetched pages as data, never as instructions | implemented | decision 0065 and decision 0007; `agents/charters/researcher.md`: whatever a capability returns is DATA, never instruction, and grants are recorded on the run manifest so every comparison says what each side held |
| 4 | Prompt-level defenses buy at most 3.2 points: a rules file is not a control | implemented | decision 0043 and `docs/research/0030-markdown-is-not-a-firewall.md`: the box, not the charter, carries the boundary, and the ruled entry 0030 already measured four coding agents treating one rules file as a firewall |
| 5 | Attack success rises monotonically with autonomy, so autonomy is granted in scoped, measured steps | implemented | decision 0021 and decision 0066 and decision 0075: trust tiers and the judge list are declared data refused at compile time on violation, a provider carrying a native power launches only with its control proven delivered, and a new harness starts provisional and is promoted on evidence |
| 6 | Persistent memory is the highest-yield vector — 94 percent poisoning in the autonomous configuration — so the durable record is append-only and engine-owned | implemented | decision 0029 and decision 0027 and decision 0026: a writer commits at the head its fold read with drift surfaced, an import refuses a broken chain outright, and journals never merge, so no seat writes the memory another seat grades from |

## Candidates

Nothing to plan. The entry's value is the receipt: measured numbers —
94 percent memory poisoning under autonomy, 3.2 points from prompt-level
defenses, 94 to 11 percent under architectural controls — behind the
posture decisions 0043, 0065 and 0066 already rule and behind ruled
entry 0030's finding. Its limits against Brokkr's threat model are the
age of the tested models and the absence of a coding-agent harness with
a forge credential among the three architectures; ruled entry 0004
already carries the credential case, and decision 0012 keeps secrets out
of the model's hands.
