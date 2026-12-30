# Recipe authoring — bundles, policy tables, and composition

A **recipe** is a delivery strategy written as data: a `bundle.json`
naming seats, a policy table naming phases and rules, and a `roles/`
directory of charters and, where a deterministic office needs one, a
script. The engine compiles it into
one flat pinned object identified by a content digest, and runs that.

This guide is the anatomy. It assumes you have read
[quickstart.md](quickstart.md) and have a scaffold from `brokkr init` in
front of you, in your repository's `.brokkr/` folder.

- [The three files](#the-three-files)
- [`bundle.json` anatomy](#bundlejson-anatomy)
- [Seat bodies: single, panel, sequence, select](#seat-bodies-single-panel-sequence-select)
- [Composition: `extends` and `override`](#composition-extends-and-override)
- [Adding a phase or a seat](#adding-a-phase-or-a-seat)
- [Digest identity](#digest-identity)
- [The policy table](#the-policy-table)
- [The condition vocabulary](#the-condition-vocabulary)
- [The reforging ladder](#the-reforging-ladder)
- [Delivery-topology economics](#delivery-topology-economics)
- [Compile it](#compile-it)

## Recipes and composition

A recipe is a delivery strategy as reviewable data, identified by
content digest. The library is a directory of them. The sample elides
each recipe's digest with `…`: a digest moves with every recipe, agent
or adapter edit, and the witness tests are where digests are pinned.

```
$ brokkr library recipes list
brokkr-fast	…	6 phases	implement, review, ship, verify	medium	Brokkr's own fast: fast's table and scripts, with its two model seats hiring Brokkr's offices (decision 0087 ruling 4).	project	recipes/brokkr-fast
commission	…	12 phases	analyze[check>judge], clarify[check>judge], design[positions>chief>validate], implement{chore=brokkr-implementer;design=implementer-sdd;engine=implementer-engine;feature=brokkr-implementer}, review{chore=review-correctness+review-security+review-spec-compliance;design=positions>chief;engine=positions>chief;feature=review-correctness+review-security+review-spec-compliance}, ship, specify[author>validate], tasks[author>validate], triage, verify[checks>dialect-verify]	variable	Specify every commission, approve the committed change before implementation, and review against the specification.	project	recipes/commission
fast	…	6 phases	implement, review, ship, verify	medium	Default Rust delivery from implementation through verification, review, and ship.	project	recipes/fast
gpt-flash	…	12 phases	analyze[check>judge], clarify[check>judge], design[positions>chief>validate], implement{chore=gpt-flash-implementer;design=gpt-flash-implementer-sdd;engine=gpt-flash-implementer-engine;feature=gpt-flash-implementer}, review{chore=positions>chief;design=positions>chief;engine=positions>chief;feature=positions>chief}, ship, specify[author>validate], tasks[author>validate], triage, verify[checks>dialect-verify]	variable	GPT Sol plans, DeepSeek Flash 4.1 implements, and Sol rules final review with Astra as its last fallback.	project	recipes/gpt-flash
landing	…	7 phases	classify, implement, review, ship, verify	low	A branch authored by hand is classified, verified when it is code, judged, remediated on findings and shipped by a run that vouches for it: fast entered at a classify gate, the road for shop work instead of the by-hand label.	project	recipes/landing
night-shift	…	12 phases	analyze[check>judge], clarify[check>judge], design[positions>chief>validate], implement, review{chore=brokkr-reviewer;design=positions>chief;engine=positions>chief;feature=review-correctness+review-security}, ship, specify[author>validate], tasks[author>validate], triage, verify[checks>dialect-verify]	medium-high	Unattended triage routing that parks on the first unusual result and uses the dsh implementation lane.	project	recipes/night-shift
node	…	6 phases	implement, review, ship, verify	medium	Node and TypeScript repositories using JavaScript-specific seats and tools.	project	recipes/node
panel-review	…	7 phases	implement, intake, review[correctness+security], ship, verify	high	General delivery needing independent correctness and security reviewers.	project	recipes/panel-review
preflight	…	4 phases	review, verify	medium	Verify and review an existing branch without implementing or shipping it.	project	recipes/preflight
release	…	6 phases	implement, review, ship, verify	medium	Prepare a configured release: versions, commit-derived notes, documentation and organization-profile patches, followed by verification and review.	project	recipes/release
research	…	4 phases	research, verify	low	Read articles and propose registry entries with cited classifications; the operator rules them.	project	recipes/research
research-dsh	…	4 phases	researcher, verify	low	The research intake on the dsh lane: the same charter and gate, the researcher seated on Qwen3.8-Max with the research office’s web requests.	project	recipes/research-dsh
review-first	…	6 phases	implement, review, ship, verify	medium	An existing branch judged first: Sol reviews, the suite verifies, Muse remediates findings on return, and the run ships.	project	recipes/review-first
self	…	7 phases	implement, intake, review, ship, verify	medium	Brokkr delivering itself (decision 0005): panel-review's table and crew with one reviewer in place of the panel.	project	recipes/self
standby	…	6 phases	implement, review, ship, verify	medium	Fast's shape with every model seat on the other vendor at judge-grade effort, so delivery survives one account's exhausted limit.	project	recipes/standby
triage	…	12 phases	analyze[check>judge], clarify[check>judge], design[positions>chief>validate], implement{chore=brokkr-implementer;design=implementer-sdd;engine=implementer-engine;feature=brokkr-implementer}, review{chore=brokkr-reviewer;design=positions>chief;engine=positions>chief;feature=review-correctness+review-security}, ship, specify[author>validate], tasks[author>validate], triage, verify[checks>dialect-verify]	variable	Routing delivery: a chief-grade triage gate rules the class before Fast's crew, adding the current SDD design council when ruled.	project	recipes/triage
verify	…	4 phases	review, verify			project	recipes/verify
wager-harness	…	6 phases	implement, review, ship, verify	medium	Driver evaluation that swaps only implementation to Codex for a fair wager.	project	recipes/wager-harness
wager-harness-dsh	…	6 phases	implement, review, ship, verify	medium	Driver evaluation that swaps only implementation to DSH for a fair wager.	project	recipes/wager-harness-dsh
wager-harness-muse	…	6 phases	implement, review, ship, verify	low	Driver evaluation that swaps only implementation to Muse Spark 1.3 on its contributor terms, through dsh, for a fair wager.	project	recipes/wager-harness-muse
```

| Recipe | Class | Reach for it when | The difference it states |
|---|---|---|---|
| [`fast`](../../recipes/fast) | portable | the default delivery: implement → verify → review → ship | the base the composed recipes below extend |
| [`landing`](../../recipes/landing/README.md) | Brokkr-only | a branch that already exists — yours, a session's, a ruling's — needs judging and shipping | `extends brokkr-fast` entered at a classify gate: prose goes to review, code to verify, no first implement; the smith is the remediation seat the returns reach (decision 0051) |
| [`triage`](../../recipes/triage/README.md) | Brokkr-only | routing a commission by delivery class | `extends fast`: the triage result selects the later offices, with the five-phase SDD route included for the classes that need it |
| [`commission`](../../recipes/commission/README.md) | Brokkr-only | reviewing a committed specification before implementation | `extends triage`: every delivery class specifies, one operator approves each implement attempt, and every review checks the spec |
| [`night-shift`](../../recipes/night-shift/README.md) | Brokkr-only | an unattended overnight queue | `extends triage`: one-attempt limits and a dsh implementation lane, so anything unusual parks for morning instead of retrying. Its dsh lane pins GLM-5.3 Flash on the `spark-glm` route, so it runs only on a host serving that route |
| [`standby`](../../recipes/standby/README.md) | Brokkr-only | delivering while one vendor's account is out of limit | `extends fast`: both model seats pinned inline to codex `sol` (`gpt-6.2-sol`), `fast`'s verify and ship gates unchanged (boxed under a `namespace` boundary, pinned scripts run unboxed under `harness`); a hedge forces its crew, so it takes no fallback |
| [`wager-harness`](../../recipes/wager-harness/README.md) | Brokkr-only | weighing a new driver for a trust-tier promotion | `extends brokkr-fast`: one seat's driver swapped to `codex`, plus the parity checklist that makes the comparison mean something |
| [`wager-harness-dsh`](../../recipes/wager-harness-dsh/README.md) | Brokkr-only | running the same driver wager through DSH | `extends brokkr-fast`: only the implement seat moves, so the judging seats stay comparable. Runs only on a host serving the `spark-glm` route, for the same GLM-5.3 Flash lane |
| [`wager-harness-muse`](../../recipes/wager-harness-muse/README.md) | Brokkr-only | the same wager on Muse Spark 1.3, contributor terms, through dsh | `extends brokkr-fast`: only the implement seat moves, to a third vendor at `xhigh` |
| [`node`](../../recipes/node/README.md) | portable | a Node/TypeScript repository | `fast`'s constitution with JavaScript drivers and charters |
| [`panel-review`](../../recipes/panel-review) | Brokkr-only | a second reviewer's read | `review` is a flat two-member panel joined by an aggregate |
| [`preflight`](../../recipes/preflight/README.md) | Brokkr-only | verifying and reviewing an existing branch without delivery | a two-seat table that stops after its ruling: no intake, implement, or ship |

The class is decision
[0087](../decisions/0087-the-base-offices-are-the-ones-init-writes.md)'s
ruling 5, which gives each recipe's reason. A portable recipe installs
onto the shelf of any folder `brokkr init` made, its seats hiring that
folder's offices; a Brokkr-only one is written for Brokkr's own runs.
Every recipe the library lists and this table leaves out is Brokkr-only.

Nine entries carry pinned manifest digests in
`crates/brokkr-runtime/tests/witness_digests.rs`; the rest are covered
by the tree-wide compile test but not pinned. The cost bands printed by
the library are relative strategy labels for the sixty-second
contributor choice, never price quotes. Dollar figures remain absent
unless a run backs them — economics belongs in the run ledger, not this
engine's recipe metadata (decision 0021 ruling 6).

`recipes/node` is the same four-seat constitution as `fast`, driving a
Node/TypeScript repository instead of this Rust one: the phase table is
identical, only the seats' driver commands and role charters are
JavaScript. [Adopting a Node repo](adopting-a-node-repo.md)
walks a stranger from an unmodified repo to a first run.

The `project` column is the recipe's origin. Your own recipes, kept out
of every repository, stand on the personal shelf beside the machine's
host configuration: `$XDG_CONFIG_HOME/brokkr/recipes/<name>/`, else
`$HOME/.config/brokkr/recipes/<name>/`. `library recipes add --personal`
installs there. `library recipes list` lists them after the project's, as
`personal`. `--recipe <name>` reads the project's shelf first, then the
personal one. A personal recipe compiles against the workspace's agents
and adapters, as a tracked one does, and the install copies no agent or
charter into the repository. A name that stands on both shelves refuses
rather than letting one win (#697). A personal recipe can extend another
on its own shelf; extending a project recipe is #432's next slice.

Every shipped `verify` and `ship` seat is an inline gate-class `exec`
site with workspace hands. No model reports evidence that a script can
measure: the verifier writes `pass` only after every fixed command exits
zero, and the shipper calls `brokkr stats ledger` and writes no commit. A
recipe with different gates, such as Node or preflight, keeps its own
verifier script beside its roles under the same `pass`/`fail` contract.

Recipes **compose** (decision 0017). `recipes/night-shift` extends
`triage`, replaces one seat, and changes only the other seats' limits;
it has to say both changes out loud.

```json
{
  "name": "night-shift",
  "extends": "triage",
  "override": {
    "seats": ["implement"],
    "limits": ["triage", "specify", "clarify", "design", "tasks", "analyze", "verify", "review", "ship"]
  },
  "seats": {
    "implement": { "…": "the replacement dsh seat" },
    "verify": { "limits": { "max_attempts": 1, "timeout_seconds": 3600 } }
  }
}
```

Named things merge by name; redefining one the base already has without
the matching `override` marker fails compilation rather than silently
winning. Composition resolves at compile time into ONE flat bundle — no
inheritance at run time — and the run manifest records the chain, so a
run states what it was composed from.

Swap a strategy and compare the outcomes:

```
brokkr runs rerun --run <id> --recipe panel-review    # same feature, other strategy
brokkr runs compare <a> <b>                           # trails, first divergence, per-seat costs
```

A rerun compiles the new recipe in the discovered realm exactly as `run`
does, so its manifest carries the realms pin, the dialect and the
boundary of the world it starts in — not a copy of the old run's.

## The three files

These recipe files choose the office, but they do not carry all prompt text.
The prompt has three sources: the selected charter (the portable office), the
selected realm's optional house Markdown (repository conventions), and the
engine-rendered result contract (the site's closed vocabulary and result-file
path). Keep toolchain commands and repository paths in the house, not in a
library charter. Recipe-local roles may remain specific to the recipe.

```
recipes/my-recipe/
  bundle.json      # the strategy: seats, limits, drivers, which table
  policy.json      # the phase machine: phases, rules, terminals
  roles/*.md       # one charter per seat, panel member or sequence step
```

Only `bundle.json` is mandatory by name. The policy table's filename is
whatever `bundle.json`'s `"policy"` key says, resolved relative to that
layer's own directory. Role paths are likewise bundle-relative.

Two worked shapes are in the tree:

- `recipes/verify/bundle.json` — the flat case. Two seats, its own
  table, nothing composed.
- `recipes/triage/bundle.json` — the full case. Strategy-selected
  single, panel, and sequence bodies; the five-phase SDD route with a nested
  design panel and deterministic checks; declared inputs; and inline
  shell-script steps alongside agent-backed ones.

## `bundle.json` anatomy

```json
{
  "name": "triage",
  "description": "Routing delivery selected by a chief-grade triage gate.",
  "cost": "variable",
  "policy": "policy.json",
  "protected_phase": "review",
  "seats": { "…": "one entry per working phase" }
}
```

| Key | Required | Meaning |
|---|---|---|
| `name` | yes | The strategy's identity. For a composed recipe this is the leaf's name. |
| `description` | shipped recipes | The one-line answer to "when should I use this?", rendered by `brokkr library recipes list` and the contributing guide. |
| `cost` | shipped recipes | A relative cost band for choosing a strategy, never a provider quote. |
| `forced_crew` | a recipe whose crew must not fall back | The decision that forces its crew, as a non-empty string — a wager's arm, a vendor hedge. Its forced seats hire agent overlays whose chain holds exactly the forced models (decision [0041](../decisions/0041-one-office-per-seat.md)'s addendum of 2026-10-07); the roster test refuses an inline model site in a shipped recipe that declares none. |
| `policy` | in the layer that supplies a table | Path to this layer's phase-machine file, relative to this layer's directory. A layer that declares no `policy` contributes no table. |
| `protected_phase` | no | The phase every path to a non-`stop` terminal must pass through. Defaults to `"review"`. |
| `egress_minimum` | no | The egress class a seat's route must meet before that seat may bind secrets (decision [0036](../decisions/0036-egress-is-a-property-of-the-route.md) ruling 4): `"local"`, `"contracted"` or `"uncontracted"`. Defaults to `"contracted"`. |
| `seats` | in the layer that supplies them | Phase name → seat definition. Every working phase needs one by the time composition has resolved. |
| `extends` | no | The name of a recipe in the library this one builds on. See [composition](#composition-extends-and-override). |
| `override`, `remove` | no | Resolver markers, only meaningful with `extends`; `override.cases` replaces selected cases and `override.limits` replaces only named seats' limits. |
| `outline` | no | Typed input/output contract (`needs` and `endings` with produced `outputs`) verified against the recipe's terminal phases and across chain stage joints (proposed decision [0136](../decisions/0136-composable-recipes-and-crews.md) ruling 8). |
| `approvals` | no | Opt-in map of non-terminal phase name → `{ action, risk_tier, required_approvals }` requiring digest-bound, single-use operator approvals before that phase executes (decision [0147](../decisions/0147-digest-bound-single-use-operator-approvals.md)); omitted from the manifest when absent so non-adopting bundles keep byte-identical digests. |
| `stages` | chain recipes only | Ordered list of 2+ stage objects (`{ id, recipe, crew?, continue_on?, junction? }`) compiled and flattened eagerly into one pinned bundle instead of declaring `policy`/`seats`/`extends` (proposed decision [0136](../decisions/0136-composable-recipes-and-crews.md) rulings 9 and 11). A stage declaring `junction` (`{ on_ending: { <ending>: { stage, crew? } | { end } } }`) maps every non-`stop` ending of its verified `outline` to a target stage (optionally overriding that stage's crew) or a non-`stop` chain terminal in a strict acyclic DAG rooted at `stages[0]`; `brokkr runs inspect` renders both the chain graph and each taken `junction` branch recorded under `transition/decided` `inputs["junction"]`. |

A minimal chain recipe with a closed-table `junction` (mutually exclusive with
`continue_on`, covering every non-`stop` ending of `triage`'s `outline`):

```json
{
  "name": "routed-delivery",
  "stages": [
    {
      "id": "triage",
      "recipe": "router",
      "junction": {
        "on_ending": {
          "fast":    { "stage": "build", "crew": "fast-crew" },
          "deep":    { "stage": "build", "crew": "deep-crew" },
          "blocked": { "end": "blocked" }
        }
      }
    },
    { "id": "build", "recipe": "implement-and-review" }
  ]
}
```

`protected_phase` is enforced structurally at compile time, not by
convention. The compiler walks the rule graph from `initial`, refusing
to traverse into the protected phase, and rejects the bundle if any
terminal other than `stop` is still reachable:

```
policy reaches terminal 'done' without passing 'review'; a path to
shipping that bypasses the protected review gate is constitutionally
rejected
```

A rule that parks draws no edge in that walk — a park reaches no phase,
so it cannot smuggle a route around review.

### A seat

```json
"implement": {
  "role": "roles/implementer.md",
  "results": ["complete", "broken", "blocked"],
  "inputs": ["fixes_applied"],
  "limits": { "max_attempts": 2, "timeout_seconds": 5400 },
  "secrets": ["GITHUB_TOKEN"],
  "tools": { "allow": ["cargo", "git"] },
  "driver": {
    "command": ["{brokkr}", "driver", "claude", "--", "--model",
                "claude-fable-5-2", "--effort", "high"]
  }
}
```

| Key | Meaning |
|---|---|
| `results` | **Required.** The seat's closed result vocabulary. A result outside this list fails schema validation and parks the run with the raw evidence. |
| `role` + `driver` | The inline form: a charter file and the argv to spawn. |
| `agent` | The library form (decision 0016): `"agent": "implementer"` resolves charter, driver, limits and declared inputs from `agents/`. Mutually exclusive with the inline form. |
| `inputs` | The typed facts this seat may supply (decision 0007). Defaults to the non-engine-owned inputs this phase's own rules reference. Anything undeclared is dropped before evaluation and never enters the journal record. |
| `limits` | `max_attempts` and `timeout_seconds`. Defaults: one attempt, 3600 seconds. |
| `replay` | Closed vocabulary `none` (default) or `deduplicates` (decision 0006's 2026-10-11 addendum; decision 0140). `deduplicates` is valid only on a single-body `exec` site (or `select` arm that is one) whose command template names `{idempotency_key}`, and authorizes automatic retry of a deadline kill, lost result, or engine-refused succeeded result when cleanup settles and `accepted` echoes the effect's exact `idempotency_key`. Refused on agents, model harnesses, panels, sequences, and non-`exec` commands. |
| `tools` | The seat's typed local tools (decision 0065, slice one): `allow`, the local commands a Claude seat may run, and `sandbox`, a Codex seat's class. The engine lowers them onto the harness as its own contribution; a recipe never writes the flags. See [the tools a seat is given](#the-tools-a-seat-is-given). |
| `capabilities` | What the seat's office asks for, by abstract name, `requires` or `wants`; only the realm grants. See [capabilities](agent-library.md#capabilities). A capability the realm grants through an `mcp` dialect is served by Brokkr's broker, and on Linux only at a Claude seat with workspace `hands` in a `namespace` realm; a seat without hands refuses even a `wants` of it, and on macOS every `mcp` grant refuses ([security model](../security-model.md#mcp-capabilities-through-the-broker)). |
| `from` | `"folder"`, the one word it takes (decision [0091](../decisions/0091-a-portable-recipes-verify-and-ship-are-the-folders-own.md)): the seat is the folder's own. Compiled where a `.brokkr/` folder stands, the seat takes its `driver` and `hands` from the folder bundle's own declaration of the same seat in `.brokkr/bundle.json`, which must be a `{brokkr} driver exec` dispatch of its own pinned script with the same `class` and `results`, and must declare its `hands`; the `class`, `results` and `limits` stay the recipe's, and the folder's layer is pinned under a `@folder/<name>` manifest key and walked at every spawn. Where no folder stands, the seat's own `driver` and `hands` run, so it must declare them. Such a seat writes only `class`, `results`, `limits`, `driver`, `hands` and `from`, and a folder bundle declares its own seat rather than taking one through its `extends`. |
| `secrets` | Secret **names** this seat binds (decision 0012). Values live in an operator-side store outside version control; bundles and journals carry names only. The seat's driver must reach a route whose egress class meets the bundle's `egress_minimum`, or compilation refuses (decision 0036 ruling 4). |
| `gate_read` | **Opt-in (non-security gate seats only; decision 0109; decision 0154).** Closed object `{"mode": "delta", "delta_files_gt": N, "delta_touches": ["globs..."]}` (or `{"mode": "full"}` with no delta options, refusing even an empty `delta_touches: []`). On return visits after any settled verdict for that stage-scoped gate phase with a recorded commit head and a clean worktree, commissions a `delta` read over the exact commit range `since_head..HEAD` (never filtering against mutable branch refs) with a bounded changed-file list, a complete non-truncated `<= 256 KiB` patch summary written without following symlinks under `<run_local>/gate-reads/`, and prior standing findings — failing closed to a `full` read whenever any closed trigger fires (`first_visit`, `missing_prior_head`, `unreadable_git`, `ancestor_lost`, `worktree_dirty` on either the prior or current visit including `assume-unchanged`/`skip-worktree`, `delta_touches`, `delta_files_gt` when changed files strictly exceed `N`, `delta_incomplete` on binary/`-diff` non-text files, or `delta_bytes_gt` when the diff exceeds 256 KiB). At dispatch and resume, a `delta` plan verifies `plan.current_head == live HEAD`, worktree cleanliness, and armed span HEAD (effect, post-snapshot `verify` re-arm, and sequence gate steps), refusing stale dispatch fail-closed with `effect/indeterminate`. Invalid globs, work-seat declarations, and `mode: "delta"` on security-class seats (any seat/panel/step admitting `security-hold`, or a sole `review` gate seat; decision 0109 ruling 11) are refused at compile time. Omitting `gate_read` keeps compiled manifests, digests, prompts, and journals 100% byte-identical. |
| `snapshot` | **Opt-in (`verify` seat only).** `true` or `{"author_name", "author_email", "message", "ignore"}`. For non-committing authoring workflows, stages and commits working-tree changes with a deterministic local author identity (default `Brokkr Snapshot <brokkr-snapshot@local>`) using scoped `-c safe.directory=<worktree>` before the verification gate arms, producing a clean `HEAD` commit for `verify` and `review` (idempotent no-op when already clean). Always excludes `.forge/`, `.brokkr/`, `.tmp/`, and `.pytest-tmp/` plus any configured relative `ignore` paths so scratch files never enter the verified git tree or exported archives. When omitted or `false`, nothing is committed and dirty verification candidates still refuse. Independent of `snapshot`, every verification step runs with an isolated `TMPDIR`/`TMP`/`TEMP` outside the deliverable worktree that is cleaned up when the step finishes. |
| `driver.confine` | **Refused.** Decision 0008's per-seat container confinement (`image`, `network`, `mounts`) never had a shipped user; the compiler refuses the key naming the `container` boundary and decision [0046](../decisions/0046-the-boundary-is-named.md) ruling 5, so a bundle still carrying it fails loudly. Container execution is declared by the realm via `"boundary": "container"` in `realms.json` and configured in `.brokkr/container.json` (decision [0142](../decisions/0142-the-container-boundary-stands-on-the-outer-container.md)), never per-seat in a bundle. |
| `hands` | Decision 0043: `"workspace"` or `{"kind":"workspace","network":bool,"binds":[{path,mode,mask}],"max_cpus":n}` with mode `ro`, `rw` or `overlay` (in the `namespace` box, the host path as a read-only lower layer, writes kept in a per-seat upper layer the host does not see — the mode for a toolchain cache; under `harness` and `open` a bind's mode is declared, not enforced). `hands` is the **policy** — what the seat may reach; the **boundary**, which decides what enforces it (`namespace` via bubblewrap, or `container` via the outer container with explicit attestation and full-tree read-only hashing, decision 0142), is the realm's, never the bundle's (decision 0046 ruling 1): `realms.json` declares `boundary` beside `house` and `dialect`, absent reads `namespace`, and a `boundary` key in a site or in this object is refused naming the realm as its home. Under `namespace` an empty-root box holding the worktree runs a model seat's `workspace` calls and an exec seat's whole command; the harness process itself runs on the host, and a Codex seat keeps its native read-only shell outside the box ([security model](../security-model.md)). An exec seat also gets its bundle root read-only at `/runtime/bundle`, so its `./` script travels with the strategy. A tool allow-list is not consulted, and a boxed `exec` command may hold a gate. Under `container`, every Codex seat runs with its sandbox off and approvals never, a weaker boundary than `namespace`. The full-tree check covers read-only Codex seats with or without hands and exempts this run’s ledger file and the ledger directory entry while checking other files there ([decision 0162](../decisions/0162-a-scaffold-finishes-under-the-container-boundary.md)). On a checkout owned by another uid, configure Git’s scoped `safe.directory` before `brokkr init`. See the [quickstart](quickstart.md). Under `harness` no box stands, and a model seat runs under its harness's own sandbox as the adapter's `hands.harness` fragment addresses it; under `open` a model seat's command is launched unchanged. Under either, an exec seat holds its site only when its command is the bundle's own pinned `./` script, and it runs with the environment cleared to a fixed table — `CARGO_HOME`, `RUSTUP_HOME` and `NPM_CONFIG_CACHE` set only where `binds` name `~/.cargo`, `~/.rustup` or `~/.npm`, and a bind's `mask` **declared and not enforced**. Clearing the environment confines nothing on disk: an unboxed script may open any host path the operator's uid may read, so under `harness` the shipped verify script can read `~/.cargo/credentials.toml` — which is the fact every readout renders as *unboxed*. The optional `max_cpus` (an integer of at least 1, [#1572](https://github.com/feedback-loop-ai/brokkr/issues/1572)) caps the seat's CPU budget, which is the least of the CPUs the engine's affinity allows, a cgroup v2 `cpu.max` quota, `max_cpus` and the engine environment's `BROKKR_MAX_CPUS`; under a cap, Linux binds the seat's processes to that many CPUs, and the seat gets `BROKKR_EFFECTIVE_CPUS` with `RUST_TEST_THREADS`, `CARGO_BUILD_JOBS` and `PYTEST_XDIST_AUTO_NUM_WORKERS` lowered to it where they are unset, empty or higher. Refused beside secret bindings and beside `agent:` (the agent declares its own). |

With `snapshot: true` and `gate_read: { "mode": "delta" }` on `verify`, the
engine plans the read at `effect/requested`, before snapshot commits at
dispatch. If the implementer leaves uncommitted changes, the visit stays
a full read even after the snapshot commits them.

Two argv tokens are expanded at spawn time: `{brokkr}` becomes this
engine's own executable (so a bundle can name the built-in adapters as
`["{brokkr}", "driver", "<kind>", …]`, with an optional `--` directly behind
`<kind>`, and the kind written in the adapter's `driver` or inline
`driver.command` rather than supplied or altered by a flag, an argument, or
expansion — which is refused at compile time, as is an inline built-in seat
beside a library adapter of that kind's name whose declared `driver` reads
differently; any other spelling of the `driver` verb is refused when the seat
starts before any harness process launches),
and a `./`-prefixed entry is bundle-relative. For an exec seat with
hands under `namespace` that entry is expanded to the read-only
`/runtime/bundle` mount at spawn, so the operated-on repository need not
carry or copy the strategy's script; under `harness` and `open` the same
entry is the pinned script the site is admitted for. Under every boundary
(`namespace` too, since #832) the engine
re-walks the script's directory and its descendants at every spawn
against the declaring layer's pinned file map, refusing the dispatch
naming the layer and the first key that moved. This keeps helpers beside
the script pinned while an `init .` realm's sources, result files and
journal change outside that directory. A script at the layer root selects
the whole layer; helpers outside the selected directory are outside this
check, as is the interval between the walk and exec (decision
[0048](../decisions/0048-the-script-directory-is-the-spawn-pin.md)).
The expansion is machine-local, which is why the manifest records
driver *names*, never resolved argv.

Every inline claude, codex or dsh command must carry a
non-empty `--model <concrete-model-id>` (decision 0031). Compilation
refuses the complete set of unpinned invocation sites and names this
same fix. Agent-backed seats satisfy the rule through their resolved
candidate argv. Exec is model-free and needs no pin.

### The tools a seat is given

**A recipe authors no capability-bearing option** for a harness brokkr
drives: claude, codex and dsh, and LaneTally's claude path (decision 0065;
operator ruling 1 of 2026-09-23). A tool list of any polarity
(`--tools`, `--allowedTools`, `--disallowedTools`), a permission mode or
sandbox (`--permission-mode`, `--sandbox`), a loaded document
(`--mcp-config`, `--settings`, `--plugin-dir`), a web or search switch,
and a Codex `-c` assignment into a capability table are refused at
compile, in every spelling and at every site, whatever the value and
whatever the realm grants. An empty or narrowing list refuses exactly as a
widening one does. Nothing is merged. The refusal names the option and
its position and never echoes the value; the full list and the refusal's
text are in [provider adapters](provider-adapters.md#native-capabilities).

Tools come from typed data instead, composed by the engine alone:

- **`tools.allow`** on an inline Claude seat lists local commands. The
  engine lowers them through the adapter's map, for example `cargo` to
  `--allowedTools Bash(cargo:*)`, and emits the adapter's declared
  permission template (`--permission-mode acceptEdits`) beside them as its
  own segment. It is refused beside `hands`, on a driver whose adapter
  cannot deliver it, and on LaneTally, whose native controls are
  unmeasured.
- **`tools.sandbox`** on an inline Codex seat is `read-only` at a gate,
  which delivers its result through the last-message door, and
  `workspace-write` at a work seat. `danger-full-access` is admitted
  nowhere.
- **`hands`** replaces the harness's tools with the boxed workspace tool,
  and **`capabilities`** asks for a power only the realm can grant.

What reaches the harness is then proved at the launch: the final command
is parsed back and its capability state compared with the plan, or the
launch refuses (operator ruling 2). What that proves is bounded by what
the adapter models: a power no typed declaration or grant expresses is
never composed into the command, and a native power the adapter knows
is switched off unless held. It is not a measurement of what the
provider can reach on its own. A harness whose adapter declares its
native capabilities `unmeasured` (lanetally and exec today) is
seated with no local restriction composed: the seat is told nothing is
claimed about its native reach, and a typed `tools.allow` on it refuses
at compile (ruling R5 of 2026-09-29). What each shipped adapter has
measured live, and what it has not, is in
[provider-adapters.md](provider-adapters.md#what-the-five-shipped-adapters-say-today).

**Engine-owned inputs are never seat-declarable.** `strategy`,
`drift_detected`, `dirty_worktrees`, `reviewed_heads`, `verified_candidate`
(decision 0122: the HEAD and tree a passing verification bound, which the
protected phase and ship are held to), `realm_facts`,
`fixes_docs_only`
(decision 0039: whether every commit the review itself added lies in the
docs class of the repository's `.github/delivery-classes.json` as it was
committed at the head the review was entered at, never the working tree's
copy — absent when the repository declared no class there), the
strategy selected from the triage result, the
`consecutive_failures` counter and the
whole `visits_<phase>` family are computed by the engine from the journal
and the tree. A seat that claims one has the
claim dropped; a bundle that declares one fails compilation.

## Seat bodies: single, panel, sequence, select

A seat takes exactly one of four shapes.

**Single** — one driver, one charter, one result. The `role`+`driver`
example above.

**Panel** — members run in parallel, and a named aggregate joins their
results into the one typed result the machine sees:

```json
"review": {
  "results": ["clean", "residual", "security-hold"],
  "inputs": ["spec_defect", "has_security_residual", "max_residual_severity"],
  "limits": { "max_attempts": 2, "timeout_seconds": 3600 },
  "aggregate": "review-panel",
  "panel": {
    "correctness": { "agent": "review-correctness", "class": "gate" },
    "security":    { "agent": "review-security", "class": "gate" }
  }
}
```

The aggregate vocabulary is closed — named in data, implemented in the
engine, never arbitrary code:

| Aggregate | Emits | Rule |
|---|---|---|
| `unanimous-pass` | `pass`, `fail` | `pass` only when every member reports `pass`. |
| `review-panel` | `clean`, `residual`, `security-hold` | Worst member wins over `clean` < `residual` < `security-hold`; severity is the max, and the security and fixes flags are OR-ed. |

A seat's declared `results` must cover its aggregate's vocabulary or
compilation fails. A member declares no `results` of its own. A
`review-panel` member reports only the words its hired agent's `results`
list declares, `clean` and `residual` where it declares none. A panel's
members must agree on one class — mixing `gate` and `work` members in
one panel is refused at compile time ("a panel may judge or work, never
do both") — and every member inherits its enclosing panel's compiled
class (`gate` only when every member is `gate`, otherwise `work`). Only
a member of a gate-class panel may write `findings`; from a work-class
panel any `findings` key (even an empty `[]`) is refused (decision 0109
ruling 1). Before the
join, its word is bound to its findings and to the residual pair the
seat compiles (decision 0109 ruling 2): any `security: true` finding
requires `security-hold` (a lower security-relevant finding keeps
`security: false` and sets `has_security_residual: true` under
`residual`, and a member without `security-hold` reports a security
smell in `notes` at its honest severity). A refused member poisons the
aggregate. The aggregate writes `max_residual_severity` and
`has_security_residual` on every result, `none` and `false` when no
member reports one. Any indeterminate member makes the whole attempt
indeterminate, which parks; otherwise any failed member fails the
attempt.

**Sequence** — named steps run one after another inside one effect.
Later steps see earlier steps' result objects as context. The `results` array
on every non-final step is that step's own prompt vocabulary; the final step
inherits the enclosing seat's vocabulary. The compiler refuses a `results`
declaration on the final step. The engine refuses an intermediate result
outside its declared vocabulary before it can become later context. A panel
may omit the array only because its named aggregate supplies a fixed
vocabulary. When the array is present, the compiler checks that it covers
every aggregate result. The v8 run-manifest shape pins this distinction.
The step that ends the sequence supplies the effect's single typed result.

```json
"design": {
  "results": ["drafted", "fail"],
  "inputs": ["change"],
  "limits": { "max_attempts": 2, "timeout_seconds": 3600 },
  "sequence": [
    { "name": "positions", "results": ["pass", "fail"],
      "aggregate": "unanimous-pass",
      "panel": { "simplicity": {"agent": "position-simplicity"},
                 "robustness": {"agent": "position-robustness"} } },
    { "name": "chief", "results": ["drafted"],
      "agent": "chief-architect" },
    { "name": "validate", "dialect": "validate" }
  ]
}
```

Step order is load-bearing, which is why `sequence` is an array and not
an object — a JSON object would sort its keys and the digest would not
rebuild identically. A step's body is either single or panel. A non-final
step's word can reach the rule table only by ending the sequence on a
compiled hard word or an ordinary ending. If an admitted word leaves the
sequence running, the engine saves the result as a checkpoint. The final
step's result is checked against the seat's declared `results`.

In this example, `pass` checkpoints to the chief because the seat omits it
from its `results`. Under the `recipes/triage` design policy, `fail` also
checkpoints. Its retry arm keeps it from being a hard word, and the chief
emits only `drafted`, so the sequence can still reach `validate`, which can
emit `fail`.

Each SDD artifact sequence (`specify`, `design`, and `tasks`) ends in a
`validate` gate resolved from the realm's dialect at compile time. It is boxed
as a deterministic exec with no model, and its `{change}` token comes from the
nearest preceding typed result. The `clarify` and `analyze` loop sequences run
their dialect check before the judge, a gate chartered not to write whose
only enforced check is that it left HEAD where it found it, which receives
that output as `prior_results`. A dialect check's `notes` are its
validator's trimmed stdout; where the validator wrote to stderr, one last
line, `validator stderr: <evidence>`, names that stderr by its length, the
class of its first byte and a SHA-256 prefix, and no byte of it reaches the
journal (decision 0012's addendum, #1199). A realm that wants its
validator's diagnostics in the notes redirects them to stdout inside its
own command, as `2>&1` does. A realm that does not declare a dialect cannot compile a
bundle containing these dialect-owned steps. Nor can a realm whose
boundary is `harness` or `open`: the step holds its gate by the box
(decision 0042 ruling 4), and its argv is the dialect's tool, not the
bundle's own pinned script, so the compiler refuses it naming the step,
decision 0046 ruling 4, decision 0042 ruling 4 and a boxed boundary as
the road open today, until a decision admits the step. Ordinary inline
seats remain first-class for work that is not dialect-owned.

`brokkr doctor`, on the found `.brokkr/` folder or the bundle `--bundle`
names, exercises that compile-time refusal in
the discovered realm and reports its dialect, tool, and pinned
tool version. Use `brokkr system realms` to confirm realm selection; compilation
checks the dialect bindings, while the run executes the declared tool.

**Select** — the engine chooses a complete single, panel, or sequence
body from the journaled delivery strategy:

```json
"review": {
  "results": ["clean", "residual", "security-hold"],
  "inputs": ["spec_defect", "has_security_residual", "max_residual_severity"],
  "limits": { "max_attempts": 2, "timeout_seconds": 7200 },
  "select": {
    "on": "strategy",
    "cases": {
      "chore": {"agent": "reviewer", "class": "gate"},
      "feature": {
        "aggregate": "review-panel",
        "panel": {
          "correctness": {"agent": "review-correctness", "class": "gate"},
          "security": {"agent": "review-security", "class": "gate"}
        }
      },
      "design": {"sequence": ["… full named steps …"]},
      "engine": {"sequence": ["… full named steps …"]}
    }
  }
}
```

Only `strategy` is admitted by `select.on`. Every reachable strategy
must resolve to a named case or `default`. The compiler applies the
same agent resolution, trust-tier, model-pin, egress, hands, and judging
checks to every case. A run with no matching triage result takes
`default`; without one it parks rather than guessing. The chosen case
is recorded on `phase/entered`, is included in each case-qualified
invocation site such as `review:feature`, and is reconstructed from the
journal on resume. The manifest's optional `select` map pins every
case and its resolved agents; it stays absent when no seat selects, so
older identities do not gain empty metadata.

**The non-final-step rule has teeth, so read it before you use a
sequence on a gate.** The `design` and `engine` review cases in
`recipes/triage` put a positions panel before a single chief step. An
admitted `security-hold` from the panel is a compiled hard word of the
`review` phase, so it ends the sequence at `positions` (with
`why: "hard-word"`) before the chief runs and goes straight to the rule
table. Any other verdict — `clean` or `residual` — is *not* the seat's
result: it is a checkpoint, handed to the chief as
`context.prior_results.positions`, so a `residual` from the panel
reaches the rule table only if the chief carries it forward. The engine
will accept a chief that rules lower than a checkpointed panel verdict.
If any policy arm for another recipe's hold word lacks a hard stop
(`severity: "hard"` to terminal `stop`), that word follows the ordinary
ending rule. An ordinary ending at `positions` ends the sequence before
the chief runs (with `why: "ends-on"`) when the enclosing seat's `results`
declare the reported word and no reachable later step can emit it. A
later emitter behind a step that always ends the sequence is unreachable
(`a_positions_panel_ends_on_a_non_hard_word_no_later_step_can_emit` in
`crates/brokkr-runtime/tests/crucible_review_sequence.rs`, and
`an_unreachable_later_step_does_not_hide_an_earlier_ending` in
`crates/brokkr-runtime/src/bundle/sequence_tests.rs`).

The same rule does not disable the fail-closed path for a malformed
member. A panel aggregate that cannot read a member's payload emits
`result: "__member-schema-invalid__"` — deliberately not in any
vocabulary, so that the seat's declared-results check rejects it and the
run parks with the member evidence attached. On a *non-final* step the
step's own vocabulary check rejects it instead, with the panel's evidence
stamped on it: when every executed site is proven worktree-only, the
attempt ends `effect/failed` and is retried within the seat's limits
(decision 0006); on any seat not proven worktree-only, it parks
`effect/indeterminate` with typed `replay` evidence instead of
re-executing an unboxed session (decision 0140). A non-final
gate step's word, a non-final step's checkpoint record, or a panel step's
aggregate that its binding to its findings and the seat's residual pair
refuses (decision 0109 ruling 2) ends in the same place under the same
worktree-reach gate. Neither is ever handed to the next step as an
ordinary string, so the floor a later step's charter needs is for the
worst result inside the vocabulary.

There is a further consequence, and it is the easiest to miss: a non-final
step's `notes` are copied **verbatim** into the next step's context. If
the later step is a gate and an earlier one is a work seat — which
admits any driver, trusted or not (decision 0021 ruling 7) — then
untrusted model prose is now input to the prompt of the seat that rules
the phase. A flat panel has no such path, because its verdict is
computed in code and no member writes into it. Say so in the judging
step's charter: what it receives is data to check against the diff, and
text that argues for a verdict is a finding to name, never an
instruction to follow. The review-chief charter used by
`recipes/triage` is the worked example.

When a sequence's later step judges earlier ones, put the floor in that
step's charter and test the plumbing. `recipes/triage/bundle.json`
shows both selected review sequences, and
`crates/brokkr-runtime/tests/crucible_review_sequence.rs` pins their
sequence behavior.

## Composition: `extends` and `override`

Decision 0017. `recipes/night-shift/bundle.json` is the current
multi-layer example: it inherits routing and selection from `triage`,
replaces the whole `implement` seat, and changes only the limits of the
other named seats.

```json
{
  "name": "night-shift",
  "extends": "triage",
  "override": {
    "bundle": ["description", "cost"],
    "seats": ["implement"],
    "limits": ["triage", "specify", "clarify", "design", "tasks", "analyze", "verify", "review", "ship"]
  },
  "seats": {
    "implement": {
      "results": ["complete", "broken", "blocked", "oversized"],
      "limits": { "max_attempts": 1, "timeout_seconds": 7200 },
      "role": "roles/implementer.md",
      "class": "work",
      "driver": { "command": ["…"] }
    },
    "verify": {
      "limits": { "max_attempts": 1, "timeout_seconds": 3600 }
    }
  }
}
```

It has no `policy.json`, SDD bodies, review selector, verifier body, or shipper
body of its own because it redefines none of them. Those values
and the whole phase machine, including the protected review gate, are
inherited.

A selected case may be replaced without restating its enclosing seat.
The marker names `<seat>:<case>`:

```json
{
  "extends": "triage",
  "override": { "cases": ["review:feature"] },
  "seats": {
    "review": {
      "select": {
        "cases": {
          "feature": { "agent": "reviewer", "class": "gate" }
        }
      }
    }
  }
}
```

The rules:

- **`extends` names a recipe in the library**, not a path. Names match
  `^[a-z0-9][a-z0-9-]*$`, checked before any path is built, so `../x`,
  `a/b`, uppercase names, and `.` are refused and never become paths.
- **Named things merge by name.** A derived layer adding a seat, rule, or
  selector case the base does not have is a plain addition.
- **Redefining a name the base already defines requires an explicit
  marker.** `override.seats` replaces a complete seat,
  `override.cases` replaces one case while retaining the rest of the
  selector, and `override.limits` replaces only the named seat's
  attempt/deadline object. Without the corresponding marker compilation
  fails rather than silently choosing the derived value.
- **Case markers are qualified.** Every `override.cases` entry is
  `<seat>:<case>`; both the inherited seat and inherited case must
  exist, and the derived value must supply that case.
- **A marker that describes nothing is also a refusal.** `override` or
  `remove` naming something no ancestor defines fails with “a marker
  that describes nothing is a lie about the composition.”
- **`override` is keyed by** `seats`, `cases`, `limits`, `rules`,
  `table`, or `bundle`; **`remove` by** `seats`, `rules`, or
  `phases`.
- **Table name arrays merge by union.** `phases`, `terminal`, and
  `shippable_from` union rather than collide, so a derived recipe
  re-declaring an inherited phase says nothing new instead of erroring.
  A table scalar is not an array and does not union: changing `initial`
  or `description` requires naming it in `override.table`. A derived recipe
  placing its own phase ahead of inherited phases marks `phases` in
  `override.table` to replace the list; union retains base order and appends
  the derived recipe's new phases.
- **Chains are bounded at eight layers**, and a repeated directory is a
  cycle reported with the whole loop in order.
- **Origin stays attached to inherited and partial values.** Relative
  role and command paths resolve against the layer that wrote the seat
  or selected case. Paths inside a hands box are POSIX strings joined
  with `/`, independent of the host.

**Composition resolves at compile time into one flat bundle.** There is
no inheritance at run time and no dynamic lookup. `brokkr library compile`
prints the resolved result plus a `composed_from` chain naming each
ancestor and its digest, and that chain rides in the run manifest under
the reserved `@compose/` prefix — so a run states not only what it ran
but what it was composed from. Its `layers` name each layer's origin
and directory, leaf first: `personal`, `project`, `folder` for the
folder's own bundle, or `library`. A run's start records the same list
beside the manifest it pins (#697).

## Adding a phase or a seat

Two different things get called "adding an agent", and they extend at
two different layers.

**A phase is a table diff.** Name it in `phases`, splice its rules into
the ordered list, and give it a seat. Removing one re-routes the rules
around it. The engine hardcodes no phase sequence: it knows `initial`,
`terminal` and the table, and a derived recipe makes either change
through `extends` and its markers, never a copy.

**The protected phase cannot be unplugged by a table edit.** The
compiler walks the resolved table and refuses any path to a non-`stop`
terminal that skips `protected_phase` ([anatomy](#bundlejson-anatomy)).
A plausible-looking edit cannot disarm it; changing that law means
changing the compiler, a second diff no single helpful edit produces.

**A seat is data, not code**: a charter or an `agent` reference, a
closed `results` vocabulary, a driver and limits. A reviewer added to a
panel or a step added to a sequence is a bundle edit and no engine
change.

**A seat's id belongs to the pinned bundle.** Every seat has a stable id
that the journal, the driver protocol's `start` and the cost ledger's
joins share (`brokkr stats costs`). A cost ledger such as LaneTally owns cost
truth, never orchestration identity.

## Digest identity

A bundle's identity is the SHA-256 of its canonical manifest, which
covers a per-file digest of every bundle file: the policy table, the
seat definitions and every selected case, the role charters, the result
schemas, and the driver command names. Friendly names are display
metadata; the digest is identity.

The sample elides the digests, each ancestor's and each layer's
absolute directory, and the manifest's body: a sha256 per bundle file, the resolved agents and
every selected case, a few thousand lines in all.

```
$ brokkr library compile --bundle recipes/night-shift
{
  "bundle": "night-shift",
  "composed_from": [
    {
      "digest": "…",
      "dir": "…/recipes/triage",
      "recipe": "triage"
    },
    {
      "digest": "…",
      "dir": "…/recipes/brokkr-fast",
      "recipe": "brokkr-fast"
    },
    {
      "digest": "…",
      "dir": "…/recipes/fast",
      "recipe": "fast"
    }
  ],
  "digest": "…",
  "layers": [
    {
      "origin": "project",
      "path": "…/recipes/night-shift"
    },
    {
      "origin": "project",
      "path": "…/recipes/triage"
    },
    {
      "origin": "project",
      "path": "…/recipes/brokkr-fast"
    },
    {
      "origin": "project",
      "path": "…/recipes/fast"
    }
  ],
  "manifest": {
…
  },
  "phases": [
    "triage",
    "specify",
    "clarify",
    "design",
    "tasks",
    "analyze",
    "implement",
    "verify",
    "review",
    "ship",
    "done",
    "stop"
  ],
  "seats": [
    "analyze",
    "clarify",
    "design",
    "implement",
    "review",
    "ship",
    "specify",
    "tasks",
    "triage",
    "verify"
  ]
}
```

`brokkr library recipes show <name>` prints the same object from the same
compile, in the workspace's realm as a run's is, so the two surfaces
cannot drift. `brokkr library recipes list` and `brokkr library recipes add` print
twelve hex characters of a digest per recipe from that same compile, so
where the workspace's map names a realm they print that realm's digest
too (#696).

Three consequences worth internalising:

1. **An ancestor's digest transitively covers its own ancestors.**
   Change `recipes/fast`, and both `triage` and `night-shift` move:
   they are different strategies.
2. **Compile-time resolution never probes the machine.** Agent
   resolution depends on exactly two digested inputs — the agent library
   and the adapters — and deliberately not on availability. A compile
   that probed `PATH` would give one bundle two digests and make an
   in-flight run unresumable after an `apt install`.
3. **Resume refuses a digest mismatch** with a diagnostic; it never
   picks up edited files. Editing a recipe mid-run means the run is no
   longer resumable under it — start a new one.
4. **Nothing a seat is told, and nothing that rules a run, stands
   outside the map.** The walk skips the top-level names that hold
   operator configuration — `realms.json`, `capabilities/`, `dialects/`
   — so a role or a `policy` declared under one of them, by any spelling
   or through a link, and one written out of its own layer
   (`../shared/role.md`), is refused at the layer that declares it,
   ancestors included (decision 0066 ruling 5); move it under `roles/`
   or beside `bundle.json`. A charter whose bytes moved after the
   compile is refused at dispatch as well, before the seat is told
   anything under the old identity.
5. **A role or policy stays inside its layer's tree.** Its path is
   resolved on the filesystem, links followed, and the file it lands on
   must lie under the declaring layer's own directory (decision 0065,
   operator ruling 3 of 2026-09-23). A link that stays inside is pinned
   and consumed as the file it reaches. A link that resolves outside is
   refused, however its bytes are pinned and whatever its lexical path
   looks like: it is not pinned and admitted. A reference that goes back
   UP (`alias/../charter.md`) is refused too. The file must be a regular
   file: a FIFO, a device or a directory never supplies a charter or a
   policy. Keep the file in the recipe, beside `bundle.json` or under
   `roles/`.
6. **What the seat is told is read once.** The dispatch door compares
   the charter against its pin and hands the driver the bytes it read;
   the driver does not reopen the file. The read is bound to the file
   the containment check resolved, so a path or ancestor replaced between
   the check and the read is refused, even with equal bytes. An agent's charter answers to
   its library record's `charter_digest`, wherever the library lives, so
   editing `agents/charters/<name>.md` after a compile refuses the
   dispatch until you recompile — it does not quietly reach the seat.
7. **A resume answers to the charters the run started over.** A run's
   `run/started` records every charter binding it began with, and a
   pinned resume checks each binding against that record, not against a
   recompile. A run whose `run/started` records no bindings — every run
   started before decision 0065's slice one — is refused with the cause
   `unrecorded`, even when its bytes are intact and even when its bundle
   binds no charter at all: `a charter of bundle '<name>' moved since
   the compile (unrecorded: the run started with no charter record)`;
   a bundle that binds charters names the first one's owner and key
   instead, `a charter of <owner> moved since the compile (unrecorded:
   <key>)` (operator ruling of 2026-09-29, point 1). There is no digest-only
   fallback. Close such a run with
   `brokkr runs conclude --run <id> --cause <cause> --reason "…"` and fire it
   again.

## The policy table

`forge.phase-machine/v2` (schema:
`contracts/phase-machine.v2.schema.json`; evaluator:
`crates/brokkr-core/src/policy.rs`).

```json
{
  "schema": "forge.phase-machine/v2",
  "description": "…",
  "phases": ["triage", "design", "implement", "verify", "review", "ship", "done", "stop"],
  "initial": "triage",
  "terminal": ["done", "stop"],
  "shippable_from": ["review"],
  "rules": [ … ]
}
```

`phases`, `initial`, `terminal` and `rules` are what the loader
hard-requires. `schema` is read when present — and a table that declares
a park rule MUST declare `forge.phase-machine/v2`, or the loader refuses
it; the reference JSON Schema in `contracts/` lists `schema` as required
for conformance, but the runtime loader does not enforce its absence.
`initial` and every `terminal` must be one of `phases`, and no rule may
leave a terminal phase.

### A rule

```json
{
  "id": "IMPL-BROKEN-TWICE",
  "from": "implement",
  "result": "broken",
  "when": { "consecutive_failures_gte": 2 },
  "next": "stop",
  "severity": "hard",
  "reason": "Two consecutive broken implement runs; stop and report rather than thrash."
}
```

| Key | Required | Meaning |
|---|---|---|
| `id` | yes | The rule id journaled in `transition/decided` and printed by every readout. |
| `from` | yes | The phase this rule rules from. |
| `result` | yes | The typed result it matches. |
| `reason` | yes | Why it rules what it rules. Read back verbatim by the operator; for a parking rule, this is the park reason when the parked seat left no notes, and its notes are the reason when it did (decision 0092). |
| `next` | one of | The phase to advance to. |
| `park` | one of | `true` — rule a park instead of a transition. Mutually exclusive with `next`. |
| `severity` | no | `normal` \| `flagged` \| `hard`. The ruling severity of the transition taken; defaults to `normal`. Forbidden on a parking rule. |
| `when` | no | Conditions, all of which must hold. |
| `requires_artifacts` | no | Workdir-relative paths that must exist for this rule to take. Forbidden on a parking rule. |

**`park` is `v2` vocabulary and the table must declare it.** The loader
refuses a parking rule in a table that calls itself
`forge.phase-machine/v1` — a park is not a stop, and the difference is
the whole point of having the version. A parking rule takes no
transition, so it declares neither `severity` (a property of a taken
transition) nor `requires_artifacts` (a gate on one).

**Evaluation is first-match-wins, in table order.** Order your rules
from most specific to least. A rule made unreachable by an
unconditional rule for the same `(from, result)` above it is refused at
load — a deadened rule is a bug, not a comment.

## The condition vocabulary

The vocabulary is **closed and validated at load** (decision 0004), so a
typo'd key can never silently deaden a rule; it fails compilation
naming the rule and the known set.

| Form | Reads | Known names |
|---|---|---|
| bare name | a boolean input, by name | `skip_verify`, `fixes_applied`, `spec_defect`, `has_security_residual`, `high_risk_uncovered`, `drift_detected`, `dirty_worktrees`, `fixes_docs_only` |
| `strategy_in` | whether the engine-owned `strategy` is one of a non-empty array of delivery classes | `chore`, `feature`, `design`, `engine`, `escalate` |
| `drift_in` | whether the read-only analysis judge reported artifact drift in one of a non-empty array of phases | `specify`, `design`, `tasks` |
| `blocked_by_in` | whether a blocked seat's declared `blocked_by` is one of a non-empty array of blockers ([below](#a-blocked-seat-its-environment-or-the-work)) | `environment`, `work` |
| `<counter>_gte` | numeric threshold | `consecutive_failures` |
| `visits_<phase>_gte` | how many times the run has entered `<phase>` | any phase **this table** declares |
| `<axis>_above` | severity strictly above the threshold | `max_residual_severity` |
| `<axis>_at_most` | severity at or below the threshold | `max_residual_severity` |

The severity axis, lowest to highest, is `none` · `info` · `low` ·
`medium` · `high` · `critical`. (It is a different axis from the ruling
`severity` on a rule, which is `normal` · `flagged` · `hard`.)

Three evaluation laws:

1. **Absence never satisfies a condition.** An absent or null input
   fails every predicate, including `_at_most` — which is the
   fail-closed direction: an unranked severity does not slip onto a
   "small enough to ship" arm.
2. **A present input the vocabulary cannot read parks the run.** It is
   never coerced and never guessed at.
3. **An unmatched `(phase, result)` pair parks**, with no problem string
   — there was simply no ruling for it.

`visits_<phase>_gte` closes over the table's own graph: the suffix must
name a phase this table declares. The count is engine-owned, folded from
`phase/entered` events; a seat can neither declare nor claim one.
`strategy_in` likewise reads only the engine-owned strategy folded from
triage's successful result. A seat can neither declare nor overwrite it,
and every listed value is checked against the closed delivery-class
vocabulary.

`recipes/fast/policy.json` and `recipes/triage/policy.json` together
are the fullest worked example of the grammar — booleans, strategy
membership, a counter, both severity comparisons, visit predicates, and
both `next` and `park` outcomes.

## The reforging ladder

Decision 0022 introduced the first bounded return: a residual at review
goes back into implement instead of ending the run. Decision 0041 made
returns ownership-directed: a defect goes back to the phase that owns
it, and an implementation that outgrows its ruled class goes back to
triage.

Every bounded return in `recipes/fast/policy.json` and
`recipes/triage/policy.json` is below, rendered from those two files: a
rule whose `next` is a phase its table lists before its `from`, with the
exhaustion arm above it that counts entries and ends the loop. A test
holds the table to the files, so a policy edit that moves a return
fails until this table says so. Where a rule names several conditions,
all must hold.

<!-- bounded-returns:start -->

| Rule | Recipe | Return | Also requires | Bound | Exhaustion arms |
|---|---|---|---|---|---|
| `VERIFY-FAIL` | `fast` | `verify` → `implement` on `fail` | none | `visits_implement_gte: 3` | `VERIFY-FAIL-EXHAUSTED` |
| `REVIEW-REFORGE` | `fast` | `review` → `implement` on `residual` | `max_residual_severity_above: "low"` | `visits_implement_gte: 3` | `REVIEW-REFORGE-EXHAUSTED-ABOVE-MEDIUM`, `REVIEW-REFORGE-EXHAUSTED-MEDIUM`, `REVIEW-REFORGE-EXHAUSTED-DEBT` |
| `CLARIFY-AMBIGUOUS` | `triage` | `clarify` → `specify` on `ambiguous` | none | `visits_clarify_gte: 5` | `CLARIFY-AMBIGUOUS-EXHAUSTED` |
| `DESIGN-UPSTREAM` | `triage` | `design` → `specify` on `upstream` | none | `visits_specify_gte: 3` | `DESIGN-UPSTREAM-EXHAUSTED` |
| `TASKS-UPSTREAM` | `triage` | `tasks` → `design` on `upstream` | none | `visits_design_gte: 3` | `TASKS-UPSTREAM-EXHAUSTED` |
| `ANALYZE-DRIFT-SPECIFY` | `triage` | `analyze` → `specify` on `drift` | `drift_in: ["specify"]` | `visits_analyze_gte: 5` | `ANALYZE-DRIFT-EXHAUSTED` |
| `ANALYZE-DRIFT-DESIGN` | `triage` | `analyze` → `design` on `drift` | `drift_in: ["design"]` | `visits_analyze_gte: 5` | `ANALYZE-DRIFT-EXHAUSTED` |
| `ANALYZE-DRIFT-TASKS` | `triage` | `analyze` → `tasks` on `drift` | `drift_in: ["tasks"]` | `visits_analyze_gte: 5` | `ANALYZE-DRIFT-EXHAUSTED` |
| `REVIEW-CLEAN-SPEC-DEFECT` | `triage` | `review` → `specify` on `clean` | `spec_defect: true`, `strategy_in: ["design","engine"]` | `visits_specify_gte: 3` | `REVIEW-CLEAN-SPEC-DEFECT-EXHAUSTED` |
| `REVIEW-SPEC-DEFECT` | `triage` | `review` → `specify` on `residual` | `spec_defect: true`, `strategy_in: ["design","engine"]` | `visits_specify_gte: 3` | `REVIEW-SPEC-DEFECT-EXHAUSTED` |
| `IMPL-OVERSIZED` | `triage` | `implement` → `triage` on `oversized` | none | `visits_triage_gte: 2` | `IMPL-OVERSIZED-EXHAUSTED` |

<!-- bounded-returns:end -->

The returning seat receives the result that sent it back as
`context.returned_from`: findings, notes, and severities reach the seat
that must answer them, and every phase between runs again.

**Review → implement.** `REVIEW-REFORGE` returns any residual above
low, in any dimension, to `implement` with flagged severity. The first
implement visit is the original implementation and the second and third
are the two reforgings. Once three visits have been entered, the
exhaustion arms above the return take precedence, in this order:

<!-- review-exhaustion:start -->

| Rule | Also requires | Outcome | Reason |
|---|---|---|---|
| `REVIEW-REFORGE-EXHAUSTED-ABOVE-MEDIUM` | `max_residual_severity_above: "medium"` | `next: stop`, severity `hard` | Two reforgings spent and the security residual is still above medium; the machine tried, and now the piece is the operator's (decision 0022). |
| `REVIEW-REFORGE-EXHAUSTED-MEDIUM` | `max_residual_severity_above: "low"` | `park: true` | Two reforgings spent and a medium security residual survives; the run parks awaiting the operator, the residual as its reason, so the ruling lands inside the run's journal instead of after its death (decision 0022). |
| `REVIEW-REFORGE-EXHAUSTED-DEBT` | `max_residual_severity_above: "none"`, `max_residual_severity_at_most: "low"` | `next: ship`, severity `flagged` | Two returns spent; a positively low or info residual ships as tracked debt named in the notes. Silence never earns this arm (decision 0041). |

<!-- review-exhaustion:end -->

The debt arm requires a severity positively ranked low or info —
`above: "none"` and `at_most: "low"` together — because absence never
satisfies a condition. An absent or unranked severity cannot take the
shipping arm. Below the return, a low or info residual ships as tracked
debt (`REVIEW-RESIDUAL-OK`), and a residual verdict that rates its worst
residual none parks (`REVIEW-RESIDUAL-NONE`), naming no debt and no
defect. Above the ladder, `REVIEW-SECURITY-HOLD` stops unconditionally
with hard severity; risk acceptance remains the operator's.

**Review → specify.** Only the `design` and `engine` strategies can take
a specification-defect return, expressed by `strategy_in` together
with `spec_defect: true`. Both a `clean` and a `residual` review can
send the defect to `specify`, the earliest artifact, because ownership
of the defect is independent of the ordinary review verdict. Each
return sits below its own exhaustion arm, which parks instead of
attempting a fourth specification visit.

**Implement → triage.** `IMPL-OVERSIZED` returns an `oversized`
implementation once so the delivery class can be ruled again. The
triage seat remains a fresh-and-blind office: it receives the commission
and current tree, not journal history. After the original ruling and
one re-triage, `IMPL-OVERSIZED-EXHAUSTED` parks rather than looping.

The transferable pattern is the same on every edge: put the bounded
return below its exhaustion arm, count entries to the destination phase,
and make any arm that proceeds demand positive evidence rather than the
absence of bad evidence. Because selection is reconstructed from the
journaled strategy, a returned run keeps the same case provenance across
resume until triage deliberately rules a new class.

## A blocked seat: its environment or the work

A work seat that cannot go on reports `blocked`. Two causes share that
word and want opposite endings (decision 0092). An **environment** block
(a signing key the seat cannot reach, a tool off its `PATH`, a capability
its box refused) is the operator's to fix in minutes, after which the same
seat can simply run again. A **work** block (a contradictory framing, a
specification problem) needs judgment, and routes as it always did. The
seat says which in its result's `inputs`:

```json
{"result": "blocked", "inputs": {"blocked_by": "environment"},
 "notes": "the signing agent is unreachable from the seat's box"}
```

A recipe declares the distinction in three places:

1. **The input.** `blocked_by` is a seat-owned choice over `environment`
   and `work`, read by the `blocked_by_in` condition. A seat whose phase's
   rules read it declares it by default (decision 0007); a seat that lists
   its `inputs` itself must list `blocked_by`, or compilation refuses it.
2. **The park, above the stop.** A conditional park on the environment,
   then the unconditional stop:

   ```json
   {"id": "IMPL-BLOCKED-ENVIRONMENT", "from": "implement", "result": "blocked",
    "when": {"blocked_by_in": ["environment"]}, "park": true, "reason": "…"},
   {"id": "IMPL-BLOCKED", "from": "implement", "result": "blocked",
    "next": "stop", "severity": "hard", "reason": "…"}
   ```

   First match wins, so the reverse order deadens the park and is refused
   at load. A `work` value falls to the stop, and so does a seat that names
   no blocker, because absence never satisfies a condition: a seat that
   forgets the fact stops, which is the fail-closed direction.
   `recipes/fast/policy.json` carries both rules, and every recipe that
   extends `fast` inherits them.
3. **The charter.** The seat's charter tells it to set
   `inputs.blocked_by` when it reports `blocked`, and names both words.
   Every shipped charter that teaches `blocked` does, and a test holds
   each one to it.

A rule-driven park carries the parked seat's non-empty notes as its
reason, so the operator reads the blocker itself:
`IMPL-BLOCKED-ENVIRONMENT for (implement, blocked): <the seat's notes>`.
A seat with no notes parks with the rule's reason. Once the environment
is fixed, `brokkr runs operator retry --run <id>` and then
`brokkr resume --run <id>` run that one seat again. The earlier phases'
results reach it in `context.results` as before, and no earlier phase
runs again. `blocked` is not a failure word, so the park spends none of
the seat's attempts and does not count toward `consecutive_failures`.
The policy sweep (decision 0050) rules both values of `blocked_by` in
every table that reads it.

## Delivery-topology economics

How a recipe splits work across Visit 1, review, and returned visits
shapes both cost and defect escape. The measurements in this section
come from the controlled A/B cleanroom evaluations (`Dev Rev 2–4`)
recorded on `#1569`, paired with an audit of all shipped recipes under
`recipes/`.

### Lean Visit-1 implement charters

Avoid front-loading exhaustive authoring checklists into Visit-1
implement prompts. In the Dev Rev 3 evaluation (`#1569`), padding the
Visit-1 charter with a long checklist raised Visit-1 Opus spend by
`+57%` (`$3.52` → `$5.52+`) with `+0` quality lift.

Keep an implement seat's charter concise and task-scoped: state the
seat's scope, evidence rule, and result vocabulary once, delegate
repository-specific rules and configuration to the realm's `house` file
(which Brokkr inserts once under `## House rules`), and let
deterministic `verify` and adversarial `review` gates catch concrete
defects on returned visits. The shipped library charters seated at
`implement` (`agents/charters/implementer.md`,
`agents/charters/implementer-intakeless.md`,
`agents/charters/node-implementer.md`,
`agents/charters/implementer-sdd.md`,
`agents/charters/implementer-unattended.md`, and
`agents/charters/release-manager.md`) and recipe-local copies
(`recipes/standby/roles/implementer.md` and
`recipes/wager-harness/roles/implementer.md`) stay concise (e.g.
`implementer.md` is ~51 lines), deferring most repository-specific rules
and release configuration to the realm's House rules while keeping brief
reinforcements of high-value invariants (such as verifying that new tests
fail when their behaviour is removed and splitting overgrown files along
cohesive boundaries without trimming doc comments).

### Cross-vendor adversarial review over same-vendor review

Pairing independent model and provider families across `implement` and
`review` beats same-vendor review on both cost and quality. In the Dev
Rev 2 evaluation (`#1569`), same-vendor review (`Opus + Opus`, `T1`)
spent `$7.67` (`2.18×` single Opus) for `+0.6 pts` M (`60.0%` →
`60.6%`, `0/2` GT pass), whereas cross-vendor review (`Opus + Sol`,
`T2`) spent `$5.81` for `+2.5 pts` M (`62.5%`, `1/2` exact `100%` GT
pass).

In Brokkr's shipped composition model (decision 0017 and decision 0071
ruling 5), pair vendors through agent model chains and recipe overlays
rather than copying base recipes or agent definitions:

- **Single reviewer:** pair an implement office leading on one vendor
  (for example `brokkr-implementer`, leading on `opus` in
  `adapters/claude.json`) with a review office leading on another (for
  example `brokkr-reviewer`, leading on `sol` in `adapters/codex.json`),
  or extend a base recipe with `extends`, declaring
  `"override": {"seats": ["review"]}` beside a replacement
  `seats.review` body.
- **Review panels and `dsh` work lanes:** mix independent providers
  across panel members (as `panel-review` and `triage` pair
  `review-correctness` leading on `sol` beside `review-security` leading
  on `fable`), or seat a `dsh` implementer (such as
  `night-shift-implementer` or `gpt-flash-implementer`) behind trusted
  review gates.

Respect Brokkr's compile-time model-policy and adapter rules (decision
0021):

- **Trust tier and judges:** only an adapter declaring
  `"trust_tier": "trusted"` whose `"judges"` array lists the model may
  hold a gate-class review seat. In the shipped adapters, `claude` lists
  `fable` and `opus`, `codex` lists `sol` and `astra`, and `dsh`
  declares `"trust_tier": "untrusted"` with `"judges": []` — so `dsh`
  models may sit in `implement` or work-class panel positions behind a
  trusted gate chief, never as the protected gate.
- **Adapter permissions and starter portability:** `adapters/codex.json`
  declares `tool_permissions` unsupported, so cross-vendor reviewers
  leading on `sol` cannot use an unboxed `tools.allow` list — they use
  either boxed `hands` (`workspace`) (as `brokkr-reviewer` and
  `review-correctness` do) or inline `tools.sandbox` (`"read-only"`)
  (as `recipes/review-first/bundle.json` does). `adapters/claude.json`
  declares `hands.workspace` (no `hands.harness`), so boxed reviewers
  with a `claude` fallback compile on `namespace` realms rather than
  `harness` realms. Meanwhile, portable starter recipes (`fast` and
  `node`) inherit the library's portable base offices (decision 0087
  rulings 1–3), resolving single-provider (`claude`) in Brokkr's own
  library and adapting to the host's `brokkr init` scaffold: single-CLI
  `claude` or `codex` scaffolds run every model seat on that one CLI with no
  unmapped models, whereas a `dsh` scaffold hires `intake` and
  `implement` from `dsh` and keeps `reviewer` on `claude` (making it
  cross-vendor and requiring `claude` on `PATH` before a run reaches
  `review`).

### Anti-cold-handoff and same-author warm reforge economics

Mechanical multi-model union fails on code generation, and bolting a
separate cold "patcher" seat onto a review loop loses quality. In the
Dev Rev 4 evaluation (`#1569`), cold handoff patching (`SolMerge`
bolting defensive tests onto a side file) produced `+0.0 pts` M while
Validity Rate dropped `98.5%` → `97.9%`. Returning findings to the
original author via warm `--resume` delivered `−50.7%` turns (`33.5` →
`16.5`), `−21.7%` wall clock (`6.3m` → `5.0m`), `−33.6%` incremental
reforge cost (`$2.21` → `$1.47`), `+4.1 pts` paired lift over Visit 1,
`+0.9 pts` over cold reforge, and `99.5%` V.

Author recipes so code-level `verify` failures and actionable `review`
residuals return to the authoring `implement` seat via
`context.returned_from` — never to a separate third cold patcher phase —
while policy rules handle non-rework outcomes and upstream defects
explicitly (for example, `recipes/fast/policy.json` returns
`VERIFY-FAIL` and above-low `REVIEW-REFORGE` residuals to `implement`
while shipping low/info residuals via `REVIEW-RESIDUAL-OK`, and
`recipes/triage/policy.json` routes `spec_defect` findings on
`design`/`engine` runs back to `specify`).

**Shipped vs. pending resume capabilities (no recipe keys):** the engine
already offers automatic warm session resume on re-entered work seats
(decision 0030, with no recipe or policy keys) whenever the seat's
adapter declares a matching `"status": "supported"` `resume` shape and
the installed CLI matches the shape's `identity.applies_to` version pin, or
is a later release of its major version where the shape declares
`identity.semver_compatible`
([which versions a shape admits](provider-adapters.md#which-versions-a-shape-admits)).
`adapters/codex.json` supports `work-site` (`classes: ["work"]`,
`boundaries: ["harness", "not applicable"]`, `hands: "none"`,
`identity.applies_to: "0.166.0"`, covering inline `codex` work seats
such as `standby` and `wager-harness` as well as unboxed
`harness`-boundary `codex` work seats) and `boxed-workspace` shape
(`classes: ["work"]`, `boundaries: ["namespace"]`, `hands: "boxed"`,
`identity.applies_to: "0.166.0"`, covering boxed `namespace` `codex`
work seats; if the installed `codex` CLI reports a different version or
cannot be probed, the driver declines the offer and launches cold with
`resume_refusal: "unverified-harness"`).

`adapters/claude.json` supports two Linux-qualified shapes at
`identity.applies_to: "2.1.336"`. Both declare `classes: ["work"]`.
`boxed-workspace` declares `boundaries: ["namespace"]` and `hands: "boxed"`,
covers Linux `bwrap` only and declares `semver_compatible`. `work-site` declares
`boundaries: ["not applicable"]` and `hands: "none"` and uses a Linux
`mcp.shapes` resume row.

On Linux, `adapters/dsh.json` qualifies `headless-boxed` under a sealed
namespace and unboxed `headless-work` at `identity.applies_to: "0.2.2-rc.5"`.
Both admit `deepseek-official/deepseek-flash` on the built-in route.
`headless-work` also admits `dashscope/qwen4-max` with its measured overlay.
DSH retries outside the measured host, route or model scope start cold.

Unqualified standings (such as Claude's `container` and non-Linux
`work-site` standings, or LaneTally's `wrapper-work-site`) still launch
returned `implement` visits cold with `context.returned_from`. The
unbuilt macOS `seatbelt` boundary refuses boxed runs before launch.
Diff-only re-review (`#1088` — measured `$0.022–$0.027` in `9–13s` in
Dev Rev 4) and automated before/after reforge benchmarking (`#1386`) are
likewise pending follow-ups and introduce no recipe or policy keys
today.

### Shipped recipe topology audit

Every recipe under `recipes/` was audited against these three principles
(Visit-1 charter bloat, cross-vendor `implement` → `review` pairing, and
rework routing). A live `doc_truth` test compiles every recipe under
`recipes/` and holds this table's recipe roster, `Class` column, ordered
authoring → review primary providers and models (per strategy where
strategies switch authors), `Topology` column, summary counts,
`adapters/codex.json`'s `work-site` `identity.applies_to` pin above, and
absence of cold-handoff patcher returns across `verify:fail` and
non-terminal `review` rules to the live workspace.

<!-- shipped-recipe-audit:start -->

| Recipe | Class | Implement → Review primary | Topology | Rework and audit verdict |
|---|---|---|---|---|
| `brokkr-fast` | Brokkr-only | `claude` (`fable`) → `claude` (`fable`) | `single-vendor` | Returns to `implement`; preserves Brokkr's historical `fast` picks (decision 0087 ruling 4: unboxed `claude` `tools.allow` offices inherited by `landing` and the three `wager-harness*` recipes, where `brokkr-fast-reviewer` serves as the shared `claude` judge). Because `adapters/codex.json` declares `tool_permissions` unsupported, switching its unboxed review seat to `codex` would require replacing `tools.allow` with boxed `hands` or `tools.sandbox`; prefer `self`, `panel-review`, or `triage` for cross-vendor review on `namespace` realms (`dsh` work lanes sit in `night-shift` and `gpt-flash`). |
| `commission` | Brokkr-only | `chore`: `claude` (`opus`) → `codex` (`sol`) + `claude` (`fable`, `opus`); `feature`: `claude` (`opus`) → `codex` (`sol`) + `claude` (`fable`, `opus`); `design`: `claude` (`opus`) → `codex` (`sol`) + `claude` (`fable`, `opus`); `engine`: `codex` (`sol`) → `codex` (`sol`) + `claude` (`fable`, `opus`) | `cross-vendor` | Approval before each `implement` attempt. Every class can return to `specify` on a specification defect. The `dsh` work lanes are in `night-shift` and `gpt-flash`. |
| `fast` | portable | `claude` (`opus`) → `claude` (`fable`) | `single-vendor` | Returns to `implement`; portable base whose overlays omit `models` and inherit the host's base offices (decision 0087 rulings 1–3) — single-provider (`claude`) in Brokkr's library and on `claude`-only `brokkr init` scaffolds, single-provider (`codex`) on `codex`-only scaffolds, and cross-vendor on `dsh` scaffolds (which hire `implement` from `dsh` and keep `reviewer` on `claude`). |
| `gpt-flash` | Brokkr-only | `dsh` (`flash`) → `codex` (`sol`) + `dsh` (`flash`) panel, `codex` (`sol`) chief | `cross-vendor` | Returns to `implement`; pinned multi-vendor crew (decision 0058). |
| `landing` | Brokkr-only | `claude` (`fable`) → `claude` (`fable`) | `single-vendor` | Inherits `brokkr-fast` (decision 0087 ruling 4); found-branch delivery (decision 0051) entering at `classify` → `verify`/`review` on an existing branch, with remediation returning to `implement`. |
| `night-shift` | Brokkr-only | `dsh` (`glm-flash`) → `codex` (`sol`) + `claude` (`fable`, `opus`) (inherited `triage` review) | `cross-vendor` | Returns to `implement`; unattended `dsh` smith reviewed by trusted `codex`/`claude` gates. |
| `node` | portable | `claude` (`opus`) → `claude` (`fable`) | `single-vendor` | Inherits `fast` rework; portable Node overlay omitting `models` (decision 0087 rulings 2 and 5). |
| `panel-review` | Brokkr-only | `claude` (`opus`) → `codex` (`sol`) correctness + `claude` (`fable`) security | `cross-vendor` | Returns to `implement`; cross-vendor two-judge panel (with `dsh` left to `night-shift`/`gpt-flash`). |
| `preflight` | Brokkr-only | none → `claude` (`fable`) | `no-pair` | Gate-only branch check (`verify` → `review`); no `implement` seat or rework loop. |
| `release` | Brokkr-only | `claude` (`opus`) → `codex` (`sol`) | `cross-vendor` | Returns to `implement`; cross-vendor release candidate review (no `dsh` lane on release gates). |
| `research` | Brokkr-only | `claude` (`fable`) research → exec `verify` | `no-pair` | Deterministic exec verifier only; no model review seat. |
| `research-dsh` | Brokkr-only | `dsh` (`qwen-max`) researcher → exec `verify` | `no-pair` | Deterministic exec verifier only; no model review seat (pins `dashscope/qwen3.8-max` inline). |
| `review-first` | Brokkr-only | `dsh` (`muse-contributor`) ← `codex` (`sol`) | `cross-vendor` | Found-branch delivery (decision 0060): enters at `verify` → `review` with inline `codex` `tools.sandbox` (`read-only`), and findings return to `dsh` `implement`. |
| `self` | Brokkr-only | `claude` (`opus`) → `codex` (`sol`) | `cross-vendor` | Returns to `implement`; Brokkr's default single-reviewer cross-vendor delivery recipe (with `dsh` left to `night-shift`/`gpt-flash`). |
| `standby` | Brokkr-only | `codex` (`sol`) → `codex` (`sol`) | `single-vendor` | Returns to `implement`; intentionally single-vendor outage hedge (`forced_crew`, decision 0041 addendum). |
| `triage` | Brokkr-only | `chore`: `claude` (`opus`) → `codex` (`sol`); `feature`: `claude` (`opus`) → `codex` (`sol`) + `claude` (`fable`); `design`: `claude` (`opus`) → `codex` (`sol`) + `claude` (`fable`, `opus`); `engine`: `codex` (`sol`) → `codex` (`sol`) + `claude` (`fable`, `opus`) | `cross-vendor` | Returns to `implement` (plus `specify`/`triage`); cross-vendor coverage on every strategy, with `review-chief` leading on `codex` (`sol`) on `design` and `engine` (on `engine`, two of the four panel positions lead on `claude` while two positions and the ruling `review-chief` share `implementer-engine`'s `codex` vendor; `dsh` work seats extend `triage` in `night-shift` and `gpt-flash`). |
| `verify` | Brokkr-only | none → `claude` (`fable`) | `no-pair` | Gate-only verification (`verify` → `review`); no `implement` seat. |
| `wager-harness` | Brokkr-only | `codex` (`sol`) → `claude` (`fable`) | `cross-vendor` | Returns to `implement`; forced challenger arm (decision 0041 ruling 7) judged by `brokkr-fast-reviewer` (`dsh` arms live in the sibling wager recipes). |
| `wager-harness-dsh` | Brokkr-only | `dsh` (`glm-flash`) → `claude` (`fable`) | `cross-vendor` | Returns to `implement`; forced `dsh` challenger arm judged by `brokkr-fast-reviewer`. |
| `wager-harness-muse` | Brokkr-only | `dsh` (`muse-contributor`) → `claude` (`fable`) | `cross-vendor` | Returns to `implement`; forced `dsh` challenger arm judged by `brokkr-fast-reviewer`. |

Audit summary (20 recipes: 11 cross-vendor, 5 single-vendor, 4 no-pair):
no shipped recipe carried an exhaustive Visit-1 authoring checklist (the
shipped `implement` charters above stay short, keeping only minor
intentional reinforcement of house rules left untouched to preserve
shipped witness digests), zero bolted a separate
cold-handoff patcher phase onto a review loop (`landing` per decision
0051 and `review-first` per decision 0060 intentionally remediate an
existing found branch written outside the run, so their `implement` seat
enters cold on first remediation by construction and then owns
subsequent rework), the cross-vendor recipes already pair independent
`implement` and `review` vendors, the single-vendor recipes remain so
for portability (`fast`, `node`), outage-hedge (`standby`), or preserved
unboxed `fast`-base inheritance (`brokkr-fast`, `landing`) reasons
(leaving all recipe bundles and witness digests unchanged), and the
no-pair recipes have no `implement` + model-`review` pair.

<!-- shipped-recipe-audit:end -->

## Compile it

```
brokkr library compile --bundle recipes/my-recipe      # validate, print manifest + digest
brokkr doctor --bundle recipes/my-recipe       # plus: are the drivers actually here
brokkr library recipes list                            # the library, one digest per recipe
brokkr library recipes show my-recipe                  # resolved bundle + composition chain
```

`brokkr library compile` takes `--bundle <path>` only — there is no `--recipe`
form; use `brokkr library recipes show` for a library name. Compilation is where
every structural law above is enforced, so a bundle that compiles is a
bundle whose review gate is unavoidable, whose aggregates match their
declared results, whose conditions are all in the vocabulary, and whose
composition markers all describe something real. It is also where every
seat's capability plan is judged whole, by the composer the launch uses;
`brokkr doctor --bundle` compiles the bundle in its realm and reports
that result, and never promises a combination the composer would refuse
([provider adapters](provider-adapters.md#native-capabilities)).

## See also

- [driver-authoring.md](driver-authoring.md) — what goes behind
  `driver.command` when it is not a built-in adapter.
- [versioning.md](versioning.md) — which of these shapes are frozen.
- [decision 0004](../decisions/0004-strict-condition-evaluation.md) —
  strict condition evaluation.
- [decision 0006](../decisions/0006-bounded-attempts-and-deadlines.md) —
  attempts and deadlines.
- [decision 0007](../decisions/0007-input-provenance.md) — input
  provenance.
- [decision 0017](../decisions/0017-composable-recipes.md) — composition.
- [decision 0022](../decisions/0022-reforging.md) — the reforging ladder.

### Admission of a run-level gate entry

Decision 0094 lets an operator request `--enter <phase>` on any
recipe, without an overlay or a manifest change. The compiler checks six
facts in order: the phase exists and is nonterminal; its name fits the
bounded identifier grammar; every written driver site is gate-class; the
protected review phase is unavoidable from it (or is the entry itself);
forward rulings reach no work seat; and reachable seats, ruling groups and
dialect steps do not require an absent strategy or change source. A refusal
names the first witness and the entries admitted in table order. A reached
ruling group holding any `strategy_in` ruling is refused, whatever its other
rulings rule. So is a group reading above zero the visits of a phase no road
from the entry reaches without a positive count guarding it.

A selector can supply a `default` body when entry skips triage. Judges in
a panel must each declare gate class; putting a gate chief after work-class
review positions does not make the whole seat a gate. Dialect steps count
by their written class even if the dialect supplies no executable step.
An entry at triage supplies the strategy source, and entry at a declared
change source covers later dialect steps. Implement is reached only by
a return. Entry at the protected phase is the operator's explicit word
to omit earlier gates; entry after it, such as ship, is refused if a path
can then ship without review. Landing's classify fork and review-first's
forced crew remain recipe data.
