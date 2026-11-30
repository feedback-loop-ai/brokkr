# 0129 — Split brokkr-protocol into the wire, the hands and the drivers

Status: proposed
Date: 2026-11-30

Built: partial (#348) — slice one is built by #348a2: the typed wire halves, the shared bubblewrap builder and the cut module edges; slices two and three, the `brokkr-drivers` and `brokkr-hands` crates, are not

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
   (`forge-driver/v1`, its typed messages and refusals) and the transport
   (`process`, the attempt, the deadline and the settlement proof).
   `brokkr-hands` holds the sandbox: `hands`, `secret`, `broker`, `tree`,
   `base64` and `object`. `brokkr-drivers` holds `adapters`,
   `native_controls`, `dsh_sandbox`, `transcript`, `fake` and `oneshot`.
   The dependency order is one way: `brokkr-drivers` reads
   `brokkr-hands` and `brokkr-protocol`; `brokkr-hands` reads
   `brokkr-protocol`; `brokkr-protocol` reads neither. No crate of the
   three imports one above it.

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
     `transcript`, `fake` or `oneshot`.
   - *Slice two* extracts `brokkr-drivers`, with `brokkr-hands` still
     inside `brokkr-protocol`.
   - *Slice three* extracts `brokkr-hands`, which then has nothing above it
     to import.

   No slice creates a crate before the modules it will hold import nothing
   of the modules above them.

## Enforcement

- Ruling 1's direction and slice one's cut edges: the unit test
  `module_layers_tests` in `brokkr-protocol` reads every source file of the
  hands-side modules (`bounded` among them) and refuses a path or a `use`
  tree, aliased or grouped, naming a driver-side module. Once
  the crates exist, the layering test in `crates/brokkr-cli/tests/layering`
  holds the crate graph; that is slice two's and three's to add.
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
  ruling 6); slice two exposes them when `brokkr-drivers` consumes them.
- `hands::mcp_config` is `native_controls::mcp_config`: it was a hands
  function only because the hands once held the MCP builder. The old name
  stays, `#[deprecated(since = "0.16.2")]`, a function that forwards to the
  new one, so a crates.io consumer is not broken outright; release 0.17.0
  removes it. It is the one edge from the hands side up to the driver side,
  named in `module_layers_tests` by its file and its line, and it must go
  before slice three makes the hands a crate of their own, where the edge
  would be a cycle.
- `Bwrap`, `Mount` and the parameter object stay crate-private in slice
  one. Slice two promotes what `brokkr-drivers` reads, with a consumer.
- The exact-coverage gate's denominator moves with the code: the moved
  modules keep their tests, and every new function is tested where it is
  written.
