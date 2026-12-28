# The read surfaces

Every readout shares ONE derivation (decision 0013): `brokkr-view` turns
a journal into view models, and each surface only renders them — so
"what did this seat cost" has a single answer, tested once. `runs`,
`runs inspect`, `runs seats` and `stats analytics` each take `--json` to emit that model
verbatim — `runs seats --json` is `runs inspect --json`'s own view model, byte for
byte, under the same `view_version`.

`--run` takes a **selector**, not only the 41-character id: any unique
run-id prefix, or `latest` for the newest run in the workspace database
— one resolver, shared by every verb that takes `--run` and by
`runs compare`'s two runs. Decision 0015 ruled it for the readouts.
The 2026-09-28 addendum, accepted 2026-11-27, extends it to the write
paths (`resume`, `runs rerun`, `runs conclude`, `runs operator`,
`bridge`). The [CLI reference](../reference/cli.md) marks each selector
argument.

Colour follows `NO_COLOR` and `TERM`, width follows `COLUMNS`; without a
Unicode-width dependency, CJK and emoji columns misalign — stated rather
than pretended away.

`--realms <file>` chooses the **world** these surfaces read (decision
0023): a map of repositories and the journal they share, defaulting to
the found folder's `.brokkr/realms.json` when there is one, from
anywhere in the repository (decision 0083), and in a recipe library,
which has no folder, to `./realms.json`. `--db` is retained and outranks
the map's journal; with neither, the journal is the folder's
`.brokkr/state/forge.db`, or a library's `.forge/forge.db`, and a
repository with neither a folder nor a library mark has no journal
place, so a surface there refuses and names `brokkr init .`. A map
found rather than typed is still adopted, but not silently: when it sends
the journal somewhere other than the path that would have been opened
anyway, the surface names that journal on stderr before opening it.

A map may name **many hearths** (`forge.realms/v2`, decision 0026): each
realm may carry its own `journal`, and a realm that carries none falls
back to the world's — which is what every `forge.realms/v1` realm already
does, so a v1 map loads and reads exactly as it always has. Where a world
holds more than one journal, the fleet readers show it grouped: `runs`
prints one section per realm, `tui` grows a tab bar in the runs pane
(`[`, `]` and the number keys switch; each tab keeps its own selection,
filter and cursor), and `runs muninn run` reads every hearth and cites the
realm behind every fact. A realm the map names before its first run has
no journal yet, and that is an empty hearth rather than a fault: `runs`
lists it with no runs and says why, the console's tab shows an empty
fleet and says the same, and `runs muninn run` states the realm and reads the
rest of the world. Journals never merge: nothing folds across a journal
boundary, and no fleet read creates or writes one. Single-run verbs are
unchanged — a run id lives in exactly one journal, so naming it is a
lookup, never a merge, and a selector that matches a run in several
realms is refused by name rather than answered with the first (`latest`
means the newest run in the world, and the recorded stamp decides it).

Phase 1 wires the flag into `run` and the read surfaces the ruling names
— `runs`, `system realms`, `tui`, `watch`, `runs inspect`, `journal export`, `runs muninn run` —
and, since decision 0047, `runs operator supersede`, whose citation may name a
run in another hearth. Since #374 every other verb that opens a journal
— `resume`, `runs rerun`, `runs conclude`, `runs operator retry`/`stop`, `stats costs`,
`runs replay`, `stats ledger`, `journal anchor`, `journal keep-refs`, `runs compare`, `bridge`, `system ui` and
`doctor`'s database line — opens the journal the map names too, on the
same three rules: `--db` outranks it, and with neither the journal is
`.brokkr/state/forge.db`, or a library's `.forge/forge.db`. A run started in a mapped world is resumed, concluded
or stopped with no `--db`. `system ui` reads the fleet `tui` reads; because it
serves one journal, a world whose realms name several hearths is refused
by name until `--db` picks one.

### `brokkr system realms` — the world

Every realm with its path, default branch and current HEAD, and the
journal the world writes. Read-only, like every other readout, and
`--json` emits the same derivation for scripts. The examples here are
Brokkr's own repository, a recipe library, so its map and journal stand
at the library's places.

```text
$ brokkr system realms
map      ./realms.json
journal  ./.forge/forge.db
realm    brokkr  .  main  …
```

The last field is the realm's HEAD commit, elided here.

A world whose realms draw crossings (`forge.realms/v5`, decision 0057)
says so under each realm: what that realm publishes, then what it
consumes — naming the publishing realm and whether the pin still
matches. The readout opens no crossing file and hashes nothing: every
state comes off the one report the loader already built, so it and the
run-time refusal can never disagree. A pin that moved is a line, not the
end of the reading; `system realms` reports, it does not refuse. In an
illustrative world of two realms, one publishing a contract the other
consumes, `system realms` prints:

```text
map      ./realms.json
journal  ./.forge/forge.db
realm    brokkr  .  main  5a4bf4a28558d123c432d8992cfd9f13ffd81eb7
  publishes  orders.api  contracts/orders.v1.schema.json
realm    client  ../client  main  0f0f0f0a1b2c3d4e5f60718293a4b5c6d7e8f901
  consumes   orders.api  brokkr  matching
```

A consumed pin reads `matching`, `moved` — with the refusal the run
would give, in the loader's own words, naming the publisher's own
declared path rather than any host location — or `unchecked`, when the
publishing realm's file could not be read at all: not this realm's
fault, but never a pin that matched. `--json` carries the same three
words beside each consuming realm, so a script branches on a value
rather than on prose.

### `brokkr doctor` — what each realm grants, and what it denies

A seat holds a capability beyond its hands only where the realm it runs
in lists it (`forge.realms/v6`, decision 0065). The grant lives in
`realms.json`, the operator's file, and nowhere else:

```json
"capabilities": {
  "web-search": { "dialect": "codex-native-search",
                  "offices": ["review-security", "researcher"] }
}
```

Each entry picks the tool dialect under `dialects/tools/` that serves the
capability in this realm, may narrow the dialect's `tools` to a subset,
may scope the grant to named `offices` — an agent's name, or an inline
site's label — and may carry the dialect's own restriction keys, which
the dialect's schema defines and the engine passes through without
interpreting. Leaving `offices` out reaches every office that asks; `[]`
reaches none. A realm that lists nothing grants nothing, and so does
every map older than v6: there is no grandfathering. A grant through an
`mcp` dialect is refused until decision 0065's slice two builds its
broker.

The abstract definitions (`capabilities/`) and the tool dialects
(`dialects/tools/`) are the operator's, and are read from one place:
beside the active map, or — with no map at all — under the operated
repository, which is what `--repo` names. Never the recipe's own
directory: a definition copied into a recipe defines nothing. A
repository the map does not name stands in no realm and is granted
nothing, whatever its neighbours hold. `run` and `runs rerun` authorise
against the map as it stands; a run is not started over a definition or a
dialect that has moved since its bundle compiled. `resume` stands on what
the run pinned — a grant added to the map since is not borrowed — and one
whose pinned definitions or dialects can no longer be reproduced is
refused as pinning a different bundle, with capabilities named.

`brokkr doctor` reads every realm under ITS OWN grants and then names,
per realm, every native capability an installed harness declares that the
realm has not granted — so the day a harness loses a power it used without
anyone's permission is loud, not discovered later:

```text
ok       capabilities brokkr 'web-fetch': provider 'claude' through dialect 'claude-native-fetch', provider 'dsh' through dialect 'dsh-native-fetch' · offices [researcher] only
ok       capabilities brokkr 'web-search': provider 'claude' through dialect 'claude-native-search', provider 'dsh' through dialect 'dsh-native-search' · offices [researcher] only
ok       capabilities brokkr plan codex: adapter-level scope: … · a seat on codex that holds none of its native capabilities is admitted, each of them switched off by the composed command; that is composition, not a live measurement
warn     capabilities brokkr native codex 'web-search': NOT granted here: the adapter-level plan above switches it off · evidence: codex-cli 0.154.0, cold `codex exec` only … · still unmeasured: whether the OFF switch holds on a RESUMED codex session is unmeasured; …
ok       capabilities brokkr native dsh 'web-fetch': granted to offices [researcher] only through dialect 'dsh-native-fetch'; …
```

The lines keep five things apart: a power that is switched off by a
declared control, one that **cannot** be switched off (seating that
harness there without the grant refuses compilation), one whose OFF
nobody has measured, one whose declared control the serving provider's
launch **cannot compose** — a Codex tool selection, say, which `codex
exec` takes no such list for — and a harness whose whole native
inventory is unmeasured. The fourth is why the readout asks the harness
rather than the declaration: a control that cannot reach the final
command denies nothing, so the line reports the compiler's own refusal
and its cause instead of promising a denial. That disposition is judged
BEFORE any grant is described
(decision 0066 ruling 6): a grant scoped to some offices, to none, to no
tools, or to nobody who asks never earns the other seats a promise of
denial the launch would not deliver — beside such a grant an
unsupported OFF reports the compile refusal, and an unmeasured OFF keeps
its reason, claims nothing, and reports that a seat which does not hold
the power is refused. A same-name grant bound to another provider covers nothing of
this one's, a scoped grant is printed with its scope, and an empty scope
never reads as "all". Each grant is validated on its own: one that does
not validate — a missing definition, a dialect asserting other classes, an
`mcp` grant — is its own failing line carrying the compiler's refusal, the
realm's other grants still print, and a native power of the failing
grant's name reads UNKNOWN under that realm rather than denied. A grant
bound to a provider whose native inventory is unmeasured says so on its
line: no seat can hold the capability through it. A map that cannot be
read leaves authority UNKNOWN: no empty grant set is invented, nothing is
assumed granted and nothing is assumed denied, and each installed harness
is still assessed from its adapter — its tools, how ON and OFF are
declared, the evidence scope and what stays unmeasured. Adapter
declarations or capability definitions that cannot be read are failing
lines of their own, so a report with no native line is never read as a
harness with no native power. `brokkr library agents list` and `brokkr library agents
show` lint the library the same way: a capability an agent asks for that
the operator's `capabilities/` does not define is a warning on `list` and
a refusal on `show`, wherever `--agents-dir` points the library.
Nothing is run to say any of this — no model request, search, fetch or
server — and a harness whose binary is absent gets no native line,
because nothing was observed about it here. A declared control is adapter
data: its evidence scope and open limitations are printed beside it, and
a passing argv test upgrades neither.

### `brokkr runs` — the fleet

One clamped line per run: the fleet's sections in order, needs you,
running, last 24h and older, each by last activity, newest first. The
journal is read a page at a time from each run's summary row (decision
0089), so a listing costs a page of rows however many events the journal
holds; `--limit N` prints one page, headed and tallied over its own runs,
and the command for the next, which repeats the listing's filters,
`--after` takes a page's cursor, and `--json` states it as `next`. A page reads at
most a hundred runs whose summary lags their journal and counts the rest,
which its `--json` states as `behind`. The samples from here to
`runs seats` read the run the [quickstart's Step 3](quickstart.md#step-3--brokkr-run)
drives, the `claude` CLI stubbed, with its id's hash, its duration and
your host's places elided.

```
$ brokkr runs
starter · 1 run · 0 want a ruling · 0 want an action · /home/you/my-app/.brokkr/state/forge.db
  prefix-selectors-for-the-read-su-… shipped done seq 51 …s prefix…
endings  1 shipped
```

A run in a provider wait reads `waiting` until its retry's `effect/started`.
It lists under "running" while it is exempt from staleness or within the
ordinary silence bound. Its row prints one line per site with the provider,
the route, the aggregate's end (a probe's later round included) and the
provider's own words. An ordinary wait names the engine as its driver. A
held wait names its maximum and `brokkr resume`. Each line says `(ended)`
once its end has passed. At the latest end the ordinary three-hour
staleness bound applies. A run silent past both reads "needs you" like any
other stale one. The same line is under `runs inspect`'s header and in the
console's row, derived once in brokkr-view.

A finished run's status cell names how it ended (decision 0064), and the
colour says what the row waits on, never whether the run was good: yellow
waits on a ruling (`refused`, `exhausted`, a parked run), cyan on an
action (`blocked`, `infrastructure`, a stopping run, an unanswered
quarantine), red is `failed`, green shipped, bold running, and dim is
settled or unknown. The one-character gutter says the same without
colour, so the table reads under `NO_COLOR`: `!` a ruling is wanted, `>`
an action, `~` shipped with residuals to read, `?` unclassified. The
heading counts the runs that want a ruling and an action, a dim line under
a stopped row names the rule that stopped it or the run that superseded
it, and the closing line tallies the listing by ending. `--ending <word>`
lists one ending, `--needs-operator` only the `!` and `>` rows, and
`--hide-settled` leaves out every run that neither wants you nor is live;
no listing hides a settled run unasked.

In a world of many hearths, the same listing is grouped by realm — each
section naming the journal it was read from, and no run crossing into
another realm's section. In an illustrative world of two realms:

```text
alpha · 1 run · 0 want a ruling · 0 want an action · ./a/.brokkr/state/forge.db
  many-hearths-8bf6d692 running implement seq 12 3s many hearths…

beta · 1 run · 0 want a ruling · 0 want an action · ./b/.brokkr/state/forge.db
  the-other-slice-1a2b3c4d shipped done seq 40 9m the other sli…
endings  1 shipped
```

### `brokkr stats analytics` — what the runs did

The figures across every hearth the map names, for `--range` `24h`, `7d`
(the default) or `30d` ending now, and for one realm with `--realm`
(#568). It reads what the journals record and nothing else:

- runs shipped, against the equal range before it, and runs finished per
  day, shipped against stopped, where stopped counts only `refused`,
  `failed` and `exhausted` runs;
- the ledger (decision 0064 ruling 7): of the runs whose ending is an
  outcome of the work (`shipped`, `shipped-flagged`, `refused`, `failed`,
  `exhausted`), how many shipped, and every run the rate excluded counted
  by its ending, with `unclassified` apart. Each realm row and recipe row
  carries its own, and a recipe's done rate is over its judged runs;
- the median start to end of the runs that finished, parked time
  included;
- hours waiting on you, from a park to your next command, beside all
  parked time (from a park until the run moves again), in total and by
  the step the run parked in;
- runs stopped by a rule, with the rule that stopped the most (its
  `rule_id` is `null` when the stop recorded none);
- reported cost in USD, naming the harnesses whose seats reported none:
  claude reports a cost, codex and dsh do not, so a realm whose seats are
  all theirs reads `not reported`, never `$0.00`;
- rework: implement visits per run, runs a review sent back, and how many
  of those passed their second review;
- the share of step attempts each served model took (`model` is `null`
  for a seat that reported none, and its text says `not reported`);
- one row per realm: shipped, stopped, median start to end, hours
  waiting and reported cost.

A hearth whose journal will not open is listed under `quarantined` with
its refusal, and a run whose journal does not fold is counted beside its
realm and read by no figure. What no journal records — machine capacity
over time, cost limits, costs for codex and dsh, and why findings were
dismissed — is listed under `not_recorded` instead of a number. Reading
writes nothing and creates no journal.

### `brokkr stats graph` — one recipe's delivery graph

One recipe's state machine and its journal traffic over `--range` (`24h`,
`7d` default, or `30d`), for `--recipe` (default the realm's busiest in the
range, else the first known by name) and `--realm` (decision 0129, #1145,
#1167). Without `--json`, it prints two parts from one derivation in
`brokkr-view`:

- **The delivery graph**, drawn in the run rail's grammar by the TUI's shared
  painter: each state as a node with runs entered and median stay (`∙` when a
  run is live there, `·` when never entered, `⊗` on terminals), arrows with
  counts only for taken links, `↻n` for self-loops, return arcs with `×n` for
  taken back rules (nested onto further rows and split across `›` and `‹`
  where a wide recipe folds), roads down `╰─ n ─ᐳ ⊗` to terminals beneath
  the row, parks and never-fired rules, and a legend. A recipe that does not
  compile and that no run carries omits the drawing and prints its refusal,
  both tables' headers empty, and the footer lines.
- **The aligned states and rules tables**, followed by any retired rules,
  drift count, run endings, ledger summary and live runs, unchanged from
  #1167.

Both parts read the terminal's width once through `Width::Stdout` (a whole,
nonzero `COLUMNS`, else stdout's own columns when stdout is a terminal): the
drawing fits any positive narrow width down to one column (capped at 1000,
else 100 columns when piped or unreadable), while the tables keep their
20-to-1000 column clamp (else 80). That fit is exact for the text
`tui/width_tests.rs` binds; text whose width depends on its neighbours is
accepted debt (decision 0129, #1475). `--json` emits the `GraphView` model
verbatim, and reading writes nothing.

### `brokkr queue list` — what waits, and why

The dispatcher's queue (decision 0068, amended by proposed decision 0152),
in the active realm's order: the realms take turns, and within each realm
priority comes first, higher before lower, then place. `queue list` covers
the active realm (`--realm`, else `--repo` or the working directory) and
prints `REALM` when it covers every realm, which it does on `--all-realms`
or when no realm resolves (warning on stderr); `--json` carries `realm` on
each row that has one. Each waiting entry shows admission's word on it —
`admissible`, or every reason it waits or is held. An entry nothing else stops (no operator hold, no unmet wait, no
realm drift) is then measured against this machine, and the first check
it does not meet is its reason, in this order: the host configuration is
declared and readable; what the entry seats, and what every running run
seats, can be read; each provider and route it seats is declared, and so
is the journal's run ceiling; each provider and route it seats is out of
cool-down; the journal's running runs are below its run ceiling; each
provider and cloud route is below its ceiling; each shared-local route is
below its own; each free-space floor, in the file's order, finds its
filesystem's free bytes at or above it; and an entry that builds in a box finds the boxed builds running
below their ceiling. Nothing is started, and nothing latches: the next
`list` measures again.

A cool-down is the one reason here that clears by itself. A provider's
rate-limit refusal holds its provider and route until the latest end
across every unexpired row, so a later, shorter refusal never shortens the
wait; the entry reads `provider <provider> is cooling on route <route>
until <RFC 3339 end>: <the provider's words>`, waits as `waiting`, and
needs nothing from the operator. The pass reads the rows and writes
nothing, so an expired row is history rather than a row it clears. The
same rows are read again inside a claim's own transaction, so a refusal
recorded between the pass and the claim refuses the start too.

A seat is every candidate its site may seat, fallbacks included: its
provider (`claude`, `codex`, `dsh`, `exec`, …) and the route its driver
serves the concrete model id its compile pinned on: the id's prefix
before its first `/` (`spark-glm` for `spark-glm/GLM-5.3-Flash-EXL3`),
else the driver's default route, which only dsh has (it serves a bare id
such as `deepseek-flash` on `deepseek-official`, so a host that runs dsh
on it declares that route); under any other driver an id with no `/` has
no route. The id is the one the adapter maps an agent's model to, or an
inline seat's own `--model` and `--fallback-model`. Each run's manifest
carries those ids and routes (`run-manifest/v14`), so a running run
counts once against each provider
and route its own compile seated, whatever another workspace's adapters
say now; a running run whose manifest carries none, one started before
v13 included, makes every entry wait until it ends.

**The host configuration** belongs to the machine, not to a realm
(`forge.host/v1`, `forge.host/v2` with cool-down bounds and containment,
`forge.host/v3` with a shared-local deadline floor, `forge.host/v4`
with a run ceiling, or `forge.host/v5` sized by demand; [the v1
contract](../../contracts/host.v1.schema.json), [the v2
contract](../../contracts/host.v2.schema.json), [the v3
contract](../../contracts/host.v3.schema.json), [the v4
contract](../../contracts/host.v4.schema.json), [the v5
contract](../../contracts/host.v5.schema.json)):
`$XDG_CONFIG_HOME/brokkr/host.json`, else `$HOME/.config/brokkr/host.json`,
on Linux and macOS alike. Nothing there and every measured entry waits
(`no host configuration at <path> declares capacity`); a path that holds
something unreadable — a link that loops or dangles, a directory, a FIFO
or a device, never waited on — holds it, naming the error; a file that is
not a valid `forge.host/v1`, `forge.host/v2`, `forge.host/v3`,
`forge.host/v4` or `forge.host/v5` refuses the listing, naming the problem and, where one version's rules own it, that
version, and so does a provider or route written twice, naming the key. A provider or
route the file does not name waits as undeclared, and every ceiling is at
least one: there is no unlimited.

A machine with two cloud providers and the shared-local Spark route,
where verification scripts (`exec`) also count, and whose journal drives
at most three runs at once:

```json
{
  "schema": "forge.host/v4",
  "providers": {
    "claude": {"ceiling": 3},
    "codex": {"ceiling": 2},
    "dsh": {"ceiling": 1, "routes": {"spark-glm": {"ceiling": 1, "class": "shared-local"}}},
    "exec": {"ceiling": 4}
  },
  "floors": [
    {"place": "seat-scratch", "floor_bytes": 21474836480},
    {"place": "temp", "floor_bytes": 4294967296}
  ],
  "boxed_builds": {"ceiling": 2},
  "runs": {"ceiling": 3}
}
```

`forge.host/v3` adds one OPTIONAL property to a route,
`timeout_floor_seconds`: a whole number from 1 to 7200 that a route whose
`class` is `shared-local` may declare. An attempt that launches a
candidate on that route runs under the larger of the seat's own
`timeout_seconds` and the floor, so the floor raises a short authored
limit and never shortens a long one; a cloud route, a chain's cloud link
and a v1 or v2 file declare no floor, and the loader refuses the key on a
cloud route, at zero, past 7200, as a fraction and in v1 or v2, each by
its own line. The cap is 7200 on purpose: that is the fleet's attempt
bound (`ATTEMPT_DEADLINE_SECONDS` in `brokkr-view`), and the staleness
bound is that bound plus an hour, so a floor at or under it cannot let a
live attempt read as a dead engine. This writes the Spark ruling once, as
the machine's data; night-shift's hand-written 7200 is its own until the
recipe drops it.

`forge.host/v4` (decision 0110 ruling 7) is v3 plus one REQUIRED object,
`"runs": {"ceiling": n}` with n at least 1: the most runs that may read
running in the journal the pass judges, direct `brokkr run` runs among
them and a run that never started counted against nothing. The sample
above, with `"runs": {"ceiling": 3}`, admits a third run and holds a
fourth. An entry at the ceiling waits as `runs_full`
(``the journal drives <n> runs, at its ceiling of <c> (forge.host/v4
`runs.ceiling`)``), and a claim's re-check counts the runs started since
the pass against the same ceiling. A v1, v2 or v3 file declares no run
ceiling: it still reads, and on a machine whose availability is not
measured every entry the capacity checks would judge waits as
`runs_undeclared` (``the host file <path> declares no run ceiling;
forge.host/v4 declares `runs.ceiling` ``) until the file declares one, and
`brokkr doctor` warns of it. Neither latches.

Decision 0125 sizes an entry by what its recipe used. Every pass that
judges an entry's room measures the memory available (on Linux
`MemAvailable`, on macOS the free, inactive and purgeable pages) and the
idle cores over 500 ms, reads the last 20 runs of the entry's recipe that
carry `effect-usage/v1` across every journal of the realms map, and takes
the largest of its phases' average peaks plus a 25% margin as its demand.
Every running run reserves what its remaining phases may still need beyond
what its driver's tree uses now, and each entry the pass admits reserves
its own before the next is judged. After every check above, an entry whose
demand plus the reservations does not fit waits as `memory_short` or
`cpu_short`, naming the demand, what is available and what is reserved.
While macOS's kernel reports memory pressure at warn or critical, every
entry the rule would judge waits as `memory_pressure`, naming the level. A
recipe with no measured profile (no completed run in its window) and no
declared demand starts only when nothing else runs, and waits as `demand_unknown` otherwise. On such a
machine no run ceiling need be declared. `forge.host/v5` makes `runs` and
`boxed_builds` optional and adds `demand`, whose `window_runs`,
`margin_percent` and `recipes.<name>` override the window, the margin and
declare a recipe's demand. `queue list --json` carries each sized entry's
`demand`, and names each journal of the map it cannot read. A machine whose
availability cannot be measured judges as above, unchanged.
`brokkr system host upgrade` moves an older host file to `forge.host/v5`
by its schema token alone, keeping every other byte, and `--check` prints
the diff and fails where an upgrade is due. `brokkr init` writes a v5 file
with placeholder ceilings only where the machine has none.

A seat on `spark-glm` is judged by that route's ceiling in place of
`dsh`'s, because the hardware, not the account, is the limit; a `cloud`
route counts against its own ceiling and its provider's. Every floor must
hold, in the order written, and the first that does not is the reason:
`seat-scratch` measures the filesystem holding the run's keyed root,
`~/.local/state/brokkr/run-states/<key>/` under the engine's HOME. If the
root is absent, the probe measures its deepest existing ancestor. This
filesystem backs unboxed seat scratch and the private HOME and `/tmp`
mounted into boxed seats. The `temp` floor measures the host's temporary
directory. A floor can also name an absolute `path`. When the host's
temporary directory is a separate RAM-backed tmpfs, the two places
measure different filesystems.

### `brokkr orders` — work orders and their citations

The six shipped citation trackers are Azure DevOps, GitHub, GitLab, Jira,
Linear and ZenHub. To add another, put one JSON definition per `.json` file
in `.brokkr/trackers/` for a found folder or in the `trackers` directory
at the root of a recipe library. The shipped files in
`crates/brokkr-cli/trackers/` show the required `tracker` and `hosts`
fields and the optional `description`. Definitions load in filename byte
order after the shipped ones. Duplicate words, invalid definitions and
unreadable paths refuse every order command. A missing directory or a
bare workspace uses the shipped set.

`brokkr orders show WO-1` prints the text digest on its first line.
Use that value with `brokkr orders rule WO-1 --digest HEX --reason WHY`.
Invisible format characters in the text appear as code-point marks such as
`<U+202E>`. U+FE00 through U+FE0F keep their emoji or glyph presentation.

### `brokkr runs inspect` — one run, explained

Header, ruling, seats, decision trail, the phase graph as a tree, and
what each gate verdict recorded.
`--phase` and `--seat` are the scoping verbs the console's clicks
became.

```
$ brokkr runs inspect --run latest
run  prefix-selectors-for-the-read-su-…
     status completed · ending shipped · phase done · seq 51
     boundary …
ruling  SHIP-COMPLETE  ship → done · shipped

seats
…
trail
   1 run/started        prefix selectors for the read surfaces…
   2 phase/entered      intake
   8 effect/succeeded   intake ·… · model not reported · boundary not applicable
   9 transition/decided INTAKE-OK intake → implement · resolved
  10 phase/entered      implement
  16 effect/succeeded   implemen… · model not reported · boundary not applicable
  17 transition/decided IMPL-OK implement → verify · complete
  18 phase/entered      verify
  24 effect/succeeded   verify · pa… · model not applicable · boundary …
  25 transition/decided VERIFY-PASS verify → review · pass
  26 phase/entered      review
  32 effect/succeeded   review ·… · model not reported · boundary not applicable
  33 transition/decided REVIEW-CLEAN-NO-FIXES review → ship · clean
  34 phase/entered      ship
  40 effect/succeeded   ship · ready · model not applicable · boundary …
  41 transition/decided SHIP-READY ship → ship · ready
  42 phase/entered      ship
  48 effect/succeeded   ship · ship… · model not applicable · boundary …
  49 transition/decided SHIP-COMPLETE ship → done · shipped
  50 phase/entered      done
  51 run/completed      completed

graph
  intake ×1
    → ⏺ intake · finished
  implement ×1
    → ⏺ implement · finished
  verify ×1
    → ⏺ verify · finished
  review ×1
    → ⏺ review · finished
  ship ×2
    → ⏺ ship · finished
  · done ×1  ←current
…
```

The seats block is `runs seats`' own readout, shown whole below. After the
graph, a `verdicts` block, elided here, says what each gate's result
recorded beside its word (decision 0109), one line each: the head it
covered, such as `verify · covered head <commit> · dirty`, with the
protected review's as `covered head sha256 <digest>` of the heads
decided on, and each finding it reported, keyed by its id and its site.
`dirty` stays on every line until the engine checks the worktree clean;
a run older than seat-record v7, or one whose head did not read,
prints no such block. The ship
gate runs twice: its first visit writes the run's ledger and answers
`ready`, which `SHIP-READY` sends back to ship to confirm the close-out,
and the second answers `shipped`.

Every line above is a rule id and a journal sequence number: the run
states which rule fired, from where, on which typed result. Nothing in
that trail was written by a model.

The `boundary` column beside `model` is decision 0046's word for what
a seat's hands stood behind — `namespace`, `seatbelt`, `container`,
`harness` or `open` for a site with hands, `not applicable` for a site
without — read from the journal's own records and never from the map.
The header's `boundary` line is the run's word, and it reads
`harness · unboxed` (or `open · unboxed`) when any gate stood under a
boundary that is not Brokkr's box: the data carries the plain word, and
only the rendered line carries the adjective. A journal written before
the boundary was named shows `—` with the note *no boundary recorded*,
never a default. A run that boxes nothing prints no line at all. The
same pair appears wherever a model is named: a trail row that prints
`· model <x>` prints `· boundary <y>` beside it, and `brokkr stats costs` and
`brokkr runs compare` carry `boundary` beside `model` in every per-seat
record (`not recorded` when no record names one), `runs compare` reporting a
boundary difference between two runs as a divergence exactly as it
reports a model difference.

`runs inspect --json` also names the operator's choices for the run as folded
(#568), so a client offers only what Brokkr would take:

- `commands`: `retry` (with the phase it re-runs), `stop`, `resume` and
  `runs conclude`, each `admitted` or `refused` with the refusal's word and
  the words its verb gives. A parked run admits `retry`, `stop` and
  `runs conclude`, and refuses `resume` until a command is accepted; a running
  run refuses `retry` and admits the other three; a finished run refuses
  all four.
- `unavailable`: the actions a console shows disabled, each with its
  fixed reason — dismissing an open finding on a live run, talking to the
  reviewer of a run parked at review, holding a parked run, and answering
  a clarify question in place.
- `clarify`: for a run parked by clarify's ruling, the clarifier's open
  questions in the order its record lists them, and the sequence number
  of that record; `null` for every other run.
- `worktree`: the working tree the run was started in, from the realm its
  manifest pins; `null` when the run pinned none.
- `recipe`: the recipe the run started under, the `bundle_name` its
  `run/started` manifest recorded, so a client can resume it with
  `--recipe` as the operator would; `null` when its first event is not a
  start or names none.

Each phase's `returns` lists the roads that sent the run back to it, one
per departing phase: `from`, `taken` (how many times the journal ruled
that road) and `rules` (each rule that ruled it once, the most recent
last). A road back is a ruling whose `next` stands strictly before its
`from` on the rail, in first-entry order. A forward step into a phase
entered before, and a phase ruled onto itself, count in `visits` and are
not returns. Each
participant's `visit` says which visit to its phase it was asked in, from
1, or `null` when it names no phase the journal had entered (#568).

### `brokkr runs seats` — the seats, alone

The seats block `runs inspect` prints — the same table, the same view, the
`boundary` column beside `model` — and nothing else. `--run` takes the
same selector, `--realms` and `--db` mean what they mean for `runs inspect`,
and `--json` prints `runs inspect`'s own view model verbatim: no wire object
is versioned for the verb, so a script that wants the seats reads
`.participants` and `.boundary` from it as it would from `runs inspect`.

```
$ brokkr runs seats --run latest
seats
  model is the provider's claim, not proof · effort is configuration
  participant status    attempts turns cost tokens model          boundary       effort         activity
  intake      succeeded 1        —     —    —      not reported   not applicable not reported
    transcript  claude-session · — · home …
    agents.md  none
    intake · selected sonnet via claude
    effort pinned high · applied not reported (configuration)
  implement   succeeded 1        —     —    —      not reported   not applicable not reported
    transcript  claude-session · — · home …
    agents.md  none
    implementer · selected opus via claude
    effort pinned high · applied not reported (configuration)
  verify      succeeded 1        —     —    —      not applicable … not applicable
    transcript  none
  review      succeeded 1        —     —    —      not reported   not applicable not reported
    transcript  claude-session · — · home …
    agents.md  none
    reviewer · selected fable via claude
    effort pinned high · applied not reported (configuration)
  ship        succeeded 1        —     —    —      not applicable … not applicable
    transcript  none
  ship        succeeded 1        —     —    —      not applicable … not applicable
    transcript  none
```

The stub reports no model and no effort, so those cells say `not
reported`; under each model seat are its transcript reference, the
agent and the model the scaffold seated it with, and the effort its
agent pins. The two gates' `boundary` is your host's: `namespace` on
Linux.

The graph also shows the **way back**. When a review finds a security
residual, decision 0022 sends the run back to implement — and the
record shows it, visits counted per phase. A real one, from the run
that implemented the model-policy refusals (reforged twice, then
lawfully stopped by its own third review):

```
graph
  ⏺ intake ×1
  ⏺ implement ×3
  ⏺ verify ×3
  ⏺ review ×3
  · stop ×1  ←current
```

In `brokkr tui` the same journal draws the return as a solid arc under
the span with a mirrored arrowhead (`╰ᐸ╯`) at the landing phase —
drawn only when a return was actually taken, never as decoration.

### `brokkr runs transcript` — one participant's retained prose

Every driver records one retained, harness-owned transcript reference
(decision 0032): Claude a session id, Codex a thread and rollout, DSH its
session file, of format version zero, three or four, and for version four
plain or in DSH's compressed `.jsonl.zstd` encoding, which is decompressed
within the plain file's bounds (decision 0086). `brokkr runs transcript` reads
that local file through the same bounded derivation the TUI pane uses, for
every kind, and writes nothing:
no provider process is started and the journal is opened read-only. The
browser participant page consumes the same shared presentation for every
kind and keeps its checkpoint fallback. Its body drill reads by
participant for every kind: `/api/transcript/<run>/<key>` serves the
command's `--json` document byte for byte, less the one trailing newline the
command prints, and `/sse/transcript/<run>/<key>` watches the same source
grow. The watch and the presentation admit a source by its reference and
discovery, and read no body: a source discovery admits whose bytes the
command refuses (`unreadable`, say) is refused by the body route alone,
while the watch opens and sends only sizes. The browser reads what the
command reads: every valid reference of every kind drills, whatever home it
was recorded under, and a run whose journal does not fold is refused on
every participant route, as the command refuses it (decision 0073).

```
$ brokkr runs transcript --run latest --seat review:chief
$ brokkr runs transcript --run latest --seat review:chief --turn 4
$ brokkr runs transcript --run latest --seat review:chief --json
```

`--run` takes the same full-id, unique-prefix and `latest` selector as
`runs inspect`, `--seat` an exact participant key or a label that is unique in
the run, and `--turn` a one-based position in the same displayed
sequence the TUI numbers — not a durable message id and not a raw JSONL
line. Selecting a turn after the projection completes keeps that turn's
original number and the whole read's notices. `--json` emits the
`brokkr.transcript/v1` document: `run_id`, the exact `seat` key, the
recorded `transcript` three strings, `legacy`, the confirmed `path`,
`turn`, the ordered `turns`, `truncated`, `skipped_lines`,
`unrecognized_records`, the shared `notices`, `unavailable` or null, and
the per-kind `full_session` line. Text output sanitizes terminal control
characters; JSON keeps the escaped originals.

The closed unavailable vocabulary is `no-reference`, `none`,
`unsupported-kind`, `unannounced`, `missing-home`, `invalid-reference`,
`unsafe-path`, `not-found`, `ambiguous-source`, `discovery-limit`,
`unreadable`, `unsupported-format` and `turn-not-retained`. A readable
result — including an empty, skipped-line or truncated one — exits zero;
any unavailable reason exits one with a sanitized stderr explanation, and
the JSON document is still emitted under `--json`. The shared notices
are, in order, `transcript truncated (size cap)`,
`malformed transcript lines skipped: <n>` and
`unrecognized transcript records: <n>`.

The per-kind full-session line is inert information: Claude keeps
`claude --resume <id>`, Codex names the confirmed rollout (or
`rollout unavailable`), `codex exec resume <id>` and the recorded home,
and DSH names only a confirmed session file. The reader executes none of
it. Path and home placeholders are reversible portable display literals,
not shell quoting and not pasteable commands: each is a valid
double-quoted JSON string literal that emits only ASCII letters, digits,
`/`, `.`, `_`, `-` and `:` directly, and encodes every other Unicode
scalar as a lowercase four-digit `\u` escape — a surrogate pair for a
scalar outside the basic multilingual plane — never a JSON short escape,
so JSON decoding recovers the exact path or home. The fixed fields are
separated by commas and introduce no semicolon, pipe, ampersand or
redirection operator. A `--json` document escapes the complete shared
line a second time as an ordinary JSON member; decoding that member
recovers the exact hint the TUI, the command and the browser show. A hint
is not resumption, credential or sandbox-reimposition evidence.

**Claude compatibility.** The shared reader deliberately tightens the old
Claude lookup: an id that begins with a hyphen is now invalid
everywhere; two qualifying files are `ambiguous-source` rather than
first-match; the lookup examines at most 10,000 entries and refuses
below-home symlinks; and the source snapshot is capped at 32 MiB
(`unsafe-path`, `discovery-limit` and the cap notice say which). These
costs are accepted by decision 0055. The
remediation is the operator's: inspect the original file independently,
place a duplicate deliberately, fit the recorded scope within the bound,
or use real owned entries instead of below-home symlinks. The guide's
`brokkr tui` pane and the `brokkr system ui` Claude drill read the same result,
so a seat the command refuses is refused in all three. The TUI, the
command and the browser present the exact same completed
portable-display hint without independently quoting a path or home
fragment.

### `brokkr watch` — the same, live

The same readout, redrawn whenever the journal head moves, exiting when
the run reaches a terminal status. Read-only, like every other readout.
On a terminal, `brokkr watch`, `brokkr run` and `brokkr resume` open
`brokkr tui`'s run view for the run instead (decision 0076 item 10);
these frames are what a pipe, `--once` or `--no-view` prints.

```
$ brokkr watch --run latest
── 2026-08-29T22:27:40.474827119Z ──
run  prefix-selectors-for-the-read-su-8bf6d692
     status completed · ending shipped · phase done · seq 38
     boundary namespace
ruling  SHIP-COMPLETE  ship → done · shipped

seats
  model is the provider's claim, not proof · effort is configuration
  participant status    attempts turns cost tokens model            boundary       effort activity
  intake      succeeded 1        —     —    —      claude-fable-5-1 not applicable —      resolved · 0s
  implement   succeeded 1        —     —    —      claude-fable-5-1 not applicable —      complete · 0s
  verify      succeeded 1        —     —    —      not applicable   namespace      —      pass · 0s
  review      succeeded 1        —     —    —      claude-fable-5-1 not applicable —      clean · 0s
  ship        succeeded 1        —     —    —      not applicable   namespace      —      shipped · 0s

graph
  intake ×1
    → ⏺ intake · finished
  implement ×1
    → ⏺ implement · finished
  verify ×1
    → ⏺ verify · finished
  review ×1
    → ⏺ review · finished
  ship ×1
    → ⏺ ship · finished
  · done ×1  ←current
```

### `brokkr tui` — the readouts made explorable

Decision 0014: arrow keys or `j`/`k` move, `Enter` descends from the run
list to a run to one seat's own stream, `Esc` comes back, `/` filters,
`?` opens help, and a footer names the keys of wherever you are. It is
read-only exactly as every other readout is — no operator commands, no
run starts, nothing written to the journal, and a missing database
refuses rather than creating one.

The fleet lists what to act on first: the runs that need you (parked,
quarantined because the journal does not fold, or stale: folding to
running with no event for longer than an attempt's two-hour deadline
and an hour's margin), then the running ones, then those that finished
in the last 24 hours, dated by when their journal last moved. A
quarantined run the operator answered with `brokkr runs operator acknowledge`
lists under *older* instead, keeping its `?` and its refusal with who
acknowledged it under them, until its journal moves (decision 0076 item
11); `brokkr runs` prints the same line under the refusal. Each row
is how a run stands (its ending, once it has one, coloured by what it
waits on as `brokkr runs` colours it), the ruling that settled it, its
worst open residual, its title (its feature's first line, as wide as the
frame lets it be), its age and its id, shortened in the middle and never
inside its hash; a frame too narrow for every column folds the age away,
then the residual. A stale or quarantined run says under its title what
to do. The list draws as many older runs as its height holds and folds
only the rest into one line; `a` lists them all, and `/` searches every
run by title and id. `→`, `l` or Space open a running run in place to its
phase, seat, attempt, elapsed time and last event, and `←` or `h` fold
it. The footer always names `Enter`, `d`, `a` and `/`, dropping lesser
keys on a narrow frame:

```
┌runs──────────────────────────────────────────────────────────────────────────┐
│needs you                                                                     │
│? quarantined         does not fold           A journal that…   journ…7f8e9d0c│
│                                              quarantined:…                   │
│● parked              UNVERIFIED-SE… high     #362 cargo…       cargo…5b6c7d8e│
│running                                                                       │
│◐ review                                      #403 macOS fix,…  fix-4…3c1f9a02│
│last 24h                                                                      │
│✓ shipped             COMPLETE       low      Landing 4 of…     landi…2a3b4c5d│
│✗ stopped             FAIL-EXHAUSTED          0065 rebuild…     0065-…8c9d0e1f│
│2 older runs: press a to show                                                 │
└──────────────────────────────────────────────────────────────────────────────┘
runs
Enter open run · d dashboard ≥203 · f live ≥265 · a all runs · / filter · ? help
```

The fleet opens on its first row, and a wide frame draws the selected
run beside the list at once, in up to two more columns that share the
whole width, each wrapping its text at its own width. The run dashboard
(`d`, from 203 columns) holds its title, full id and how it stands; why
it ended or what it needs (the last ruling's rule, severity and reason,
the last seat's result and its notes' first lines, which `Enter` there
reads whole); its path, phase by phase, with each visit's ruling, worst
residual, duration and model; its seats; the commands that answer a run
that needs you; and its commission, folded to three lines until `c`
opens it. The live column (`f`, from 265 columns beside the dashboard)
streams, newest first, the checkpoints of the seat at work on a running
run, and shows a finished run's last review's findings, or else its last
seat's notes, whole. `d` and `f` show or hide their columns, `Tab` moves
between the columns drawn, and `↑↓`/`jk` scroll the focused one a drawn
line at a time; `Enter` on the list opens the run.

`Enter` on a run — the phase rail, the seats, the trail, all three panes
of the same derivation, and the brand mark riding the graph pane's
border, its third rail node pulsing whenever the fleet is forging:

```
┌graph─────────────────────────────────────────────────────────────────────────[ ∙ ∙ ⏺ BROKKR ]┐
│                                                                                              │
│ ⏺ intake──ᐳ⏺ implement──ᐳ⏺ verify──ᐳ⏺ review──ᐳ⏺ ship───ᐳ∙                                   │
│ intake      implement    verify     review     ship     done                                 │
│                                                                                              │
└──────────────────────────────────────────────────────────────────────────────────────────────┘
┌seats─────────────────────────────────────────────────────────────────────────────────────────┐
│participant            status        attempts turns  cost       activity                      │
│intake                 succeeded     1        —      —          resolved · 0s                 │
│implement              succeeded     1        —      —          complete · 0s                 │
│verify                 succeeded     1        —      —          pass · 0s                     │
│review                 succeeded     1        —      —          clean · 0s                    │
│ship                   succeeded     1        —      —          shipped · 0s                  │
└──────────────────────────────────────────────────────────────────────────────────────────────┘
┌trail─────────────────────────────────────────────────────────────────────────────────────────┐
│1  run/started  prefix selectors for the read surfaces…                                       │
│2  phase/entered  intake                                                                      │
│7  effect/succeeded  intake · resolved                                                        │
│8  transition/decided  INTAKE-OK intake → implement · resolved                                │
│9  phase/entered  implement                                                                   │
│14  effect/succeeded  implement · complete                                                    │
└──────────────────────────────────────────────────────────────────────────────────────────────┘
runs · run prefix-selectors-for-the-read-su-8bf6d692
←→ rail · ↑↓ lanes · Enter scope phase · Tab pane · Esc back · / filter · r refresh · ? help · q
```

### `brokkr system ui` — the browser console

`brokkr system ui` serves an embedded, loopback-only, read-only surface on port
8383: runs, live seat activity, the causal event timeline. Same
derivation, same answers, a mouse instead of a keyboard.

```
$ brokkr system ui --port 8383 --open
```

The Claude drill reads the same bounded result as `brokkr runs transcript` and
the TUI pane, so decision 0055's Claude compatibility costs apply here
too: leading-hyphen ids are refused, duplicate candidates are ambiguous,
below-home symlinks and the discovery bound are enforced, and the 32 MiB
source cap holds. The operator-owned remediation is in the
`brokkr runs transcript` section above.

### `brokkr runs muninn` — the fleet, read and advised on

The read surfaces above show you the fleet. `brokkr runs muninn` reads it for
you and writes down what it would suggest — and then stops there.

One invocation opens the workspace database **read-only**, derives a
dossier from the same `brokkr-view` models every other readout uses (runs
with status, phase, age and cost; park reasons and the operator commands
each parked run admits; consecutive failures; the residual findings the
verify and review rulings recorded; and the crossings the world's map
draws — per realm, what it publishes with its declared path and what it
consumes with its publishing realm and pin state, a moved pin raised as a
finding under the realm that consumes it, because that is the realm whose
run would refuse), and hands it to one bounded seat under the driver
fleet — a deadline, one attempt, no retry ladder. What comes back is a
fleet summary, a suggested operator command per parked run with its
reasoning, and the residual findings as a work queue.

The crossing report comes off the map, so a world whose realms have not
run yet still yields a dossier: each absent journal is said out loud, and
the crossings are carried anyway. A world with no journal to read and no
crossing to carry is the one world with nothing to report on.

Nothing it proposes is executed by the engine. Brokkr issues no operator
command for Muninn, starts no run, gives the seat no repository tree (its
working directory is a scratch directory) and no secrets, and writes to
no run journal — proposals go to its own append-only file,
`.brokkr/state/muninn.ndjson`, or a library's `.forge/muninn.ndjson`,
beside the journal and inside none of it. The
seat itself runs unboxed under `acceptEdits` and is told to propose
only; what it could run beyond that is decided by Claude Code's
permission model and the operator's own settings, not by Brokkr. Every proposal names the run ids and sequence numbers it was
derived from, and a proposal about a contract names the consuming realm
and the crossing instead; a report that cites a fact the dossier does not
carry is refused and recorded nowhere. The record snapshots the crossing
evidence the proposal stood on — the published paths, publishing realms
and pin states, never the host locations behind them — so a later reader
can still see what the proposal saw after the map changes. Acting on any
of it stays the operator's own `brokkr runs operator` command (decision 0020,
as amended by decision 0059).

A finding the operator has superseded (below) is still derived, still
listed and still cited — it carries the mark, and the fleet summary says
how many were closed — but it is not queued. Muninn cannot propose a
supersede: a run that has already finished admits no operator command,
and closing the record is the operator's act.

```
$ brokkr runs muninn run
2026-08-31T14:26:48Z · 1 proposals for parked runs · 2 findings queued
  summary: four runs; one is parked on a flaky verify, two are green
  parked prefix-selectors-8bf6d692 seq 41 · suggest 'retry' · the park
    reason names one test that has passed on re-run twice before
  queue review-the-lane-cursor-1f0a seq 33 · max_residual_severity: high
    · the only high residual in the fleet
  cites: prefix-selectors-8bf6d692 seq 41, review-the-lane-cursor-1f0a seq 33

$ brokkr runs muninn list          # every past invocation, citations included
```

### `brokkr runs operator` — the commands that write

Everything above reads. `brokkr runs operator` is where an operator writes,
and it admits these commands. `retry` re-runs a parked run's phase and
`stop` ends a run where it stands. `retry --member <tag>` on a parked panel
runs only the named members and names the carried verdicts and their source
attempts in participant readouts (decision 0093); a sequence member's
tag is `<step>:<member>`. It refuses a changed subject before writing a
command. Plain retry and stop are dispositions the engine acts
on, and both are refused — journaled as a refusal — when the run is not
in a state to take them.

`supersede` is the third, and it acts on nothing (decision 0047). It
records that residual findings on a run that has already **finished** —
completed or stopped — are closed by another run, naming the findings by
the sequence number of the ruling each was read from, and naming the run
and the ruling that closed them. Nothing derives that; only the operator
knows it, and only the operator may say it.

```
$ brokkr runs operator --run decision-0040-the-model-s-hands--96398324 supersede \
    --findings 190 \
    --by-run decision-0040-the-model-s-hands--415a7840 --by-seq 214 \
    --reason "both residuals fixed and shipped at 77c3099"
```

`--findings` takes one sequence number per flag or one comma-separated
list. `--by-realm` names the realm the superseding run was read in and is
omitted for the workspace journal, which is every one-hearth world;
`--realms` and `--db` choose the world the same way the read surfaces
choose it, because the run that closed a finding may live in another
hearth.

Every citation is checked before anything is written, and a refusal
writes nothing at all: the run must have finished, each `--findings`
sequence must be a residual finding that run actually carries, the
`--by-run` run must exist in the journal named and `--by-seq` must be a
`transition/decided` in it, and a run cannot supersede its own findings.
An annotation that passed those checks is never re-checked when it is
read — the journal it cites is append-only, so what was true stays true.

The annotation changes nothing else. It is one `operator/commanded`
event, folded as the no-op it is; the run's status, its park reason and
its ruling are exactly what they were, and the finding stays in the
journal and in every readout, marked:

```
$ brokkr runs inspect --run decision-0040-the-model-s-hands--96398324
run  decision-0040-the-model-s-hands--96398324
     unclassified · phase review · seq 191
ruling  REVIEW-SECURITY-HOLD  review → ?
        security residual above the shipping bar
        superseded at seq 191 by decision-0040-the-model-s-hands--415a7840 seq 214 · operator · both residuals fixed and shipped at 77c3099
```

Un-superseding is not a command. The record is append-only, so a
mistaken annotation is answered by another `supersede` naming the right
run, or by a run that re-reviews the tree — and both stay on the record,
with a name on them.

`repair` is the way back for a run an event after its terminal one
stopped folding: a driver's settlement that landed after a `runs conclude`, or
a `stop` an older binary journaled after the conclusion. Nothing reads
such a run — not `runs inspect`, not `runs`, not `release`, and every later
dispatch in its worktree refuses while the broker still counts its
attempts as standing. `repair` reads the run's events, finds its terminal
event, and names the late tail exactly: from the event after the terminal
one to the head as it now stands.

```console
$ brokkr runs operator repair --run spec--8bf6d692 --reason "0.12.0 left a stop after the conclusion"
recorded repair at seq 48 on spec--8bf6d692; the late tail is kept, shown, and never
applied, and the run folds as it ended.
```

The run then folds as the status its terminal event states, and `runs inspect`
and `runs` show the tail it keeps:

```console
$ brokkr runs inspect --run spec--8bf6d692
run  spec--8bf6d692
     status stopped · ending unclassified · phase implement · seq 48
late  a late tail of 2 events, repaired by operator
      seq 46 · operator/commanded
      seq 47 · operator/accepted
```

A lawful annotation that landed between the terminal event and the break
is part of that tail too, so the repair makes it late as well: an ending
a `classify` had named `withdrawn` reads `unclassified` after the repair,
and a `supersede` there reopens the findings it had closed. The verb names
each such annotation by seq and type and says to record it again after the
repair. That is the fail-closed reading: the whole tail is kept, shown and
not applied, with no annotation quietly surviving inside it.

`repair` never deletes anything: the hash chain is untouched, the late
events stay in the journal, and they are marked as the tail an operator
named. It refuses, writing nothing, a run with no terminal event, a run
that already folds (no late tail, or already repaired and left alone),
and a journal that faults for any other reason. Whether the worktree is
released is the broker's proof from its own records, not the run's fold
(decision 0108 ruling 3).

#### A worktree a broken run holds

A run that stopped folding holds its worktree until its writers are proven
ended: every later dispatch there refuses with "run '…' holds this
worktree, its writers not proven settled". The way back is three operator
acts, and none of them edits the journal. First `brokkr runs operator
acknowledge --run <id> --reason <why>`, which records that the run was
looked at beside its chain; acknowledgement alone releases nothing. Then,
optionally and only for the history, `brokkr runs operator repair --run <id>
--reason <why>`, so the run folds again with its late tail kept and never
applied. A repair moves the head past the acknowledgement and lapses it
(#511), but the repair record is itself the operator's word that the run was
looked at, so it stands where the acknowledgement stood; a folding run cannot
be acknowledged again.

The release itself is the broker's proof, not the run's fold: a new dispatch
admits once the run's lock is free and every attempt the broker's own
reservation names is proven ended by the broker's settlement records — each
driver sealed Settled. A driver the records do not prove settled is not the
records' proof: where its own recorded process group is gone from the host,
`brokkr runs operator settle --run <id> --reason <why>` re-checks that fact and
journals it, and the next dispatch admits. `settle` refuses and writes
nothing while a lock holder, a live process group or an unproven attempt
still stands. A group recorded for a driver already sealed Settled is not
asked: the seal is the settlement proof, and a reused group id names an
unrelated process, so it does not hold the worktree. If an engine failed
its seal, its driver stays Settling, so a later `settle` proves only the
process group that driver recorded ended — not what the attempt's cleanup
witnessed — and `brokkr runs operator release` is the route where that
distinction matters.

A reservation written before this release records its drivers but no group
(v0.13.0's shape), so `settle` cannot prove one of its drivers: repair the
run first, then `brokkr runs operator release --run <id> --reason <why>`, the
operator's attestation that every process those attempts owned has ended.
Release asks the host about every group recorded for a driver the records do
not seal Settled, and about an attempt's one older single-group slot where a
440d build wrote one, for an attempt that ended indeterminate, and refuses
while one still has a member; a driver that recorded no group, as v0.13.0's
drivers did not, is not asked.
It refuses an attempt that ended a success or a failure, and one with no
journaled ending; it is the route only where the attempt ended
indeterminate. A spawn that failed before its process group was recorded
leaves the same choice: repair the run, then `brokkr runs operator release` where
the attempt ended indeterminate. A recorded group id the host reuses for an
unrelated process, or one still alive when the last driver ended, keeps the
worktree held, and no verb will release it: archive the journal, re-provision
the worktree, and repair the archived copy for its history. One whose attempt
ended a success or a failure has no route here either.

An attempt whose cleanup was witnessed unresolved is never released by the
broker's proof or by `settle`, even when every recorded process group is gone:
the witness saw a stray, a descendant, or a process still holding the
driver's output, which no group question can disprove. That attempt is the
operator's to attest: repair the run, then `brokkr runs operator release --run <id>
--reason <why>`, where the attempt ended indeterminate.

A shape (B) journal from an older engine, such as the stop after a
conclusion in decision 0108's context, is recovered on a copy opened with
this release: acknowledge, repair, then the proof, `settle`, or `release` as
above, and never a hand edit. The copy must sit at the path the reservation
names for its journal, because that is the journal the proof and the record
both read; a journal under the worktree itself is refused fail-closed by the
exclusion's guarded read, since a writer of the run could reach it — `settle`
may still write its record there, but no claim is released by it. The tag
v0.12.0 wrote no reservation at all. A workspace whose binary reported 0.12.0
was built from main between #745 (2026-10-18) and the 0.13.0 version bump
(2026-11-02), and its reservation's shape depends on the commit: before
b8e2caff8 (2026-10-25) a boxed writer's sealed reach has no `store`, so this
build reads the record only through the view; both `settle` and, after a
repair, `release` refuse it as a record that names no process group, and
their refusal names the route: archive the journal, re-provision the
worktree, and repair the archived copy for its history. From b8e2caff8
through v0.13.0 the record reads whole, with drivers and no group, and the
repair-then-release route holds where the attempt ended indeterminate. A
record that instead names a newer format, or a field this build does not
know, takes the other advice: conclude or resume that run with the build
that wrote it, or use a build that reads it, and never re-provision a
worktree a newer writer may still hold.

### Gate entries on a run

A run entered at a gate shows one shared sentence naming that phase and
the titles and ids of the runs continued. Multi-line features keep their
full text in the JSON parts; headers use their titles. An unreadable
present entry is stated with its reader's error. Decision 0094
also records the table order at every start: the rail uses that order,
and draws a return only when a ruling goes backward in it. Older journals
without a readable order retain the first-entry ordering.
