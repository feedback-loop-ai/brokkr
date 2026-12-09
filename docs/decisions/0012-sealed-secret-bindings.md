# 0012 — Sealed secret bindings: seats reference secrets, only the runner resolves them

Status: accepted (operator ruling in chat, 2026-08-28)

Built: built
Amended by: 0146

## Context

Checkpoint targets journal file paths only. Commands, URLs, and prose are
banned from the journal because they routinely embed inline credentials,
and the journal is append-only and hash-chained — a secret journaled once
can never be scrubbed. The cost of that ruling is telemetry density: most
seat turns are Bash, so most drill-down rows carry no target.

The ban treats the symptom. The disease is that a secret value can appear
inside a command at all. If commands structurally cannot contain secret
values, command *templates* become safe to record.

Prior art: prepared statements (code/data separation), 1Password `op run`,
`sops exec-env`, systemd-creds, GitHub Actions secret masking.

## Decision

Secrets are **referenced by name, never written by value**, anywhere a
seat or bundle can reach. Six layers, each independently testable:

1. **Reference syntax + declaration.** Exec-driver command templates may
   contain `{{secret:NAME}}`. A seat's charter declares the secret names
   it binds (`secrets: ["NAME", …]`), exactly parallel to decision 0007
   input provenance: undeclared names never resolve. Bundle compile fails
   on a template referencing an undeclared name (constitutional-lint
   shape). `NAME` matches `[A-Z][A-Z0-9_]*`.
2. **Operator-side store.** `forge secrets set|list|remove NAME` manages
   an env-format file outside the bundle and outside version control
   (default `.forge/secrets.env`, created `0600`; overridable via
   `--secrets-file`). Bundles and their digests carry names only —
   rotation never changes a digest. `list` prints names, never values.
3. **Injection discipline.** Values reach the child **only via the child
   environment**, resolved at spawn time by the runner — never via argv
   (argv is world-readable in `/proc/*/cmdline`), never via the template
   substitution itself. `{{secret:NAME}}` in a template resolves to the
   literal shell-safe env reference (`$NAME`), not the value.
4. **A `Secret` type that cannot leak accidentally.** No `Display`;
   `Debug` prints `Secret(REDACTED)`; best-effort zeroization on drop;
   the plaintext is reachable through exactly one method with exactly
   one production call site (the spawn injector). No new dependencies
   unless the implementing seat justifies one in its result notes.
5. **Known-plaintext masking on captured streams.** Before any child
   stdout/stderr reaches the journal, checkpoints, logs, or the UI, it
   is scanned for every bound value and its common encodings (base64,
   hex, URL-escaped) and replaced with `[secret:NAME]`. This is exact
   matching against known literals, not blocklist guessing.
6. **Journal invariant.** A machine proof runs an effect with a bound
   secret whose child prints the value in several encodings, then
   byte-scans every journal envelope for the value and all listed
   encodings. Zero hits or the proof fails.

### Amendment to the checkpoint-target ruling

Unchanged: resolved command lines, URLs, and prose are never journaled.
Amended: a command **template whose secret references are unresolved**
(`{{secret:NAME}}` / `$NAME` spelling) is not a secret-bearing value and
MAY be journaled where a target is otherwise recorded, subject to the
existing 80-char clamp. Seat-authored (model-authored) Bash commands
remain unjournaled: the model can also embed non-credential sensitive
prose, and this decision does not relax that.

## What this does not promise

A child process that deliberately transforms a secret into an unlisted
shape before printing defeats masking. The guarantee is layered upstream:
the model never holds the value (a seat cannot paste what it never saw),
argv never holds it, and literal-or-common-encoding leaks are caught. An
actively adversarial child binary is the confinement boundary's problem
(`driver.confine`), not this mechanism's.

## Consequences

- Exec steps can use credentialed commands (gh, curl with tokens) without
  the bundle, journal, or telemetry ever holding a value.
- The Secret type, resolver, lint, masker, and store round-trip are unit
  tested; the journal invariant is a machine proof; the single-call-site
  property of layer 4 is enforceable by grep in CI.
- Future relaxations of telemetry (journaling Bash activity classes,
  transcript deep-links) build on this floor and get their own decisions.

## Addendum — 2026-11-20, operator ruled: the journal names a driver's stderr only by content-free evidence

Status: accepted (operator, 2026-11-20, #1199 "(a)")

Until this addendum a failed or indeterminate attempt's journaled error
or reason carried the last 2000 characters of its driver's stderr as a
"stderr tail". A built-in driver masks that stderr by the seat's own
bindings only, so a credential a harness printed that the seat does not
bind reached the append-only journal, where it can never be scrubbed.

The rule: **the journal names a driver's stderr only by content-free
evidence.** A failed or indeterminate attempt's error or reason ends
`; driver stderr: <evidence>`, the evidence being the retained stderr's
length, the class of its first byte and a prefix of its SHA-256, as a
refused driver message is named (#433); an empty stderr reads
`; driver stderr: empty`. One type, `brokkr_protocol::process::DriverStderr`,
derives it. A spawn failure has no stderr and names none, as before.

The masked tail the reason used to carry goes to the engine's own
stderr, each line prefixed by the attempt id, and is never journaled:
the driver log under `brokkr dispatch`, the terminal under `brokkr run`
and `resume`.

The journal is append-only, so events written before this addendum keep
their tails and every reader still reads them. Nothing migrates, and no
contract or event schema changes: `error` and `reason` stay strings.

**2026-11-21, round two (#1199).** The review of the first build found
two paths already on `main` that still carried a harness's or a
validator's stderr into the journal, and the controller ruled them closed
under the operator's ruling "(a)":

- A dialect check's `notes` joined its validator's stdout and stderr, and
  the engine journals those notes as a step checkpoint or as the attempt's
  result. Its notes are now its validator's trimmed stdout alone; where
  the validator wrote to stderr, one last line names it by the same
  evidence, `validator stderr: <evidence>`, counted and digested over the
  masked bytes captured, never a lossy reading of them, and an empty
  stderr adds nothing. The verdict is unchanged. A realm that wants its validator's
  diagnostics in the notes redirects them to stdout inside its own command.
- A Codex model read from the `model:` header on stderr, when the stream
  and the rollout named none, went into the `codex-session-finished`
  checkpoint. It now counts only when it equals the seat's pinned model,
  the `--model` or `-m` the engine resolved into the seat's passthrough,
  read in every spelling the compiler's pin reader admits (`-m VALUE`,
  `-m=VALUE`, `-mVALUE`); any other header, or a seat with no pin, leaves
  the model `not reported`.

And the engine tells a failed attempt's masked tail only after it has
appended the attempt's terminal event (the failure, the indeterminate
park, a sequence step's failure or indeterminate, and the failure a
seat-record fence makes of a step's refused result) and any park that
ending takes, through a writer it holds, best-effort: forming the reason
does no I/O, and a stalled or closed stderr can no longer keep an attempt
from settling or hold the run between its failure and its park. A
dialect step keeps its driver's stderr for that tell, so a validator a
signal kills still leaves its tail on the engine's stderr.

**2026-11-21, round three (#1199, proposed).** The Codex stderr header is checked
against the pin in the seat's own validated passthrough. The driver uses
`--model` there, and `-m`, the alias that Codex's grammar gives `--model`.
An inline Codex passthrough that writes the pin on both is refused at launch
as a repeat of `--model` (`codex_launch_refuses_a_model_pin_written_on_both_spellings`).
Other built-in adapters use
`--model` alone for refusal attribution. The engine queues the masked tail
while it appends the terminal event and any park due on that ending, then
tells it after those appends. A terminal event held for journal contention
keeps its tail until the event lands and its turn's appends finish.
The engine tells a held outcome's tail before waiting, probing or retrying
if no park is due, and a drive that returns with a tail still queued tells
it as it returns, after letting the run go.
An attempt whose step checkpoint the lock outlasts keeps its tail for the
indeterminate the lawful end settles it with.
A gate that moved HEAD names its stderr evidence after the packed moved-head
marker, and a reader older than #1248 item 5 refuses a reason with that suffix.

**2026-11-26 (#1353).** A Codex driver run by hand has its final command
read whole under the Codex grammar before launch, so a repeated
`--model` / `-m` refuses there too. Judging the class and the origin of
each contribution still takes a sealed launch. An exec seat's command
is the recipe author's own argv, which no harness grammar judges, even
when it runs Codex.

**2026-11-21, pointer (#1242; accepted 2026-11-23).** How a built-in fold reads a stream row that layer 5 masks, its structure raw and its text masked, is decided in [0114](0114-a-fold-reads-a-rows-structure-as-written-and-its-text-masked.md).

## Addendum — 2026-11-21, accepted under the operator's standing ruling of 2026-11-04: the union of every occurrence is masked (#1213)

Layer 5 replaced each match as a left-to-right scan found it, longest
needle first, and skipped the bytes it replaced, so a needle that started
inside an earlier match was never tried at its own start and the rest of
it was written in clear: `prefix!Z` bound beside a value starting `Z`
masked the first and left the second's other bytes readable.

1. **The union is masked.** Every byte any occurrence of any needle
   covers is masked: each bound value raw and in every listed encoding,
   and, where a projected transcript is masked, each value's JSON string
   escaping too, all in one union. Occurrences that overlap or touch are
   one run. Each needle is found in one linear pass, so the cost stays
   linear in the text times the needles, with no new dependency.
2. **One marker per run.** A run reads one `[secret:NAME]`, its form
   unchanged, naming the binding whose occurrence starts first; of those
   starting at one byte, the longest needle's, as before. A run that
   holds one occurrence reads exactly as it did. A union can make two
   keys of one JSON object one text, as `abcd` and `abcdefg` do with
   `abcd` and `defg` bound. `mask_json` keeps one member for them, as it
   did before. Where that matters, the caller detects it: the broker's
   output edge refuses it as the server's protocol fault. What an
   adapter's stream rows read as structure is #1242's.
3. **The guard sees what the masker would.** The final guard refuses
   bytes holding a bound value whose start an earlier match covers, as it
   refuses any other occurrence.

## Addendum (2026-11-29, #1461)

Operator ruling (2026-11-29, #1461 comment 7246536428): "all sounds good, much better than now".

Layer 2 originally defaulted to a single workspace-local store (`.forge/secrets.env`, later `.brokkr/state/secrets.env` under decision 0083). On a host running several repositories, operators either copied keys into every workspace or left provider keys in the launching shell's ambient environment. This addendum amends layer 2 and pins how a run selects and keeps its store, under rulings A–C:

- **Host store place and modes (ruling A).** One machine-wide host store lives at `secrets.env` beside `host.json` in `$XDG_CONFIG_HOME/brokkr`, else `$HOME/.config/brokkr` (`places::host_secrets` / `places::host_secrets_here`). Any directory Brokkr creates for the host store is created with mode `0700`, applied only to directories it creates (an existing parent such as `~/.config` or an existing `brokkr/` keeps its mode). The file itself is created with mode `0600` through the existing atomic `store_set`, and any store wider than `0600` is refused naming its path.
- **One whole store per run (ruling B).** Layer 2's default is resolved through one shared resolver in strict order:
  1. `--secrets-file` (reason: `flag`);
  2. the workspace store (`.brokkr/state/secrets.env` or `<workdir>/.forge/secrets.env`) if that file exists (reason: `workspace`);
  3. the host store if that file exists (reason: `host`);
  4. today's workspace spelling when neither file exists (reason: `default`).

  Each run, `brokkr system secrets`, `brokkr system probe harness` and `brokkr doctor` use this one resolver. There is no per-name fallthrough between stores: a workspace store that exists wins whole even when it lacks a name the host store holds. Under U8h rulings 17 and 18, a run resolves its store once, seat inputs name that canonical place, and a boxed seat's reach seals it even when the host store stands outside the workdir and the run-local folder.
- **Managing the host store (`--host`).** `brokkr system secrets set|list|remove` accept `--host` (conflicting with `--secrets-file`) to target the host store directly. `set --host` creates missing configuration directories `0700` and writes the file `0600` from stdin. Without `--host` or `--secrets-file`, the secrets verbs use ruling B's resolver and `set` prints the store path and reason (`flag`, `workspace`, `host`, or `default`) — names only, never a value.
- **Explicit route declarations unchanged (ruling C).** An agent or seat still declares its route's credential explicitly; nothing binds implicitly, and decision 0040 ruling 4 is unchanged. `brokkr doctor` names the resolved store and why, then reports per route whether both halves (store membership and a declaring seat) bind the credential or the ambient environment supplies it.
- **A run keeps the store it started with.** A run records its resolved store place in `run/started` (`secrets_store`). Continuations (`brokkr resume --run`, `brokkr queue dispatch drive`, and `brokkr runs operator retry --run --member`) re-resolve the store through the same resolver and refuse with a typed error (`LaunchError::SecretsStoreChanged`) naming both places if the order would now pick a different store (for example, if the host store or workspace store was created in between). An operator who needs to continue an older run uses `brokkr resume --run <id> --secrets-file <started-store>` explicitly; nothing switches stores silently.
- **Single fail-closed resolution and legacy Host refusal (#1461 fix round).** Launch resolves the chosen store once to its canonical kept place (`places::kept_store_place`), pins that lossless UTF-8 place on `run/started`, and hands the engine that canonical place — refusing dangling symlinks, non-UTF-8 store paths, candidate probe errors (such as `EACCES`), non-regular store entries, and unplaced host configuration directories when the host store is consulted. A continuation whose `run/started` carries a malformed `secrets_store` refuses with a typed invalid-record error, and a continuation with no pin (a run started before #1461) refuses fail-closed when the resolver now answers `host`.
  Seats, drivers and boxes bind the store's pinned place; the configured spelling is kept only so that a spelling retargeted during a run refuses (U8h ruling 17).

## Addendum (2026-11-30, #1461 item 5): a route's credential reaches only its route's harness

Status: accepted — operator ruled in chat 2026-12-02 ("go with recommended on the 1461 landing"), recorded on #1461 (c-7340255036).

Operator ruling (#1461, "1461 - 1", option 1 of c-7272836384):

> A route credential reaches only its route's harness. The adapter's
> `credentials` entry is the declaration. That entry is operator data,
> written once per route, so the binding stays explicit, but it moves
> from the seat to the route. When a seat runs on that route, brokkr
> gives that one variable, from the run's kept store, to the harness
> process alone: never to the hands (the namespace box still clears the
> environment), never on argv, and never to another route's harness. It
> is masked in every output, as layer 5 masks a binding. The egress bar
> does not apply, because the value goes only to the provider that issued
> it. This takes ruling C's alternative, so it needs an amendment to 0040
> ruling 4 and an addendum to 0012, which I would draft for your
> acceptance.

This addendum takes the 2026-11-29 addendum's ruling C alternative for
route credentials: "nothing binds implicitly" now reads **"a route
credential binds from its adapter's `credentials` row, operator data,
and from nothing else."** Layer 3 holds unchanged: the value reaches the
child process through its environment alone and never on argv.

Rules (R1–R6 and R8):

- **R1 — Explicit route declaration.** The adapter's `credentials` row
  for the candidate's served route (`AdapterKind::served_route`, which
  maps a bare dsh model id to `deepseek-official` and splits prefixed ids
  on their first `/`) is the sole declaration. No row means no delivery.
  There is no default-key fallback: dsh's own default for a bare id is
  dsh's behaviour, not a declaration. The name a row declares obeys the
  one rule every bound name obeys (`secret::validate_name`: the grammar,
  and never the loader prefixes `LD_` and `DYLD_`, the start-up variables
  `BASH_ENV`, `ENV` and `NODE_OPTIONS`, `PATH`, `IFS` or the `BROKKR_`
  prefix). An adapter whose row declares a refused name does
  not load, naming the route, the variable and the rule, and the driver
  refuses such a `route_credential` input before it spawns anything.
- **R2 — Per candidate, names only, a key of its own.** At compile, each
  candidate whose adapter declares `credentials` and whose served route
  has a row records that variable name in a dedicated field beside
  `route_overlay` (`Candidate::route_credential`; inline sites carry it
  in `SiteFacts::inline_route_credential`). At dispatch, the engine
  writes that name into that candidate's driver input under
  `route_credential` alongside `secrets_file` (the run's pinned kept
  store place). It is never merged into `secrets`: decision 0043's hands
  refusal and decision 0036 ruling 4's egress check continue to judge
  seat `secrets` unchanged, and a seat's own `secrets` keep every rule
  they have today. Each fallback candidate, panel member, or sequence
  step carries only its own route's variable name (or none).
- **R3 — Delivery in the driver.** The driver resolves the named variable
  from `secrets_file` beside the seat's own bindings and adds it to
  `bindings` for that candidate's attempt alone — covering both the
  harness spawn and its `--dump-config` composition probe through the
  single `harness_command` builder (`secret::bind_environment`, child
  environment only, never argv) and every layer-5 masker (result file,
  stderr evidence, checkpoints, refusals, and session metadata). If the
  seat also declares the same name in `secrets`, both name the same
  value in the same store, so it is bound once.
- **R4 — Delivered only where Brokkr's hands are the only effectful tool.**
  For a dsh harness, the route credential is delivered only on a dsh
  hands launch (decision 0098), where dsh's own effectful tool rows are
  disabled, `brokkr hands serve` is the seat's only effectful tool, and
  the composed tree passes the `--dump-config` composition gate. Every
  command the model runs goes through `brokkr hands serve` into the
  namespace box, which clears its environment (`--clearenv`). A dsh seat
  without hands (dsh's own tools live) is not delivered a route
  credential and keeps its existing behaviour; `brokkr doctor` names it
  and says why. No non-dsh harness is touched: only adapters that declare
  `credentials` take part, and only dsh hands launches deliver.
  **Residual:** the variable is present in the dsh process environment
  and in its MCP stdio children (`brokkr hands serve`, Brokkr's own
  binary), and in no command the model runs.
- **R5 — Absent value is not a refusal; store failure still fails closed.**
  A store that does not exist or lacks the named variable delivers
  nothing, and the seat runs as today (relying on the ambient
  environment, which `brokkr doctor` warns about). This differs from a
  seat's own `secrets`, which refuse on a missing value. Reading the
  store fails closed exactly as `resolve_bindings` does: a store wider
  than `0600`, unreadable, non-regular, dangling, or malformed refuses
  the attempt by name.
- **R6 — No egress bar for a route credential.** Because the value goes
  only to the provider that issued it, decision 0036 ruling 4's egress
  bar does not apply to a route credential. It still binds a seat's own
  `secrets`.
- **R8 — Transcript read masking.** Transcript read surfaces
  (`brokkr runs transcript`, the TUI transcript pane, and the browser
  session view) mask against the run's pinned kept store (`run/started`
  `secrets_store`), and also against the store beside the journal when
  its path differs as written — a superset of needles. No lookup, link or
  file identity chooses which stores are read: a path that leads to the
  other store today is still opened itself, so what stands there when it
  is read is what masks or refuses. A run with no pin keeps its existing
  behaviour (masking against the store beside the journal). The notice
  names each store masked against. Either store, pinned or beside
  the journal, that exists and cannot be read — broader than `0600`,
  unreadable, malformed, not a regular file (a FIFO is refused without
  waiting on it), or a broken link — or whose lookup fails, refuses the
  transcript read, naming the store and why, in the explanation and the
  document's notices, and nothing of the transcript is shown. A store
  holds no values only where nothing stands at its path.
