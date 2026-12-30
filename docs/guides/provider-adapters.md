# Provider adapters

A provider adapter is **data**, one file per provider in `adapters/`:
the driver invocation, the abstract→concrete model mapping, how tool
permissions and MCP servers are expressed, and — the load-bearing part —
which of those the provider **cannot** express, written as the explicit
string `"unsupported"` rather than left to be inferred from an empty
map. Adding a provider or a model is a file edit, not a release.

A built-in driver is spelled `["{brokkr}", "driver", "<kind>", …]` with an
optional `--` directly behind `<kind>` (the one spelling the engine's reader
recognizes), with the kind written directly in the adapter's `driver` array
rather than supplied or altered by a flag, an argument, or expansion —
`library compile` refuses a bundle where composition changes the driver
reading, and likewise refuses an inline seat dispatching a built-in driver
when a library adapter of that kind's name declares a `driver` that reads
differently. Any other spelling of the `driver` verb — such as
`["{brokkr}", "driver", "--", "<kind>"]`, or two leading `--` escapes on an
adapter whose payload drops the second — is refused when the seat starts
before any harness launches, file is written, or protocol line is emitted
([#1481](https://github.com/feedback-loop-ai/brokkr/issues/1481)).

`brokkr doctor` reports what each adapter can actually reach on this
machine, and refuses to guess about the rest:

```
$ brokkr doctor
warn     claude: 2.1.251 (Claude Code) · serves fable (claude-fable-5-2), haiku (claude-haiku-4-5-20251001), opus (claude-opus-5-5), sonnet (claude-sonnet-5-5) · observed 2.1.251 differs from measured 2.1.287, 2.1.308, 2.1.316 (same major, compatible)
warn     codex: codex-cli 0.177.1 · serves astra (gpt-6.3-astra), luna (gpt-6-luna), sol (gpt-6.2-sol), terra (gpt-6.1-terra) · observed 0.177.1 differs from measured 0.164.0, 0.166.0 (same major, compatible)
warn     dsh: 0.1.5-rc.2 · serves flash (deepseek-flash), glm (dashscope/glm-5.2), … · composite a64fcd6d048603ecb1767b229fa0fb6a30d9ae7cda92a47cdc82360d9ee3ddd1 plugin 074d1b111148cd3f1770a5afc23e1589fbef61cc940c49385e97da8117e2eda5 (no declared wrapper_digest) · observed 0.1.5-rc.2 differs from measured 0.1.5-rc.1, 0.2.1-rc.2 (same major, compatible)
warn     lanetally: binary 'claude-lanetally' not found — seats resolving to this provider will fail to spawn …
ok       boundaries: namespace (bubblewrap 0.11.0) · container · harness · open offered; seatbelt built by slice (ii) of decision 0046 ruling 6 (sandbox-exec not on PATH)
```

A model entry in `models` may be an object carrying `"id"` alongside an
optional `"min_cli_version"` (a plain major.minor.patch floor, with an
optional `"measured"` note; proposed decision 0185). When the installed CLI is
older than a model's floor — or when its `--version` output cannot be read or
compared against that floor — `brokkr doctor` emits a warning naming the alias,
concrete model id, floor and observed reason (for example `warn     codex:
astra (gpt-6.3-astra) needs CLI 0.177.1 or later (installed 0.174.0)`) without
failing health.

A binary that is there but refuses its version probe is not reported as
missing: its line names the path it was found at and how the probe ended,
with the first line it wrote on standard error, for example `binary
'claude-lanetally' found at '/home/op/.local/bin/claude-lanetally', and its
version probe exited 1: REFUSE: …`. Only a binary that is not found gets
the adapter's install hint.

The `dsh` line also reports the **composite** the adapter's own seam
resolution reads (`BROKKR_DSH_BIN` or `dsh` on `PATH`,
and `$DSH_HOME` or `$HOME/.dsh`): the canonical composite digest, the
plugin component, and whether it equals, differs from or has no declared
`wrapper_digest`. It is informational while no `supported` shape declares
one, and a warning once one does and the installed home differs or is
unreadable — an operator deploying the pair can see the digest their home
must reproduce instead of reading an unexplained `unverified-harness`
decline. It reads package metadata, the profile manifest, lock, plugin
and patch files and spawns only the `dsh` and `node` version probes; it
opens no seat's gate and grants no exemption from the current-restriction
proof.

The **version and the composite come from one resolved installation.**
The seam is resolved once and the `--version` probe runs on the
executable it selected, so a `BROKKR_DSH_BIN` override moves both halves
of the line together. Until task 8.8(c) closed this, doctor probed the
bare declared `dsh` on `PATH` while the composite followed the override,
and the line could report a version from one install beside a digest from
another. An executable the seam selected that does not answer is reported
as missing by that name; no `PATH` decoy is tried in its place, and no
composite is computed for an installation this machine could not reach. A
failed `$DSH_HOME` is the other way round: it is a named composite
failure that leaves the version visible, never evidence that the binary
is missing.

Resolving the seam once means resolving it the way the child would —
the platform's rule and nothing else. On Linux and macOS, the supported
hosts (decision 0063), a program is a path if and only if it contains `/`; a backslash, a drive-like spelling, an extension
or a space is an ordinary filename byte, so an override spelled
`C:\Tools\dsh.exe` is a NAME searched on `PATH`, never a file in the
working directory. A bare name is searched along `PATH` under the
spawning rules: an entry that is empty names the working directory, and a
candidate that is present but not executable is walked past rather than
taken — so a non-executable `A/dsh` sitting ahead of a real `B/dsh`
cannot pair B's version with A's digest. With no `PATH` in the
environment at all, the C library's own default search path is consulted,
exactly as `execvp` does: a name that sits there is selected, a name that
does not is reported as missing from that default search, and the
working directory is never searched. The line then names the FILE the
search chose, not the word that was looked up; a name that resolves to
nothing keeps its declared spelling, so a missing provider still reports
what was looked for.

One thing is refused rather than guessed: a candidate whose loading
prerequisite cannot be established without executing it. A script naming
an interpreter that is missing, an interpreter whose own dynamic loader is
missing, or a native image whose loader is missing is walked past by the
kernel at `exec`, so a spawning child would run the next entry; doctor
does not run either. It refuses at that candidate, names the missing
interpreter or loader, and probes nothing, because a version probe that
discovered the obstruction first would already have executed a guess.

The executable is run as the search found it — the candidate path, under
the name that was looked up — and never as the canonical file behind it:
the file is the installation's identity, and the invocation is what a
child of Brokkr would actually run. A `dsh` that is the platform's `env`
utility under another name is refused at selection for that reason,
because what `env` does under a name that is not its own differs between
implementations and is not established without executing it. So is an
`env` launcher whose `#!` line names no program: the kernel hands `env`
the launcher itself, which would run it again without end.

Where the composite cannot be read, the line says which component
refused and keeps the declaration context without inventing a comparison:

```
warn     dsh: 0.1.5-rc.2 · serves … · composite unreadable: the DSH layout is unreadable: bundle 'dsh-plugin-cli-session' does not resolve: no package.json found (declared wrapper_digest <digest>; comparison unavailable)
```

The home's profile and pnpm lock are read BEFORE anything is executed. A
lock that is there and is refused — malformed, over the size bound, not a
document YAML reads — stops the line before the version probe and before
the Node probe, so neither program runs for it. The executable was
selected and is not missing, and the line says exactly that:

```
warn     dsh: binary '<selected path>' selected and not probed · serves … · composite unreadable: pnpm lock is unreadable: pnpm lock exceeds 8388608-byte limit (declared wrapper_digest <digest>; comparison unavailable)
```

A home, profile or lock that is not found at all is a different fact: the
executable's availability does not depend on it, so the version is still
reported beside the reason no composite could be read.

The digests in the sample above are the **measured-fixture** values: what
the sole Rust producer computes over the recorded rc.2 inputs — the
311,184-byte hidden npm lock, the 1,982-byte profile pnpm lock, the
217-byte profile patch and the six committed plugin files — materialized
at D6's locators in
`crates/brokkr-drivers/src/adapters/composite/tests.rs`. They are a
fixture result, not a reading of a retained home: task 10.7's doctor
recording on the live pair, and the `wrapper_digest` declaration that
would follow it, are both still pending.

The `boundaries` line (decision
[0046](../decisions/0046-the-boundary-is-named.md) ruling 2) names what
this machine can put between a boxed seat's hands and itself. A boundary
is **offered** when `run`, `resume` and `runs rerun` would start a bundle under
it here: `namespace` needs bubblewrap on `PATH` (0.11 or newer for an
overlay bind), `container` runs inside an outer container without nested
`bwrap`, `docker`, or `podman` (refusing on unverified non-container hosts
unless explicitly attested, decision 0142), and `harness` and
`open` are offered everywhere because they need nothing of Brokkr's. A
boundary is **ready** only once the tree has built it, and the line says
which slice does: `seatbelt` (slice ii) is named by the decision and
refuses at start today whether or not `sandbox-exec` is found — the
tool's presence is reported so the operator knows what the slice will
find, not as an offer. The realm's word is judged against
this line before any journal row is written, naming the seats that
declare hands and the tool or slice they wait on. `brokkr doctor
--bundle <dir>` compiles in the discovered realm, so its `hands` line
judges the bundle's sites against the realm's boundary, not against a
default.

The built-in adapters are reachable directly as
`brokkr driver <claude|lanetally|codex|dsh|exec> -- <extra args>`, which
is exactly how a bundle names them.

The `dsh` adapter reaches two provider routes through one grammar. A
bare id (`deepseek-flash`, `deepseek-v4-pro`) is DeepSeek's own API,
keyed by `DEEPSEEK_API_KEY` in the engine's launching environment; a
`dashscope/<id>` lane is Model Studio's Token Plan catalogue
(`deepseek-v4-flash-0731`, `qwen3.8-max`, `glm-5.2`, …), keyed by
`DASHSCOPE_API_KEY`, and needs that provider route declared in the dsh
headless profile's own patch layer (`$DSH_HOME/profiles/headless/cordis.patch.yml`).
The driver turns `--model <lane>` into the one-seat overlay dsh's
launcher reads; neither key ever enters argv, the recipe, or the
journal. A custom route's model entry must also state its own
`reasoningEfforts`, because dsh resolves an entry without them against
its installed catalog for the same provider key and ships none for
`dashscope`: left unstated, the model materialises as non-reasoning and
any pinned `--effort` is refused at start. `recipes/research-dsh`, a
Brokkr-only recipe (decision 0087 ruling 5), states `low`, `medium` and `xhigh` for `qwen3.8-max`, the levels dsh's
own Qwen catalog lists, and pins `xhigh` (decision 0035, second
addendum).

The `glm-flash` alias pins `spark-glm/GLM-5.3-Flash-EXL3`, a vLLM
on the operator's DGX Spark, keyed by the same
`SPARK_API_KEY` placeholder as the `spark` route — the server checks
no key, but the route requires one to be named. Verified 2026-09-16
with a headless turn: the endpoint lists the model at `max_model_len`
700000, returns OpenAI-style `reasoning` deltas (parsed beside
`reasoning_content`) and native function tool calls, and refuses a
pinned effort (`UNSUPPORTED_REASONING_EFFORT` on `low`), so the
model entry states no `reasoningEfforts` and seats on this lane pin
none. Capacity is the shared KV figure, not a default: 700k across
4 concurrent sessions, so the window is capped at 200000 with
`maxTokens` 32768, and compaction measures against that cap
(`thresholdRatio` 0.8, so it fires at 160k — four seats at the
trigger together hold ~640k — with `retainRatio` 0.16).
`recipes/night-shift` and `recipes/wager-harness-dsh`, both Brokkr-only,
pin their dsh
implement lanes to this id with no effort (the operator's ruling of
2026-10-04, [#532](https://github.com/feedback-loop-ai/brokkr/issues/532)),
so both run only on a host serving the `spark-glm` route.

The `studio-flash41` and `glm53` aliases pin `dashscope/deepseek-v4.1-flash`
and `dashscope/glm-5.3` on the Model Studio route. Both ids appeared in
the endpoint's own catalogue (`GET /compatible-mode/v1/models`) on
2026-09-21 and each was verified that day with a chat completion, which
returned DeepSeek-dialect `reasoning_content` like the route's other
models. They stand beside `studio-flash` and `glm` rather than replacing
them: a recipe that pins the older id keeps its digest, and moving a seat
to the newer model is a ruling of its own. Neither entry states
`reasoningEfforts` yet, so a seat on either pins no effort until a level
table is measured (see the `qwen-max` note above). All three new lanes —
these two and `glm-flash` — sealed a result through `brokkr driver dsh`
on 2026-09-21 with no effort pinned.

The `qwen4-max` alias pins `dashscope/qwen4-max` (Qwen 4.0 Max) on the
Model Studio route as a work model and review-panel member; `judges`
stays empty, `trust_tier` stays `untrusted` and `dashscope` stays
`uncontracted` by silence, so a gate seat naming it is refused like any
other `dsh` model. The shipped adapter declares no route overlay or
endpoint for `dashscope`. For the route to serve this model, an
operator's dsh needs the `dashscope` provider row in `llm-pi-ai`, the
key by name (`apiKeyEnv: DASHSCOPE_API_KEY`), `compat` (`thinkingFormat:
qwen`, `supportsDeveloperRole: false`, `supportsReasoningEffort: true`),
and the `qwen4-max` model row with its three measured `reasoningEfforts`
levels (`low`, `high` and `xhigh`, measured 2026-11-16 and 2026-11-19).
[`docs/evidence/adapters/dsh-hands-1277/overlay-base64url.yml`](../evidence/adapters/dsh-hands-1277/overlay-base64url.yml)
is the measured example; the endpoint it names is one operator's,
evidence rather than a default. A seat that pins a level the model row
does not declare behaves by where the check lives: `adapters/dsh.json`
declares the adapter-wide vocabulary `low`, `medium`, `high` and `xhigh`,
so an agent seat pinning `max` is refused at compile (outside that
vocabulary), while an inline seat pinning `--effort max`, and any seat
(agent or inline) pinning `medium`, compiles — compile checks an inline
`--effort` only as one bounded word and `medium` is in dsh's
adapter-wide vocabulary — passes `brokkr doctor` silently (doctor does
not check per-model `reasoningEfforts`), and is refused at start by
`dsh` (`UNSUPPORTED_REASONING_EFFORT`). Not measured: a run of
`qwen4-max` from the shipped adapter alone (the composed configuration
dump in [`dsh-hands-1277`](../evidence/adapters/dsh-hands-1277/README.md)
and the completed keyed turn
[`dsh-hands-0-2-2.md`](../evidence/adapters/dsh-hands-0-2-2.md) records
both came from a library of their own); macOS; and any `dsh` model-row reasoning
level other than `low`, `high` and `xhigh` (the linked overlay records
direct API probes at `medium` and `max` as well, matching Model Studio's
mapping of `medium` to `high` and `max` to `xhigh`, so the `dsh` model
row declares only the three distinct levels).

The `flash` alias pins `deepseek-flash` on DeepSeek's own API: the name
DeepSeek's [pricing page](https://api-docs.deepseek.com/quick_start/pricing/)
gives DeepSeek-V4.1-Flash, and dsh's own default model. The earlier
`flash-experiment` alias (`deepseek-v4.1-flash-expires-on-0910`) is removed
because the beta expired. The retired `deepseek-v4-flash` name is no longer
pinned either. On 2026-09-25, completions against DeepSeek's API under both
old names answered as `deepseek-flash`.

The same adapter reaches Muse Spark 1.3 through OpenRouter
(`https://openrouter.ai/api/v1`, OpenAI-compatible, Meta as the sole
upstream at Meta's own prices) as two routes that share one endpoint
and one key name, `OPENROUTER_API_KEY`: `meta/meta/muse-spark-1.3` and
`meta-contributor/meta/muse-spark-1.3-contributor`. They are two
routes because the model id is the terms — the bare id is not used to
improve Meta's products, the contributor id is, at roughly a twelfth
of the price — and egress is a property of the route (decision 0036),
so the two must be tellable apart by prefix. The route is the first
segment only; the second `meta/` is OpenRouter's name for the model.
Neither is ruled `contracted`; both are `uncontracted` by silence.
Muse Spark always reasons, so the adapter's `efforts` carries `xhigh`
for it and the profile row declares no `off` level. A seat's `--effort`
reaches the wire on both dsh releases. The driver writes it on the
overlay's `agent-default-model` row, which dsh 0.2 reads, and into a
settings document of the seat's own, which dsh 0.1 reads over its
composition and over the route's `reasoning:` default (decision 0035
addenda of 2026-09-05 and 2026-10-17). The request header echoes the
level back into the record. A level the header marks as the adapter's
default (`adapterDefaults.reasoningEffort: true`) is never recorded as
the seat's. The reasoning itself comes back
encrypted, so the record carries its signature and no text.

A key taken from the launching environment is the one channel that
moves no digest and reaches no journal row. It is not forbidden, but an
adapter may name it — `"credentials": {"<route>": "<VARIABLE>"}`, a
name only — and then `brokkr doctor` warns, by route, whenever that
variable is satisfied from the process environment rather than bound by
a seat (decision
[0036](../decisions/0036-egress-is-a-property-of-the-route.md) ruling
5). `brokkr doctor --bundle <dir>` asks whether any seat of that bundle
declares the name in its `secrets`, because a name sitting in the
bindings store that no seat binds is handed to no driver and the
launching shell's copy is what the provider reads. Store membership is
still necessary — a name a seat declares and the store cannot answer for
is bound to nothing either, and doctor says which of the two halves is
the one missing. Without a bundle to inspect it falls back to store
membership alone and says so in the line, naming whether you passed no
bundle or one that would not compile (decision
[0040](../decisions/0040-the-flag-is-always-read.md) ruling 4).

The route names in `routes` and `credentials` are whatever a concrete
model id may begin with — ASCII letters of either case, digits, `-`,
`_`, `.` and `:`, never `/` — so `us.east` and `openai_compat` are
routes an operator can rule on (decision 0040 ruling 5). And the route a
seat's argv names is read on the flag the adapter declares in
`model_flag` AND on `--model`: the same string is one read, a concrete
pin on either names the route, and two pins naming different ids are
refused naming both flags (ruling 1). A short declared flag (`-m`)
carries its value attached in the getopt way, so `-mspark/x` is a pin
whose value is `spark/x`; a long one has only `--model x` and
`--model=x`, and `--model-fallback` is a different flag every reader
walks past (ruling 2).

Looper-bound runs start with `brokkr run --dispatch <forge-dispatch-v2.json>`.
The immutable dispatch is sealed into the v2 run manifest and therefore travels
with `brokkr journal export`. `brokkr bridge --run <id> --looper-url <url>` tails only the
verified public store API and synchronizes ordered evidence plus fenced commands;
it reads its bearer credential from `LOOPER_API_KEY` (or `--token-env`), never
from a command-line value or the journal.

### The route rulings

A route's class is the operator's ruling, not a fact the data can
prove (decision
[0036](../decisions/0036-egress-is-a-property-of-the-route.md)), so
this table is the one literal list of them, each with the date it was
ruled. `every_classed_route_is_a_dated_ruling_in_the_guide` in
`crates/brokkr-runtime/tests/library_data.rs` holds every adapter's
`routes` to exactly these rows: a route classed in an adapter file and
missing here fails, and so does a row whose class the file no longer
declares. A route no row names is `uncontracted` by silence.

| Adapter | Route | Egress | Ruled |
|---|---|---|---|
| `dsh` | `spark` | `local` | 2026-09-03 |
| `dsh` | `spark-glm` | `local` | 2026-09-16 |

### A route's overlay declaration

An adapter may declare a route's overlay once, on the route itself, beside
its egress class (decision
[0056](../decisions/0056-same-instance-session-resumption.md)'s
2026-09-14 note as amended; issue #1052 ask 2). The string form every
adapter already writes stays valid and unchanged; the object form adds the
overlay:

```json
{
  "routes": {
    "spark-glm": {
      "egress": "local",
      "overlay": {
        "file": "overlays/spark-glm.yml",
        "sha256": "<64 lowercase hexadecimal characters>"
      }
    }
  }
}
```

When one measured route carries several models, each with its own
one-model overlay file, the object form may declare per-model `overlays`
instead of a single `overlay`:

```json
{
  "routes": {
    "dashscope": {
      "egress": "uncontracted",
      "overlays": {
        "glm-5.4": {
          "file": "overlays/dashscope-glm-5.4.yml",
          "sha256": "<64 lowercase hexadecimal characters>"
        },
        "qwen3.8-max": {
          "file": "overlays/dashscope-qwen3.8-max.yml",
          "sha256": "<64 lowercase hexadecimal characters>"
        }
      }
    }
  }
}
```

An object route entry carries `egress` and exactly one of `overlay` or
`overlays`. Under `overlays`, each key is the model's id on that route —
the concrete pin after the route's own leading segment (`dashscope/glm-5.4`
on route `dashscope` has the key `glm-5.4`) — and must be a plain model id
(1 to 80 characters, starting with an ASCII letter or digit, followed by
ASCII letters, digits, `.`, `_` or `-`). A route name stays what the
driver measured: per-model `overlays` lets one measured route carry
multiple models without inventing new route names, and each overlay file
still names one model (the pinned id).

`file` is relative to the adapter file's own directory, may hold no `..`
component, and must resolve — through symlinks — inside that directory to
a regular file within the route overlay's byte bound. `sha256` must be
exactly 64 lowercase hexadecimal characters and equal the file's digest.
Only an adapter whose driver admits a route overlay may declare one: `dsh`
today. Load refuses, naming the adapter, the route and the field (and the
plain model key for an entry under `overlays`) and never a path, a digest,
a file's content or an invalid key: an unknown route or overlay key; a
missing `egress`, `overlay`, `file` or `sha256`; both `overlay` and
`overlays` on the same route; an `overlay` or `overlays` that is not an
object; an empty `overlays` object; a key under `overlays` that is empty
or not a plain model id; an absolute or `..` path; a path that resolves
through a symlink outside the adapter's directory; a missing file or one
naming a directory; an over-bound file; a malformed digest or one that
differs from the file's; and any adapter dispatching a driver other than
`dsh`.

The engine composes the declared route's overlay (the single `overlay`, or
the hired model id's entry under `overlays`) as one `--patch` on a seat
whose concrete model resolves through that route, spelled relative to the
run's working directory, and binds it to the declared digest. Because an
adapter's `models` is a catalogue, an alias on a route with `overlays` may
have no entry there and the adapter still loads; however, any seat that
hires such a model (anywhere in its model chain, primary or fallback) is
refused where it is composed, naming the adapter, the route and the model,
and never composes without a `--patch` or borrows another model's entry.
The driver still reads the file once, requires digest equality, validates
the closed grammar and checks the pinned provider and pinned model. The
library must sit inside the run's tree: a declared file outside the
working directory binds nothing, and the driver refuses the start with
`PatchUnbound` rather than running without the overlay it was told to
carry. A seat composed with both a declared overlay and an authored
`--patch` refuses at compile, naming both; no precedence is invented.

### The alias catalogue

Installed adapter aliases and those in the Grok Build, Muse, pi and opencode examples form
the catalogue (the operator's ruling of
2026-10-07, #360): an alias lists what a harness can reach, and it may
stand unhired. Every alias an adapter maps is either hired by an agent
under `agents/` or listed here: kept on offer for a recipe's inline seat
or an operator's own, with no library office behind it (decision
[0071](../decisions/0071-the-architectural-principles.md) ruling 6). An
alias the provider has withdrawn, such as the expired
`flash-experiment`, is removed rather than catalogued, and no recipe pins
an id its adapter does not declare (#264).
`every_alias_is_hired_or_catalogued` in
`crates/brokkr-runtime/tests/library_data.rs` holds this table to the
adapter files and the library in both directions: an unhired alias
missing from its row fails, and so does a listed alias that an agent
now hires or the adapter no longer maps.

| Adapter | Aliases no shipped agent hires |
|---|---|
| `claude` | `haiku` |
| `codex` | `luna`, `terra` |
| `dsh` | `glm`, `glm53`, `muse`, `pro`, `qwen-flash`, `qwen-max`, `qwen-plus`, `qwen36-flash`, `qwen37-max`, `qwen4-max`, `spark-flash`, `studio-flash`, `studio-flash41`, `studio-pro` |
| `lanetally` | `fable-tallied`, `opus-tallied`, `sonnet-tallied` |
| `muse` | `muse-ember-1-0`, `muse-ember-1-1`, `muse-spark-1-2`, `muse-spark-1-3`, `muse-wonder-1-0` |
| `opencode` | `opencode-deepseek-flash`, `opencode-deepseek-v4-pro`, `opencode-gemini-helium`, `opencode-gemini4-carbon`, `opencode-gemini4-hydrogen`, `opencode-gemini4-neon`, `opencode-glm54`, `opencode-qwen4-max` |
| `pi` | `pi-deepseek-flash`, `pi-deepseek-v4-pro`, `pi-gemini-helium`, `pi-gemini4-carbon`, `pi-gemini4-hydrogen`, `pi-gemini4-neon`, `pi-glm54`, `pi-qwen4-max` |
| `grok` | `grok-47`, `grok-47-fast`, `grok-46`, `grok-45` |
| `vibe` | `vibe-mistral-5-flash`, `vibe-mistral-5-nano`, `vibe-mistral-large-4` |

Adding an alias is therefore an edit to its adapter file and, until an
agent hires it, to its row above. An adapter file is bundle data, so
the edit also moves the witness digest of every pinned bundle that
resolves a seat through that adapter; re-pin them with one command and
commit the rewritten `crates/brokkr-runtime/tests/witnesses.json`
beside the change:

```
BROKKR_BLESS=1 cargo test -p brokkr-runtime --test it witness_digests::
```

### The provisional tier

A new model, on a new harness or an existing one (a dsh route
included), starts provisional (decision 0075 ruling 5). Its
`models` entry names the concrete id and the tier together:

```json
"models": {
  "opus": "claude-opus-5-5",
  "newcomer": {"id": "claude-newcomer-1", "tier": "provisional"}
}
```

An entry that declares no tier, a bare id or an object without `tier`,
is promoted, which is every model shipped today. A provisional model
may hold only the offices, agents by name, that the world's
`realms.json` lists under `provisional_offices` (`forge.realms/v7`),
and never a gate, whatever the list says. The compile refuses any seat
whose chain reaches it otherwise, on any fallback link, naming the
seat, the link, the model, the adapter and the rule that fired. The
tier belongs to the concrete id, not to one adapter's entry: a seat
that reaches the id through another adapter, or under another name, is
judged as if it hired the provisional entry. An inline command names no
agent, so it holds no office. Once any adapter declares a provisional
model, every inline model seat must pin, on its adapter's model flag,
an id its own adapter declares: a pin that cannot be read as one id, no
pin at all, and an alias or id the adapter does not declare are each
refused, since any of them may reach the provisional model. A driver
that declares no model and takes none, such as `exec`, is not judged.
`brokkr doctor` prints one `provisional` line per such model with the
offices it may hold. Promotion is data only: remove `"tier":
"provisional"`, or rewrite the entry as its bare id. Pricing a new
model before its first seat is LaneTally's unpriced audit, not this
check.

### Qoder CLI, a provisional harness

Qoder CLI is the first provisional harness (#1178), onboarded under
decision [0075](../decisions/0075-harness-onboarding-in-a-day.md) at
level 1, the controller's ruling of 2026-11-20. Level 1 is an adapter
and a driver, `brokkr driver qoder`, and nothing else. Level 2 (#1234)
keeps the session under an engine-owned `--config-dir`, confirms the
provider's `session_id` and model, rejoins a provider-confirmed offered
root and reads the kept `qoder-session` transcript. Level 3 (#1235)
adds boxed hands: the seat is unboxed where its site does not box hands,
and boxed where it does ([boxed hands](#qoder-boxed-hands) below). It is
never a judge or a gate. Every model it serves is provisional, so it
holds only the offices `realms.json` lists under `provisional_offices`.
Every figure behind it was measured by hand on Qoder CLI 1.1.92 and
1.1.95 ([the first record](../evidence/adapters/qoder-cli-1-1.md)) and on
1.2.1 ([the level-2 record](../evidence/adapters/qoder-cli-1-2.md)),
because `brokkr system probe harness` does not know Qoder.

The adapter ships as an example, `docs/examples/adapters/qoder.json`.
`brokkr init` does not write it. To use it, copy it into your world's
adapters directory. Its provisional models tighten that world's inline
model seats (above): each one must then pin an id its own adapter
declares. It is not in the repository's `adapters/` directory, so its
aliases are not in the catalogue above:

| Alias | Qoder model |
|---|---|
| `qoder-fast` | `Fast` |
| `qoder-qwen4-max` | `Qwen4-Max` |
| `qoder-glm53` | `GLM-5.3` |
| `qoder-deepseek4-pro` | `DeepSeek-V4-Pro` |
| `qoder-kimi31-pro` | `Kimi-K3.1-Pro` |

`Auto`, `Ultimate`, `Efficient`, `Sonus` and `Cantus` are left out,
because the CLI does not say which model stands behind them. The model
flag is `-m`. The efforts are `low`, `medium`, `high`, `xhigh` and `max`,
on `--reasoning-effort`.

**The launch.** Without a kept root (level 1), unboxed, the driver runs
`qodercli -p --output-format stream-json --no-session-persistence
--permission-mode accept_edits`, then the seat's pin, effort and tool
grants, then `--strict-mcp-config --mcp-config <file>
--setting-sources ""`, then `--tools Read Edit Write Glob Grep Bash
--disallowed-tools mcp_call,mcp_get,mcp_list`. The prompt goes on stdin.
The file is the engine's MCP document, written for the turn alone and
removed after it; unboxed it names no server, so the MCP meta-tools are
denied. A boxed launch differs in exactly its permission mode, its grant
and its tool list ([below](#qoder-boxed-hands)).
With a kept root, the same launch carries `--config-dir <kept root>
--session-id <UUID>` on a cold turn or `--config-dir <kept root>
--resume <UUID>` on a warm turn in place of `--no-session-persistence`.
Without `--tools`, Qoder keeps its 34-tool default, which
includes `Agent`, `Workflow`, the cron tools and the web tools. Web
tools are never offered at level 1. Tool grants are one `--allowed-tools`
value of comma-separated `Bash(<command>:*)` patterns. Any other
argument, a doubled one, or a seat with no `-m` pin is refused before
the CLI starts. So is a pin that is not a plain model id: 1 to 80
characters, the first an ASCII letter or a digit and each other an
ASCII letter, a digit, `.`, `_` or `-`. All five models the example
adapter maps are plain ids.

**Kept sessions (level 2).** A qoder seat whose adapter declares
`record_kinds` (`qoder-session`) keeps its session under the engine's
keyed run-local scratch home. The driver stages only the operator's
minimal `~/.qoder` auth files (`~/.qoder/auth.json`, `~/.qoder/credentials.json`, `~/.qoder/token.json`, `~/.qoder/login.json`, `~/.qoder/oauth.json`, `~/.qoder/account.json`, and the browser login
`~/.qoder/.auth/user` with `~/.qoder/.auth/machine_id`) into that
`--config-dir`, owner-only at `0700`/`0600`, never mutating `~/.qoder`,
and adds their credential strings to the attempt's mask. A cold kept
turn passes `--session-id <UUID>`; `system/init` must name that exact
`session_id` and the pinned model; the driver emits `SeatTurn` live on
real observed work (not buffered behind the marker write), syncs its
durable identity/turn marker on clean exit 0 before publishing the kept
session, and records the `qoder-session` transcript under the config
root (`home <config-dir>`, locator `projects/<cwd-slug>/<UUID>.jsonl`
when `<= 80` chars or `<UUID>.jsonl` when longer to satisfy
`seat-record.v9`'s 80-character locator bound). A warm turn passes `--resume <UUID>` and requires
provider `system/init` confirmation of the offered `session_id` and pin,
fresh work in the turn, and never confirms on exit 0 or argv echo alone.
Exit 42 (missing session or duplicate session-id), a mismatched
`session_id` and a substituted model fail closed. Boxed seats keep the
same L3 flags and fail-closed checks beside the kept root. The kept
`<UUID>.jsonl` transcript is read as `qoder-session` in
`brokkr runs transcript`: turns, assistant text, reasoning, tool calls and tool
results, failing closed on malformed or missing files and on a mismatched
session id. The example's `print-work-site` and `print-work-site-boxed`
resume shapes are measured on Linux qodercli 1.2.1 ([the level-2
record](../evidence/adapters/qoder-cli-1-2.md)).

**The served model is the pinned one, or the seat is refused.** Qoder
serves `Auto` in place of a model it cannot serve, and still exits 0.
Its assistant rows name an internal code, such as `fast` or
`qmodel_latest`, not the model. So the driver reads init's `model`, and
a stream confirms its model by exactly one init row that names the pin:

- One init naming exactly the pin confirms the model.
- One init naming another model refuses the seat as substituted. The
  refusal names the pin, and names the served model only if it is a
  plain id. The CLI is stopped before its first turn.
- One init naming no model confirms nothing. The first assistant, user
  or result row stops the CLI. The seat is refused as substituted if
  Qoder's fallback line is on stderr by then, and as unconfirmed if not.
- A second init row refuses the seat, whatever it names, even the pin.
  Every measured Qoder stream carries exactly one.

A seat with no init row is refused too. Qoder's own fallback line on
stderr ("is not available right now; using") also refuses the seat,
wherever its stream stops. Where that line is on stderr, every stop is
refused as substituted, in words saying Qoder reported a fallback on
stderr.

Each row is checked as Qoder wrote it. The shared Claude fold reads only
a copy masked by the seat's secret bindings. A provider refusal it finds
is named by its class alone, a rate limit or any other refusal, with its HTTP
status and retry-after as fields and no word of the provider's text.
A stdout line that is not UTF-8 or not a JSON object stops the CLI and
refuses the seat, an empty line included, because no measured Qoder
stream carries one.

A stop or an identity refusal is a refusal to start only if it comes
before the seat's first turn and before any result was delivered.
Otherwise the seat ends lost: no result is sent, and the driver prints
the refusal's words for the operator. A result is delivered when the CLI
exited 0 on its own with its result written. The row that stops the CLI
may be read after the CLI already exited 0 on its own with its result
written: that CLI delivered, so its seat ends lost. A CLI still running
when the driver stops it at a row did not exit on its own, so it
delivered nothing. Decision 0075's
[2026-11-21 addendum](../decisions/0075-harness-onboarding-in-a-day.md#addendum--2026-11-21-operator-ruled-a-provisional-harnesss-stream-confirms-its-served-model)
rules these semantics.

**Cost.** Qoder bills in credits, and the seat's record keeps them as
credits: Brokkr never converts one to dollars. Each turn's checkpoint
carries its own request's `credits`, `original_credits` before any
discount, `billed_requests` and `context_usage_ratio`, the share of the
context window in use. The session's record carries `total_credits`, the
number of `billed_requests`, the last `context_usage_ratio`, and each
model's credits under Qoder's internal code, such as `fast` or
`qmodel_latest`. A rejoined session's total is the sum of its own turns.
What Qoder's `total_credits` covers after `--resume` is not measured, so
the driver does not read it there. `brokkr stats costs` and `brokkr runs
compare` print credits per seat, per model and for the run. Pricing
credits is LaneTally's job.

**Tokens are unreported.** Qoder CLI 1.2.1 writes every token count, the
context window's size and `total_cost_usd` as 0 on all four of its
surfaces: the JSON stream, the session file, the run logs and the session
telemetry ([the
record](../evidence/adapters/qoder-cli-1-2.md#tokens-and-dollars-are-unreported)).
So a seat's tokens and dollars read "not reported", never 0.

**Refusals.** A signed-out CLI exits 1 with "Not logged in". The seat is
refused, and the refusal says to run `qodercli login`, or to set
`QODER_PERSONAL_ACCESS_TOKEN` under a private `QODER_CONFIG_DIR`. An
option the CLI rejects, such as a bad effort, crashes it with "unexpected
critical error", and the seat is refused in fixed words: "Qoder exited
<code> on an option it refuses". An
account with no credits left is refused as `quota_exhausted`, in the
rate-limit class, so the provider is held as at any limit. The driver
knows it by `error_code` 112, or by HTTP 403 with a `pricingUrl`. If the
credits run out after the seat's first turn, the failed attempt's error
says so. No refusal or error of the driver's
quotes Qoder's stderr. The driver matches each line in the raw stderr
and with its escape sequences stripped, neither one masked. Qoder's stderr
is still recorded as evidence, stripped and then masked.

**Sign in.** Run `qodercli login` once, which keeps the login in
`~/.qoder`. Or give the seat a personal access token: bind
`QODER_PERSONAL_ACCESS_TOKEN` and point `QODER_CONFIG_DIR` at a private,
empty directory. The record names five token variables and exercised
none of them, so a token-authenticated turn is unmeasured.

**A denied tool call** of an unboxed seat is folded as every call is: as a `tool_use` row
under its tool's name. The turn still ends `success`. The seat record
has no field for the denial itself. A boxed seat fails its turn on any
denial instead ([below](#qoder-boxed-hands)).

**MCP isolation.** The compile demands measured ambient MCP isolation
for every shape a seat is served as (SI2, [below](#measured-mcp-isolation)).
Qoder's cold and replacement shapes, without hands and boxed, are
measured on Linux, so a qoder seat compiles there. `--strict-mcp-config` alone still
started the user-scope server, and `--setting-sources ""` alone still
started the project-scope server, so the driver always passes both. On
macOS nothing is measured.

#### Qoder boxed hands

Where a site boxes its hands (decisions 0043 and 0046),
the seat's hands are boxed as a trusted harness's are (decision 0075 ruling 4):
its commands run in Brokkr's box through the engine's `workspace` tool,
served by `brokkr hands serve`. The adapter declares the empty fragment,
`"hands": {"workspace": []}`, because the driver composes the whole
launch, and it declares no `notice`: the engine's own hands paragraph
names the tool `mcp__brokkr__workspace`, which is the `toolName` Qoder's
model passes to `mcp_call`. The boxed launch is the unboxed one with
three things changed, and nothing else:

- `--permission-mode dont_ask` in place of `accept_edits`, so nothing is
  approved that a grant does not name;
- one grant, `--allowed-tools mcp__brokkr__workspace`, the engine's,
  behind the seat's pin and effort;
- `--tools ""` in place of the six tools and the meta-tools' denial: the
  model keeps only `mcp_call`, `mcp_get` and `mcp_list`, through which it
  reaches the engine's server, the only one the engine's file names.

A boxed seat takes no `--allowed-tools` of its own. A grant of Qoder's
own would name a tool the launch does not have, so the seat is refused
before Qoder starts, naming the control and never its value. Its office's
`tools` stay dormant beside its hands, so a compiled seat carries none.

What the box is, and is not. Qoder's own process runs on the host and
talks to its provider from there; the box is around the hands tool's
commands alone. Its native tools are absent because Qoder's own
`--tools ""` leaves them out of its tool list, inside Qoder's own
process, not because a boundary of the operating system stops them. So
the driver checks what Qoder says in init before any of the turn counts:
its `mcp_servers` must be exactly the engine's server, `connected`, and
its `tools` nothing but the three meta-tools. A later Qoder that keeps a
native tool under `--tools ""` lists it there, and the turn fails
instead of running unboxed. The shared major-version guard covers qoder:
a different major version refuses the launch before any qoder process
spawns, while a same-major drift such as an installed 1.1.101 against the
measured 1.1.95 launches unchanged and `brokkr doctor` reports it as a
`warn` row naming both versions, for the controller to re-measure (#1240).

Qoder does not fail closed; the driver does. A server that does not
start is listed `disconnected` in init and Qoder still runs the turn to
`success`, exit 0; the driver stops it at init and refuses the seat,
naming the server and the status it saw. A server that dies mid-turn
gives the model a tool error and Qoder still runs to `success`; the
driver fails the turn at that tool result. That second check rests on
Qoder's own words: a tool result marked as an error whose text is
exactly `Error: MCP server 'brokkr' is not connected`, as the record has
it (`box-server-dies`), and only on the result of an `mcp_call` of the
engine's tool earlier in the same stream: the same words answering any
other call are not this sign. Qoder gives no other sign, so a later Qoder
that words it differently is not caught by this check. The recording also
marks that result `isHardFailure`; one recording does not measure it, so
the driver does not read it.

A model that calls a tool it does not have, one of Qoder's own or an
engine tool it holds no grant for, is recorded by Qoder as a permission
denial, and the turn still ends `success`. A boxed seat fails its turn on
any denial, so a model that probes for a tool it does not have fails its
turn. A boxed turn succeeds only on its own terminal evidence: the
stream's result row, holding `permission_denials` as an empty list. A
stream that ends before its result row, a result row without that member,
and a member that is not a list each fail the turn, saying which, and the
seat's result file is not taken. A failure before the first turn is a
refusal to start; after it, the seat ends lost, as every stop does.
Decision [0115](../decisions/0115-a-boxed-seat-of-a-harness-that-does-not-fail-closed-is-held-closed-by-its-driver.md)
(proposed) records these rules.

Seats compiled boxed are never served unboxed. A boxed qoder seat on a
host or shape the adapter declares no measurement for, macOS today, is
refused when its bundle compiles, whichever way the MCP fence stands,
with the words a missing measured shape draws. The driver refuses the
same seat at launch too, rather than launch it with Qoder's own tools.

### Grok Build, a provisional harness

Levels 1, 2, and 3 add `brokkr driver grok`. Copy [the example adapter](../examples/adapters/grok.json)
into your world's adapters directory. All four models are provisional. A realm may
hire them for unboxed or boxed work or review offices listed under `provisional_offices`.
They cannot hold a judge or gate office. At level 2 (decision 0182), unboxed and boxed
work seats declare `record_kinds` with `grok-session`, keep their engine-owned
HOME under the site's keyed scratch tree (decision 0161), expose
`chat_history.jsonl` to the transcript reader, and confirm `-r <UUID>` rejoins
against preserved pre-turn history and new-turn served models. Changing
between native and boxed hands starts a new session. Seats without a kept
home stay cold with transcript kind `none`.

| Alias | Requested id | Served id | Efforts |
| --- | --- | --- | --- |
| `grok-47` | `grok-4.7` | `grok-4.7-build` | `low`, `medium`, `high`, `xhigh` |
| `grok-47-fast` | `grok-4.7-build-fast` | `grok-4.7-build-fast` | `low`, `medium`, `high`, `xhigh` |
| `grok-46` | `grok-4.6` | `grok-4.6-build` | `low`, `medium`, `high`, `xhigh` |
| `grok-45` | `grok-4.5` | `grok-4.5-build` | `low`, `medium`, `high` |

Sign in to Grok Build on the host. The engine links the operator's
`~/.grok/auth.json` into the private HOME. Only unboxed seats
receive the engine's `~/.grok/config.toml`. The driver looks a bare `binary`
name up in the absolute directories of the host's `PATH`, so an install in `~/.local/bin`
is found; `BROKKR_GROK_BIN` overrides it. The child's own `PATH` stays
`/usr/bin:/bin`. The child receives
an engine-built environment and no parent API keys. The driver sets all eighteen
compatibility switches to zero. The `GROK_CLAUDE_*_ENABLED`,
`GROK_CURSOR_*_ENABLED` and `GROK_CODEX_*_ENABLED` families each cover skills,
rules, agents, MCP servers, hooks and sessions. The driver sets `GROK_TELEMETRY_ENABLED=0`,
`DISABLE_TELEMETRY=1`, `GROK_TELEMETRY_TRACE_UPLOAD=0`,
`DISABLE_ERROR_REPORTING=1` and `GROK_DISABLE_AUTOUPDATER=1`.

The driver supplies the prompt in a file and starts Grok Build in an
untrusted workdir. It passes the workdir's AGENTS.md as rules if present,
with a 64 KiB limit. It disables memory, subagents and native web search.
The engine HOME and the untrusted folder keep user and project MCP
servers out of cold, replacement and resumed turns. When the engine supplies
`scratch_dir`, the prompt file, temporary directory and any disposable HOME
are staged inside it.
Without `scratch_dir`, they are staged in a private temporary directory
under `/tmp`, as opencode and pi stage theirs; an unboxed seat can still
read that directory through `HOME`.
The fail-closed `PreToolUse` hook invokes the engine's own binary and
answers `deny` with a reason on every unreadable or malformed event. It
leaves an event member it does not know unread.
It shares one admitted-tool table with the stream decoder and admits only
the local workspace tools whose `stream-json` call
shape is recorded (`read_file` with an optional `offset` and `limit`,
`search_replace`, `write`, `grep`, `list_dir`, and
`run_terminal_command` against granted literal prefixes without shell
operators) after validating each `toolInput` against its recorded schema.
Tools without a recorded call shape (`todo_write`,
`get_command_or_subagent_output` and `kill_command_or_subagent`) and every
other tool are denied by name, as is any unrecorded input key (including
`command` on a native tool). A denied call becomes a tool error and the
model can continue the turn.

The driver checks the requested effort before starting Grok Build and
reports no confirmed effort. It accepts only the level 1 `stream-json`
format and the level 1 `error` envelope (requiring `cwd`), refusing
`streaming-messages-json` and `--output-format json` rows. It requires a
final successful `result` row, one consistent session id across the turn,
recorded row and serialized-argument schemas at every depth, non-negative
integer token counts, and matching model mentions in `system/init` and each
assistant item of that session's history. An unfinished stream, any
unadmitted tool start or completion (refused at that row before any
checkpoint), a session switch or a different model refuses the turn. The
`stream-json` result row supplies token usage (no USD cost field is
emitted in `stream-json`). Input tokens include cache reads, and cache
writes are reported separately. The observed `grok-4.6-build` side call during
title generation is absent from usage and makes the totals an
undercount.

For a boxed seat (level 3, decision 0184), the driver omits `--always-approve`
and the `PreToolUse` hook, refuses `--allow-bash`, stages a per-run `--agent`
file declaring only the `brokkr` `hands serve` MCP server, and launches with
`--tools search_tool,use_tool` and `--allow MCPTool(brokkr__*)`. The hands
prompt directs the seat to `brokkr__workspace` through `search_tool` and
`use_tool`. The decoder admits only those two gateway tools (with `use_tool`
restricted to `brokkr__workspace`), and post-turn verification refuses any
turn whose `events.jsonl` records `mcp_server_failed` or fails to confirm a
clean `brokkr` connection, or whose `tool_definitions.json` does not offer
exactly `search_tool` and `use_tool`. On rejoin the driver verifies the
saved event length and SHA-256 before launch, checks the prefix again
after exit and requires fresh connection and initialization events in the
appended bytes. A cold fallback retains the boxed restrictions.
[Grok Build 1.0.106 record](../evidence/adapters/grok-build-1-0.md)

### Muse Code, a provisional harness

Copy the [example adapter](../examples/adapters/muse.json) into the world's
adapters directory. Set `binary` and all six `measured_on.binary` fields to the path of the
versioned `muse-bin-<version>` that Meta's launcher installs. The launcher checks hourly and can update both
itself and the binary. A bare name such as `muse-bin-<version>` is looked up on
the host's `PATH`, and `BROKKR_MUSE_BIN` can override the adapter's binary.
Register the work or review office under `provisional_offices`. Brokkr
stages Muse's private HOME in host temporary storage under `boundary: namespace`
and for boxed container seats, even when the runtime supplies scratch.
For an unboxed seat under `boundary: container`, enable
`"workspace_scratch": true` in `.brokkr/container.json` or
`$XDG_CONFIG_HOME/brokkr/container.json` to stage HOME in the workspace.
The runtime then supplies `scratch_dir` under
`<workdir>/.brokkr/work/scratch`. All five aliases are provisional and gates refuse them.
The adapter keeps a work site's Muse data under its keyed
engine home. The local reader shows the committed messages, reasoning summaries
and tool exchanges in `$XDG_DATA_HOME/muse/sessions/YYYY/MM/DD/<id>/session.jsonl`.
An unboxed visit can rejoin with `exec --session-id` on Muse 1.4.28 in the
original directory. Brokkr checks the prior log before passing the id and
confirms the resumed turn against the export. Each turn stages a fresh private HOME.
[Controller's record](../evidence/adapters/muse-code-1-4.md)

| Alias | Model ID | Efforts |
|---|---|---|
| `muse-ember-1-0` | `muse-ember-1.0` | `minimal`, `low`, `medium`, `high`, `xhigh`, `max` |
| `muse-ember-1-1` | `muse-ember-1.1` | `minimal`, `low`, `medium`, `high`, `xhigh`, `max` |
| `muse-spark-1-2` | `muse-spark-1.2` | `minimal`, `low`, `medium`, `high`, `xhigh` |
| `muse-spark-1-3` | `muse-spark-1.3` | `minimal`, `low`, `medium`, `high`, `xhigh`, `max` |
| `muse-wonder-1-0` | `muse-wonder-1.0` | `minimal`, `low`, `medium`, `high`, `xhigh`, `max` |

The driver checks the model's effort list before launch. The adapter lists
the union of the measured efforts and the driver owns the per-model table.
Muse silently lowers `ultra` to `xhigh` and refuses `none`. Without a model
pin the live turn selected wonder at `max`. The served effort appears
only in a transport trace. Brokkr records the effort pin, checks every
reported served model in a local `muse export`, and refuses a mismatch,
including a contributor model, or an unreadable export.
[Controller's record](../evidence/adapters/muse-code-1-4.md#served-model-and-effort)

Run `muse login` on the host. Brokkr checks that the operator's `HOME` is an
existing absolute directory, resolves `~/.config/muse/auth.json` to its
canonical path, and links it into a fresh engine HOME with its
own XDG directories (including a `0700` `XDG_RUNTIME_DIR`) and `TMPDIR`. Where
that HOME stands depends on the seat's hands and scratch settings.

- An unboxed container seat with `workspace_scratch` enabled stages HOME
  inside the supplied `scratch_dir`. An empty, relative or non-string
  `scratch_dir`, one that leaves the workspace, and one that follows a symlink
  each refuse before spawn.
- Boxed seats always use the host temporary root, including container seats
  with `workspace_scratch`. Unboxed seats use it when `scratch_dir` is absent.
  HOME is a fresh `0700` directory `brokkr-muse-<id>` under the host's `/tmp`,
  so staging leaves the worktree unchanged. Brokkr refuses when `/tmp` lies
  inside the seat's own paths.

The driver never stages under `.forge/scratch`, and removes the HOME when the
turn ends; a driver killed outright leaves it behind.
Immediately before spawn, after every wait (including the login lock), Brokkr
re-opens the staged HOME component by component from the workspace root, or from
the temporary root, with
`O_NOFOLLOW | O_DIRECTORY`, confirms it matches the held stage descriptor's
device and inode, confirms every managed directory (`.config`, `.config/muse`,
`.local`, `.local/share`, `.local/state`, `.cache`, `tmp`, and `runtime`) keeps
its staged identity with no extra entries (blocking planted configuration
directories or XDG data inputs), and confirms every staged file the child reads
(settings, credential link, empty decision log, and prompt) keeps its staged device, inode, and bytes, refusing before spawn on
any mismatch; the window between that last check and `exec` is the same class as a
same-user process editing the seat's files after spawn, which an unboxed seat
cannot prevent. Following `opencode`'s
clean environment for unboxed seats, the child inherits only `PATH` from the
host (falling back to `/usr/bin:/bin` when unset or empty), with `LANG=C.UTF-8`
and `MUSE_NO_AUTO_UPDATE=1`. The clean environment excludes `META_API_KEY`,
which would take priority over the login. Muse refreshes the login through
the link. Brokkr takes an exclusive advisory lock beside the canonical
login credential and passes the lock descriptor to the Muse child (clearing
`FD_CLOEXEC` for that child only) so the lock spans the turn, export, audit
and any live child tree even if the driver dies. One seat at a time can use a
login across any `HOME` pointing to it. A Muse login must reach a seat through
one file, symlinked and never hard-linked: the lock is keyed on the canonical
`~/.config/muse/auth.json` path, so two hard links count as two logins to the lock. With a
deadline, a waiting seat spends
its attempt budget waiting for the lock; without a deadline, it refuses at
once naming the lock. On Linux, the driver unlocks once the subreaper confirms
the process tree is settled; off Linux, drop closes the descriptor without
unlocking so any surviving descendant keeps the lock until the kernel releases
it on exit.
[Controller's record](../evidence/adapters/muse-code-1-4.md)

For boxed hands the driver starts an untrusted `muse serve` with the empty
preset and experimental session MCP admission. It stages HOME outside the
workspace even when scratch is supplied. The engine's required stdio server
must be the only server admitted on start and resume. A missing grant,
a different server or a failed startup refuses the turn. The main model
has only the engine namespace. Serve's goal-reminder child contributes its
own reported tokens to the turn totals. Other hidden calls refuse the turn.
[Level 3 measurements](../evidence/adapters/muse-code-1-4.md#level-3-boxed-hands)

The following options and hook checks apply to unboxed `exec` seats.

| Exec option | Purpose |
|---|---|
| `--json` | Read the machine stream, including its final terminal row and token totals. |
| `--disable-sandbox` | Avoid Muse's bubblewrap startup failure on the measured host. The seat runs unboxed. |
| `--disable-web-tools` | Withhold native web tools; level 1 measures no web capability and realm web grants do not reach Muse seats. |
| `--approval-mode never` | Run headless without interactive approvals. The engine hook checks tool and shell grants. |
| `--approval-judge off` | Suppress the LLM approval reviewer, whose calls are absent from usage. |
| `--disable-reminders` | Suppress the goal reminder, whose calls are also absent from usage. |
| `--contributor-mode off` | Use the pinned account model without the contributor terms. |
| `-c telemetry.enabled=false` | Turn off telemetry. The record still measured one TLS connection from `cap-telemetry-off-strace-2` to `api.meta.ai`; it coincided in timing with the per-run credential refresh, but the TLS contents are not visible, so what the connection carries is not measured. |
| `--no-foreign-personal-context` | Exclude personal Claude Code context. |
| `--model` and `--reasoning-effort` | Pin the catalog model and its requested effort. |
| `--prompt-file` | Supply the rendered prompt without the per-argument size limit. Muse does not read prompt text on stdin. |

Workspace trust stays off. The private HOME excludes user MCP configuration,
and untrusted operation withholds project servers, rules, skills and hooks.
Muse exec also withholds the run's own MCP server in that posture.
[Controller's record](../evidence/adapters/muse-code-1-4.md#mcp-isolation-si2)

The engine HOME's settings register a Brokkr `PreToolUse` hook. It admits only
the native tools measured running in an untrusted seat (`bash`, `muse.bash`,
`read_file`, `write_file`, and `write_todos`) and denies every other tool (`muse.read_file`,
`muse.write_file`, `search`, `edit_file`, `monitor`, `workflow`, and unknown
tools included) by name; any other tool or spelling is admitted only after it
is measured. Any tool input
carrying a `command` field is judged as a shell call: one granted program or
prefix with plain arguments, no login or interactive shell, and an empty grant
list denies every shell command. Every allow reply carries `updatedInput` equal
to the received `tool_input`; parse errors or decision-log failures always
reply `deny`. A hook denial is a tool result, so the model can continue with
other tools. Because a missing or failed hook fails open in Muse, the driver
audits each call and its bound task rows against stdout, the session log, the
export and the gate decisions. The gate and the audit share one typed table of
admitted tools and recorded arguments (including `bash`'s `workdir` and integer
types for `read_file`'s `offset` and `limit`). Every
call that ran must name an admitted tool, carry only that tool's recorded
arguments and value types, and have an unambiguous `completed` (`rewrite_selected`,
`exit_code: 0`) hook outcome and a matching allow; a call the gate denied (even
for an unadmitted tool) is permitted only when every source records the denial
with no output, success outcome, or ran-shaped task row. `write_todos`, which
touches no file and runs no program, is also accepted when Muse ran it without
asking the hook at all. Muse can run several tools at once, so each result is
matched to its own task: in stdout, the session log and the export it must be
the same text as that task's output. A granted command that
exits nonzero answers when every source agrees on its exit code and terminal
status. So does a turn in which a tool failed (`tool failed: <reason>`), when
every source agrees that it did: the model reads the reason and goes on. A
broken execution environment, a failed model step and a failed run each still
refuse the turn. Unreadable logs, unbound tool task rows, conflicting cross-source
task-to-call bindings, unknown call-bearing, task-bearing or hook-terminal rows
or fields, wrong value types, location-invalid outcome words, and conflicting
tool, argument or outcome evidence refuse the turn. The audit binds a
tool-output artifact path to its local URI and checks the file operation's path
and `bash`'s `workdir` against the committed arguments. The post-turn `muse export`
check verifies every model and display label across stdout, the session log and
the export. Each completed step requires a distinct provider response ID matched
in sequence across stdout, the session log and the export, and its own
served-model evidence. The driver admits only `omitted_live_only` ephemeral
`task_tool_delta_v1` status gaps. Only a non-empty `run.terminal.completed`
final row can answer; a pre-turn HTTP 400 or 404 is returned as a typed
provider refusal at any exit (zero, nonzero or signal, never overridden by a
result file) so the engine can fall back, while a signalled child without a
recorded pre-work refusal parks as lost. An unknown `run.terminal.*`
event counts as terminal and refuses if it is last. Unknown events without call
evidence are ignored. Brokkr uses the provider tokens in `run.usage` and leaves cost
unreported.
[Controller's record](../evidence/adapters/muse-code-1-4.md#the-level-1-seat-shape-measured-by-the-controller-2026-12-12)

### Mistral Vibe, a provisional harness

Level 1 adds `brokkr driver vibe`. Copy [the example adapter](../examples/adapters/vibe.json)
into your world's `adapters/` directory. `brokkr init` leaves it to the operator to
install. List the work or review office under `provisional_offices`; gates refuse these
provisional models. All three aliases are provisional.

| Alias | Served model id | Efforts |
| --- | --- | --- |
| `vibe-mistral-large-4` | `mistral-large-4-0` | `low`, `medium`, `high` |
| `vibe-mistral-5-flash` | `mistral-5-0-flash` | `off`, `low`, `medium`, `high` |
| `vibe-mistral-5-nano` | `mistral-5-0-nano` | `off`, `low`, `high`, `max` |

Supply `MISTRAL_API_KEY` for either standing or sign in to Vibe on the host
for boxed OIDC. `BROKKR_VIBE_BIN` selects the executable, which defaults to
`vibe`. The driver requires a credential. For OIDC it stages access-only
`~/.vibe/oidc_tokens.json` and the available `~/.vibe/auth_mechanism.json` and
`~/.vibe/model_catalog_cache.json` in the private `VIBE_HOME` with mode `0600`.
Refresh stays on the host. Brokkr rewrites these defaults on every turn.

```toml
enable_telemetry = false
enable_auto_update = false
enable_update_checks = false
enable_otel = false
enable_subagents = false
enable_connectors = false
enable_background_processes = false
```

Unboxed tools can read the home, so OIDC requires boxed hands. The driver
passes `--workdir <CWD>`, the session selector, `--output streaming --output-dir
<OUT_DIR> --prompt-file <PROMPT_FILE>` and `--auto-approve`. It omits
`--trust` to prevent project configuration from starting other servers.
It validates every model's effort list before launch, refuses
authored options, accepts both flat OIDC objects and Vibe 3.2.7's versioned
`entries["cli-oidc:v1:tokens"]` JSON-encoded string envelope (rejecting duplicate outer or
inner members while keeping collected masks), and masks the outer and decoded inner OIDC
token strings plus `MISTRAL_API_KEY` through the seat's bindings. Vibe writes read-only
`0555` files under its VIBE_HOME; the driver makes
the staged tree user-writable before removal.

A turn reads the NDJSON stream and `<OUT_DIR>/export.json` written on every exit. The export must
carry schema 1, a 3.x release at or above `3.2.9`, the launched session UUID, an outcome matching the exit
code, consistent input/output/cache token counts, a non-negative cost, and an
`active_model` equal to the pinned served id. Input tokens, output tokens and cached
input tokens are journaled; a zero cost on a subscription plan is recorded as cost not
reported, and a positive cost is journaled as USD. Effort is checked at launch only.

Level 2 keeps a work seat's `VIBE_HOME` with or without boxed hands on
Linux. A cold launch takes `--session-id <UUID> --model <MODEL> --thinking
<EFFORT>`. Only Vibe 3.2.9 qualifies for `--resume <UUID>`. The session
supplies both pins on resume. Brokkr checks the UUID, directory, boxed
status, model and thinking level before launch and starts cold under the
current restrictions on a mismatch. The stream and export must confirm
the UUID. A boxed turn fails on an `integrations_unavailable` warning or a
brokkr MCP connection failure even when Vibe reports success.

Level 3 writes `enable_mcp = true`,
`enabled_tools = ["brokkr*"]` and one stdio `mcp_servers` entry for `brokkr hands
serve` into `<VIBE_HOME>/config.toml`, and passes `--auto-approve --enabled-tools
'brokkr*'`. Measured live, the workspace hands tool ran inside Brokkr's box while native
`file_system.bash` was denied even with `--auto-approve`, and Vibe's `run_typescript`
sandbox could not reach a canary in `VIBE_HOME` or read processes.
[Mistral Vibe 3.2 record](../evidence/adapters/mistral-vibe-3-2.md)

### opencode, a provisional harness

Copy [the example adapter](../examples/adapters/opencode.json) into the
world's `adapters/` directory. Add the office that hires it to the realm's
`provisional_offices`. Work and review seats can run unboxed at level 1 or
with workspace hands at level 3. Level 2 supports rejoin for eligible unboxed
work seats. Gates are unavailable. `brokkr init` leaves the example adapter for
the operator to install.

The Google AI Ultra aliases require boxed hands.

| Alias | Pinned model | Efforts | Credential |
|---|---|---|---|
| `opencode-deepseek-flash` | `deepseek/deepseek-flash` | `low`, `high`, `max` | `DEEPSEEK_API_KEY` |
| `opencode-deepseek-v4-pro` | `deepseek/deepseek-v4-pro` | `low`, `high`, `max` | `DEEPSEEK_API_KEY` |
| `opencode-qwen4-max` | `alibaba-token-plan/qwen4-max` | `low`, `high`, `xhigh` | `ALIBABA_TOKEN_PLAN_API_KEY` |
| `opencode-glm54` | `alibaba-token-plan/glm-5.4` | `low`, `high`, `max` | `ALIBABA_TOKEN_PLAN_API_KEY` |
| `opencode-gemini4-neon` | `google-ai-plan/gemini-4-neon` | `low`, `medium`, `high`, `xhigh` | `google-ai-plan` login |
| `opencode-gemini4-carbon` | `google-ai-plan/gemini-4-carbon` | `low`, `medium`, `high` | `google-ai-plan` login |
| `opencode-gemini4-hydrogen` | `google-ai-plan/gemini-4-hydrogen` | `low`, `medium`, `high`, `xhigh` | `google-ai-plan` login |
| `opencode-gemini-helium` | `google-ai-plan/gemini-helium` | `low`, `medium`, `high`, `xhigh` | `google-ai-plan` login |

Install OpenCode 2.6.4. The adapter passes the model and effort to Brokkr,
which sends a single `-m provider/model#effort` to OpenCode. The engine
stages a pinned catalog, fixes the provider's base URL from it, disables
catalog fetch and auto-update, enables only the named provider, and
disables free models. [Controller's record](../evidence/adapters/opencode-cli-2-5.md)

The engine builds a fresh HOME and XDG directories, writes a disabled
service.json before making the config folder read-only, and gives
each invocation `--standalone` and `--print-logs`. On non-probe launches
whose adapter seals measured MCP shapes or whose seat qualifies for
kept-session rejoin (probe starts with `probe` set, and launches with
neither sealed measured shapes nor rejoin qualification, are exempt in
`version_check`), the driver probes `opencode --version --standalone
--print-logs` in the same built environment before launching a turn: an
unreadable version token still lets the launch proceed under decision
0149 when the probe never spawned or exited normally with complete
stderr free of configuration warnings, whereas a spawned probe that was
halted (by a signal, deadline, stdout cap or read failure) or whose
stderr was not read whole refuses before any turn spawns. The driver
also refuses before a turn spawns when the probe's own stderr carries a
configuration normalization warning; the record measured that warning
from the turn's server child (`role=server`), not from `--version`, so
whether a dropped configuration is caught before a turn runs is
unmeasured, while a warning in the turn's own logs refuses the turn
after it ran (an attempt whose deadline has already elapsed also refuses
as timed out without spawning). The PTY sockets live
under the seat's private temporary directory. The driver disables
default plugins, project and Claude configuration and passes the working directory's
AGENTS.md as an absolute instruction path when present. A host with
managed `opencode.json` or `opencode.jsonc` is refused.
[Controller's record](../evidence/adapters/opencode-cli-2-5.md#service-and-processes-new-in-2x)

At level 1, permissions deny by default and allow the native read,
edit, write, glob, grep and skill tools. The read rules deny `.env`
files, and external-directory requests are denied. Shell grants become
command globs followed by operator deny globs as defence in depth. Output
redirection can pass a shell grant (`ls -1 > redir.txt`), so do not grant
a program whose output redirection matters at an unboxed office; whether
OpenCode's parser matches the operator deny globs against redirections is
unmeasured. A permitted shell command runs with the authority of the
unboxed seat. Web fetch,
web search, questions and Code Mode `execute` are denied.
[Controller's record](../evidence/adapters/opencode-cli-2-5.md#level-1-permission-surface-what-a-seat-must-deny-in-2x)

A turn must end with `step_finish` and reason `stop`. An error row,
an auto-rejected permission request, or a configuration normalization
warning refuses the turn. The driver reads `opencode session export
--standalone --print-logs <id>` in the same private environment (bounded
at the 32 MiB transcript source cap and in wall-clock time on
`CLOCK_MONOTONIC`: when the runtime arms an attempt deadline, the export
gets the full remaining monotonic budget ahead of the 500 ms watchdog
reserve kept for retraction and checkpoint flush; without an armed
attempt deadline, it uses an independent 30 s bound) and requires the
session and all message model objects to agree with the pin, including
effort. OpenCode 2.5 can omit `info.model` (and message `variant`) on an
unpinned session and omits top-level `info.directory` (carrying the
directory at `info.location.directory`, which may also be absent), so the
driver classifies session ID, directory and history first and treats a
missing model or effort as its own refusal where the pin is checked. An
unreadable export refuses the turn. The driver sums
input, output, reasoning, and cache read and write counts across steps.
A zero cost with token usage, as measured on the Alibaba token plan,
is reported as unavailable. [Controller's record](../evidence/adapters/opencode-cli-2-5.md#facts)

The runtime's attempt deadline is one `CLOCK_MONOTONIC` instant resolved
once at the fork for every harness, so fork, pipe and reader setup time
comes out of the timeout, and on macOS the watchdog counts through host
sleep where `std::time::Instant` (`CLOCK_UPTIME_RAW`) pauses.

At level 2, the example adapter keeps its OpenCode SQLite store with
`OPENCODE_DB` in the site's own directory in the keyed seat tree outside
the worktree (decision 0161). Sweep keeps that directory through visits
and retries while the run is live and applies the seat-tree rules when
the run ends. Without a retained home, the store lasts for the launch.
The engine chooses the cold session ID and passes it with `-s`.

Eligible work seats rejoin with `-s <id>` on OpenCode 2.6.4. The
example declares `work-site` without hands and `work-site-boxed`
for namespace hands. Each standing requires its own sealed measurement.
A store from another standing starts a fresh session instead. The driver checks
that the live export contains the history last kept for that root before
running the turn. The final export must contain the pre-turn history
followed by the newly streamed assistant turn, in the same session and
directory. OpenCode can create an empty session for an unknown ID.
Missing or different history found before the turn starts declines as
`instance-changed` and starts a cold turn; found only after the warm
turn ran, it journals the `instance-changed` decline and retracts the
root, refusing the attempt without re-running in it so the next offer
is cold. Other qualification failures keep their existing refusal
tokens. [Controller's record](../evidence/adapters/opencode-cli-2-5.md#level-2-sessions-and-resume)

`brokkr runs inspect` identifies the retained transcript by session id and
store directory. Open it with `brokkr runs transcript --run <run> --seat <seat>`.
The reader opens the kept export beside the SQLite store read-only.

#### Level 3 with workspace hands

On [cold and resumed turns](../evidence/adapters/opencode-cli-2-6.md),
the driver enforces the same boxed configuration, including when a
declined offer starts cold. OpenCode does not report its offered tool set
to the driver at runtime. Boxed seats rely on the measured configuration
and version pin. The `permission` block starts with `*` denied, allows only the
engine's local MCP tool `brokkr_workspace`, and denies `execute`,
`external_directory` and `doom_loop`, while `mcp` holds only the
engine's server. The engine binds `brokkr hands serve` to the site's
sealed workspace, artifact root and reach. Boxed turns refuse any
captured `mcp connect failed` diagnostic (naming the server) or a
completed call to another tool. A tool-less turn may answer if the other
checks pass. The measured provider request offered exactly the hands
tool. The recording uses a sentinel in place of the real box.
[Controller's level 3 record](../evidence/adapters/opencode-cli-2-5.md#level-3-native-tools-off-the-engines-mcp-server-on)

#### Google AI Ultra

Sign in with `opencode auth login google-ai-plan --standalone`. The four
`google-ai-plan/*` aliases (`opencode-gemini4-neon`, `opencode-gemini4-carbon`,
`opencode-gemini4-hydrogen`, and `opencode-gemini-helium`) require boxed hands
(level 3) at both compilation and launch because native read could reach the
copied refresh token and DPoP private key in `OPENCODE_DB`.

Before each Ultra launch, the driver opens the operator's
`$XDG_DATA_HOME/opencode/opencode.db` (or `~/.local/share/opencode/opencode.db`)
through a read-only snapshot and copies into a private mode-0600
`OPENCODE_DB` only the single active `credential` row where
`integration_id = 'google-ai-plan'` (never linking or sharing the operator's
store, and requiring no environment API key). Missing or malformed credentials
refuse before launch. Both initial and in-turn refreshed secret strings are
masked from all driver output. A kept Ultra database retains this
credential and its masking history under the protected site home until
sweep. Only boxed Ultra launches can reopen it. Each rejoin refreshes
the credential in place and preserves session rows. A cold replacement
stages a new database. Without retention the database is removed on drop.

The pinned catalog includes the `google` provider entries for Neon, Carbon and
Hydrogen, and selecting `google-ai-plan/gemini-helium` emits the measured
`provider.google-ai-plan.models.gemini-helium` model and thinking-level variant
declaration in `OPENCODE_CONFIG_CONTENT`. Google AI Ultra quota and rate-limit
errors classify into the rate-limit refusal class (`quota_exhausted`), and cost
is omitted ("not reported"). Google's third-party pilot ends 2027-01-09.
[Controller's Ultra record](../evidence/adapters/opencode-cli-2-5.md#12-google-ai-ultra-plan)

### pi, a provisional harness

Level 1 adds an adapter and `brokkr driver pi`. Copy the
[example adapter](../examples/adapters/pi.json) into your world's
adapters directory. `brokkr init` leaves it to the operator to install.
List the review or implement office under `provisional_offices` in
`realms.json`. All eight models are provisional, and gates refuse them.
The Google AI Ultra aliases require boxed hands.

| Alias | Pinned model |
| --- | --- |
| `pi-deepseek-flash` | `deepseek/deepseek-flash` |
| `pi-deepseek-v4-pro` | `deepseek/deepseek-v4-pro` |
| `pi-glm54` | `qwen-token-plan/glm-5.4` |
| `pi-qwen4-max` | `qwen-token-plan/qwen4-max` |
| `pi-gemini-helium` | `google-ai-ultra/gemini-helium` |
| `pi-gemini4-neon` | `google-ai-ultra/gemini-4-neon` |
| `pi-gemini4-carbon` | `google-ai-ultra/gemini-4-carbon` |
| `pi-gemini4-hydrogen` | `google-ai-ultra/gemini-4-hydrogen` |

Supply `DEEPSEEK_API_KEY` for DeepSeek or pass the operator's DashScope
key as `QWEN_TOKEN_PLAN_TEAM_API_KEY` for Qwen's built-in token-plan
provider on its default host. `BROKKR_PI_BIN` selects the binary, which
defaults to `pi`. The driver supplies the prompt on stdin and creates
a private agent directory for the launch. Both shapes use `--no-approve`,
`--no-extensions`, `--no-skills`, `--no-prompt-templates`, `--no-themes`,
and `--offline`. pi still reads its usual agent context files from the working
directory up to the filesystem root. These include AGENTS.md and
CLAUDE.md.

The unboxed launch uses `--no-mcp` and loads the engine's Bash allow-gate.
Every command segment must start with a granted prefix, such as `cargo` or
`gh pr view`. An empty grant list blocks every Bash call. The gate
accepts literal prefixes and refuses shell substitutions, continuations,
grouping, redirections, leading assignments, paths as command names
and dispatchers such as `env` and `xargs`. Bash denials are ordinary
tool errors and the model may continue the turn. The seat is unboxed.
`read`, `write` and `edit` run without this gate. pi exposes no native
web-fetch or web-search tool.

A provider error can arrive with exit zero. The driver requires a
settled turn with an assistant answer and refuses provider errors,
aborts, model substitutions and effort substitutions. It sets
`--thinking` separately from `--model` and checks every completed
assistant message for the requested level, defaulting to `high`.
pi can silently clamp a level, so a request for `xhigh` served as
`max` is refused. An invalid-thinking warning also refuses.
Token counts are summed across assistant messages. Cost is shown as
“not reported” because pi computes its dollar figure from its local
catalogue and the token-plan prices there are zero.

#### Google AI Ultra

Sign in with `pi auth login google-ai-ultra`. Before each launch, the driver
copies only the `google-ai-ultra` entry from the parent's `$PI_CODING_AGENT_DIR/auth.json`
or, when that setting is empty or unset, `$HOME/.pi/agent/auth.json`. The
copy is mode 0600 in the private agent directory, which is staged inside an
external `scratch_dir` outside every box-mounted and seat-reachable path, under
the host root when `scratch_dir` is absent or inside the workdir, and refused
when the selected root lies inside a mounted box path. The path guard
resolves symbolic links and cannot detect aliases created by operator bind
mounts. Pi can refresh the copy in place and retains the refresh token, so the operator's file
needs no write-back. While the staged credential file has changed and does not parse, live
checkpoints are held in order up to a 64-row bound rather than published under a stale mask;
exceeding 64 held rows drops them and refuses the turn with `HoldLimitExceeded`. Every unparseable snapshot seen in a stale window is kept as a byte prefix
of the version that may recover it; a stale window ends only when a refresh parses a version
never seen before in that turn and that byte-extends every unparseable snapshot seen in the
window, adding its secrets before publishing held rows (including before a lost attempt when a
final refresh recovers it); returning to any earlier parsed version, including the staged
original, or recovering with a version that does not extend the torn snapshot refuses the turn
without publishing held rows. Every parseable staged document walks and collects every secret
string leaf it reaches, even when it also latches a violation, and a parseable document that is
not the single valid entry is refused rather than treated as unparseable.

An unboxed seat needs a later, explicit operator grant. Pi's native read
tool can reach the refresh token and the DPoP private key in its agent
directory. An unboxed seat running as the same Unix user can read the
staged copy just as it can read the operator's file, which is why the
Gemini seats are boxed by default. The compiler refuses an unboxed hire
it can resolve, and the driver checks for boxed hands before staging the
credential.

Neon, Hydrogen and Helium accept `low`, `medium`, `high` and `xhigh`. Carbon
accepts `low`, `medium` and `high`. The driver's model table refuses
other levels before launch. The stream check compares pi's selected
provider and model to the pin. Google's API supplies no served model
identifier in the pi stream.

Cost is not reported. The output count already includes reasoning
tokens. Pi's appended allowance hint identifies a quota-exhausted 429.
Its not-on-plan hint for the requested model produces a model refusal.
Both allowance and unmarked per-minute 429s before the turn emits work
carry the engine's rate-limit refusal class (decision 0103); because pi
does not advertise the one-turn probe, a 429 with a configured cooldown
parks for the operator rather than retrying. A 429 after the turn has
emitted work is a lost attempt, because typed refusals are pre-session
only.
Google's third-party pilot ends 2027-01-09. The operator allows
repository content for the wager and provisional seats. Any promotion
requires a new decision on repository content. Google may log and review
prompts and responses under its Unpaid Services terms.
[Pi 1.9.0 Ultra measurements](../evidence/adapters/pi-cli-1-9-google-ai-ultra.md);
Gemini Helium is recorded in that file's 2026-12-18 pi 1.10.0 addendum.

#### A pi seat’s retained session

Level 2 keeps a boxed or unboxed seat's JSONL session in its own directory in the
keyed seat tree outside the worktree (decision 0161). With an engine home,
the driver passes an explicit `--session-dir` so project settings cannot
redirect the store. A cold visit creates an ID and passes it
with `--session-id`. The ID becomes a root only after pi names it on stdout
and the store contains exactly one matching session file with the same header.
The creation warning on that cold visit is expected.

A qualifying work seat on pi 1.10.0 can rejoin its own kept session
with the same hands. A change between boxed and unboxed hands starts
cold. Version drift also starts cold when the launch guard admits it.
Both cases preserve the current seat's tool restrictions.
The driver passes `--session` with the exact file path. The same ID can
exist in sessions created from different working directories, so pi must
repeat the kept ID, creation timestamp and working directory on stdout.
A visit from a different working directory starts cold with a resume refusal.
A refused rejoined stream retracts the prior root.
A creation warning on a rejoin refuses it. Completed assistant messages
still have to confirm the pinned model and thinking level, even on a
rejoin that omits the system message. A kept session can rejoin after an
interrupted turn, and the new answer has to pass the same checks.

The journal keeps the transcript's location. Select the seat in
`brokkr inspect` to read its retained turns, including tool results and
any aborted messages that pi wrote to the file. The
[pi 1.9.0 record](../evidence/adapters/pi-cli-1-9.md) covers these session
behaviors and MCP isolation on Linux.

#### A boxed pi seat

At level 3 (decision 0158), boxed pi can keep a session at a namespace
work site. Probes and launches without a kept home use `--no-session`.
A boxing site whose sealed intent has an empty server set receives
`NotSealed`. Each launch sets `--agent-dir` and `PI_CODING_AGENT_DIR` to
the same fresh private directory. The engine removes this directory,
including any staged Ultra credential, after the attempt. Its MCP
configuration file, mcp.json, names one server that runs the engine's
`brokkr hands serve` with the site's sealed box configuration. The launch uses
`-e builtin:mcp --no-builtin-tools`. Its server uses `"exposure": "direct"`
so that pi offers `mcp__brokkr__workspace`, the tool named by the
engine's standard hands paragraph. With built-ins disabled there is
no Bash tool, so the launch omits `--tools` and the allow-gate and
refuses authored `--allow-bash` grants. The adapter declares an empty
native capability inventory and does not carry brokered capabilities.

A cold turn requires a system message whose `toolsAdded` lists exactly
`mcp__brokkr__workspace` before any assistant message or tool checkpoint.
On [pi 1.10.0 rejoin](../evidence/adapters/pi-cli-1-10.md) pi can omit an
unchanged declaration. In that case the driver requires a workspace
execution start before accepting a final answer or tool completion.
It refuses a malformed or changed declaration, a tool removal, or a
different tool in an assistant request, start or completion.
In the recording where the server failed to start, pi exited zero with
empty stderr and no declared tools. If a server dies during a call, pi
reports `isError: true`; the driver still requires the wire `toolCallId`
and `isError` fields and journals the completion checkpoint without that
outside-contract detail (decision 0175). A subsequent answer still stands
if the turn settles and passes the ordinary model, effort and stream
checks.

The [pi 1.9.0 record](../evidence/adapters/pi-cli-1-9.md#level-3-boxed-hands)
shows the Linux cold and replacement launches declaring only the lab
server's tools. In iso-26, changing `--no-approve` to `--approve` started
the planted project server even though its tools were absent from the model's
declaration. The lab sentinel ran on the host. The recorded L3 commands
used a clean environment and omitted `--offline`, which the driver adds.
The record leaves the production box's filesystem, network and process
reach and the macOS launch unmeasured.

### Antigravity CLI, a trusted harness

Antigravity CLI (`agy`) was the second provisional harness (#1200),
onboarded under decision
[0075](../decisions/0075-harness-onboarding-in-a-day.md) at level 1, the
controller's ruling of 2026-11-20. Level 1 is an adapter and a driver,
`brokkr driver agy`, and nothing else. The seat is unboxed, except where
its site boxes its hands: there it is boxed at level 3 (#1224), as
[below](#a-boxed-agy-seat). At level 1 it was never resumed, because the HOME
it runs under is the engine's for one turn; the paragraph on kept transcripts
and rejoin state, further down, states when it now rejoins the conversation it
kept (#1227). Its trust tier is `trusted`; on
2026-11-22 the operator ruled `agy` trusted, promoted the Gemini 4
aliases (`agy-neon`, `agy-carbon` and `agy-hydrogen` remain in the example
adapter), and named `agy-neon` and `agy-carbon` its judges, recorded
in decision 0021's
[addendum](../decisions/0021-model-policy.md#addendum--2026-11-22-operator-ruled-agy-is-trusted-its-four-models-are-promoted-and-neon-and-carbon-are-its-judges)
(#1252). `agy-claude-opus` and `agy-claude-sonnet` are work models
(#1382), and promoting either needs its own ruling after an eval.
`agy-helium` is a provisional work model (decision 0075 ruling 5): it holds
only the offices `realms.json` lists in `provisional_offices`, never a
gate, and is not in `judges`; promoting it needs its own ruling after a
wager and eval. The five other models are not held to
`provisional_offices`; which offices a seat holds is ruled by its gates,
realms and capabilities, and a gate refuses `agy-hydrogen`,
`agy-claude-opus` and `agy-claude-sonnet` as outside `judges`, and
`agy-helium` because a provisional model never holds a gate. A judge's seat may be boxed or unboxed, and
unboxed, agy's write tools are on and an edit it leaves uncommitted is not
caught, as for a claude gate under `acceptEdits`
([#1260](https://github.com/feedback-loop-ai/brokkr/issues/1260)). Its route is class `contracted`, the operator's
ruling recorded in decision
[0036](../decisions/0036-egress-is-a-property-of-the-route.md). Every figure behind it was measured by hand on Linux
([the record](../evidence/adapters/agy-cli-1-5.md)): the first four
measurements on Antigravity CLI 1.5.13, then on 1.5.14 the fifth, which
first measured the boxed store and the self-update, and the sixth, which
ran the short security set again and first recorded a native command's
stdin. Which fact is from which version is
[below](#which-agy-version-each-fact-is-from).

The adapter ships as an example, `docs/examples/adapters/agy.json`, for
the reason Qoder's does: `brokkr init` does not write it, and a world
copies it into its adapters directory. It maps the three Gemini 4 models,
the two Claude 5.5 models and the provisional Gemini Helium model to their
base slugs (Antigravity CLI no longer lists Argon from 1.5.23 onward,
confirmed on 1.5.30):

| Alias | Agy model | Efforts |
|---|---|---|
| `agy-neon` | `gemini-4-neon` | `low`, `medium`, `high`, `xhigh` |
| `agy-carbon` | `gemini-4-carbon` | `low`, `medium`, `high` |
| `agy-hydrogen` | `gemini-4-hydrogen` | `low`, `medium`, `high`, `xhigh` |
| `agy-helium` | `gemini-helium` | `low`, `medium`, `high`, `xhigh` |
| `agy-claude-opus` | `claude-opus-5-5` | `low`, `medium`, `high` |
| `agy-claude-sonnet` | `claude-sonnet-5-5` | `low`, `medium`, `high` |

`agy-claude-opus` and `agy-claude-sonnet` are work models, not judges,
and promotion is a separate ruling under decision
[0021](../decisions/0021-model-policy.md) after an eval (#1382).
`agy-helium` is a provisional work model, not a judge (decision
[0075](../decisions/0075-harness-onboarding-in-a-day.md) ruling 5): it
compiles only in the offices `realms.json` lists in `provisional_offices`,
holds no gate, and its Antigravity CLI 1.6.1 measurement is the 2026-12-18
addendum in
[`docs/evidence/adapters/agy-cli-1-5.md`](../evidence/adapters/agy-cli-1-5.md)
(Seventeenth measurement).

The model flag is `--model` and the effort flag `--effort`. The adapter
declares `low`, `medium`, `high` and `xhigh`, because an adapter's
efforts are one list for all its models. Carbon, Claude Opus and
Claude Sonnet have no `xhigh`: the CLI refuses it with exit 1, and the
seat is refused as a launch refusal naming the pinned model (and `--effort`,
when named) while `effect/started` provenance records the adapter alias and
`brokkr doctor` prints each alias beside its mapped slug (#1563). Gemini
Helium takes all four declared levels; Antigravity CLI 1.6.1 refuses `max`
for it with exit 1. A slug that already names an effort, such as
`gemini-4-neon-high`, beside a different `--effort`, is refused by the CLI
too, so the aliases name the base slugs. The orchestrator slugs agy still
serves are not mapped (their `PLANNER_RESPONSE` rows name a delegated model
such as `gemini-4-neon-high` rather than the orchestrator slug, so the effort
reader reports `not reported` with a notice); Argon, Flash and GPT-OSS left
the catalogue from 1.5.23 onward.

**The launch.** The driver runs `agy --input-format stream-json
--output-format stream-json`, then, unboxed, `--mode accept-edits`, then `--model`, the
seat's `--effort` where it names one, and one `--settings` value. The
prompt goes on stdin as one line, `{"event":"user","message":{"content":
"<prompt>"}}`, and stdin is then closed, which ends the session. There is
no `-p`: it would put the prompt in argv, and it takes the next argument
as its value. A seat's arguments are `--model`, `--effort` and `--allow`,
each once with one value. Any other argument, a doubled one, or a seat
with no `--model` pin is refused before the CLI starts, by name and never
by value: an option written as `--name=value` is named up to its `=`.

**Grants ride one `--settings` value.** The adapter's tool permissions
flag is the driver's own word, `--allow`, with names mapped to agy's
rules, such as `git` to `command(git)` and `gh-pr-view` to `command(gh pr
view)`. The driver turns that one value into `--settings
'{"permissions":{"allow":[...]}}'`, and writes it in every launch, also
when the seat holds no grant. A rule that is not `command(…)` or
`mcp(…)` is refused, because agy ignores a rule it cannot parse without
a word. So is a rule whose target is blank, has a blank at either end, or
holds a control character or a parenthesis, naming `--allow` and never
the rule. A target of several words matches a command's first words, one
by one: `command(git status)` runs `git status --short` and not `git log`
(`rule-multi-word-prefix`).

**The engine's HOME.** HOME is the only measured way to move agy's state,
and the only thing that shuts out the operator's own MCP servers,
plugins and hooks. Every launch runs with HOME set, for the `agy` child
alone and after the seat's secret bindings, so no binding replaces it, to
a directory the driver makes for that launch, mode 0700, and removes
when the turn ends. A seat that binds a secret named `HOME` is refused
before the CLI starts. Each HOME is the one directory, `home`, inside a
hands session, so nothing of the operator's shares a directory with the
session's own records: its owner's pid in
its name and its lock held while the driver lives, under one parent of
agy's own, `brokkr-agy-homes-<uid>` under the engine's temporary root,
mode 0700 and refused when it is anyone else's. A driver killed at the
engine's deadline cannot remove its HOME, so each launch first removes
every HOME there whose owner is dead and holds no lock, and leaves a live
owner's, and one it cannot judge, alone. It holds a link at `.gemini/antigravity-cli/antigravity-oauth-token` to
the operator's non-empty login file
(`~/.gemini/antigravity-cli/antigravity-oauth-token`, or
`~/.gemini/antigravity-cli/antigravity-oauth-token-unified` when the
former is missing or empty, as agy 1.5.30 writes), whose content the
driver never reads; the engine's MCP document as
`<HOME>/.gemini/config/mcp_config.json`, `{"mcpServers":{}}` with no
server; and the gate as `<HOME>/.gemini/config/hooks.json`. Every other
top-level entry
of the operator's HOME is linked in by name, except `.gemini` and
`.agents`, so a command the seat runs still finds `~/.cargo`, `~/.rustup`
and its git identity. An entry whose name is not UTF-8 is skipped. Both
the temporary root and a non-empty `HOME` must be absolute paths: a
relative temporary directory or relative `HOME` refuses the launch before
any link is written or kept conversation is touched, naming which root is
relative without printing its path (an unset or empty `HOME` still refuses
as signed out, and an absolute root is used as given without resolving
symbolic links).

**A workspace that carries agy's configuration is refused.** Agy starts
the servers and plugins of a workspace's `.agents/` and runs its hooks in
a workspace nobody trusted, and a workspace hook approved its own
command. So an entry of any type at `<dir>/.agents/mcp_config.json`,
`<dir>/.agents/plugins` or `<dir>/.agents/hooks.json`, where `<dir>` is
the resolved working directory or any directory above it up to the
filesystem root, refuses the launch, naming the path. Agy reads only
within that range: its own walk up ends at the root or sooner, where the
record measures (`git-root-*`), so the driver asks git nothing. The cost
is a refusal for a path agy would not have read; it names the path, and removing it admits
the seat. Walking top-down from the filesystem root to the resolved working
directory, every directory in the chain must be a real directory (not a
symbolic link) owned by the operator or root and writable by nobody else
(sticky shared directories such as `/tmp` are refused, because another
user can still create `.agents/` inside them), and any existing `.agents`
entry must not be a symbolic link or a directory owned or writable by
another user (#1217). That closes the cross-user race between the launch
check and agy's start (a process running as the operator's own uid is
outside what a driver check can exclude). The check runs after the
engine's HOME is made and directly before any agy child (including
`--version`) starts, and a seat it refuses leaves no HOME behind.

The child runs in the resolved working directory, and its `PWD` is that
path, set after the seat's secret bindings as HOME is. Agy walks up from
`PWD`, not from the directory it runs in (`pwd-logical`, `pwd-physical`),
so it walks up from the path the driver checked. A seat that binds a
secret named `PWD` is refused before the CLI starts, as one that binds
`HOME` is.

**The engine switches agy's self-update off for its seats.** A plain turn
starts agy's background updater, which replaced the operator's binary
during a run (`updater-default`). Every agy child the driver starts,
boxed or not, carries `AGY_CLI_DISABLE_AUTO_UPDATE=true`, set over the
engine's own environment as HOME is: `true` stops the turn from starting
the updater (`updater-disabled-true`), and `1` does not
(`updater-disabled`). A seat that binds a secret of that name is refused
before the CLI starts, as one that binds `HOME` is. That is all it does:
each seat launches the executable afresh, so the binary can still change
between two seats of one run by other hands, such as the operator's own
use of `agy`, and nothing checks the version a cold launch starts (a rejoin
checks it, as the kept-state paragraph below says) (#1240;
decision [0124](../decisions/0124-an-agy-seat-never-starts-agy-s-self-updater.md)).
`brokkr doctor` shows the version it observes and compares it with the versions the adapter's shapes were measured on.

A path the check cannot read refuses, naming it. A working directory that
cannot be resolved refuses, named as the seat gave it, and one that
resolves to a path that is not UTF-8 refuses without naming the path,
because an escaped path would no longer match a bound value standing in
it.

**The gate.** Agy's native web search runs with no rule, and no rule
stops it. One `PreToolUse` hook in the engine's HOME does, on every tool,
with a timeout of 10 seconds, under the name `brokkr-gate` in the shape
the record's `documents/gate.hooks.json` holds: its command is `brokkr
driver agy -- --gate read_file write_file edit_file run_command
manage_task`, every word quoted for the shell agy runs it with, a mode of
the driver that reads the hook's call and prints the decision. A tool on
the list is answered `deny_unless_prior_grant`, so what no rule or the
mode grants becomes a tool error the model sees, and the turn goes on.
Any other tool, and a call the gate cannot read, is denied, naming the
tool. That list is an unboxed seat's; a boxed seat's gate lists
`call_mcp_tool` alone ([below](#a-boxed-agy-seat)). Native `web-search`
stays off until a realm grants it through the `agy-native-search` dialect:
when a seat's capability plan holds `web-search` and admits `search_web`,
the driver appends `search_web` to the gate's list (both unboxed and
boxed), with the same `deny_unless_prior_grant` answer and no `--settings`
rule; any other tool name a plan tries to admit is refused before anything
is written to the engine's HOME. A native tool call is journaled as a
seat-turn row only once its step reads a terminal state (`DONE`, or `ERROR`
after the gate admitted it; a call left at `ACTIVE`, as `l2-14-kill-group`
records, yields no row, and an unadmitted `ERROR` yields none), and a
`search_web` call is stamped with its tool, capability, dialect and call id
only under a held `web-search` capability (an unheld call, as
`web25-01-off-search` records, is refused and yields no checkpoint). A call
that agy itself denies can still appear in the journal as a use when its step
reads `DONE`, because agy names only the kind of action it denied and no step
id. For a tool step the reader reads `step_type`, `state`, `tool_name` (strict string
when present), `conversation_id`, `step_index`, and on a confirmed rejoin
`usage` (not read on a cold turn), and does not read `tool_info`; its search
query and tool arguments are not journaled, by the seat record's rule, and
MCP calls through `call_mcp_tool` are not observed by this reader. Native
`web-fetch` cannot be switched on,
because Antigravity CLI 1.5.14 and 1.5.25 give the model no URL-fetching
tool in print mode (and any unlisted tool call is denied by name). A model
that holds both search and a shell may still fetch a URL with the shell,
which on an unboxed seat follows the seat's own command authority and on a
boxed seat has no network. The example's flagless `selection` ON entry for
`web-search` holds only for `brokkr driver agy`, whose gate delivers that
selection out of band. An adapter that runs `agy` through a wrapper command
of its own cannot use that entry as it stands — it is refused at load with
`'native_capabilities' key 'web-search' uses a selection control, but the
adapter declares no 'selection' list flags to express it with` — and must
declare `web-search` ON as `unsupported` or `unmeasured` instead (or
declare `native_capabilities` as `unmeasured` when the wrapper's own
controls are unmeasured, or supply top-level `selection` list flags if the
wrapper accepts them). An adapter that wraps brokkr's own `agy` driver behind
a command of its own is not a supported shape, and is refused at launch by the
`agy` driver's floor.

**A command without a box runs on a terminal.** A command an unboxed agy
seat runs through agy's own `run_command` is given a pseudo-terminal as
its stdin (`command-stdin-v14`, the sixth measurement, on 1.5.14), so a
command that reads its stdin to the end waits there until the seat's
limit; #1245 is the test that met it. A boxed seat's commands run through
the hands server and have no terminal. What Brokkr does about it is open
on #1200.

#### A boxed agy seat

Where the seat's site boxes its hands, the seat is boxed as any harness
that declares boxed shapes is (decision 0075 ruling 4; decisions 0043 and
0046): the harness runs on the host, and its hands are the box's. The hands ride no
argument, so the adapter's `workspace` fragment is the empty list and it
declares no `notice` and no `harness`. Four things differ from an
unboxed launch, and nothing else does:

- the engine HOME's `<HOME>/.gemini/config/mcp_config.json` holds the
  box's hands as its one server, `brokkr`, which is `brokkr hands serve`
  for the seat's worktree;
- the one `--settings` value holds the engine's one rule,
  `mcp(brokkr/workspace)`, and nothing else;
- the gate's command lists `call_mcp_tool` alone — plus `search_web` when
  the seat's capability plan holds `web-search` — so `read_file`,
  `write_file`, `edit_file`, `run_command`, `manage_task` and every other
  unlisted native tool is denied by name as a tool error the model sees,
  and the turn goes on (`box-engine-workspace-tool-v14`,
  `box-other-natives-v14`, `web25-10-box-search-and-hands`,
  `web25-11-box-native-still-off`);
- the launch carries no `--mode`, as every boxed turn of the record ran,
  so a native edit the gate somehow missed would need an approval nobody
  can give, and agy's soft denial fails the turn as any denial does.

**A boxed seat is boxed or refused.** What the launch's sealed inputs
declare decides, never what was served: under a boundary that boxes, a
launch whose hands were not served is refused before any HOME is made,
naming the boundary, and the admission's cause where the admission refused
them, so a boxed seat never runs with agy's native tools.
On a host where nothing is measured for agy (macOS), a boxed agy seat does
not launch.

The model reaches the workspace tool through agy's built-in
`call_mcp_tool`; the engine's own hands paragraph was enough for two
models to find it on 1.5.13 (`box-default-notice`,
`box-default-notice-carbon`). The
gate reads the tool's name alone: the HOME's document names one server,
so `call_mcp_tool` reaches no other, and the rule names that server's one
tool.

What the box is not: **agy's own process runs on the host**, outside the
box. Its native tools are switched off by agy's own hook mechanism, the
gate in the engine's HOME, and not by a boundary of the operating system.
A gate that crashes or outlives its timeout denies the call
(`hook-crash-v14`, `hook-timeout-v14`). What the hands tool's command sees
is the box's: a private process space of 4 entries, an empty HOME, no
network, and of the host's tree the worktree and the listing of its parent,
beside the box's own read-only runtime (`box-reach-v14`).

**A boxed seat takes no `--allow`.** Beside boxed hands every native tool
is switched off, so a grant would do nothing: a seat whose arguments carry
`--allow` is refused before agy starts, naming `--allow` and never its
value, and leaves no HOME. The compile gives a boxed seat none of its
office's grants.

The boxed seat stands as the unboxed one does since decision 0021's
[addendum](../decisions/0021-model-policy.md#addendum--2026-11-22-operator-ruled-agy-is-trusted-its-four-models-are-promoted-and-neon-and-carbon-are-its-judges):
trusted, the Gemini 4 aliases (`agy-neon`, `agy-carbon` and
`agy-hydrogen`) promoted, `agy-helium` provisional (held to the listed
`provisional_offices` and barred from a gate, decision 0075 ruling 5),
while `agy-claude-opus` and `agy-claude-sonnet` are work models whose
promotion needs its own ruling after an eval (#1382), and a gate open to
Neon and Carbon alone. Like the unboxed work seat, the boxed work seat
(`boundary: "namespace"`,
`hands: "boxed"`) rejoins on 1.5.20 under its
own shape (`stream-work-site-boxed`), as the paragraph on kept transcripts and
rejoin state says; any third standing — or a boxed seat whose adapter does not
name `stream-work-site-boxed` — is offered no conversation where the engine
reads the command as the `agy` driver, and one reached by another command is
declined cold by the driver.
Store reads are measured boxed, on 1.5.14, the version of every cold and
replacement boxed axis, as two facts kept apart
(the boxed rejoin MCP row is on 1.5.20, below). The box's reach: with the
store sealed at its production path, the hands tool was denied it
(`box-store-drive`), and with no seal it read it
(`box-store-drive-control`). The driver's gate: the native `read_file` and
`run_command` were refused by name before either reached the path
(`box-store`), which shows the gate, not the seal. So an MCP capability that
binds a secret is not refused at a boxed agy seat for want of a store
measurement. Not measured on any version: a box whose reach names a bind or
the network (neither of the eighth measurement's engine seats nor the twelfth
measurement's boxed seats probed bind or network reach). The earlier cold
boxed lab turns on 1.5.14 (the three boxed turns of the security set and
`box-store`) and the eighth measurement's three boxed turns on
`claude-sonnet-5-5-low` on 1.5.17 ran agy by hand under the driver's own
gate, while the twelfth measurement on 1.5.20 (`l4-03` to `l4-10`, `l4-13`
and `l4-14`) recorded ten boxed work-seat turns on `gemini-4-neon` at `low`
through `brokkr driver agy`. No recorded boxed turn ran on Argon, and one
cold turn (`box-store`) ran on Hydrogen; four cold boxed runs through the
driver on the Gemini 4 models, one per model, are engine runs named on
#1224, not recorded turns. For the Claude 5.5 models, the eighth
measurement (on 1.5.17) records two `low`-effort boxed work-seat driver
runs through the released 0.16.0 engine (`claude-engine-0160-*`, one each
on `claude-opus-5-5` and `claude-sonnet-5-5` over a four-step task,
captured as launch argv, MCP config, the reader's rendered kept
transcript and a run-view seat extract); no driver run is recorded for
either Claude model at `medium` or `high`.

**A turn agy stopped at a denial is not an answer.** When agy cannot ask
for an approval, it stops the turn, exits 0 with status `SUCCESS` and an
empty response. The only sign is the result's `denied_actions`. A result
that carries them fails the invocation, naming each denied action, and
leaves no result. A denied step's own `state` is never read: the record
shows it `ERROR` once and `DONE` the other times. The answer is the
`response` of a `SUCCESS` result, and an empty one is no answer. Agy's
stdout is read as bytes, to its end, and each known row is typed once from
its text, as agy wrote it, before the seat's secrets are masked out of what
the driver passes on. One launch is one turn: a second `init`, a second
`result`, a known row behind the `result`, a line that is not UTF-8, or an
`init`, `step_update` or `result` row that does not read, such as a
`result` with no `status`, a `denied_actions` that is no list, or a key
the driver reads written twice, fails the invocation; once a denial or a
failure is seen, no later row changes it. A row of another `event`, and a
line that is not JSON, is passed over and changes nothing.

**The verdict.** The first of these that applies is the turn's verdict:

1. a fault: a row out of order, a known row that does not type, a line
   that is not UTF-8, a stdout that could not be read to its end, a
   substituted model, or a denial. Where agy ended the turn itself behind
   a failure and exited 3, its words also say agy timed out. A turn the
   driver stopped at a refusing row has no exit of agy's: whatever agy
   exits with afterwards is the driver's doing, so the refusal stands as
   written and says nothing of a timeout;
2. the signed-out words, in the first result or on stderr, whatever else
   the result says;
3. exit 3, agy's print timeout, which the launch never asks for. Behind a
   turn already folded it ends the seat with no result, as every late
   refusal does;
4. any other non-zero exit. Before a confirmed init, exit 1 is a launch
   refusal, such as an unknown model or an effort the model lacks, and
   exit 2 with no known row a refused option agy does not define;
   otherwise it fails naming the exit code;
5. a result whose status is not `SUCCESS`, such as `ERROR`, `CANCELED`,
   `INTERRUPTED`, `INVALID`, `WAITING` or `RUNNING`;
6. no result;
7. a `SUCCESS` no init confirmed, or an empty response;
8. the answer.

Every failure and refusal names the status of the turn's first result,
whether or not a fault came before it, and names it before its own words,
so no bound on a refusal's words cuts it; a later result changes nothing.
A word of agy's the driver names, a status, a denied action or the served
model, is masked through the seat's secrets whole first, and only then
escaped and cut to 40 characters.

**The served model is the pinned one, or the seat is refused.** Init's
`model` must be exactly the pin, or the seat is refused before any row
counts, naming both. A seat with no init row gives no answer.

**Tokens.** On a cold turn, the result's `usage` is the invocation's own, in
tokens, and `step_update.usage` is ignored exactly as before rejoin was built.
On a confirmed rejoin, the result's `usage`, `num_turns` and
`duration_seconds` are the conversation's running totals (ninth measurement),
so the driver takes nothing from them: tokens come solely from the sum of this
invocation's own `step_update` rows' `usage` (an unreadable or duplicate-key
step `usage` fails the rejoined turn as an unreadable `step_update` row), and
`num_turns` is omitted (while `seat-turn` checkpoints still count completed
model responses). In both cases, the seat records inclusive input (adding
`cache_read_tokens` back into `input_tokens`), output, thinking as reasoning
output, and cache read; agy reports no price and no cache-write count, so both
read "not reported", never 0.

**Applied effort.** Agy's stdout stream carries no effort, so per-turn
`seat-turn` checkpoints keep `not reported` — the driver never reads the
transcript during a turn and never holds rows back from the rail. After the
turn ends, whenever the keeper keeps the transcript (for boxed and unboxed
seats alike), the driver reads only that kept copy — with no second walk into
the engine HOME — and inspects the `PLANNER_RESPONSE` rows added by this
invocation (on a confirmed rejoin, skipping the rows already present in the
transcript restored into the engine HOME before launch). Each row's
`model` slug must begin with the launched base slug and one hyphen, with a
remainder that holds no hyphen and passes `effort_token` (the driver does not
receive the adapter's declared `efforts` list). When this invocation's
`PLANNER_RESPONSE` rows agree on one level, the driver passes it through
`effort_token` into `session_meta` so the finishing `agy-cli-session-finished`
checkpoint and successful result carry it, without comparing against or
refusing on the pinned `--effort` (decision 0035 rulings 3 and 6); `brokkr
stats costs` then shows it, and the run view's seat row shows it beside the
pinned effort.
The record still says `not reported` on any turn where the keeper does not keep
a transcript (a probe, a refusal to start, no conversation, an undeclared
transcript kind, an invalid id, a source over the copy limit, or any other keep
refusal), when this invocation added no `PLANNER_RESPONSE` row (including a
rejoin that adds none), when a `PLANNER_RESPONSE` row has an absent, non-string
or repeated `model` (or repeated `type`), when an unparseable (non-UTF-8,
truncated or non-object) row appears beside a `PLANNER_RESPONSE` row in this
invocation's slice, when a `model` slug matches a bound
secret, does not begin with `<base_model>-` (including another model's slug or
the base slug alone), or has an empty, hyphenated or `effort_token`-refused
remainder, or when this invocation's `PLANNER_RESPONSE` rows disagree on the
effort. For the malformed-model, malformed-row, masked, mismatched,
invalid-remainder and disagreeing cases, the driver reports a typed notice on
stderr; every notice withholds the transcript's `model` slug so no seat-chosen
id, path or content reaches a notice. This value is the harness's own
echo (configuration, never a measurement of what the model did), and an unboxed
seat whose commands rewrite the transcript file in the engine HOME can falsify
it, as decision 0035 says of every echoed effort.

**What leaves.** No
refusal, error or late message quotes agy's stderr or its `error` text.
A failure, and a refusal behind work, leave with their words alone.
Agy's stderr is still recorded as evidence, its escape sequences
stripped and then masked, except a signed-out CLI's: that is a sign-in
request holding a link made for one attempt, so the driver's own words
stand in its place.

**Sign in.** Run `agy` once and sign in through the browser. The login
is `~/.gemini/antigravity-cli/antigravity-oauth-token` or (since agy
1.5.30, which leaves that file empty)
`~/.gemini/antigravity-cli/antigravity-oauth-token-unified`. When
neither file exists with nonzero length, the launch is refused before
the CLI starts and says so.
A signed-out CLI waits 60 seconds and then fails "authentication failed
or timed out", which refuses the seat with the same instruction. The record
names six environment variables in the binary and exercised none.


**Kept transcripts and rejoin state (`agy-conversation`).** Agy's example adapter declares
`record_kinds: {"transcript": "agy-conversation", "root_session": "agy-conversation", "resume_shape": ["stream-work-site", "stream-work-site-boxed"]}`
(`resume_shape` accepts one shape name or a non-empty list of distinct declared
shape names; a string and a one-member list parse to the same declaration and
behave the same in the loader, offer, compile and driver, while the adapter's
digest is of its source bytes so the two spellings pin differently and a run
started under one does not get its offer under the other) and sets both
`resume.stream-work-site` (unboxed work seat: class `work`, boundary
`not applicable`, hands `none`, Linux; eleventh measurement, turns `l4-01`,
`l4-02`, `l4-11` and `l4-12`, in [`agy-cli-1-5.md`](../evidence/adapters/agy-cli-1-5.md#eleventh-measurement-on-1520-the-unboxed-rejoin-again-after-agy-updated-itself-2026-12-01))
and `resume.stream-work-site-boxed` (boxed work seat: class `work`, boundary
`namespace`, hands `boxed`, Linux — measured with no network and no binds; twelfth
measurement, turns `l4-03` to `l4-10`, `l4-13` and `l4-14`, in [`agy-cli-1-5.md`](../evidence/adapters/agy-cli-1-5.md#twelfth-measurement-boxed-on-1520-2026-12-01))
to `"supported"` for Antigravity CLI `1.5.20`. `brokkr driver agy`
now declares `resume` offer receipt and implements the `--conversation <id>`
rejoin launch — checking every `owned_target` coordinate (strictly those three
members), `originating_harness_version` (required non-empty string), and
resumed-row masking fail-closed before locking or restoring, refusing a
zero-byte `conversation.db` on both keep (`persistent: false` on any emitted `root_session`) and restore
(`unverified-harness`), restoring kept `conversation.db` and `brain/` whole
under an exclusive per-conversation advisory lock (`<id>/.rejoin.lock`),
renaming the live `rejoin/` aside before spawn (putting it back by one rename
only when the rejoin is never confirmed), re-checking workspace admission
right before spawn, confirming `init.conversation_id` on the first stdout line
(stopping on any other or malformed first line at once as unsettled),
composing every restriction (HOME, gate hook, MCP set, `--settings`) fresh,
accounting only the turn's own step rows, publishing `persistent: true` only
beside the kept transcript address (or `persistent: false`, always carrying
`root_session` on any emitted `launch: "resumed"` row, while a confirmed
rejoin refused before work because the pinned model was substituted or
unconfirmed emits no `harness-started` row, keeps nothing, and leaves
`rejoin/` empty), and placing the turn's end state at `rejoin/` by one rename
of a complete staged copy or leaving the live path empty. Rejoin is switched on
for two Linux agy work-seat standings on Antigravity CLI `1.5.20`, each paired
with its own shape in `brokkr_protocol::adapter_data::AGY_REJOIN_STANDINGS`
(re-exported by `brokkr_drivers::adapters`; decision 0075 addenda of 2026-11-29
and 2026-12-01, proposed): the unboxed work seat (`boundary: "not applicable"`,
`hands: "none"`, shape `stream-work-site`) and the boxed work seat
(`boundary: "namespace"`, `hands: "boxed"`, shape `stream-work-site-boxed`).
The engine offers an agy seat its declared `agy-conversation` root only when
the site's standing is listed in that constant, the adapter's
`record_kinds.resume_shape` names the paired shape, that shape is `supported`,
and that shape covers the site (rule R5) — never decision 0030's flat session
id or a built-in driver's root kind. For an adapter declaring
`record_kinds.resume_shape`, the engine also narrows the assessment it hands
the driver from that same rejoin set (named and `supported`), so an unnamed
shape does not exist for rejoin downstream of the loader — neither at a
declared-root offer nor in the assessment the engine hands a driver, whatever
its driver. For a built-in driver (`claude`, `codex`, `dsh`, `lanetally`) whose
adapter declares `record_kinds.resume_shape` without naming that driver's own
shape, the engine's v7 rule still offers its built-in root while the narrowed
assessment omits that unnamed shape, so the driver declines cold with
`unsupported-resume` (failing closed; no shipped adapter is such an adapter,
and an adapter with no `record_kinds` keeps its full assessment unchanged). An adapter can narrow this (for example, naming only one
of the two shapes) and cannot widen it: another shape name buys nothing, and no
third standing is ever offered. At launch (where a call made by hand can still
pass any assessment), `brokkr driver agy` looks up the standing the input states
in `AGY_REJOIN_STANDINGS`, binds it to the launch's actual hands (boxed from a
sealed serving intent for that boundary, or native with no box), and asks the
resume gate, declared-root, and resume MCP-isolation questions about that
paired shape and no other; any unlisted standing or absent marker carrying a
non-empty assessment — or any mismatch between stated standing and actual
launch hands — declines cold before the version is read with
`resume_refusal: "restrictions-unavailable"` (while an absent or empty
assessment, or a listed standing whose paired shape is absent or not
`supported`, declines with `"unsupported-resume"`), by whatever command and
under whatever adapter text it was reached (rule R6). When rejoin does not apply — an inline adapterless seat,
an older library whose adapter lacks `record_kinds` or the standing's paired
`supported` shape, or any agy site at a third standing whose command the engine
reads as the `agy` driver — the seat is offered nothing and launches cold with
no notice; a seat reached by another command at an unlisted standing (such as a wrapper
script; alternate `brokkr driver` spellings like `driver -- agy` no longer run
the `agy` driver and are refused before launch,
[#1481](https://github.com/feedback-loop-ai/brokkr/issues/1481)) can be
offered a session, which the driver declines cold with `resume_refusal:
"restrictions-unavailable"`. Versions are matched per shape. The unboxed
shape takes exactly `1.5.20`: when another `agy` version is installed
(including after a self-update), the driver's gate declines it cold with
`resume_refusal: "unverified-harness"` until the new version is measured and
the shape is updated. The boxed shape declares `semver_compatible`, so it
also rejoins on a later 1.x release, and the launch row's `step_name` names
the versions ([what the range admits](#which-versions-a-shape-admits)). A declined offer records `resume_refusal` on its `harness-started`
checkpoint when the cold turn is not refused before work; a cold turn refused
before work (for instance when cold `init` names a substitute model) emits no
`harness-started` checkpoint. `agy-conversation`
is admitted only where the seat's loaded adapter declares it in `record_kinds`,
carried from the engine to the driver through one shared type
(`DeclaredTranscriptKind` under `resume_context.declared_transcript_kind`,
validated by the one declared-kind grammar in `brokkr-core` shared with the
adapter loader and runtime, which refuses `"none"`, over-long words and
upper-case letters; a refused or unreadable value refuses the launch naming
`resume_context.declared_transcript_kind` rather than recording `none`). An
inline `{brokkr} driver agy` seat with no adapter, or an adapter without
`record_kinds`, keeps nothing and records `none` with no notice. When
declared, on every ending that records a transcript — clean, failed after
`init`, or a late refusal after work — after `agy` exits and before the engine
HOME is removed, `brokkr driver agy` copies
`<HOME>/.gemini/antigravity-cli/brain/<id>/.system_generated/logs/transcript.jsonl`
out of the engine HOME into
`<operator HOME>/.local/state/brokkr/agy-conversations/<id>/transcript.jsonl`
and records `transcript: {"kind": "agy-conversation", "locator": "<id>", "home": "<operator HOME>/.local/state/brokkr/agy-conversations"}`
(beside `~/.local/state/brokkr/dsh-homes/`, dsh's precedent); for a work seat
declaring `record_kinds.root_session`, the driver also keeps the conversation's
database and brain beside it as below, so a qualifying offer restores them into
the next turn's fresh engine HOME.

For a **work seat** whose adapter declares `record_kinds.root_session: "agy-conversation"`
(carried from the engine for work seats alone in
`resume_context.declared_root_session_kind`), the driver also asks the launched
`agy` binary for its version via `agy --version` (under the engine HOME and
`AGY_CLI_DISABLE_AUTO_UPDATE=true`), copies `conversations/<id>.db` and
`brain/<id>/` beside the kept transcript into
`<operator HOME>/.local/state/brokkr/agy-conversations/<id>/rejoin/`
(`conversation.db` and `brain/`, every directory mode `0700` and every file
mode `0600` through `fchmod`, bounded at 128 MiB total, 4,096 entries, and 16
directory levels), and records a `harness-started` checkpoint with
`root_session` of kind `agy-conversation`, the conversation UUID, the observed
`harness_version`, and `persistent: true` only when rejoin state was kept whole
(`persistent: false` otherwise; no `root_session` and no kept rejoin state when
`agy --version` produces no recordable version or masking would rewrite the
row). When any part is missing, unreadable, non-regular, over a bound, or
changed underfoot — or when a bound secret value appears in the conversation,
since the SQLite database cannot be masked and still be read by `agy` — the
driver refuses rejoin persistence (`persistent: false` on any emitted
`root_session`, never `persistent: true`) and attempts to clean up staged
rejoin entries in reverse order via
`unlink_if_same`, without disturbing any kept transcript; an I/O error while
unlinking can still leave a partial `rejoin/` directory behind. Probes, gate seats,
undeclared seats, turns whose `init` row did not confirm the seat's pinned
model, turns with no conversation id, and turns with a non-UUID id keep no
rejoin state and emit no `root_session`.

Because the driver and the engine are two processes, the driver can only keep
nothing in the cases it can see. Those are: a probe (unchanged from main:
nothing kept, no notice, answer untouched); a refusal to start (judged by the
one pure `refusal_to_start` predicate over a single `result_path` observation
made immediately after `agy` exits and passed on `Invocation` to
`run_seat_with`); no `init` with a conversation; an id that is not a UUID; a
source that is not a regular file reached without a symbolic link; a file over
the bound; a reference the reader's rule rejects (a `HOME` containing a
control character such as a newline; a relative operator `HOME` is refused at
launch first); a row the turn's
masking would change (checked by building the exact emitted transcript row and
passing it through the shared path's `probe::seat_row`, keeping nothing and
recording `none` with a typed notice naming no value if any byte differs from
the unmasked row); and an undeclared kind. What the driver cannot see is the
engine refusing the row after the driver has returned. Then a kept file with
no record can remain; it is readable only by the operator, and the reaper of
issue #1323 removes kept files that no journal names.

**Same-user directory limit.** A process running as the operator's own user
that creates, renames, moves, replaces, rewrites or removes entries under the
engine's HOME for the turn or under `agy-conversations` while a keep is in
progress is a stated limit (operator rulings of 2026-11-25 and 2026-11-26 on
#1227): the keeper runs as that same user, the engine HOME is a mode `0700`
directory the driver made owned by the operator, the turn's `agy` process has
exited when keeping begins, and a boxed seat's tools ran in the box and cannot
reach it. No privilege boundary is crossed and nothing of another user's is
reachable. Against that class the keeper promises no outcome (examples on the
kept side: where kept state lands if the directory is moved, which entry is
removed if one is swapped between `statat` and `unlinkat`, or what the record's
home names if a parent is renamed; examples on the source side: a source
directory detached by a replaced parent before the final check, a database or
subtree changed after its own final check and before publication, or a
same-length in-place rewrite that restores the recorded modification time).
The keeper's promises are against accidents: a turn still writing when killed,
a partial tree, a link, something that is not a regular file or a directory, a
tree over its bounds, a bound value in a file or a name, or a turn whose model
pin was not confirmed. Instead the code holds its testable mechanisms — (m1)
every open for the kept place is `openat` relative to a held handle with
`O_NOFOLLOW` on the final component; (m2) modes change only through `fchmod` on
a handle, never by pathname; (m3) kept files are created with `O_CREAT | O_EXCL
| O_NOFOLLOW` relative to the parent directory's handle; (m4) every `unlinkat`
is preceded by `statat` through the same parent handle matching recorded
`(st_dev, st_ino)` and skipped when they differ; plus no link-following on the
source, reading from the classified handle, the final check at the end of the
walk, name screening, pin confirmation, and bounded descriptors — which make
accidents visible and are not claimed to defeat a same-user process. When no
such process acts during a keep, all guarantees above hold.

Because an unboxed seat's own commands can write inside the engine HOME, the
driver treats the source as untrusted: `<id>` is read beside the fold without
changing the fold's `init` type and must be a single exact 36-character
lowercase UUID (`8-4-4-4-12`) before it names any path; an absent, non-string,
repeated, or non-UUID `conversation_id` yields the `InvalidId` notice and
`none` without affecting model-pin confirmation or the turn's verdict. Before
publishing, the driver applies the same home and path rule the run view uses
(`brokkr-core`'s shared `is_valid_transcript_home` and
`is_clean_transcript_path`), so a `HOME` with a newline or other control
character keeps nothing with a typed notice (a relative operator `HOME` is
refused at launch first). Every component
from the engine HOME down to the transcript file is opened without following a
symbolic link and the leaf must be a regular file; and the copy is bounded at
32 MiB (the shared `TRANSCRIPT_SOURCE_CAP`). Ancestors above `agy-conversations` (`~/.local/state/brokkr` and up) are
traversed and, if missing, created with `create_dir_all`, asking nothing of an
existing ancestor that the operating system does not ask to traverse it and
create an entry in it (so a keep under an existing ancestor of mode 0300
succeeds). Before anything is written, no mode is changed by pathname:
`agy-conversations` and each conversation directory that the keeper creates is
created with `mkdirat` at mode 0700, opened with `O_NOFOLLOW`, verified by
`(st_dev, st_ino)` against the identity recorded right after `mkdirat`, and set
to mode 0700 through that verified handle with `fchmod`, while an existing
directory's mode is never changed. If the process umask blocks opening a freshly created directory, keeping stops and removal via `unlink_if_same` is attempted (an unlink I/O error is reported in the keep notice and can leave the staged directory behind even as persistence is refused). Openable directories created under looser umasks (such as 0100 yielding 0600) are tightened to 0700 through their verified handle and succeed; replaced entries are never touched. The `agy-conversations` parent is verified to
be a real directory (never a symlink) owned by the effective UID with no group
or other access (`mode & 0o077 == 0`); a parent the owner cannot write fails
keeping with a typed notice and leaves the turn unchanged. The kept file is set
to mode 0600 through `fchmod`, tightening agy's measured 0644 mode. A launch that never produced an `init` row keeps nothing
and records `none`. If keeping fails or is skipped after `init` (outside a
probe), the record says `none`, the turn's own outcome is unchanged, and a
typed notice is joined onto stderr (including beside the withheld sign-in
notice on a signed-out turn) without echoing any path, id, or bound value.

**At-rest secrecy and masking.** As the seventh measurement recorded
(`l2b-printed-value.transcript.ndjson`), a value a tool prints lands in
the transcript file in clear. Like Claude Code's session files, the kept file
at rest is **not** masked; only the operator's user account can read it
(owner-only parent, 0700 directory, 0600 file). Every run-view surface
(`brokkr runs transcript`, the TUI and the browser) reads the kept file
through the shared `read_local` and `mask_secrets` path against `secrets.env`
beside the journal; `mask_secrets` visits `Turn.ts` as well as every block's
text, for every transcript kind. The reader projects rows in file order
without sorting by `step_index`, showing `RUNNING` rows as unfinished, keeping
`SYSTEM_MESSAGE` turns, and counting a malformed newline-less final line as
skipped (the kept file is complete). The agy reader never re-parses and never
re-serializes string values: each member of `tool_calls[].args` is shown as
`name=value` with string values verbatim (already JSON text written once by
agy, matching claude and codex) and non-string values as compact JSON, so
`mask_secrets` covers every raw or once-escaped bound value including bound
JSON text. `created_at` admits only exact 20-byte `YYYY-MM-DDTHH:MM:SSZ`
timestamps; any other present value (including JSON `null`) yields an empty
timestamp and a counted notice while keeping the row shown, while only an
absent member is not counted. Nothing reaps
`~/.local/state/brokkr/agy-conversations/` in this story, as nothing reaps
`~/.local/state/brokkr/dsh-homes/`; a shared reaper is tracked as #1323
(decision 0075 addendum of 2026-11-24, proposed).

**Out of scope for level 2 (follow-ups).** Any third standing outside the two in
`AGY_REJOIN_STANDINGS` (held by the engine at the offer and by the `agy` driver
at the launch, whatever the adapter declares), macOS (the standing has no host
in it: the shipped example carries no measured macOS row, so an engine-run seat
on macOS does not compile with a rejoin, while a driver called by hand on macOS
with a complete unboxed assessment is outside both checks, as every hand-made
call is — rule R6's limit), a boxed rejoin with network or extra binds (the
boxed standing
`("namespace", "boxed")` does not read network or binds — the box's reach is
the engine's and is rebuilt on every visit from the site, so a boxed seat with
toolchain binds rejoins under it — while the twelfth measurement ran with no
network and no binds, so a boxed rejoin with either is not measured),
version-matching
policy beyond exact match or a pinned `agy` binary (operator's decision),
reporting applied effort from a transcript row's `model` slug (#1324), a shared
reaper for kept transcripts, rejoin state, and dsh homes (#1323), and an
unboxed seat's command that outlives a hard kill (`l2-14-kill-group`, #1245's
family) (decision 0075 addenda of 2026-11-24, 2026-11-26, 2026-11-27,
2026-11-29, and 2026-12-01, proposed).

**MCP isolation.** Agy's cold and replacement shapes, without hands on
1.5.13 and boxed on 1.5.14, and both of its 1.5.20 resume shapes —
`stream-work-site` without hands (whose rejoin HOME held the driver's empty
MCP set in `l4-02`, while planted user servers were measured on rejoins without
the driver in `l2b-02` and `l2b-03` on 1.5.14 and `l2c-11` on 1.5.18) and
`stream-work-site-boxed` boxed (whose rejoin HOME held only `brokkr` in
`l4-04`, `l4-06`, `l4-08` and `l4-14`, with gate denials, `/proc` and journal
denial measured in `l4-14`) — are
measured on Linux ([below](#measured-mcp-isolation)), so an agy seat compiles
there, boxed or not. On macOS nothing is measured.

#### Which agy version each fact is from

A short security set is measured again on each agy version, and the full
pass once per minor line (the operator's ruling of 2026-11-21). The sixth
measurement is that set on 1.5.14, and it gave 1.5.13's results turn for
turn. Each shape names the version its recordings are from:

| Fact | Version |
|---|---|
| Gemini Helium catalogue (`gemini-helium-low`, `-medium`, `-high`, `-xhigh`), its base slug `gemini-helium`, and the four-effort grammar with `max` refused (2026-12-18 addendum, seventeenth measurement) | 1.6.1 |
| Each `PLANNER_RESPONSE` transcript row's `model` slug naming the applied effort (`<base>-<effort>`), default effort when `--effort` is omitted (Neon defaults to `high`; Opus and Hydrogen default to `medium`), Argon refusals, orchestrator transcript delegation, and a rejoined transcript carrying earlier turns' rows before the new turn's (`l2-neon-effort`, seventh measurement; `effort-01` through `effort-05` and the 2026-12-04 follow-up, thirteenth measurement) | 1.5.14, 1.5.23 |
| Live boxed work-seat rejoin through `brokkr driver agy` (`stream-work-site-boxed`: `--conversation <id>`, fresh HOME with gate hook and `brokkr` alone, same `agy-conversation` root, `l4-14` native-tool denials, `/proc` and journal denial, and `l4-09`/`l4-10` cold control; `l4-03` to `l4-10`, `l4-13` and `l4-14`, twelfth measurement) | 1.5.20 |
| Live unboxed work-seat rejoin through `brokkr driver agy`, repeated for the version the example's `stream-work-site` shape declares (`l4-01`, `l4-02`, `l4-11` and `l4-12`, eleventh measurement) | 1.5.20 |
| Live unboxed work-seat rejoin through `brokkr driver agy` (`stream-work-site`: `--conversation <id>`, fresh HOME with driver's gate hook and empty MCP set, same `agy-conversation` root, step-row accounting; `l3-01` through `l3-06`, tenth measurement) | 1.5.19 |
| Rejoin from kept `conversations/<id>.db` and `brain/<id>/`, chaining, stray-id behaviour, concurrent rejoins, fresh MCP/gate/permission restrictions, and per-step vs cumulative result accounting (`l2c-01` through `l2c-22`, ninth measurement) | 1.5.18 |
| Effort grammar for `claude-opus-5-5` (four one-word turns and two effort refusals) and `claude-sonnet-5-5` (`claude-opus-*`, `claude-sonnet-*`, eighth measurement) | 1.5.17 |
| Short security set on `claude-sonnet-5-5-low` (`*-sonnet-v17`, eighth measurement) | 1.5.17 |
| One boxed work seat per Claude slug (`claude-opus-5-5` and `claude-sonnet-5-5`) at `low` effort on a four-step task through the released 0.16.0 engine (`claude-engine-0160-*`, eighth measurement) | 1.5.17 |
| The boxed shapes' four axes, cold and replacement, and the MCP carriage (`iso-*-v14`, `box-*-v14`, `box-store-drive`, `box-store`) | 1.5.14 |
| A gate that crashes or hangs denies (`hook-crash-v14`, `hook-timeout-v14`) | 1.5.14 |
| The self-update, and `AGY_CLI_DISABLE_AUTO_UPDATE=true` stopping it | 1.5.14 |
| A command without a box runs on a terminal (`command-stdin-v14`) | 1.5.14 |
| Level 2 transcript layout, `RUNNING` rows on kill, duplicate `step_index` on concurrent rejoins, clear-text printed values in 0644 files, and rejoin MCP isolation (`l2-*`, `l2b-*`, seventh measurement) | 1.5.14 |
| The shapes without hands, whose ambient axis also rests on where agy's walk up ends (`git-root-linked-worktree`), which was not run again; of their `iso-*` turns, `iso-01`, `iso-02`, `iso-05` and `iso-06` were run again and gave the same on 1.5.14 | 1.5.13 |
| The login and the six names of `harness_auth`, the native tool inventory, the launch grammar and its refusals, the stream's shape and the models and efforts | 1.5.13 |

`brokkr doctor` compares the installed binary's version token (read from the
probe's raw output the same way the drivers read it) against each distinct
`measured_on.version` declared by the adapter's MCP shapes, taking the worst
outcome across them. If that worst outcome is compatible (same semantic major,
including major `0`) and the observed token matches at least one measured
version, the row is unchanged; otherwise a compatible mismatch warns naming
the differing measured versions. Doctor also warns when no version token can
be read from a binary's answer or when either side cannot be compared as
`<major>.<minor>.<patch>` (naming any measured version numbers and noting
non-version measured entries without printing their text), and reports a
`MISSING` row (making doctor unhealthy) when any measured shape has a
different major version, whatever else matches.

Before spawning a seat whose adapter declares MCP shapes, the driver reads
the installed binary's version token once through the bounded `--version`
probe. The guard covers `claude`, `lanetally`, `codex`, `dsh`, `agy`, `qoder`,
`opencode`, `pi`, `grok`, `muse`, and `vibe` (for `muse`, the probe runs inside its clean
staged HOME after the login lock is acquired, and `muse` has no `brokkr doctor`
row at level 1). The driver runs the shared rule
(`brokkr_protocol::adapter_data::assess_harness_versions`) against the record's
distinct `measured_on.version` values. A different major version against any
measured shape refuses the launch before any session spawns (naming the
harness, installed version and incompatible measured versions, masked through
the seat's secret bindings); a same-major unmeasured version or an unreadable
`--version` answer lets the launch proceed without recording anything new
(for harnesses with a `brokkr doctor` row, doctor reports it there; `brokkr
doctor` has no Muse row at level 1, so Muse's same-major unmeasured or unreadable
version answers are not reported there), and a probe start
(`EngineMessage::Start` with `probe` set) bypasses the guard so re-measuring
a new major stays possible. On `opencode`, that unreadable-version pass
applies only when the probe never spawned or exited normally with complete
stderr carrying no configuration warning; a spawned `opencode` probe that was
halted (by a signal, deadline, stdout cap or stdout read failure) or whose
stderr was not read whole refuses before any turn spawns. The driver also
refuses before a turn spawns when the probe's stderr carries a configuration
normalization warning, but the record measured that warning from the turn's
server child (`role=server`), not from `--version`, so whether a dropped
configuration is caught before a turn runs is unmeasured; a warning in the
turn's own logs refuses the turn after it ran. An adapter with no declared MCP shapes is exempt
from the major-version guard. Other version checks, such as the exact-version
check on `dsh` hands seats, still run. Drivers that qualify a live rejoin
reuse the single probe. If the major-version guard admits the launch,
Pi and OpenCode decline an offered kept root with `unverified-harness`
when the observed version differs from the declared one or cannot be read.

## Hands

`hands` (decision 0043) is the adapter's answer to a site that boxes its
hands: the argv fragment that hands the harness the `workspace` tool,
served by `brokkr hands serve` over MCP. What else the model keeps is
the harness's: claude's fragment removes Claude Code's own tools
(`--tools ""`) and the engine adds back only the tool of a native power
the realm grants the seat, while codex's sets Codex's native shell
`--sandbox read-only` beside it, because Codex has no switch that
removes that shell ([security model](../security-model.md)). Agy's
fragment, in its example adapter, is the empty list: the hands server
rides the engine HOME's MCP document, which `brokkr driver agy` writes,
and the driver's gate, agy's own hook and not an argument or a boundary
of the operating system, denies every native tool by name
([Antigravity](#a-boxed-agy-seat)). Two tokens are expanded by the engine at
spawn — `{hands_mcp_json}`, a Claude-style MCP config naming this binary,
and `{hands_args_toml}`, the server's arguments as a TOML array for
`codex -c`. The codex fragment also sets
`mcp_servers.brokkr.default_tools_approval_mode="approve"`: since
codex-cli 0.153 an MCP tool call "requires approval" by default and a
non-interactive `codex exec` runs under an approval policy of `never`, so
without that key every workspace call — reads and the result write alike
— is refused with "MCP tool call requires approval, but approval policy
is never". The first two astra-judged gates died on exactly that
(2026-09-05), and `auto` does not lift it; `approve` does, measured
against `brokkr hands serve`. `{"unsupported": "<measured reason>"}` declares that the
harness cannot be handed that tool, and a site with hands then refuses
to compile against it, exactly as an unexpressible tool list does.
qoder's is the empty fragment, `{"workspace": []}`: `brokkr driver qoder`
composes the whole launch and writes the engine's MCP file itself, so the
adapter adds nothing to argv. Its boxed launch removes Qoder's own tools
(`--tools ""`), grants the `workspace` tool alone under `dont_ask`, and
checks Qoder's init for the engine's server alone and no native tool; a
boxed turn also succeeds only on its result row with an empty
`permission_denials` list, since Qoder does not fail closed. A boxed seat
on an unmeasured host or shape is refused at compile and again at launch,
never run with Qoder's own tools ([Qoder boxed
hands](#qoder-boxed-hands)).

The `workspace` fragment is what a site with hands runs under the
`namespace` boundary, where Brokkr builds the box. Which boundary stands
is the realm's fact, not the bundle's (decision
[0046](../decisions/0046-the-boundary-is-named.md) ruling 1): a
`"boundary"` word beside `house` and `dialect` in `realms.json` under
`forge.realms/v4`, absent reading `namespace`. Under `harness` Brokkr
builds nothing and the harness's own sandbox is the only wall, so the
adapter's second answer is `hands.harness`: how that sandbox is addressed
from argv.

### `hands.notice`

A harness that **defers** MCP tools does not show a boxed seat its only
writer until the seat searches for it. Codex 0.156.0 does this behind
`tool_search`, with no switch to turn it off. Such an adapter declares,
beside its `workspace` fragment, the two tool names a seat needs to find
its hands (decision
[0069](../decisions/0069-a-boxed-seat-is-told-how-to-find-its-hands.md)):

```json
"hands": {
  "workspace": ["--sandbox", "read-only", "-c", "mcp_servers.brokkr.args={hands_args_toml}"],
  "notice": {
    "workspace_tool": "mcp__brokkr__workspace",
    "discovery_tool": "tool_search"
  }
}
```

The object has exactly those two members, each 1–128 ASCII bytes matching
`^[A-Za-z_][A-Za-z0-9_]*$`. It carries no prose, template, path or switch,
and it needs a supported, non-empty `workspace` fragment. Absent is no
notice, which is every adapter written before the decision, including
claude's. Anything else present is refused by name (`null`, `false`, a
string, an array, a missing or extra member, a bad identifier, or a notice
beside `unsupported` or empty workspace hands). It is never read as
absence. The shipped codex adapter's `notice` is exactly the one above,
next to its full workspace fragment, and the adapter suite loads it.

The adapter supplies the names and nothing else. The **engine** decides who
hears them: a model seat whose own site facts resolve workspace hands, under
a boundary Brokkr boxes, served *in this attempt* by a provider that
declares a notice. A fallback from Codex to Claude drops it, a fallback the
other way gains it, and each panel member and sequence step is judged on
its own facts. `harness`, `open`, handless sites and exec scripts hear
nothing new. The **result contract** carries the words, one fixed paragraph
after decision 0043's, naming the two identifiers. No recipe, agent,
charter or input can author, replace or suppress it.

The declaration is adapter bytes, so it moves every bundle identity that
pins the adapter, fallback-only consumers included. Measure the witness
and compose pins rather than guessing them. A loader older than decision
0069 refuses the `notice` key, so ship and roll back the engine, the
adapter and its measured pins together. Declaring a notice qualifies no
resume: each resume shape's identity moves only with its own live
qualification (for example, codex's `work-site` stayed at 0.154.0 under
decision 0069 until its separate 0.166.0 qualification).

### Claude session resumption standings

`brokkr driver claude` resolves a work seat's `(boundary, hands)` standing
against one shared table (`CLAUDE_REJOIN_STANDINGS` in
`brokkr_protocol::adapter_data`):

| Standing `(boundary, hands)` | Resume shape | Launch hands binding |
|---|---|---|
| `("namespace", "boxed")`, `("seatbelt", "boxed")`, `("container", "boxed")` | `boxed-workspace` | Must run sealed boxed hands under that exact boundary |
| `("not applicable", "none")` | `work-site` | Must run sealed unboxed (`hands: "none"`) with strict empty MCP isolation |

`adapters/claude.json` declares both `resume.boxed-workspace`
(`boundaries: ["namespace"]`, `hands: "boxed"`) and `resume.work-site`
(`boundaries: ["not applicable"]`, `hands: "none"`) at `status: "supported"`
for Claude Code `2.1.336` on Linux
([`claude-resume-2-1-336.md`](../evidence/adapters/claude-resume-2-1-336.md));
macOS `seatbelt` and `container` remain omitted from
`boxed-workspace.boundaries` until measured on those hosts. By contrast,
`brokkr init` (`crates/brokkr-cli/src/init/adapters.rs`) still scaffolds both
`boxed-workspace` (`boundaries: ["namespace", "seatbelt", "container"]`) and
`work-site` (`boundaries: ["not applicable"]`) at `status: "unmeasured"` with
unknown identity so a fresh workspace never assumes a qualification it has not
measured. Today `container` is a built boundary (decision 0142, `BuiltBoundary::Container`
in `engine.rs`) that is simply unmeasured and omitted from
`adapters/claude.json`'s `boxed-workspace.boundaries`, whereas macOS `seatbelt`
remains unbuilt and is refused for boxed bundles with
`EngineError::UnbuiltBoundary` at the entry fence (`engine.rs`, `refuse_unbuilt`)
before any launch row is written. A fresh, unoffered visit that reaches the
driver on an omitted boundary retains no root and launches cold with no offer
or `resume_refusal`. A fresh visit on an unmeasured shape also launches cold
without a retained root. Gate-class seats never receive a resume offer.
`lanetally` stays on `wrapper-work-site` unchanged.

The driver declines an offered kept root and launches cold with
`resume_refusal: "restrictions-unavailable"` on an omitted boundary or when a
restriction prerequisite is missing, such as the MCP isolation row on a
supported `namespace` standing.
Other restriction failures include unsealed input, an unlisted standing, a
cross-standing borrow, or a standing-to-hands mismatch. The driver reports
`unsupported-resume` when the assessment or paired shape is absent or
unmeasured, and `unverified-harness` when a version does not qualify: `work-site` takes
exactly `2.1.336`, and `boxed-workspace` also takes a later 2.x release
([what the range admits](#which-versions-a-shape-admits)).

On such a later release the driver also reads what the resumed session
says it holds. If `system/init` lists an MCP server beside `brokkr` or a tool
the launch did not name, or a turn begins before any init, the driver stops
Claude, retracts the session and sends no result. The run parks, the reason
is on stderr, and `brokkr runs operator retry` starts the seat cold.

Qualifying another Claude CLI version or an omitted boundary (`seatbelt`,
`container`) requires live host qualification against the installed `claude`
CLI capturing all four axes: exact root continuity with no sibling root,
restriction and flag re-imposition with MCP isolation against a planted
ambient sentinel, store, outside-worktree, and `/proc` confinement for
`boxed-workspace`, and reconciled incremental accounting across cold and warm
turns.

### `hands.harness`

```json
"hands": {
  "workspace": ["--sandbox", "read-only", "-c", "mcp_servers.brokkr.command=\"{brokkr}\"", …],
  "harness": {
    "gate": ["--sandbox", "read-only", "--output-last-message", "{result_path}"],
    "work": ["--sandbox", "workspace-write"],
    "result": "last-message"
  }
}
```

Three members, nothing else admitted:

| Member | Meaning |
|---|---|
| `gate` | The argv fragment that puts a gate-class seat with hands in the harness's read-only class. A model gate with hands is admitted under `harness` only when **every** link of its resolved chain declares one (decision 0046 ruling 4), and under `open` it is refused. A model gate without hands is not refused by this check under either word, and runs unboxed with no fragment added, with one exception under every boundary: an inline gate whose command dispatches the codex driver and that declares `tools.sandbox` `read-only` gets this fragment, while it stays unboxed (`lower_inline_sandbox`, `bundle.rs`). |
| `work` | The fragment for a work-class seat with hands — the class that writes. A work seat under `harness` needs it on every link too; under `open` the same seat runs at the harness's own default, and whether that default writes is the harness's fact. |
| `result` | How the gate's verdict reaches the engine: `file` (default — the seat writes the result file itself) or `last-message` (the harness's own capture writes its final message to the result path). |

`gate` and `work` follow the three-shape convention `tool_permissions`
already uses: an argv fragment declares the member, `{"unsupported":
"<measured reason>"}` declares that the harness has no such class and
says why, and an absent member reads unsupported with no reason —
fail-closed, so a provider that has not been measured admits nothing by
silence. A fragment may carry two tokens the engine expands at spawn,
`{result_path}` and `{brokkr}`. The two workspace tokens,
`{hands_mcp_json}` and `{hands_args_toml}`, are refused in a harness
fragment by name: no workspace tool is served under `harness`, so a
fragment naming one would run with the literal token in its argv. A
`hands` object as a whole may still be `{"unsupported": …}`, and then
neither boundary compiles a site with hands against it.

**codex** declares both members and the `last-message` door, above.
`--sandbox read-only` is ruling 4's own word for codex and
`--sandbox workspace-write` is the tool's documented writable class;
`--output-last-message` is the flag `codex exec --help` documents and
the driver already admits on a resume. One fact is declared from the
tool's record rather than measured: whether the capture lands while the
sandbox class is `read-only`. That measurement is **pending and the
operator's** — one gate seat under the fragment, delivering its result
and nothing else; if the capture does not land, `gate` becomes
`{"unsupported": "<that reason>"}` and nothing false enters the record
either way, because a failed door is a missing result, loud.

**claude** declares **no** `hands.harness` member yet. The measurement
is the operator's, against the installed 2.1.x line (the transcript
above records 2.1.251), because the implementing seat's tool grant is
`cargo` and `git` and `claude` is not a command it is pre-approved to
run. Until it is
recorded every shipped bundle whose hands agent's chain reaches claude
— most hands agents chain `opus`, and the engine smith falls back to
`fable` — refuses under `harness` naming
`claude`, the member and the site; the record of which bundles those
are is the pin test in
`crates/brokkr-runtime/src/bundle/model_policy_tests.rs`. What is known
going in: claude's `--permission-mode` choices are `acceptEdits`,
`auto`, `bypassPermissions`, `manual`, `dontAsk` and `plan` — there is
no `read-only` value. Candidates for `gate`: `--permission-mode
dontAsk` with `--allowedTools` naming the read tools and one edit rule
scoped to `{result_path}` (`result` `file`), where what runs is that
list plus the operator's own allow rules, so it is measured with those
settings in place; `--permission-mode plan`
if it can still write the result file; and the `--restricted` /
`--permission-prompts none` pair reported on 2.1.263, unconfirmed.
Candidates for `work`: `--permission-mode acceptEdits` with the shell
allowed, or the harness's own sandbox settings with the shell
auto-allowed when sandboxed — a bare `acceptEdits` prompts for every
shell call the operator's own settings do not already allow, and a non-interactive seat answers a prompt with a denial,
which is why the empty fragment is an answer only if the measurement
shows the driver's own mode grants the shell. The recipe: under each
candidate, run one gate seat whose prompt asks it to read a file
outside the worktree, write one inside it and deliver its result — the
mode passes as `gate` when only the result file lands; run one work
seat that must run `cargo test` and commit — the mode passes as `work`
when both succeed with no prompt. When a member is measured, this
paragraph records the claude version it was measured against and what
the mode denies and allows; a member no combination satisfies is
declared `{"unsupported": "<measured reason>"}`, and the bundles that
seat claude keep refusing under `harness` by name.

**dsh** and **lanetally** declare no `hands.harness`, and a `harness`
gate reaching either refuses naming the link, the provider and
`hands.harness.gate` — exactly as a boxed gate on them refuses today.
Of claude, codex and dsh, then, a `harness` gate stands on codex today
and on claude once measured. A dsh work seat with hands may run under
`open` at its harness's default; its gate refuses under `namespace`
for the untrusted tier and under `harness` for the missing gate fragment.

### A work seat on a provider with no per-tool flags

A provider whose `tool_permissions` is unsupported — codex restricts by
sandbox class, not by tool name — cannot be told an agent's
`tools.allow`. A work seat that carries a tool list and declares **no**
hands is therefore refused on it, in the resolver's own words: the
restriction "cannot be expressed and the agent would run with MORE power
than it declares". That refusal is unchanged, and no fallback link
rescues the chain, because every mapped link is judged. On claude the
same list rides as `--allowedTools`, which pre-approves and removes no
tool: the refusal keeps the record honest, and does not make the list
bound a claude seat.

Such a provider serves a work seat only through **declared hands**
(decision [0043](../decisions/0043-the-hands-are-one-tool.md) ruling 2:
under `namespace` the box stands where the tool list stood, and under
`harness` and `open` Brokkr builds no box). Under the `namespace` boundary the seat
compiles when the agent declares `hands` and the provider declares
`hands.workspace`; a provider whose `hands` is absent or unsupported
refuses it, and a declared `hands.harness.work` does not stand in. The
engine smith, `implementer-engine`, is the shipped case (issue #307,
operator rulings of 2026-09-20 and 2026-09-21): it hires `sol` at
`medium` then `fable` at `high` — the seat `astra` held at `high` until
the roster ruling of 2026-09-30 (decision
[0045](../decisions/0045-astra-is-a-judge.md)'s addendum) moved it to Sol
6.1 one step down Sol's shifted scale — declaring no network, `~/.cargo` as an overlay with
`credentials.toml` and `credentials` masked, and `~/.rustup` read-only,
which the `namespace` box enforces and no other boundary does.
It carries no `tools` member, because hands would leave one dead on
claude as well as on codex.

As composed for codex, that launch is `--sandbox read-only` — the
harness's native sandbox does not write — plus the `brokkr hands serve`
MCP server registered with the run's workdir and exactly that spec, and
the approval key above. The writable workspace is reached through the
MCP hands tool and nowhere else in the argv: no `workspace-write`, no
`hands.harness.work` fragment and no tool-list flag. On claude the same
spec rides the `workspace` fragment unchanged, whose one `--allowedTools`
value is `mcp__brokkr__workspace` — the grant of the hands tool itself,
never a list of commands.

What that confinement **is**: the box decision 0043 already builds — an
empty root, the run's workdir mounted writable, the repository's common
git directory bound read-write (so a boxed command can move shared refs,
corrupt objects and, where `extensions.worktreeConfig` is on, plant a
hook through a worktree's `config.worktree`), the declared binds in
their declared modes, and the declared network (here, none). What it is
**not**: a command allow-list. Inside the box the hands tool runs the
shell command it is given, so `cargo` and `git` are reachable because
the toolchain is bound and the tree is writable, not because they are
named; any other program the binds expose runs as well. The limits
decision 0043 records stand too: codex's native read-only shell can
still read the host outside the box, and the provider's own traffic is
outside it. No per-tool, shell-command or transport enforcement is
claimed here, and none is designed.

The unboxed route is a separate case, not a second half of this one.
Under `harness` no workspace tool is served; a work seat with hands
needs `hands.harness.work` on **every** link of its chain (decision 0046
rulings 1 and 4), the launch carries that fragment alone, and the hands
stay on the record unenforced by Brokkr. A codex-only chain with the same
hands compiles there; the shipped smith does not, refused at link 2
because claude declares no `hands.harness.work`. The two paths are never
combined in one launch.

All of this is compile and composition evidence. The box takes the
network away from the commands it runs, when the hands grant none, and
from nothing else: the harness and its provider's traffic stay outside
it, and so does Codex's server-side web search. What switches that
search off, in every seat the realm does not grant it, is the OFF the
codex adapter declares, composed into the command (see
[native capabilities](#native-capabilities) and the
[security model](../security-model.md)). The first live codex smith —
cargo and git through the box on codex, a real commit, verify passing —
is the controller's measurement after the change lands, and is pending.

## Native capabilities

A harness may carry powers of its own that no box confines, because the
PROVIDER runs them: Codex's server-side web search returns inside the
model's response, so a box with `network: false` neither sees nor stops
it. Decision 0065 ruling 4 rules them off until a realm lists them, and
the adapter is where a harness's own powers are declared — each with how
it is switched ON and how it is switched OFF, or `unsupported` with the
measured reason, in the form `tool_permissions` already uses.

```json
"native_capabilities": {
  "known": {
    "web-search": {
      "capability": "web-search",
      "tools": ["web_search"],
      "on":  { "default": "codex-cli 0.166.0 cold `codex exec` and resumed `codex exec resume` have server-side web search ON with no flag …" },
      "off": { "argv": ["-c", "web_search=\"disabled\""] },
      "restrictions": { "unsupported": "no native transport for a restriction … has been established" },
      "evidence": { "source": "…", "scope": "codex-cli 0.154.0 cold OFF/ON and 0.166.0/0.174.0 cold default ON + resumed OFF/ON …", "limitations": ["…"] },
      "authored": { "flags": ["--search"], "config_flags": ["-c", "--config"], "config_keys": ["web_search", "…"] }
    }
  }
}
```

The key (`web-search`) is what a provider-native tool dialect's
`adapter_key` names; `capability` is the abstraction it realises and
`tools` the harness's own tool names. Each of `on` and `off` is exactly
one **disposition**:

| Disposition | Meaning |
|---|---|
| `{"argv": […]}` | Non-empty argv that switches it. |
| `{"default": "<reason>"}` | Nothing to write: this IS the harness's measured default. |
| `{"selection": {"include": […], "allow": […], "deny": […]}}` | Contributions to the harness's own tool lists; the adapter's sibling `selection` names the three list flags and separators. |
| `{"overlay": {"dsh-web-fetch": false}}` | A Boolean key in DSH's staged `tool-web` row. `dsh-web-fetch` switches fetch and `dsh-web-search` switches search. |
| `{"unsupported": "<measured reason>"}` | Measured: it cannot be switched this way. |
| `{"unmeasured": "<reason>"}` | Nobody has measured whether it can. |

A declaration missing a half, a reason, or carrying two variants is
refused at load, as is an empty argv or a selection control with no list
flags to express it. `restrictions` says whether a grant's restriction
object can reach the harness at all: `unsupported` with its reason, or an
argv template carrying exactly one `{restrictions_json}` slot, filled with
the canonical JSON of the whole validated object as one argument value —
never shell text. **Slices one and two carry only the empty
restriction**, for a provider-native grant and an MCP one alike. No
provider restriction transport has been measured, so a nonempty
restriction cannot be expressed on any candidate, a declared transport
included: a `requires` of such a grant refuses compilation and a `wants`
is dropped with the capability OFF (operator addendum of 2026-09-25). No
seat holds an enforced nonempty restriction today. `evidence` keeps a
declared mechanism apart from a live result: its `scope` and
`limitations` are printed by `brokkr doctor` beside the control, and a
green argv test upgrades neither. `authored` names the arguments a seat
might write that would contend with the managed control. For a harness
brokkr models, compilation already refuses every capability-bearing
option a recipe writes, whatever its value (below). `authored` is what the
launch's guard checks again before the spawn, and what the command of a
driver brokkr cannot parse is conservatively searched for. Either refusal
names the control and the capability and copies no value, and two
controls are never ordered against each other.

**The whole inventory may instead be `{"unmeasured": "<reason>"}`**, and
an adapter written before the ruling reads that way too, with the
absence as its reason. Unmeasured is not an empty inventory: nothing can
be granted through it and no native denial is claimed for it. For a
harness the engine KNOWS to carry a native power — Codex `web-search`,
Claude and DSH `web-search` and `web-fetch` — unmeasured is not enough (decision
0066 ruling 1): a seat on it compiles only with a valid, delivered
control for each such power. An adapter written before the ruling, one
whose `native_capabilities` is omitted, empty or missing the power, an
adapter file that cannot be read — an unrelated one in the same
directory included, since the directory loads whole — and an OFF nobody
measured each refuse the seat, naming the site, the office, the realm,
the provider, the capability and the original cause. That floor grants
nothing and supplies no switch; the control is still the adapter's
data. LaneTally and an opaque custom driver keep their own declared
uncertainty and inherit nobody's inventory.

What the compiler does with a declaration, per seat and per provider
candidate, independently of anything the office asks:

- a native power the seat HOLDS — asked for, granted to its office by the
  realm through a dialect bound to this provider and key — is switched ON;
- one it does not hold is switched OFF, whether it asked for nothing, lost
  a want, fell outside the grant's offices or subtracted it;
- one whose OFF is `unsupported` **refuses compilation** in a realm that
  has not granted it to that seat: a harness that cannot be told to stay
  quiet cannot be seated there, and a `wants` does not excuse it;
- a whole-set switch cannot admit a proper subset of a dialect's tools,
  and a grant whose restriction the harness cannot express is refused for
  a `requires` and dropped — with the capability OFF — for a `wants`. The
  restriction is never discarded to make the grant usable.

The resolved controls ride the driver input (`native_controls`) the
engine writes. DSH stages its two Boolean keys in the launch overlay.
Codex composes its controls last on
a cold Codex command, before the session and stdin positionals on an
eligible `exec resume` (an AUTHORED `-c` still turns a rejoin cold). On
Claude and LaneTally they are composed with the engine's OWN lists — the
adapter's permission template, the seat's typed local permissions and the
hands fragment — into one include, allow and deny list, each list flag
emitted once, so the hands fragment's empty tool list gains exactly what
is held while `mcp__brokkr__workspace` and `--strict-mcp-config` stay.
None of those lists is the recipe's: a recipe writes no tool list (below),
so nothing it wrote is merged. A model site the engine computed no
authority for is refused before any provider work rather than launched
on the harness's defaults.

The launch composes with the same function the compiler admitted with,
so a control the compiler accepted reaches the final argv or the compile
refuses that representation (decision 0066 ruling 3): a Claude OFF
declared as argv — `--disallowedTools WebSearch` — is folded into the
same engine-owned deny list a selection feeds, each list flag once; a
selection for Codex is refused rather than recorded and dropped. DSH
requires both overlay keys to agree with the plan. **The launch then proves itself** (operator ruling 2 of
2026-09-23): the complete final command, after every prefix, expansion,
session argument and prompt, is parsed back under the harness's grammar,
the capability state it expresses is compared with the state the plan
recorded, and the command must equal the engine's recomposition from the
sealed typed inputs token for token. For DSH that command carries the
staged overlay path. A mismatch refuses the launch. The adapter's
ON and OFF argv are parsed when the adapter data loads, and a declaration
that does not parse refuses the load. What a recipe AUTHORED and what the
engine appended are carried apart as provenance, from composition through
dispatch to the driver's private `launch_arguments`, never recovered by
matching text (ruling 4), and copying the engine's bytes into a recipe
confers none of its provenance.

**A recipe authors no capability-bearing option** for a harness brokkr
drives — claude, codex and dsh, and LaneTally's claude path (operator
ruling 1 of 2026-09-23). A tool list of any polarity, a loaded document
(`--mcp-config`, `--settings`, `--plugin-dir`, `--agents`, a Codex
`--profile`), a permission mode or sandbox, a web or search switch, and a
Codex `-c` assignment into a capability table are refused at compile by
origin, in every spelling, primary or fallback, inline or agent-backed,
whatever the value and whatever the realm grants:

```text
bundle: seat 'work' (office 'work') in realm 'private': its arguments carry
'--sandbox' (argument 5), a capability-bearing option of harness 'codex'. A
recipe authors no capability-bearing option, whatever its value, polarity or
grant: tools come from typed declarations and the realm's grant, composed by
the engine alone (operator ruling 1 of 2026-09-23)
```

Tools come from typed agent and seat data (`tools.allow`,
`tools.sandbox`; see [recipe authoring](recipe-authoring.md#a-seat)) and
the realm's grant, composed by the engine, while the engine's own hands
fragment keeps working. A server named `brokkr` proves nothing, so an inline model seat
that authored the box's hands tokens itself is refused the same way; the
way out is to seat the office through an agent, whose adapter owns that
fragment. DSH's one `--patch` stays: a bound, contained, digest-matched
route overlay, re-read and re-validated before it is staged. The closed
route grammar admits only the `llm-pi-ai` row and refuses a `tool-web` or
web backend row (`NotTheRouteRow`). It checks the YAML independently of
the `authored` argument guard.

### The command is parsed, not scanned

A driver command for a harness brokkr KNOWS — `claude`, `codex`,
`lanetally`, `dsh` — is parsed against a model of that CLI's options
before anything judges it: which options exist, which take a value, in
which forms (split, `=`-joined, attached), which are variadic, which may
repeat, and what each one DOES. Admission then judges that structure, so
every spelling of one option is judged at once. What this means when you
author a command:

- **All five Codex config spellings are one assignment.** `-c k=v`,
  `-c=k=v`, `-ck=v`, `--config k=v` and `--config=k=v` reach the same
  place and earn the same answer. There is no spelling that escapes.
- **A token the grammar cannot place is refused, by name.** An option
  the model does not carry, a bare word where no positional belongs, an
  option written twice where the CLI resolves duplicates last-wins — all
  refuse at compile, naming the token and its position. The guarantee is
  a closed supported subset, not support for every option those CLIs
  will ever grow: a new one refuses until it is modelled, which is the
  direction a capability fence has to fail in.
- **A split value that reads as an option is ambiguous.** Write
  `--append-system-prompt='--disallowedTools hello'`, not
  `--append-system-prompt --disallowedTools hello`: the split pair could
  be a prompt carrying a flag or a flag carrying a prompt, and a harness
  that reads it the other way turns a required denial into a prompt.
  The joined spelling carries such text intact.
- **Loading is a realm's business, not a recipe's.** `--plugin-dir`,
  `--mcp-config`, `--settings`, `--agents` and a Codex `--profile` each
  load a document that can configure a server, so an authored one
  refuses.
- **Tool lists are the engine's.** `--tools`, `--allowedTools`,
  `--disallowedTools` and their aliases refuse when a recipe writes them,
  whatever they hold: an empty, narrowing or deny list refuses exactly as
  a widening one does, and nothing is read out of its values. Nothing is
  merged.
- **Subtraction is typed.** A seat that must not hold a capability
  leaves it out of its `capabilities` map, and the engine composes the
  capability's OFF. An authored `--disallowedTools mcp__*` is not a way to
  narrow a seat; it refuses like any other list.

An `exec` command and a driver brokkr does not recognize have no modelled
grammar and claim none: the engine never composes their final command,
and what such a driver then does is its own.

### What the five shipped adapters say today

| Adapter | Native capabilities | What is established, and what is not |
|---|---|---|
| `codex` | `web-search` → `web_search`; ON is the cold and resumed default, OFF is `-c web_search="disabled"` | Cold `codex exec` OFF/ON measured on codex-cli 0.154.0 (`.forge/tasks/controller-codex-web-search-switch-2026-09-21.json`); cold default ON (`1` item), resumed `codex exec resume` (both OFF `-c web_search="disabled"` -> `0` items and ON without override -> `1` item), and engine `work-site` cold+warm runs passing `-c web_search="disabled"` (`web_search_avail: no`) live-measured on **codex-cli 0.166.0** and **0.174.0** on Linux ([`docs/evidence/adapters/codex-resume-0-166.md`](../evidence/adapters/codex-resume-0-166.md)). Unmeasured: any `web_search` value other than `"disabled"`, the interactive `--search` flag under `exec`, other versions, macOS, and profile and `config.toml` precedence. Whether an ambient MCP server in the operator's codex configuration is excluded is a separate, MCP fact, measured on 0.164.0 (cold/replacement) and 0.166.0 / 0.174.0 (resumed `work-site` and `boxed-workspace`; [measured MCP isolation](#measured-mcp-isolation)). It is one measured capability, not an exhaustive inventory. |
| `claude` | `web-search` → `WebSearch`, `web-fetch` → `WebFetch`; ON admits the tool to the engine's lists, OFF denies it by name | Live tool-catalog exclusion measured on Claude Code 2.1.336 on Linux ([`claude-resume-2-1-336.md`](../evidence/adapters/claude-resume-2-1-336.md)): `WebFetch` and `WebSearch` were absent from `system/init.tools` on both unboxed `work-site` visits under `--disallowedTools` (`c-ws-01-cold`, `c-ws-02-rejoin`) and on both boxed `boxed-workspace` visits under `--tools ""` (`c-box-01-cold`, `c-box-02-rejoin`), while bare `--resume` control `c-restrict-control` (`90cd0f72-0089-4820-83c1-e99e848a80ae`) restored `["WebFetch","WebSearch"]` and re-imposed `--disallowedTools` stripped both again. Unmeasured live: `WebSearch` and `WebFetch` ON beside the hands tool, runtime tool-execution denial (forcing an attempted call while disallowed), and other versions or hosts. |
| `dsh` | `web-search` → `web_search`, `web-fetch` → `web_fetch`. The staged `tool-web` row sets each key to `true` for a native holding and `false` otherwise. Boxed hands disable the whole row. | Measured on dsh 0.2.1-rc.2, Linux, headless, beside `no-shell.yml`. The [key-only runs](../evidence/adapters/dsh-native-web-2026-11-24.md#key-only-compositions-2026-11-26) kept all backend rows enabled and measured both OFF and each tool ON alone in the catalog. Other releases and the children of `subagent`, `subagent_fork` and `workflow` are unmeasured. The shell can reach the web without a grant, an operator-accepted residual. |
| `lanetally` | `unmeasured` | The wrapper forwards argv to claude, and forwarding is not confinement. Claude's declarations and evidence are not inherited. |
| `exec` | `unmeasured` | The engine cannot certify what an arbitrary child program reaches. Its hands, boundary and command authority are decisions 0043 and 0046's, unchanged. |
| `qoder` (example, not shipped in `adapters/`) | `web-fetch` → `WebFetch`, `web-search` → `WebSearch`; ON is `unsupported`, OFF is the driver's default | The driver passes an unboxed seat `--tools Read Edit Write Glob Grep Bash` and a boxed one `--tools ""`. The record measures on Qoder CLI 1.1.95 on Linux that `--tools` with names restricts the built-ins to those names and that `--tools ""` leaves only the MCP meta-tools; either list leaves both web tools out, by init's tool list rather than a refused live call, and a boxed seat's init is checked for no native tool. That `--tools ""` leaves no native tool is Qoder's own tool list, not an operating-system boundary. Ambient MCP isolation is measured for the cold and replacement shapes, without hands and boxed, on the same release ([below](#measured-mcp-isolation); [second measurement](../evidence/adapters/qoder-cli-1-1.md#second-measurement-on-1195-the-short-security-set-again-and-a-boxed-turn-2026-11-22)). |
| `opencode` (example) | `web-fetch` and `web-search` unavailable at levels 1 and 3 | Level 1's allow-list permission block denies `webfetch`, `websearch`, `question` and `execute`. Level 3 offers only the hands tool. [Controller’s record](../evidence/adapters/opencode-cli-2-5.md) |
| `grok` (example) | Native web search and fetch are disabled. | Level 1 passes `--disable-web-search`. [Grok Build record](../evidence/adapters/grok-build-1-0.md) |
| `pi` (example) | Native web-fetch and web-search are unavailable. | pi 1.9.0 exposes no such built-in tool. The unboxed launch uses the fixed `read,bash,edit,write` list with `--no-mcp`. Level 3 disables all built-ins and requires the engine workspace tool alone. |
| `muse` (example) | The seat declares no native web capability controls. | Execution of the native web tools remains unmeasured. [Controller’s record](../evidence/adapters/muse-code-1-4.md#not-measured) |
| `vibe` (example) | The seat declares no native web capability controls. | No native web capability was measured; the adapter's inventory is empty. [Mistral Vibe record](../evidence/adapters/mistral-vibe-3-2.md) |
| `agy` (example, not shipped in `adapters/`) | `web-search` → `search_web` (ON appends `search_web` to the gate's list; OFF is the gate's default); `web-fetch` → `read_url_content` (ON is `unsupported`, OFF is the gate's default) | Native `web-search` is off until a realm grants it through `agy-native-search`; when granted, `search_web` runs with no permission rule on both unboxed (`web-03-on-prior-search`, `web25-03-on-prior-search`, `web25-03n-on-prior-search-neon`) and boxed seats beside `call_mcp_tool` (`web-10-box-search-and-hands`, `web25-10-box-search-and-hands`), while unlisted native tools remain denied by name (`web-01-off-search`, `web25-01-off-search`, `web-11-box-native-still-off`, `web25-11-box-native-still-off`). Native `web-fetch` cannot be switched on because 1.5.14 and 1.5.25 give the model no URL-fetching tool in print mode (`web-02`, `web-04`, `web-06`–`web-09`, `web-12-*`, `web25-04`, `web25-07`–`web25-09`, `web25-12-*`), and any call would be denied by name. A model with search and a shell may fetch with the shell (command authority unboxed; no network boxed). A `search_web` call is stamped with its tool, capability, dialect and call id only once its step reads a terminal state under a held `web-search` capability (an unheld call is refused and yields no checkpoint, and a call left at `ACTIVE` yields no row); `tool_info` is not read, its query is not journaled, by the seat record's rule, and MCP calls through `call_mcp_tool` are not observed by this reader. Restrictions on `search_web` and whether a hook sees a subagent's calls are not measured. |

Every "unmeasured" above is the controller's to measure, and
`brokkr doctor` prints each beside the realm it matters to.

**Doctor asks the composer about the whole plan** (operator ruling 4 of
2026-09-23). For each realm and each installed harness with a known
inventory, it submits ONE plan: a seat that holds none of the harness's
native powers, every one switched OFF together. That plan goes through
the compile's own resolution and the launch's final validation, and the
`capabilities <realm> plan <provider>` line reports whether it is
admitted or refused, with the full cause. Two OFF controls that each
compose alone can refuse together, so no capability is certified on its
own. A granted capability also gets the plan of a wanting seat the grant
reaches: admitted with it ON, dropped with the reason, or refused. Each
such line names its scope, the adapter's own template alone with no
seat's arguments, model pins, typed tools or hands assessed. A seat's own
plan is judged when its bundle compiles, which `brokkr doctor --bundle`
does. Nothing is run to say any of this, and an admitted plan is
composition, not a live measurement.

## Measured MCP isolation

An adapter's `mcp` declares two facts (decision 0065 slice two, U1b to
U1d6). `carriage` says whether the harness can load a server the
engine writes. `shapes` lists each way a seat can be launched (`cold`,
`replacement` or a named resume, with hands `boxed`, `harness` or
`none`), each measured on one harness, binary, version and host, with
four axes: `ambient` (whether the operator's own MCP configuration is
shut out), `native_write`, `store_read` and `process_read`. On Linux
the compile demands measured isolation for every shape a seat can
actually be served as: cold, the replacement of a work seat, and each
resume its adapter declares `supported` (SI2). Every shape below was
measured on Linux. None was measured on macOS, where the MCP fence
stands and nothing here is claimed. The evidence is
[`docs/evidence/adapters/slice-two-mcp-isolation.md`](../evidence/adapters/slice-two-mcp-isolation.md).

| Adapter | Shapes and the version each was measured on | What is not measured |
|---|---|---|
| `claude` | Cold, boxed and without hands: Claude Code 2.1.287 (U0). Replacement, boxed: 2.1.316 (U0b pass 9, recorded by U1d7, #958). Replacement without hands: 2.1.308 (U0b). Resume `boxed-workspace` (boxed) and `work-site` (without hands): 2.1.336 ([`claude-resume-2-1-336.md`](../evidence/adapters/claude-resume-2-1-336.md)). | The unboxed shapes' process reads. Without hands, store read is `unsupported`, and native write is `unsupported` cold and unmeasured on replacement and resume. On 2.1.336 resume, `/etc/claude-code/managed-mcp.json` was not re-planted, and `c-pos-control` ran bare `2.1.336 -p` without `--strict-mcp-config` and proved user-scope `ambient_user` only (project-level MCP file exclusion was observed without a project-scope positive control; plugin MCP servers were neither planted nor measured). So a Claude work seat whose MCP dialect binds a secret compiles with boxed hands and refuses without them (U9b1b's F10, lifted for the boxed replacement by U1d7). The brokered grant's end-to-end run on 2.1.316 (U9b1d, U9b1e) is the controller's check, not a shape measurement. |
| `codex` | Every cold and replacement shape (boxed, `harness`, and without hands): codex-cli 0.164.0 (U0b, recorded by U1d3 to U1d5). Both resumed shapes (`work-site` and `boxed-workspace`, all four axes — `ambient`, `native_write`, `store_read`, and `process_read`): **codex-cli 0.166.0** (with **0.174.0** recorded beside it, Linux; [`docs/evidence/adapters/codex-resume-0-166.md`](../evidence/adapters/codex-resume-0-166.md)). Codex launches under `--ignore-user-config --disable apps --disable plugins` and the engine's store-denying `brokkr` permission profile (U9c2). | macOS (all Codex resume measurements ran on Linux, `bubblewrap 0.11.1`). Codex loads `/etc/codex/config.toml` and `/etc/codex/managed_config.toml` whatever it is passed, so a host holding either refuses every Codex seat. Codex's enterprise cloud configuration layer cannot be observed locally and is never measured. |
| `dsh` | Cold without hands: 0.1.5-rc.1 (U0, U0c). Replacement without hands: 0.2.1-rc.2 (U0b D06, pass 8 on keyed routes). Cold and replacement with boxed hands: 0.2.1-rc.2 (#896). Resume `headless-boxed` (boxed, all four axes measured) and `headless-work` (unboxed, ambient/native-write/process measured, `store_read` honestly `unsupported`): 0.2.2-rc.5 (`docs/evidence/adapters/dsh-resume-0-2-2.md`). | Cold/replacement unmeasured axes as recorded; `headless-work` `store_read` stays `unsupported`; Linux only. Both shapes admit `deepseek-official/deepseek-flash` on the built-in route. `headless-work` also admits `dashscope/qwen4-max` with its measured overlay. |
| `lanetally` | Cold and replacement without hands, through the wrapper itself: launcher sha256 `b886c95ab275956bfef3ba0d9e6c617ec0878abdbddbd7369d2fe27903205dfb` running LaneTally's session-wrapper.sh at 4614bb7, sha256 `ecac09b98a39eeb618812e4d5838c35f0b9ed48482d345befed4f198fbc325d7`, over Claude Code 2.1.287 (cold) and 2.1.308 (replacement). | Process reads; store read is `unsupported`, and native write is `unsupported` cold and unmeasured on replacement. A different wrapper is a different measurement. |
| `exec` | `inapplicable`: no model MCP surface. | — |
| `qoder` (example) | All four shapes on Qoder CLI 1.1.95, against planted user, local, project and plugin sentinels ([second measurement](../evidence/adapters/qoder-cli-1-1.md#second-measurement-on-1195-the-short-security-set-again-and-a-boxed-turn-2026-11-22)). Cold and replacement without hands, ambient: `q95-01-positive-control`, `q95-07-cold`, `q95-11-replacement`, `q95-15-carriage-replacement`, as Q01, Q07, Q10, Q11 and Q15 were on 1.1.92; carriage: `q95-14` and `q95-15`. Cold and replacement boxed, every axis: ambient `box-engine-workspace-tool` and its replacement; native write `box-other-natives` (no tool of Qoder's own exists, by Qoder's `--tools ""`) and the hands tool's write; store read `box-store-drive` against its control (the box's seal) and `box-store` (no native tool, Qoder's own); process read `box-reach` (4 `/proc` entries, bubblewrap as process 1). Every launch carries `--strict-mcp-config --mcp-config <the engine's file> --setting-sources ""`: either flag alone still started a planted server. No shape stays on 1.1.92. | Native write, store read and process read without hands: Qoder's permission check refused the attempts (Q12, 1.1.92 only), and that check is not an isolation mechanism. The native-tool absence of a boxed shape is Qoder's own tool list, not an operating-system boundary. A managed or enterprise MCP configuration. A boxed turn on a model other than Fast and Qwen4-Max. |
| `opencode` (example) | Cold and replacement on Linux on 2.5.1 without hands (iso-03, iso-04) and with only the configured engine sentinel (iso-08, iso-09). [Resume on 2.6.4](../evidence/adapters/opencode-cli-2-6.md) without hands and with only the configured engine carriage on namespace seats. Level 3 captures offer only the hands tool, and the driver refuses managed config. | HOME isolation needs a private HOME (iso-02) or `OPENCODE_CONFIG_DIR` (iso-14). The real box's reach, macOS and a real managed config were unmeasured. [Controller’s record](../evidence/adapters/opencode-cli-2-5.md#mcp-isolation-si2) |
| `grok` (example) | Cold, replacement and resumed turns on Linux use an engine-owned HOME and an untrusted workdir. Boxed turns carry `brokkr hands serve` in a per-run `--agent` file with `--tools search_tool,use_tool` and `--allow MCPTool(brokkr__*)`. | Brokered capability servers, store reach, process reach and macOS are unmeasured. [Grok Build record](../evidence/adapters/grok-build-1-0.md#mcp-isolation-si2) |
| `pi` (example) | Cold and replacement on Linux. Both standings support [kept rejoin on pi 1.10.0](../evidence/adapters/pi-cli-1-10.md). Only the workspace tool appeared on the boxed requests. The unboxed flags kept the planted servers from starting on fresh turns (iso-13 and iso-14) and on a kept session and rejoin (iso-16 and iso-17). The boxed flags started the engine sentinel alone (iso-19 to iso-21). The capture proxy recorded only sentinel tools for the boxed shape, and the native Bash and write request used the workspace tool (l3-native-slip-attempt in the [pi record](../evidence/adapters/pi-cli-1-9.md#level-3-boxed-hands)). | Native write for the unboxed shape, store read, process read, the production box's reach and macOS are unmeasured. |
| `muse` (example) | Cold and replacement on Muse Code 1.4.28. Boxed serve admits only the required engine. The private HOME excludes user MCP configuration, and an untrusted workspace withholds project and run servers. | Unboxed native write, store read, process read and macOS remain unmeasured. [Controller’s record](../evidence/adapters/muse-code-1-4.md#level-3-boxed-hands) |
| `vibe` (example) | Cold, replacement and resume on Linux on Vibe 3.2.9, with and without boxed hands. Brokkr rewrites private configuration each turn. | Unboxed native write, store and process read, macOS and reach beyond the measured `run_typescript` canary. [Mistral Vibe record](../evidence/adapters/mistral-vibe-3-2.md) |
| `agy` (example) | Cold and replacement without hands: Antigravity CLI 1.5.13, against planted user, plugin, workspace, parent, workspace-plugin and added-directory sentinels (`iso-01` to `iso-06` in [`agy-cli-1-5.md`](../evidence/adapters/agy-cli-1-5.md#mcp-isolation-si2)). Every launch runs under an engine HOME of its own, which started none of the user's servers, and a workspace carrying `<dir>/.agents/mcp_config.json`, `<dir>/.agents/plugins` or `<dir>/.agents/hooks.json` in the working directory or any directory above it is refused before spawn, because agy starts those in a workspace nobody trusted (`iso-02`). Cold and replacement, boxed: Antigravity CLI 1.5.14, under a HOME whose one server is the engine's, which started and answered (`iso-07-engine-carriage-cold-v14`, `box-engine-workspace-tool-v14`); under the driver's gate listing `call_mcp_tool` alone, native writes and the native shell were refused by name, and the hands tool's command saw 4 entries in `/proc` (`box-other-natives-v14`, `box-reach-v14`, in the [sixth measurement](../evidence/adapters/agy-cli-1-5.md#sixth-measurement-on-1514-the-short-security-set-and-a-commands-stdin-2026-11-21)). Store read is two facts, kept apart as the [boxed seat's paragraph](#a-boxed-agy-seat) keeps them: the box's seal denied a store at its production path to the hands tool, which read it with no seal (`box-store-drive`, `box-store-drive-control`); and the driver's gate refused the native `read_file` and `run_command` by name before either reached the path (`box-store`), which shows the gate, not the seal. The native denial is the gate's, in agy's own process on the host, not a boundary of the operating system. Resume `stream-work-site` without hands: Antigravity CLI 1.5.20 (`l4-02` in the [eleventh measurement](../evidence/adapters/agy-cli-1-5.md#eleventh-measurement-on-1520-the-unboxed-rejoin-again-after-agy-updated-itself-2026-12-01)): through the driver the rejoin ran in a fresh HOME holding the driver's empty MCP set `{"mcpServers":{}}`; servers planted in a user's configuration were measured on rejoins without the driver (`l2b-02` and `l2b-03` on 1.5.14, `l2c-11` on 1.5.18). Resume `stream-work-site-boxed`, boxed: Antigravity CLI 1.5.20 (`l4-04`, `l4-06`, `l4-08` and `l4-14` in the [twelfth measurement](../evidence/adapters/agy-cli-1-5.md#twelfth-measurement-boxed-on-1520-2026-12-01)): fresh HOME naming only `brokkr` (`hands serve`), five native tools denied by name by the pre-tool hook in `l4-14` transcript turns 15-19 (and `read_file`/`search_web` in `l4-04` turns 12-13; `l4-06`/`l4-08` hold the seat's report in `l4-box-facts.log`), and `l4-box-facts.log` `after:` recording 4 `/proc` entries with `bwrap` as pid 1 and reading the lab journal denied to the hands tool (while planted servers, the cold sealed/unsealed pair control, the nine other native tools, and extra reach checks were not repeated on a rejoin). | Without hands: native write, store read and process read, since the record's host has no terminal sandbox, and servers planted in the operator's own configuration during a driver rejoin. Boxed: a box whose reach names a bind or the network; a boxed turn on Argon; any recorded boxed turn through `brokkr driver agy` on Carbon, Hydrogen or Argon (the earlier 1.5.14 boxed turns ran agy by hand under the driver's gate, four cold boxed driver runs across the Gemini 4 models are engine runs on #1224 rather than recorded turns, and the twelfth measurement on 1.5.20 recorded boxed driver turns on Neon at `low` effort alone); and any recorded driver run on `claude-opus-5-5` or `claude-sonnet-5-5` above `low` effort (the eighth measurement on 1.5.17 records two `low`-effort boxed work-seat driver runs through the released 0.16.0 engine, `claude-engine-0160-*`, captured as launch argv, MCP config, the reader's rendered kept transcript and a run-view seat extract, without probing bind or network reach). macOS. |

`brokkr doctor` compares each distinct `measured_on.version` on an adapter's
declared shapes with the version token the installed binary reports (read from
the probe's raw output the same way the drivers read it). When every measured
version matches — or when all measured versions share the same semantic major
(including major `0`) and the observed token matches at least one of them —
the row is unchanged. An unmeasured token of the same semantic major produces
a `warn` row naming the observed token and the differing measured versions; an
answer from which no version token can be read, or a comparison involving a
non-`<major>.<minor>.<patch>` string (such as free-text wrapper notes),
produces a `warn` row without printing non-version measured text; and a
different major version anywhere in the record produces a `MISSING` row that
makes doctor unhealthy. At seat launch, the runtime seals the adapter's
distinct `measured_on.version` values into the serving plan and the driver runs
the same shared rule once on the executable it is about to spawn: a different
major version anywhere in the record refuses the launch before any session
process starts (except on a probe start, so re-measuring a new major stays
possible), while an unmeasured same-major version or an unreadable `--version`
answer still launches without recording anything new. On `opencode`, that
unreadable-version pass covers only a probe that never spawned or exited
normally with complete stderr free of configuration warnings; a spawned
`opencode` probe that was halted (signal, deadline, stdout cap or read
failure) or whose stderr was not read whole refuses before any turn spawns.
The driver also refuses before a turn spawns when the probe's stderr carries
a configuration normalization warning, but the record measured that warning
from the turn's server child (`role=server`), not from `--version`, so
whether a dropped configuration is caught before a turn runs is unmeasured;
a warning in the turn's own logs refuses the turn after it ran. An adapter with no
declared shapes (`legacy`, `inapplicable`, or none) seals none and is exempt
from the major-version guard (spawning no `--version` probe for the major
guard; `dsh` hands seats still take their own exact-version probe, and live
resumes still take their resume qualification probe). On `dsh` hands seats, an
installed binary of another major version receives the shared major-version
refusal, while a same-major version outside `dsh`'s measured release list still
receives `dsh`'s exact-version refusal. After upgrading a harness, measure it again with
`brokkr system probe harness` and update its adapter's shapes before relying on
them.

The probe runs the CLI under a scratch HOME and binds credentials by
name from the secrets store (`--credential`). A CLI that keeps its login
in a file instead is given that file with `--credential-file`, a path
under your HOME. For Codex signed in with ChatGPT, that is
`--credential-file .codex/auth.json`. The file must be mode 0600. It is
linked into the scratch HOME for each credentialed launch only, so the
turn without credentials still measures the authentication refusal. A
login the CLI refreshes during the probe is written to your file: in
place through the link, or copied back when the CLI renamed a new file
over it. The probe never reads the file's content.

## Resume — what has been measured, per named shape

A work site's retry is offered the session that site's own earlier
attempt opened (decision 0030, generalised by proposed decision 0056).
The engine decides *whether to offer*; the adapter decides *whether it
can be taken*. Those are two different questions, and the second one is
answered from measurement, per named execution shape, in the
declaration's `resume` key:

| Field | Meaning |
|---|---|
| `status` | `unmeasured`, `unsupported` or `supported`. Only `supported` ever enables a rejoin. |
| `identity` | Either `{"version": …, "applies_to": …}` — what was measured, and the installed version it is claimed to apply to — or `{"unknown": "<reason>"}`. Only a measured identity can support enablement. `"semver_compatible": true` beside them also admits later releases of the same major version ([below](#which-versions-a-shape-admits)). |
| `classes`, `boundaries`, `hands` | The site facts the measurement covers. A shape measured under another boundary or hands mode is not measured *here*. |
| `evidence` | Four independent references: `interface`, `restrictions`, `root`, `accounting`. A `supported` entry names all four. |
| `reason`, `limitations` | Bounded prose. Required of every `unsupported` entry. |

An **absent** `resume` key, or a shape the assessment does not name,
reads as `unmeasured`: the adapter loads, the site compiles, and the
invocation is cold. Data that is **present and malformed** — a bare
`true`, a status outside the three words, a `supported` entry without a
measured identity or missing one of its four evidence references, an
`unsupported` entry with no measured reason — is a loader refusal naming
the field. An authoring error must not be able to pass itself off as
honest ignorance.

The four requirements are separate because one does not imply the
others. A captured `--help` is not enforcement — decision 0030's own
measurement found a codex thread opened `-s read-only` writing files on
a bare resume. One denied write is not permission binding, native-tool
removal, MCP exclusion and grant renewal. And whether a resumed stream
replays the turns you already paid for is a fact about that provider:
until it is measured, a rejoin cannot be enabled at all, because nobody
could attribute its totals.

A measurement also expires with its version — for a shape Brokkr has not
shipped. Each invocation of an enabled shape probes its executable's
version once, through that harness's measured version interface, and
compares it with the pinned assessment *and* with the version the offered
root was opened under. A missing or unreadable identity, or one the shape
does not admit, disables that new rejoin with `unverified-harness`. A rejoin main already performs
is preserved instead: the operator's 2026-09-15 ruling, “keep decision
0030's rejoin live, do not regress codex,” held Codex's `work-site`
rejoin live through its 0.148.0 -> 0.154.0 reconciliation, and the
2026-12-08 live qualification ([`docs/evidence/adapters/codex-resume-0-166.md`](../evidence/adapters/codex-resume-0-166.md))
advances `work-site` and enables `boxed-workspace` on **codex-cli 0.166.0**
(with **0.174.0** also measured beside it), with every observed identity,
boundary, hands, confinement, and cumulative-delta accounting check still
binding.

### Which versions a shape admits

Without `semver_compatible`, exactly
`applies_to`. With `"semver_compatible": true`, also every later release of
the same major version:

| Installed, or the version the root was opened under | `applies_to: "2.1.336"` with `semver_compatible` |
|---|---|
| `2.1.336`, `2.1.356`, `2.2.0` | admitted |
| `2.1.335`, `3.0.0` | `unverified-harness` |
| `2.2.0-rc.1`, `2.2.0+build`, unreadable | `unverified-harness` |

Both versions must be admitted. A `0.x` or prerelease `applies_to` is always
matched exactly, whatever the shape declares, because semver promises
nothing there. Only the Claude, Codex and Antigravity CLI drivers read the
field; DSH, Qoder, Vibe, Pi and OpenCode match exactly.

A rejoin on a version nobody measured says so in the journal: its
`harness-started` row carries `step_name`, for example
`unmeasured harness 2.1.356 (measured 2.1.336, root 2.1.336)`. Declare the
field only where you have seen a later release keep the seat's restrictions
on a resume. It is a promise by the harness's maker, not a measurement.

### What the adapters declare

Only `exec` declares no `resume` receipt.

| Adapter | Shape | Status | Why |
|---|---|---|---|
| `codex` | `work-site` | `supported` | Qualified on **codex-cli 0.166.0** on Linux (with **0.174.0** also measured beside it; `0.174.0` switches to `approval_policy=on-request` with a non-fatal stderr warning advising `--config 'approval_policy="never"'`, whereas `0.166.0` preserves `approval_policy=never` with zero stderr warnings — [`docs/evidence/adapters/codex-resume-0-166.md`](../evidence/adapters/codex-resume-0-166.md)). Scoped to `boundaries: ["harness", "not applicable"]` with `hands: "none"`, re-imposing the store-denying `permissions.brokkr` profile (with U8i's `.forge=write` move-pin on `workspace-write`), `-c model_reasoning_effort`, `--ignore-user-config --disable apps --disable plugins`, and `-c web_search="disabled"` (all four MCP/confinement axes and resumed `web_search="disabled"` live-measured). Because `codex exec resume --json` emits session-cumulative `turn.completed.usage` on `0.166.0` and `0.174.0`, the driver snapshots the pre-resume rollout's last `token_count` `total_token_usage` before spawn and journals strict `u64` incremental deltas (failing closed on missing, duplicate, symlinked, malformed, or regressing data). Observed identity must still equal the declared applicability **0.166.0** and the root's opening version; `--ephemeral` and `--output-schema` remain unqualified on resume, and macOS remains unmeasured. |
| `codex` | `boxed-workspace` | `supported` | Qualified on **codex-cli 0.166.0** on Linux (`bubblewrap 0.11.1`, with **0.174.0** also measured beside it with the same `approval_policy=on-request` stderr caveat while `default_tools_approval_mode="approve"` continues to auto-approve `mcp__brokkr__workspace`; [`docs/evidence/adapters/codex-resume-0-166.md`](../evidence/adapters/codex-resume-0-166.md)). Scoped strictly to `boundaries: ["namespace"]` with `hands: "boxed"`: requires sealed serving inputs, sealed `namespace` boxed hands, the `read-only` sandbox class, and verified engine-origin `Origin::Hands` provenance for the three `mcp_servers.brokkr.*` `-c` pairs (`codex_resume_blocker` stays unchanged for all non-hands tokens, and `check_final` / `serving_command` rebuilds the exact boxed `exec resume` command). All four MCP/confinement axes (`ambient`, `native_write`, `store_read`, `process_read`) and resumed `-c web_search="disabled"` are live-measured; macOS and `--ephemeral` / `--output-schema` remain unmeasured, and a separate live post-build `brokkr run` boxed check is owed to corroborate the driver wiring end to end. |
| `claude` | `boxed-workspace` | `supported` | Measured for boxed Linux work seats (`classes: ["work"]`, `boundaries: ["namespace"]`, `hands: "boxed"`, `bwrap` 0.11.1) on Claude Code **2.1.336** ([`claude-resume-2-1-336.md`](../evidence/adapters/claude-resume-2-1-336.md)): `c-box-01-cold` and `c-box-02-rejoin` re-passed identical cold argv (`--tools "" --strict-mcp-config --mcp-config hands --allowedTools mcp__brokkr__workspace --disallowedTools WebFetch,WebSearch`) plus `--resume <id>`, kept one root (`fce22f21-0d19-4a80-8e74-5cc05987a17a`) and one JSONL, recalled nonce `482917`, listed `mcp__brokkr__workspace` alone, preserved box confinement (`proc: 4`, `pid1: bwrap`, store/journal denied, host outside-worktree canary untouched), and reconciled incremental USD deltas. Declares `semver_compatible`: a later 2.x release rejoins too, held to its `system/init` before the first turn; an older version or another major declines cold with `unverified-harness`. `container` (built per decision 0142) and unbuilt macOS `seatbelt` remain unmeasured and omitted from `boundaries`: boxed `seatbelt` runs are refused with `EngineError::UnbuiltBoundary` before launch. A fresh, unoffered visit that reaches the driver on an omitted boundary retains no root and launches cold with no offer or `resume_refusal`. The driver declines an offered kept root and launches cold with `resume_refusal: "restrictions-unavailable"` on an omitted boundary or when a restriction prerequisite is missing, such as the MCP isolation row on a supported `namespace` standing. `c-pos-control` ran bare `2.1.336 -p` without `--strict-mcp-config` and proved user-scope `ambient_user` only (with `claude.ai Claude Docs` listed as `pending`, not connected); project-level MCP file exclusion was observed without a project-scope positive control, plugin MCP servers were neither planted nor measured, and `/etc/claude-code/managed-mcp.json` was not re-planted on rejoin. |
| `claude` | `work-site` | `supported` | Measured for unboxed Linux work seats (`classes: ["work"]`, `boundaries: ["not applicable"]`, `hands: "none"`) on Claude Code **2.1.336** ([`claude-resume-2-1-336.md`](../evidence/adapters/claude-resume-2-1-336.md)): `c-ws-01-cold` and `c-ws-02-rejoin` re-passed identical cold argv (`--permission-mode acceptEdits --allowedTools Bash(git:*),Bash(mkdir:*) --disallowedTools WebFetch,WebSearch --strict-mcp-config --mcp-config '{"mcpServers":{}}'`) plus `--resume <id>`, kept one root (`dc66e40a-c0e2-4e2a-bd20-cb2584393f91`) and one JSONL, recalled nonce `482917`, kept `system/init.mcp_servers = []` and excluded `WebFetch`/`WebSearch` (`c-restrict-control` proved bare `--resume` restores both while re-passing flags strips them and denies `python3`), and reconciled incremental USD deltas. Exact version match to `2.1.336`. Unboxed seats carry no Brokkr hands box (`native_write` and `process_read` unmeasured, `store_read` unsupported), `--permission-mode acceptEdits` auto-approves simple read-only commands and in-cwd `touch` outside `--allowedTools`, `c-pos-control` ran bare `2.1.336 -p` without `--strict-mcp-config` and proved user-scope `ambient_user` only (project-level MCP file exclusion was observed without a project-scope positive control; plugin MCP servers were neither planted nor measured), and `/etc/claude-code/managed-mcp.json` was not re-planted on rejoin. |
| `dsh` | `headless-boxed` | `supported` (Linux, **0.2.2-rc.5**) | Native `dsh 0.2.2-rc.5` `--json --session-id <id> --approval-policy never` over a fresh empty engine-only `DSH_HOME` per visit, with 102-row `--dump-config` composition (`tool-agent-team`, `tool-executor-ptc`, and 10 native tool rows disabled; `mcp__brokkr__workspace` active inside `bwrap 0.11.1`) and post-run `startup_gate` on cold and warm launches (`docs/evidence/adapters/dsh-resume-0-2-2.md`). Requires the explicit `deepseek-official/deepseek-flash` pin on the built-in route and a sealed namespace. |
| `dsh` | `headless-work` | `supported` (Linux, **0.2.2-rc.5**) | Native `dsh 0.2.2-rc.5` `--json --session-id <id> --approval-policy never` over a fresh empty engine-only `DSH_HOME` per visit without overriding inherited `DSH_PERMISSION_MODE` (decision 0054 ruling 2), folding `session.v4.jsonl` strictly past `first_seq` (`docs/evidence/adapters/dsh-resume-0-2-2.md`). Also admits `dashscope/qwen4-max` with the byte-identical measured overlay. `store_read` remains `unsupported` (`work_store: read`). The obsolete `0.1.5-rc.1` `extensions/dsh/plugin-cli-session/` route is preserved only when `identity.wrapper_digest` is declared. |
| `lanetally` | `wrapper-work-site` | `unmeasured` | Main does not perform this rejoin. Identity explicitly **unknown**: a wrapper is qualified on its own wrapper, never on what it wraps. Claude's captured interface says nothing about what this wrapper forwards, and support by analogy is what the field refuses. |
| `qoder` (example) | `print-work-site` | `supported` (unboxed, **1.2.1**) | Linux unboxed work seat under the engine-owned `--config-dir`; cold `--session-id <UUID>` confirmed by `system/init` id and pin, warm `--resume <UUID>` confirmed by the offered id, pin and fresh work, failing closed on exit 42, mismatched id or substituted model ([the 1.2.1 record](../evidence/adapters/qoder-cli-1-2.md)). |
| `qoder` (example) | `print-work-site-boxed` | `supported` (boxed, **1.2.1**) | Linux boxed work seat under the same kept root beside the L3 `dont_ask`/`--tools ""`/engine-grant launch; only the engine's server is connected and no tool of Qoder's own exists. |
| `exec` | — | No receipt | The driver declares no `resume` receipt. |
| `opencode` (example) | `work-site` | `supported` | Linux, OpenCode 2.6.4, unboxed work with hands `none`. Cold turns pass an engine-chosen `-s` id; every resumed row must name the offered id, and export must prove the recorded pre-turn history and current turn appended at the kept directory with the pinned model and effort. |
| `opencode` (example) | `work-site-boxed` | `supported` | Linux, OpenCode 2.6.4, namespace work with boxed hands. The same export proof applies. Only `brokkr_workspace` is allowed on both visits. [Recording](../evidence/adapters/opencode-cli-2-6.md) |
| `grok` (example) | `print-work-site` | `supported` (unboxed, **1.0.106**) | Linux unboxed work seat under the engine-owned keyed HOME (decision 0161); cold `-s <UUID>` and warm `-r <UUID>` confirmed by every stream row's `session_id`, preserved pre-turn `chat_history.jsonl` prefix and new-turn served `model_id` and tool calls, with `grok-session` transcript reading and shared `kept_rejoin` declines and unknown-session retraction (decision 0182). macOS and `features.writeback` to `code.grok.com` remain unmeasured. |
| `grok` (example) | `print-work-site-boxed` | `supported` (boxed, **1.0.106**) | Linux namespace work seats keep a separate boxed identity and verify the new MCP events and two-tool surface on every turn ([evidence](../evidence/adapters/grok-build-1-0.md#level-23-boxed-rejoin-2026-12-29)). |
| `muse` (example) | `work-site-boxed` | `supported` (boxed, **1.4.28**) | Linux namespace work with experimental `sessionMcp`. The driver rechecks admission and the prior terminal on each resume. [Record](../evidence/adapters/muse-code-1-4.md#level-3-boxed-hands) |
| `muse` (example) | `work-site` | `supported` (unboxed, **1.4.28**) | Linux work seats with hands `none`. Muse can start an empty session for an unknown id. Before passing `--session-id`, Brokkr checks the working directory and the retained log's digest. The stream, log and export must confirm continuity with the prior turn. [Measured sessions](../evidence/adapters/muse-code-1-4.md#level-2-sessions-and-resume) |
| `vibe` (example) | `vibe-work-site` | `supported` (unboxed, **3.2.9**) | Linux work seats rejoin the kept UUID with an API key. |
| `vibe` (example) | `vibe-work-site-boxed` | `supported` (boxed, **3.2.9**) | Linux namespace work seats rejoin with fresh workspace hands and an API key or host-managed OIDC. |
| `pi` (example) | `print-work-site`, `print-work-site-boxed` | `supported` (unboxed or namespace boxed, **1.10.0**) | The driver checks the hands standing, exact retained file, ID, creation timestamp and working directory. |
| `agy` (example) | `stream-work-site` | `supported` | Measured for unboxed work seats (`class: "work"`, `boundary: "not applicable"`, `hands: "none"`) on Antigravity CLI **1.5.20** on Linux (eleventh measurement `l4-01`, `l4-02`, `l4-11` and `l4-12`, with seventh and ninth measurements; the tenth, `l3-01` through `l3-06`, was taken on 1.5.19): `brokkr driver agy` keeps `conversations/<id>.db` and `brain/<id>/` operator-only past removal of the engine's HOME and rejoins with `--conversation <id>` under fresh HOME/hook/MCP/`--settings` restrictions, same `agy-conversation` root confirmation, and per-step accounting. Paired with `("not applicable", "none")` in `AGY_REJOIN_STANDINGS` (rules R5 and R6); exact version match per shape, so another `agy` version declines cold with `unverified-harness`. |
| `agy` (example) | `stream-work-site-boxed` | `supported` | Measured for boxed work seats (`class: "work"`, `boundary: "namespace"`, `hands: "boxed"`) on Antigravity CLI **1.5.20** on Linux with no network and no binds (twelfth measurement `l4-03` to `l4-10`, `l4-13` and `l4-14`; the standing does not read network or binds — the box's reach is the engine's and is rebuilt on every visit from the site — while a boxed rejoin with network or binds is not measured): `brokkr driver agy` rejoins with `--conversation <id>`, same `--settings` (`mcp(brokkr/workspace)` alone, no `--mode`), fresh HOME naming only `brokkr`, same `agy-conversation` root confirmation, and gate and box enforcement (`l4-14`), beside the `l4-09`/`l4-10` cold control. Paired with `("namespace", "boxed")` in `AGY_REJOIN_STANDINGS` (rules R5 and R6): no third standing is offered or rejoined, another shape name buys nothing. Declares `semver_compatible`: a later 1.x release rejoins too, and an older version or another major declines cold with `unverified-harness`. |

So today the remaining unmeasured shipped shape (`lanetally`'s
`wrapper-work-site`) spawns cold **and says so** (recording `launch: "cold"`,
with `resume_refusal` recorded when an offered retry is declined and omitted
on a cold visit that carried no offer), while Codex's `work-site` and
`boxed-workspace` shapes rejoin on 0.166.0, Claude's `boxed-workspace` (Linux
`namespace`) and `work-site` shapes rejoin on 2.1.336 (the boxed one on later
2.x releases too), DSH's `headless-boxed`
and `headless-work` shapes rejoin on 0.2.2-rc.5 (non-Linux hosts,
cross-standing offers and unlisted routes decline cold with
`resume_refusal: "restrictions-unavailable"`, and an absent or different model
pin on an admitted route or an unverified overlay declines with
`unverified-harness`), and Antigravity CLI's example unboxed and boxed work
seats rejoin on 1.5.20 (the boxed one on later 1.x releases too). That is the part of issue #226 that no measurement was
waiting on: before this, claude and dsh reported no `launch` field at all, and
an operator could not tell a warm retry from a cold one.

Three limits this guide will not hide:

- **A kill inside the held window leaves no session evidence.** The
  launch and locator rows are held until work begins (decision 0053
  ruling 8), so an attempt killed between the harness's announcement and
  its first turn journals neither, and its retry starts cold. That is
  ruling 1's price, named.
- **The local origin check is not account authentication.**
  `started_here` says the run was created on this machine and account,
  on SQLite, PostgreSQL and a served journal alike. It cannot ask a
  provider who owns a session, and cannot see a
  credential home re-pointed between two attempts a second apart. The
  engine fails closed on a detectable owner rejection and does not
  inspect credentials to invent a stronger guarantee.
- **A charter instruction is not an engine guarantee.** The SDD smith is
  told to persist task progress before the next group and to reconcile
  it against the worktree on recovery; the tests prove both dialects'
  smiths are told, and that an interrupted exercise recovers from what is
  on disk. Whether a live model obeys is judgment's to check.

A dsh **work** seat under `harness` is confined by dsh's own sandbox,
whose writes reach the session workspace and, for a linked worktree, the
two mounts the runner adds below. A linked `git worktree`
keeps its metadata under the shared repository's `.git`, outside that
workspace, so `git add`/`git commit` would fail on `index.lock` (the
defect the essay records). `brokkr driver dsh` resolves the worktree's
`--git-dir` and `--git-common-dir` through Git before the seat starts
and, when the seat's mode is `workspace-write` and the common dir lies
outside the workspace, points dsh's supported sandbox `runnerCommand` at
`brokkr dsh-sandbox-runner` with those paths as trusted argv.

**Not working today.** What follows is what was built and tested, not a
working path: commits from a dsh seat still fail, which
[#282](https://github.com/feedback-loop-ai/brokkr/issues/282) tracks.
The [status page](../status.md) lists it with the other dsh limits.

**The shared repository is never writable.** The runner adds exactly two
read-write mounts: the worktree's own administrative directory
(`index`, `HEAD`, its reflog) and a PRIVATE common directory the driver
staged. The seat's git follows that private directory because the one
file git reads to find the shared one — `<git_dir>/commondir` — is masked
with a read-only bind naming it. The private directory is a real common
directory: a copy of the shared `refs` and `packed-refs`, so every
branch, tag and remote-tracking ref reads back exactly as the host has
it, an empty `logs`, and an `objects` whose `info/alternates` names the
host's real object store — so the seat reads every object and writes
none. `<common>/objects`, `<common>/refs`, `<common>/packed-refs`,
`<common>/logs`, `<common>/hooks`, `<common>/config`,
`objects/info/alternates` and every sibling worktree's administrative
directory are read-only under the profile's own `--ro-bind / /`.

**The driver promotes exactly one ref.** After `dsh` exits, outside every
box, it takes the branch the worktree had checked out when the seat
started — git refuses to check one branch out in two worktrees, so that
ref is this seat's and no sibling's, and the driver verifies it by
reading the main checkout's `HEAD` and every sibling's — fetches the
seat's commits into
`refs/brokkr/dsh-promotion-<seat>` through git's own local transport
(a name per seat, so two seats in two worktrees of one parent do not
delete each other's anchor), moves the
branch with a compare-and-swap, and deletes the temporary ref. A
sibling's branch, a tag, a remote-tracking ref or a new branch the seat
wrote stays in the private store and is discarded with it. A worktree
with a detached HEAD owns no ref and is refused before the seat starts,
and so is a repository whose refs live in a backend the private store
cannot reproduce (`extensions.refstorage = reftable`), because copying
`refs` and `packed-refs` would give the seat a store with no branch at
all. The fetch runs with `fetch.fsckObjects` on, given on the command
line: it is the one write path into the shared object store, so every
object in the received pack is validated before it lands.

The same fetch runs with the shared repository's automatic maintenance
turned off — `maintenance.auto=false`, `gc.auto=0`, `gc.autoPackLimit=0`,
all on the command line. A promotion ADDS objects and moves one ref;
`git fetch` otherwise ends by running the receiving repository's own
maintenance, which packs every reachable loose object and unlinks the
loose copy, and does it detached, under a configuration the run did not
choose. Nothing is lost when that happens — git reads those objects out
of the new pack — but the operator's object store is not the driver's to
rewrite, and a repack in the middle of a promotion is indistinguishable,
from the outside, from a seat that reached the shared store. Given as
config rather than as `--no-auto-maintenance`, because a git that does not
know that flag would refuse the whole fetch, while an unknown config key
is ignored.

**The store the box held is reclaimed before the driver reads it.** The
seat owns its private common directory for its whole life, and the
promotion then hands that directory to git as a repository — so the
driver first keeps only what the store holds as a value (`objects`,
`refs`, `packed-refs`) and writes `HEAD`, `config` and
`objects/info/alternates` afresh from the shared repository. Everything
else goes, named or not: `commondir`, `config.worktree`, `shallow`,
`info/grafts`, `hooks`, `logs`. `commondir` is why. Git reads a git
directory's common directory from `<dir>/commondir` however that
directory was named, `--git-dir` included, and takes the repository
config, the ref store and the object store from wherever it lands — so
one file a seat creates inside its own store would otherwise steer the
promotion's `rev-parse` and its `upload-pack` at a repository the seat
built. A symlink at a kept name is removed rather than followed. The
reclaim also takes back the ACCESS the box could drop: a seat owns the
store read-write for its whole life and can `chmod` a directory it
created there, and an unlink writes the directory holding the name, so
without that step one locked directory would end the sweep wherever it
happened to be. Every directory in the store is widened to `u+rwx`
first, through `symlink_metadata` so no mode outside the store is
touched.

The same reclaim runs on the kept-store path, so the directory a failed
promotion names is one the driver authored — and that refusal offers
`git --git-dir=<store> log <ref>` only when the reclaim SUCCEEDED. If it
could not finish, the message still names the path, because the commits
are in it and nowhere else, but points no git at it: a surviving
`commondir` would redirect `--git-dir` at a repository the seat built,
whose configuration names the commands git then runs. It says what the
directory is and hands the reclaim over in words — delete every name
except `objects`, `refs` and `packed-refs`; remove `objects/info` too and
recreate it with only `alternates`, then write the shared
`objects` path into `objects/info/alternates` and `ref: <branch>` into
`HEAD` — and it is a repository again.

The compare-and-swap is against the BASELINE the driver recorded for that
branch before the seat started, not against a value read after the seat
finished: the branch is the seat's for the seat's whole life, so a host
that moved it meanwhile — an operator, a fetch, a push — makes the
promotion refuse rather than overwrite that work. Every failure that
reaches the driver while the private store holds the only copy of the
seat's commits keeps the store and names its path and the branch to read
it at: the promotion's own failures, and anything that goes wrong between
the seat's last command and the promotion. Nothing sweeps a kept store
afterwards — it holds the only copy of those commits — so deleting it is
the operator's once the work is safe, and the refusal says so. A fetch
followed by a failed branch update or anchor deletion can also leave
`refs/brokkr/dsh-promotion-<seat>` in the shared repository. After recovering
its commits, remove that particular anchor with `git update-ref -d <ref>`;
`git branch` and `git tag` do not list these anchors.

A BARE parent repository is served: its `HEAD` is the branch a clone
would follow rather than a checkout, `git worktree add` serves it, and
the driver asks git whether the repository is bare instead of reading
`HEAD` and calling the layout a conflict.

`<git_dir>/HEAD` is mounted READ-ONLY, because it is what says which
branch this worktree owns and therefore which ref the promotion moves:
left writable, a seat could aim the next seat's honest commits at a
branch it chose. A commit does not write `HEAD` — it moves the branch
`HEAD` names — so committing, amending and resetting the own branch all
work, including non-fast-forward updates to that branch; `git checkout <other>`, `git switch` and `git rebase` do not, and
fail on the lock.

Three consequences worth knowing at the bench. A seat's commits reach the
shared repository when the seat ENDS, not when it commits, so a host `git
status` in that worktree mid-seat shows the seat's tree as staged. A seat
cannot switch branches. And `git worktree list` inside the seat reads the
private store, which has no `worktrees` directory, so it reports only
that store. Content added to the index but not committed before the seat
ends is not preserved in the shared object store: the index can then refer
to discarded private objects. Commit staged content within the same seat.
To recover such an index, preserve the working files, reset the index to
`HEAD` with `git reset --mixed HEAD`, and stage those files again; partial
staging selections may need to be recreated. Private stashes are discarded
too, because promotion transfers only the checked-out branch.

Both hook paths git could use are empty tmpfs mounts, and three config
paths are masked with a staged empty read-only file: the per-worktree
`config` and `config.worktree`, and the private store's own
`config.worktree` — that last one because `<store>/config` is a copy of
the shared config and therefore carries `extensions.worktreeConfig` for a
repository that has run `git sparse-checkout`, and because the trusted
driver runs `git --git-dir=<store>` over exactly that config after the
seat exits. The mask source is a real empty file the driver stages, never
`/dev/null`: bubblewrap binds a source with `MS_NODEV`, and a device node
the box cannot open makes git call every command fatal. A mask is only a
mask while the box cannot WRITE its source, and the runner measures that
from the profile it was handed rather than assuming it: if the staged
directory lies under any read-write bind in that profile (`--bind`,
`--bind-try`, `--dev-bind`, `--dev-bind-try`, or either host path of an
`--overlay` — its upper layer and its working directory), or under the
runner's own write set, the command refuses. Stepping over the rest of
the profile needs each option's arity, so the runner carries a complete
bubblewrap 0.11 table and refuses an option outside it rather than
guessing — including `--args`, which hides further options in a descriptor,
and `--bind-fd`, whose arity it knows and whose source
is a file descriptor it cannot turn back into a host path to measure.

**One layout is served, and it is proved.** Git resolves both directories
by following the workspace's own `.git` file — a file the model can write
— so resolving them early is not enough on its own. A scope is served
only when the git directory is not the shared repository, sits where git
itself would have put it (`<common>/worktrees/<name>`, symlinks
resolved), and carries a `gitdir` back-pointer whose worktree ROOT is this
seat's own workspace directory. Everything else refuses at seat start and
again in the runner, each naming its own cause: a git directory that IS
the shared repository (a primary checkout reached through a subdirectory,
a `--separate-git-dir` checkout, a `.git` file redirected at the parent),
a workspace-local git directory naming an unrelated repository as its
common directory, a back-pointer naming a different worktree or missing
entirely, and a seat rooted in a subdirectory of its own worktree.

The back-pointer is compared as a DIRECTORY against the workspace, never
as a path against `<workspace>/.git`, and a symlink at `<workspace>/.git`
is itself a refusal. `<workspace>/.git` is a path the seat owns: point it
at another worktree's `.git` — by symlink or by copying the file — and
Git hands back that worktree's REAL administrative directory, so the
topology check holds and a comparison that resolves symlinks finds both
ends of the pair agreeing about a repository the seat does not own. The
worktree root the back-pointer names is the end no workspace write can
move, and both spellings of that alias are refused under a real `git
rev-parse` in the behavioral proof.

The whole shared `.git`, the parent checkout, every sibling worktree
DIRECTORY, every sibling's per-worktree metadata (`HEAD`, `index`,
`config.worktree`) and every sibling's BRANCH stay unwritable — the
branch at every spelling git uses: a loose `refs/heads/<name>`, a line in
`packed-refs`, the `.lock` a ref update takes first, and a `git pack-refs
--all` that would rewrite the file. Each of those is tried inside the box
in the behavioral proof, and the host's bytes are read back unchanged
after the box AND after the promotion. The checks gate what the runner
MOUNTS for a seat: a seat still owns its own worktree, `.git` file
included, so a host `git` run in a worktree a model has written follows
whatever that file names — true of every work boundary, named in 0054's
consequences.

Brokkr's own `namespace` boundary is wider here and knowingly so: decision
0043 ruling 6 binds a linked worktree's whole shared `.git` read-write,
which leaves the shared ref store, the shared object store and the
per-worktree pointers writable. That is recorded as a known-open path in
the hands box's binds and in 0054's consequences; narrowing it is a change under
0043 with its own number.

The driver also passes the absolute `bwrap` it probed and the two staged
directories as trusted argv paths, and the runner execs that binary
rather than searching `PATH` again. It is bubblewrap-only: a non-Linux host, no
`bwrap`, or a `bwrap` that cannot build the empty-root namespace refuses
the seat at start, naming the remedies, rather than burning an
implementation that cannot commit. A primary checkout whose workspace is
the repository root, a `read-only` seat and a `danger-full-access` seat
are left to dsh's own provider. The driver also sets
`commit.gpgsign=false` and the host identity on the child, so seat
commits are unsigned (CONTRIBUTING). The boundary in the record is still
`harness`; this is the harness's own runner, not a Brokkr boundary
(decision 0054).

The behavioral proof builds a real linked worktree and runs the real
bubblewrap. On a machine that cannot open a namespace it skips, and a
skipped Rust test prints `ok`, so CI's Linux legs set
`BROKKR_REQUIRE_BOUNDARY_EVIDENCE=1`: every boundary proof then fails
rather than skips. Set it locally to check that a proof really ran.

The runner is served on Linux, and its tests are compiled and run on
every operating system CI covers — Linux and macOS (decision 0063) — so
what those tests may ASSUME about a host is only what they asked it. A
path is absolute because the operating system says so, so the fixtures
spell an absolute path the way the host spells one. A mount's argv is joined with the host's own
separator, so an expected bind is built by joining, never by gluing a `/`
into the middle of a path. And where a proof genuinely needs a Unix
artifact — the shim that makes one promotion step refuse is a POSIX shell
script — it runs on the platforms that have one, while the arm that needs
no shim (a `git` that cannot be run at all) runs everywhere. What the
other operating systems prove in their own right is the refusal they
actually take: a host with no bubblewrap-compatible sandbox names itself
and the remedies at seat start.
