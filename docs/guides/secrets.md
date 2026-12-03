# Secrets

Decision 0012: bundles and journals carry secret **names** only. An
exec template writes `{{secret:NAME}}`; the runner — and nothing
upstream of it — resolves that to the environment reference `$NAME`, and
hands the value, read from an operator-side store that lives outside
version control, to the child through its environment alone.

`system secrets set` reads the value from STDIN, never argv, and creates the
store 0600:

```
$ brokkr system secrets set GITHUB_TOKEN
set GITHUB_TOKEN in /home/you/my-app/.brokkr/state/secrets.env (default)
```

`system secrets list` prints the bound names, one per line: there is no
value-printing verb.

```
$ brokkr system secrets list
GITHUB_TOKEN
```

`system secrets remove` takes the name off the store and says where it
removed it from:

```
$ brokkr system secrets remove GITHUB_TOKEN
removed GITHUB_TOKEN from /home/you/my-app/.brokkr/state/secrets.env (workspace)
```

Each run, `brokkr system secrets`, `brokkr system probe harness`, and
`brokkr doctor` select one whole store through a single shared resolver
in strict order (decision 0012's 2026-11-29 addendum):

1. `--secrets-file` (`flag`), pointing at an explicit path;
2. the workspace store (`workspace`) if that file exists — `.brokkr/state/secrets.env`
   in the repository's folder (found from anywhere in it and kept out of
   git by `.brokkr/.gitignore`, decision
   [0083](../decisions/0083-an-adopters-brokkr-lives-in-one-folder.md)),
   or `.forge/secrets.env` in a recipe library;
3. the machine-wide host store (`host`) if that file exists —
   `$XDG_CONFIG_HOME/brokkr/secrets.env`, else `$HOME/.config/brokkr/secrets.env`
   (beside `$XDG_CONFIG_HOME/brokkr/host.json` or
   `$HOME/.config/brokkr/host.json`, created `0600` in any missing
   configuration directory created `0700`);
4. today's workspace spelling (`default`) when neither store file exists.

There is no per-name fallthrough between stores: a workspace store that
exists wins whole even when it lacks a name held in the host store. A
run resolves its store once at start, pins that canonical place in
`run/started`, and refuses a continuation whose store order would now
pick a different place. On `brokkr system secrets set|list|remove`,
`--host` (conflicting with `--secrets-file`) targets the host store
directly; without `--host` or `--secrets-file`, a repository with
neither a `.brokkr/` folder nor a recipe library has no workspace place
for the store, so the secrets verbs refuse there, create nothing, and
name `brokkr init .`. A seat declares which names it binds,
and compilation fails on an undeclared one. A declared name reaches the
seat's process — a claude, codex or dsh harness as much as an exec
command — through its environment, never its argv. A model seat may
declare a binding only on a route whose egress class meets the bundle's
minimum (decisions
[0021](../decisions/0021-model-policy.md) ruling 4 and
[0036](../decisions/0036-egress-is-a-property-of-the-route.md) ruling 4),
because a model reads its own environment: binding a secret to a model
seat hands it to that model and to the route's provider, so bind there
only what the route is cleared to receive.

Two refusals bound that. A seat with hands cannot declare a binding at
all: its hands start from a cleared environment, in the box under
`namespace` and rebuilt by the engine for an exec seat under `harness`,
and compilation refuses it
(decision [0043](../decisions/0043-the-hands-are-one-tool.md)). At the
default minimum, `contracted`, the shipped claude and exec adapters may
bind; the codex and LaneTally adapters may not, and neither may any dsh
route but the `local` `spark` and `spark-glm`. Separately, a model seat
inherits the engine's own environment, so a value the launching shell
exports reaches the harness undeclared and is not masked. The
[security model](../security-model.md) states the whole flow.

Whatever the child writes back is masked to `[secret:NAME]` before it
reaches the journal or the engine's log: its stderr on raw bytes before
the string ever exists, which the journal never holds a byte of, naming
it by length, first-byte class and a SHA-256 prefix alone (decision
0012's addendum of 2026-11-20), while its masked tail goes to the
engine's own stderr; a harness's stream and transcript on each decoded event, before
any fold clamps a field to a length or rewrites a refusal into one line;
and the result file after it is parsed, so a value JSON escaped on the
way out is still found. A wholly numeric secret that a structured field
carries as a bare JSON number is not rewritten there — a count stays a
number — so do not bind a secret that is only digits. The `{{secret:NAME}}` spelling
itself is not secret-bearing, which is why it is journalable and the
resolved command line is not.

A harness's own session file is not one of those surfaces. A claude,
codex or dsh harness writes its own transcript, and a value the model
echoed is plaintext there; Brokkr does not rewrite that file, because it
is the harness's resume record. The surfaces that read it instead —
`brokkr runs transcript`, the TUI's transcript pane and the browser's session
view — mask each block to `[secret:NAME]` before printing it, against
every value held by the store beside the journal they read
(`.brokkr/state/secrets.env` next to `.brokkr/state/forge.db`, or a
library's `.forge/secrets.env` next to its `.forge/forge.db`), and add a notice
naming what was masked. A tool call's arguments or a shell action reach
the page as serialised JSON, so each value is also masked as it reads
inside a JSON string, with its quotes, backslashes and control
characters escaped. That covers only the store's current values: a
value rotated or removed since the run is no longer there and is shown
as written, which the notice says. A store that exists and cannot be
read — permissions broader than `0600`, unreadable, malformed, a broken
link — refuses the whole transcript read: nothing of it is shown, and the
refusal names the store and why. The command and the terminal print those
words; the browser's document carries the refusal as `unreadable` with
those words in its notices, which the session view paints above the
checkpoint stream. A
store that is absent or holds no values masks nothing, and the notice
says so and names the path it looked at. When a run pinned its kept store
in `run/started` (`secrets_store`), the surfaces mask against that pinned
store and also against the store beside the journal whenever the two paths
differ as written — a superset of needles — and the notice names each store
masked against. A link or a `..` path that leads one to the other is still
read itself. Older runs with no pin mask against the store beside the
journal alone.

## The store and the box

Decision 0065's slice two keeps the store out of a boxed seat's reach.
What follows applies to both defaults, `.brokkr/state/secrets.env` and
a library's `.forge/secrets.env`, and to a `--secrets-file`: the
ordinary store path is unsafe wherever hands could reach it.

Every workspace box hides the store at the one canonical place the
engine resolves once per run and keeps, by mounting `/dev/null` over it,
so a read inside the box reports "Permission denied". It pins every
folder between a writable mount and the store, and the artifact root's
folders, so that neither can be moved from inside, and it refuses,
before the command runs, a store it cannot hide that way (U8h,
b8e2caff). Each refusal begins "secrets store cannot be hidden from
workspace hands" and names the case: a store that is not one regular
file of one link its user owns, one that grants its group or others
access, one whose real path is not valid UTF-8, one inside the
artifact root, a symbolic link that comes to lie on the sealed path,
and a configured spelling that no longer leads to its sealed place
("the configured store '…' no longer leads to its sealed place '…'").
A Codex seat of the `workspace-write` class writes each folder
between its workspace root and a store inside that root as its own
pin in its permission profile, and on macOS a sealed `workspace-write`
Codex launch whose store lies inside its root is refused (U8i,
5d706bab).

What that still leaves exposed, as U8h records:

- a store that `brokkr system secrets set` or `rm` renames over during one
  running box is visible to that one call, and so are the sibling
  `.secrets.env.*` files `system secrets set` stages beside it during the
  update; every later box hides the store again;
- a symbolic link on the configured store spelling that lies in
  writable reach, off the canonical place, is not pinned: a boxed call
  can retarget it, and the next spawn then refuses;
- a later, separate run resolves the configured spelling afresh, and
  adopts a store moved between runs at its new place;
- dsh's own native shell runs outside the box, so it can read a store
  inside its workdir.

**A seat holding an MCP grant needs its store outside the worktree.**
The broker reads the dialect's declared secrets from the store, so a
store the seat's hands can reach is refused before any lookup with "MCP
secret store is reachable by workspace hands", and the default store
inside the worktree is such a store (U9b1b's F2). Keep that run's store
outside the worktree, and name it to both verbs: `brokkr system secrets set
--secrets-file ~/.config/brokkr/my-app.secrets.env DOCS_TOKEN`, with
the value on stdin, writes it `0600`, and `brokkr run --secrets-file
~/.config/brokkr/my-app.secrets.env --feature …` reads it.

A dialect's secret names follow the same grammar as a seat's, and the
broker adds its own refusals on top: a name that collides with the
server box's fixed environment (`HOME`, `TMPDIR` and the rest) or with
the harness's own authentication names, and a response it cannot mask
safely, such as a digits-only value left as a bare JSON number. Neither
changes how the surfaces above mask; the [security
model](../security-model.md#mcp-capabilities-through-the-broker) says
which harnesses can hold a keyed MCP grant today (Claude, on a work
seat with boxed hands, since U1d7, #958; a Claude seat without hands is
refused at compile).

## Route credentials

Provider keys declared in an adapter's `credentials` map (such as
`adapters/dsh.json`) can be delivered straight from the run's kept store
without declaring `secrets` on each seat (decision 0012's 2026-11-30
addendum, #1461 item 5):

- **Where they come from.** Each candidate's served route is matched
  against its adapter's `credentials` map (for example, `dashscope` →
  `DASHSCOPE_API_KEY`, or a bare dsh model id on `deepseek-official` →
  `DEEPSEEK_API_KEY`). The value is read from the run's kept store at
  spawn time and passed in the harness process's environment alone —
  never on argv and never to another route's harness — and masked on
  every layer-5 surface. A `credentials` row names a variable a binding
  could carry: a reserved name (the loader prefixes `LD_` and `DYLD_`, the
  start-up variables `BASH_ENV`, `ENV` and `NODE_OPTIONS`, `PATH`, `IFS` or
  the `BROKKR_` prefix) is refused where the adapter loads, and by the
  driver before it spawns anything.
- **Which seats receive them.** Only dsh seats running with Brokkr's
  boxed hands (decision 0098), where dsh's native effectful tool rows are
  disabled and every command the model runs executes inside the
  environment-cleared namespace box via `brokkr hands serve`. A dsh seat
  without hands (dsh's own tools live) is not delivered a route
  credential and keeps its existing behaviour; the variable sits in the
  dsh process and its `brokkr hands serve` MCP child, never in any
  command the model runs. An absent store or missing variable is not a
  refusal (the seat falls back to ambient behaviour), while an
  unreadable, over-wide (`> 0600`), or malformed store refuses by name.
- **What `brokkr doctor` shows.** Per route, `brokkr doctor` evaluates the
  same sealed-boxed-hands delivery rule the driver uses at spawn (against
  the site's hands state and the boundary the bundle was compiled under)
  and reports whether the credential is delivered from the resolved store
  (naming the store and why it was chosen), bound by a declaring seat, or
  ambient. A candidate is delivered only where `brokkr run` would also
  take the realms map (for example, no published crossing has moved) and
  start the bundle on this host (under `namespace`, with `bwrap` on `PATH`),
  and the driver can bind the stored value (it must be UTF-8 and hold no
  NUL byte, which no environment value can carry). It names any
  dsh candidate left undelivered and why — dsh's own tools are live, the
  realm's boundary (`harness` or `open`) builds no Brokkr box, the launch
  cannot be proven sealed, launch refuses the bundle here, or the stored
  value cannot be bound (saying whether it is not UTF-8 or holds a NUL
  byte). It warns the ambient
  variable wherever any candidate of the route is not delivered it, naming
  that candidate and why, even where other candidates of the route are
  delivered; a route whose every candidate is delivered does not warn. Where
  no secrets store can be placed, the realms map cannot be read (so no
  boundary is known), or `brokkr run` refuses the map (`doctor` still
  reports the rest of that world), every route credential is declared, not
  proven delivered, with that reason (both, where no store can be placed
  and `brokkr run` refuses the map), and its ambient variable is
  warned. Names only, never a value.
- **How to bind one.** Store the provider key in the machine-wide host
  store (or a workspace store) from STDIN:

```
$ brokkr system secrets set --host DASHSCOPE_API_KEY
set DASHSCOPE_API_KEY in …/brokkr/secrets.env (host)
```
