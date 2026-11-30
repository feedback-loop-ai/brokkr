# 0040 — Agent Smith in Action: Internet-scale, Automated Security Analysis of MCP Tools

Source: https://arxiv.org/abs/2611.36552
Authors: Mingming Zha (Indiana University Bloomington); Ying Li, Yuan Tian (University of California, Los Angeles); XiaoFeng Wang (Nanyang Technological University)
Read: 2026-11-30
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-10107efe, 2026-11-30

## Summary

The Model Context Protocol has become the common interface through which
agents reach external tools, and it turns tool security into a
software-engineering problem rather than a code-reading one: independently
developed tools are composed at run time by a model or a user through
files, shared state, parameters and conversational context, so an
exploitable chain can arise while every tool in it looks benign on its
own. Those implicit cross-tool dependencies appear in no source-level call
graph, which is why rule-based and interprocedural analyzers do not reach
ecosystem scale.

SCAN-MCP is a tool-chain-aware analyzer for MCP servers. It combines
LLM-assisted tool-handler mapping, Tree-sitter-based static slicing,
semantic source-and-sink inference, inter-tool dependency graph
construction and deterministic structural and type checks. The division of
labour is the point: the model proposes mappings, flows and
proof-of-concept sketches, source-level and structural checks screen the
proposals, and analysts manually validate reports from the sampled servers
in an isolated sandbox. The reasoner is a vendor model — Grok-4-fast as the
primary, with Qwen3-coder and gpt-oss-120b in the pipeline — and the
analyzers it is compared against are vendor scanners, Tencent's
AI-Infra-Guard, Cisco's mcp-scanner and Semgrep.

At scale it read a corpus of 10,121 MCP servers with 90,200 discovered
tools and produced 27,123 reported findings, of which 8,422 (31.05
percent) are tool-chain reports rather than single-tool ones. On a
language- and marketplace-stratified subset of 100 of those servers,
analysts confirmed 105 of 130 single-tool reports and 19 of 20 tool-chain
reports, 124 of 150 for 82.67 percent overall precision, the highest
observed precision among the analyzers evaluated on that subset. The
control is what makes the tool-chain result a result: sink-only controls
reproduced the asserted effect in 0 of the 19 confirmed tool-chain cases
under the tested conditions, so the confirmed chains depend on the source
and the composition and not on the sink alone. The conclusion the authors
draw is that securing the MCP ecosystem requires analyzing tool
compositions, not only individual tool implementations. Accepted at ICSE
2027; 12 pages, 3 figures, 7 tables.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Let the model propose and a deterministic check screen: a proposal is data until a check admits it | implemented | decision 0071 and decision 0001: ruling 3 parses wire, file and harness data once into a type at the edge with no untyped value carried into state or back out by string key, and no model repairs, reinterprets, coerces or retries-with-guidance a malformed control-plane result — the run parks with the raw evidence and only an operator event moves it |
| 2 | The composition is the attack surface, so analyze chains across tools rather than each tool alone | alternative | decision 0065 and decision 0077; `dialects/tools/`: a realm's grant narrows the tools an office holds, the broker filters them per attempt, resolves and masks secrets and writes a ledger the engine folds, so a composition is bounded by the grant rather than analyzed for the flaws the combination creates, and no chain analysis runs over the granted set |
| 3 | Prove a finding with a control that removes the asserted cause: sink-only controls reproduced the effect in 0 of 19 | implemented | decision 0071 and decision 0066: ruling 9 requires a compiling mutation that removes the behaviour to make a new test fail, with the behaviour restored and the failing test recorded, and each optional-notice proof fails on its own removal, so a claim is tested by taking away what it says it depends on |
| 4 | Report precision on a stratified, manually validated subset rather than a raw count of findings | not-planned | |
| 5 | Keep the confirmation step human and isolated from the thing being confirmed | implemented | decision 0043 and decision 0041: the model's hands are one tool executing in an empty-root namespace holding only the worktree with the git directory's hooks and config masked, judges never fix, and the engine parks a gate that moved the head |
| 6 | Say what each side of a comparison held | implemented | decision 0065 and decision 0046: the grant is in the manifest and every comparison says what each side held, and every effect and readout says which boundary stood, with a run whose gate stood under a harness or open boundary reading unboxed on the pull request |

## Candidates

Finding 4 is the measurement this registry's own gates lack. SCAN-MCP
produced 27,123 findings and then answered the only question that makes
the number mean anything — what share of them survive a person's check —
by stratifying on language and marketplace, validating 150 and reporting
82.67 percent, with the tool-chain arm at 19 of 20 and the single-tool arm
at 105 of 130. Brokkr's gates report findings by severity, a panel joins
them (decision 0120, decision 0121) and a re-visit carries the ones that
still stand (decision 0109), and nothing ever reports what share of a
gate's findings an operator or a later run confirmed. The journal holds
both halves: the findings a seat wrote and the reforge each one produced,
with decision 0022's bound of two reforgings and decision 0047's named
closure giving a confirmed, rejected and superseded count per gate and per
position. A `brokkr` readout of finding precision per gate would be
derived once in `brokkr-view` and would tell an operator which of the
review positions is worth its cost — the same question entry 0033 asks of
effort and entry 0038 asks of a proxy.

Finding 2 is the row to read against #467 rather than against the broker.
The paper's chains run through files, shared state, parameters and
conversational context, which is what a seat inherits when a harness
starts the operator's own MCP servers beside it: the composition exists
whether or not the realm granted it. Decision 0077 is where Brokkr puts
the composition inside its own child process with a per-attempt ledger,
and until it is built the granted set is not the composed set.

Finding 3 is already the house's rule, and the paper supplies a number for
it: 0 of 19. A sink-only control is decision 0071's ruling 9 applied to a
security finding instead of a test, and it is the cheapest way to keep a
plausible story from being counted as a chain.
