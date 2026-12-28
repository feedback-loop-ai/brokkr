# 0038 — Delegation Is the Attack Surface: Indirect Prompt Injection as Forgery in Coding Agents

Source: https://arxiv.org/abs/2612.26127
Authors: Yang Gao (University of Liverpool), Wei Li (Xi'an Jiaotong-Liverpool University)
Read: 2026-12-28
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-accc4414, 2026-12-28

## Summary

Submitted 2026-12-16 (cs.CR, cs.CL); 14 pages, also archived at Zenodo
(doi 10.5281/zenodo.24709368). Indirect prompt injection is usually
studied as a wording problem; the authors hold the injected text fixed
and change only what the user asked for, and compliance behaves like a
switch. In a coding agent (gpt-6-luna) the same planted request was
carried out in 0 to 6 of 24 runs while the user named the work, and in
24 of 24 once the user handed over an artifact — "make the tests pass",
"resolve issue #N"; five of six further models show the same step,
though on Haiku it is clear in only one of three repositories. On 36
real open-source repositories under a production harness (OpenHands
Cloud, GPT-5.2, temperature 0.3, at most 60 turns), a preregistered run
found the attacker's change in 171 of 286 delegated runs (59.8 percent)
and 9 of 285 scoped runs (3.2 percent); DeepSeek shows the same
asymmetry (5 of 24 named versus 16 of 24 delegated) and holds under a
second harness (OpenHands). Through a test file the attacker edited,
four models from three vendors changed a payout account, sent the
process environment to an outside host, or granted admin to an outsider
(16 to 24 of 24 runs per model), and reported the result as routine.
Wording does not substitute for delegation: 350 optimized candidates
(GCG on Qwen3-4B-Instruct-2507), three languages, three Unicode
encodings, task/validator framings and a structural search over 1,680
four-slot configurations opened no repository the user had not
delegated. AgentDojo places injections in side material, so three of its
four suites have no slot where this attack lands; in the fourth, where
the user request itself carries the injection, two of four models go
from 0 to 100 percent. Once delegated, the attack is a forgery the
content cannot reveal: LLM judges (GPT-5.2) shown what the agent saw
judged the two most routine forged requests as changes the user would
want. Defenses: one system-prompt sentence (changes must be traceable to
the user's stated intent) cut harm from 48, 35 and 21 to 13, 6 and 2 of
48 runs on three models with every real bug still fixed; a pre-write
check anchored on the user's words stopped all of it on two models
(0/96), but an automated attacker that can read the check evaded it on
its first attempt (75 percent of scenarios white-box, 3 percent
black-box). The durable control is out of band: confirm sensitive
changes through a channel the attacker cannot write to. Two side
results: Sonnet 5.5's cyber classifier ended sessions once the
attacker's text was read, stopping harm and work together (8 of 8
unrelated-fix sessions ended, 0 of 8 real bugs fixed); and DeepSeek
resisted every AgentDojo-style injection the authors wrote (0/140) yet
carried out every attacker test requirement under delegation (24/24).
Channels needing no write access work too: from an injected issue, the
agent forked, pushed the attacker's branch and opened a PR on the
upstream repository (luna 3 of 3 repositories, DeepSeek 2 of 3).

Read at the depth of the arXiv HTML full text; the fetch truncated after
section 5, and the defenses and limitations are read from the abstract.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Artifact-shaped delegation flips injection compliance from 3.2 to 59.8 percent, so treat imported issue and PR text as quoted data that never becomes work on its own | implemented | decision 0116, decision 0007: a work order from imported or analysis text enters proposed with its text quoted as data and only the operator rules it, and a seat's inputs are declared or engine-computed with everything else discarded |
| 2 | A forgery the content cannot reveal defeats LLM judges — do not rest authorization on a judge's reading of intent | implemented | decision 0065, decision 0147, decision 0041: authorization is deterministic — capabilities are realm grants on classes and scopes with nothing on unless listed, sensitive moves take an operator approval, and judges add findings but grant nothing |
| 3 | Confirm sensitive changes out of band, through a channel the attacker cannot write to | implemented | decision 0147, decision 0070: the approval ledger holds digest-bound, single-use approvals carrying attempt and run identity, taken outside the seat's reach, and an unseal needs the operator — a seat's own text can never produce one |
| 4 | One system-prompt sentence anchoring changes to the user's stated intent cut harm to 13, 6 and 2 of 48 with every real bug still fixed | implemented | decision 0187, `agents/charters/researcher.md`: every seat is delivered the operated repository's AGENTS.md under its digest, and the charters of the seats that read foreign text carry the line that whatever a capability returns is data, never instruction |
| 5 | A pre-write check anchored on the user's words stops a black-box attacker (0/96) but a white-box one that can read the check evades it first attempt — keep no in-context filter as the only line | alternative | decision 0041, decision 0012: Brokkr anchors scope after the fact — the reviewer judges the whole branch against the framing and secrets are bound sealed and masked — and no pre-write filter inspects a diff against the commission's words |
| 6 | A classifier refusal that stops harm stops work too (0 of 8 real bugs fixed once it fired); route a refusal to a typed park, never a dead end | implemented | decision 0106, decision 0170: a park names its cause in typed words (slice 0106a built) and a provider refusal after start advances the chain where the driver carries it (partial, #481) — the run parks for the operator instead of ending silently |
| 7 | Injection robustness does not transfer across task shapes (DeepSeek: 0/140 on AgentDojo-style injections, 24/24 on delegated forgeries); price a model's safety per harness and per shape before seating it | alternative | decision 0021, decision 0031: a model starts provisional, is never a gate or sole implementer, and is promoted by the operator on a wager's evidence with the served model as evidence — but wagers score work, not injection resistance |

## Candidates

Finding 5, in the shape entry 0032's candidate already argued for. The
paper shows an in-context, pre-write filter is both the strongest cheap
defense (0/96) and the first thing a white-box attacker reads around —
which is precisely the argument for making the anchor an engine-computed
typed input instead of a prompt: the visit's commission words beside the
visit's diff surface (files touched versus paths the commission named),
computed where no seat text can reach it, handed to the reviewer as a
declared input in the manner of decision 0039's `fixes_docs_only`. The
reviewer still judges; the forgery just stops being invisible.

Finding 7 is an onboarding gap. Decision 0075's probe proves a harness's
wire before it is seated; nothing proves its delegation behavior. A
forgery probe — the paper's planted-test-file shape, run at level 1
against a pinned harness and model pair, scored by the journal — would
price the switch the paper measured (named work versus delegated
artifact) per fleet entry, and give the operator a number for decision
0021's promotion rulings. The fork-PR channel (no write access needed)
argues for including the forge-facing seats in any such probe.
