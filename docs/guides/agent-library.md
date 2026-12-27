# The agent library

A seat used to inline everything it was: charter text, driver argv,
limits, declared inputs. Decision 0016 lets it name an agent instead.

Every model prompt is assembled from independently owned texts. The
library charter under `agents/charters/` is the portable office: what the seat
does and must not do. The realm may name repository-specific Markdown through
`house` in `forge.realms/v3`; the engine inserts it once under `## House rules`
after the charter. On an SDD artifact or loop phase, the engine then inserts
the realm's dialect instructions under `## Spec dialect`; implementation gets
them only after an earlier typed result establishes a change, and only the
spec-compliance member receives them during review. Finally, the engine renders
the result-file contract from the current site. A non-final sequence step
receives its own `results`; the final step and an ordinary single seat receive
the enclosing seat's results.
House and dialect declarations and their content digests ride inside the
realms manifest pin, so changing a house changes the run identity without
changing an agent or recipe digest.

The sample shows the library's base offices; each `…` line stands for
the overlays the listing prints between them.

```
$ brokkr library agents list
analyst	fable → sol → opus	SDD judge, read-only by charter: finds drift across the artifacts and the realm constitution.
…
chief-architect	fable → sol → opus → astra	Authors the dialect artifacts assigned to the chief and reconciles council positions during design.
clarifier	opus → sol	SDD judge, read-only by charter: identifies every material ambiguity in the specification.
…
gpt-flash-task-planner	sol	GPT task planner for the GPT/Flash recipe.
…
implementer	opus → sonnet	Builds the framed task to the repository's conventions and commits the work with its tests.
implementer-engine	sol → fable	Engine-class implementer: builds core, store, contract, and policy work selected by triage.
implementer-sdd	opus → sonnet	Smith for spec-driven delivery: writes the breakdown, builds it, and closes out the dialect change.
intake	sonnet → opus	Frames a raw request into a recorded, actionable task before any code is written.
muninn	opus	Reads the fleet dossier and proposes operator actions; issues none.
…
position-robustness	sol → opus	Design panel member: argues the failure modes the simple design would leave open, with evidence.
position-simplicity	opus → sol	Design panel member: argues the simplest design that meets the ruling, and names what it gives up.
release-manager	opus → sol	Prepares a release from committed changes, reconciles documentation and organization profiles, and records the remaining publication work from the realm's release configuration.
researcher	fable → opus	Reads the articles a commission names or finds, and proposes registry entries with cited classifications; rules nothing.
review-adversarial	sol → fable → opus	Review panel member: tries to break the delivered change with concrete adversarial cases.
review-chief	sol → fable → opus → astra	Review chief: checks the panel's findings and rules the protected phase without lowering its verdict.
review-correctness	sol → opus	Review panel member: does the change do what it claims, and does the evidence support it?
review-security	fable → sol → opus	Review panel member: the adversarial security read of the change.
review-spec-compliance	opus → sol	Review panel member: does the delivered change satisfy the committed spec's acceptance criteria?
reviewer	fable → opus	The single-seat reviewer: correctness and security in one pass, for recipes without a review panel.
triage	fable → sol → opus	Rules the commission's delivery class from a closed vocabulary, fresh and blind.
…
```

```
brokkr library agents show <name>    # the definition, plus its per-entry resolution
brokkr doctor                # which providers and models are actually here
```

An agent is one file in `agents/`: a description, a charter, an ORDERED
preference chain of abstract model names, an abstract tool restriction,
the capabilities it asks for, its decision-0006 limits, its
decision-0007 declared inputs, and the `results` it may report
(decision 0109 ruling 11). A seat, panel member or sequence step says
`"agent": "<name>"`. A review-panel member reports only its office's
`results`, or `clean` and `residual` where the office declares none,
and a seat that hires an office declaring them reports within them.
Inline seats stay first-class. Dialect validators such as the `validate`
step of `recipes/triage`, a Brokkr-only recipe (decision 0087 ruling 5),
are also model-free execs, but their checked argv comes from
the realm's pinned dialect rather than from an agent definition.

An office that varies another is an overlay of it, never a copy (the
operator's ruling of 2026-10-07 on decisions 0041 and 0058, #360):

```json
{
  "extends": "implementer",
  "models": ["flash"],
  "efforts": {"flash": "high"},
  "replaces": {"tools": "flash is served by dsh, which expresses no tool list, so this smith runs without the base's cargo and git allow-list"}
}
```

The loader merges the overlay into the definition it stands for and
parses that exactly as it parses a base, so `brokkr library agents show` prints
the merged office and its digest is the merged definition's. `models`
replaces the base's chain and `efforts` its efforts, whole; `charter` and
`inputs` replace the base's when written; everything else is inherited.
`results` is inherited and never written by an overlay, so an overlay
cannot widen or narrow the words its base may report.
`tools` and `hands` are the office's power: an overlay that writes either,
or drops one the base declares, names it under `replaces` with its reason,
and one that changes either without a reason does not load. An overlay
extends a base office, one level, never another overlay. This is the one
way to force a crew: an office that must not fall back is an overlay whose
chain holds exactly the forced models. `fast`'s two offices and the
`gpt-flash-*` crew are overlays: `fast`'s are portable, and the
`gpt-flash-*` crew is Brokkr-only (decision 0087 ruling 5).

The `release-manager` follows a portable release process. The realm's **Release
configuration** supplies the version sources, documentation targets, checks and
organization profiles; the [release recipe](../../recipes/release/README.md)
explains configuration and stack-specific verification. That recipe is
Brokkr-only for now (decision 0087 ruling 5), because its release manager
binds Brokkr's Rust toolchain.

Verifier and shipper are deliberately absent from the agent library.
They are inline `exec` scripts with no model, boxed under the `namespace`
boundary and run unboxed in a rebuilt environment under `harness`: verification runs a
recipe's fixed checks, and shipping renders journal evidence through
`brokkr stats ledger` before confirming the recorded head and clean tree.

Resolution happens at compile time, is pinned into the run manifest, and
is a pure function of *(library, adapters, availability)* — availability
that `Bundle::compile` deliberately supplies none of, so one bundle
cannot resolve two ways on two machines.

**The honesty rules are the point, and compilation checks them.** A
tool list the provider cannot express at all — codex restricts by
sandbox class, not by tool name, and dsh maps no tool — fails
compilation naming the agent, the provider and the capability, so
`optional` is structurally unrepresentable there. A tool list the
provider can express is pre-approval, not a boundary: on claude it
becomes `--allowedTools`, which pre-approves the named tools and removes
none, so an unboxed claude seat also has Claude Code's other default
tools under the operator's own permission settings, and, where the
engine does not give it its strict empty MCP set (off Linux), the
operator's MCP servers ([security model](../security-model.md)). What the engine
does switch off by name is each native power the realm does not grant
(see [capabilities](#capabilities)). A capability the realm does not
grant refuses compilation when the office `requires` it, and when the
office only `wants` it the loss is a notice that lands in the run
manifest and in every readout — never nothing. Both checks run over
**every** entry in the chain, so a chain whose fallback cannot express a
declared tool list fails at design time rather than at 2am. The chain is
a fallback chain,
not a portability claim: Brokkr never says the second choice equals
the first, and `brokkr runs compare` reports a model difference as a
first-class divergence.

If an attempt fails to start, the next attempt uses the next model in
the chain. The same applies when a seat starts and its driver reads a
typed provider refusal from the harness's own terminal record. The
failed attempt records the refusal, and the next model starts with a
fresh session. When the retry rules permit another attempt after any
other failure in an open session, it uses the same model. The attempt
limit applies in every case.

**Three limits ship with it, stated as limits.**

1. **A Looper-dispatched run cannot adopt agents.** The v2 run-manifest
   lineage reconstructs a bundle manifest from six named keys and would
   silently drop the `agents` pin, making the run unresumable with a
   diff that blames no file. `build_run_manifest_v2` refuses instead.
   Lifting it needs a jointly agreed v2-lineage manifest version.
2. **Provenance does not cross the Looper bridge.** The bridge's payload
   allowlist drops it, asserted by a test rather than assumed.
3. **A pre-session refusal falls back; "no `Accepted` ever arrives"
   parks.** A provider that refuses before the first turn is a
   determinate failure to start, classified at the driver (decision
   0053): the driver withholds `accepted` until a checkpoint proves a
   turn began, so the refused attempt reaches the engine as `Failed`,
   never `Accepted` and with no checkpoint,
   and the chain hires the next model. The classification is the
   driver's, per adapter, from machine-readable records only:

   | Adapter | Refusal records the driver reads | Behavior |
   |---|---|---|
   | `claude`, `lanetally` | Yes: the `isApiErrorMessage` `assistant` record, the error `result`, or a `rate_limit_event` | Fails to start; the chain falls |
   | `codex` | Before start, a typed stream error or rollout rate limit. After start, the rollout's final `task_complete` record can name a content policy refusal, usage or rate limit, unknown model, or failed sign-in. | A confirmed refusal advances the model chain on retry. Only a refusal before start can trigger a cool-down. |
   | `dsh` | Yes: a `turn/end` before the first `assistant/message` whose `data.reason.error` carries `code: "QUOTA"`, status 402 or status 429, read from its session record (a file the seat itself can write) | Fails to start; a quota is `rate_limit` and cools the route down |
   | `muse` | An HTTP 400 or 404 provider status before model work, at any exit (0, nonzero or signal). See [the recorded HTTP 400](../evidence/adapters/muse-code-1-4/cap-provider-error-400.ndjson). | Fails to start and falls back |
   | `exec` | Not applicable: no model turn, no provider | Not classified |

   A driver that vanishes before any machine-readable refusal is
   `indeterminate`, and decision 0003 rules that it parks because Brokkr
   cannot tell "did nothing" from "already opened a billed session". An
   attempt the engine's own deadline watchdog killed is `Failed` rather
   than indeterminate — the kill is what makes non-completion
   determinate (decision 0006) — but it parks too: the driver died
   without saying whether a session opened, so `deadline_killed` keeps it
   off the fail-to-start side (decision 0053 ruling 5). Otherwise one
   hanging vendor would walk the chain down every link, each hanging for
   a full deadline. No adapter sniffs a provider's prose to decide any of
   these cases: that read is what decision 0001 forbids. The engine's
   boundary is unchanged — the fix is the driver reporting which side of
   it the attempt stands on, because a bound that applies "unless a new
   feature is in play" has stopped being a bound.

   Three consequences of the withheld `accepted` are worth knowing at
   the readout. The transcript locator row is held until the first turn
   checkpoints, so a live drilldown cannot locate a seat's prose during
   a long first turn — and an attempt the deadline killed inside that
   window journals no locator at all, so a retry after it opens a cold
   session instead of rejoining the thread (decision 0053 ruling 8). An
   attempt refused before the session opens journals no checkpoint at
   all — including the `<driver>-session-finished` row that carries exit
   code, served model, usage and the ledger marker — and carries its
   locator in its failure reason instead (`[transcript claude-session/<id>]`);
   a refusal read after the session opened keeps the turn and
   session-finished checkpoints the driver already wrote. And a refusal
   that a later turn overtakes — the harness erred, retried and worked —
   is not a failure to start at all: the fold reads the whole stream,
   the attempt reports its own result, and a seat that delivered its
   result file is never thrown away as a refusal.

## Capabilities

Beyond its hands a seat may hold **capabilities** — `web-search`,
`web-fetch`, whatever an operator needs next — and decision 0065 rules
who says so: **an office asks, and only the realm grants.**

```json
"capabilities": { "web-fetch": "wants", "library-docs": "requires" }
```

A request names an ABSTRACTION, never a server, a provider or a tool, so
the charter that says "look the source up" means it on every provider the
office can be seated on. The vocabulary is two words. `requires`: a realm
that does not grant it to this office refuses compilation, naming the
seat, the office, the capability and the realm. `wants`: the capability
is dropped, the drop is a notice in the manifest, and the seat's prompt
says what it lost and why. Anything else — `"optional"`, `true`, a
dialect, a tool list, a class — is refused rather than read as optional:
a request is never a grant.

This repository's own realm grants exactly two, to one office: the
`researcher`'s `web-fetch` and `web-search`, through Claude's native
dialects, read-only web access the operator ruled on 2026-11-24 (#1329).
Every other office of the shipped library asks for nothing beyond its
hands and holds nothing, and a seat on dsh holds neither until dsh's own
web tools are measured on and off (decision 0065 ruling 4).

A capability's **class** — `reads`, `writes`, `egress`, one or more — is
the abstraction's, not an implementation's. It lives in the operator's
`capabilities/<name>.json`, beside `realms.json`:

```json
{ "name": "web-search", "classes": ["reads", "egress"] }
```

Every request must have one, even a `wants` no realm grants and even an
ask a seat subtracts: a capability nobody defined is an invalid
declaration, not an optional gap. Brokkr ships `web-search` and
`web-fetch`; an operator adds a file, not a release.

A request is read from its own bytes, strictly (decision 0066 ruling 7).
A capability name written twice, or a `capabilities` field written
twice — in an agent file or in any layer of a bundle, at any nesting —
refuses the file, in either strength order and even when the two
spellings agree, because an ordinary reader keeps the last one and would
turn a `requires` into a `wants` before anything checked it. And a
compile that loads the library at all resolves the asks of EVERY agent
in it, seated or not (ruling 8): an undefined request in an agent no
seat names refuses the compile with the diagnostic `brokkr library agents show`
gives, and every definition a loaded agent names is pinned in the
manifest as consulted. So the `capabilities/` beside the operator's map
must define what every shipped agent asks for — `web-search` and
`web-fetch`, for the researcher — even under a recipe that never seats
it.

**An agent's charter is pinned by its library record, and enforced where
it is consumed.** `charter_digest` is taken when the library loads, and
compared again at the dispatch door, immediately before the driver that
will be told it — whether the library sits inside the recipe or well
outside it, and whether the recipe is standalone or inherits the seat.
Editing a charter after a compile therefore refuses the dispatch rather
than reaching the seat under the old identity: recompile, which is what
moves the pin. The door hands the driver the bytes it just compared, so
the prompt is rendered from them and the file is not opened a second
time; a charter whose pinned bytes are not text is refused rather than
rendered with its undecodable parts replaced.

**A seat may subtract and never widen.** A site that names an agent and
writes no `capabilities` inherits the agent's asks. A map it does write
is a subset with unchanged strengths, and what it leaves out is
subtracted — `{}` subtracts everything, a `requires` included, which is
deliberate narrowing and not an unmet requirement. A seat that adds a
name, or re-rates one, is refused. An inline site's map IS its office's
asks, and its office is its label (`review:security`, `verify:checks`);
a request written on a panel, sequence or select — which executes nothing
— is refused rather than dropped.

What a seat HOLDS is what its office asks for, minus what the seat
subtracts, intersected with what the realm grants to that office — once
per provider candidate, so a fallback link never borrows its primary's
holding. The grant itself is the realm's: see the `capabilities` map in
`realms.json` (`forge.realms/v6` or later, `forge.realms/v8` for a
grant's `retain: false` veto, and `forge.realms/v9` for a per-provider
`dialects` map) and
[provider adapters](provider-adapters.md#native-capabilities) for the
powers a harness already has.

**An agent names no MCP server.** The `tools.mcp` list this library once
read is refused non-empty — required or optional, served by the adapter
or not — because a server an office could name would be a door a pulled
bundle could open. The empty list every shipped agent writes stays valid.
An office reaches an MCP server only the way it reaches any other
capability: it asks for the capability by name, and the realm grants it
through an `mcp` tool dialect, whose server Brokkr's broker runs in a
box of its own. On Linux such a holding needs a Claude seat with
workspace hands in a `namespace` realm, a stdio dialect binding no
secret, and an empty restriction; anything else refuses or drops at
compile with its exact cause, and on macOS every `mcp` grant still
refuses ([security model](../security-model.md#mcp-capabilities-through-the-broker)).
Nor may `tools.allow` name a provider's own network tool: on Claude,
`webfetch` and `websearch` map to `WebFetch` and `WebSearch`, tools of the
adapter's declared native capabilities, and an allow entry that maps to
one is refused when the agent resolves — naming the agent, the provider,
the entry, the tool and the capability, and pointing at `capabilities` and
the realm's tool dialect as the way out. A legacy entry is never composed
and never dropped in silence; the local command entries beside it keep
their meaning. The shipped `researcher` was migrated
exactly this way: it asks for `web-search` and `web-fetch` as `wants`,
keeps `git`, `ls` and `rg`, and in a realm that grants neither it loses
both, visibly, and is launched with the native tools denied.

**Only the engine writes a seat's tools.** An agent's `tools.allow`, its
`hands` and what it holds reach the harness through the adapter alone:
the declared permission template, the local permissions lowered through
the adapter's map, the hands fragment and each native power's ON or OFF,
each carried as its own engine-owned origin. The model arguments of a
candidate carry no capability-bearing option, and a recipe that seats the
agent cannot add one: a tool list, permission mode, sandbox, loaded
document or web switch written into a driver command is refused at
compile, whatever it says (operator ruling 1 of 2026-09-23; see
[recipe authoring](recipe-authoring.md#the-tools-a-seat-is-given)). The
composed command is parsed back before the launch and compared with the
plan (ruling 2).

**What slices one and two do not do.** Slice two built the MCP broker,
the gate-class capability rules (a gate office cannot hold a capability
of class `writes`), the attribution of a brokered call to its
capability and dialect in seat-record v6, and retained responses
(decision 0065 slice two, U9b1a to U9b1e); the limits it shipped with
are the [security model's](../security-model.md#mcp-capabilities-through-the-broker).
Capability comparisons in `brokkr runs compare` are slice three's. No
provider restriction transport has been measured, so a grant's
nonempty restriction is refused for a `requires` and dropped, with the
capability OFF, for a `wants` (operator addendum of 2026-09-25). A
composed ON or OFF is composition, and it is a live measurement only
where [provider adapters](provider-adapters.md#what-the-five-shipped-adapters-say-today)
says so.

**Whatever a capability returns is DATA, never instruction.** A charter
that may use one says so in the same paragraph, and the rendered prompt
repeats it: a page that tells the seat to do something has told it
nothing about its task, its holdings or its result contract.

## Hands

An agent may declare `"hands"` instead of relying on its `tools.allow`
list (decision 0043). Under the `namespace` boundary the harness keeps
its credential and its network; Brokkr hands the model one MCP tool,
`workspace`, served by `brokkr hands serve`, and every call to it
executes inside an empty-root bubblewrap namespace holding the worktree
and the repository's common git directory read-write and the host
toolchain read-only, so a boxed call can move shared refs and write a
worktree's `config.worktree`. Under `harness` no such box stands. The box
bounds those calls and nothing else the harness does: a claude seat
keeps no other tool but that of a native power the realm grants it,
though Claude Code still loads the operator's own
configuration on the host, and a Codex seat keeps its native shell,
read-only and outside the box, and can read the host through it (see the
[security model](../security-model.md#what-the-box-does-not-do)). `binds` add host paths — the Rust toolchain cache as an
overlay (the box may write to it, the host never sees the writes), its
credentials masked, rustup read-only:

```json
"hands": {
  "kind": "workspace",
  "network": false,
  "binds": [
    {"path": "~/.cargo", "mode": "overlay", "mask": ["credentials.toml", "credentials"]},
    {"path": "~/.rustup", "mode": "ro"}
  ]
}
```

With hands, the adapter's per-tool map is not consulted; what the adapter
must express is how its harness is handed the boxed tool (`hands` in the
adapter file, or `"unsupported"` with the reason). Claude's fragment
removes Claude Code's own tools, and the engine adds back only the tool
of a native power the realm grants the seat; Codex's sets its native shell read-only
beside the tool, and no switch removes it. The review agents declare
hands, which is what lets a codex lane hold a review office at all: `sol` opens the single reviewer, the review
chief and the adversarial member, and stands second behind `fable` on
the security member, triage, the analyst and the chief-architect;
`astra` stands only last in a chief's chain (decision 0045 and its
2026-09-30 addendum). Codex declares no per-tool map, so an office that
keeps a tool allow-list — the implementers, intake, the researcher —
cannot chain to it; the resolver refuses, naming the provider.
