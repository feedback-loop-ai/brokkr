# What works today

This page says what each harness does on `main` today: claude, codex or
dsh, plus `lanetally` (Claude Code through LaneTally's session-capture
wrapper) and `exec` (a deterministic command with no model). It states
what the code does, not what a decision intends. Where an adapter lacks a
capability, its [measured gaps](#measured-gaps) quote the reason its file
records. Where an open issue or pull request owns a fix, the
[known limitations](#known-limitations) link it. A measured gap with no
entry there, such as Codex's tool allow-list or LaneTally's boxed hands,
is the adapter's own measured record and names no owner here. The
[security model](security-model.md) says what Brokkr enforces around a
seat and what it does not.

## What each adapter declares

The adapter files under [`adapters/`](../adapters/) are the engine's own
record of each harness. The table below is those files rendered. A test
(`crates/brokkr-cli/tests/status_pages.rs`) loads them through the
engine's loader and holds this block to its rendering byte for byte, so
a change to a rendered value shows here. A field the loader grows fails
the test's compile until the matrix renders it or names it as not a
capability. A resume shape's `limitations` are dated prose notes, and
they are read in the adapter file, not here.

- **Trust**: only a `trusted` adapter may seat a model at a gate
  (decision 0021 ruling 2). An adapter that declares no tier is
  untrusted.
- **Holds a model gate**: trust and the abstract models the adapter
  names in `judges` (decision 0041 ruling 3). An `exec` seat is not a
  model. It may hold a gate when it declares hands (decision 0043
  ruling 3), and under the `harness` or `open` boundary its script then
  runs unboxed.
- **Egress**: where the adapter's material goes (decision 0036). A seat
  may bind a secret only on a route that meets the bundle's minimum,
  which defaults to `contracted`.
- **Tool allow-list**: the tool names a seat's typed `tools.allow` may
  map onto the harness's own allow-list flag. On claude that flag is
  `--allowedTools`, which pre-approves the tools it names and removes
  none, so it does not bound an unboxed seat. A name that maps to a tool
  of a [native power](#native-powers) is refused at compile, because
  only the realm grants that power (decision 0065 ruling 3). On a
  harness whose native inventory is unmeasured, a typed list is refused
  at compile (the operator's ruling R5 of 2026-09-29). Codex maps no
  tool name; its typed `tools.sandbox` names a sandbox class instead.
- **MCP flag Brokkr passes**: the options of the adapter's boxed hands
  fragment through which Brokkr passes a seat its MCP servers: the
  hands server and, beside it, each brokered capability's server. The
  cell is a configuration fact, not which harness may hold a brokered
  grant: only Claude's fragment carries a broker, and a brokered grant
  on Codex or dsh refuses at compile. Beside the fragment, the engine
  gives a Claude or LaneTally seat without hands `--strict-mcp-config`
  and an empty `--mcp-config` where its shape's isolation is measured,
  which is on Linux, and a Codex seat `--ignore-user-config --disable
  apps --disable plugins` (U9c2); dsh carries its servers in an
  engine-only home, not its argv.
- **Boxed hands**: whether the harness can put its hands in Brokkr's
  box (decision 0043). A boxed Codex seat keeps Codex's native shell,
  read-only and outside the box, so it can still read the host,
  credential files included; only its writes go through the box. A
  boxed claude seat has `workspace` and only the tool of a native power
  the realm grants it, but Claude Code runs
  outside the box and loads the operator's user-scope settings,
  `CLAUDE.md` and auto-memory, and runs their hooks, on the host
  ([security model](security-model.md#what-brokkr-does-not-enforce)).
  **Own sandbox for** is the seat classes whose
  harness sandbox stands in for the box under the `harness` boundary
  (decision 0046 ruling 4).
- **Resume shapes**: each named shape's measured status and the version
  it was measured on, the seat classes and boundaries it covers, the
  hands mode in force, and which evidence axes it records. Only
  `supported` rejoins a session. Every other shape starts cold on a
  retry and says so in the record.

<!-- adapter-matrix:start -->
| Harness | Trust | Egress | Holds a model gate | Efforts | Tool allow-list | MCP flag Brokkr passes | Boxed hands | Own sandbox for | Resume shapes |
|---|---|---|---|---|---|---|---|---|---|
| `claude` | trusted | contracted | yes: `fable`, `opus` | low, medium, high, xhigh, max | `cargo`, `codex`, `dsh`, `gh-pr-view`, `gh-run-view`, `git`, `ls`, `mkdir`, `node`, `npm`, `npx`, `rg`, `specify`, `webfetch` (refused: native `web-fetch`), `websearch` (refused: native `web-search`) | `--strict-mcp-config`, `--mcp-config` | yes | — | `boxed-workspace`: supported (2.1.336 and later releases of its major version); classes `work`; boundaries `namespace`; hands `boxed`; evidence `interface`, `restrictions`, `root`, `accounting`, `work-site`: supported (2.1.336); classes `work`; boundaries `not applicable`; hands `none`; evidence `interface`, `restrictions`, `root`, `accounting` |
| `codex` | trusted | uncontracted | yes: `astra`, `sol` | none, minimal, low, medium, high, xhigh, max | no (measured) | `-c mcp_servers.brokkr.*` | yes | gate, work | `boxed-workspace`: supported (0.166.0); classes `work`; boundaries `namespace`; hands `boxed`; evidence `interface`, `restrictions`, `root`, `accounting`, `work-site`: supported (0.166.0); classes `work`; boundaries `harness`, `not applicable`; hands `none`; evidence `interface`, `restrictions`, `root`, `accounting` |
| `dsh` | untrusted | uncontracted; `spark`: local; `spark-glm`: local | no: untrusted | low, medium, high, xhigh; none on `spark`, `spark-glm` | no (measured) | none: its hands fragment passes none | yes | — | `headless-boxed`: supported (0.2.2-rc.5); classes `work`; boundaries `namespace`; hands `boxed`; evidence `interface`, `restrictions`, `root`, `accounting`, `headless-work`: supported (0.2.2-rc.5); classes `work`; boundaries `not applicable`; hands `none`; evidence `interface`, `restrictions`, `root`, `accounting` |
| `exec` | untrusted | contracted | no: untrusted | — | no | none: no model MCP surface | yes | — | — |
| `lanetally` | untrusted | uncontracted | no: untrusted | low, medium, high, xhigh, max | no: refused while the native inventory is unmeasured | none: no hands fragment | no (measured) | — | `wrapper-work-site`: unmeasured (version unknown); classes `work`; boundaries `harness`, `open`, `not applicable`; hands `none`; evidence — |
<!-- adapter-matrix:end -->

### Measured gaps

What each adapter records about a capability it lacks, quoted from its
file.

<!-- adapter-gaps:start -->
- `codex` tool allow-list: codex-cli 0.148.0 restricts by sandbox CLASS, not by tool name: `codex exec -s|--sandbox` takes read-only|workspace-write|danger-full-access and there is no per-tool allow-list flag (no --allowedTools analogue) to map a seat's declared tools onto; --ask-for-approval exists on the interactive `codex` but not on `codex exec`
- `dsh` effort on `spark`: dsh 0.1.5-rc.1 refuses reasoningEffort at every level tried (low, none — runs task-framing-doctor-warns-when-a-088cb62b, task-framing-doctor-warns-when-a-b2b4fdc4, 2026-09-11); seats on this route pin no effort and record not applicable (decision 0035 addendum 2026-09-11)
- `dsh` effort on `spark-glm`: dsh 0.1.5-rc.1 refuses reasoningEffort on spark-glm/GLM-5.3-Flash-EXL3 (low — UNSUPPORTED_REASONING_EFFORT, measured 2026-09-16); the model entry states no reasoningEfforts so the lane materialises as non-reasoning, seats on this route pin no effort and record not applicable (decision 0035 addendum 2026-09-11)
- `dsh` tool allow-list: dsh 0.2.1-rc.2 and rc.3 (measured 2026-10-26) disable a tool only as a whole profile row through the --patch overlay, which is how this adapter's hands are served; no row narrows bash to a command (no Bash(cargo:*) analogue), so an agent's tools.allow list has nothing to map onto
- `lanetally` boxed hands: the LaneTally session-capture wrapper forwards argv to claude verbatim and positionally — --mcp-config, --tools and --strict-mcp-config all reach the child unchanged (measured 2026-09-19, task 10.8). Forwarding is not confinement: whether the boxed work shape those flags describe actually holds through the wrapper is unmeasured, and the wrapper additionally owns the per-session --settings layer and refuses any settings-source flag in the child argv. Unsupported until confinement itself is measured.
- `lanetally` resume `wrapper-work-site`: main does not perform this rejoin: a wrapper is qualified on its own wrapper, never on what it wraps; claude's captured interface says nothing about what this wrapper forwards, and support by analogy is exactly what this field refuses, so the unknown wrapper identity and forwarding stay unmeasured
<!-- adapter-gaps:end -->

The dsh hands rows were measured on 0.2.1-rc.2 and rc.3 (2026-10-26), on
0.2.2-rc.1 (2026-11-11) and rc.5 (2026-11-19), and on 0.3.0-rc.4
(2026-12-23, composed rows only; no tool list yet). The records are
[0.2.2](evidence/adapters/dsh-hands-0-2-2.md) and
[0.3.0](evidence/adapters/dsh-hands-0-3-0.md).

DSH native resume on `0.2.2-rc.5` is Linux-only. Both standings admit an
explicit `deepseek-official/deepseek-flash` pin on the built-in route.
`headless-work` also admits `dashscope/qwen4-max` with the byte-identical
measured overlay and keeps `store_read: unsupported`. Non-Linux hosts
and unlisted routes decline cold with
`resume_refusal: "restrictions-unavailable"`. Missing or unmeasured model
pins on admitted routes and unverified overlays decline with
`unverified-harness`. See the [qualification record](evidence/adapters/dsh-resume-0-2-2.md).

## Native powers

A native power is one the provider or the harness runs itself, such as
Codex's server-side web search or Claude Code's `WebSearch` and
`WebFetch`, so no box confines it. Decision 0065 ruling 4 turns each one
off in every seat the realm does not grant it. A realm grants one in
`realms.json`'s `capabilities` map (`forge.realms/v6` or later), through a tool
dialect under [`dialects/tools/`](../dialects/tools/). A grant with no
`offices` list reaches every office that asks, one with `"offices": []`
reaches none, and one with a list reaches only the offices it names
(`CapabilityGrant::reaches`, `realms.rs`). A recipe or an agent only asks, by name, under
`capabilities`. This repository's own `realms.json` grants `web-fetch` and `web-search`
only to the `researcher` office, through the Claude and DSH dialects.

The same test renders this block from the adapters' `native_capabilities`
and the shipped dialects, through the engine's own loaders. For a power
the adapter knows, a seat that does not hold it is launched with its OFF
composed into the command, boxed or not, and the
[security model](security-model.md#the-final-launch-check) says how the
launch proves it. A seat whose OFF is `unsupported` or `unmeasured` is
refused (decision 0066 ruling 1). An `unmeasured` inventory switches
nothing off and claims no denial for LaneTally or an `exec` command.
Codex's OFF was measured on cold `codex exec` (0.154.0) and resumed
`codex exec resume` (0.166.0 and 0.174.0; engine `work-site` cold+warm runs
also passed `-c web_search="disabled"` with `web_search_avail: no`). DSH's
key-only web controls were measured on dsh 0.2.1-rc.2. Claude's 2.1.336 Linux
evidence covers live tool-catalog exclusion on cold and resumed seats; ON
beside the hands tool and runtime tool-execution denial remain unmeasured.

<!-- native-powers:start -->
| Harness | Native power | Tools | Off, in every seat the realm does not grant it | On, where the realm grants it | Shipped dialect a realm grants it through | Restriction transport |
|---|---|---|---|---|---|---|
| `claude` | `web-fetch` | `WebFetch` | deny `WebFetch` in `--disallowedTools` | include `WebFetch` in `--tools`, allow `WebFetch` in `--allowedTools` | `claude-native-fetch` | unsupported |
| `claude` | `web-search` | `WebSearch` | deny `WebSearch` in `--disallowedTools` | include `WebSearch` in `--tools`, allow `WebSearch` in `--allowedTools` | `claude-native-search` | unsupported |
| `codex` | `web-search` | `web_search` | `-c web_search="disabled"` | the harness's default, with no flag | `codex-native-search` | unsupported |
| `dsh` | `web-fetch` | `web_fetch` | `tool-web config fetch: false` | `tool-web config fetch: true` | `dsh-native-fetch` | unsupported |
| `dsh` | `web-search` | `web_search` | `tool-web config search: false` | `tool-web config search: true` | `dsh-native-search` | unsupported |
| `exec` | unmeasured | — | nothing is switched off, and no denial is claimed | nothing can be granted | — | — |
| `lanetally` | unmeasured | — | nothing is switched off, and no denial is claimed | nothing can be granted | — | — |
<!-- native-powers:end -->

### Notes on native powers

<!-- native-notes:start -->
- `claude` `web-fetch` restrictions: no native transport for a restriction on Claude Code's WebFetch has been established; a WebFetch(domain:…) permission pattern was not measured as a host allowlist
- `claude` `web-fetch` evidence: claude 2.1.336 (Linux, 2026-12-08): live tool-catalog exclusion measured — WebFetch absent from system/init.tools on c-ws-01-cold/c-ws-02-rejoin (--disallowedTools) and c-box-01-cold/c-box-02-rejoin (--tools ''); bare --resume in c-restrict-control restored WebFetch/WebSearch, then --disallowedTools excluded both again. ON beside hands and runtime execution denial remain unmeasured live
- `claude` `web-search` restrictions: no native transport for a restriction on Claude Code's WebSearch has been established
- `claude` `web-search` evidence: claude 2.1.336 (Linux, 2026-12-08): live tool-catalog exclusion measured — WebSearch absent from system/init.tools on c-ws-01-cold/c-ws-02-rejoin (--disallowedTools) and c-box-01-cold/c-box-02-rejoin (--tools ''); bare --resume in c-restrict-control restored WebFetch/WebSearch, then --disallowedTools excluded both again. ON beside hands and runtime execution denial remain unmeasured live
- `codex` `web-search` restrictions: no native transport for a restriction on codex's server-side search has been established; the measurement covers only the key's "disabled" value
- `codex` `web-search` ON: codex-cli 0.154.0 cold and 0.166.0/0.174.0 cold and resumed `codex exec` have server-side web search ON with no flag: the 2026-09-21 cold probe and 2026-12-08 cold+resume controls each issued a web_search item without `-c web_search="disabled"`. No explicit ON value is declared because none was measured.
- `codex` `web-search` evidence: codex-cli 0.154.0 cold OFF/ON (.forge/tasks/controller-codex-web-search-switch-2026-09-21.json) and 0.166.0/0.174.0 (Linux, 2026-12-08): cold default ON issued 1 web_search item, resumed with `-c web_search="disabled"` issued 0, resumed without override issued 1, and engine work-site cold+warm runs with `-c web_search="disabled"` recorded web_search_avail: no
- `dsh` `web-fetch` restrictions: The fetch key switches the whole tool and carries no URL restriction.
- `dsh` `web-fetch` evidence: dsh 0.2.1-rc.2, Linux, headless profile on deepseek-official/deepseek-flash; tool catalog and tool calls measured with the shell disabled by no-shell.yml. Key-only compositions (2026-11-26), with every backend row enabled: keyoff-fetch and keyoff-search measure both OFF; keyfetch-search measures fetch ON and search OFF; keysearch-fetch measures search ON and fetch OFF. No key-only run called a tool.
- `dsh` `web-search` restrictions: The search key switches the whole tool and carries no query restriction.
- `dsh` `web-search` evidence: dsh 0.2.1-rc.2, Linux, headless profile on deepseek-official/deepseek-flash; tool catalog and tool calls measured with the shell disabled by no-shell.yml. Key-only compositions (2026-11-26), with every backend row enabled: keyoff-fetch and keyoff-search measure both OFF; keyfetch-search measures fetch ON and search OFF; keysearch-fetch measures search ON and fetch OFF. No key-only run called a tool.
- `exec` native inventory: exec runs whatever command the bundle names; the engine cannot certify what an arbitrary child program reaches on its own, so its native inventory is unmeasured. Its hands, boundary and command authority are decisions 0043 and 0046's, unchanged
- `lanetally` native inventory: the LaneTally wrapper forwards argv to claude, and forwarding is not confinement: whether Claude Code's native WebSearch and WebFetch controls hold through the wrapper, which owns its own per-session settings layer, has not been verified. Claude's declarations and evidence are not inherited; this wrapper's native inventory and controls are unmeasured on their own terms (decision 0065 slice one; owed to the controller)
<!-- native-notes:end -->

The limitations of each declaration's evidence, such as a resumed Codex
session, are dated prose in the adapter file. `brokkr doctor` prints them
beside each power the realm does not grant, and the
[provider adapters guide](guides/provider-adapters.md#native-capabilities)
explains the declaration.

## What each harness does in a run

This table is written by hand from the drivers' code in
`crates/brokkr-drivers/src/adapters.rs`. The test above holds its rows
to the adapter list, one row per adapter, and renders the claude row's
web cell from the adapter and the agent library.

<!-- harness-behaviour:start -->
| Harness | Transcript | Turns and tokens | Cost in USD | Git commits in the seat | Secrets delivered | Web search and fetch |
|---|---|---|---|---|---|---|
| `claude` | The Claude Code session under `~/.claude/projects` | Turns and input, output, cache-read and cache-write tokens per turn; reasoning tokens only in the final result | Yes, as the harness reports it | Unsigned in the box, which sets `commit.gpgsign=false`. Unboxed, the seat's `git` reads the host's own configuration, signing included | Yes, through the environment, where the route meets the egress minimum. Never to a boxed seat, which compilation refuses | Off unless the realm grants it: each of `web-fetch`, `web-search` that a seat does not hold is denied by name in its command ([native powers](#native-powers); recorded evidence scope in [notes on native powers](#notes-on-native-powers)). An agent asks for one under `capabilities`, as `researcher` (`web-fetch` wants, `web-search` wants) does. An agent that lists no tools and declares no hands, as `fast-implementer`, `fast-reviewer`, `implementer`, `intake`, `muninn`, `node-implementer`, `node-reviewer`, `position-robustness`, `position-simplicity`, `reviewer`, `triage` do, runs unboxed with no tool list, so Claude Code's other default tools and the operator's MCP servers reach it ([#467](https://github.com/feedback-loop-ai/brokkr/issues/467)) |
| `codex` | The Codex thread under `$CODEX_HOME` or `~/.codex` | Turns and input, cached-input, output and reasoning tokens per turn; no cache-write figure | No: Codex reports none, and the field stays absent | As `claude` | No at the default minimum: the adapter is `uncontracted`, so compilation refuses a binding | Off unless the realm grants `web-search`: a seat that does not hold it is launched with `-c web_search="disabled"`, boxed or not. That switch was measured on cold `codex exec` (0.154.0, Linux) and resumed `codex exec resume` (0.166.0 and 0.174.0, Linux; engine `work-site` cold+warm runs also passed it with `web_search_avail: no`; [native powers](#native-powers)) |
| `dsh` | The dsh session under the seat's own `sessions/brokkr/seat-*` root: `session.v4.jsonl` from a 0.2 core, which the reader also reads as `session.v4.jsonl.zstd`, and `session.v3.jsonl` from 0.1.5 ([decision 0086](decisions/0086-admit-dsh-session-version-four.md)) | Turns and input, output, cache-read and reasoning tokens, folded from the session file the driver tails; whether they arrive per turn on a live seat is unverified | No | The driver sets `commit.gpgsign=false` and the host's identity; commits from a dsh seat fail today | Seat `secrets` only on the `local` routes `spark` and `spark-glm` at the default minimum; route credentials declared in `adapters/dsh.json` are delivered from the run's kept store to `dsh` seats with Brokkr's sealed boxed hands alone, without the egress bar ([decision 0012](decisions/0012-sealed-secret-bindings.md)) | **Composed**: the staged patch switches native web fetch and search independently. Both are OFF without native holdings and both are granted to the `researcher` office on dsh. The shell can reach the web without a grant (decision 0126). |
| `exec` | None | None; model and effort are recorded as `not applicable` | No | Unsigned: boxed or not, the driver sets `commit.gpgsign=false` | Yes, through the environment; `{{secret:NAME}}` in a command resolves to `$NAME`, never the value. Never to a boxed seat | No model. Its inventory is unmeasured, so nothing is claimed about what its command reaches |
| `lanetally` | As `claude` | As `claude`, and the record carries `capture: lanetally` | Yes, the harness's list price | As `claude` | No at the default minimum: the adapter declares no egress, which reads `uncontracted` | Not switched off: LaneTally's native inventory is unmeasured, so no denial is composed, and whether Claude Code's controls hold through the wrapper is unmeasured |
<!-- harness-behaviour:end -->

## The DSH operator console

The console plugin in `extensions/dsh/brokkr-console/` targets DSH
`0.2.0-rc.2` and is installed by hand into a DSH profile
([guide](guides/dsh-console.md)). It opens as a tab in each conversation,
beside Chat and Trajectory, on the realm `brokkr system realms` places the
conversation's folder in, and from DSH's left panel; it follows DSH's light
or dark theme. It paints `brokkr runs`, `runs inspect`, `runs transcript`,
`system realms`, `queue list`, `runs muninn list`, `stats analytics` and
`stats graph` from their `--json`
output, the last two in a read-only Library tab that draws a recipe's state
machine with the traffic on its rules and plots a realm's recipes on the
Graph Pareto frontier, and
presses `brokkr runs operator retry` and `stop`, `brokkr resume` (under the
recipe the run's start recorded) and `brokkr runs conclude`, after re-reading
the run's head. DSH's model reads Brokkr through four read-only tools the
console registers and may suggest one command Brokkr admits, as a card the
operator carries to the run's graph and presses there. One "Asking about"
bar names the pick, the run and the realm; in a conversation's tab that
context reaches the conversation's model as a reminder before its next
turn, and in the left panel it
opens an ordinary DSH session with the question, whose model
also holds DSH's own tools under DSH's approval policy, which the console
does not narrow; "Open the spec" opens a clarify-parked run's worktree with
the Files tab and the questions as a draft. It does not
answer clarify questions itself, talk to a reviewer, dismiss findings on a
parked run, hold a parked run or start a queued run; it shows those as not
available yet, with Brokkr's reason. It does not open a named spec file,
because Brokkr does not record one, and it does not tell a quiet run from a
running one ([#568](https://github.com/feedback-loop-ai/brokkr/issues/568)).
The Library draws no escapes and benches no seat: Brokkr records neither
which check owns which kind of defect nor a seat's work order by its digest.

## Recipes that need a local route

`night-shift` and `wager-harness-dsh` run only on a host serving the
dsh `spark-glm` route. Each pins its dsh implement seat to
`spark-glm/GLM-5.3-Flash-EXL3`, the adapter's `glm-flash`, with no
effort, because the route is effortless
([#532](https://github.com/feedback-loop-ai/brokkr/issues/532)). A
host without the route, a CI runner among them, fails the implement
seat at launch.

## Known limitations

- **Parallel writers on one journal.** Parallel drivers on one journal
  corrupted it on SQLite 3.46.0 in 3 of 4 trials. Since 0.14.0, Brokkr
  bundles SQLite 3.54.1, past SQLite's WAL-reset fix in 3.51.3, and the
  parallel `brokkr run` stress harness
  (`crates/brokkr-cli/tests/parallel_journal.rs`) passed 10 of 10 trials
  (16 overlapping writers per fresh journal, 5,600 events, `PRAGMA
  integrity_check` and every chain verified). Opening a damaged journal,
  reading its runs, events or listing, or checking a salvaged copy with
  `brokkr journal verify --db`, refuses it by name; see the guide's
  [A damaged journal](guides/journal-and-verification.md#a-damaged-journal)
  ([#1000](https://github.com/feedback-loop-ai/brokkr/issues/1000)).
- **Resume is live for six shapes.** Claude Code `boxed-workspace` work
  seats rejoin on Linux with 2.1.336 or a later 2.x release, `namespace`, and
  `hands: "boxed"`; only 2.1.336 is measured.
  Built `container` (decision 0142) and unbuilt macOS `seatbelt` remain
  unmeasured and omitted from `boundaries`. The engine refuses boxed `seatbelt`
  at its entry fence. A fresh, unoffered visit that reaches the driver on an
  omitted boundary retains no root and launches cold with no offer or
  `resume_refusal`.
  Claude Code 2.1.336 exactly rejoins unboxed Linux `work-site` seats
  (`not applicable`, `hands: "none"`;
  [evidence](evidence/adapters/claude-resume-2-1-336.md),
  [#226](https://github.com/feedback-loop-ai/brokkr/issues/226)).
  The driver declines an offered kept root and launches cold with
  `resume_refusal: "restrictions-unavailable"` on an omitted boundary or when a
  restriction prerequisite is missing, such as the MCP isolation row on a
  supported `namespace` standing.
  Codex's `work-site` (harness and inline work seats) and `boxed-workspace`
  (boxed `namespace` work seats) shapes rejoin their session on a retry on
  codex-cli 0.166.0 (Linux), and, under the example
  [`agy` adapter](examples/adapters/agy.json), both an unboxed Antigravity CLI
  work seat with no hands (`stream-work-site`) and a boxed Antigravity CLI work
  seat (`stream-work-site-boxed`) rejoin the conversation they kept, on Linux
  and on agy 1.5.20, the boxed one on a later 1.x release too
  ([#1227](https://github.com/feedback-loop-ai/brokkr/issues/1227),
  [#1492](https://github.com/feedback-loop-ai/brokkr/issues/1492)). The
  dsh and LaneTally shapes are unmeasured, so their retries start cold,
  and `exec` has no session.
- **dsh seats cannot commit**
  ([#282](https://github.com/feedback-loop-ai/brokkr/issues/282)).
- **dsh per-turn telemetry is unverified**
  ([#281](https://github.com/feedback-loop-ai/brokkr/issues/281)).
- **dsh's shell can still reach the web without a grant.** On Linux,
  `adapters/dsh.json` declares `web-fetch` and `web-search` from dsh
  0.2.1-rc.2 and switches both OFF unless the realm grants them
  (decision 0126, [#1329](https://github.com/feedback-loop-ai/brokkr/issues/1329)),
  while an unboxed dsh seat's shell still has network access and dsh
  0.1.5, macOS and gate grants remain unmeasured
  ([#462](https://github.com/feedback-loop-ai/brokkr/issues/462),
  [#1052](https://github.com/feedback-loop-ai/brokkr/issues/1052)).
- **Seats inherit the operator's harness configuration.** Brokkr
  switches off only the native powers it names. A claude seat whose
  agent lists no tools and declares no hands, such as the `triage`
  gate, keeps Claude Code's other default tools under the operator's
  own permission settings, and every claude seat loads the operator's
  settings, `CLAUDE.md` and hooks. On Linux the engine shuts the
  operator's MCP servers out of the launches it seals for claude,
  codex or dsh, and for LaneTally, by the options and the engine-only
  dsh home the [MCP flag legend](#what-each-adapter-declares) names;
  on macOS, where
  no shape is measured, an unboxed claude seat still starts every MCP
  server in the operator's user-scope configuration, with its
  credentials
  ([#467](https://github.com/feedback-loop-ai/brokkr/issues/467)).
- **Seats can receive cross-session messages.** On a host that runs
  other interactive Claude Code sessions, a claude seat is reachable by
  their cross-session messages, an input channel outside the journal
  ([#505](https://github.com/feedback-loop-ai/brokkr/issues/505)).
- **A boxed exec attempt can still park `indeterminate`, rarely.** A
  single-shot exec box writes its overlays to RAM, so its init no longer
  outlives the kill syncing an upper layer on disk, the cause of 6 of
  the 7 parks in 40 stressed runs. One run in 40 still parked because its
  driver was not reaped after the kill. Retry it
  ([#504](https://github.com/feedback-loop-ai/brokkr/issues/504)).
- **A dead hands server's scratch tree waits for the next run.** The
  start of every run, resume and rerun removes each `brokkr-hands-*` tree
  under the temporary directory whose recorded owner is dead and whose
  lock no process holds, and names it on stderr. It keeps a locked tree,
  and keeps and names a tree whose lock cannot be probed. Until 0.13.0 it
  also removes a lockless tree left by a server from before the lock,
  even one a live server in another pid namespace still uses
  ([#415](https://github.com/feedback-loop-ai/brokkr/issues/415)).
- **The docs-only preflight tier cannot be reached**
  ([#286](https://github.com/feedback-loop-ai/brokkr/issues/286),
  [#287](https://github.com/feedback-loop-ai/brokkr/issues/287)).
- **macOS has no box of Brokkr's.** `namespace` needs bubblewrap, which
  is Linux-only (0.11 or newer for a seat that binds an overlay, as the
  shipped recipes' cache binds do; `doctor` warns on an older one),
  and `seatbelt` is not built, so a macOS realm runs under
  `harness` and its exec scripts run unboxed
  ([#253](https://github.com/feedback-loop-ai/brokkr/issues/253),
  [#269](https://github.com/feedback-loop-ai/brokkr/issues/269)).
