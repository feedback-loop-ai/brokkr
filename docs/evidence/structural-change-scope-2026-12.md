# Structural change scope, December 2026

For #437 and #330, the clearest savings are nine fewer handwritten driver
arms and 48 fewer methods visible to the HTTP listing helper. Changing a
queue method across backends still reaches three crates. Member retry now
has one decision path and still needs two persistence paths.

## Reproduce the comparison

Run from the repository root with Git, tar, Python 3 and the locked Cargo
dependencies cached for all targets. The default compares the published
v0.21.0 commit (`3b1f7053d637398f2cddb4a61c4d6452c2d5d2ae`) with `HEAD`.
A linear clone containing both snapshots suffices. To compare other
snapshots with the same source layout, supply either or both revisions.

```sh
python3 scripts/measure-structural-scope.py
python3 scripts/measure-structural-scope.py --baseline 3b1f7053d6 --target HEAD
python3 scripts/tests/test_measure_structural_scope.py
```

The [script](../../scripts/measure-structural-scope.py) prints the resolved
commits and archives the manifests, lockfile and crates for each in a
temporary directory under `.forge/`. It reports matched files and line
numbers, trait sizes, attempt fields, the offline Cargo dependency tree
check and the net change under `crates/`. The tables below compare v0.21.0
with the #437 tree. For later runs, pin `--target` to the published #437
commit to exclude subsequent changes.

Source counts use `crates/*/src/**/*.rs`. They skip directories named
`tests`, `benches`, `examples`, `test_support` or ending in `_tests`, and
files named `tests.rs`, `test_support.rs` or ending in `_tests.rs` or
`_test.rs`. This preserves production files such as `attestation.rs`.
A site is a matching line except for lines starting with `//` after
indentation. The searches include inline conditional code and omit
generated expansions. Counts in overlapping rows cannot be added.

## Register a built-in like Vibe (#1814–#1816)

| Review surface | Before | After |
| --- | --- | --- |
| Handwritten registration in `brokkr-drivers/src/drivers.rs` | 11 sites, 1 file, 1 crate | 2 sites, 1 file, 1 crate |
| Qualified `AdapterKind::Vibe` references | 13 sites, 9 files, 2 crates | 13 sites, 9 files, 2 crates |
| `rusqlite::` or `ureq::` in drivers and provider I/O | 29 lines in 2 driver files | 30 lines in 2 provider I/O files, zero in drivers |
| Those packages in the resolved driver tree | Both | Neither |

The old enum variant and nine forwarding arms became one row in
`drivers!`. The exhaustive `Driver::of` mapping remains because a public
kind selects a concrete implementation with its own launch plan (decision
0071, rulings 2, 5 and 10). The test-only harness uses one row and no public
kind. Its tests exercise the nine forwarded methods. A shipped driver also
needs protocol vocabulary and controls, plus driver-specific launch,
probe and transcript handling.

The baseline has eight driver files and one protocol file with qualified
references. The target has seven and two respectively. Only the baseline
includes a match in `brokkr-drivers/src/adapters.rs`. Only the target
includes the check in `brokkr-protocol/src/process/attempts.rs` that binds
the private Vibe stage to a live attempt before start.

Drivers declare the services needed during a turn. The CLI supplies
`OpenCodeSqlite` and `VibeOidc` in `verbs/setup.rs`. The provider crate
implements private database staging and host-side refresh so the CLI can
supply those effects without drivers depending on their libraries. The
line counts measure where the calls live. Cargo checks the entire tree.

## Evolve queue listing (#1809–#1813)

| Review surface | Before | After |
| --- | --- | --- |
| HTTP listing consumer in `server/dispatch.rs` | `entry` sees `CoordinationStore`, 53 methods | `list_queue` sees `QueueRead`, 5 methods |
| Consumer capabilities separate from the backend | 0 | 7 |
| Backend methods including defaults | 53 | 53 |
| `fn list_queue(&self)` declaration and implementations | 7 sites, 7 files, 3 crates | 7 sites, 7 files, 3 crates |
| Direct `.list_queue()` calls including forwarding | 7 sites, 6 files, 4 crates | 7 sites, 6 files, 4 crates |

Changing only the wire mapping stays in the HTTP server. Its outer
`entry` still takes the backend to route writes as well as reads.
`QueuePorts` lends reads (5 methods), writes (12), claims (3) and locks
(4). `CooldownPorts` lends cooldowns (8), probe holds (4) and provider
lifts (5). The two tables in `ports/capabilities.rs` also emit those 41
methods into the backend alongside 12 other methods. Sharing a backend
keeps store identity, pending writers and the route fence together.

Changing the reader signature still reaches the store declaration,
by-reference forwarding and three SQLite adapters, the HTTP client and
the PostgreSQL implementation. The call inventory also reaches CLI
inspection and queue commands, runtime dispatch and the HTTP server.
Consumer isolation is the gain here. A new durable operation still needs
backend semantics and wire review.

## Change attempt settlement or member retry (#1813, #1817, #1818)

| Runtime review surface | Before | After |
| --- | --- | --- |
| `start_dispatch` parameters excluding receiver, each tuple counted once | 6 | 4 |
| Fields in `AttemptPlan` / `AttemptState` | Types absent | 6 / 14 |
| Whole-attempt resets in the turn loop | 0 | 1 |
| Member retry reader functions | 2 | 1 |
| `ports_journal()` / `as_sqlite_mut()` in `operator/retry.rs` | 1 / 1 | 0 / 0 |
| Explicit `&mut Store` in that file, including the race hook | 2 | 0 |
| `append_member_retry` call and definition | Absent | 2 sites in 2 runtime files |

In `engine/dispatch.rs`, admission borrows the immutable plan and
provisioning consumes it. In `engine.rs`, the engine retains the journal
and replay across turns. It replaces the mutable attempt after trying to
settle contention, including on an error. This gives another temporary
field one lifetime owner. See [attempt ownership](runtime-attempt-state-1818.md).

Previously retry chose journal dispatch or SQLite disposition itself.
Now `engine/operator/retry.rs` evaluates carry and prepares the command
and disposition against the deciding head. `engine/journal.rs` selects
the backend. The store's `OwnedSqlitePorts::append_pair_if_head` commits
the pair and summary together. `Journal::append_envelopes_if_head` fences
the batch and applies projections for the port path. Persistence still
crosses from runtime to store because the backend must enforce the head
check with the write. These counts concern member retry only.

## Independent maintenance observations

The script counts paths in `git diff --name-only <baseline> <target> -- crates`,
including tests. For independent examples, count paths from each
published change's parent to that change in a full clone.

```sh
for rev in 84f05460b4 f0eed1b991 128d76efbc; do
  echo "$rev"
  git diff --name-only "$rev^" "$rev" -- crates | cut -d/ -f2 | sort | uniq -c
done
```

| Change | Files / crates | What crossed the boundary |
| --- | --- | --- |
| `84f05460b4` original Vibe addition | 62 / 5 | 46 driver, 9 protocol, 4 CLI, 2 runtime and 1 core file |
| `f0eed1b991` single queue listing during dispatch | 5 / 2 | 2 runtime and 3 HTTP store files |
| `128d76efbc` model advance after a Codex refusal | 51 / 4 | 28 runtime files including member retry, 21 driver, 1 protocol and 1 CLI file |
| v0.21.0 to the #437 tree | 525 / 12 | 171 runtime, 105 hands, 73 CLI, 71 driver and 105 files across eight other crates |

The last row includes all differences between the trees, including
independent work on main. It cannot isolate the cost of a single fix.
The registration count alone cannot predict the total cost of another
built-in. All measurements above come from source, Cargo or Git history.
The [quality ratchets](../../quality/README.md) track size, complexity,
clones and API snapshots separately and supply none of these numbers.

## Regression checks

```sh
cargo test --locked -p brokkr-store-http --lib listing_needs_only_queue_read
cargo test --locked -p brokkr-drivers --lib fake_harness
cargo test --locked -p brokkr-cli --test it -- layering::driver_dependency_tree_excludes_provider_io_libraries --exact
cargo test --locked -p brokkr-runtime --lib -- holds_only_reaper member_retry_loses_its_fence member_retry_rolls_back_the_pair retry_after_failed_spawn_starts_clean a_stop_that_takes_the_start_head_discards_the_armed_gate
```

These selections passed 1, 3, 1 and 5 tests respectively. The queue
fixture implements only `QueueRead` and checks row order. The reaper
fixture implements only `ProbeHolds` and checks the typed refusal. A
broader bound on either helper would prevent its fixture from compiling.

For decision 0071 ruling 9, I temporarily added `rusqlite.workspace = true`
and `ureq.workspace = true` to the normal dependencies of `brokkr-hands`,
ran `cargo metadata --offline --format-version 1` to update the lock and
reran the CLI selection. It compiled and failed with
`left: {"rusqlite", "ureq"}` and `right: {}`. Restoring the manifest and
lockfile made the same test pass.
