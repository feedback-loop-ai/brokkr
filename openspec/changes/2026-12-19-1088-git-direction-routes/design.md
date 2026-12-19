# Design — Git's routes to a repository's direction, closed as a class (#1088)

Status: proposed. Change: `2026-12-19-1088-git-direction-routes`. Refs #1088.
Phase: design of run `commission-1088b24-1088-git-s-ro-63882241`, at `0cb5395670`. That commit is round 19's code head `d089a694b3` plus the spec commits. No file under `crates/`, `docs/`, `quality/` or `.github/` changed between the two.

The proposal says why and what (D1 to D18, Q1 to Q74). The four deltas hold the behaviour. This document says how: the modules and types, the seams, what the build deliberately leaves out, and how the council's two positions were reconciled. It amends the proposal's D3, D5 to D10, D13, D14 and D16 and the four deltas in place, in the same commit, on evidence this visit measured (DD12, DD17). Each amendment names the question or the DD that makes it, and nothing here contradicts a record left standing.

## Context

**What the code is at `d089a694b3`.** These are the facts this design builds on, each read at `0cb5395670`.

- `hands/git/direction.rs` (327 code lines) and `direction/observe.rs` (532) hold the manifest and its walker.
  - `Observer` keeps one budget stack, `outer_budgets`, pushed and popped around each git directory (`observe.rs:152-166`).
  - `is_volatile_name` (`:593`) takes `is_dir`/`is_file` from `symlink_metadata`, so a symlinked `objects` is neither and gets walked. `child_scope` (`:295`) then falls through `_ => Plain`, which is round 19's Medium.
  - `TargetEntry::Regular` records a symlink target's inode, so an equal rewrite through a symlinked `config` parks.
  - `observe_git_dir` (`:531`) records nothing for a directory under a pinned root, and `observe_gitfile_target` (`:567`) records no route. That is round 19's hold.
- `hands/git/pins.rs` (665) holds `GitPinError`. Its `Refused { path, detail: String }` is a free-text refusal.
- `hands/git.rs` (472): `keep_inherited_env` (`:450`) keeps, of the `GIT_` variables, only the three location variables, and only under `ConfigScope::HostGlobal`. The engine's reads through `scrubbed_git_command` run `ConfigScope::Isolated`: an empty `HOME`, `GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`, and the 98 `-c` arguments of `SCRUBBED_GIT_CONFIG_ARGS`. Only `git_identity_command` keeps the host's global scope (`HostGlobal`). None of those arguments sets a route key except `core.hooksPath=/dev/null`.
- `hands/git/nested.rs` (245) holds a second `read_small_file`, which follows links, and `entry_io`.
- `hands/namespace/workspace/git_binds.rs` (398).
  - `bind_modules` → `bind_nested_git_dir` → `bind_git_dir_leaves` (`:230-268`) binds every module git directory's `config` read-only.
  - `MountRoots::scope_for` (`:41`) returns `Option`, which merges "shadowed" with "not shown".
  - `nested_git_mounts` asks Git (`nested_git_entries`) at every box build.
  - `workspace.rs:370` mounts `--tmpfs hooks` unconditionally.
- `brokkr-runtime/src/engine/heads.rs` (467).
  - `SpanPin` derives `Default = Unchecked`.
  - `arm_span_checkout` (`:408`) maps `ArmCheckoutError::Spawn` to `Unchecked` and `Refused` to `Refused(None)`.
  - `check_gate_span` (`:546`) reports a refusal only at the close, and `pin_error_evidence` (`:302`) encodes `Refused`, `PrimaryCommonDir` and `Io` as `Unreadable::End`.
- The carry panel span arms its own pin a second time, through `PanelSpan::open_under` (`carry/record.rs:146`). It is opened by `panel.rs:115` and `sequence.rs:504`, and a refused arm there only marks the reading refused.
- File budgets that bind the build (ruling 4; decision 0135):

  | File | Code lines | Ceiling |
  |---|---|---|
  | `engine/dispatch.rs` | 787 | 800 |
  | `engine/sequence.rs` | 764 | 800 |
  | `engine/worktree.rs` | 752 | 800 |
  | `hands/git/tests.rs` | 1,925 | 2,000 |
  | `namespace/workspace/tests.rs` | 1,748 | 2,000 |

**The council.** Two positions, both at `0cb5395670`: `.forge/design/positions/robustness.md` and `.forge/design/positions/simplicity.md`. DD1 reconciles them claim by claim.

**Carried items.** The run's last clarify visit (`76f2c788`, result `clear`) left three Lows and four Infos. The operator's ruling of 2026-12-19, "Carry open items into design", sends them here. They are Q68 to Q74 in the proposal, and DD17 answers each.

**Measured this visit.** Git 2.53.0, Linux, in a per-call scratch `/tmp` with an isolated `HOME`, `GIT_CONFIG_NOSYSTEM=1`, and the box's `GIT_CONFIG_PARAMETERS` unset. No Git command ran in this worktree. These are the proposal's items 57 to 61.

- **M1 (item 57).** Git reads the command scope in this order: the `GIT_CONFIG_COUNT` pairs, then `GIT_CONFIG_PARAMETERS`, then `-c`. `git config --show-origin --show-scope --get-all x.y` printed `count`, `params`, `dashc`.
  - `git -c core.fsmonitor=false status` ran no fsmonitor that `GIT_CONFIG_COUNT`, `GIT_CONFIG_PARAMETERS`, or a command-scope include of either set.
  - Without the `-c`, each of those ran it.
- **M2 (item 58).** In a superproject with an initialized submodule, `git submodule update` rewrote `.git/modules/lib/config` under a new inode.
  - With `config.lock` already present, or with the module git directory not writable, it failed with `fatal: could not set 'core.worktree' to '../../../lib'`, exit 128.
  - `git submodule update --init --recursive` failed the same way.
- **M3 (item 59).** The first `git worktree add` with relative paths rewrote `.git/config`: `repositoryformatversion` went from 0 to 1, and `[extensions] relativeWorktrees = true` was added.
  - This held for `-c worktree.useRelativePaths=true`, for `--relative-paths`, and for `git worktree repair --relative-paths` over an absolute worktree.
  - A second relative add, and an absolute add after the extension was set, left `.git/config` unchanged.
  - The administration directory's `gitdir` held `../../../../o/.git`, which resolves from the administration directory. The worktree's gitfile held `gitdir: ../r/.git/worktrees/o`.
- **M4 (item 60).**
  - With `~/.gitconfig` at mode 000 and setting `core.fsmonitor`, `git status` and `git config --list --show-origin` exited 0 and ran nothing. `git var GIT_CONFIG_GLOBAL` still named both locations. `lstat` answered a regular file, and `open` failed with `EACCES`.
  - With `~/.config/git` at mode 000 holding such a `config`, `git status` exited 0 with a warning about `ignore` and ran nothing, and `lstat` beneath it failed with `EACCES`. After `chmod 755`, `git status` ran the fsmonitor.
  - An include loop, `a.cfg` including `d/../a.cfg`, left `git status` at exit 0 while the include was inactive. Once it was active, every command failed with `exceeded maximum include depth (10)`, exit 128.
- **M5 (item 61).** In a main worktree, neither a `!` alias nor a commit's `post-commit` hook received `GIT_DIR`. The hook received `GIT_EXEC_PATH` and `GIT_INDEX_FILE`. In a linked worktree, both received `GIT_DIR`, and neither received `GIT_WORK_TREE` or `GIT_COMMON_DIR`.

## Goals / Non-Goals

**Goals:**

- Build the change's class with each load-bearing invariant carried by a type or a closed, exhaustively matched set (decision 0071 rulings 2, 3 and 8), not by a comment or a call order. Every round-18 and round-19 defect was a fact the spec stated correctly and the code kept by discipline.
- Keep the smallest structure that holds the invariants. The close check is the class's one closure at both boundaries. The arm is the one home of "this shape refuses" (ruling 5). The box claims only what its mounts deliver.
- Make the guarantees testable where only CI can run them: typed outcomes, closure seams (ruling 2), and one corpus that drives every instrument.
- Reach exact coverage of 100% by deleting what the types make unrepresentable, and by testing what remains (ruling 9).

**Non-Goals (design level; the proposal's Not changed stands):**

- No new trait and no new crate. `ProducerTransport` stays the only trait seam (ruling 2).
- No contract, schema, policy-table or fixture change. A refusal reaches the journal as an opaque `TreeEvidence` string, which is `pub(crate)` in `engine/heads/tree.rs` (`:379`). No contract names its keys.
- No change to `brokkr-core` or `brokkr-view` semantics (ruling 1). The core files on the coverage list get tests or lose unreachable code, nothing else.
- No nested-repository mount in the namespace box (DD12).
- No Brokkr parse of `GIT_CONFIG_PARAMETERS`. Git's own listing reads it (DD8).

## Decisions

### DD1 — The council reconciled, claim by claim

The two positions agree on the spec's three proposed readings (D2(c), D10, D11/Q54; see DD18). They differ on how much structure the class needs. Each claim is ruled on evidence. Nothing is averaged.

| Claim | Position | Ruling | Evidence and principle |
|---|---|---|---|
| I1: spelled and canonical paths as types, a closed base, a `Route` of components and resolution compared with `==` | robustness | **adopted** (DD2) | Round 19's hold was a route never recorded (`observe.rs:531-585`). Q65's reach is the canonical base. A type rules out both (rulings 3, 5). |
| Cut D8's base table: "Git spells the base" | simplicity | **rejected** | Brokkr lists a file by its canonical path (Q64) and resolves gitfiles, `commondir`, `gitdir` and alternates itself. No Git spelling exists to reuse there. The base is one function over a closed set of five files (DD2), not a table of rules. |
| Cut route component records | simplicity | **rejected** | The resolution alone closes the reach, but then a refusal names an unchanged gitfile and not the moved link, which defeats the standing rule's purpose (D1(b)). The census's class 1 counts every directory and symlink on a spelled path, and its binding mutation is defined on components (D14, Q51). The resolver walks the components anyway to resolve `..` as the kernel does, so recording them costs records, not code. |
| I2: every refusal path is a `CanonicalPath` | robustness | **adopted** (DD2, DD10) | The macOS failure at `git/tests.rs:2233` (`/var` against `/private/var`) cannot be written once the path type has one constructor. |
| I3: a closed refusal set with `ALL`, bound to the guide | robustness | **adopted, without the `remedy()` strings** (DD10) | The guide is the one home of a remedy (ruling 5). The code carries the number, and a doc-truth test binds the two. |
| I4: `SpanPin` with no `Default`, and an arm token for launch | robustness | **adopted** (DD11) | `SpanPin::Unchecked` is today's default, its no-step marker and its spawn-failure arm, all closing clean (`heads.rs:179-185`, `:252`, `:412`). That is a fail-open path. |
| I5: a pure data classifier with a symlink kind | robustness | **adopted** (DD4) | The round-19 regression came from `is_volatile_name(is_dir, is_file)` on a symlink (`observe.rs:249`, `:593`). Simplicity's "apply the name rule to a symlink" is the same fix. The classifier makes it a type. |
| I6: compare-before-Git as a typestate, and the order as a key | robustness | **adopted** (DD6) | At `d089a694b3`, `reobserve` ran both `ls-files` questions before `verify` compared anything. |
| I7: closed questions and outcomes; an unknown origin or version refuses | robustness | **adopted** (DD7) | A `strip_prefix("file:")` that skips other origins would drop a route kind from refusal 9 (fail-open; rated high). |
| I8: one table of Git's environment | robustness | **adopted** (DD8) | Today the scrub holds one list (`git.rs:450`). Refusal 7 would add a second, and D15 a third. |
| I9: the arm asks under an observed environment, never under the scrub; whether `-c` beats the command scope | robustness | **adopted, and measured** (DD8, M1) | Under `ConfigScope::Isolated` a command-scope include is missing from both the record and Git's report, so refusal 9 could not see it. M1 shows `-c` is read last and wins. A CI test asserts that order (DD15). |
| I10: a four-way `Shown` | robustness | **narrowed to one query** (DD12) | With nested pins cut, the box asks only whether any mount shows a path. That serves D10's two refusals. |
| I11: binds only from handles | robustness | **kept for the operated repository's leaves**, which U8k already opens beneath sealed handles (DD12) | No bind is derived from tree content any more. |
| I12: `Unreadable` and `rdev` | robustness | **adopted** (DD9) | M4: Git skips an unreadable global file, and reads it once it is readable. This answers Q69. |
| I13: canonical include keys; a depth cap of 10 | robustness | **keys adopted, cap rejected** (DD9) | M4: an inactive loop is no failure in Git, so a cap would refuse what Git runs. Canonical keys end the loop, and charging each listing to a budget bounds it. This answers Q70. |
| I14: typed budget owners | robustness | **adopted** (DD5) | The push/pop stack has an unreachable `None` arm on the coverage list (`observe.rs:161-166`). |
| I15: one `Layout` enum drives every instrument, and sweep mutations come from the manifest | robustness | **adopted** (DD15) | No instrument ran git-new-workdir with a real store in round 19. |
| I16: refusal 9 is pure over typed sets | robustness | **adopted** (DD10) | It is already D6/Q52. |
| Two Git questions per repository; refuse `includeIf.onbranch:` instead of listing files | simplicity | **rejected** | Git's repository listing answers only for the conditions that hold for a repository with a region. A `gitdir:` or `hasconfig:` include that holds only for a held repository, such as a deinit'ed module the operator re-initializes, and the keys inside any inactive file, would go unrecorded. The per-file listing (D6) is one rule for every condition. It costs one Git process per recorded regular configuration file. |
| Refusal 7: refuse a location inside the checkout | simplicity | **rejected** | The general rule records such a location, present or absent (class scenario "A system location the environment moves"), so a refusal would park a layout the rules hold (D2). |
| Cut refusal 9 | simplicity | **rejected** | With per-file listing, Brokkr computes includes, hooks and template directories, global locations and alternates itself. Refusal 9 measures that computation against Git on the operator's own layout at every arm. Without it, a resolver defect outside the corpus arms unrecorded: a fail-open path. |
| Cut the global-location model and template recording | simplicity | **rejected** | Under the container boundary a seat writes the container user's files (decision 0142; Q1, Q58). The position's own fallback concedes recording the documented paths. `git var` is refusal 9's check of them. |
| Cut the sweep | simplicity | **rejected** | The census traces paths on Linux only. The sweep is the one instrument that shows each change that moves Git's direction refuses, macOS included, which the framing's test plan names. Its mutations are derived from the manifest (DD15), so it adds no hand list. |
| Reuse `wait_bounded_group` for the deadline | simplicity | **rejected as is; its drain helpers reused** (DD7) | It renders output to display text with a cut marker (`call.rs:172`), which cannot carry `-z` paths. Its group kill assumes a group leader, and it is unknown to the attempt tracker. `process::Launched` is the house's home for "a process run to its exit or a deadline outside the driver protocol" (`launched.rs:1-4`). |
| Cut the box's nested-repository pins (0165 ruling 2, 0166) | simplicity | **adopted, on new evidence** (DD12) | M2: `git submodule update` rewrites each module's `config` and exits 128 when it cannot. The box binds that `config` read-only (`git_binds.rs:230-268`), and rename(2) onto a mountpoint fails, the same reading D7 rests on for `.git/config`. So the spec's pin table broke its own boxed ordinary work (the measurement delta's `git submodule update` "inside the box … for every layout the box builds"). The close holds every nested route at both boundaries. The container boundary never had the pins. |
| Cut the box's re-walk refusals (1, 2, 3, 5, 6 at build; Q59) | simplicity | **adopted** (DD12) | A later call's box over a shape an earlier call made gives the seat only its own direction. The operator's and the engine's Git run after the close, which refuses the shape (D12). The arm and the close are the one home of a refusal (ruling 5). The cut also removes Git, and a 120-second deadline, from every boxed call's build. |
| Cut D10's store and alternates refusals | simplicity | **rejected** (DD12) | A typed refusal has a consumer: the operator's remedy, a declared read-only bind or `git repack -a -d`. Its cost is one query over the box's own mount table and the shared resolver. Letting Git fail gives `fatal: bad object HEAD` with no path (item 56). |

Simplicity's risks 1 to 5 and 7 do not arise, since their cuts are rejected. Its risk 6, a seat that rewrites a nested module's `config` mid-span, is accepted with DD12, because the close refuses it at both boundaries before any engine read.

### DD2 — Paths and routes: one module, `git/route.rs`

**Types.**

- **`CanonicalPath`.** Its one constructor is `CanonicalPath::of(&Path) -> Result<_, RouteError>`, which implements D8's forms:
  - an existing object's resolved path;
  - a symlink's canonical parent joined with its name;
  - for an absent path, the deepest existing ancestor joined with the first missing component;
  - for a path beneath a directory without search permission (DD9), the deepest searchable ancestor joined with the next component.

  Every refusal and record key holds one, and tests build expected values through the same constructor (I2).
- **`SpelledPath`.** The path as Git spelled it to read a file. It is made only where a spelling arises: a walk entry, a gitfile target, a configuration value joined to its base, or a computed global location. It has no conversion from `CanonicalPath`, so taking a target's directory as a base needs a deliberate, visible conversion that review sees (Q65).
- **`NextStepFile`.** A closed set of the files whose bytes name the next step: `Gitfile`, `Commondir`, `AdminGitdir` (new, Q68), `Include` and `Alternates`. Its `fn base(self, read_by: &SpelledPath) -> SpelledPath` matches exhaustively:
  - the directory holding the file, for the first four;
  - the object directory that holds `info/`, for `Alternates`.

  So D8's base list is one function, and the mutation that resolves from the target's place has one place to land (D14).
- **`Route`.** `Route { spelled: SpelledPath, steps: Vec<Step>, resolution: Resolution }`.
  - `Step` is `Dir { at, dev, ino }`, `Link { at, bytes }`, `Missing { at }` or `Unreadable { at }`.
  - `Resolution` is the reached object's `CanonicalPath` with its identity by type (DD3).

  The close compares two `Route`s with `==`, and no second comparison exists.

**The resolver.** One function, `resolve(&SpelledPath) -> Result<Route, RouteError>`, walks component by component as the kernel does. It follows each symlink where it stands, and resolves `..` against the directory reached.

- It bounds symlink hops at 40, Linux's `MAXSYMLINKS`.
- A loop at a nested `.git` entry is refusal 1. A loop elsewhere is a typed I/O refusal (`ELOOP`).
- The pins, the manifest, the arm's refusals and the box's D10 check all call it (ruling 5, D17).

**The one gitfile parser.** It moves here from `snapshot.rs` (`parse_gitfile_target`), and so do the one small-file reader and the one I/O-error constructor.

- The small-file reader reads by the resolved canonical path with `O_NOFOLLOW | O_NONBLOCK`, so it reads no symlink the record does not hold, and never blocks on a FIFO.
- `nested.rs`'s link-following `read_small_file` and `entry_io` go. So do the three gitfile parses (`resolve_nested_git`, `observe_gitfile_target`, `is_back_pointing_worktree`).

**Principle.** Rulings 3 and 5. The invariant is carried by the types.

### DD3 — Identity by type, and what a symlink names

`Record` holds one of these:

- `Present`: a directory inside walked content, by presence;
- `Identified { dev, ino }`: a git or common directory, a route directory, or a resolution that is a directory;
- `Regular { digest, executable }`;
- `Symlink { link }`;
- `Special { format, rdev }`;
- `Absent`;
- `Unreadable`.

`TargetEntry` goes. What a symlink names is recorded in its own right: on a route, as its next `Step`; elsewhere, at its target's `CanonicalPath`. So an equal rewrite through a symlinked `config` compares equal (D1(c)). `rdev` costs one field and makes a device node's identity complete (I12).

Only the configuration-location recorder (DD9) makes `Unreadable`. Inside a git directory, an unreadable file stays a typed I/O refusal, because a mode-0111 hook binary is executable but not readable, and recording it as `Unreadable` would let a swap of it go unseen.

### DD4 — Data by name and kind: `direction/data.rs`

`classify(scope: Scope, name: &OsStr, kind: FileKind) -> Classified` is pure and exhaustive, with no deciding wildcard (ruling 2).

- `FileKind` is `Dir`, `File`, `Symlink` or `Special`.
- `Classified` is one of:
  - `Data(DataName)`, skipped;
  - `DataLink(DataName)`: recorded by its link and, for a directory target, the target's identity, and never walked. `DataLink(Objects)` also records the target's `info/alternates` (Q55);
  - `Record`;
  - `Descend(Scope)`.
- `Scope` gains no `Plain` fallback. `info/`, `lfs/`, `hooks/`, `modules/`, `worktrees/` and "whole" are its variants, and `child_scope`'s `_ => Plain` goes.

A table test enumerates the close-check delta's data list against `DataName` in both directions, and holds the module's doc comment to the same table. The comment in `direction.rs:1-41`, which restates the list a third time, goes.

### DD5 — Budgets have typed owners: `direction/budget.rs`

`BudgetOwner` is one of:

- `GitDir(CanonicalPath)`;
- `HooksOrTemplate(CanonicalPath)`;
- `Repository(CanonicalPath)`;
- `SharedConfig`.

Every record is charged to exactly one owner when it is created, by one function, `owner_of`. Refusal 11 names the path that overflowed, in the owner's existing variants: `DirectionManifestTooLarge`, `DirectionManifestBytesTooLarge` and `DirectionEntryTooLarge`.

- An alternates file behind a symlinked `objects` is charged to the git directory holding the link (Q55).
- Each include listing (DD9) costs one entry of its owner's budget, so the number of Git processes is bounded too (Q70).

The `outer_budgets` stack and its unreachable `None` arm go.

### DD6 — The close: a key type and a typestate, `direction/close.rs`

**The key.** Records live in a `BTreeMap<CompareKey, Record>`. `CompareKey` derives `Ord` as `(Phase, RepositoryOrder, RecordClass, CanonicalPath)`, which encodes D8's steps 1 to 4:

- `Phase` is `Repository`, `Shared`, `AdditionWithoutGit` or `ScopeLink`;
- `RepositoryOrder` puts the operated repository first, then the others by canonical path;
- `RecordClass` is `Entry < Component < Resolution < Content`.

So "the first change named" is the map's iteration order, not the code's. An object two places reach is stored once, under its least key.

**The typestate.** `compare_without_git(&Manifest, now: &Observed) -> Result<ComparedClean, GitPinError>`. `ComparedClean` is a zero-sized token with a private constructor.

- The index hold and the two data questions at close take `&ComparedClean`, so they cannot run before the comparison (D6, Q60).
- Steps 5 to 7 run after, in that order.

**Ordinary work** is judged while comparing:

- the equal rewrite is identity by type (DD3);
- a gitlink object-id change is allowed at an unchanged nested entry, and `verify_gitlinks` keeps only the keys it reads (D17);
- a new back-pointing administration directory is allowed, its `gitdir` resolved from the administration directory (`NextStepFile::AdminGitdir`, Q68);
- so is the prune of a stale one.

### DD7 — Git questions: `git/ask.rs`, with typed answers in `git/answers.rs`

**Questions.** `Question` is a closed enum:

- `RouteDirs`, `HooksPath`, `ConfigList`, `ConfigFile(CanonicalPath)`, `CountObjects`, `WorktreeList`, `Version` and `VarGlobal`;
- `IndexStage` and `Ignored`, the two data questions.

Each question builds its own argv through one builder (ruling 10), under the observed environment (DD8) and with the program-running pins of decision 0164 ruling 4, except `core.hooksPath`.

**Outcomes.** `Outcome<T>` is `Answered(T)`, `Failed { status: ExitStatusKind, first_line: String }`, `Deadline` or `NotStarted(io::ErrorKind)`.

- `fn answers(&self, status, stdout) -> bool` is a property of `Question`. Only `VarGlobal` admits exit 1 with empty standard output (Q48).
- Every outcome but `Answered` is refusal 10, and the first line is display text only (ruling 8).

**Typed parses at the edge** (ruling 3), each over `-z` output:

- `ConfigListing` holds entries of `(Scope, ConfigOrigin, key, raw value)`. `ConfigOrigin` is `File(SpelledPath)` or `CommandLine`. Any other origin that `--show-origin` prints, such as `blob:` or `standard input:`, is an answer shape the arm does not know, and is refusal 10.
- `GitVersion` is `(major, minor)`. A version Git prints that does not parse is refusal 10, never read as "older".
- The other answers are `CountObjects.alternates`, `WorktreeList` (porcelain `-z`) and `RouteDirs`.

**The seam.** `ask_with(launch: &dyn Fn(&Invocation, Deadline) -> Outcome<RawAnswer>)` is a single substitutable function, so it is a closure seam (ruling 2), not a trait.

- Production passes `launch_question`.
- Tests pass a shorter deadline, or a `GitVersion` below 2.42.
- One test pins `GIT_QUESTION_DEADLINE = 120 s`.

**The deadline launch.** `launch_question` spawns through `brokkr_protocol::process::Launched`, which leads a session of its own and is known to the attempt tracker, so an engine crash mid-question leaves no unregistered tree. It polls `exited()` until the deadline, and ends the tree through `Launched::end()`. Standard output and standard error drain as bytes through `hands/call.rs`'s `drain_bounded` and `recv_before`, made shareable. The bubblewrap path keeps its own rendering on top of the same helpers (ruling 5). No second bounded-wait implementation exists.

**Where Git runs.** The arm asks all of these. The close asks only the two data questions. The box asks nothing (DD12).

### DD8 — Git's environment: `git/env.rs`

**One table.** `classify_env(name: &OsStr) -> GitEnvVar` returns `Location(LocationVar)`, `CommandScope(CommandScopeVar)`, `Direction(DirectionVar)`, `NotGit` or `OtherGit`.

- The six `DirectionVar`s are Q63's.
- `keep_inherited_env` and refusal 7 both match this enum exhaustively. The scrub keeps nothing it does not classify, and refusal 7 refuses each `Direction`.
- The D15 check is a committed test table of the 234 `GIT_` names with their classes, held against `classify_env` row by row.
- A Linux CI test extracts the `GIT_[A-Z0-9_]+` names from the host Git's exec-path programs, and fails on a name the table lacks, so Git's next variable fails visibly instead of falling through.

**Three environment types, with no conversion between them:**

- **`InheritedEnv`.** The process environment Brokkr runs under. The engine captures it once at its edge (`TreeReads::Git` carries it), and a test supplies it. Refusal 7 is judged on it, before anything is reduced, which answers Q72.
- **`ObservedEnv`.** What the operator's plain Git sees: every non-`GIT_` variable, the location variables and the command scope. It is made only by `ObservedEnv::judge(&InheritedEnv) -> Result<ObservedEnv, ArmRefusal>`, so the arm's questions cannot run under an environment refusal 7 has not judged.
- **`EngineReadEnv`.** Today's `ConfigScope::Isolated` scrub, for every engine read (decision 0164 ruling 4). It is unchanged.

**The arm's pins.** They hold no route key. A table test asserts that none of `include.path`, `includeIf.*`, `core.hooksPath`, `core.worktree` or `init.templateDir` is among them. So every `command line:` route key in the arm's listing is the environment's command scope, read by Git's own parser. Brokkr never parses `GIT_CONFIG_PARAMETERS`.

- Refusal 8's command-scope form names `GIT_CONFIG_KEY_<n>` where a pair carries the key, found by exact match against `ObservedEnv`'s pairs, and otherwise `GIT_CONFIG_PARAMETERS`.
- M1 shows the arm's `-c core.fsmonitor=false` wins over a command-scope `core.fsmonitor` in either variable, and over a command-scope include. A behaviour test asserts that order on every CI host (DD15), so the arm never runs a configured program.

**Git as data.** The Git program is a field of the supplied environment (`GitEnvironment { inherited, program }`), not a process-wide setting. So refusal 10's "not started" is tested through `Engine::drive` with a program that does not exist, and no test mutates the process environment (ruling 9).

### DD9 — Configuration records: `git/config_record.rs`

**Locations.** `ConfigLocation` is `Regular { digest }`, `Absent`, `Directory { dev, ino }`, `Fifo`, `Socket`, `CharDevice { rdev }` or `Unreadable`.

- `fn listable(&self) -> bool` is true for `Regular` alone (Q64).
- `Unreadable` is a location whose `lstat` or `open` fails with `EACCES`. It is recorded at its `CanonicalPath`, and asked nothing (Q69, M4).
- A location of any other errno is a typed I/O refusal.
- At close, any other kind at that path refuses. A location that became readable is a change, which is what M4's `chmod 755` brings about.

**Global and system locations** are computed from `ObservedEnv` by D5's rules (Q38, Q48), and checked by `VarGlobal` on Git 2.42 or later.

**Discovery.** It starts from the files `ConfigListing` names. For each `listable` file, by canonical path, `ConfigFile` gives that file's raw keys. Then:

- include keys of any condition resolve through `NextStepFile::Include`, from the spelled path of the including file (Q65);
- `core.hooksPath` values give hooks directories, by D5's forms;
- `init.templateDir` of the shared scopes gives template directories.

Refusal 8's forms are decided from the raw values, as typed parses.

**Loops.** The visited set holds pairs of `(CanonicalPath of the file, CanonicalPath of the kernel-resolved base directory)`, a finite set, so a loop like M4's ends. Each new pair's listing is charged to its owner's budget (DD5), and a flood refuses with refusal 11. There is no depth cap (Q70).

### DD10 — Refusals: `git/refusal.rs`

**`ArmRefusal`.** One variant per refusal 1 to 10, each with typed fields:

- a `CanonicalPath`;
- for refusal 5, a `MainWorktree` cause;
- for refusal 7, an `EnvVar` and its value;
- for refusal 10, a `Question` with its `Outcome`.

`ArmRefusalKind` is fieldless, with `const ALL`, and `fn number(&self) -> u8` matches exhaustively.

**Decision 0164's refusals.** They become typed variants beside it: `PrimaryCommonDir`, `WorktreeConfigEnabled` and `UnresolvableEntry`, which replaces both `Refused { detail }` uses in `pins.rs` and the `UnusableGitFile` arm.

**Refusal 11** keeps its three existing `GitPinError` variants (DD5).

**`GitPinError`.**

- It gains `Arm(ArmRefusal)`.
- It loses `Refused { path, detail: String }`, so no free-text refusal remains (rulings 3, 8).
- Every path field becomes `CanonicalPath`.

**Refusal 9** is `decide_reported(&Destinations, &GitReport) -> Result<(), ArmRefusal>`. Both arguments are sets of `CanonicalPath` tagged with a closed `DestinationKind`, matched exhaustively. It is pure (ruling 10) and does no I/O (Q52).

**The guide.** A doc-truth test holds the guide's refused-shapes table to `ArmRefusalKind::ALL`, number for number. So a refusal cannot land without its guide row, nor a row outlive its variant (ruling 5). The remedy text lives in the guide alone.

**Order at arm.** The arm stops at the first refusal it meets, in this order:

1. refusal 7, before any Git;
2. decision 0164's;
3. 10 and 11, as met while observing;
4. then, decided after observation by canonical path: 1, 2, 3, 6, 4, 5 and 8;
5. 9 last, since it needs the whole record.

Refusal 6 is decided after the walk, against the final scope, so the walk's order cannot change it (Q28).

### DD11 — The engine: a refused arm launches nothing, by type

**`SpanPin`.** It no longer derives `Default`: `enum SpanPin { Pinned(Box<PinnedCheckout>), Unchecked(NoRepository), Refused(RefusedArm) }`.

- `NoRepository` is `DirectoryAbsent` or `NoGitEntryInAncestors`, decided without Git (D3, Q49).
- `RefusedArm` carries the typed `GitPinError` and its evidence. `Refused(None)` and `ArmCheckoutError::{Spawn, Refused}` go, and with them the `NotFound` → `Spawn` mapping in `resolve_pinned` (`worktree.rs:216-222`).
- The step slot is `Option<SpanPin>`, so "no step armed" is `None`, not a fake `Unchecked`.

**The arm token.** `begin_effect_span` and `begin_step_span` return `Result<ArmedSpan, RefusedArm>`.

- `ArmedSpan` is a zero-sized proof with a private constructor in `heads.rs`. Only `Pinned` or `Unchecked(NoRepository)` produce it.
- The functions that launch a seat body take it by value. For an effect that is `provisioned_body`; for a step, the step-body dispatch in `sequence.rs`.
- So a launch path that skips the arm does not compile.
- On `Err`, the caller parks through one function in `heads.rs`, `park_refused_arm`. It uses `Park::ruled`, before the attempt's start is journaled wherever the arm precedes it, with the refusal's typed evidence.

**The panel span.** `PanelSpan::open_under` stops arming a second pin. It takes the active span's `PinnedCheckout`, so the carry reading routes through the one arm (ruling 5), and `arm_pinned_checkout_result` goes. That removes the only other arm path, and its coverage items (`carry/record.rs:149-152`).

**Evidence.** `TreeEvidence` gains `ArmRefused { arm_refused: String, refusal: u8 }`, and `pin_error_evidence` matches every `GitPinError` variant without a wildcard.

**File budgets.** `arm_observation` moves from `dispatch.rs` (787 lines) to `heads.rs`, where span logic lives, so the park adds at most a call in `dispatch.rs` and `sequence.rs`.

### DD12 — The box claims what its mounts deliver: the operated repository alone

**Kept from decisions 0164 and 0165, unchanged:**

- the operated `.git` entry as a mountpoint: a directory self-bound read-write, a gitfile read-only, and the git and common directories it names inside the worktree self-bound;
- the read-only leaves `config`, `config.worktree`, `commondir`, `gitdir`, `info/` and `worktrees/*/{commondir,config.worktree,gitdir}`, each opened beneath its sealed source's handle (U8k);
- U8k's refusal of a leaf that is a symlink;
- the private store's mounts (decision 0138).

**Fixed:** `--tmpfs hooks` only where `hooks` is a real directory, observed with no symlink on its path. There is no mount where `hooks` is absent or a symlink (D9; `workspace.rs:370`).

**Cut, adopting simplicity §4 on M2's evidence.** Every nested-repository mount goes:

- `bind_modules`, `bind_nested_git_dir`'s nested use and `bind_nested_entry`;
- `nested_git_mounts`, `discover_nested_git` and `MountRoots`;
- `GitArmRefusal::NestedGitOutsideWorktree`;
- the build's re-walk refusals 1, 2, 3, 5 and 6, and every Git question at build.

Why:

- **No reach.** The close records every nested route and refuses any change at both boundaries before any engine read (D12). The container boundary never had these pins.
- **They broke ordinary work.** The module `config` pin turns boxed `git submodule update` into `fatal: could not set 'core.worktree'` (M2). The spec required that command to close clean in the box.
- **They were the source of round 19's findings.** Three of the four box findings came from them (adversarial 3, correctness 2 and 3).
- **A second home.** The re-walk re-decided, at every call, what the arm and the close already decide (ruling 5), at the cost of a walk, Git and a 120-second deadline per boxed call.
- **The tree no longer steers a mount.** With them gone, every mount of this class comes from the sealed reach, so no seat-made symlink or entry can steer one.

**Kept from D10, the two store refusals:**

- an operated `objects` or `refs` that is a symlink no mount shows;
- an alternates file of the operated store that names, recursively, an existing object directory no mount shows.

They are decided by `Namespace::shows(&self, host: &CanonicalPath) -> bool`, one query over the binds the `Namespace` already records (`namespace.rs:115-246`), run once the plan is final, and by DD2's resolver. They become typed `GitArmRefusal::StoreNotShown` and `AlternateNotShown`, each naming the canonical path.

**Amendments this makes, in place, in the same commit:**

- D9 is restated;
- Q59 and Q35's box half, and the box half of Q2's FIFO scenario, are superseded;
- the box delta drops its pin table for nested repositories, its "refuses what the arm refuses" and "treat the same routes" requirements, and their scenarios, and states that no mount of this class comes from the tree;
- the measurement delta's in-box list follows;
- D16 amends decision 0165 ruling 2 to remove the nested binds;
- the guide's box notes follow.

### DD13 — The walk by region: `direction/walk.rs`

**Regions.** Each region asks its own repository the two data questions (D4), after holding its index to a regular file or absent. It then iterates directories through `snapshot.rs`'s `walk_workspace`, with a skip closure built from that region's answers. A directory Git ignores, and that holds no tracked path, is skipped. No symlink is followed, and a `.git` entry stops the region and opens the nested one.

**Refusals and the scope.**

- Refusals 2, 3 and 6 are observed during the walk and decided after it (DD10).
- The scope is a `BTreeSet<CanonicalPath>`.

**Errors.** `walk_workspace`'s `SnapshotError` maps variant by variant to its own typed refusal, with no wildcard (D17; `snapshot.rs:530-543`).

**Repository walks.** `Observer` is built once, by the manifest's one constructor (D17), and walks every git and common directory in scope through `classify` (DD4) and `owner_of` (DD5).

### DD14 — The two data questions, and one gitlink parser: `git/index.rs`

`nested.rs` becomes `index.rs`. It holds `IndexStage`'s parse, the one parser of `160000` gitlinks, which is public to `brokkr-runtime` so `worktree.rs:268`'s copy goes (D17), and the ignored listing asked without `--no-empty-directory`.

### DD15 — Measurement: one corpus enum drives every instrument

**The corpus.**

- `enum Layout`, with `const ALL`, lives in `git/tests/corpus/`, split by responsibility:
  - `ordinary.rs`, for the floor and the shapes beyond it;
  - `routes.rs`, for the route kinds;
  - `refused.rs`, for one layout per refusal.

  `git/tests.rs` declares the modules and does not grow past its ceiling.
- Every builder takes a `GitEnvironment` with its own `HOME`, and never the runner's (ruling 9).
- `fn expect(layout, boundary) -> Expect` is exhaustive, so adding a layout fails to compile until each instrument decides it. `Expect` is `Arms`, `RefusedAtArm(ArmRefusalKind)` or `BoxRefused(BoxRefusal)`.
- A test asserts that every `ArmRefusalKind` but refusal 9 has a layout naming it.

**Corpus additions this visit:**

- a relative-paths linked worktree, and its first add's cost (Q68);
- `GIT_CONFIG_SYSTEM=/dev/null` (Q71);
- an unreadable `~/.gitconfig` and an unsearchable `~/.config/git` (Q69);
- the include loop (Q70).

**The census** (`git/tests/census.rs`, Linux; a missing `strace` fails it in CI) runs every `Expect::Arms` layout.

**The sweep** (`git/tests/sweep.rs`, Linux and macOS).

- Its mutations come from the armed manifest's records: re-point each `Symlink`, replace each `Identified` or `Regular`, append to each `Regular`, and create each `Absent` and `Unreadable` location. They also come from D14's fixed creation list.
- So a record kind added later is swept without a hand list.
- If its duration on CI passes 12 minutes on a host, it moves to a CI job of its own, as the change already allows (`.github/workflows/ci.yml`).

**Behaviour assertions** (`git/tests/git_behaviour.rs`) add M1's command-scope order and M2 to M5 to the measurement delta's list.

**Ordinary work** runs through the pins (`git/tests/ordinary.rs`), through `Engine::drive` (`brokkr-runtime/src/engine/direction_tests.rs`, new), and in the box on Linux CI (`namespace/workspace/direction_box_tests.rs`, new). Boxed `git submodule update` is now among them (DD12).

**Refusals.** Each refusal has a pins test and an `Engine::drive` test that asserts no marker, in `git/tests/refusals.rs` and `engine/arm_refusal_tests.rs`. Refusal 9 is tested through `decide_reported`.

**Binding** (ruling 9). Every new test records the compiling mutation that removes its behaviour, and the failure it caused, in the change's evidence. Where only CI can run the test, its failure is recorded as pending until a run id exists.

### DD16 — Exact coverage: delete by type, then test

Each of the 390 items is removed or covered. The gate is never lowered.

**Removed with the code DD11 to DD13 delete:**

- `git_binds.rs`'s nested part, `MountRoots` among it. The parent-chain helper's uncovered arms (`:81-92`) are covered by the operated repository's tests, or go with the nested callers;
- `carry/record.rs:149-152`;
- `worktree.rs:216-220`;
- the `snapshot.rs:531-543` wildcard;
- `observe.rs`'s `TargetEntry` and race-only arms, and `end_git_dir`'s `None`;
- `pins.rs`'s `Refused` paths.

**Made unrepresentable** by `BudgetOwner`, `Scope` without a fallback, and `SpanPin` without `Default`.

**What remains, in `brokkr-core`, `brokkr-cli` and the rest of `brokkr-runtime`,** gets a test that asserts an exact value or variant, or loses code that cannot be reached. A guard kept for a state the types cannot rule out carries a removal-control test named in its comment (ruling 9). Exact coverage runs in CI only, and the evidence records it pending until its run id exists.

### DD17 — The carried clarify items, Q68 to Q74

| Q | Finding | Rated | Disposition |
|---|---|---|---|
| Q68 | relative-worktree-paths-unruled | Low | **Base:** a linked-worktree administration directory's `gitdir` resolves from the administration directory, where a symlink stands (`NextStepFile::AdminGitdir`; D8's list gains it; M3). **Cost, not an allowance:** the first relative add rewrites `.git/config` with `extensions.relativeWorktrees` (M3), and the close refuses, naming it. Allowing that one rewrite would judge content, a rule for one shape (D7(refused)). The guide's remedy is to run one relative add, or `git worktree repair --relative-paths`, before the run; after that, no add rewrites `config` (M3). The corpus adds the layout. |
| Q69 | config-location-unreadable-unruled | Low | `ConfigLocation::Unreadable`, recorded at its canonical form, asked nothing, and compared by kind (DD9, M4). Git skips an unreadable global file and fails on an active unreadable include (item 54), so the route questions decide that case with refusal 10. Scenarios are added in the close-check delta. |
| Q70 | include-loop-dedup-base-unstated | Low | Pairs are keyed on canonical paths, and each listing is charged to a budget. There is no depth cap (DD9, M4). Scenario added. |
| Q71 | dev-null-system-location-corpus-gap | Info | `GIT_CONFIG_SYSTEM=/dev/null` joins the corpus and the ordinary work. |
| Q72 | refusal-7-trigger-set-excludes-the-six | Info | Refusal 7 is judged on the inherited process environment, before it is reduced (DD8). The class and close-check deltas say so. |
| Q73 | git-exports-git-dir-in-linked-worktree | Info | Item 53 and D5 are restated with M5: in a linked worktree, Git exports `GIT_DIR` to a `!` alias and to a commit's hook. So Brokkr started from either there refuses by refusal 7. The guide names the cost, and its remedy: start Brokkr directly, or unset `GIT_DIR` in that alias or hook. |
| Q74 | route-table-global-row-omits-type | Info | The route table's row reads "digest, or absent, or its type". |

### DD18 — The three readings recorded `proposed`, judged

- **D2(c), refusal by predicate.** Kept. It is sound only together with three closed sets: `ArmRefusalKind::ALL`, a refused unknown answer shape (DD7), and refusal 9's exhaustive `DestinationKind` (DD10). With those, "supported beyond the floor" means a shape whose every Git-reported destination maps into a closed kind, and is recorded. Without them, the predicate would be a deny-list.
- **D10, git-new-workdir and `repo` refused by the namespace box.** Kept. Both positions agree. The refusals are typed and fail closed. Serving them would mount another repository's store read-write, which is decision 0138's trust question. DD12 keeps the refusals and drops only the nested pins.
- **D11/Q54, a main worktree that nothing names.** Kept. It is ruling 1's layout with its git directory apart. Placing it would be one more shape's rule.

The review rates each, and the evidence names them.

## Seams this design introduces

- **`ask_with`** (DD7). A closure seam over a Git question's launch. It is one substitutable function, so no trait (ruling 2).
- **`GitEnvironment`** (DD8). Data, not a seam: the inherited environment and the Git program, which the engine captures at its edge and a test supplies.
- **`MetadataReader`** stays, for the walk's race tests.

No other substitution point is added. The census and the sweep are test instruments.

## What this design deliberately leaves out

- Any nested-repository mount, and any refusal judged at box build except U8k's and D10's (DD12).
- A depth cap on includes (DD9).
- Remedy text in code (DD10).
- A Brokkr parser of `GIT_CONFIG_PARAMETERS` or of Git's configuration syntax (DD8, D6).
- A second arm per span, including the panel span's (DD11).
- Any rule for `extensions.relativeWorktrees`' first write (DD17, Q68).
- Windows (decision 0063).

## Risks / Trade-offs

- [A seat rewrites a nested module's `config` mid-span in the box, which a pin used to stop at once] → The close refuses it at both boundaries before any engine read (D12). The engine's reads pin program keys off, and no seat process runs at the close. The cost is a park at close instead of `EROFS` mid-call.
- [Removing the pins is read as weakening decision 0165] → 0165 ruling 2 is amended in place with M2's measurement and the threat model's reason, and it stays `proposed` for the operator. No refusal weakens.
- [Git reorders the command scope in a later version, so a configured program beats the arm's `-c`] → The behaviour test fails on that host (DD15). The class is amended before landing, by refusing a program-running key in the command scope, never by editing the test.
- [The per-file listing multiplies Git processes] → One per recorded regular configuration file, each charged to a budget (DD5). Measured questions take milliseconds (items 19 and 28).
- [`Unreadable` hides a content change while a file stays unreadable] → Git cannot read it either under the engine's environment (M4). Any change of kind or readability refuses. Outside configuration locations, an unreadable file remains a refusal (DD3).
- [The sweep exceeds 15 minutes on macOS] → It splits into its own job, and is never sampled further (D14).
- [File ceilings: `dispatch.rs` at 787 of 800] → `arm_observation` moves to `heads.rs` (DD11), and new tests go to new modules (DD15).
- [Public API churn: `GitPinError`'s path fields become `CanonicalPath`] → `quality/public-api/brokkr-hands.txt` is regenerated with CI's pinned `cargo-public-api`, or recorded as pending.

## Migration Plan

- **Code.** No stored data changes. Journals keep opaque `TreeEvidence` strings, and the new `ArmRefused` variant is added beside the old ones. No contract version is added.
- **Order of the build, each step green:**
  1. `route.rs`, `env.rs` and `ask.rs`, with their table and behaviour tests;
  2. `config_record.rs`, `data.rs`, `budget.rs` and `close.rs` replacing the walker's records;
  3. `refusal.rs`, and the pins' typed refusals;
  4. the engine's `SpanPin`, the token and the park;
  5. the box cut;
  6. the corpus, the census and the sweep;
  7. the coverage items.
- **Decisions.** 0166, 0164 ruling 4 and 0165 rulings 2 and 4 are amended in place and stay `proposed` (D16). Ruling 2's amendment now removes the nested binds (DD12). No number is taken, and the guide and the security model follow.
- **Operators.** A run over a refused layout now parks before its seat, not at the close. Boxed `git submodule update` now works.
- **Rollback.** Revert the commits. No state outlives them.

## Open Questions

None that changes the specs, the approach or the task breakdown. What CI alone can show is named as pending, not open: the in-box tests, the census, macOS, exact coverage, and the Git versions on CI's runners.
