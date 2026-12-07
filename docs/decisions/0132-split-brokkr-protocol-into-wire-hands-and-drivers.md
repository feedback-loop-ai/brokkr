# 0132 — Split brokkr-protocol into the wire, the hands and the drivers

Status: accepted — operator ruled in chat 2026-12-06
Date: 2026-11-30

Built: built — #348: slice one (#348a2), slice 2A, slice 2B, slice 3A and slice 3B are built: the typed wire halves, the shared bubblewrap builder, the cut module cycles, under ruling 8 every import of a driver module from the modules below it and the `brokkr-drivers` crate, and under ruling 9 every import of a hands module from the modules that stay and the `brokkr-hands` crate

## Context

`brokkr-protocol` is three percent protocol (#348). The `forge-driver/v1`
wire and its process transport are `lib.rs`, `process` and `fake`'s
conversation. Around them sit two other things that share the crate only
because they were written there:

1. **The hands**: `hands`, `secret`, `broker`, `tree`, `base64` and
   `object` build the bubblewrap box, hold the sealed secret bindings and
   serve the one boxed tool. They are a sandbox, and the engine's security
   boundary lives in them (decisions 0043, 0046, 0054 and 0065).
2. **The drivers**: `adapters`, `native_controls`, `dsh_sandbox`,
   `transcript`, `fake` and `oneshot` are the harness-specific drivers and
   the capability grammar they read. Every one of them is data about a
   provider.

Nothing but the crate boundary stops a driver from reaching into the
sandbox, or the sandbox from importing a provider's grammar. Two edges do:
`hands` imported `native_controls` for the MCP document builder, and
`secret` imported `adapters::escapes` for the escape stripper, while
`native_controls` and `adapters` import `hands` and `secret` in turn, so
each pair was a two-way cycle. A crate cannot be cut along a cycle.

A prior sizing check (`348a1`) confirmed that extracting `brokkr-hands`
first would put a Cargo dependency cycle in the manifest: `process` reads
wire types, the hands read `process`, and the two module cycles above sit
inside the very set to be moved. The extraction therefore has an order,
and its first step is not a crate.

A second sizing check (`348b1`), made before the drivers' crate was cut,
found that the first drawing of it could not be built. The engine's
production code reads `native_controls` throughout, some 7,950 lines of it,
so a `brokkr-runtime` that holds no driver crate cannot have
`native_controls` in one. `native_controls::check_final` called the
drivers' serving builder, `Authority::assess` called the drivers' cold
command builders, and the engine read pure adapter data that was written
inside the driver modules. Ruling 8 answers each.

A third sizing check (`348c1`), made before the hands' crate was cut, mapped
every edge between `brokkr-protocol` and the hands' modules, and found a
cycle. `native_controls` read the boxed tool's names, a site's hands spec,
the sealed reach and the `hands serve` arguments from `hands`, and the
object reader from `object`; `adapter_data` read the secret name grammar
from `secret`; and two of the protocol's suites sealed or launched a box.
The hands in turn read `process`, `bounded`, `object` and `base64`. Ruling 9
answers it.

The wire itself was one enum, `Body`, of ten message types in both
directions. The engine's process layer sent from it and read into it, so
the type said nothing about which direction a message belonged to, and the
refusal of an engine message on a driver's stdout was a string compare of
wire types.

Two sandbox builders wrote bubblewrap argv by hand and twice: the hands'
`Namespace` and the dsh runner's `scoped_git_binds`. Each spelt the mount
flags itself, and each kept "a later mount shadows an earlier one, so the
order is the boundary" as a comment.

## Rulings

1. **Three crates, by what each is.** `brokkr-protocol` keeps the wire
   (`forge-driver/v1`, its typed messages and refusals), the transport
   (`process`, the attempt, the deadline and the settlement proof), the
   capability grammar and the pure adapter data the engine reads (ruling 8),
   and the pure data of the hands the grammar and the adapter data read, with
   the primitives below them (ruling 9). `brokkr-hands` holds the sandbox.
   `brokkr-drivers` holds the code that serves a harness. Every module of the
   crate belongs to one of the three:

   | Crate | Modules |
   |---|---|
   | `brokkr-protocol` | the crate root (`lib`), `wire`, `process`, `native_controls`, `adapter_data`, `hands_data`, `declared_transcript`, `bounded`, `object`, `base64`, `zstd` |
   | `brokkr-hands` (slice 3B) | `hands`, `secret`, `broker`, `tree` |
   | `brokkr-drivers` (slice 2B) | `adapters`, `dsh_sandbox`, `transcript`, `fake`, `oneshot`, `probe`, `overrides`, `served_home` |

   The dependency order is one way: `brokkr-drivers` reads
   `brokkr-hands` and `brokkr-protocol`; `brokkr-hands` reads
   `brokkr-protocol`; `brokkr-protocol` reads neither. No crate of the
   three imports one above it. Since slice 3A no module of
   `brokkr-protocol`'s row imports one of the hands' row.

2. **The wire is two typed directions.** `EngineMessage` (`hello`,
   `start`, `resume`, `cancel`, `shutdown`) is what the engine writes to a
   driver's stdin, and `DriverMessage` (`capabilities`, `accepted`,
   `checkpoint`, `result`, `cancelled`) is what a driver writes to its
   stdout. The ten messages are defined once, as one table in `wire.rs`,
   and `Body` and both halves are generated from it, so each half carries
   the `type` tag, the field names and the field attributes of its `Body`
   twin by construction, and the bytes on the wire and the frozen contract
   `contracts/driver-protocol.v1.schema.json` do not move. `Body` stays the
   one whole message a driver process, which reads the engine's half and
   writes its own, and the tests handle. The engine's process layer sends
   an `EngineMessage` and admits a `DriverMessage`: an engine message on a
   driver's stdout is out of turn by its type, and is named by its wire
   type alone, as it was.

3. **The operator's ruling of 2026-09-27 on #348 stands.** `Cancel` stays
   on the wire, an engine message, and `accepted.session_ref` stays an
   optional field of `accepted`. Neither is removed by this decision or by
   any slice of it.

4. **A driver's identity is checked on every message that carries one.**
   `accepted`, `checkpoint` and `result` each carry the `effect_id` and
   `attempt_id` of the `start` the engine sent, and the engine admits one
   only for the attempt it started (#878; `process::outcome::refuse_foreign`).
   A foreign `effect_id` is refused first, then a foreign `attempt_id`;
   nothing of the refused message is kept or journaled, and the refusal
   names the field and the bytes it held by evidence, never by their
   content (decision 0012). This ruling records what the transport already
   enforces so the typed split cannot lose it: `DriverMessage`'s three
   identity-bearing variants are the only ones `refuse_foreign` reads.

5. **One bubblewrap builder, with the mount order held.** The mount kinds
   (`--bind`, `--bind-try`, `--ro-bind`, `--ro-bind-try`) are one typed
   enum, `Mount`, whose flag spelling and its inverse, `Mount::from_flag`,
   are one table. `Bwrap` builds an argv in mount order and holds one
   ordering rule when the argv is finished: a mask, an empty tmpfs or a
   staged file mounted over a path, is never shadowed by a later mount of
   that path or of a directory above it. A violating argv is refused as a
   `MountOrder`, never built: the refusal is fail-closed and covers every
   mask the builders write: a staged file, an empty tmpfs and a
   `/dev/null` mask (`Bwrap::null_mask`, which writes the words of a
   read-only bind of the device), and every mount a mask can sit under,
   an overlay (`Bwrap::overlaid`) included. A mount a box's handles drop
   (an optional source sealed absent) is no longer in the argv, so it is
   dropped from the rule too (`Bwrap::replace` is told which), and never
   refuses an argv it is not in. The hands' `Namespace` and the dsh runner both
   write their mounts through `Bwrap`, and the dsh runner reads the
   profile's mount flags back through `Mount::from_flag`. The argv either
   writes is byte for byte the argv it wrote before.

6. **A long parameter list is a parameter object.** A boxed call's reach,
   its host paths and its identity are one `BoxRequest`; the `*_in`
   entry points that took nine and ten arguments build one and delegate.
   Their public signatures are unchanged by this slice, and the callers
   move to the parameter object where a later slice touches them.

7. **The extraction is staged, and slice one makes it acyclic first.**
   - *Slice one* (#348a2) lands this decision; the typed wire halves; the
     shared builder and parameter object; and the cut of the two module
     cycles, inside `brokkr-protocol`. The primitives each cycle needed
     moved below their users: the bounded refusal line (`bounded`) and the
     escape stripper (`secret::ansi`), with `adapters::escapes` and
     `native_controls` re-exporting them, and the hands' MCP-config helper
     (`mcp_config`) into `native_controls` beside the builder it calls.
     After it, no file under `hands`, `secret`, `broker`, `tree`, `base64`
     or `object` names `adapters`, `native_controls`, `dsh_sandbox`,
     `transcript`, `fake` or `oneshot`, but for the one deprecated forward
     the consequences name.
   - *Slice 2A* amends this decision by ruling 8 and creates no crate. It
     cuts every import of a driver module from the modules below it: the
     crate root's route form and served-home names, the process layer's
     reaper suite's exec driver (those cases are now the drivers' own,
     calling the suite), `native_controls`' final check and bare selector
     list, and the engine's production calls into the drivers' launches. The
     final check's suite moves to the drivers with it.
   - *Slice 2B* creates `brokkr-drivers` and moves its row of ruling 1's
     table there, with `brokkr-hands` still inside `brokkr-protocol`. An
     import is not the only thing a crate boundary refuses, and slice 2A
     leaves these for it: the `pub(crate)` items of `brokkr-protocol` the
     drivers read are made public with their consumer; the inherent methods
     the drivers still declare on protocol types (`SealedBoundary::boxes`,
     `SealedFence::refuses`, `SealedIsolation::admits` and `admit`) move to
     the type's crate or become the drivers' functions; the drivers' tests
     get the fixtures they read from the `cfg(test)` modules
     `native_controls::tests` and `process::reaper::tests`; the pure data's
     public names get a path in `brokkr-protocol`; and ruling 8's
     dependency gate and layering test are added.
   - *Slice 3A* amends this decision by ruling 9 and creates no crate. It
     moves the pure data of the hands that stays down into `hands_data`, and
     cuts every import of a hands module from the modules that stay, their
     suites included.
   - *Slice 3B* creates `brokkr-hands` and moves its row of ruling 1's table
     there. An import is not the only thing a crate boundary refuses, and
     slice 3A leaves these for it: what the hands read of `brokkr-protocol`
     that has no public path of its own (`process::spawned::status`,
     `bounded`'s refusal line by a path that is not the grammar's, `base64`'s
     encoders and `object`'s reader) is made public with its consumer, and the
     hands' suites get what they read of the `cfg(test)` code: the shared
     fixtures and the reaper's registry readings.

   No slice creates a crate before the modules it will hold import nothing
   of the modules above them.

8. **The operator's ruling A on #348, for slices 2A and 2B.**
   - `native_controls` stays in `brokkr-protocol`, because the engine's
     production code reads it.
   - The final check moves up to the drivers: `adapters::check_final` and
     its proof, `adapters::Checked`. The engine's production code does not
     call it. Its judgment stays in `native_controls`, which takes the
     drivers' serving builder as a required closure, compares the command
     with what it rebuilds, and returns no proof; only
     `adapters::check_final` makes a `Checked`.
   - What the lower layers and the engine read of the drivers moves down as
     pure data: `CLAUDE_SELECTORS_BARE`, `AdapterKind`, `StrictCause`,
     `HandsNotice`, `ACCESS`, `split_route` and the route form,
     `harness_auth`, the `capability_calls` types, the serving shapes,
     `driver_kind` and `driver_kinds` (in `adapter_data`) and
     `DeclaredTranscriptKind` (in `declared_transcript`). `adapters` and
     the crate root re-export every public name, so their public paths do
     not move.
   - `brokkr-runtime`'s `Authority::assess` takes the cold-command check as
     a required closure, which `brokkr-cli` supplies from doctor's
     capability lines and the harness probe. It has no default, and the
     engine's production code calls none of `claude_command`,
     `codex_command`, `dsh_cold_command` or `lanetally_command`.
   - In slice 2B `brokkr-runtime` may keep a `[dev-dependencies]` edge to
     `brokkr-drivers`, held as a development-only edge (`DEV_ONLY`) by the
     layering test. The production gate is
     `cargo tree -p brokkr-runtime -e normal`: no driver execution code is
     in the engine's normal dependency tree.
   - `probe`, `overrides` and `served_home` are drivers' modules, named in
     ruling 1's table.

9. **The operator's ruling B on #348, for slices 3A and 3B.**
   - What `brokkr-protocol` reads of the hands moves down as pure data, into
     `brokkr_protocol::hands_data`: `SERVER_NAME` and `TOOL_NAME`;
     `HandsSpec`, `Bind` and `BindMode`, with their refusals `SpecRefusal`
     and `BindRefusal` and the `BOUNDARY_IS_THE_REALMS` text one of them
     carries; the `Sealed` reach record, with `Source`, `Git`, `Store` and
     `read_driver`, and a constructor and read accessors for the crate that
     seals it; `serve_args` and `serve_args_encoded` with their option names;
     and `secret::valid_name`.
   - `object`, `base64` and `bounded` stay in `brokkr-protocol`.
   - `hands` and `secret` re-export every public name they held, so their
     public paths do not move.
   - What observes the host or builds a box stays the hands', as functions
     over the record, since a crate declares no method on another's type:
     `seal`, `drifted` and `sealed_store`, and the crate-private
     confirmation of a reach, the handles it is mounted from, what a box
     holds of its Git directory, the reach with the engine's executable
     sealed beside it, and the check that the store's spelling still leads
     to its place.
   - `hands::mcp_config` stays as a deprecated forward until release 0.17.0,
     one way, from the hands to `native_controls`.

## Enforcement

- Ruling 1's table and direction, and the edges slices one and 2A cut: the
  crate graph holds the drivers' edge since slice 2B and the hands' since
  slice 3B. `deny.toml` lets only `brokkr-hands`, `brokkr-drivers`,
  `brokkr-runtime` and `brokkr-cli` depend on `brokkr-protocol`; only
  `brokkr-drivers`, `brokkr-runtime`, `brokkr-cli` and the unpublished
  seatbelt probe on `brokkr-hands`; and only `brokkr-runtime` and
  `brokkr-cli` on `brokkr-drivers`. So among the workspace's crates
  `brokkr-hands` reads `brokkr-protocol` alone, and `brokkr-drivers` reads
  `brokkr-hands`, `brokkr-protocol` and `brokkr-core` alone; the layering
  test in `crates/brokkr-cli/tests/layering` holds every edge
  `cargo metadata` reports to that table. The unit test
  `module_layers_tests` in `brokkr-protocol` holds every top-level module of
  that crate and of `brokkr-hands` to exactly one of the two rows, so no
  driver module is written into either and no hands module back, and reads
  every source file under both crates' `src/`, tests included, refusing the
  hands, `bounded`, `object`, `base64` and `hands_data` a `native_controls`
  path, spelled from their own root or as `brokkr_protocol`'s, the one
  forward ruling 9 names excepted.
- Ruling 9: the crate graph refuses `brokkr-protocol` any edge to
  `brokkr-hands`, a development edge included, and the same
  `module_layers_tests` refuses every module of `brokkr-protocol`'s row,
  tests included, a path into `hands`, `secret`, `broker` or `tree`
  (`process`'s own `tree` submodule is told from the hands' by whether its
  path starts at a crate root). `hands_data::sealed::tests` pins the
  record's accessors and its bytes, `quality/public-api` pins the
  re-exported names, and the hands' `deprecated::tests` holds the forward's
  document.
- Ruling 8: `quality/public-api` pins the public names. The required closure
  is the signature of `Authority::assess`, and the runtime's
  `capabilities::tests::binding` holds that it is asked with the kind's
  reading, arguments, workdir and sealed input, that its refusal is the
  assessment's, and that it is not asked for `exec`, a custom command or a
  driver nobody launches. The kinds with a reading are one list,
  `adapter_data::ColdCommand`, which its unit test holds to every
  `AdapterKind`: the engine asks for those alone, `brokkr-cli`'s
  `cold_command::check` matches it exhaustively, and doctor's capability
  lines hold the four end to end. The dependency gate is the layering test's
  `DEV_ONLY` row for `brokkr-runtime` on `brokkr-drivers`, which refuses a
  normal or build edge, so the engine's normal dependency tree
  (`cargo tree -p brokkr-runtime -e normal`) holds no driver crate.
- Ruling 2 and 3: `wire::tests` pins each message's bytes to its `Body`
  twin, holds the ten type names equal to the frozen contract's `oneOf`,
  and `process::tests::direction` refuses each engine message on a driver's
  stdout by its wire type.
- Ruling 4: `process::tests::attempt_correlation` refuses a foreign
  `attempt_id` and `effect_id` on each of the three messages.
- Ruling 5: `hands::bwrap::tests` pins the words each call writes and the
  refusal of a shadowed mask, a `/dev/null` mask and an overlay's included,
  and a dropped mount's leaving the rule; the hands' tests (`tests::held`,
  `tests::store`) pin the refusal and the dropped mount through
  `Namespace::enter`; the dsh runner's argv test pins the whole scoped argv
  and a refused store through `RunnerRefusal::Mounts`.
- Ruling 6 and 7's staging are judgment-guidance: no gate refuses a
  `BoxRequest`-less caller, and the staging is the order the commissions
  take.

## Consequences

- `Body` stays in the public API for slice one, so no downstream crate
  changes. A later slice that moves the driver side of the code to
  `DriverMessage` and `EngineMessage` may remove `Body`, under a release
  that names its removal.
- The public API gains `hands::MountOrder` and a `RunnerRefusal::Mounts`
  variant. `EngineMessage` and `DriverMessage` stay crate-private in slice
  one, as nothing outside `brokkr-protocol` reads them (decision 0071
  ruling 6); slice 2B exposes them when `brokkr-drivers` consumes them.
- Slice 2A moves public paths without a forward, since a forward from below
  would be the edge it cuts: `native_controls::check_final` and
  `native_controls::Checked` are `adapters::check_final` and
  `adapters::Checked`, and the crate root's `dsh_served`, `holds_dotenv`,
  `DshServed` and `DshRefusal` are `adapters`'. A release that carries the
  move names it. `Authority::assess` takes one argument more.
- `hands::mcp_config` is `native_controls::mcp_config`: it was a hands
  function only because the hands once held the MCP builder. The old name
  stays, `#[deprecated(since = "0.16.2")]`, a function that forwards to the
  new one, so a crates.io consumer is not broken outright; release 0.17.0
  removes it. Since ruling 8 the module it forwards to stays in
  `brokkr-protocol`, and since ruling 9 that module reads nothing of the
  hands, so the forward is a one-way edge that slice 3B carries into
  `brokkr-hands`, a dependency on the crate below. It is the one edge from
  the hands into `native_controls`, named in `module_layers_tests` by its
  file and its line.
- `Bwrap`, `Mount` and the parameter object stay crate-private in slice
  one. Slice 2B promotes what `brokkr-drivers` reads, with a consumer.
- The exact-coverage gate's denominator moves with the code: the moved
  modules keep their tests, and every new function is tested where it is
  written.
- Slice 2B moves the drivers' public paths without a forward, since a forward
  from `brokkr-protocol` would be a cycle: `brokkr_protocol::adapters`,
  `dsh_sandbox`, `fake`, `oneshot`, `probe` and `overrides` are
  `brokkr_drivers`'. The pure data's names have their path in
  `brokkr_protocol::adapter_data`, which the engine reads and `adapters`
  re-exports, and `brokkr_protocol` makes public what the drivers read of
  it: `EngineMessage` and `DriverMessage` (the fake driver writes the
  driver's half), `object`, the process layer's spawn door, launched box,
  reaper start and stderr evidence, the bubblewrap builder, and the grammar,
  secret and hands helpers the launches use. `SealedBoundary::boxes` moves
  to its type; `SealedIsolation::admits` and `admit` and
  `SealedFence::refuses` become the drivers' functions.
  `Authority::assess`'s closure takes a `ColdCommand`, not an `AdapterKind`.
  A release that carries the move names it, and publishes `brokkr-drivers`
  after `brokkr-protocol`.
- The drivers' suites read `brokkr-protocol`'s internals through its
  `test-support` feature (`test_support`), turned on by the drivers'
  development edge alone, and the fixtures both crates' suites share live
  once under `tests/support/`.
- Slice 2B's three low review findings narrow what it made public, since
  nothing shipped reads it (decision 0071 ruling 6).
  `PreSessionRefusal::read` is crate-private again: outside
  `brokkr-protocol` a refusal is read by its `Deserialize`, which calls the
  same reader. `RefusalError` stays public, because the drivers receive it
  from `PreSessionRefusal::attributed`. `adapters` no longer re-exports
  `harness_auth`, `HarnessAuthError` or `TOOL_IDENTIFIER_LIMIT`, an
  exception to ruling 8's re-export: their one path is
  `brokkr_protocol::adapter_data`.
- Slice 3A adds `brokkr_protocol::hands_data` to the public API and moves no
  public path: `hands` and `secret` re-export what they held. `Sealed` gains
  a public constructor and read accessors, and `Source`, `Git` and `Store`
  become public with theirs, which a crate that seals a reach needs. The
  public API listings of the crates above name `HandsSpec` and `Sealed` by
  where they are now defined. A reach's bytes do not move.
- Slice 3B moves the hands' public paths without a forward, since a forward
  from `brokkr-protocol` would be a cycle: `brokkr_protocol::hands`,
  `secret`, `broker` and `tree` are `brokkr_hands`'. The pure data's names
  keep their path in `brokkr_protocol::hands_data`, which `brokkr_hands`'
  `hands` and `secret` re-export. `brokkr_protocol` makes public what the
  hands read of it: `base64` and its encoders, `bounded_line` at the crate
  root and `process::spawned::status`. The broker reads its records through
  `object::one`, which was public already, so the reader's wrapper stays
  crate-private. A release that carries the move names it, and publishes
  `brokkr-hands` after `brokkr-protocol` and before `brokkr-drivers`.
- The hands' suites read the reaper's registry through the same
  `test-support` feature as the drivers' (`serve_unswept`, `held_pids`),
  turned on by development edges alone. The launched box's case runs on
  Linux alone, where the reaper is.
- The mutation report of `secret.rs` and `hands.rs` (#289) follows them:
  its pull-request job, its weekly scope and its committed misses are
  `brokkr-hands`'. `brokkr-protocol` is outside the measured scope.
