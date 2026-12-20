# Design — Git's routes to a repository's direction, closed as a class (#1088)

Status: proposed. Change: `2026-12-19-1088-git-direction-routes`. Refs #1088.
Phase: design of run `commission-1088b24-1088-git-s-ro-63882241`, at `0cb5395670`. That commit is round 19's code head `d089a694b3` plus the spec commits. No file under `crates/`, `docs/`, `quality/` or `.github/` changed between the two. The same run's analyze visit returned Q75 to Q103 against `1b3bdbf599`, and the specify phase's revision answers them here in place, each amendment naming its question (DD19). The run's seventh clarify visit returned Q104 to Q109 against `b802b45f7f`, and the specify phase's next revision answers them here in the same way (DD20). Its eighth returned Q110 to Q113 against `36edbbbc49`, and the revision after that answers them so too (DD21). Its ninth returned Q114 against `278e38d286`, and the revision after that answers it so too (DD22). Its tenth returned Q115 to Q117 against `7d3e55c2b0`, which the operator's ruling of 2026-12-19 carried into design. This second design visit reconciles the council's second positions and answers the three (DD23).
The `1088b25` specify return adopts that record at `a0d1fc2e63` and corrects its dependencies for Q118–Q140 (DD24).
The first clarify return in `1088b25` adopts `6a4d328653`. DD25 traces Q141–Q149 to the amended decisions and tests.
The second clarify return in `1088b25` adopts `195dbc344d`. DD26 traces Q150–Q158.

The proposal says why and what (D1 to D18, Q1 to Q158). The four deltas hold the behaviour. This document says how: the modules and types, the seams, what the build deliberately leaves out, and how the council's two positions were reconciled, at both design visits. It amends the proposal's D3, D5 to D11, D13 to D16 and the four deltas in place, each in the commit of the visit that measured its evidence (DD12, DD17, DD23). Each amendment names the question or the DD that makes it, and nothing here contradicts a record left standing.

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

- Read for the analyze visit's answers (DD19), at `d089a694b3`:
  - the box's `refuse_unsafe_git_at_arm` (`workspace.rs:513`) is reached only on the ordinary branch at this revision (Q120). Its `extensions.worktreeConfig` check runs `git config --file <common>/config --includes --null --list` with no deadline (`git.rs:706`). A box is also built for `brokkr exec` and the doctor's probe (`hands.rs`, `execute`), under no arm;
  - `Launched::end` (`brokkr-protocol/src/process/launched.rs:37`) returns `Result<Option<i32>, Unsettled>`, so a signal reads as `None`;
  - `drain_bounded` (`hands.rs:468`) keeps 262,144 bytes and reads an error as the end;
  - a sequence's attempt starts at dispatch (`dispatch.rs:396-400`) before its steps arm (`sequence.rs:383`). A step's close refusal settles the effect `EffectIndeterminate` through `append_gate_defect` (`sequence/success.rs`, `heads.rs:634`), its reason marked `GATE-CHANGED-TREE`, which the fold reads as a park (`fold/run.rs:79`). The relation refuses `RunParked` while an effect is in flight (`fold/relation.rs:119`);
  - `TreeEvidence` derives `Serialize` alone (`heads/tree.rs:377`);
  - `brokkr-hands` has a `test-support` feature, which `brokkr-drivers` enables as a dev-dependency, and the public-API snapshot is taken without it.
- Measured for the analyze visit's answers: the proposal's items 62 to 68, cited below by item.

**The council.** Two positions, both at `0cb5395670`: `.forge/design/positions/robustness.md` and `.forge/design/positions/simplicity.md`. DD1 reconciles them claim by claim. At the second design visit, two new positions at `7d3e55c2b0` replaced them at the same paths, and DD23 reconciles those.

**Carried items.** The run's last clarify visit (`76f2c788`, result `clear`) left three Lows and four Infos. The operator's ruling of 2026-12-19, "Carry open items into design", sends them here. They are Q68 to Q74 in the proposal, and DD17 answers each. The tenth clarify visit (`53b59634`, result `ambiguous`, rule `CLARIFY-AMBIGUOUS-EXHAUSTED`) left one Medium and two Lows, all on where Git reads `core.worktree` once `extensions.worktreeConfig` is set. The same ruling sends them here. They are Q115 to Q117, and DD23 answers each.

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

**Read at the second design visit, at `7d3e55c2b0`** (DD23):

- `worktree_config_enabled(list, with_scope: bool)` (`hands/git.rs:681`) is decision 0164's one predicate, and its boolean names the listing's shape. It has four callers:
  - the read-only guard's arm (`engine/worktree.rs:882`), over a `--show-scope` listing;
  - the content-filter preflight (`snapshot.rs:473`), over the same;
  - the private store's promotion check (`private_common/promote.rs:532`), over the same;
  - the box's build, through `config_file_enables_worktree_config` (`git.rs:706`), over a `--file <common>/config --includes` listing.

  `is_git_bool_enabled` reads a bare key, and any value but `false`, `no`, `off`, `0` and the empty one, as enabled.
- The engine's tree reading (`preflight_pinned_tree`, `engine/worktree.rs:290`) and its gate reads (`observe_submodules`, `engine/gate_read.rs:356`) run that preflight in every populated submodule, recursively. So they already refuse a populated submodule that enables the extension, but only after the seat has run, since the span's arm does not.
- DD7 typed the origin column of the repository's configuration listing, and left its scope column untyped.

**Measured at the second design visit.** Git 2.53.0, Linux, in a per-call scratch `/tmp` with an isolated `HOME`, `GIT_CONFIG_NOSYSTEM=1` and every inherited `GIT_` variable unset. No Git command ran in this worktree. These are the proposal's items 84 to 86.

- **M6 (item 84).** Git takes `extensions.worktreeConfig` from a repository's own `config` alone, at format 0 or 1 and as a bare key, and `-c extensions.worktreeConfig=false` does not undo it. Set in a file that `config` includes, in the global scope, by `-c`, by a `GIT_CONFIG_COUNT` pair or by `GIT_CONFIG_PARAMETERS`, it made Git read no `config.worktree`.
  - Under it, a `core.worktree` in `config.worktree` moved the toplevel, and a nested repository's linked worktree read `worktrees/<id>/config.worktree`.
  - Git listed every entry at one of five scopes, `system`, `global`, `local`, `worktree` and `command`, an included file at its includer's.
- **M7 (item 85).** A submodule's sparse checkout:
  - `git sparse-checkout set` moved the module's `core.worktree` into `config.worktree` and enabled the extension.
  - The next `git submodule update` wrote the key back into `config`, new bytes.
  - `git submodule deinit -f` left both, with a warning.
  - `git sparse-checkout disable` left the extension set, and `git config --unset extensions.worktreeConfig` removed it. In a separate fixture with no intervening update (Q132), after both, `git submodule update`, and `--init --recursive`, left the module's `config` as it was, inode included.
- **M8 (item 86).** `git clone --sparse` enabled the extension in the repository it made, which then read the `config.worktree` its template gave it, though the template set no extension, and ran the `core.fsmonitor` there.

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
| Two Git questions per repository; refuse `includeIf.onbranch:` instead of listing files | simplicity | **rejected** | Git's repository listing answers only for the conditions that hold for a repository with a region. A `gitdir:` or `hasconfig:` include that holds only for a held repository, such as a deinit'ed module the operator re-initializes, and the keys inside any inactive file, would go unrecorded. The per-file listing (D6) is one rule for every condition. Amended for Q110, the same rule lists a held module's and a template's own configuration files, which no repository's listing names at arm. It costs one Git process per recorded regular configuration file. |
| Refusal 7: refuse a location inside the checkout | simplicity | **rejected** | The general rule records such a location, present or absent (class scenario "A system location the environment moves"), so a refusal would park a layout the rules hold (D2). |
| Cut refusal 9 | simplicity | **rejected** | With per-file listing, Brokkr computes includes, hooks and template directories, global locations and alternates itself. Refusal 9 measures that computation against Git on the operator's own layout at every arm. Without it, a resolver defect outside the corpus arms unrecorded: a fail-open path. |
| Cut the global-location model and template recording | simplicity | **rejected** | Under the container boundary a seat writes the container user's files (decision 0142; Q1, Q58). The position's own fallback concedes recording the documented paths. `git var` is refusal 9's check of them. |
| Cut the sweep | simplicity | **rejected** | The census traces paths on Linux only. The sweep is the one instrument that shows each change that moves Git's direction refuses, macOS included, which the framing's test plan names. Its mutations are derived from the manifest (DD15), so it adds no hand list. |
| Reuse `wait_bounded_group` for the deadline | simplicity | **rejected as is; its drain helpers reused** (DD7) | It renders output to display text with a cut marker (`call.rs:172`), which cannot carry `-z` paths. Its group kill assumes a group leader, and it is unknown to the attempt tracker. `process::Launched` is the house's home for "a process run to its exit or a deadline outside the driver protocol" (`launched.rs:1-4`). |
| Cut the box's nested-repository pins (0165 ruling 2, 0166) | simplicity | **adopted, on new evidence** (DD12) | M2: `git submodule update` rewrites each module's `config` and exits 128 when it cannot. The box binds that `config` read-only (`git_binds.rs:230-268`), and rename(2) onto a mountpoint fails, the same reading D7 rests on for `.git/config`. So the spec's pin table broke its own boxed ordinary work (the measurement delta's `git submodule update` "inside the box … for every layout the box builds"). The close holds every nested route at both boundaries. The container boundary never had the pins. |
| Cut the box's re-walk refusals (1, 2, 3, 5, 6 at build; Q59) | simplicity | **adopted** (DD12) | A later call's box over a shape an earlier call made gives the seat only its own direction. The operator's and the engine's Git run after the close, which refuses the shape (D12). The arm and the close are the one home of a refusal (ruling 5). Only the two bounded decision 0164 file checks remain at build (Q80, Q118). |
| Cut D10's store and alternates refusals | simplicity | **rejected** (DD12) | A typed refusal has a consumer: the operator's remedy, a declared read-only bind or `git repack -a -d`. Its cost is one query over the box's own mount table and the shared resolver. Letting Git fail gives `fatal: bad object HEAD` with no path (item 56). |

Simplicity's risks 1 to 5 and 7 do not arise, since their cuts are rejected. Its risk 6, a seat that rewrites a nested module's `config` mid-span, is accepted with DD12, because the close refuses it at both boundaries before any engine read.

### DD2 — Paths and routes: one module, `git/route.rs`

**Types.**

- **`CanonicalPath`.** Its one constructor is `CanonicalPath::of(&Path) -> Result<_, RouteError>`, which implements D8's forms:
  - an existing object's resolved path;
  - a symlink's canonical parent joined with its name;
  - for an absent path, the deepest existing ancestor joined with the first missing component;
  - for a path beneath a directory without search permission (DD9), the deepest searchable ancestor joined with the next component: that directory, which is what a seat must change. The close-check delta and D8 now state this form too (Q107).

  Every refusal and record key holds one, and tests build expected values through the same constructor (I2).
- **`SpelledPath`.** The path as Git spelled it to read a file. It is made only where a spelling arises: a walk entry, a gitfile target, a configuration value joined to its base, a hooks or template directory's value as D5 resolves it, a default hooks directory's `<common directory>/hooks` (Q104, Q111), or a computed global location. It has no conversion from `CanonicalPath`, so taking a target's directory as a base needs a deliberate, visible conversion that review sees (Q65).
- **`NextStepFile`.** A closed set of the files whose bytes name the next step: `Gitfile`, `Commondir`, `AdminGitdir` (new, Q68), `Include`, `Alternates` and `Worktree` (new, Q84), the `core.worktree` value of a git directory's own `config`. Its `fn base(self, read_by: &SpelledPath) -> SpelledPath` matches exhaustively:
  - the directory holding the file, for `Gitfile`, `Commondir`, `AdminGitdir`, `Include` and `Worktree`, whose file lies in its git directory, which Git enters before it applies the value (items 62 and 63);
  - the object directory that holds `info/`, for `Alternates`.

  So D8's base list is one function, and the mutation that resolves from the target's place has one place to land (D14).
- **`Route`.** `Route { spelled: SpelledPath, steps: Vec<Step>, resolution: Resolution }`.
  - Include `/` as the first directory of an absolute route (Q144). `Step` is `Dir { at, dev, ino }`, `Link { at, bytes }`, `Missing { at }` or `Unreadable { at }`. `Unreadable` ends a route at a directory without search permission, at that directory's `CanonicalPath` (Q107).
  - `Resolution` is the reached object's `CanonicalPath` with its identity by type (DD3).

  The close compares steps in traversal order using their derived equality, then compares the resolution. Emit the first divergent step’s armed location for DD6. Stop following a divergent route. Treating every component of the old tail as lost would misreport `F/old` ahead of the link that moved (Q150). Independent records still compete by `CompareKey`.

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

Only the configuration-location recorder (DD9) makes `Unreadable`, from a route that ends in `Step::Unreadable` or a file it cannot open. Every other caller of `resolve` refuses such a route, typed, a hooks or template directory's among them (Q107). Inside a git directory, an unreadable file stays a typed I/O refusal, because a mode-0111 hook binary is executable but not readable, and recording it as `Unreadable` would let a swap of it go unseen.

### DD4 — Data by name and kind: `direction/data.rs`

`classify(scope: Scope, name: &OsStr, kind: FileKind) -> Classified` is pure and exhaustive, with no deciding wildcard (ruling 2).

- `FileKind` is `Dir`, `File`, `Symlink` or `Special`.
- `Classified` is one of:
  - `Data(DataName)`, skipped;
  - `DataLink(DataName)`: recorded by its link and, for a directory target, the target's identity, and never walked. `DataLink(Objects)` also records the target's `info/alternates` (Q55);
  - `Record`;
  - `Descend(Scope)`.
- `Scope` gains no `Plain` fallback, and `child_scope`'s `_ => Plain` goes (amended for Q85). Its variants are:
  - `Admin`: the root of every git or common directory, module git directory and linked-worktree administration directory, where the data names are skipped;
  - `Info`, `Lfs`, `Modules` and `Worktrees`: those containers;
  - `Store` for a real `objects` directory. `classify(Admin, "objects", Dir)` returns `Classified::Descend(Scope::Store)`. Only `info/alternates` is recorded in that scope (Q138).
  - `Whole`: a hooks directory, and every other subdirectory of walked content but a template's, where no name is data;
  - `Template` (amended for Q114): a template directory and every directory in it, where no name is data either, and a symlink is `Record`, its link alone, never followed. `Whole` walks a symlink's target, but Git copies a template's link as written, so its target takes a git directory's meaning only where each copy stands (proposal, item 79). DD9's `decide_template` refuses it.

  The names are open data, looked up in the data table; the scope and the kind are closed sets, matched exhaustively. The table test asserts, among others, that `classify(Admin, "index", File)` is `Data(Index)`, and that `classify(Template, "index", File)` is `Record`, the template case, and `classify(Template, "hooks", Symlink)` is `Record`, never `Descend` (Q114).
  A store test checks the exact classification and record set for packs, loose objects and present or absent alternates. Changing the descent to `Whole` adds records and dropping the descent loses alternates (0071 rulings 2 and 9).

**LFS** (Q143). `Descend(Scope::Lfs)` retains `Present` for the real parent. Only real direct `objects` and `tmp` directories are data there. Keep the classified child kinds for the parent decision in DD6. A data link still has its own record. No recursive exemption attaches to `lfs` itself (0071 rulings 2 and 5).

A table test enumerates the close-check delta's data list against `DataName` in both directions, and holds the module's doc comment to the same table. The comment in `direction.rs:1-41`, which restates the list a third time, goes.

### DD5 — Budgets have typed owners: `direction/budget.rs`

`BudgetOwner` is one of:

- `GitDir(CanonicalPath)`;
- `HooksOrTemplate(CanonicalPath)`;
- `Repository(CanonicalPath)`;
- `SharedConfig`.

One function, `owner_of`, assigns each record exactly once. Charge a known owner immediately. Resolve pending include charges after reader propagation (Q141). Refusal 11 names the path that overflowed, in the owner's existing variants: `DirectionManifestTooLarge`, `DirectionManifestBytesTooLarge` and `DirectionEntryTooLarge`.

- An alternates file behind a symlinked `objects` is charged to the git directory holding the link (Q55).
- Each distinct listing pair (DD9) costs one entry and no hashed bytes of its own. Each canonical regular file record costs one entry and its bytes once (Q70, Q141).
- A hooks directory's `Route` is charged to the `Repository` that reads it, and a template directory's to `SharedConfig`. The content walked where the route resolves is charged to `HooksOrTemplate` where it lies outside every git directory, and to that `GitDir` otherwise (Q104).
- A held module’s own file records stay in its `GitDir`. Template listings and external includes belong to `SharedConfig`. The files inside a template stay with its content budget. CC9 decides ownership of converging include routes, external records and listings after taking all readers into account (Q110, Q141).
- For CL5’s slashed fixture charge the prefixes to the enclosing `GitDir(G)`. Charge the root and its own records to `GitDir(M)`. Apply CC9’s exact owner assertions, including the linked target, the listing pair with the original base and the external hooks route (Q152).

**Bounded discovery** (Q141, rulings 3, 5 and 10). Keep pending charges with DD9’s cache. Reserve an entry before launching a new listing. Bound outstanding charges by the sum of available capacities of the possible owners determined from the roots, including the single shared budget for template configuration. Enforce the single-file limit before reading, and bound pending file bytes against those same owners’ remaining bytes. Stop at exhaustion with the corresponding typed limit. Reserve once per distinct charge. A cache hit or newly propagated reader consumes nothing. In the single-owner loop the available space stops at that owner’s cap. This bound limits temporary work and cannot authorize a final charge.

Once DD9’s reader sets stabilize, `owner_of` uses CC9’s priority. Settle pending unique records by canonical path before listings by (file, base), with a deterministic owner order of shared, held, then region, each by canonical path. Apply every owner’s own cap and refuse at the crossing key. Preserve the final owners and listing counts for close. `CompareKey` still chooses which comparison runs first. Giving the first reader the final debit could reject the held-first fixture before its shared reader arrives.

The `outer_budgets` stack and its unreachable `None` arm go.

### DD6 — The close: a key type and a typestate, `direction/close.rs`

**The key.** Records live in a `BTreeMap<CompareKey, Record>`. `CompareKey` derives `Ord` as `(Phase, RepositoryOrder, RecordClass, CanonicalPath)`, which encodes D8's steps 1 to 4:

- `Phase` is `Repository`, `Shared`, `AdditionWithoutGit` or `ScopeLink`;
- `RepositoryOrder` puts the operated repository first, then the others by canonical path;
- `RecordClass` is `Entry < Component < Resolution < Content`.

So "the first change named" is the map's iteration order, not the code's. An object two places reach is stored once, under its least key.

**The typestate.** `compare_without_git` takes the armed manifest and observes in comparison order, returning `Result<ComparedClean, GitPinError>`. `ComparedClean` is a zero-sized token with a private constructor.

- The index hold and the two data questions at close take `&ComparedClean`, so they cannot run before the comparison (D6, Q60).
- Steps 5 to 7 run after, in that order.

**Bounded comparison** (Q147, Q148, rulings 5, 8 and 10). Keep decision 0164’s physical checks first. Retain the listing charges without calling Git. Check existing records in DD6 key order, stopping immediately at a mismatch or the limit encountered on that key. Only after steps 1 and 2 succeed, scan additions in canonical order under the remaining budgets. Store only bounded candidates. Refuse on the first overflow before selecting any addition. Otherwise filter allowances and report the least remaining path, including a new disallowed parent before its child. A full fresh observation before comparing existing records would let a flood hide the config diagnostic.

For Q155, a child with no armed key enters `AdditionWithoutGit` even if its parent is a held hooks directory. An existing hook is `Repository` content. Compare both against a `Shared` edit in CC4. Do not synthesize per-hook absence keys. An independently recorded absence keeps its original comparison key.

**Ordinary work** is judged while comparing:

- the equal rewrite is identity by type (DD3);
- for a previously absent real LFS parent use CC7’s creation rule over DD4’s child kinds. Excuse the parent only. Preserve independent route comparisons and every non-data addition, including `lfs/extra` (Q143).
- a gitlink object-id change is allowed at an unchanged nested entry, and `verify_gitlinks` keeps only the keys it reads (D17);
- a new back-pointing administration directory is allowed, its `gitdir` resolved from the administration directory (`NextStepFile::AdminGitdir`, Q68);
- cache prune eligibility at arm from the actual administration entry, lock state and `gitdir` facts (CC8). Compare `gitdir` bytes without revisiting the external target. Accept disappearance of a real `worktrees/` only if all its original direct children qualify for removal. Check this before reporting missing descendants. No such allowance applies to a changed kind, a removed parent with other contents or an independently required route (Q121, Q135).

### DD7 — Git questions: `git/ask.rs`, with typed answers in `git/answers.rs`

**Two kinds of question, each with its own invocation (amended for Q86).** `Question` is `Route(RouteQuestion)` or `Engine(EngineQuestion)`, and each is a closed enum.

- **`RouteQuestion`:** `GitDir`, `CommonDir`, `Toplevel`, `HooksPath`, `ConfigList`, `ConfigFile(CanonicalPath)`, `CountObjects`, `WorktreeList`, `Version` and `VarGlobal`. These run as the operator's plain Git: from the directory holding the repository's entry, with `GIT_CEILING_DIRECTORIES` naming its parent, under `ObservedEnv`, and with decision 0164 ruling 4's program pins except `core.hooksPath`. A `ConfigFile` of a held module's or a template's own configuration runs from the operated repository's entry directory, as that repository's own do: the listing reads no include and needs no repository of the file's own (Q110, item 75).
- **`EngineQuestion`** is `Data(DataQuestion)` or `Decision0164(Listing)`. The closed `DataQuestion` contains `IndexStage` and `Ignored`. A close error carries that subset directly, so it cannot name a discovery or guard query (Q154, rulings 2 and 3). The closed `Listing` distinguishes `Guard`, `OwnFile` and `IncludingFile`, making scope framing and include policy a consequence of the question (0071 rulings 2, 3 and 5). DD23 and DD12 state the callers. These run under `EngineReadEnv` with all program pins, including `core.hooksPath=/dev/null`.

Each kind has one argv builder (ruling 10): `route_argv(&RouteQuestion, &ObservedEnv, entry)` and `engine_argv(&EngineQuestion, &EngineReadEnv, &PinnedDirs)`. The two environment types have no conversion between them (DD8), so neither kind can be asked under the other's environment. A table test asserts, for every variant, its argv and the `GIT_` variables of its environment. The pins' discovery in `GitPins::resolve` asks `GitDir`, `CommonDir` and `Toplevel` through the same launch.

**Framing (amended for Q89; measured items 64 and 65).**

| Question | Asked as | Read as |
|---|---|---|
| `GitDir`, `CommonDir`, `Toplevel`, `HooksPath` | `git rev-parse --path-format=absolute` with one of `--absolute-git-dir`, `--git-common-dir`, `--show-toplevel` or `--git-path hooks` | one answer a process: standard output less one final newline, a newline inside kept (decision 0164 ruling 3) |
| `ConfigList` | `git config --list --show-origin --show-scope -z` | scope, NUL, origin, NUL, entry |
| `ConfigFile` | `git config --file <f> --no-includes --list -z` | entry |
| `CountObjects` | `git count-objects -v` | lines of `key: value`; an `alternate` value unquoted from Git's C quoting where it is quoted; other keys skipped |
| `WorktreeList` | `git worktree list --porcelain -z` | attributes each ended by NUL, a worktree ended by an empty one |
| `Version` | `git version` | one line, `git version <major>.<minor>…` |
| `VarGlobal` | `git var GIT_CONFIG_GLOBAL` | one location a line, which refusal 7 keeps unambiguous (DD8) |
| `IndexStage` | `git ls-files --stage -z` | entries of mode, space, object id, space, stage, tab, path, NUL |
| `Ignored` | `git ls-files -z --others --ignored --exclude-standard --directory` | paths each ended by NUL, a directory's with `/` |
| `Decision0164(Guard)` | `git config --show-scope --null --list` | scope, NUL, entry |
| `Decision0164(OwnFile)` | `git config --file <common>/config --no-includes --null --list` | entry |
| `Decision0164(IncludingFile)` | `git config --file <common>/config --includes --null --list` | entry |

**One entry parser** (Q123, ruling 3). The listing kind selects the prefix. Consume each mandatory prefix field and the NUL-terminated entry. Split the entry at its first LF into a nonempty key and `ConfigValue::Bare` if there was no LF, otherwise `ConfigValue::Explicit(bytes)` including empty and embedded LFs. A missing terminator, entry or prefix field gives `IncompleteRecord`. An empty stream means no entries. All scoped callers use `ListedScope`. The origin parser runs only for `ConfigList`. Test all three framings with bare, empty, multiline, consecutive and truncated records.

**What a launch returns (amended for Q87 and Q90).** `Ran` is a closed enum:

- `Exited { status, stdout, first_line }`, where `status` is `ExitStatusKind::{Code(i32), Signal(i32)}` from the leader's `ExitStatus` (Unix only, decision 0063);
- `Deadline`, the tree ended at the deadline;
- `NotStarted(io::ErrorKind)`;
- `Unsettled(Unsettled)`, the tree not proven gone once it ended;
- `ReadFailed(io::ErrorKind)`;
- `OverBound`, its standard output past the answer bound, the tree ended.

**What a question answers (amended for Q88).** A question answers only through `Question::answers(status, stdout)`: zero, and for `VarGlobal` alone, 1 with nothing on standard output (Q48). An answered output then goes to the question's typed parser. A parse that fails is `Malformed(AnswerShape)`, a closed set:

- `UnknownOrigin`: an origin other than `file:` and `command line:`, such as `blob:` or `standard input:`;
- `UnparsableVersion`: never read as "older";
- `IncompleteRecord`: an output that ends inside a record;
- `UnknownLine`: a line of no known form;
- `UnmatchedCommandKey`: a `command line:` entry whose key does not match its pair (DD8);
- `UnknownScope`: a scope other than the five Git prints, `system`, `global`, `local`, `worktree` and `command`, which the closed `ListedScope` holds (amended for Q115; M6, DD23).

An unanswered question gives refusal 10 at arm, `CloseQuestion` at close (DD10, Q154) or `ConfigUnanswered` at build (DD12). `first_line` is display text only (ruling 8). The typed answers are `ConfigListing`, `GitVersion`, `CountObjects`, `WorktreeList`, the directory answers, `IndexStage` and `Ignored`, each parsed once at the edge (ruling 3).

**Whole answers (amended for Q90).**

- `launch_question` reads standard output whole, through a reader of its own, up to `GIT_ANSWER_BOUND`, 64 MiB.
- Past the bound it ends the tree and returns `OverBound`, and a read error is `ReadFailed`, never the end. No answer is read as a prefix.
- Standard error drains to its end on a thread of its own, and only its first line is kept.
- `drain_bounded` (`hands.rs`) stays the box command's display bound, unchanged. Its 262,144 bytes held 2,567 of this repository's 5,329 index entries (the analyze visit's measurement), so no question reads through it.

**The seam.** `ask_with(launch: &dyn Fn(&Invocation, Limits) -> Ran)` is a single substitutable function, so it is a closure seam (ruling 2), not a trait.

- `Limits` holds the deadline and the answer bound. One test pins `GIT_QUESTION_DEADLINE`, 120 seconds, and `GIT_ANSWER_BOUND`, 64 MiB.
- Production passes `launch_question`.
- Tests pass:
  - shorter limits;
  - a `GitVersion` below 2.42;
  - a counting wrapper (Q78);
  - a launch whose read fails (Q90);
  - a canned exit-0 answer with a `blob:` origin (Q88).

**The launch (amended for Q87).** `launch_question` spawns through `brokkr_protocol::process::Launched`, which leads a session of its own and is known to the attempt tracker, so an engine crash mid-question leaves no unregistered tree. It polls `exited()` until the deadline and ends the tree through `Launched::end()`.

- `Launched::end` now returns `Result<ExitStatus, Unsettled>`, the leader's whole status, so a signal is kept.
- The harness probe, its one other consumer, takes `.code()` from that status (`probe/observe.rs`).

No second bounded-wait implementation exists.

**Where Git runs.**

- **The arm** runs DD23’s operated check, reuses its two route answers, asks the remaining route questions and the two data questions, and asks `WorktreeList` just once for the operated repository (DD10, Q136).
- **The close** asks only the two data questions.
- **The box** asks only the bounded file questions in DD12 (Q80, Q118).

### DD8 — Git's environment: `git/env.rs`

**One table.** `classify_env(name: &OsStr) -> GitEnvVar` returns `Location(LocationVar)`, `CommandScope(CommandScopeVar)`, `Direction(DirectionVar)`, `NotGit` or `OtherGit`.

- The six `DirectionVar`s are Q63's.
- `keep_inherited_env` and refusal 7 both match this enum exhaustively. The scrub keeps nothing it does not classify, and refusal 7 refuses each `Direction`.
- The D15 check is a committed test table of the 234 `GIT_` names with their classes, held against `classify_env` row by row.
- A Linux CI test extracts the `GIT_[A-Z0-9_]+` names from the host Git's exec-path programs, and fails on a name the table lacks, so Git's next variable fails visibly instead of falling through.

**Three environment types, with no conversion between them:**

- **`InheritedEnv`.** The process environment Brokkr runs under. The engine captures it once at its edge (`TreeReads::Git` carries it), and a test supplies it. Refusal 7 is judged on it, before anything is reduced, which answers Q72.
- **`ObservedEnv`.** What the operator's plain Git sees: every non-`GIT_` variable, the location variables and the command scope. It is made only by `ObservedEnv::judge(&InheritedEnv) -> Result<ObservedEnv, ArmRefusal>`, so the arm's questions cannot run under an environment refusal 7 has not judged. `judge` refuses a location variable that is relative, holds a `.` or `..` component, or holds a newline (Q89), and every set direction variable. It refuses no `~`: Git expands none in a location variable, so an absolute value holding one names its own path, and a leading one is relative already (Q106, item 71). Where several variables refuse, it names the first by name, so every host names the same one (Q108).
- **`EngineReadEnv`.** Today's `ConfigScope::Isolated` scrub, for every engine read (decision 0164 ruling 4). It is unchanged.

**The arm's pins.** They hold no route key. A table test asserts that none of `include.path`, `includeIf.*`, `core.hooksPath`, `core.worktree` or `init.templateDir` is among them. So every `command line:` route key in the arm's listing is the environment's command scope, read by Git's own parser. Brokkr never parses `GIT_CONFIG_PARAMETERS`.

- Refusal 8's command-scope form names the variable that carries the key, by position (amended for Q91). Git lists the pairs first, in order, then `GIT_CONFIG_PARAMETERS`'s entries, then the arm's pins (M1, item 66). So the first `GIT_CONFIG_COUNT` entries of origin `command line:` are the pairs. Each is checked against `canonical_key` of its `GIT_CONFIG_KEY_<n>`, which lower-cases the section and the name and keeps the subsection as written, as Git lists it (item 66). A mismatch is `Malformed(UnmatchedCommandKey)` (DD7). The entries after them are `GIT_CONFIG_PARAMETERS`'s. A test pins `GIT_CONFIG_KEY_0=core.hooksPath` to `GIT_CONFIG_KEY_0`, and a mixed-case `GIT_CONFIG_PARAMETERS` to that variable.
- M1 shows the arm's `-c core.fsmonitor=false` wins over a command-scope `core.fsmonitor` in either variable, and over a command-scope include. A behaviour test asserts that order on every CI host (DD15), so the arm never runs a configured program.

**Git as data.** The Git program is a field of the supplied environment (`GitEnvironment { inherited, program }`), not a process-wide setting. So refusal 10's "not started" is tested through `Engine::drive` with a program that does not exist, and no test mutates the process environment (ruling 9).

### DD9 — Configuration records: `git/config_record.rs`

**Locations.** `ConfigLocation` is `Regular { digest }`, `Absent`, `Directory { dev, ino }`, `Fifo`, `Socket`, `CharDevice { rdev }` or `Unreadable`.

- `fn listable(&self) -> bool` is true for `Regular` alone (Q64).
- `Unreadable` is a location whose `lstat` or `open` fails with `EACCES`. It is recorded at its `CanonicalPath`, and asked nothing (Q69, M4).
- A location of any other errno is a typed I/O refusal.
- At close, any other kind at that path refuses. A location that became readable is a change, which is what M4's `chmod 755` brings about.

**Global and system locations** are computed from `ObservedEnv` by D5's rules (Q38, Q48), and checked by `VarGlobal` on Git 2.42 or later.

**Discovery.** It starts from the files `ConfigListing` names, and from the configuration Git reads only once it activates or creates a repository: each held module git directory's own `config` and `config.worktree`, and each template directory's (amended for Q110; items 75 and 77). For each `listable` file, by canonical path, `ConfigFile` gives that file's raw keys. Then:

- file-origin includes of any condition resolve through `NextStepFile::Include` from the spelled path of the including file (Q65). Keep `ConfigOrigin::CommandLine` separate. A relative command value has no `SpelledPath` base. Retain the typed DD8 origin for refusal 8, including for an inactive conditional key, without inserting a route. Absolute and expanded home paths seed shared readers as before (Q156),
- `core.hooksPath` values give hooks directories, by D5's forms, each with its `Route` from its `SpelledPath`: the value as written where it is absolute, beneath `HOME` under `~/`, and beneath each reading repository's canonical toplevel where it is relative and every reader has a region (Q104). A relative value with a later reader is refusal 8 (Q110, below);
- `init.templateDir` of the shared scopes gives template directories, each with its `Route` from its absolute or `~/` spelling (Q104). Match `ConfigValue` at this key. `Bare` supplies no configured route and leaves the installation default available. `Explicit` with zero bytes supplies none and disables copying. Both arm. Apply refusal 8’s template value checks only to an explicit nonempty path (Q76, Q146, item 92).

Parse unsupported raw values as refusal 8 candidates. Retain their typed form and location for step 4, including an explicit empty hooks value. No candidate can short-circuit an earlier question (Q151, Q156).

**Readers** (Q110, Q126, rulings 2, 5 and 10). At each canonical (file, kernel-resolved base) pair, `Readers` holds a set of region toplevels and a set of `Later` values. The latter is a closed enum with `Shared`, `HeldModule(CanonicalPath)` and `Template(CanonicalPath)`. The system, global and command roots seed `Shared`. Held and template roots seed their own identities. Record a template file's own role at its root, separately from membership in an include chain.

- Reserve and cache the listing and include edges once per pair (DD5). Preserve every spelled route. On each arrival union the reader sets and enqueue only new memberships. Propagate each delta along all cached edges, including inactive includes. When an edge is first discovered, send the entire current set along it. Each pair and reader combination propagates once, so cycles settle without another listing or budget charge for that pair.
- A newly acquired `Shared` activates the pair's `init.templateDir` values, including at descendants visited earlier. Add discovered template roots to the same work queue. Decide relative hooks after this propagation stabilizes. Use the same ordered refusal pass in either arrival order.
- A relative `core.hooksPath` resolves under each region toplevel if the later set is empty. Any later reader gives refusal 8 (items 74 and 76).
- a relative include in a template's own `config` or `config.worktree` is refusal 8, since Git opens that file from each new git directory (item 77). A file it includes by an absolute path is opened by that path, so that file's relative includes go by it, as every other include's do;
- `core.worktree` in a template's own file is refusal 8 whatever its value (item 77), and Git takes the key from no included file (item 48). In a held module's own `config` it gives no route, since deinit unsets it and activation rewrites it (item 74). Git reads a held module's `config.worktree` only under `extensions.worktreeConfig` in its `config`, which DD23's judgement refuses, so that file's `core.worktree` names nothing in any layout that arms (Q116).

A single optional reader loses information at a join. Test a held and an inactive shared include converging on `a.cfg`, with `a.cfg` including `b.cfg` which selects a template. Force each order, including a late arrival after `b.cfg` was visited. Assert exact reader sets, one listing per pair, the template route and the changed-file refusal. Failing to forward newly acquired readers or overwriting a reader must fail these assertions.
Run the same graph with CC9’s 508 and 509 other shared charges and 511 held. Even with the shared reader arriving after both listings, assert the two file charges, byte sum, two listing charges, zero corresponding held charges, the accepted totals or exact overflow at `z/b.cfg`, and both call counts. A first-reader debit or a second charge on propagation fails the test (Q141).

**A template's content (amended for Q114).** The walk records a template directory in `Scope::Template` (DD4), so each symlink in it is its link alone, and nothing behind it is walked. Then one pure function, `decide_template(root: &CanonicalPath, records) -> Option<ArmRefusal>`, gives refusal 8's template form: the first, by canonical path, of a `Symlink` record beneath the root, or a record of any kind at `commondir`, `objects/info/alternates`, `modules` or `worktrees` beneath it. Refusal 8's variant carries the closed `TemplateEntry { Symlink, Commondir, Alternates, Modules, Worktrees }`. A root `gitdir` is none of them: Git read none at a git directory's root (proposal, item 83). Git copies a template's content into each new git directory as written (items 79 to 82), so these entries name the next step from where each copy stands, which no record at arm holds. Observing is split from deciding (ruling 10), as for refusals 2, 3 and 6.

- **The binding mutations.** `decide_template` returning `None`, under which every refused template layout arms. And `classify(Template, _, Symlink)` descending into the target, under which the layout whose `objects` links to a store of more than 512 objects refuses with refusal 11 instead of refusal 8.
- **The budget.** A template's records stay `HooksOrTemplate`'s where it lies outside every git directory (DD5).

**`core.worktree` routes (amended for Q84).** For each repository with a region, the `ConfigFile` listing of its common directory’s own `config` gives `core.worktree`, where it is set. Git takes the key from that file alone (item 48) in every layout that arms: it reads `config.worktree` too only under `extensions.worktreeConfig` (M6), which DD23's judgement refuses in every repository the arm records (Q115). Its value resolves through `NextStepFile::Worktree` from the git directory, and its `Route` is recorded under the repository's budget (DD5), so a re-pointed symlink on it refuses, naming the link (items 62 and 63). The operated repository's own value is recorded too, where `GitPins::resolve` lets it arm. A held module's gives no route (Readers, above; Q110).

**Hooks and template routes (amended for Q104).** Each repository's default hooks directory gets the `Route` of `<common directory>/hooks` too, which Git takes in a linked worktree (amended for Q111; item 78), so a symlinked `hooks` continues it through its link (item 69). The walk of a common directory takes its `hooks` as that route's first component, not as content walked again at the arm's canonical path. The close resolves every such `Route` again from its `SpelledPath` and compares it whole, through `CompareKey`'s `Component` and `Resolution` classes, before it walks the resolution. So a re-point is named by its link, and no directory is walked again at a canonical path the route no longer reaches.

- **The binding mutation** records a hooks or template directory by its resolution alone and walks that canonical path at close. Under it the re-points of `.hk`, `.hk2` and `tl` close clean or name the resolution, and the census fails naming `.hk` and `tl`.
- **An administration directory's `gitdir`** gets no recorded `Route`. It is resolved through `NextStepFile::AdminGitdir` at each arm, for refusal 5 and the allowances, and its worktree is item 5's (D1).

**Bindings (amended for Q77, Q78 and Q99).**

- **An unreadable location's test** asserts the record itself: `ConfigLocation::Unreadable` at `/h/.gitconfig`, and at `/h/.config/git`, the canonical form of `/h/.config/git/config` (Q107). It also asserts that a seat's removal of each location refuses. Under the mutation recording it `Absent`, the record assertion fails, and the file's removal closes clean.
- **The loop's test** counts `ConfigFile` questions through the `ask_with` seam, and asserts one listing of `.git/a.cfg` for the base `.git`. Use only one listing owner for this inactive loop. Under the mutant keyed on spelled text, each round reserves another entry until refusal 11 at the 512-entry cap (Q141).
- **The `/dev/null` tests** assert `ConfigLocation::CharDevice` at the canonical `/dev/null` for the system and the global scope, since no Git answer names the system one.
- **The latent configuration's tests** (Q110). A held module's changed include and a template's changed absolute include bind by the mutation that lists configuration only for repositories with a region, under which their closes are clean. The refusal-8 forms bind by the mutation that drops `Later` and resolves every relative hooks path beneath its readers' region toplevels, under which they arm.

**Loops.** The visited set holds pairs of `(CanonicalPath of the file, CanonicalPath of the kernel-resolved base directory)`, a finite set, so a loop like M4's ends. Each new pair reserves one listing entry and ultimately charges exactly one owner (DD5). A flood refuses with refusal 11. There is no depth cap (Q70).

### DD10 — Refusals: `git/refusal.rs`

**`ArmRefusal`.** One variant per refusal 1 to 10, each with typed fields. Refusal 3's one variant serves both places it is found, a walked directory and the operated directory or an ancestor of it (Q105), since its path tells them apart:

- a `CanonicalPath` for a filesystem refusal. `RefusalLocation` projects a path or a typed variable for evidence (Q124, rulings 2 and 3). Only the owning variants below can supply a variable, so other shapes still require a path.
- for refusal 5, a `MainWorktree` cause;
- for refusal 7, a typed direction or location variable from DD8 with its value for display. An empty value is still present.
- for refusal 8, `UnsupportedRoute` with a closed form carrying its location. `TemplateEntry` names an entry. `EmptyHooksPath` carries a file or command origin. `RelativeCommandInclude` carries only a command origin, either the typed index of `GIT_CONFIG_KEY_<n>` or `GIT_CONFIG_PARAMETERS` (DD8, Q151, Q156). Other file forms name the setting file.
- for the question form of refusal 10, `Question { repository, question, cause: Unanswered, diagnostic: Option<String> }`. The index form shares a pin error with close (Q125, Q149). `Unanswered` is a closed enum: `Failed(ExitStatusKind)`, `Deadline`, `NotStarted(io::ErrorKind)`, `Unsettled(Unsettled)`, `ReadFailed(io::ErrorKind)`, `OverBound` or `Malformed(AnswerShape)`, with Git's first line as display text.

With the first production evidence consumer in increment 5 (Q137), `ArmRefusalKind` is fieldless, with `const ALL` over eleven kinds, `Budget` among them, and `fn number(&self) -> u8` matches exhaustively (amended for Q92). `GitPinError::refusal_kind(&self) -> Option<RefusalKind>` matches every variant with no wildcard. `RefusalKind` is `Numbered(ArmRefusalKind)` or `Decision0164(Decision0164Kind)`. For arm evidence, `Arm(r)` maps to `Numbered` of its kind, `NonRegularIndex` to the same numbered kind as the question form of 10, and the three budget variants to `Numbered(Budget)`. Decision 0164's map to `Decision0164` of the closed, fieldless `Decision0164Kind`: `PrimaryCommonDir`, `WorktreeConfigEnabled` or `UnresolvableEntry`, which `ArmCause::Decision0164` serializes (DD11). I/O and close-only changes map explicitly to `None`. Their evidence remains typed. So the guide's table and the corpus's layout check both take refusal 11 from `ALL`, and the corpus can expect a decision-0164 refusal by type (amended for DD23, whose layouts refuse so).

**Decision 0164's refusals.** They become typed variants beside it: `PrimaryCommonDir`, `WorktreeConfigEnabled` and `UnresolvableEntry`, which covers discovery disagreements and unusable entries. Use closed causes for the differing entry failures, preserving each operator message. Keep I/O failures typed separately (Q139). `WorktreeConfigEnabled { path: CanonicalPath }` is judged for the operated repository unconditionally in step 2 (Q119), and for every other repository the arm records in step 4 (DD23). Its variant, its evidence and its guide row stay one each.

**Refusal 11** keeps its three existing `GitPinError` variants (DD5).

**`GitPinError`.**

- It gains `Arm(ArmRefusal)`.
- One `GitPinError::NonRegularIndex { path: CanonicalPath }` represents the failed inspection at either point (Q149). Do not wrap a close in `Arm`. DD11 selects the evidence from the call site.
- `GitPinError::CloseQuestion { repository: CanonicalPath, question: DataQuestion, cause: Unanswered, diagnostic: Option<String> }` holds a failed data read at close (Q154). Keep the first line only when present and only as display text. This variant explicitly yields `None` from `refusal_kind`. Reuse DD7’s parsers and DD10’s failure set. No number or arm wrapper applies.
- It loses `Refused { path, detail: String }`, so no free-text refusal remains (rulings 3, 8).
- Every path field becomes `CanonicalPath`.

**Refusal 9** is `decide_reported(&Destinations, &GitReport) -> Result<(), ArmRefusal>`. Both arguments are sets of `CanonicalPath` tagged with a closed `DestinationKind`, matched exhaustively. It is pure (ruling 10) and does no I/O (Q52).

**The guide.** A doc-truth test holds the guide's refused-shapes table to `ArmRefusalKind::ALL`, number for number. So a refusal cannot land without its guide row, nor a row outlive its variant (ruling 5). The remedy text lives in the guide alone.

**Order at arm.** The arm stops at the first refusal it meets, in the order the close-check delta states (Q81), and a combined test, `GIT_DIR` beside a primary `commondir`, pins refusal 7 first:

1. refusal 7, before any Git; of several variables, the first by name (Q108);
2. refusal 3 during ancestor discovery (DD11, Q105), then decision 0164’s pin checks. `GitPins::arm_direction` calls the operated check (DD23) after pin resolution and before the region walk on every repository arm. A failed prerequisite question stops here with refusal 10 (Q119).
3. 10 and 11, as met during the remaining observation;
4. then, decided after observation: 1, 2, 3, 6, 4, 5 and 8, each kind by one function over the whole record, in that order of kinds, and within a kind by canonical path, refusal 8's command-scope variables after its files and template entries, in Git's listing order (Q108, Q114); and last of step 4, decision 0164's `WorktreeConfigEnabled` for every repository but the operated one, by the canonical path it names (Q115, DD23);
5. 9 last, since it needs the whole record.

A test pins step 4's key: a bare shape at `a` beside a `.GIT` at `z` gives refusal 2, naming `z/.GIT` (Q108). Another pins the widened refusal's place (Q115): a nested clone whose `config` enables the extension, beside a template holding a symlink, refuses with refusal 8, naming the link, and beside an operated primary `commondir` with `PrimaryCommonDir`, in step 2. An include path or a `core.hooksPath` Git cannot expand where it reads it fails Git's own question first, so the arm gives refusal 10 at that question (item 73).

**First failed query** (Q151, Q156). Pin discovery starts with `Route(GitDir)` in step 2 under `ObservedEnv`. An active relative command include fails there. An effective empty hooks setting fails `Route(HooksPath)` in step 3. This question asks for the absolute directory. Item 50’s hook-file query is a test control only. In the inactive fixtures, step 4 consumes DD9’s typed candidates at the command variable or file respectively. Check the exact CC2 errors and the launch sequence through `ask_with`.

Refusal 6 is decided after the walk, against the final scope, so the walk's order cannot change it (Q28).

**Refusal 5's scope (amended for Q100).** `WorktreeList` is asked of the operated repository alone, once per complete arm. Count calls by repository through `ask_with` and assert none at close (Q136). The two checks of a main worktree that no entry names, and of the common directory's `core.worktree`, run only where the operated repository is a linked worktree, which `GitPins::resolve` knows from its common directory. The `gitdir` of every administration directory in scope is read wherever it lies. Positive tests hold the distinction: a plain nested clone, a submodule whose module `config` sets `core.worktree`, and a submodule operated from its own worktree each arm.

### DD11 — The engine: a refused arm launches nothing, by type

**`SpanPin`.** It no longer derives `Default`: `enum SpanPin { Pinned(Box<PinnedCheckout>), Unchecked(NoRepository), Refused(RefusedArm) }`.

- `NoRepository` is `DirectoryAbsent` or `NoRepositoryInAncestors`, decided without Git (D3, Q49). One walk up from the canonical operated directory decides it, testing each directory for a `.git` entry and then for refusal 3's shape, as Git's discovery does (amended for Q105; item 70). It returns the entry's checkout, refusal 3 naming the first bare shape it meets, or `NoRepositoryInAncestors`, so no `NoRepository` is made over a bare repository. `expected_checkout`'s walk in `pins.rs` becomes that walk.
- `RefusedArm` carries the typed `GitPinError` and its evidence. `Refused(None)` and `ArmCheckoutError::{Spawn, Refused}` go, and with them the `NotFound` → `Spawn` mapping in `resolve_pinned` (`worktree.rs:216-222`).
- The step slot is `Option<SpanPin>`, so "no step armed" is `None`, not a fake `Unchecked`.

**The arm token.** `begin_effect_span` and `begin_step_span` return `Result<ArmedSpan, RefusedArm>`.

- `ArmedSpan` is a non-`Copy`, non-`Clone` zero-sized proof with a private constructor in `heads.rs`. Only `Pinned` or `Unchecked(NoRepository)` produce it.
- The functions that launch a seat body take it by value. For an effect that is `provisioned_body`; for a step, the step-body dispatch in `sequence.rs`.
- So a launch path that skips the arm does not compile.
- On `Err`, the caller takes one of two paths, chosen by where the journal stands (amended for Q93):
  - **Before the attempt's start.** Dispatch arms the effect's span before `start_admitted` (`dispatch.rs:396-400`). There `park_refused_arm` in `heads.rs` uses `Park::ruled`. The initial FIFO case in CC10 checks the single `RunParked` with `ArmRefused` evidence, no start or settlement and the replayed park (Q149).
  - **After it** (Q93, Q130). Share `settle_refused_arm` for sequence steps and the verify re-arm. It appends one `EffectIndeterminate` via `append_gate_defect` with `GATE-CHANGED-TREE` and `ArmRefused` evidence. The sequence returns `StepVerdict::Ended`. Verify returns immediately from `run_with_snapshot`. Neither appends `RunParked` while the effect is in flight. Replay folds the settlement to park.
  - **The test.** It drives a two-step sequence whose supplied Git program fails the arm's route questions once a marker file outside the checkout exists, which the first step's driver writes. The first step closes clean, since its close asks only the two data questions. The test asserts that no driver of the second step launched, and that replaying the journal folds to the park with the typed evidence. The scenario's former FIFO `.gitignore` is met at the first step's close, never at the second step's arm.
  - **Verify with a snapshot** (Q130). Pass the initial token by value to `run_with_snapshot`. With no snapshot it goes to the body. The snapshot branch consumes it before `snapshot_and_resync`, retains the setup-failure exit and on success replaces the effect pin and token via `arm_observation`. Only a fresh success reaches `verify_armed_delta_head` and then `provisioned_body`. A supplied Git program fails the second arm alone. Assert snapshot success, both arm calls, absence of the body marker, exact settlement and replay. On success check the new head and one launch.

**The panel span.** `PanelSpan::open_under` stops arming a second pin. It takes the active span's `PinnedCheckout`, so the carry reading routes through the one arm (ruling 5), and `arm_pinned_checkout_result` goes. That removes the only other arm path, and its coverage items (`carry/record.rs:149-152`).

**Evidence** (Q94, Q124, Q125). `TreeEvidence::ArmRefused { arm_refused, cause }` serializes `RefusalLocation` untagged as the canonical path string in the existing display encoding or an object with just `variable`. Use the typed name from DD8 in the latter. Never substitute a workspace path, null or the variable's value. Match CC10's complete examples, including `GIT_DIR` empty and both command origins. The closed cause is serialize-only.

- `Refusal` carries `refusal` from `ArmRefusalKind::number`. For 10, match the two DD10 forms (`Arm` for a question and `NonRegularIndex` for inspection). Only a question carries `question`, `outcome` and an optional `diagnostic` with typed exit code or signal where applicable. Inspection carries only `precondition: "non-regular-index"` beside the number. CC10 pins the exact shapes.
- `Decision0164 { kind }`: the closed `Decision0164Kind` (DD10), serialized `primary-commondir`, `worktree-config-enabled` or `unresolvable-entry`, never a number;
- `Resolution { errno }`: an I/O error while the arm resolves the checkout, `NotFound` included, by its errno, never a `Debug` string.

**At close** (Q148, Q149, rulings 2, 3 and 8). The caller supplies the observation stage to `pin_error_evidence` using the closed choice `Arm` or `Close`. A post-start re-arm is still an arm. Only arm uses the numbered projection. Match pin errors exhaustively. For close, serialize `TreeEvidence::NonRegularIndex { non_regular_index }` using the existing path display encoding. Keep `DirectionManifestTooLarge` for all three close limits and `DirectionChanged` for the earlier changed config. The index has no process fields. Use `append_gate_defect` and the existing fold for the marked reason and structured park copy in CC10. No reader branches on these keys and no frozen event changes.

**Question evidence** (Q151, Q154, Q156, rulings 3, 5 and 8). One serialize-only `QuestionEvidence` projects the question and `Unanswered` by exhaustive match for both stages. Use stable kebab-case question names. Preserve code and signal as distinct variants of the failed outcome. Include the first diagnostic line only when present. Never derive the variant from it. CC2 and CC10 pin complete encodings. Flatten these fields into the numbered cause at arm. For `CloseQuestion` use `TreeEvidence::CloseQuestion { close_question, cause }` with the displayed canonical region top and just the question evidence. Reuse the existing indeterminate settlement and park path. Mapping this case to `Unreadable::End` discards all three facts.

Wire the close encoder with its first producer in group 2. Group 5 reuses the projection for arm and checks both journal paths. Neither path requires a new event or a replay parser.

**File budgets.** `arm_observation` moves from `dispatch.rs` (787 lines) to `heads.rs`, where span logic lives, so the park adds at most a call in `dispatch.rs` and `sequence.rs`.

### DD12 — The box claims what its mounts deliver: the operated repository alone

**Operated mounts and decision 0164 at build**

- the operated `.git` entry as a mountpoint: a directory self-bound read-write, a gitfile read-only, and the git and common directories it names inside the worktree self-bound;
- the read-only leaves `config`, `config.worktree`, `commondir`, `gitdir`, `info/` and `worktrees/*/{commondir,config.worktree,gitdir}`, each opened beneath its sealed source's handle (U8k);
- U8k's refusal of a leaf that is a symlink, which also meets the corpus's operated symlinked `info/` and `worktrees/<name>/commondir` (Q82);
- the private store's mounts (decision 0138);
- decision 0164's checks at build, including `exec` and doctor calls without an arm. Move the shared preflight in `namespace/workspace.rs::git` above the `private_common` branch and any Git mounts (Q80, Q120, rulings 5 and 9).
  - Keep the existing primary `commondir` check even when there is no sealed Git metadata. With metadata, call `refuse_unsafe_git_at_arm` once on the sealed git and common directories. Keep the missing-metadata refusal for private builds.
  - Check the host common `config` that `git_private` actually binds. `ask_with` runs `Decision0164(OwnFile)`, then `Decision0164(IncludingFile)`, short-circuiting on either enabled result or unanswered listing (DD23). Each has DD7's deadline. A failed listing gives `GitArmRefusal::ConfigUnanswered { path, listing, cause: Unanswered }`. Test private and ordinary direct builds outside any arm with the masked enable, a bare enable, a clean control and a timeout on each listing. Assert the typed cause and canonical host path.

**Fixed:** `--tmpfs hooks` only where `hooks` is a real directory, observed with no symlink on its path. There is no mount where `hooks` is absent or a symlink (D9; `workspace.rs:370`). The tmpfs stays on the common directory's `hooks`, where `workspace.rs:370` already puts it, which is the default hooks directory Git takes in a linked worktree too (Q111).

**Cut, adopting simplicity §4 on M2's evidence.** Every nested-repository mount goes:

- `bind_modules`, `bind_nested_git_dir`'s nested use and `bind_nested_entry`;
- `nested_git_mounts`, `discover_nested_git` and `MountRoots`;
- `GitArmRefusal::NestedGitOutsideWorktree`;
- the build's re-walk refusals 1, 2, 3, 5 and 6, and the arm’s route walk at build. Only the decision 0164 file checks remain (Q80, Q118).

Why:

- **No reach.** The close records every nested route and refuses any change at both boundaries before any engine read (D12). The container boundary never had these pins.
- **They broke ordinary work.** The module `config` pin turns boxed `git submodule update` into `fatal: could not set 'core.worktree'` (M2). The spec required that command to close clean in the box.
- **They were the source of round 19's findings.** Three of the four box findings came from them (adversarial 3, correctness 2 and 3).
- **A second home.** The re-walk re-decided, at every call, what the arm and the close already decide (ruling 5), at the cost of a walk, Git questions and a 120-second deadline per boxed call.
- **The tree no longer steers a mount.** With them gone, every mount of this class comes from the sealed reach, so no seat-made symlink or entry can steer one.

**A cost kept (amended for Q75).** The pins of `worktrees/*/{commondir,config.worktree,gitdir}` pin a stale worktree's administration directory too, so a boxed `git gc` cannot prune it, and exits 0 (item 67). The pins stay: they are decision 0164's, and they hold every sibling's `gitdir`. The close is clean, since the leaves are unchanged, and the guide names the cost with its remedy, `git worktree prune` outside the box. The in-box test asserts the host postcondition: the directory kept, its `gitdir` and `commondir` unchanged in bytes and inode.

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
The typed conversion at `nested_git_paths` lands in the same increment that removes `GitPinError::Refused` (Q139).

**Repository walks.** `Observer` is built once, by the manifest's one constructor (D17), and walks every git and common directory in scope through `classify` (DD4) and `owner_of` (DD5).

**Module identification** (Q152, rulings 2, 5 and 10). At a directory reached in `Scope::Modules`, use the existing metadata reader to observe the no-follow `HEAD` kind. One pure decision implements CL5. A prefix stays `Modules` under the enclosing budget. A root switches to `Admin` under its own canonical key. Keep I/O out of DD4’s name classifier. Retire the regular-pair test in `is_git_dir_with` and its box wrapper when DD12 removes that consumer. Carry the metadata-error test to the new observation. DD9 sees a held root once, lists the canonical regular target with the module base and preserves all route components. Item 96 rules out making root detection depend on a regular no-follow `config`.

### DD14 — The two data questions, and one gitlink parser: `git/index.rs`

`nested.rs` becomes `index.rs`. It holds `IndexStage`'s parse, the one parser of `160000` gitlinks, which is public to `brokkr-runtime` so `worktree.rs:268`'s copy goes (D17), and the ignored listing asked without `--no-empty-directory`.

The common index precondition uses no-follow inspection before either question, at arm and after `ComparedClean` at close. Absence and a regular file permit the questions. An observed different kind gives DD10's `NonRegularIndex` at the canonical index entry. A real metadata error retains typed I/O. Test the FIFO at arm and separately after a successful arm. Count zero launches of both questions during the failing observation only. The successful arm still runs its questions (Q125, Q149, rulings 8 and 9).

After a successful inspection ask `IndexStage` then `Ignored`, returning at the first failure. The arm maps it to `ArmRefusal::Question` and the close maps it to `CloseQuestion` with the repository that supplied the data. Use the same typed result for process and parser failures. A regular but bad index exercises the first question. The FIFO ignore file exercises the second after a successful listing (Q154).

### DD15 — Measurement: one corpus enum drives every instrument

**The corpus.**

- `enum Layout`, with `const ALL`, lives in `crates/brokkr-hands/src/hands/git/corpus/`, under `#[cfg(any(test, feature = "test-support"))]` (amended for Q95). That is the crate's existing test-only feature, which no shipped build enables and the public-API snapshot does not take. `brokkr-runtime` enables it through a dev-dependency edge, `brokkr-hands = { workspace = true, features = ["test-support"] }`, as `brokkr-drivers` already does. So the pins' tests, the namespace tests and the `Engine::drive` tests share one `Layout`, one set of builders, one `expect` and one operation table, and no fixture is copied. The corpus is split by responsibility:
  - `ordinary.rs`, for the floor and the shapes beyond it;
  - `routes.rs`, for the route kinds;
  - `refused.rs`, for one layout per refusal;
  - `operations.rs`, for the operation table (Q102).

  `git/tests.rs` does not grow past its ceiling.
- Every builder takes a `GitEnvironment` with its own `HOME`, and never the runner's (ruling 9).
- `fn expect(layout, boundary) -> Expect` is exhaustive, so adding a layout fails to compile until each instrument decides it. `Expect` is `Arms`, `RefusedAtArm(RefusalKind)` or `BoxRefused(BoxRefusal)`, where `RefusalKind` names a numbered refusal or a decision-0164 one (DD10, amended for DD23). `BoxRefusal` is `LeafIsSymlink(leaf)`, `StoreNotShown` or `AlternateNotShown`. Under the namespace box, `LeafIsSymlink` is the expectation of git-new-workdir, `repo`'s classic form, and the operated symlinked `info/` and `worktrees/<name>/commondir` layouts (amended for Q82).
- `fn operations(layout, boundary) -> &'static [Operation]` is the one operation table (amended for Q102). Each `Operation` runs its command and asserts its host postcondition, never its exit alone. Beside a stale worktree, `git gc`'s postcondition is the administration directory gone unboxed and its parent gone only in the sole-entry fixture, and kept in the box with its pinned leaves unchanged (Q75). `git worktree add` outside the checkout applies unboxed only.
- A test asserts that every `ArmRefusalKind` but refusal 9 has a layout naming it, `Budget` among them (Q92).

**Corpus additions this visit:**

- a relative-paths linked worktree, and its first add's cost (Q68);
- `GIT_CONFIG_SYSTEM=/dev/null` (Q71);
- an unreadable `~/.gitconfig` and an unsearchable `~/.config/git` (Q69);
- the include loop (Q70);
- the analyze visit's (Q75 to Q103): the reported gitfile route's armable form, `mods` naming a directory outside the checkout (item 68, Q98); a module's `core.worktree` through the tracked symlink `w` (item 62, Q84); a symlinked `modules/` kept at its depth (item 63); an empty shared `init.templateDir` (Q76); refusal 7's newline form (Q89); refusal 8's command-scope form with its key in another case (Q91); `GIT_DIR` beside a primary `commondir` (Q81);
- the seventh clarify visit's (Q104 to Q108): `core.hooksPath = .hk/hooks` through a tracked `.hk`, a `.git/hooks` symlink through a tracked `.hk2`, and a global `init.templateDir` through a worktree `tl` (item 69); an operated bare repository, a subdirectory of one, and a bare shape between an operated subdirectory and its `.git` ancestor (item 70); an absolute `HOME` holding `~` (item 71); refusal 8's `%(prefix)/` forms and its inactive `~<no such user>/` include, and refusal 10's forms Git cannot expand (item 73); a bare shape at `a` beside a `.GIT` at `z`, for step 4's order (Q108);
- the eighth clarify visit's (Q110 to Q112): the deinit'ed submodule whose module `config` includes `../../../tools/x.cfg` and names an absolute hooks directory (item 75); refusal 8's relative hooks path read by a repository with no region, in the global configuration beside that submodule, in the module's own `config` and in a template's (items 74 and 76); a template's `config` with an absolute include, a relative include and a `core.worktree` (item 77); and an operated linked worktree whose common `hooks` runs through a tracked `.hk3` (item 78);
- the ninth clarify visit's (Q114): templates holding a relative `hooks` link into the superproject's worktree (items 79 and 89, with an uninitialized gitlink and no module store, Q122), a symlinked hook file, an `objects` link to a store of more than 512 objects, an absolute `commondir` into an ignored directory (item 80), an `objects/info/alternates` (item 81), a `modules/lib` and a `worktrees/x` (item 82), each `RefusedAtArm` with refusal 8's kind; and a template of directories and regular files holding a `HEAD`, an `info/exclude`, `hooks/pre-commit` and a root `gitdir` (item 83), which `Arms`;
- the second design visit's (Q115 to Q117, DD23):
  - a submodule after `git sparse-checkout set d1`, the same deinit'ed, and a plain nested clone whose own `config` enables the extension, each `RefusedAtArm(Decision0164(WorktreeConfigEnabled))`;
  - a nested clone whose `config` sets no extension but includes a file that does, beside a `config.worktree` that sets `core.fsmonitor`, which `Arms`;
  - both histories of the remedied sparse module (item 90, Q132), both `Arms`, with `git submodule update` and `--init --recursive` in its operation table;
  - the operated masked enable, expecting `WorktreeConfigEnabled` (Q118), and the shared and held include convergence of DD9 (Q126),
  - a global `init.templateDir` naming a template whose `config.worktree` includes an absolute tracked file while its `config` sets no extension, which `Arms`. Its test changes that file after arm and expects the close to refuse. Its positive control is a `git clone --sparse`, which runs the fsmonitor the change set (M8).

For Q141–Q149 reuse those builders. Add both template value forms and both LFS states. The converging include layout has a passing and an over-budget variant. Use one sibling parameter for the two states of each administration fixture. Reuse the plain layout for CC9’s post-arm flood and the FIFO introduced by a running seat.

For Q150–Q158 parameterize the same builders by origin, condition, retained config form and initial hook presence. Use a disposable `F` outside any enclosing repository for MS3. The known `src/one` fixture and the external `mods` link carry explicit discovery expectations. Keep the invalid index and FIFO ignore file as post-arm changes.

**The census** (`git/tests/census.rs`, Linux; a missing `strace` fails it in CI) runs every `Expect::Arms` layout. Its routes take in the path Git spells to the template it copies, so the mutation that drops hooks and template route components fails it, naming `.hk` and `tl` (Q104).

- **Starts** (Q157). Freeze the builder’s expected starts by spelling with a closed expectation of a specific git directory or negative discovery. Union actual walk and link starts into that plan. No production walk filters the independent set. Compare the required directories and observed class-3 probes against actual membership, retaining full probe names. Skipping tracked `src` must leave a real trace of `src/.git` (item 98).
- **Operations** (Q158). Keep the schedule keyed by layout, start and operation, and match terminal results against MS3. Check postconditions and collect fresh route answers using DD7’s parsers. Require the exact final key set before using report destinations. A failed switch or missing answer cannot shrink the set. A negative discovery is legal only at its predeclared start and only with the expected trace. Keep the sweep’s changed-answer policy separate.
- **Trace** (Q153, Q158). Parse file and process records into typed events at the edge, pairing unfinished calls with resumes per task. Reconstruct process lifetimes, cwd and descriptor state from creation to termination, including child activity interleaved before the parent’s resumed creation result. Track successful image changes in order. Incomplete capture fails before the path and program verdicts. A helper’s evidence includes the resolved image and the installed script lineage. Apply MS3’s closed program classes and script/utility table, resetting script ancestry on exec. Failed path searches supply probes only. Test item 97’s ancestry and foreign substitutions as inputs to the pure classification. Do not execute unrelated programs.
- **Limits** (rulings 2, 3, 5, 9 and 10). All three checks belong to the Linux test instrument. Use the existing builders and typed Git answers. No production process registry, second walker, new trait or parser of translated Git errors is needed.

**The sweep** (`git/tests/sweep.rs`, Linux and macOS).

- Match `Record` exhaustively (Q127). Re-point each eligible `Symlink`. Generate both a marker replacement and a link to one for each eligible `Present`, `Identified` and `Regular`, plus an append for `Regular`. Cover `Absent` and `Unreadable` by creation or making readable as applicable. `Special` contributes no file or directory replacement. Keep MS4's fixed creations. Assert the exact two mutations for a `Present` child of hooks. A new record kind requires a compiler-checked choice (rulings 2 and 9).
- Restrict the plan before execution (Q144). Use DD2 on the destination and parent of each write under a canonical, fixture-owned root. A link entry and a write through it have different destinations. Reject indeterminate checks. Keep excluded paths, reasons and candidate counts distinct from the executable cases. Compare the exact two-route plan in MS4 in memory, including the root and platform-specific ancestors. An unsafe generator mutation must fail before any write.
- For Q145 select the two-span representatives by intersecting the walk with MS4’s eligibility rule over the armed records. Do not decide eligibility by trying removal until one passes. Check the first close before rearming. Use a marker worktree with its own `.git` for discovery. The separately recorded hooks directory gets the single-span controls in MS4.
- For Q142 key plain Git observations by spelled start and question. Represent an original, new or lost start separately from a typed answer or an unavailable answer. Use DD7’s parsers and outcomes, with the plain Git invocation. Do not feed pin results to this comparison. Skip starting in a file, keep querying its consumers and compare an existing start by spelling even if its target moved. An absent required baseline is a test error. After mutation any loss, new start, unavailable answer, difference or marker sets the one changed flag independently of refusal. Test exact plan entries, probe calls and MS4’s totals on the pure comparison and on real links (0071 rulings 2, 3, 9 and 10).
- Sweep `:(optional)inc.cfg` as a literal file, excluding only layouts refused at arm for the prefix (Q134). Generate MS4’s inert data controls in isolation. Count each unique layout and control path once in attempts and once in the control subtotal. A template's `shallow` remains direction (Q133).
- Its oracle runs the operator's `git submodule update --init --recursive` last, after its other questions, and counts only that command's markers, so a held module's direction and a template's are measured (Q110).
- Beside its `git init` outside the checkout, the oracle makes a `git clone --sparse` of the operated repository, so a template's `config.worktree`, which only a repository that enables the extension reads, is measured too (M8, DD23).
- If its duration on CI passes 12 minutes on a host, it moves to a CI job of its own, as the change already allows (`.github/workflows/ci.yml`).

**Behaviour assertions** (`git/tests/git_behaviour.rs`) add M1's command-scope order and M2 to M5 to the measurement delta's list, and items 62 to 68. The second design visit adds M6 to M8, items 84 to 86: where Git takes the extension, what it reads under it and in which scopes, the sparse submodule's updates, deinit and undoing, and the sparse clone that reads a template's `config.worktree` (DD23).
Add items 87–93 in the same suite. Include the retained-store control, exact inode results after the sparse remedy, start eligibility, the two template framings and the six administration additions.
Add items 94–96, 98’s discovery results and 99 on both hosts. Keep item 97 and the actual discovery probes in the Linux census.

**Ordinary work** runs through the pins (`git/tests/ordinary.rs`), through `Engine::drive` (`brokkr-runtime/src/engine/direction_tests.rs`, new), and in the box on Linux CI (`namespace/workspace/direction_box_tests.rs`, new). Boxed `git submodule update` is now among them (DD12). Each iterates `operations` over the layouts whose `expect` is `Arms` for its boundary (Q102). So the in-box test runs, among others, the LFS-filtered add, the shallow deepen, the recursive update over initialized submodules and the commit in a plain nested clone, and asserts each command's exit, its host postcondition and a clean close.

- One LFS operation takes the two initial store states (Q143). Supply the test global filter to the command’s actual home, including the private box home, without changing repository config. Verify the origin and use MS5’s staged pointer and host tree assertions. Exercise the extra file in independent negative runs. Do not treat a synthetic tree as a filter measurement.
- For Q147 use item 93’s layouts through the pins and Linux box. Confirm parent preconditions, successful additions and unchanged configuration. Assert exact paths from CC4 and BX2. The second call builds on the resulting state in both sibling cases.
- Assert the exact pairs executed from the shared table, including the entire unboxed set through both the pins and engine. No separate engine allow-list (Q129, ruling 5).
- Beyond ordinary work, write the held module's included file and its absolute hooks directory's `post-checkout` separately through all three instruments. Check successful writes, observed bytes and exact canonical file evidence for each. The include edit and new hook follow different DD6 phases. Test the competing shared edit separately (Q131, Q155).
- Baseline proof follows MS6. Record failures where behaviour changed and observed successes where it was preserved. A literal tilde in `HOME` already arms. Assert the new recorded location and bind the success by a compiling mutation (Q128, ruling 9).

**The reported routes, in the box and on round 19's code (amended for Q98, Q101 and Q84).**

- **Baseline** (Q150 corrects Q98). Follow MS6’s two comparisons. Only the operator’s original in-tree layout has the review’s measured clean close. The external layout keeps both stores and changes only `mods`. On `d089a694b3` the old canonical store key drops from the new map, predicting `DirectionChanged` at `F/old/lib`. DD2 and DD6 must instead name `F/repo/mods`. Record both arms and both exact closes with their revisions. An actual old result is still required. Item 68 proves a Git observation only. The separate gitfile edit also changes its digest.
- **In the box, on Linux CI,** each intermediate component is changed: `mods` re-pointed, `x/y` replaced by a symlink on a gitfile's route and on a `commondir`'s, `w` re-pointed on a module's `core.worktree` route, and `.hk`, `.hk2`, `.hk3` and `tl` re-pointed on a hooks directory's and a template directory's route (Q104, Q111, Q112). Each change succeeds, and the close refuses, naming the component.

**The marker (amended for Q83).** `nested_symlinked_git_dir_change_refuses_for_work_and_gate_seats` and `nested_commondir_change_refuses_for_work_and_gate_seats` move to the armable variants of their layouts, the git directory and the mirror in an ignored directory. They check `lib/M`, and a positive control makes the check live: the test's own plain `git status` in the superproject, with no pin, then writes it. Each binds by the mutation that removes the close's comparison, under which `direction_changed` is missing.

**Refusals.** Each refusal has a pins test and an `Engine::drive` test that asserts no marker, in `git/tests/refusals.rs` and `engine/arm_refusal_tests.rs`. Refusal 9 is tested through `decide_reported`. The box's decision-0164 refusals are tested at build, in a span's box and in `brokkr exec`'s (Q80).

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

**What remains, in `brokkr-core`, `brokkr-cli` and the rest of `brokkr-runtime`,** gets a test that asserts an exact value or variant, or loses code that cannot be reached. Exact coverage runs in CI only, and the evidence records it pending until its run id exists.

**A guard left out (amended for Q96).** A guard left out because the gate would count it unreachable gets a comment at the omission. The comment names the removal-control test of the invariant that makes the guard unreachable, and that test binds by the mutation that breaks the invariant (ruling 9). Each such comment opens `guard omitted:`, so one check finds them all. Task 10.2 asserts that each names a test the suite lists, and that each such test's mutation is recorded.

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

### DD19 — The analyze visit, Q75 to Q103

The analyze visit read the change at `1b3bdbf599` and returned 29 findings with the result drift in specify. The specify phase's revision answers each in dependency order: the proposal and the deltas first, then this design, then the tasks. The proposal's Clarifications hold each answer in full. This table says where the design carries it.

| Q | Finding | Rated | Carried in |
|---|---|---|---|
| Q75 | boxed-stale-worktree-prune | Medium | DD12's kept cost; DD15's host postcondition |
| Q76 | empty-shared-template-value | Low | DD9: an empty shared value names no template directory; refusal 8 takes only a non-empty value |
| Q77 | unreadable-location-mutation | Medium | DD9's bindings |
| Q78 | include-loop-mutation-budget | Low | DD9's bindings; DD7's counting seam |
| Q79 | nested-config-decision-amendment | Low | Migration Plan, decisions |
| Q80 | box-owner-of-worktree-config-refusal | High | DD12's kept list; DD7's `Decision0164` question |
| Q81 | arm-refusal-precedence | Low | DD10's order, stated once in the close-check delta |
| Q82 | symlinked-leaf-corpus-expectation | Medium | DD12; DD15's `expect` |
| Q83 | fsmonitor-removal-control-unreachable | Medium | DD15's marker |
| Q84 | module-worktree-route-components | High | DD2's `NextStepFile::Worktree`; DD9's `core.worktree` routes; DD15 |
| Q85 | admin-root-classification | Medium | DD4's `Scope` |
| Q86 | data-question-invocation | Medium | DD7's two kinds of question |
| Q87 | question-outcome-evidence | Medium | DD7's `Ran` and the launch |
| Q88 | malformed-answer-refusal | Medium | DD7's `AnswerShape`; DD10's `Unanswered` |
| Q89 | git-answer-framing | Medium | DD7's framing table; DD8's newline refusal |
| Q90 | bounded-git-answer-truncation | High | DD7's whole answers |
| Q91 | command-key-origin-case | Low | DD8's attribution by position |
| Q92 | arm-refusal-kind-coverage | Low | DD10's eleven kinds and `refusal_kind` |
| Q93 | sequence-step-refusal-transition | Medium | DD11's two paths, and its test |
| Q94 | arm-refusal-evidence-shape | Medium | DD11's `ArmCause` |
| Q95 | shared-corpus-visibility | Low | DD15's corpus under `test-support` |
| Q96 | omitted-guard-control | Low | DD16's guard left out |
| Q97 | green-build-refusal-dependency | Low | Migration Plan |
| Q98 | round19-gitfile-baseline | Medium | DD15's reported routes |
| Q99 | system-device-removal-control | Medium | DD9's bindings |
| Q100 | worktree-list-scope | Medium | DD10's refusal 5 scope |
| Q101 | boxed-intermediate-route-evidence | Medium | DD15's reported routes |
| Q102 | ordinary-work-box-coverage | Medium | DD15's operation table |
| Q103 | ratchet-invocations | Info | tasks 11.4 |

The three Highs each name something the design lacked: a route component it did not record (Q84), a refusal of the box it seemed to drop (Q80), and an answer it did not read whole (Q90). Each answer closes the gap in the record before any code is written. The analyze visit flagged none as a security finding (decision 0109 ruling 2).

### DD20 — The seventh clarify visit, Q104 to Q109

The run's seventh clarify visit read the change at `b802b45f7f` and returned six findings with the result ambiguous. The specify phase's revision answers each in dependency order: the proposal and the deltas first, then this design, then the tasks. The proposal's Clarifications hold each answer in full, and the proposal's items 69 to 73 its measurements. This table says where the design carries it.

| Q | Finding | Rated | Carried in |
|---|---|---|---|
| Q104 | hooks-and-template-route-components-unbound | Medium | DD2's `SpelledPath`; DD5's owners; DD9's hooks and template routes and their binding mutation; DD15's layouts, census and in-box re-points |
| Q105 | unchecked-arm-ignores-bare-repository-discovery | Low | DD11's `NoRepository` and its one walk up; DD10's order, step 2; DD15's layouts |
| Q106 | refusal-7-tilde-form-in-design-only | Low | DD8's `judge`, which refuses no `~` |
| Q107 | canonical-form-beneath-unsearchable-directory | Low | DD2's fourth form and `Step::Unreadable`; DD3; DD9's binding at exact paths |
| Q108 | arm-order-step-4-and-refusal-8-met-as-10 | Low | DD10's order and its test; DD8's first name; DD15's refusal-8 and refusal-10 forms |
| Q109 | q67-disposition-superseded-unmarked | Info | the proposal's Q67 row |

The Medium names a route the design keyed by its resolution alone, `HooksOrTemplate(CanonicalPath)`, with no `Route`: Q84's shape for one more pair of keys. The answer records every route the arm resolves the one way (D1), so no recorder keeps its own. The Medium and Q105 each describe a possible namespace-boxed reach in an operator layout. A clarify visit has no `security-hold` word, so under decision 0109 ruling 2 it carried both with `security` false. Each answer closes its reach in the record before any code is written: the re-point is compared and refused at close, and the bare repository refuses at arm, before any seat runs. The review judges both.

### DD21 — The eighth clarify visit, Q110 to Q113

The run's eighth clarify visit read the change at `36edbbbc49` and returned four findings with the result ambiguous. The specify phase's revision answers each in dependency order: the proposal and the deltas first, then this design, then the tasks. The proposal's Clarifications hold each answer in full, and the proposal's items 74 to 78 its measurements. This table says where the design carries it.

| Q | Finding | Rated | Carried in |
|---|---|---|---|
| Q110 | held-repository-configuration-routes-unrecorded | Medium | DD9's discovery from the configuration Git reads only once it activates or creates a repository, and its `Readers`; DD5's owners; DD7's `ConfigFile` from the operated entry; DD15's layouts, the sweep's oracle and the binding mutations |
| Q111 | linked-worktree-default-hooks-route-start | Low | DD2's `SpelledPath`; DD9's default hooks route from `<common directory>/hooks`; DD12's tmpfs, where it already lands; DD15's `.hk3` layout |
| Q112 | hk2-box-test-listed-inconsistently | Info | DD15's in-box re-points |
| Q113 | tasks-group-0-1-checks-stale | Info | tasks 0.1 and 1.4 |

The Medium found that the configuration records began from Git's report, which answers for repositories with a region alone. So a held module's own `config` reached no listing, and neither did a template's, though Git reads each once it activates or creates a repository. The answer lists both by the one rule, and carries each file's readers as a type, so a relative value's base is decided in one place. A base that only a later repository fixes refuses there.

The visit carried the Medium and the Low with `security` false under decision 0109 ruling 2, each a possible namespace-boxed reach in an operator layout. Each answer closes its reach in the record before any code is written. A held module's and a template's routes are recorded and compared at close. A relative hooks path no record can hold refuses at arm. And the linked worktree's hooks route is compared from where Git takes it. The review judges both.

### DD22 — The ninth clarify visit, Q114

The run's ninth clarify visit read the change at `278e38d286` and returned one finding with the result ambiguous. The specify phase's revision answers it in dependency order: the proposal and the deltas first, then this design, then the tasks. The proposal's Clarifications hold the answer in full, and the proposal's items 79 to 83 its measurements. This table says where the design carries it.

| Q | Finding | Rated | Carried in |
|---|---|---|---|
| Q114 | template-content-route-files-unruled | Medium | DD4's `Scope::Template`, where a symlink is its link alone; DD9's `decide_template` and `TemplateEntry`; DD10's refusal-8 form and step 4's order; DD15's layouts; the sweep's creations in every template directory |

The Medium found that the design walked a template as a git directory's content is, following a symlink from where it stands in the template, while Git copies the link as written and resolves it from each new git directory (item 79). A template's `commondir`, alternates, `modules` and `worktrees` name each new repository's next step the same way (items 80 to 82). The answer refuses each such entry at arm, typed and naming it, under ruling 2, and walks no symlink in a template, so the refusal comes before any budget a link's target would reach. A template of directories and regular files, the form pre-commit, git-secrets and Git's own templates take, still arms (item 83).

The visit carried the Medium with `security` false under decision 0109 ruling 2, a possible namespace-boxed reach in an operator layout. The answer closes that reach in the record before any code is written: the arm refuses the template before any seat runs. The review judges it.

### DD23 — The second council, and the tenth clarify visit's Q115 to Q117

The run's tenth clarify visit read the change at `7d3e55c2b0` and returned one Medium and two Lows. All three come from one Git rule the record stated wrongly: where Git reads `core.worktree` once `extensions.worktreeConfig` is set. The operator's ruling of 2026-12-19 carried them into design. The council's two new positions agree on the answer's form, a refusal under ruling 2 that widens decision 0164's, and differ on what else the class needs. Neither member ran Git. This visit measured what they left open (M6 to M8), and rules on each claim by that evidence; nothing is averaged. The proposal's Clarifications hold each answer in full, and its D5 the rule.

**The rule.** Decision 0164 ruling 4 refuses `extensions.worktreeConfig` in the operated repository. The arm now refuses it in every repository it records.

- **Who is judged.** The operated repository in step 2, on every call to `GitPins::arm_direction` for a repository, before manifest traversal regardless of `container_ro` (Q119). In step 4, every other repository with a region, and every held module git directory. A template is no repository (below).
- **The file judgement.** Read `ConfigFile` without includes from the region’s common directory or the held module git directory (Q118). M6 shows Git takes the extension from that file alone, so no included file can turn it off. An include, the shared scopes and the command scope set nothing Git reads there. The refusal names that `config`.
- **Git's report.** For each repository with a region, the `ConfigListing` the arm already asks types its scope column as the closed `ListedScope { System, Global, Local, Worktree, Command }`. Those are the five scopes git-config(1)'s FILES section names, and the five M6 measured. Any other is `Malformed(UnknownScope)`, refusal 10, met while observing. Step 2 for the operated repository and step 4 for others refuse at the first `Worktree` entry, naming its origin's canonical file, whatever the file judgement found.
- **Why two sources.** The file judgement is the only one for a held module, for which Git lists nothing. Git's report holds it to Git's real reading in every region. A later Git that reads per-worktree configuration under a condition M6 did not see still refuses there, at every arm, on the operator's own layout.
- **What it makes true.**
  - In every layout that arms, no repository the arm records reads per-worktree configuration. So Git takes `core.worktree` from a repository's own `config` alone (item 48), and DD9's `core.worktree` routes need no second source. The places that said so now say why.
  - A held module's `core.worktree` names nothing (Q116).
  - No seat's `git submodule update` meets a sparse checkout's first rewrite (Q117).
  - A seat that enables the extension during a span changes a recorded `config`, and the close refuses it.

**One predicate, typed** (rulings 3, 5 and 10).

- `worktree_config_enabled(list: &[u8], with_scope: bool)` goes, and its boolean with it. The boolean named a listing's shape, which the parse at each listing's edge now decides.
- One pure function `enables_worktree_config` reads the last `extensions.worktreeconfig` of one parsed listing. `is_git_bool_enabled` takes DD7's `ConfigValue`. Bare is enabled, explicit empty, `false`, `no`, `off` and `0` disabled, and unknown values conservatively enabled. A separate scope check rejects any `Worktree` row.
- Apply the same predicates at the four existing call sites. The read-only guard, content-filter preflight and promotion check keep their scoped checks. The build evaluates both file forms in DD12. Never concatenate listings. Report an enabled file check against the canonical common `config` and a scope-only refusal against the worktree row's origin at arm.
- **Operated repository** (Q118–Q120). In step 2 check the regular own file with `ConfigFile` first, then the separate conservative `Decision0164(IncludingFile)` check through the same file-check logic as DD12, then `ConfigList` for worktree scope. A genuinely absent file supplies no own values. Keep the existing fail-closed handling of an unreadable operated config. Reuse the parsed own file at its pair and the scoped report for subsequent observation, charging each once. Every positive check stops immediately. Item 87 refutes the previous claim that reading through includes could only over-refuse. The combined result can hide an own enable with no worktree entry present. Waiting for the optional guard leaves namespace work unchecked.
- **Other repositories.** Step 4 calls `decide_worktree_config` on their records, applying the same own-file and scope predicates and choosing the first refusal by canonical path. A held module has only an own file. No supplementary include-based refusal is added to nested or held repositories (rulings 5 and 10).

**The variant.** Decision 0164's `WorktreeConfigEnabled { path: CanonicalPath }` serves every repository, with its `ArmCause::Decision0164 { kind: worktree-config-enabled }` and its one guide row, whose remedy widens. No number is taken, and `ArmRefusalKind::ALL` is unchanged. `refusal_kind` gives a decision-0164 refusal a typed kind, so the corpus can expect one (DD10, DD15).

**A template is no repository.** Its `config.worktree` stays listed whether or not its `config` sets the extension, because M8 shows a repository Git creates enabling the extension itself and reading the `config.worktree` its template gave it. That file's routes are recorded, or refused by refusal 8, as its `config`'s are (Q110). So a template whose `config` enables the extension adds nothing a refusal would hold, and it is not refused on that account.

**The remedy, measured (M7).** In the repository's worktree, run `git sparse-checkout disable`, then `git config --unset extensions.worktreeConfig`. A held module is first initialized with `git submodule update --init <path>`, or its git directory is removed. Both positions ended their remedy with a `git submodule update` to restore `core.worktree`. M7 shows it is not needed: where no file Git reads sets the key, the update leaves the module's `config` as it was, inode included.
If an update had restored the key before the remedy, later updates replace the inode with identical bytes. Both histories close clean (item 90, Q132).

**The cost.** A submodule, nested clone or held module with a sparse checkout parks every run until it is undone, and `scalar clone` makes one by default. The commission requires ordinary submodules. This refusal covers the extra per-worktree configuration. Decision 0164 already rejects it when the operated guard detects it, but that guard is conditional (Q119). The engine's own reads already refused a populated one at `d089a694b3`, after the seat had run (Context). The arm now refuses it before any seat runs.

**The council, claim by claim.**

| Claim | Position | Ruling | Evidence and principle |
|---|---|---|---|
| R1, §1: widen decision 0164's refusal beyond the operated repository | both | **adopted** | Ruling 2's form, for a layout no commission names, by decision 0164's existing variant and predicate. One rule answers all three findings, and adds no refusal number, Git question or vocabulary. |
| R1: refuse a template whose `config` enables the extension | robustness | **rejected** | A template is no repository. M8: a repository Git creates enables the extension itself, so the template's `config.worktree` is listed either way (Q110), and its routes are recorded or refused by refusal 8 as its `config`'s are. A refusal would hold nothing more, and its layout would bind nothing the template tests do not. |
| R1: a nested repository's linked worktree, with `worktrees/<id>/config.worktree`, as a layout of its own | robustness | **rejected** | M6 measured it. The judgement reads the common `config` that linked worktree shares, which the nested clone's layout binds. |
| §1: judge every recorded configuration file, an include and the shared scopes among them | simplicity | **rejected** | M6: Git takes the extension from a repository's own `config` alone. A global or included value would park every run over what Git ignores, a fail-closed cost with no reach behind it. The include layout binds the exact judgement against this form. |
| R2: judge the own `config` and the files it includes | robustness | **narrowed to the own `config`** | M6 again: an include that set the extension made Git read nothing. For the operated repository keep the conservative include check separately. A combined listing alone misses item 87 (Q118). |
| R2: Git's report, a closed scope where `worktree` refuses and an unknown scope is refusal 10 | robustness | **adopted** (DD7) | The scope column is parsed anyway, and a string vocabulary is a missing enum (ruling 3). Its `Worktree` arm checks D15's FILES reading on the operator's own layout at every arm, which no corpus can. |
| R2: the predicate's boolean becomes the listing's type; a table test of `is_git_bool_enabled` | robustness | **adopted** | One predicate over parsed entries for decision 0164's existing callers and both arm steps (ruling 5). The table test pins the fail-closed reading: `false`, `no`, `off`, `0` and the empty value disabled; a bare key, `true`, `yes`, `1`, `2` and an unknown word enabled. |
| §1: move the operated repository's check to step 4, for one home at arm | simplicity | **rejected** | It changes the pinned arm order and removes no call site, since the box keeps its build check for `brokkr exec` and the doctor's probe (Q80). The one predicate is the one home, and its callers stay where their decisions are. |
| Position 1 on keeping the box unchanged | simplicity | **limited to nested repositories (Q120)** | The box pins no nested repository (DD12), and a seat's change to a nested `config` refuses at close. The operated repository needs the build check on both store branches. |
| R3: refusal 9 checks every route key's source, `(file, key)`, against the record | robustness | **rejected** | Git lists route keys the rules say name nothing: a repository's own `init.templateDir` (item 49), and a `core.worktree` in an include, the global scope or the command scope (item 48). A source check would refuse those layouts, or carry R4's table to tell them apart. Within the five owned scopes, discovery lists every file Git names, and one function routes every route key in each (DD9). The one role it did not route, per-worktree configuration, now refuses, and the scope check measures that at every arm. |
| R4: a closed `(RouteKey × ConfigRole)` table, held to Git by a 60-cell behaviour matrix | robustness | **rejected; its one cell is a behaviour row** | A matrix enumerates the roles already known, and the finding came from a role nobody had listed. The scope check catches an unlisted role on the operator's own layout instead. The row asserts M6 and M7 on every CI host (DD15), which is what the finding asked. |
| R5: a closed `Extension` enum, an unknown extension refused at arm | robustness | **its reading adopted (D15); the runtime table rejected** | git-config(1) documents nine extensions: one adds a file, and refuses; one fixes a base (Q68); seven name no direction. At format 1 Git itself fails on an extension it does not know, which the arm meets as refusal 10 (item 34), and at format 0 it ignores one. A runtime table would park every ordinary layout whose extension it missed, a blobless clone's `partialClone` among them. It would also hold this axis to a standard D15 holds no other to. |
| R5: a typed `ObjectId` in the gitlink parser | robustness | **rejected** | It has no consumer: the close compares gitlink keys alone, and allows a changed object id (DD6, D17). |
| R6: the cost asserted absent from every ordinary layout | robustness | **not added** | Every ordinary layout already expects `Arms`, and every ordinary operation a clean close. A builder that enabled the extension would fail at arm, and an operation that did would change a recorded `config`, each naming it. |
| R6, §1: measure the remedy before the guide states it | both | **measured** (M7) | Both positions' last step, a `git submodule update` to restore `core.worktree`, is not needed. Where no file Git reads sets the key, the update leaves the module's `config` as it was. |
| R7: the order and the evidence | robustness | **adopted** | Step 2 for the operated repository, unconditionally (Q119). Step 4 for every other, after refusal 8, by canonical path. Decision 0164's kind and `ArmCause`, and no number. |
| §2: cut the listing of `config.worktree` | simplicity | **rejected** | M8: `git clone --sparse` enables the extension in the repository it makes, which then reads the `config.worktree` its template gave it, though the template set no extension. So the listing has a consumer, the operator's next plain Git. For a region the cut is moot, since Git's listing names no `config.worktree` once the extension is refused. Q110's rule stands for held modules and templates alike, and the sweep's oracle makes a sparse clone to measure it (DD15). |
| §3: D15 gains git-config(1)'s FILES scopes, as a reading | simplicity | **adopted, and checked** | D15 records it, with the nine extensions, and the scope check measures it at every arm. |
| §4: one sparse-submodule layout with a deinit argument, one behaviour row, one measured item | simplicity | **adopted, with three layouts more** | A plain nested clone binds the region branch apart from a module's. A nested clone whose include sets the extension binds the exact judgement. A remedied submodule binds the remedy's clean ordinary work. |
| §4: no `w` variant of the layout | simplicity | **adopted** | On `d089a694b3` it is Q84's reach, since that code records no `core.worktree` route at all, and after this change it refuses at arm as the plain layout does. So it would assert nothing the plain layout and Q84's baseline do not. |
| Offer: refuse every held module and template whose configuration names a route | simplicity | **rejected** | No new evidence reopens Q110. The general rules hold those routes, and the saving is modest, as the position says. |

**Carried in.**

| Q | Finding | Rated | Carried in |
|---|---|---|---|
| Q115 | core-worktree-in-config-worktree-unrouted | Medium | this DD's rule and predicate; DD7's `ListedScope` and `UnknownScope`; DD9's `core.worktree` routes; DD10's step 4 and `RefusalKind`; DD15's layouts, behaviour rows and the sweep's sparse clone |
| Q116 | held-module-config-worktree-survives-deinit | Low | this DD's rule; DD9's `Readers`; DD15's deinit'ed layout |
| Q117 | sparse-submodule-update-rewrites-module-config | Low | this DD's remedy (M7); DD15's remedied layout and its operations |

The visit carried the Medium with `security` false under decision 0109 ruling 2, a possible namespace-boxed reach in an operator layout. The answer closes that reach in the record before any code is written: the arm refuses the layout before any seat runs. The review judges it.

### DD24 — Second analyze return, Q118–Q140

The proposal's Clarifications table identifies each finding. DD4, DD6–DD7 and DD9–DD15 above incorporate the answers at the points where a reader implements them. DD23's amendment keeps both prior council positions visible and corrects the assumptions contradicted by items 87–90. No new service boundary or trait follows from a second caller or a test (0071 ruling 2).

- **Admission and evidence** (Q118–Q120, Q123–Q126, Q130). DD7 owns framing, DD9 reader propagation, DD10 arm order and typed locations, DD11 the spending of an arm and its evidence, DD12 the independent build preflight. The private overlay is no substitute for checking its host input. These callers share decisions but each must observe its own current inputs.
- **Proof** (Q121–Q122, Q127–Q129, Q131–Q136, Q138). DD4 and DD6 separate store scope and prune eligibility from unrestricted data. DD15 uses distinct fresh and retained stores, both sparse histories, exact sweep cases and operation counts. A historical success requires a failing removal control just as a changed outcome does.
- **Buildable increments** (Q137, Q139, Q140). Move the snapshot conversion into 2.1 to remove the last constructor before the group gate. Defer the refusal projection and its kind types until `pin_error_evidence` consumes them in 5.2. Keep the operation table with its first engine consumer. Regenerate protocol, hands and runtime snapshots after their respective last public changes and rerun the workspace API comparison. If pinned tools are absent, list each pending path and gate. The compiler and API ratchet decide (0071 rulings 3, 5, 6, 8 and 11).

### DD25 — First clarify return of `1088b25`, Q141–Q149

The findings at `6a4d328653` amend existing decisions. The new choices stay `proposed`. No service boundary, trait, contract version or persistent cross-span state is needed.

- **Q141 and Q146.** DD5 and DD9 settle one bounded charge after reader convergence and use DD7’s bare value at the template key. Discovery order must not decide a limit. The installation default has no configured path (0071 rulings 3 and 5).
- **Q142, Q144 and Q145.** DD15 separates writable test paths, discovery starts and recorded paths. These sets differ even for a normal home directory. MS4 owns the observations, exclusions and exact totals (rulings 3, 5 and 9).
- **Q143, Q147 and Q148.** DD4 and DD6 consume classified entries and apply CC4’s order. The first LFS parent has a narrow allowance. A disallowed administration parent stays in canonical order. An overflow cannot replace an already observed change (rulings 2, 5, 8 and 9).
- **Q149.** DD10, DD11 and DD14 share one inspection error. The observation stage selects its evidence. A failed precondition after launch must settle the active effect (rulings 2, 3, 8 and 9).

### DD26 — Second clarify return of `1088b25`, Q150–Q158

These amendments to the adopted change at `195dbc344d` remain `proposed`. They keep the existing seams and boundary.

- **Q150, Q155.** DD2 and DD6 distinguish a changed link from a dependent tail and an existing file from an addition. A refusal-only assertion loses both distinctions. MS6 and the shared edit controls test the exact paths (0071 rulings 5 and 9).
- **Q151, Q156.** DD8–DD10 keep command origins through raw-value judgement. Refusing on first parse would hide a failed Git question. Neither a hook-file answer nor a process directory supplies a missing route (rulings 3, 5, 8 and 9).
- **Q152.** DD13 identifies a module before DD9 lists its configuration. DD5 assigns the root and its files once. A linked file still has a base (rulings 5 and 9).
- **Q153, Q157, Q158.** DD15 uses independent starts, bounded script classifications and completed observations. Deriving all starts from the measured walk, trusting any descendant or counting an incomplete command would let the census pass without its evidence (rulings 2, 3 and 9).
- **Q154.** DD7, DD10, DD11 and DD14 narrow the close failure to the two data questions. One typed cause reaches settlement and replay without an arm number or a change to the journal contract (rulings 2, 3, 5, 8 and 9).

## Seams this design introduces

- **`ask_with`** (DD7). A closure seam over a Git question's launch, with its `Limits`: the deadline and the answer bound. It is one substitutable function, so no trait (ruling 2).
- **`GitEnvironment`** (DD8). Data, not a seam: the inherited environment and the Git program, which the engine captures at its edge and a test supplies.
- **`MetadataReader`** stays, for the walk's race tests.

No other substitution point is added. The census and the sweep are test instruments.

## What this design deliberately leaves out

- Any nested-repository mount, and any refusal judged at box build except decision 0164's, U8k's and D10's (DD12).
- A `git var GIT_CONFIG_SYSTEM` question: the system location's record is asserted directly (Q99).
- A recorded route for an administration directory's `gitdir`: the worktree it names is item 5's (D1, Q104).
- A refusal of `~` in a location variable: Git expands none there (Q106).
- A bound per question kind: one answer bound of 64 MiB serves every question (Q90).
- A depth cap on includes (DD9).
- Remedy text in code (DD10).
- A Brokkr parser of `GIT_CONFIG_PARAMETERS` or of Git's configuration syntax (DD8, D6).
- A second arm per span, including the panel span's (DD11).
- Any rule for `extensions.relativeWorktrees`' first write (DD17, Q68).
- A recorded worktree for a held module: the index and `.gitmodules` choose it when Git activates the module (Q110, item 74).
- Support for a relative `core.hooksPath` that a repository with no region reads, the shared configuration's among them (Q110).
- A census command that activates a held module: the sweep's oracle does it after each close (Q110).
- Support for a symlink, a `commondir`, an `objects/info/alternates`, or a `modules` or `worktrees` entry in a template, absolute or relative: each refuses at arm (Q114). Holding the absolute forms would need a second walk of a template as a git directory.
- A `core.worktree` route from `config.worktree`, and any rule for which of `config` and `config.worktree` wins: the extension refuses instead (DD23).
- A judgement of the extension in an included file, the shared scopes or the command scope, from which Git does not take it (M6, DD23).
- A refusal of a template whose `config` enables the extension: its `config.worktree` is listed either way (DD23).
- A check of route keys' sources in refusal 9, a behaviour matrix of every key in every file role, a runtime table of extensions, and a typed gitlink object id (DD23).
- Windows (decision 0063).

## Risks / Trade-offs

- [A seat rewrites a nested module's `config` mid-span in the box, which a pin used to stop at once] → The close refuses it at both boundaries before any engine read (D12). The engine's reads pin program keys off, and no seat process runs at the close. The cost is a park at close instead of `EROFS` mid-call.
- [Removing the pins is read as weakening decision 0165] → 0165 ruling 2 is amended in place with M2's measurement and the threat model's reason, and it stays `proposed` for the operator. No refusal weakens.
- [Git reorders the command scope in a later version, so a configured program beats the arm's `-c`] → The behaviour test fails on that host (DD15). The class is amended before landing, by refusing a program-running key in the command scope, never by editing the test.
- [The per-file listing multiplies Git processes] → One per canonical file and resolved base, each charged to one budget (DD5). Measured questions take milliseconds (items 19 and 28).
- [`Unreadable` hides a content change while a file stays unreadable] → Git cannot read it either under the engine's environment (M4). Any change of kind or readability refuses. Outside configuration locations, an unreadable file remains a refusal (DD3).
- [The sweep exceeds 15 minutes on macOS] → It splits into its own job, and is never sampled further (D14).
- [An answer over 64 MiB in a very large checkout] → Refusal 10 parks the run, naming the question. At this repository's measured density, 64 MiB holds about 600,000 index entries. The bound is a constant a later ruling may raise; it is never read as a shorter answer (Q90).
- [The box's decision-0164 listings gain deadlines] → A FIFO an include names now refuses the build after 120 seconds, where it held it forever (Q80).
- [A stale worktree's administration directory survives a boxed `git gc`] → The guide names the cost and its remedy, and the close is clean (Q75).
- [File ceilings: `dispatch.rs` at 787 of 800] → `arm_observation` moves to `heads.rs` (DD11), and new tests go to new modules (DD15).
- [An operator's global relative `core.hooksPath` parks every run] → The guide names refusal 8's remedy: set it in the operated repository's own configuration, where the class records it beneath the toplevel, or spell it absolute (Q110).
- [An operator's template holds a symlink, as a dotfile manager makes one] → Refusal 8 parks every run, naming the link. The guide's remedy: replace it by a copy of what it names, or link the template directory itself, whose route the class records (Q104, Q114).
- [A submodule, nested clone or held module with a sparse checkout parks every run] → The refusal names its `config`, and the guide gives the measured remedy (M7). Step 2 now checks the operated repository on every arm. Step 4 covers the others before the seat runs (DD23).
- [A later Git lists a sixth scope] → Refusal 10 names the configuration question, as for an unknown origin, until the class owns that scope. It is never read as a known one (DD7, DD23).
- [An included enable can still park the operated checkout] → The supplementary check preserves decision 0164’s conservative behaviour. The independent file check comes first, so an included false cannot cancel an own enable (Q118). Remove the included setting to resolve an include-only refusal.
- [Public API churn: `GitPinError`'s path fields become `CanonicalPath`] → `quality/public-api/brokkr-hands.txt` is regenerated with CI's pinned `cargo-public-api`, or recorded as pending.

## Migration Plan

- **Code.** No stored data changes. Journals keep opaque `TreeEvidence` strings, and `ArmRefused`, `NonRegularIndex` and `CloseQuestion` join the evidence variants (Q149, Q154). No contract version is added.
- **Order of the build, each step green (amended for Q97).** Each type lands in the increment of its first production consumer, and tests alone are no consumer (ruling 6):
  1. `route.rs` and `refusal.rs`, consumed at once by `GitPins::resolve`, the walker and the nested walk. The resolver, `CanonicalPath`, the one gitfile parser, reader and I/O constructor replace their copies. `GitPinError` gains `Arm(ArmRefusal)` with refusal 1's variant, and the pins and `snapshot.rs` move to typed causes (Q139).
  2. `env.rs` and `ask.rs`, consumed by every Git process the arm and the close run, and by the decision 0164 listings. `GitEnvironment` is captured at the engine's edge and carried by `TreeReads::Git`. Migrate `nested.rs` question and parse failures with refusal 10 at arm and `CloseQuestion` and its evidence at close (Q154). Remove `GitPinError::Refused` in the same group after migrating every match. Refusal 7 lands with its producer, `GitArmRefusal::ConfigUnanswered` with the box’s listings, and `Launched::end` returns the `ExitStatus`. `ListedScope` lands with `ConfigListing`'s parse, and the typed predicate replaces `worktree_config_enabled`'s boolean for decision 0164's four callers (DD23);
  3. `data.rs`, `budget.rs`, `config_record.rs`, `walk.rs`, `index.rs` and `close.rs`, replacing the walker's records. Refusals 2, 3, 6, 8 and 11 and the index precondition of 10 land with them, and `core.worktree` routes are recorded, with `Readers` and the listing of a held module's and a template's own configuration (Q110), and `Scope::Template` with `decide_template` (Q114), and `decide_worktree_config`, decision 0164's per-worktree judgement over every repository the arm records (DD23);
  4. the check against Git, `decide_reported` and refusals 4, 5 and 9. These tests match concrete variants.
  5. the engine’s `SpanPin`, arm tokens and settlement. Introduce `refusal_kind`, `ArmRefusalKind`, `RefusalKind` and `Decision0164Kind` with `pin_error_evidence` and `ArmCause` (DD10–DD11, Q137). Introduce the unboxed operation table with the engine tests (Q129).
  6. the box cut, the hooks rule and the store refusals;
  7. the remaining corpus expectations and consumers of the operation table, the census and the sweep;
  8. the coverage items.
- **Decisions.** 0166, 0164 ruling 4 and 0165 rulings 2 and 4 are amended in place and stay `proposed` (D16). Ruling 2's amendment now removes the nested binds (DD12), and 0164 ruling 4's box bullet loses `modules/*/config` with them (Q79). 0164 ruling 4's refusal of `extensions.worktreeConfig` widens at arm to every repository the arm records (DD23–DD24). The build checks the operated repository before store selection. No number is taken, and the guide and the security model follow.
- **Operators.** A run over a refused layout now parks before its seat, not at the close. Boxed `git submodule update` now works. A boxed `git gc` leaves a stale worktree's administration directory for `git worktree prune` outside the box (Q75). A submodule, nested clone or held module with a sparse checkout now parks before its seat, and the guide gives the measured remedy (DD23).
- **Rollback.** Revert the commits. No state outlives them.

## Open Questions

Both clarify returns in `1088b25` have proposed answers. The two-revision pin comparison in Q150 still needs the actual runs in MS6. CI evidence remains pending for the in-box tests, the real Git LFS operation on both starting states, the census, macOS, exact coverage and the Git versions on the runners.
