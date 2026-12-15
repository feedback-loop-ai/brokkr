# 0038 — Authorizing Agent Tool Calls on Clean Model State

Source: https://arxiv.org/abs/2612.15274
Authors: Xu Zheng, Shouwei Gao, Chao Shi, Zhuomin Chen, Weidong Zhu, Wenqian Dong, Mo Sha, Wei Cheng, Dongsheng Luo (no affiliation printed on the arXiv abstract page)
Read: 2026-12-15
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-aaad1528, 2026-12-15

## Summary

Submitted 2026-12-09 (cs.CR). LLM agents read third-party content and
then call tools with the user's authority, so an indirect prompt
injection in that content can turn the calls against the user. Defenses
built into agent frameworks add the framework to the trusted computing
base, and their rules force a hard choice: block valid calls after the
first untrusted read, ask the user about every call, or let a model
judge each call over text the attacker controls. The paper's observation
is that a tool call can be authorized on the model state from before the
session read any untrusted data: untrusted data may shape when the agent
acts and what it writes, while the targets of a call — an email
recipient, a file path — can be checked against the user's request
alone.

The authors build Escrow, a reference monitor in the LLM serving layer,
below untrusted agent frameworks. It tags every input token with its
source and holds each side-effecting call once the session has read
untrusted data; it runs the call when a fork of the clean pre-read state
names the same targets, and asks the user otherwise. The checks use
token-level calls serving engines already provide, so one controller
runs unchanged on stock SGLang, vLLM and llama.cpp, with optional
extensions that keep the clean state in GPU memory without deadlocks
under memory pressure and let auditors replay each release decision. On
AgentDojo and AgentDyn, including adaptive attacks, Escrow completes as
many tasks as asking the user about every call, runs no
attacker-supplied target without approval, and asks the user 15%–19%
less often; while the saved state fits in GPU memory, throughput stays
within 12% of the strongest tuned serving baseline.

Read at the depth of the arXiv abstract page; the full text was not
fetched in this run.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Track the provenance of what the model reads, and treat the session's state as suspect once it has read untrusted content | alternative | decision 0065, decision 0007: Brokkr tags at the boundary rather than the token — capabilities are off until the realm lists them, a granted result is data and never instruction, and every evaluation input is engine-computed or seat-declared, everything else dropped |
| 2 | Authorize a side-effecting call against artifacts bound before the untrusted read — the targets must be justified by the user's request alone, never by session text | alternative | decision 0147, decision 0012: an operator approval is digest-bound and single-use with exact scope matching, expiry and distinct-approver quorums, and seats reference secrets by name only while the engine masks every byte a bound value covers |
| 3 | Put the reference monitor below the agent framework, keeping the framework out of the trusted computing base | implemented | decision 0043, decision 0046, decision 0021: the hands run in an empty-root box that keeps credential and network outside whatever harness drives them, a boundary is named per site with a run whose gate stood under harness or open read unboxed on the pull request, and driver trust tiers are operator-granted and compile-refused when violated |
| 4 | Ask the human only where the clean state cannot justify the call's targets: same task completion and same attacker-target safety with 15%–19% fewer interruptions | alternative | decision 0106, decision 0092: Brokkr deliberately prefers the park — a typed cause, a held wait an operator can lift, and an environment block that parks for the operator — over any heuristic that decides which interruptions to suppress |
| 5 | Make every release decision replayable by an auditor | implemented | decision 0034, decision 0038: the seat record is a frozen contract whose violation the journal refuses at append and verification refuses afterward, and the ship anchor records the slice's per-file patch identity so what shipped is what verification passed |
| 6 | Benchmark an injection defense under adaptive attacks, not only static ones | not-planned | |

## Candidates

Finding 6. Decision 0065 opened web-search and web-fetch to named
offices and ruled results as data, and decision 0107 refused a native
web capability on a scoped gate grant — but nothing in the tree measures
whether those boundaries hold against an adaptive attacker, which is the
benchmark class this paper uses (AgentDojo and AgentDyn with adaptive
attacks, zero attacker-supplied targets run without approval). A red-team
wager against the granted-capability path — an injected page trying to
steer a researcher-class seat's result, a grant's tool list, or a
broker's ledger — would produce the evidence decision 0075's promotion
ladder expects, before wider web grants are considered. The clean-state
mechanism itself is out of reach below provider serving stacks Brokkr
does not own (decision 0016's boundary), but its principle is already
the house's shape: an effect's authority comes from operator-bound
artifacts, never from what the session read.
