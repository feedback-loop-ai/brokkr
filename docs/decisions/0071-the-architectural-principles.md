# 0071 — The architectural principles: how Brokkr's code is shaped, which gate holds each rule, and which charter judges it

Status: accepted (operator ruled in chat, 2026-09-25; epic #330, issue #331). Ruling 4's ceilings were ruled final the same day, from #335's baseline.
Date: 2026-09-25

Built: partial (#330) — the gates stand; the code-health epic carries the debt they baseline
Amended by: 0134

## Context

Brokkr writes down its control-plane laws and enforces them: fail closed
(0001), a linear machine (0002), strict evaluation (0004), input
provenance (0007). It has never written down how its code is shaped.

These terms return no hits in `docs/house-rules.md`, `CONTRIBUTING.md`,
`ARCHITECTURE.md`, `docs/target-architecture.md` or
`docs/extension-model.md`: SOLID, DRY, YAGNI, single responsibility,
function size, complexity, CRAP, trait and enum. "Single responsibility"
appears once in the whole decision record, in passing (0041). The house's
most important design choice, closed enums and data instead of traits,
exists only as a measurement in #288: 81 enums against one production
trait. Its acceptance 6 asks for that choice to be "stated once,
deliberately".

So every implement, design and review seat builds and judges against its
model's own taste. The 2026-09-25 sweep (epic #330) measured what that
produced:

- **The architecture is sound.** The core is pure, the crates form a
  one-way graph, the journal replays byte for byte, and extension happens
  through enums and data.
- **The implementation carries concentrated debt:**
  - 64 production functions over 100 lines, including a 908-line command
    dispatcher;
  - about 1,140 `serde_json::Value` references carrying protocol
    vocabulary between crates as strings;
  - policy and agents copied rather than composed (fast's constitution
    in five copies);
  - adding a harness costs about twenty code edits across six crates;
  - 38% of documented claims are not what the code does.

None of this is a defect of one change. Each is what a shared standard
would have prevented, and there was none.

This decision states the principles once, as rules a seat can apply and
a reviewer can cite. Each names the gate that holds it, or the charter
that judges it where no deterministic gate can. A principle with neither
is a wish, and none is written here.

## Why configuration and closed enums, not inheritance

The principles below rest on one choice, so it is argued here once.

- **No fragile base class.** Rust has no implementation inheritance, so a
  subclass can never silently change what a parent does.
- **Closed sets are enums.** Brokkr's closed sets (phases, event types,
  verdicts, results, boundary words, harness kinds) are enums matched
  exhaustively. Adding a variant is a compile error at every site that
  must care, so the compiler writes the to-do list that inheritance hides.
- **Open sets are data.** Operators extend models, recipes, realms,
  agents and adapters, and those must be data. A run must replay byte for
  byte, and data can be hashed into the manifest, validated against a
  schema before anything runs, diffed in review, and pinned. A subclass
  can be none of those things.
- **The plugin boundary is a process, not an ABI.** A harness is reached
  over NDJSON on stdio. That boundary is language-neutral, isolates
  crashes, and can be boxed, whatever the harness is written in.

The choice has a price the sweep also measured. The benefit holds only
if the data is typed where it enters. Configuration that grows
conditional merges and overrides can turn into an interpreter nobody
designed; `merge_layer` at 388 lines and `assemble` at 626 are where
that began. Rulings 3 and 4 pay that price.

## Rulings

1. **Functional core, imperative shell.** `brokkr-core` and
   `brokkr-view` perform no I/O, clock reads, randomness, environment
   reads or process execution. Effects live in the crates above them and
   are journaled. A clock or an environment value reaches a pure
   function as an argument.

   *Violating it looks like:* nothing today. Purity holds, but only by
   review.

   **Enforcement binding:** #336. A per-crate `clippy.toml` with
   `disallowed-methods`/`types`/`macros` for core and view, plus a `git
   grep` backstop and a dev-dependency layering test. `cargo-deny` bans
   with `wrappers` encode the one-way crate graph.

2. **Closed sets are enums matched exhaustively; open sets are data; a
   trait is the exception and names its seam.** A `match` over a closed
   enum has no wildcard arm that decides behaviour. Anything an operator
   extends is schema-validated data, digested into the manifest. A trait
   is introduced only for a seam whose contract spans several operations
   that must stay consistent with one another, reached across a process
   or service boundary, and its doc comment names that seam. A test double
   alone does not make a seam: a single substitutable function is a
   closure seam (`*_with`, `*_in`), which is how the house inverts
   dependencies otherwise. The one production trait today,
   `ProducerTransport`, qualifies on those terms: it is the producer
   service's four calls plus the origin its audience check reads, over
   HTTP in production. It owes the doc comment that names its seam.

   *Violating it looks like:* `AdapterKind::supports()` answering
   `_ => ["resume"]`, so a new kind advertises resume nobody decided; and
   `is_gate_class` / `collect_unpinned` walking raw JSON beside the
   typed tree, so a new body form escapes decision 0031's refusal (#347,
   #349).

   **Enforcement binding:** judged by the reviewer and chief-architect
   charters (#333). The exhaustive-match half is checked by the compiler
   once wildcards are gone.

3. **Parse, don't validate: a value is typed where it enters.** Data
   from a wire, a file or a harness is parsed once into a type at the
   boundary. `serde_json::Value` is allowed only at that edge, and it is
   never threaded through logic, stored in state, or read back by a
   string key. A doubly-optional field, a string vocabulary or a
   `format!("{:?}")` in a digest is a missing type.

   *Violating it looks like:* `EventEnvelope.payload` read by
   `payload_str(event, "effect_id")`; seat input built with `json!` and
   re-read by key 56 times, with `format!("{aggregate:?}")` inside a
   digest (#345, #346); `Option<Option<String>>` for the engine's gate-head
   span, which becomes a `GateSpan` enum in the engine split (#288).

   **Enforcement binding:** #338's `cargo-public-api` snapshot holds the
   count of `serde_json::Value` in `brokkr-core`'s public API as a
   ratchet (11 today, never more). Judged by the reviewer charter.

4. **One responsibility per function, measured.** A function holds one
   level of abstraction. New and changed functions stay within the
   ceilings below. Today's offenders are a committed baseline that may
   only shrink. The operator ruled the ceilings final on 2026-09-25 from
   the baseline #335 recorded under `quality/`. They are:
   - 100 lines per function, as clippy counts them;
   - nesting depth 5, as clippy's `excessive_nesting` counts it (`impl`
     and `mod` levels included);
   - 7 parameters;
   - cyclomatic complexity 15, as `cargo-crap` counts it (at 100% coverage
     CRAP equals CC). The operator ruled the semantics on 2026-09-26: a
     function may reach the higher of 15 and its committed baseline. A
     new function stays within 15. An existing function within 15 may
     change freely up to 15. A function already over 15 may only shrink;
   - 800 lines per production file and 2,000 per test file, and a file
     already over its ceiling may not grow past its baseline;
   - no new clone in production code, test code or data, as `jscpd`
     finds them against the committed baselines; ruling 5's `jscpd`
     ratchet holds this one.

   Clippy's `cognitive_complexity` is not used; its own documentation
   says it does not measure what its name claims.

   *Violating it looks like:* `run_with` at 908 lines and
   `execute_sequence` at 424 (#288); `assemble` at 626 in the epic #330
   sweep, grown from the 508 that #288 recorded.

   **Enforcement binding:** #335 records the baseline. #337 enables the
   clippy lints, with today's offenders as `#[expect(…, reason)]` that
   `unfulfilled_lint_expectations` forces out as they are fixed. #338
   adds the `cargo-crap` and file-size ratchets.

5. **Don't repeat yourself, in code and in data.** A fact has one home.
   In code, a rule written twice (a vocabulary, a fence skeleton, a stderr
   drain) becomes one function or one table. In data, an agent is
   defined once and seats reference it (decision 0016). A recipe that
   differs from another by a model, a seat or a table entry is an overlay
   (`extends`, decision 0017), never a copy. The agent library does not
   yet accept `extends` (the loader in `agents/load.rs` refuses the key);
   #360 builds agent-level `extends` resolved by `resolve_agent`, which
   is then the form an agent's variation takes. Until #360 lands, a
   variation of an agent lives at the seat that hires it, overridden in
   such a recipe overlay. In neither case is it a second agent file that
   restates the first. A copy that must exist,
   such as a script whose bytes a bundle pins, is held to its source by a
   test.

   *Violating it looks like:* fast's 21-rule constitution in five copies,
   two of them byte-identical; fifteen `gpt-flash-*` agents restating
   their base offices, five of them silently dropping tools or hands; the
   verify seat script in six copies, all still carrying #287's bug
   (#359, #360).

   **Enforcement binding:** #338's `jscpd` ratchet, run separately over
   production code, tests and data, fails on a new clone. The recipe
   parity test from #359. Judged by the position-simplicity and reviewer
   charters.

6. **You aren't going to need it, and retirement is a promise.** No
   alias, agent, contract version, flag or `pub` item without a
   consumer. A deprecation names the release that removes it and keeps
   to it. Code for a host Brokkr does not support is not written
   (decision 0063).

   *Violating it looks like:* `legacy.rs` promised "one more release" in
   v0.5.0 and was still present in v0.11.0; `intake-sdd` is seated by no
   recipe (#355); 14 of 17 dsh aliases are hired by nothing (#360);
   Windows code grew six hours after 0063 was enacted (#356).

   **Enforcement binding:** #337's `unreachable_pub`; #338's
   `cargo-shear`; a test that every agent is seated or catalogued (#355);
   the PR-delta refusal of new `cfg(windows)` (#356).

7. **One derivation, many surfaces.** A fact shown on two surfaces is
   derived once in `brokkr-view` and only painted by the CLI, the TUI and
   the browser. This restates decision 0013 as a design rule. A
   control-plane admission never depends on a display crate.

   *Violating it looks like:* per-seat cost summed by the CLI and
   last-attempt in the view, until #376 was fixed; scoping implemented
   once in `render.rs` and differently in `ui.html`; supersede admission
   defined in `brokkr-view` and called by the engine (#351).

   **Enforcement binding:** judged by the reviewer charter. The #351
   test that the CLI and `ui.html` carry no predicate the view exports.

8. **Errors are types; text is for people.** Callers and tests branch on
   error variants, never on message substrings. A variant's `Display`
   keeps the operator-facing text, and one exact-text test per module
   pins it.

   *Violating it looks like:* 148 `Result<_, String>` signatures in
   `brokkr-protocol`, and about 700 `.contains("…")` assertions that let a
   mutant firing a different check survive (#353).

   **Enforcement binding:** judged by the reviewer charter; #289's
   mutation testing measures what remains.

9. **A test proves a behaviour, and is shown to bind.** Every new test
   asserts exact values or variants, never `is_err()` alone. Its author
   shows it binds: a compiling mutation that removes the behaviour makes
   it fail, and the failure is recorded. Shared fixtures are built once,
   with builders and one environment guard per test binary, never
   hand-restored process state.

   *Violating it looks like:* one panic poisoning `ADAPTER_ENV` and
   failing about seventy unrelated tests (#357, and red `main` on
   2026-09-25); "removal control" appears 77 times in change documents
   and in no rule.

   **Enforcement binding:** #289's `cargo-mutants` (report-only first,
   then no new survivors); #357's environment guard. The implementer
   charters require the removal control (#333).

10. **Patterns where they earn their place, in the house's forms.** A
    pattern named in a commit is visible in the code. These are the forms
    the house uses:
    - **Strategy over a closed enum:** a harness is one module behind
      `AdapterKind`. This is the target form; today all five kinds share
      one module, and #347 and #348 build the split.
    - **Command:** an enum variant plus a handler function; no
      `Box<dyn Command>`.
    - **Parameter Object:** it replaces a long parameter list or an
      `#[allow(clippy::too_many_arguments)]`.
    - **Builder:** for argv and mount tables whose order matters.
    - **Split Phase:** separates observing the world from deciding on it.

    A trait-object registry for a closed set is rejected, as is a
    pattern introduced for its name.

    *Violating it looks like:* a 908-line `run_with` in place of a
    command handler per `Cmd` variant (#288); 32
    `#[allow(clippy::too_many_arguments)]` where a parameter object
    belongs (#349); bubblewrap argv assembled by statement order in two
    modules instead of one builder (#348).

    **Enforcement binding:** judged by the chief-architect and reviewer
    charters (#333).

11. **Which principle is gated and which is judged.** Every ruling
    above is one of three kinds:
    - **Gated:** ruling 1 (#336).
    - **Gated in part, judged in the rest:** ruling 2 (the compiler holds
      exhaustive matches once wildcards are gone); 3 (#338's `Value`
      ratchet); 4 (the ceilings, #337 and #338; one level of abstraction
      is judged); 5 (#338's `jscpd` ratchet and #359's parity test); 6
      (#337, #338, #355 and #356; a deprecation keeping its named release
      is judged); 7 (#351's test); 9 (#289's `cargo-mutants` and #357's
      environment guard; the recorded removal control is judged).
    - **Judged:** rulings 8 and 10.

    Each gate's tool is pinned and each ratchet is a committed baseline
    that may only shrink (track B of #330 builds most of them). A
    judgment is advisory where a gate is authoritative: a finding a gate
    would have caught is the gate's verdict, not the reviewer's.

    **Enforcement binding:** the house rules carry the Rust-specific form
    of every ruling (#332). The office charters carry the portable form
    and one severity table for judges (#333). The recipe roles stop
    restating the house and reach the same text (#334).

## What this does not do

- It moves no code. Each violation it cites is already a story in epic
  #330, and each is judged against these rulings when it lands.
- It relaxes nothing. Decisions 0001 (no model repair of the control
  plane), 0003 (native Rust runtime), 0009 (Rust only), 0013 (one
  derivation, two surfaces), 0016 (the agent library), 0017 (composable
  recipes), 0029 (the fenced append), 0043 (the hands are one tool) and
  0063 (Linux and macOS) stand as the floor these principles are built
  on.
- It fixed the numbers only once they were measured. Ruling 4's ceilings
  were provisional until #335 recorded the baseline, and the operator
  ruled them final from it on 2026-09-25.

## Consequences

- A seat can cite a ruling number for a design finding the way it cites
  0001 for a fail-open one, and two runs of the same office judge the
  same change against the same text.
- #288's acceptance 6 ("the enum-over-traits bet is stated once,
  deliberately") is met by ruling 2 and the section before the rulings.
- The stories named in ruling 11's gated parts become the bindings of
  rulings 1, 3 to 7 and 9 (ruling 2's gated part is the compiler): the
  epic's enforcement stories (#335–#343), with
  #289, #351, #355, #356, #357 and #359. Every refactor story in the
  epic, including those, is judged against the rulings it touches when
  it lands.
- A future change that wants to break a ruling does so by a new decision
  that says so, not by a seat's taste.

## Addendum — 2026-09-28, proposed: a run start reaps a dead hands server's scratch tree

Status: proposed (for the operator to accept; #415). The rulings above
stand; this names a host effect ruling 1 places above the core, which
no decision has named.

A hands server, an exec box and doctor's probe each hold a session tree,
`brokkr-hands-<label>-<pid>-<uuid>` under the temporary directory, and
hold an exclusive lock on its `.owner.lock` for their whole life. A
session builds its tree under a name the reaper does not read, and
renames it into place only once the lock is held, so its tree is never
seen unlocked. A session that cannot take that lock refuses to exist,
and `hands serve` refuses to start with the lock's path and the errno on
stderr.

- **What is reaped, and when.** Every `run`, `resume` and `rerun`, before
  it drives, removes each tree whose name this code wrote, whose recorded
  pid is dead (the kernel answers no such process, or on Linux names it
  a zombie), and whose lock no process holds or which has no lock file.
  It says each removal on stderr, one line naming the tree.
- **Which trees are not protected, and until when.** A locked tree is
  never reaped while its lock is held, whatever its pid reads here. A
  tree with no lock file, left by a server from before #415, is reaped
  whenever its recorded pid reads dead here. That covers a live pre-#415
  server in a foreign pid namespace sharing the temporary directory,
  whose tree can be removed under it. The operator's ruling of
  2026-09-28 accepted that risk for a one-release transition: #415 ships
  in 0.12.0, and 0.13.0 ends the transition, after which a lockless tree
  is kept and said, never reaped.
- **What is kept and said.** A tree whose pid is alive, whose name is
  not one this code writes, or whose lock another process holds is kept
  in silence. A tree whose lock cannot be probed is kept, and the start
  says so in one line naming the tree and the reason: the lock file is
  not a regular file, or reading, opening or locking it failed. Nothing
  blocks: the lock is opened non-blocking and never through a symlink.
  A lock that cannot be read is no answer, and the tree stays.
- **Why it is not journaled.** The trees are host scratch, not run
  state: no fold reads them and no replay needs them. A journal event
  would move every run's event stream and the witness digests that pin
  it, for a fact that belongs to the host's temporary directory. The
  stderr lines are the record.

## Addendum — 2026-10-11, proposed: a dead tree's overlay work directories are unsealed before removal, and a removal that fails is said

Status: proposed (for the operator to accept; #620). The rulings above
and the 2026-09-28 addendum stand; this names one more host effect of
the same reap.

overlayfs makes each layer's `overlay/<n>/work/work` with no permission
bit for its owner, so neither the reaper nor a session's own removal
could list it, and an exec tree that had mounted an overlay could never
be removed: it stayed in the temporary directory for good.

- **What is changed, and where.** Removing a session's tree (the reap at
  a run's start, a session's Drop, and the termination handler) first
  gives the owner read, write and search on `overlay/`, each
  `overlay/<n>`, its `work` and that `work/work`, and on nothing else.
  The walk descends by descriptor, each opened without following a
  symlink from the one above, so it never follows a link and never
  leaves the tree. The reap applies it only to a tree the reaper may
  already remove: a name this code wrote, a dead pid, and a lock no
  process holds.
- **What is kept and said.** A tree the reap may remove but whose
  removal fails is kept, and the start says so in one line naming the
  tree and the error ("hands: kept <tree>: it cannot be removed:
  <error>"). Before, such a tree was neither removed nor said. The
  removed and lock-probe lines are unchanged.
- **Tests leave nothing behind.** A test that makes a session makes it
  under its own temporary directory, so the suite leaves no
  `brokkr-hands-test-*` in the host's.
