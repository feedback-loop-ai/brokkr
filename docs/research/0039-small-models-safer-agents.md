# 0039 — Small Models, Safer Agents: Adaptive Runtime Supervision for Tool-Using LLMs

Source: https://arxiv.org/abs/2612.30197
Authors: Zhengyang Shan, Minghui Xu (School of Cyber Science and Technology, Shandong University); Yanjun Lin (School of Computer Science and Cyber Security, Nanjing Audit University); Shuo Liu, Hechuan Guo, Yue Zhang, Qin Hu (no affiliation printed for these four)
Read: 2026-12-28
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-accc4414, 2026-12-28

## Summary

Submitted 2026-12-18 (cs.AI). Autonomous agents execute multistep tasks
by writing code, calling APIs and accessing sensitive data, so the same
action can be benign in one context and violate policy in another;
static controls cannot judge semantic intent or multistep drift,
alignment remains vulnerable to adversarial inputs, and step-by-step
human review breaks automation. Argus is a framework-agnostic runtime
control plane that decouples capability from control by pairing a large
task agent with a small supervisor model inside a deterministic rule
layer, formalized as the AISAI oversight model (Aggregator, Inhibitor,
Supervisor, Actor, Interface). Host runtimes emit typed plan, action and
result events; three gates with history tracking catch multistep drift;
events matching an operator-approved allowlist clear on a fast path,
while others take a slow path where the supervisor evaluates semantic
risk before deterministic checks against hard-block categories and risk
thresholds resolve each event to Allow, Reject or Escalate. Adaptive
policy injection lets operators validate recurring safe patterns via
conflict checks and offline replay before promoting them to the fast
path. Across coding, workflow and data runtimes (AgentDojo, InjecAgent,
ToolEmu, a simulated banking environment, a data-analytics pipeline, a
workflow engine) Argus lowers violation rates below 1 percent;
ablations show each gate provides distinct coverage; continuous history
raises multistep-drift capture from 10.5 to 89.5 percent; adaptive
updates cut slow-path traffic by 35.86 percent with zero hard-block
leakage; and fine-tuning lifts a 1B supervisor's balanced accuracy from
30.09 to 74.22 percent while cutting its false-allow rate from 87.91 to
5.58. An analytical model gives the blended risk as E[R] = epsilon times
the supervised risk plus one minus epsilon times the deterministic
floor's, strictly below the supervised risk alone wherever the floor is
stronger. The enforcement kernel issues signed, expiring, scoped permits
bound to a session, tool and parameter set, rejecting forged, expired,
reused or mismatched permits with explicit error codes; keeps an
append-only audit ledger whose entries carry a payload digest and a hash
link to the predecessor, verified against host anchors (local durability
under a trusted-host assumption, not tamper-proof storage); and exposes
a fail-closed supervisor interface whose typed payload builder admits
only whitelisted fields — structurally excluding benchmark, attack and
oracle labels — where any supervisor exception yields a Reject evidence
record and the supervisor can never weaken or override a host decision.

Read at the depth of the arXiv HTML full text; the fetch truncated in
the system-design section, and the evaluation numbers are read from the
abstract.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Decouple capability from control: the steerable task model never holds the enforcement path, and a deterministic layer resolves every event | implemented | decision 0001, decision 0004: no control-plane verdict is ever produced by a model, and conditions in the pure core fail closed — the engine decides, seats only propose |
| 2 | Put a small fine-tuned supervisor model (1B, 74.22 percent balanced accuracy after tuning) in the per-action path for semantic risk the rules cannot see | declined | decision 0001, decision 0021: no model sits in Brokkr's enforcement path — semantic judgment belongs to judged offices after the fact and to the operator's model policy, never to a runtime supervisor whose verdict the engine must obey |
| 3 | Run two timescales: an operator-approved allowlist clears a fast path, and patterns earn promotion only through conflict checks and offline replay | alternative | decision 0065, decision 0021: the allowlist is compile-time data — capabilities are realm grants on classes and scopes with nothing on unless listed — and promotion follows the operator's ruling on a wager's journal evidence, never a runtime pattern miner |
| 4 | Bind each authorization to a session, tool and parameter set as a signed, expiring, single-use permit, rejecting forged, expired or reused ones with explicit codes | implemented | decision 0147, decision 0012: the approval ledger holds digest-bound, single-use approvals carrying attempt and run identity, and a secret is served bound to the effect that named it, sealed and masked in evidence |
| 5 | Keep an append-only audit ledger hash-linked to its predecessor and verified against host anchors | alternative | decision 0029, decision 0026: the journal is one append-only record whose fenced append refuses a writer with a stale fence, and every run and ending is accounted for — integrity is the store's discipline, not a per-row hash chain, and the served and database stores are trusted stores |
| 6 | Fail the supervisor closed and starve it of labels: any exception yields a Reject evidence record, and its typed input structurally excludes benchmark, attack and oracle fields | implemented | decision 0004, decision 0007: any error fails closed to the safe stop, and a seat's inputs are declared or engine-computed with everything else discarded, so a label that was not granted cannot arrive |

## Candidates

Finding 5 is a small, additive question for the operator: the journal is
the product's one record and its replay is a user-facing verb (decision
0050), yet its tamper-evidence rests on trusting the store that holds it
— SQLite on disk, PostgreSQL behind a host allowlist (decision 0137), or
the served HTTP store (decision 0156). A per-row digest and predecessor
link, verified on replay and on export, would make a truncated,
reordered or edited journal self-evident without trusting the holder, at
append-time cost only. The paper's own caveat is the honest one: it is
durability under a trusted-host assumption, not tamper-proof storage —
which is still more than an unchained row gives.

Finding 3's drift number (10.5 to 89.5 percent with continuous history)
belongs beside entry 0036's governor candidate: both read the stream a
seat already emits — checkpoints are data (decision 0055) — and both
watch for repetition across steps rather than single bad actions. One
deterministic watcher could serve both ends: livelock onset and
multistep drift.
