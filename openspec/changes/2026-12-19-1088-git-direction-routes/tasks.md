# Git's routes to a repository's direction, closed as a class (#1088): tasks

Status: proposed. Change: `2026-12-19-1088-git-direction-routes`. Refs #1088. Commission `1088b24`.
Built to `design.md` (DD1 to DD23), revised with the proposal and the deltas to answer the analyze visit's Q75 to Q103, the seventh clarify visit's Q104 to Q109, the eighth's Q110 to Q113, the ninth's Q114, and the tenth's Q115 to Q117, which the second design visit answers (DD23). The proposal's D1 to D18 and Q1 to Q117 are the clarified record, and the four deltas hold the behaviour. Where the design amended the proposal or a delta in place (DD12, DD17, DD19 to DD23), the amended text binds. The code at the start is round 19's head `d089a694b3`: no file under `crates/`, `docs/`, `quality/` or `.github/` changed after it (design, Context).

## How this file is worked

- **Order.** Groups are worked in order, and a group starts only once the one before it is green. This is the design's build order (Migration Plan), with the round-19 baseline first and the records, the gates and the archive last.
- **Requirements.** Every task names the requirements it serves by the codes in the table below.
- **Progress is recorded here as the work goes, not at commit time.**
  - Before a group's first edit, its heading gains `(in progress)`, and the group's checks line stays as written.
  - A task is ticked only when its implementation and its checks have passed in the same session. Under the task goes a one-line `Evidence n.m:` naming the command run and its result.
  - A task left partial, or whose checks failed or have not run, stays unchecked, with its next action written under it.
- **Binding** (decision 0071 ruling 9; design DD15).
  - Every new test records its compiling mutation and the failure it caused in `evidence.md` (task 0.2), when the test is written.
  - A test only CI can run (in-box, census, macOS) records its mutation, and its failure stays `pending until a CI run id exists`.
- **Four separate facts.** A group's completion, its commit, the workspace gates (group 11) and CI's results (the external handoff, 11.6) are four facts, and none stands for another.
- **Scope.**
  - Build every task, and nothing beside them.
  - A defect the change does not name goes to `notes` as a follow-up.
  - The macOS failures the commission lists as predating this lane are left as they are.
  - Frozen surfaces are not touched: `contracts/`, `fixtures/`, `policy/phase-machine.json` and `reference/`.
  - No main merge, no rebase, no new decision number.
  - Never push.

| Code | Capability | Requirement |
|---|---|---|
| CL1 | `git-direction-class` | Git's routes to a repository's direction are one class |
| CL2 | `git-direction-class` | Configuration is every scope Git reads under the engine's environment, present or absent |
| CL3 | `git-direction-class` | The class holds at every span's close, and rests on no seat process running then |
| CL4 | `git-direction-class` | The class supports what its general rules hold, tests the commission's ordinary layouts, and refuses every shape they cannot hold |
| CL5 | `git-direction-class` | The repositories in scope, their regions, and the directories the walk enters |
| CL6 | `git-direction-class` | A class member is direction whether or not it is tracked |
| CL7 | `git-direction-class` | What lies outside the class is named, with its reason |
| CL8 | `git-direction-class` | The class is recorded where operators read it |
| CC1 | `git-direction-close-check` | The arm records every route and everything it reaches |
| CC2 | `git-direction-close-check` | The arm refuses exactly the shapes whose routes the general rules cannot hold |
| CC3 | `git-direction-close-check` | An arm that refuses runs no seat |
| CC4 | `git-direction-close-check` | The close resolves every route again and refuses any change, naming the canonical path |
| CC5 | `git-direction-close-check` | The close asks Git only after the comparison, and every Git question has a deadline |
| CC6 | `git-direction-close-check` | The arm checks its record against Git's own report |
| CC7 | `git-direction-close-check` | Data Git writes in ordinary work is skipped by its name, a symlink included |
| CC8 | `git-direction-close-check` | Ordinary Git work, and a new linked worktree outside the checkout, close clean |
| CC9 | `git-direction-close-check` | Every record counts against a named budget, and a budget refuses typed |
| CC10 | `git-direction-close-check` | Every refusal is typed and names a canonical path |
| CC11 | `git-direction-close-check` | An unboxed seat's close check is defence in depth |
| CC12 | `git-direction-close-check` | Git's routes are resolved once |
| BX1 | `git-direction-box` | The box pins the operated repository's own direction objects, and no nested repository's |
| BX2 | `git-direction-box` | The box mounts only the operated repository's own, and judges no arm refusal |
| BX3 | `git-direction-box` | The box mounts only on what exists, and never on or through a symlink |
| BX4 | `git-direction-box` | The box claims no pin a mount cannot make |
| BX5 | `git-direction-box` | What the box does not pin is neither bound nor refused |
| BX6 | `git-direction-box` | The box binds from handles and follows no seat-writable symlink |
| BX7 | `git-direction-box` | In-box evidence states and checks its own preconditions |
| BX8 | `git-direction-box` | A checkout whose store the box cannot serve is refused by the box |
| MS1 | `git-direction-measurement` | One corpus holds the ordinary layouts, the refused shapes, the reported routes and every route kind |
| MS2 | `git-direction-measurement` | The Git behaviour the class rests on is asserted against the host's Git |
| MS3 | `git-direction-measurement` | A census measures every path Git touches on its routes |
| MS4 | `git-direction-measurement` | A mutation sweep shows every change to Git's direction is refused |
| MS5 | `git-direction-measurement` | Ordinary work in every ordinary layout closes clean |
| MS6 | `git-direction-measurement` | Each refusal, each reported route and each new rule has a test that fails on round 19's code |
| MS7 | `git-direction-measurement` | Every new test binds, and the evidence says what ran where and what each instrument cannot show |

**File budgets** (decision 0071 ruling 4; decision 0135; `bash quality/ratchet.sh files` is the authority). These are code lines at the start, from the design's Context:

| File | Code lines | Ceiling |
|---|---|---|
| `engine/dispatch.rs` | 787 | 800 |
| `engine/sequence.rs` | 764 | 800 |
| `engine/worktree.rs` | 752 | 800 |
| `hands/git/tests.rs` | 1,925 | 2,000 |
| `namespace/workspace/tests.rs` | 1,748 | 2,000 |

- New responsibilities get modules of their own, with their own types (DD2 to DD15). No `impl` is sliced across files.
- New tests go in new modules: `git/tests/…`, `namespace/workspace/direction_box_tests.rs`, `engine/direction_tests.rs` and `engine/arm_refusal_tests.rs`. The shared corpus lives in `hands/git/corpus/`, under the `test-support` feature (DD15).
- A file over its ceiling may not grow.

## 0. The tree the work starts from (checks: `git status --short` clean; `git diff --stat d089a694b3 HEAD -- crates docs quality .github` empty)

- [ ] 0.1 Reconcile the worktree before the first edit.
  - `git log --oneline -12` shows the spec commits on top of round 19's code, newest first (Q113). The head is the second tasks visit's revision, whose subject is `openspec: break Git's direction routes into tasks again`; it is named by subject, since a commit cannot hold its own hash. Below it come `8b7051f157` (the second design visit's revision), `7d3e55c2b0` (the ninth clarify visit's answers), `278e38d286` (the eighth's), `36edbbbc49` (the seventh's), `b802b45f7f` (the analyze visit's), `1b3bdbf599` (these tasks' first breakdown), `d6bf8e811f` (the design) and `0cb5395670`. A later commit above the head is a spec commit too, or is named in `notes`.
  - `git status --short` shows nothing, or else each surviving edit is read against the design. One that matches is kept, never erased because it is unremembered. Anything else is named in `notes`.
  - `git diff --stat d089a694b3 HEAD -- crates docs quality .github` is empty, so "round 19's code" is the tree as it stands. If it is not empty, the difference is named here, and group 1 runs in an export of `d089a694b3` instead (1.3).
  - Serves: MS6 (the base every "fails on round 19's code" claim is measured on).
- [ ] 0.2 Create `openspec/changes/2026-12-19-1088-git-direction-routes/evidence.md`, the change's evidence (MS7). It has these sections:
  - **Ran locally:** host, Git version, no namespace box.
  - **Round-19 baseline:** group 1.
  - **Binding:** one row per new test, giving the test path, the mutation, and the failure, or `pending CI`.
  - **CI:** each check with its run id, or `pending`.
  - **Instrument limits:** MS7's list, verbatim in substance.
  - **Coverage dispositions:** group 10.
  - **The in-box `ENOENT`:** D18.

  Serves: MS7.

## 1. Corpus builders and the baseline on round 19's code (checks: the builders compile against the untouched tree; every probe below has a recorded result on `d089a694b3`'s code)

- [ ] 1.1 Add the corpus builders as test-only code, before any production edit.
  - Place: `crates/brokkr-hands/src/hands/git/corpus/{mod.rs,ordinary.rs,routes.rs,refused.rs}`, declared from `hands/git.rs` under `#[cfg(any(test, feature = "test-support"))]` and `pub` there, the crate's existing test-only feature (DD15, Q95). `crates/brokkr-runtime/Cargo.toml` gains the dev-dependency edge `brokkr-hands = { workspace = true, features = ["test-support"] }`, as `brokkr-drivers` has, so `Cargo.lock` does not move.
  - Shape: `enum Layout` with `const ALL`, and one builder per layout. Every builder runs Git under a test-supplied environment with its own `HOME`, its own `XDG_CONFIG_HOME` unset or set, and its own command scope or none. It never uses the runner's environment and never changes the process environment (ruling 9).
  - Layouts: every one MS1 lists.
    - The ordinary floor.
    - Round 19's reported routes, in both forms.
    - The shapes beyond the floor.
    - Every route kind, Q58, Q61, Q63 to Q65 and Q68 to Q71 among them.
    - One layout per refused shape, refusal 7's six variables and refusal 8's forms included, and ruling 1's three forms.
    - git-new-workdir, and both `repo` forms built by hand, each with at least 600 loose objects, a pack over 1 MiB and alternates naming a mirror. The mirror lies outside the checkout (Q66).
    - The analyze visit's (Q75 to Q103): the reported gitfile route's armable form, `mods` naming a directory outside the checkout with no `core.worktree` in the module (item 68, Q98); a module's `core.worktree = ../../../w/lib` through a tracked symlink `w` naming the toplevel (item 62, Q84); a symlinked `modules/` naming a directory at the same depth (item 63); an empty shared `init.templateDir` (Q76); refusal 7's newline form (Q89); refusal 8's command-scope form with its key in another case (Q91); `GIT_DIR` beside a primary `commondir` (Q81); a stale worktree's administration directory outside the checkout (Q75).
    - The seventh clarify visit's (Q104 to Q108): `core.hooksPath = .hk/hooks` through a tracked symlink `.hk` naming `tools`, a `.git/hooks` symlink to `../.hk2/hooks` through a tracked symlink `.hk2`, and a global `init.templateDir` of `<worktree>/tl/tpl` through a worktree symlink `tl` naming `good` (item 69, Q104); an operated bare repository, a subdirectory of one, and a bare shape between an operated subdirectory and its `.git` ancestor (item 70, Q105); an absolute `HOME` holding `~` (item 71, Q106); refusal 8's `%(prefix)/` forms on an include that applies and on a `core.hooksPath`, its `~<no such user>/` form in an inactive include, and refusal 10's forms Git cannot expand where it reads them (item 73, Q108); and a bare shape at `a` beside a `.GIT` at `z` (Q108).
    - The eighth clarify visit's (Q110 to Q112): the deinit'ed submodule whose module `config` includes `../../../tools/x.cfg` and names an absolute hooks directory (item 75); refusal 8's relative hooks path read by a repository with no region, in the global configuration beside that submodule, in the module's own `config` and in a template's `config` (items 74 and 76); a template whose `config` includes an absolute file, includes a relative one, or sets `core.worktree` (item 77); and an operated linked worktree whose common directory's `hooks` is a symlink to `<worktree>/.hk3/hooks` through a tracked `.hk3` naming `tools3` (item 78). The corpus's shared relative hooks layout sets `core.hooksPath` in the operated repository's own `config`, and its global hooks directory is absolute (Q110).
    - The ninth clarify visit's (Q114): a global `init.templateDir` naming a template outside the checkout whose `hooks` is a relative symlink into the superproject's worktree `hk`, beside a deinit'ed submodule (item 79); templates holding a symlinked `hooks/post-commit`, an `objects` symlink to a store of more than 512 loose objects, an absolute `commondir` naming a repository in an ignored directory (item 80), an `objects/info/alternates` (item 81), a `modules/lib` and a `worktrees/x` (item 82); and a template of directories and regular files holding a `HEAD`, an `info/exclude`, `hooks/pre-commit` and a root `gitdir` (item 83).
    - The second design visit's (Q115 to Q117, DD23): a submodule after `git sparse-checkout set d1`, that submodule deinit'ed, and a plain nested clone whose own `config` enables `extensions.worktreeConfig` (items 84 and 85); a nested clone whose `config` sets no extension but includes a file that does, beside a `config.worktree` that sets `core.fsmonitor` (item 84); a submodule whose sparse checkout the operator undid with `git sparse-checkout disable` and `git config --unset extensions.worktreeConfig` (item 85); and a global `init.templateDir` naming a template whose `config.worktree` includes the absolute path of a tracked file, while its `config` sets no extension (item 86).
  - The `Expect` mapping waits for group 7, since it names types not yet written. One shared submodule-fixture builder replaces the three copies (D17).
  - Check:
    - `cargo test -p brokkr-hands --lib -- hands::git::corpus` builds every layout.
    - A test asserts that `git status` exits 0 at each supported layout's toplevel (MS1 scenario "Every supported layout is one Git reads").

  Serves: MS1, CL4.
- [ ] 1.2 Write the baseline probes for round 19's code. They are scratch tests, not product tests, and each asserts what the spec says happens on `d089a694b3`'s code. Each goes through an entry point that exists there: `GitPins::arm_direction`/`verify_entry`, `Engine::drive` with an unboxed work seat, or `build_lockdown_box`/`describe_mounts`. Probes:
  - **Each arm refusal's layout** (MS6), refusal 9 excepted. Through `Engine::drive`, the seat launches and writes its marker. This covers:
    - ruling 1's three forms;
    - a Git program that cannot start;
    - refusal 8's three `:(optional)` forms;
    - refusal 7's `GIT_TEMPLATE_DIR` form, where the seat's `tpl/hooks/post-checkout` closes clean while `git submodule update --init` runs it;
    - refusal 8's template form, a relative `hooks` link from a template outside the checkout, where the seat's `hk/post-checkout` in the superproject's worktree closes clean while `git submodule update --init` runs it (Q114);
    - the budget refusal, which comes at the close and not at the arm;
    - the `NotFound` during resolution, which arms unchecked;
    - an operated bare repository, and a subdirectory of one, which arm unchecked, and whose seat runs (Q105);
    - the sparse submodule, that submodule deinit'ed, and the plain nested clone whose own `config` enables the extension, each of which arms, and whose seat runs (Q115, Q116).
  - **The reported routes** (MS6).
    - The operator's gitfile route through `mods -> .git/modules`, in its `commondir` form too, which arms.
    - The armable form, with only `mods` re-pointed and `lib/.git` unchanged, which closes clean through `verify_entry` while the superproject's plain `git status` writes `lib/M` (Q98). The case that also rewrites `lib/.git` is no baseline: round 19 refused it by the gitfile's digest.
    - A module's `core.worktree` route with only `w` re-pointed, which closes clean while `git commit` in `lib` runs the hook a seat placed (Q84).
    - A hooks directory's route with only `.hk` re-pointed, and a template directory's with only `tl` re-pointed, each closing clean while `git commit` runs the new hook, or `git init` copies the new template (Q104). The `.hk2` re-point is probed too, and its outcome recorded whatever it is, and so is the `.hk3` re-point on a linked worktree's default hooks route (Q111).
    - A held module's own include and absolute hooks directory, each changed by a seat, closing clean while the operator's `git submodule update --init` runs both (Q110).
    - The global relative hooks path beside the deinit'ed submodule, which arms. The hook a seat places beneath the gitlink path runs on that command, also after a seat's `git mv` of the gitlink, and so does a fetched hook, where a seat added a repository it made as a gitlink with its `.gitmodules` entry, under `protocol.file.allow = always` (Q110).
    - A template's absolute include, changed by a seat, closing clean while the module that command makes reads it (Q110).
    - The git-new-workdir commit, whose close refuses on a ref or whose arm refuses on a budget.
    - The private-common linked-worktree submodule, whose `build_box` gives `NestedGitOutsideWorktree`.
    - The argv of the symlinked nested `.git`, which holds a path-based `--ro-bind lib/.git lib/.git`.
  - **Each new close-check rule MS6 lists.** The close is clean where the spec says the seat's change goes unrefused.
  - **The sweep's named pair** (MS4 scenario "The sweep on round 19's code"): untrack-and-ignore, and a new symlink into `.git/objects`. Each closes clean.
  - **The census's binding layout** (MS3 scenario "The census binds on a supported layout"). `conf` and the included file are unrecorded in the manifest's records, asserted by reading the manifest's record keys.

  A probe that could block runs under its own timeout (MS6). Serves: MS6, MS3, MS4.
- [ ] 1.3 Run the probes on round 19's code, and record each result in `evidence.md` under "Round-19 baseline", naming the probe and the observed outcome.
  - Where 0.1 found the tree equal to `d089a694b3`, the probes run in the worktree in a scratch module that is removed afterwards.
  - Otherwise they run in a `git archive d089a694b3` export under `target/r19-baseline/` with its own `CARGO_TARGET_DIR`, as round 19's reviewers ran theirs.
  - Command: `cargo test -p brokkr-hands --lib -- r19_baseline` and `cargo test -p brokkr-runtime --lib -- r19_baseline`. Each output is saved under `.forge/scratch/1088b24/`.
  - Where the expected old behaviour does not show, the probe is recorded as such and named in `notes`. It is never adjusted until it passes.
  - The scratch probes are deleted afterwards, and `git status --short` shows only 1.1's builders and `evidence.md`.

  Serves: MS6.
- [ ] 1.4 Commit group 1 in the repository's message style ("hands: corpus builders for Git's direction routes, and round 19's baseline").
  - Check: `git show --stat HEAD` names only the corpus modules, their `mod` declaration in `hands/git.rs`, the dev-dependency edge in `crates/brokkr-runtime/Cargo.toml`, `evidence.md` and this file (Q113). Any other path is named in `notes`.
  - Serves: MS1, MS6.

## 2. Paths, routes, refusals, Git's environment and Git's questions (checks: `cargo test -p brokkr-hands --lib -- hands::git::route hands::git::refusal hands::git::env hands::git::ask hands::git::tests::git_behaviour` green; each new test's mutation recorded; every new type has a production consumer in the group that adds it, Q97)

- [ ] 2.1 Add `hands/git/route.rs` (DD2) and `hands/git/refusal.rs`, consumed in this task by `GitPins::resolve`, the direction walker and the nested walk (Migration Plan, step 1; Q97).
  - **`CanonicalPath`**, with one constructor, `CanonicalPath::of`, that implements D8's four forms:
    - an existing object;
    - a symlink, as its canonical parent joined with its name;
    - an absent path, as the deepest existing ancestor joined with the first missing component;
    - a path below an unsearchable directory, as the deepest searchable ancestor joined with the next component.
  - **`SpelledPath`**, with no conversion from `CanonicalPath`.
  - **`NextStepFile`**: `Gitfile`, `Commondir`, `AdminGitdir`, `Include`, `Alternates` and `Worktree`. Its exhaustive `base(read_by)` gives the directory holding the file for all but `Alternates`; for `Worktree` that is the git directory whose own `config` sets the value. For `Alternates` it gives the object directory that holds `info/` (Q65, Q68, Q84).
  - **`Route`**: `{ spelled, steps: Vec<Step>, resolution }`. `Step` is `Dir`, `Link`, `Missing` or `Unreadable`, compared with `==`.
  - **`resolve`**: walks component by component as the kernel does, follows each symlink where it stands, and resolves `..` against the directory reached. It bounds hops at 40. A loop at a nested `.git` is refusal 1's cause. Elsewhere a loop is a typed `ELOOP` I/O refusal.
  - **Moved here as the one home** (ruling 5): the gitfile parser (`snapshot/git.rs:342`), the small-file reader (`O_NOFOLLOW | O_NONBLOCK` on the canonical path) and the I/O-error constructor.
  - **`refusal.rs`, as far as this task's code produces it.** `ArmRefusal` with refusal 1's variant, and decision 0164's typed variants `PrimaryCommonDir`, `WorktreeConfigEnabled` and `UnresolvableEntry`. They replace both `Refused { detail }` uses in `pins.rs` and the `UnusableGitFile` arm. `GitPinError` gains `Arm(ArmRefusal)`, loses `Refused { path, detail: String }`, and its path fields become `CanonicalPath`. Each later group adds the variants its code produces; no variant lands before its producer (ruling 6). Every `Display` keeps the operator's text, and tests pin each module's text once (ruling 8).
  - **Tests**, with exact values:
    - each canonical form, macOS's `/var` → `/private/var` among them, built through `CanonicalPath::of`;
    - `..` after a symlink;
    - each `NextStepFile` base through a symlinked file. The mutation resolves from the target's place, and the failure is recorded;
    - the hop bound;
    - `Worktree`'s base through a symlinked `modules/` at another depth, where the value leaves the git directory the kernel reached (item 63);
    - a path beneath a mode-000 directory, whose canonical form is that directory and whose route ends in `Step::Unreadable` there: `/h/.config/git` for `/h/.config/git/config` (Q107). `resolve`'s callers other than the configuration-location recorder refuse such a route, typed, and the mutation that lets one record it is recorded.

  Serves: CC12, CC10, CC1, CL1, CC2.
- [ ] 2.2 Add `hands/git/env.rs` (DD8).
  - **`classify_env`** returns `GitEnvVar::{Location, CommandScope, Direction, NotGit, OtherGit}`. The six `DirectionVar`s are Q63's.
  - **Three environment types:** `InheritedEnv`, `ObservedEnv` and `EngineReadEnv`. Only `ObservedEnv::judge(&InheritedEnv) -> Result<ObservedEnv, ArmRefusal>` makes an `ObservedEnv`. It refuses refusal 7's location forms (relative, `.` or `..`, a newline, Q89) and every set direction variable, whatever its value. It refuses no `~`, which Git does not expand there (Q106), and of several refused variables it names the first by name (Q108). Refusal 7's variant lands here, with this producer.
  - **`GitEnvironment { inherited, program }`**, captured as data at the engine's edge and carried by `TreeReads::Git` to the pins' arm, which judges it before anything else: its first production consumer (Q97).
  - **`keep_inherited_env`** (`git.rs:450`) matches `GitEnvVar` exhaustively. The engine reads' scrub keeps exactly what it keeps today, and `EngineReadEnv` is unchanged (decision 0164 ruling 4).
  - **Tests:**
    - a committed table of the 234 `GIT_` names with their classes, held row by row against `classify_env` (D15);
    - one test pinning the exact set the arm keeps, and the six it refuses (CC6 scenario "The variables the arm keeps");
    - a Linux test that extracts `GIT_[A-Z0-9_]+` from the host Git's exec-path programs and fails on a name the table lacks;
    - refusal 7 for each of its forms, matched by variant, the newline form among them;
    - refusal 7 judged before decision 0164's: `GIT_DIR` set beside a primary `commondir` refuses with refusal 7, naming `GIT_DIR`, and without `GIT_DIR` with `PrimaryCommonDir` (Q81);
    - an absolute `HOME` holding `~` arms, and the mutation that refuses any `~` fails it (Q106); `GIT_WORK_TREE` and `GIT_DIR` set together name `GIT_DIR` (Q108).

  Serves: CL2, CC2, CC6, CL7.
- [ ] 2.3 Add `hands/git/ask.rs` and `hands/git/answers.rs` (DD7), consumed in this task by every Git process the arm and the close run, and by decision 0164's two listings (Q97).
  - **Two kinds of question** (Q86): `RouteQuestion` (`GitDir`, `CommonDir`, `Toplevel`, `HooksPath`, `ConfigList`, `ConfigFile(CanonicalPath)`, `CountObjects`, `WorktreeList`, `Version`, `VarGlobal`) and `EngineQuestion` (`IndexStage`, `Ignored`, `Decision0164(Listing)`).
  - **Two argv builders** (ruling 10): `route_argv` under `ObservedEnv`, from the entry's directory with `GIT_CEILING_DIRECTORIES` naming its parent and decision 0164 ruling 4's program pins except `core.hooksPath`; `engine_argv` under `EngineReadEnv` with `PinnedDirs` and every pin, `core.hooksPath=/dev/null` included. Table tests assert each variant's argv and `GIT_` environment, and that the route pins hold no route key: `include.path`, `includeIf.*`, `core.hooksPath`, `core.worktree` and `init.templateDir`.
  - **Framing** (Q89; items 64 and 65), as DD7's table states it: one `rev-parse` directory answer a process, read less one final newline; `-z` for the configuration listings, `git worktree list` and both `ls-files`; `count-objects -v` by line with C-unquoted alternates; `git version` and `git var` by line.
  - **`Ran`** (Q87, Q90): `Exited { status: ExitStatusKind::{Code, Signal}, stdout, first_line }`, `Deadline`, `NotStarted(io::ErrorKind)`, `Unsettled(Unsettled)`, `ReadFailed(io::ErrorKind)` or `OverBound`. `Question::answers` admits exit 1 with an empty stdout for `VarGlobal` alone.
  - **Typed parses** (Q88): `ConfigListing`, whose `ConfigOrigin::{File(SpelledPath), CommandLine}` gives `Malformed(UnknownOrigin)` for any other origin; `GitVersion`, `Malformed(UnparsableVersion)` and never "older"; `CountObjects`, `WorktreeList`, the directory answers, `IndexStage` and `Ignored`, each `Malformed(IncompleteRecord)` or `Malformed(UnknownLine)` where its output breaks its framing. Refusal 10's variant, with its closed `Unanswered` cause, lands here with these producers. `ConfigListing` types its scope column as the closed `ListedScope { System, Global, Local, Worktree, Command }`, any other `Malformed(UnknownScope)` (Q115, DD23).
  - **Decision 0164's predicate, typed** (DD23): `worktree_config_enabled(list, with_scope: bool)` goes. Its four callers, the read-only guard, the content-filter preflight (`snapshot.rs`), the promotion check (`private_common/promote.rs`) and the box's listing, parse their listing at its edge into key-value entries, with a `ListedScope` where the listing carries one. They decide by `enables_worktree_config`, the last `extensions.worktreeconfig` value read by `is_git_bool_enabled`, and, where the listing carries scopes, by any `Worktree` entry, as `with_scope = true` did. No caller's input changes.
  - **Whole answers** (Q90): `launch_question` reads standard output through a reader of its own up to `GIT_ANSWER_BOUND = 64 MiB`, ending the tree and returning `OverBound` past it, and `ReadFailed` on a read error. Standard error drains to its end on a thread, keeping its first line. `drain_bounded` is not used and stays the box command's.
  - **The launch** spawns through `brokkr_protocol::process::Launched`, polls to the deadline, and ends the tree through `Launched::end()`, which now returns `Result<ExitStatus, Unsettled>`. The harness probe (`brokkr-drivers/src/probe/observe.rs`) takes `.code()` from it, and the protocol's own `Launched` test is updated (Q87).
  - **The seam** is the closure `ask_with(launch)` with `Limits { deadline, answer_bound }`. One test pins `GIT_QUESTION_DEADLINE = 120 s` and `GIT_ANSWER_BOUND = 64 MiB`.
  - **Consumers moved onto it:** the pins' discovery in `GitPins::resolve`; the walker's two data questions; the read-only guard's listing (`engine/worktree.rs:897`); and the box's listing (`config_file_enables_worktree_config`), whose result but a parsed answer becomes `GitArmRefusal::ConfigUnanswered { path, cause }`, typed, in place of today's free-text `InvalidData` (Q80).
  - **Tests:**
    - each `Ran` through `ask_with`: a short deadline, a FIFO `.gitignore` reaching `Deadline` with its tree reaped, a missing program giving `NotStarted`, a killed Git giving `Signal`, a launch whose read fails giving `ReadFailed`, and an answer over a short bound giving `OverBound`;
    - an exit-0 answer with a `blob:` origin, and an unparsable version, as refusal 10 with their `AnswerShape`;
    - a directory answer whose path holds a newline, read whole (item 64);
    - an alternate C-quoted by Git, decoded (item 65);
    - `git var`'s exit 1 read as no value;
    - a canned `ConfigListing` with a scope Git does not print, as refusal 10 with `Malformed(UnknownScope)` (Q115);
    - `is_git_bool_enabled` by a table: `false`, `no`, `off`, `0` and the empty value disabled, and a bare key, `true`, `yes`, `1`, `2` and an unknown word enabled, each of decision 0164's four callers through its parsed listing, where the mutation reads an unknown word as disabled (DD23).

  Serves: CC5, CC6, CC2, BX2.
- [ ] 2.4 Add `crates/brokkr-hands/src/hands/git/tests/git_behaviour.rs`. It runs the operator's plain Git under each layout's environment, prints the Git version, and observes through a marker or Git's own answer.
  - It asserts every behaviour MS2 lists, the design's additions included:
    - the command scope's order `count`, `params`, `dashc`, where `-c core.fsmonitor=false` beats both variables and a command-scope include (DD8, item 57);
    - the module `config` rewrite, and its exit 128 where the file is unwritable (item 58);
    - the first relative worktree's `extensions.relativeWorktrees` (item 59);
    - an unreadable global file, and an include loop (item 60);
    - `GIT_DIR` for an alias and a hook in a linked worktree (item 61);
    - items 62 to 68: a module's `core.worktree` route through a symlink and its base; each question's framing; the C-quoted alternate; the command-scope key's form and order; `git gc` exiting 0 over a stale worktree it cannot prune; and the reported route moved by its symlink alone;
    - items 79 to 83: a template's symlink copied as written and resolved from each copy, a `config` link written through, its `commondir`, alternates, `modules/` and `worktrees/` carried into each new repository, and what Git neither copies nor reads from it: a dot-named entry, a special file and a root `gitdir` (Q114);
    - items 84 to 86: Git takes `extensions.worktreeConfig` from a repository's own `config` alone, at format 0 or 1 and as a bare key, and not from an include, the global scope or the command scope; under it, `config.worktree` and a linked worktree's `worktrees/<id>/config.worktree` are read at the scope `worktree`, and `core.worktree` there moves the toplevel; a listing gives five scopes; a submodule's sparse checkout, its updates, its deinit and its undoing, where the update after `git sparse-checkout disable` and the unset leaves the module's `config` as it was, inode included; and `git clone --sparse` reading a template's `config.worktree` (Q115 to Q117, DD23).
  - A Git older than 2.42 skips only the `git var` assertion, saying so with the version.
  - A behaviour that differs fails the test, naming the behaviour and the version, and the class is amended, never the test.
  - Check: the module is green on this host, and the Git version printed is recorded in `evidence.md`.

  Serves: MS2.
- [ ] 2.5 Commit group 2.
  - Check: `cargo fmt --all -- --check`, and `cargo clippy -p brokkr-hands --all-targets --all-features --locked -- -D warnings`.
  - Serves: CC12, CC10, CL2, CC5, CC6, MS2.

## 3. Records, data, budgets, the walk and the close (checks: `cargo test -p brokkr-hands --lib -- hands::git` green; the git-new-workdir and `repo` commits close clean through the pins; mutations recorded)

- [ ] 3.1 Records by type (DD3).
  - `Record` is `Present`, `Identified { dev, ino }`, `Regular { digest, executable }`, `Symlink { link }`, `Special { format, rdev }`, `Absent` or `Unreadable`.
  - `TargetEntry` goes. What a symlink names is recorded in its own right: as a route's next `Step`, or at its target's `CanonicalPath`.
  - `Unreadable` is made only by the configuration-location recorder (3.4). Inside a git directory, `EACCES` stays a typed I/O refusal.
  - Test: an equal rewrite through a symlinked `config` compares equal, and a changed byte refuses, naming the target's canonical path (CC8 scenario "An included file rewritten with the bytes it had").

  Serves: CC1, CC8.
- [ ] 3.2 Add `direction/data.rs` (DD4).
  - `classify(scope, name, kind) -> Classified` is pure and exhaustive. `FileKind` is `Dir`, `File`, `Symlink` or `Special`, and `Classified` is `Data`, `DataLink`, `Record` or `Descend(Scope)`.
  - `DataLink(Objects)` also records the target's `info/alternates` (Q55).
  - `Scope` is `Admin`, `Info`, `Lfs`, `Modules`, `Worktrees`, `Store`, `Whole` and `Template` (Q85, Q114). `Admin` is the root of every git or common directory, module git directory and administration directory; `Whole` is a hooks directory and every other subdirectory of walked content but a template's; `Template` is a template directory and every directory in it, where a symlink is `Record`, its link alone, never followed (Q114); `Store` a real `objects`, recording only its `info/alternates`. `Plain` goes, and so do `child_scope`'s `_ => Plain` and `is_volatile_name(is_dir, is_file)`.
  - A table test holds CC7's data list against `DataName` in both directions, and the module's doc comment states that table once. The restatement in `direction.rs:1-41` goes.
  - Tests:
    - a symlinked `objects`, `refs`, `logs`, `rr-cache` and `lfs/objects` each record their link and their target's identity, unwalked. The mutation that walks a `DataLink` target fails it;
    - `classify(Admin, "index", File)` is `Data(Index)` and `classify(Template, "index", File)` is `Record`, so a template walked whole records an `index` its git directory would skip (Q85). `classify(Template, "hooks", Symlink)` is `Record`, never `Descend`, where the mutation that descends makes the template store layout meet refusal 11 before refusal 8 (Q114).

  Serves: CC7.
- [ ] 3.3 Add `direction/budget.rs` (DD5).
  - `BudgetOwner` is `GitDir`, `HooksOrTemplate`, `Repository` or `SharedConfig`. One `owner_of` charges each record at creation.
  - A symlinked data name costs one entry and no bytes. An alternates file behind a symlinked `objects` is charged to the git directory holding the link.
  - The `outer_budgets` stack and its `None` arm go.
  - Tests:
    - 24 submodules arm;
    - a flood in one module refuses `DirectionManifestTooLarge` naming a path in it;
    - an include flood refuses against `SharedConfig`, or the repository's own budget;
    - a 1 TiB sparse file refuses `DirectionEntryTooLarge` before a byte is read;
    - 2,048 empty directories made after arm close clean.

  Serves: CC9.
- [ ] 3.4 Add `hands/git/config_record.rs` (DD9).
  - **Locations:** `ConfigLocation` is `Regular`, `Absent`, `Directory`, `Fifo`, `Socket`, `CharDevice { rdev }` or `Unreadable`, and `listable()` is true for `Regular` alone. `EACCES` on `lstat` or `open` gives `Unreadable`. Any other errno is a typed refusal.
  - **Global and system locations** are computed from `ObservedEnv` by D5's rules: an empty or unset `HOME`, `XDG_CONFIG_HOME` alone, an empty `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM`, and a set `GIT_CONFIG_SYSTEM` whatever `GIT_CONFIG_NOSYSTEM` holds.
  - **Discovery:** start from `ConfigListing`'s files, and from each held module git directory's own `config` and `config.worktree` and each template directory's (Q110). Then call `ConfigFile` on each listable file by its canonical path, a held module's or a template's from the operated repository's entry directory.
    - **`Readers`** (DD9, Q110): each listed file carries the region toplevels that read it and `Option<Later>`, where `Later` is `Shared`, `HeldModule` or `Template`. The shared scopes carry `Shared`. An include inherits its including file's readers, merged.
    - Includes of any condition resolve through `NextStepFile::Include` from the spelled path of the including file (Q65).
    - `core.hooksPath` values give hooks directories: absolute, `~/` with `HOME`, or relative beneath each region's canonical toplevel where `Later` is absent, each with its `Route` from that `SpelledPath`, and each repository's default hooks directory the `Route` of `<common directory>/hooks` (Q104, Q111).
    - The shared scopes' `init.templateDir` gives template directories, each with its `Route` from its absolute or `~/` spelling (Q104).
    - **A template's content** (DD9, Q114): the walk records it in `Scope::Template`, and `decide_template(root, records)`, pure, gives refusal 8's template form: the first, by canonical path, of a `Symlink` record beneath the root, or a record of any kind at `commondir`, `objects/info/alternates`, `modules` or `worktrees` beneath it. `TemplateEntry` is `Symlink`, `Commondir`, `Alternates`, `Modules` or `Worktrees`, carried in refusal 8's variant. A root `gitdir` is none of them.
    - Refusal 8's forms are parsed from the raw values: an include in another form, an empty hooks path, `~user/`, `%(prefix)/`, a relative template directory, and `:(optional)` on the hooks path or the template directory. An empty template value names none and arms (Q76). A literal `:(optional)` include is held as written. Also refused: a relative hooks path whose readers hold a `Later`, and in a template's own file, a relative include and any `core.worktree` (Q110). Refusal 8's variant lands here.
    - A command-scope key's variable is found by position, each pair checked against `canonical_key` of its `GIT_CONFIG_KEY_<n>`, a mismatch `Malformed(UnmatchedCommandKey)` (Q91).
    - Each repository with a region whose own `config` sets `core.worktree` gets that value's `Route` from its git directory, through `NextStepFile::Worktree`, under the repository's budget (Q84). A held module's gives none (Q110).
  - **Loops:** the visited set is `(CanonicalPath file, CanonicalPath kernel-resolved base)`, and each new pair is charged one entry.
  - **Tests**, each with its mutation recorded:
    - every location type of Q64, where the mutation lists every location;
    - `/dev/null` global and system: each asserts the record `CharDevice` at the canonical `/dev/null`, where the mutation records no character device and so fails both, the global one through refusal 9 as well (Q99);
    - mode-000 `~/.gitconfig` and an unsearchable `~/.config/git`: the record `Unreadable` at exactly `/h/.gitconfig` and `/h/.config/git` (Q107), and the close refusing their removal and their being made readable, where the mutation records `Unreadable` as `Absent`, failing the record assertion and closing the removal clean (Q77);
    - the inactive include loop: `ask_with`'s counting wrapper shows one listing of `.git/a.cfg` for the base `.git`, and the arm arms, where the mutation keys pairs on spelled text and meets refusal 11; the test's own timeout guards only a hang (Q78);
    - `GIT_CONFIG_KEY_0=core.hooksPath` with the prefix, naming `GIT_CONFIG_KEY_0`, and a mixed-case `GIT_CONFIG_PARAMETERS`, naming it (Q91);
    - an empty shared `init.templateDir`, armed with no template directory recorded (Q76);
    - a module's `core.worktree` route through `w`, recorded component by component, where the mutation drops `core.worktree` routes (Q84);
    - the routes of `.hk`'s hooks directory, `.hk2`'s default hooks directory and `tl`'s template directory, recorded component by component, where the mutation records each directory by its resolution alone and walks that canonical path at close (Q104);
    - the dotfile symlink's relative include (`$HOME/extra.cfg`);
    - git-new-workdir's shared relative include (`wd/tools/x.cfg`);
    - the conditional include's own include, and the conditional hooks path;
    - the command-scope include;
    - `GIT_CONFIG_SYSTEM` absent in the worktree;
    - the held module's include and absolute hooks directory recorded, and a template's absolute include, where the mutation lists configuration only for repositories with a region (Q110);
    - the readers of a file the global configuration and the operated `.git/config` both include carry `Later::Shared`, and a relative hooks path in it refuses (Q110);
    - the template layouts of 1.1: each refused entry gives refusal 8 naming its canonical path, the `objects` link before any budget, and the plain template arms, where the mutation makes `decide_template` return `None` and every refused layout arms (Q114);
    - **decision 0164's per-worktree judgement** (Q115, Q116, DD23): `decide_worktree_config(record)`, pure, over each recorded repository's own `config` listing, the common directory's for a region and the module git directory's for a held module, and each region's `ConfigListing`. It gives `WorktreeConfigEnabled` naming that `config`, or the canonical file of the first `Worktree` entry's origin, the first by canonical path. The operated repository stays the read-only guard's. Tests: the sparse submodule, its deinit'ed form and the nested clone each refuse, naming the `config`, where the mutation judges the operated repository alone and they arm, and the one that leaves held modules out, under which the deinit'ed form arms; the nested clone whose include sets the extension arms, where the mutation judges every recorded configuration file and it refuses; a canned `Worktree` entry through `ask_with` refuses, naming its file, where the mutation drops the scope check and it arms;
    - the template whose `config.worktree` includes an absolute tracked file, with no extension in its `config`: the file is recorded, and a seat's change to it refuses at close, where the mutation lists a template's `config.worktree` only under the extension and the close is clean. The test's positive control, a `git clone --sparse` under that template, runs the fsmonitor the change set (DD23).

  Serves: CL2, CC1, CC6, CC2, CL1.
- [ ] 3.5 Add `direction/walk.rs` and `hands/git/index.rs`, the region walk and the two data questions (DD13, DD14).
  - **`nested.rs` becomes `index.rs`.** It keeps `IndexStage`'s parse, the one `160000` gitlink parser, `pub` for `brokkr-runtime`, and the ignored listing without `--no-empty-directory`. The link-following `read_small_file` and `entry_io` go.
  - **Each region** holds its index to a regular file or absent, asks its two questions, and walks through `snapshot.rs:459`'s `walk_workspace` with a skip closure from that region's answers. It follows no symlink. A `.git` entry opens the nested region.
  - **Refusals 2, 3 and 6** are observed during the walk and decided after it. Their variants land here, with this producer (Q97).
  - **The scope** is a `BTreeSet<CanonicalPath>` that counts against no budget.
  - **`nested_git_paths`** (`snapshot.rs:518`) maps each `SnapshotError` variant to its own `GitPinError`, with no `other =>` arm (D17).
  - **Tests:**
    - a submodule's own ignored `build/` is not entered;
    - an empty ignored `build/` is not entered;
    - a global-excludes-only `.venv` is walked;
    - a tracked symlink to a walked directory is not followed;
    - `git add -f` of a nested repository under ignored `target/` is entered at close.

  Serves: CL5, CC5, CC12.
- [ ] 3.6 The arm's record and `direction/close.rs`, the close (DD6).
  - `Observer` is built once by the manifest's one constructor (D17). It walks every git and common directory in scope through `classify` and `owner_of`, a directory beneath a skipped subtree included. It records every route via `resolve`, every hooks and template directory, every configuration location, and the walk's scope.
  - Records live in a `BTreeMap<CompareKey, Record>`, where `CompareKey` is `(Phase, RepositoryOrder, RecordClass, CanonicalPath)`.
  - `compare_without_git` returns the zero-sized `ComparedClean`. Steps 1 to 4 run without Git. The index hold and the two data questions take `&ComparedClean`, and steps 5 to 7 come after.
  - Ordinary work:
    - a gitlink OID change at an unchanged entry, where `verify_gitlinks` keeps keys only;
    - a new back-pointing administration directory, with a relative `gitdir` from the administration directory (`AdminGitdir`);
    - a prunable one's removal.
  - Tests, through `GitPins::arm_direction`/`verify_entry` in `git/tests/routes.rs`:
    - every CC4 scenario, with its order: a component before a resolution, a change before an addition, a repository's `config` before the shared one, and the scope symlink beside a FIFO `.gitignore` refused with no Git run;
    - the reported route's armable form with only `mods` re-pointed, refused naming `mods`, the test that fails on round 19's code (Q98), and the route made whole by a seat, refused naming `lib/.git`, with no `lib/M`;
    - a module's `core.worktree` route with only `w` re-pointed, refused naming `w` (Q84);
    - a hooks directory's route with only `.hk` or `.hk2` re-pointed, refused naming that link in step 1, and a template directory's with only `tl` re-pointed, refused naming `tl` in step 2 (Q104);
    - a linked worktree's default hooks route with only `.hk3` re-pointed, refused naming `.hk3` in step 1 (Q111);
    - a held module's own included `tools/x.cfg`, and a hook in its absolute hooks directory, each changed, refused naming it in step 1 among the held module's records, and a template's absolute include changed, refused in step 2 (Q110);
    - the `commondir` route re-pointed outside the checkout;
    - CC7's git-new-workdir and both `repo` commits closing clean;
    - CC8's ordinary work: a worktree added outside, a relative worktree first add refused naming `.git/config` and the later add clean, `git gc`'s prune with the administration directory gone on the host (Q75), a submodule commit moving, and `--init --recursive` over initialized submodules.

  Serves: CC1, CC4, CC5, CC7, CC8, CL5, CL6.
- [ ] 3.7 Remove `direction/observe.rs`'s replaced code: `TargetEntry`, the race-only arms, `end_git_dir`'s `None`, the second `Observer` constructions (`direction.rs:99`, `:117`, `:150`) and `observe_gitfile_target`.
  - Check: `cargo test -p brokkr-hands --lib -- hands::git hands::snapshot` green, and `bash quality/ratchet.sh files` holds.
  - Serves: CC12.
- [ ] 3.8 Commit group 3.
  - Check: `cargo fmt --all -- --check`, and clippy for `brokkr-hands`.
  - Serves: CC1, CC2, CC4, CC7, CC8, CC9.

## 4. Refusals and the arm's check against Git (checks: `cargo test -p brokkr-hands --lib -- hands::git::refusal hands::git::tests::refusals` green; every refusal's pins test matches its variant and canonical path)

- [ ] 4.1 Complete `hands/git/refusal.rs` (DD10). Its first variants landed with their producers in groups 2 and 3 (Q97).
  - `ArmRefusal` has one variant per refusal 1 to 10, with typed fields: a `CanonicalPath`, refusal 5's `MainWorktree` cause, refusal 7's `EnvVar` and value, and refusal 10's `Question` with its closed `Unanswered` cause (Q87, Q88, Q90). Refusals 4, 5 and 9 land here with the check against Git (4.2).
  - `ArmRefusalKind` is fieldless, with `const ALL` over eleven kinds, `Budget` among them, and an exhaustive `number()` (Q92).
  - `RefusalKind` is `Numbered(ArmRefusalKind)` or `Decision0164(Decision0164Kind)`, and `Decision0164Kind` is the closed, fieldless `PrimaryCommonDir`, `WorktreeConfigEnabled` or `UnresolvableEntry` (DD10).
  - `GitPinError::refusal_kind() -> Option<RefusalKind>` matches every variant with no wildcard: `Arm(r)` to `Numbered` of its kind, the three budget variants to `Numbered(Budget)`, decision 0164's to `Decision0164` of its kind, and an I/O error to `None` (DD10, DD23). Its production consumer is 5.2's `pin_error_evidence`, which takes `ArmCause`'s refusal number and decision-0164 kind from it, so the kind is derived once (ruling 5); the corpus's `Expect` (7.1) and the guide's doc-truth test (9.3) are its test consumers.
  - Refusal 11 keeps its three variants.
  - Every `Display` keeps the operator's text, and tests pin each module's text once (ruling 8).

  Serves: CC10, CC2, CC9.
- [ ] 4.2 The arm's check against Git: `RouteDirs`, `HooksPath`, `ConfigList`, `CountObjects` and `WorktreeList` per repository with a region, and `Version` and `VarGlobal` once (2.42 or later; otherwise the documented locations, with the evidence saying so).
  - The answers parse into a typed `GitReport`.
  - `decide_reported(&Destinations, &GitReport)` is pure over `CanonicalPath` sets tagged with a closed `DestinationKind`, and gives refusal 9.
  - Refusal 5 (Q100):
    - `WorktreeList` is asked of the operated repository alone, and refuses the worktrees it names inside the checkout;
    - only where the operated repository is a linked worktree: a main entry that is the common directory and not `bare`, and a common `config` whose listing origin sets `core.worktree`;
    - each in-scope administration directory's `gitdir`, wherever the directory lies.

    Refusal 4 comes from the nested repository's toplevel answer.
  - Positive tests (Q100): a plain nested clone, a submodule whose module `config` sets `core.worktree = ../../../lib`, and a submodule operated from its own worktree each arm, with `WorktreeList` asked once, of the operated repository.
  - Order (DD10), as the close-check delta states it (Q81, Q105, Q108): 7 first, of several variables the first by name; then refusal 3 at the operated directory or an ancestor nearer than any `.git` entry, met by the walk up (5.1), and 0164's; then 10 and 11 as met; then 1, 2, 3, 6, 4, 5 and 8, kind by kind and by canonical path within a kind, refusal 8's command-scope variables after its files and template entries (Q114); then 9. The combined test is 2.2's. A test pins step 4's key: a bare shape at `a` beside a `.GIT` at `z` refuses with refusal 2, naming `z/.GIT`, and two bare shapes name the first by canonical path (Q108). Step 4 ends with decision 0164's `WorktreeConfigEnabled` for every repository but the operated one (Q115): a test pins that a nested clone enabling the extension beside a template holding a symlink refuses with refusal 8, naming the link, and beside an operated primary `commondir` with `PrimaryCommonDir`.
  - Test: the refusal-9 test feeds `decide_reported` the include layout's report and a destination set without the included file, and records the mutation that returns `Ok(())` without comparing.

  Serves: CC6, CC2, CL4.
- [ ] 4.3 Add `git/tests/refusals.rs`: one pins test per refusal layout of 1.1.
  - It covers refusals 1 to 8, 10 and 11:
    - refusal 7's six variables and its newline form (Q89);
    - refusal 8's include form with `%(prefix)/` on an include that applies and `~<no such user>/` in an inactive include, its `core.hooksPath` form with `%(prefix)/` (Q108), its relative-template, empty-hooks and three `:(optional)` forms, its command-scope form with the key in another case (Q91), and its forms read by a repository with no region: a relative hooks path in the global configuration beside the deinit'ed submodule, in that module's own `config` and in a template's, and a template's relative include and `core.worktree`, each naming the file that sets it (Q110), and its template-content forms, each naming the entry: a relative `hooks` link, a symlinked hook file, an `objects` link refused before any budget, a `commondir`, alternates, `modules/lib` and `worktrees/x` (Q114);
    - refusal 3 in its operated form: an operated bare repository and a subdirectory of one, naming the bare repository, and a bare shape between an operated subdirectory and its `.git` ancestor, naming it, while one beyond the `.git` entry arms (Q105);
    - refusal 10's unlistable nested repository, its directory, socket and FIFO where Git reads configuration, an active include loop, its not-started program, an answer that exits 0 but does not parse, or is read short (Q88, Q90), and an include or `core.hooksPath` of `~<no such user>/`, or an include of `~/` under an unset `HOME`, where Git reads it (Q108);
    - ruling 1's three forms;
    - the Q54 layouts that arm;
    - decision 0164's `WorktreeConfigEnabled` in a repository other than the operated one: the sparse submodule, its deinit'ed form and the plain nested clone, each naming its canonical `config` (Q115, Q116).
  - Each asserts the exact variant and the canonical path made by `CanonicalPath::of`, and records the mutation that removes the refusal.
  - Fix `pins_public_entry_points_cover_bare_expected_dirs_and_commondir_refusals` (`git/tests.rs:2233`) to expect the canonical path. Its macOS run is pending CI.

  Serves: CC2, CC10, MS6, CL4.
- [ ] 4.4 Commit group 4.
  - Check: fmt, and clippy for `brokkr-hands`. `quality/public-api/brokkr-hands.txt` is regenerated if `cargo public-api` with CI's pinned version is present. Otherwise it is recorded pending in `evidence.md`.
  - Serves: CC2, CC6, CC10.

## 5. The engine: a refused arm launches nothing, by type (checks: `cargo test -p brokkr-runtime --lib -- engine` green; `dispatch.rs`, `sequence.rs` and `worktree.rs` within 800 code lines)

- [ ] 5.1 `SpanPin` (DD11).
  - Drop `Default`, and make it `Pinned(Box<PinnedCheckout>) | Unchecked(NoRepository) | Refused(RefusedArm)`.
  - `NoRepository` is `DirectoryAbsent` or `NoRepositoryInAncestors`, decided without Git by one walk up from the canonical operated directory: at each directory a `.git` entry first, then refusal 3's shape (Q105). The first bare shape met nearer than any `.git` entry refuses with refusal 3, so no `NoRepository` is made over a bare repository. `expected_checkout`'s walk in `pins.rs` becomes that walk.
  - The step slot becomes `Option<SpanPin>`.
  - `Refused(None)`, `ArmCheckoutError::{Spawn, Refused}` and the `NotFound` → `Spawn` mapping in `resolve_pinned` (`worktree.rs:211-222`) go.
  - `TreeReads::Git` already carries the `GitEnvironment` the engine captures at its edge (2.2), so refusal 7 is judged on the inherited environment (Q72).

  Serves: CC3, CC2.
- [ ] 5.2 The arm token and the park.
  - `begin_effect_span` and `begin_step_span` return `Result<ArmedSpan, RefusedArm>`. `ArmedSpan` is zero-sized, with its private constructor in `heads.rs`.
  - `provisioned_body` and the step-body dispatch in `sequence.rs` take it by value.
  - Two park paths (Q93):
    - before the attempt's start is journaled, as dispatch arms an effect's span: `park_refused_arm` in `heads.rs` parks by `Park::ruled`, with the refusal's typed evidence;
    - after it, as a sequence step arms: `settle_refused_step` appends `EffectIndeterminate` through `append_gate_defect`, its reason marked `GATE-CHANGED-TREE` with the `ArmRefused` evidence, and returns `StepVerdict::Ended`, so the fold reads the park, as it does for a refusal at a step's close.
  - `arm_observation` moves from `dispatch.rs` to `heads.rs`.
  - `TreeEvidence` gains `ArmRefused { arm_refused, cause }`, with the closed, serialize-only `ArmCause`: `Refusal { refusal }` with refusal 7's `variable` and refusal 10's `question`, `outcome` and `diagnostic`; `Decision0164 { kind }`; or `Resolution { errno }` (Q94). `pin_error_evidence` matches every `GitPinError` variant with no wildcard.

  Serves: CC3, CC10, CC11.
- [ ] 5.3 The panel span and the gitlink parser.
  - `PanelSpan::open_under` (`carry/record.rs:146`) takes the active span's `PinnedCheckout`, so `arm_pinned_checkout_result` (`worktree.rs:259`) and its second arm go.
  - `worktree.rs:268`'s gitlink parser is replaced by `index.rs`'s.
  - The broken intra-doc link to `arm_pinned_checkout` is fixed.

  Serves: CC12, CC3.
- [ ] 5.4 Add `engine/arm_refusal_tests.rs`, which goes through `Engine::drive`. For each refusal layout of 4.3 but refusal 9, the run parks before the seat launches, its evidence names the canonical path, and the seat's marker does not exist. This includes:
  - ruling 1's three forms;
  - `GIT_TEMPLATE_DIR`;
  - refusal 8's `:(optional)` forms, and its global relative hooks path beside the deinit'ed submodule, where `d089a694b3`'s engine armed the span and the seat's hook beneath the gitlink path ran on the operator's `git submodule update --init` (Q110);
  - refusal 8's template form, a relative `hooks` link from a template outside the checkout, where `d089a694b3`'s engine armed the span and the operator's `git submodule update --init` ran the hook a seat wrote in the superproject's worktree (Q114);
  - a Git program that cannot start (`GitEnvironment.program`);
  - a module over its entry budget;
  - a sequence step whose arm refuses: a two-step sequence under a supplied Git program that fails the arm's route questions once a marker file outside the checkout exists, which the first step's driver writes. The first step closes clean; no driver of the second step launches; the effect settles `EffectIndeterminate` with the typed evidence; and replaying the journal folds to the park (Q93);
  - a git directory removed between the arm's two reads;
  - an operated bare repository, and a subdirectory of one, refused with refusal 3 where `d089a694b3`'s engine armed the span unchecked (Q105);
  - the reported gitfile route through `mods`;
  - the visible `.libgit` and `mirror.git` layouts of round 19's two engine tests, refused with refusal 3 (Q83);
  - the sparse submodule and the plain nested clone whose own `config` enables `extensions.worktreeConfig`, refused with decision 0164's `WorktreeConfigEnabled`, where `d089a694b3`'s engine armed the span and the seat ran (Q115).

  It also checks that a span outside any repository arms unchecked and runs. Each test records its mutation. Serves: CC3, MS6, CC11.
- [ ] 5.5 Add `engine/direction_tests.rs`, also through `Engine::drive`.
  - The reported route's armable form with only `mods` re-pointed refuses for unboxed `ContainsWork` and `AllGate` seats, naming `mods`, the test that fails on round 19's code (Q98). The route made whole by a seat, and its `commondir` form, refuse with `{"direction_changed": "<canonical lib/.git>"}`.
  - Move `gate_head_tests.rs`'s `nested_symlinked_git_dir_change_refuses_for_work_and_gate_seats` and `nested_commondir_change_refuses_for_work_and_gate_seats` to the armable variants of their layouts, the git directory and the mirror in an ignored directory (Q83). Each checks `lib/M`, then shows the check live by a positive control: the test's own plain `git status` in the superproject, with no pin, writes `lib/M`. The binding mutation removes the close's comparison, which fails the `direction_changed` assertion. The visible layouts become refusal-3 tests in 5.4.
  - Ordinary work closes clean in the submodule, linked-worktree, git-new-workdir and both `repo` layouts, the first relative worktree is refused naming `.git/config`, and a seat's uninitialized `submodule update --init` is refused naming `.git/config`.
  - A held module's own included `tools/x.cfg`, changed by an unboxed work seat, refuses naming it. After the engine's assertions, the test's own plain `git submodule update --init` and `git status` in the superproject show the fsmonitor live, as a positive control (Q110).
  - CL3's premise test: a seat's `setsid` process waits for the driver's exit and then writes `.githooks`. When `drive` returns, it is gone and `.githooks` is unchanged. The mutation leaves recorded descendants running.

  Serves: CC4, CC8, CL3, CL6, MS5, MS6, CC11.
- [ ] 5.6 Commit group 5.
  - Check: fmt, clippy for `brokkr-runtime`, and `bash quality/ratchet.sh files`.
  - Serves: CC3, CC11.

## 6. The box claims what its mounts deliver (checks: `cargo test -p brokkr-hands --lib -- hands::namespace` green outside the box; the in-box module compiles and its mutations are recorded pending CI)

- [ ] 6.1 Cut the nested-repository mounts (DD12).
  - Remove:
    - `bind_modules`, `bind_nested_git_dir`'s nested use and `bind_nested_entry`;
    - `nested_git_mounts`, `discover_nested_git` and `MountRoots`;
    - the build's walk and every Git question of this class at build;
    - `GitArmRefusal::NestedGitOutsideWorktree`;
    - with the nested binds, the read-only binds of every `modules/*/config` (Q79).
  - Remove the tests that asserted those mounts, among them `symlinked_nested_git_dir_is_bound_immovably`, and the subdirectory test's unused `elsewhere` and `let _` (D17).
  - Remove `bind_worktree_relative`, `self_bind_parent_chain` and the aliased import of `self_bind_parent_chain_parts` (D17).
  - Keep the operated repository's pins, opened beneath sealed handles (U8k), and decision 0164's refusals at build, in every box: `refuse_unsafe_git_at_arm` stays, its listing already running through `ask_with` (2.3, Q80).

  Serves: BX1, BX2, BX4, BX5, CC12.
- [ ] 6.2 The hooks rule.
  - `workspace.rs:370`'s `--tmpfs hooks` applies only where `hooks` is a real directory, observed with no symlink on its path. There is no mount where it is absent or a symlink. It stays on the common directory's `hooks`, the default hooks directory Git takes in a linked worktree too (Q111).
  - Tests over the argv: no `.git/hooks` mount for the symlinked (in and out of the worktree) and absent forms. Every mount of this class is the operated repository's from a handle, or a tmpfs on an observed directory path, over every corpus layout the box builds.

  Serves: BX3, BX6, BX2.
- [ ] 6.3 The store refusals (D10, Q66).
  - Add `Namespace::shows(&CanonicalPath) -> bool` over the binds the plan records, run once the plan is final.
  - Add `GitArmRefusal::StoreNotShown`, for an operated `objects` or `refs` symlink no mount shows, and `AlternateNotShown`, for an existing object directory that the operated store's alternates name, recursively, through DD2's resolver.
  - Tests, outside any namespace:
    - `repo`'s current form refuses, naming the `objects` symlink;
    - git-new-workdir keeps its symlinked-`config` refusal;
    - the `--reference` clone with its mirror outside refuses, naming the mirror's object directory, and builds with a declared read-only bind;
    - a private-common box reaches through to a further alternate.

  Serves: BX8, BX5.
- [ ] 6.4 Add `namespace/workspace/direction_box_tests.rs`, the in-box tests (Linux CI only). Each first asserts inside the box that every probed path exists as the fixture made it, and on any other answer prints the box's mount entries for it (D18). Tests:
  - the operated `.git` is immovable (`EBUSY`/`EXDEV`), and its leaves are `EROFS`;
  - configuration-named worktree content stays writable, and the close refuses it;
  - each intermediate component changed in the box succeeds, and the close refuses, naming it (Q101): `mods` re-pointed on the gitfile's route in its armable form (item 68, Q98); `x/y` replaced by a symlink on a gitfile's route and on a `commondir`'s; `w` re-pointed on a module's `core.worktree` route (Q84); and `.hk`, `.hk2`, `.hk3` and `tl` re-pointed on a hooks directory's and a template directory's route (Q104, Q111, Q112);
  - a held module's own included `tools/x.cfg` changed in the box succeeds, and the close refuses, naming it (Q110);
  - a symlinked nested `lib/.git` re-pointed in the box succeeds, and the close refuses;
  - a module `config` change succeeds, and the close refuses;
  - a boxed `submodule update --init` of an uninitialized gitlink fails, and the host is unchanged;
  - a boxed `git gc` beside a stale worktree's administration directory exits 0, and on the host the directory stays with its `gitdir` and `commondir` unchanged in bytes and inode, and the close is clean (Q75);
  - a linked worktree's submodule in a private-common lane builds, and `git -C lib status` succeeds;
  - a later call's box over a `wt2`, a `helpers` symlink, a `vendor/y` whose worktree lies elsewhere, a FIFO `.gitignore` or a made module builds at once, and the close refuses;
  - decision 0164's refusals at build, for a seat's call and for `brokkr exec`: `WorktreeConfigEnabled` and `PrimaryCommonDir`, each naming its canonical path, and the listing over a FIFO an include names refusing at a short deadline through the seam (Q80);
  - an operated repository whose `.git/info`, or `.git/worktrees/<name>/commondir`, is a symlink refuses at build, naming the leaf (Q82);
  - the symlinked and the absent default hooks;
  - a `setsid` process ends with the PID namespace, where the mutation drops `--unshare-pid`;
  - the alternates layout's boxed commit with its declared bind.

  Boxed ordinary work over every layout the box builds is task 7.3 (Q102). Each test records its mutation, with the failure `pending CI`. `evidence.md` records whether the `ENOENT`s of run 50321555167 are explained, or why the asserted precondition makes the claim hold regardless. Serves: BX7 (each test's asserted preconditions), BX1 to BX8, CL3, CL6, MS5, MS6.
- [ ] 6.5 Commit group 6.
  - Check: fmt, clippy for `brokkr-hands`, `bash quality/ratchet.sh files`, and `workspace/tests.rs` not grown.
  - Serves: BX1 to BX8.

## 7. Measurement: corpus expectations, ordinary work, census and sweep (checks: `cargo test -p brokkr-hands --lib -- hands::git::tests` green on this host; the census and the sweep pass locally, recorded as Linux-local)

- [ ] 7.1 Complete the corpus.
  - `fn expect(layout, boundary) -> Expect` is exhaustive, where `Expect` is `Arms`, `RefusedAtArm(RefusalKind)` (4.1) or `BoxRefused(BoxRefusal)`, and `BoxRefusal` is `LeafIsSymlink(leaf)`, `StoreNotShown` or `AlternateNotShown`. Under the namespace box, `LeafIsSymlink` is the expectation of git-new-workdir, `repo`'s classic form, and the operated symlinked `info/` and `worktrees/<name>/commondir` layouts (Q82).
  - `corpus/operations.rs` holds the one operation table, `fn operations(layout, boundary) -> &'static [Operation]` (Q102). Each `Operation` runs its command and asserts its host postcondition, never its exit alone. Beside a stale worktree, `git gc` leaves the administration directory gone unboxed, and kept in the box with its pinned leaves unchanged (Q75). `git worktree add` outside the checkout applies unboxed only.
  - A test asserts that every `ArmRefusalKind` but refusal 9 has a layout naming it, `Budget` among them (Q92).
  - The layouts of Q110 and Q111 expect: the held module's include layout and the template's absolute include `Arms`; the relative hooks paths a repository with no region reads, and the template's relative include and `core.worktree`, `RefusedAtArm` with refusal 8's kind; the `.hk3` layout `Arms` under every boundary. The template layouts of Q114 expect `RefusedAtArm` with refusal 8's kind, but the plain template, which `Arms`, under every boundary.
  - `Expect::RefusedAtArm` takes a `RefusalKind` (DD10, DD23). The layouts of Q115 to Q117 expect, under every boundary: the sparse submodule, its deinit'ed form and the nested clone `RefusedAtArm(Decision0164(WorktreeConfigEnabled))`; the nested clone whose include sets the extension, the remedied submodule, and the template whose `config.worktree` includes a tracked file, `Arms`.
  - Serves: MS1, MS5, CL4.
- [ ] 7.2 Add `git/tests/ordinary.rs`: every operation `operations` applies through the pins, in every layout whose `expect` is `Arms` there.
  - The large deadline layout (100,000 paths) stays outside the corpus, and prints each question's duration.
  - The 24-submodule layout prints its 48 questions' durations.
  - The remedied submodule's `git submodule update` and `--init --recursive` close clean, and leave `.git/modules/lib/config` unchanged in bytes and inode (Q117, item 85).
  - A missing git-lfs fails where boundary evidence is required and skips elsewhere. A missing built-in FSMonitor skips, naming the version.
  - Serves: MS5, CC5, CC7, CC8, CL4.
- [ ] 7.3 Add the boxed ordinary work to `namespace/workspace/direction_box_tests.rs` (Linux CI only; Q102). It enumerates every layout whose `expect` under the namespace box is `Arms`, and every operation `operations` applies there: among them the LFS-filtered add, `git fetch --deepen 1`, `git submodule update --init --recursive` over initialized submodules, the commit in a plain nested clone, the split-index commit, and `git gc` beside a stale worktree. For each it asserts the command's exit, its host postcondition and a clean close, and records its mutation, pending CI.
  - Serves: MS5, BX1, CC8.
- [ ] 7.4 Add `git/tests/census.rs`, Linux only (MS3).
  - It traces every `Expect::Arms` layout with `strace -f`, under the layout's environment, running MS3's commands and a `git init` outside the checkout. It asks the route questions again after the last command.
  - It classifies paths into the five classes, and fails on the three failure kinds and on a foreign program. It prints the version and the class counts.
  - A missing `strace` fails it where boundary evidence is required.
  - Bindings, each recorded:
    - the dropped-symlink mutation names `conf`;
    - the dropped template directories name a path in `tpl`;
    - the dropped listed hooks directories name the conditional hooks directory;
    - the hooks and template directories recorded by their resolution alone name `.hk` and `tl`, the census's routes taking in the path Git spells to the template it copies (Q104);
    - the walker that skips `info/` names `.git/info/attributes`.
  - It activates no held module, since `git submodule update --init` writes the recorded `config`; `evidence.md` names that limit beside the sweep's oracle, which covers it (Q110).

  Serves: MS3.
- [ ] 7.5 Add `git/tests/sweep.rs`, Linux and macOS (MS4).
  - Mutations are generated from the armed manifest's records, plus D14's fixed creation list, made in every template directory as in every git and common directory (Q114), the walk mutations, the cross-span pair and the census's absent probes on Linux.
  - Every object it puts in place is a marker object.
  - The oracle is the direction questions plus `git status` everywhere MS4 names, a `git init` and a `git clone --sparse` of the operated repository outside the checkout, each with `git status` (DD23), and last the operator's `git submodule update --init --recursive` with `git status`, counting only that command's markers (Q110).
  - It lists representatives and uncreated paths in `evidence.md`, and prints its counts and duration.
  - It fails on any mutation that changed direction and closed clean.
  - A test outside the sweep pins item 5's ignored re-creation limit.
  - If its local duration suggests it passes 12 minutes on CI, add a job of its own in `.github/workflows/ci.yml`, and in the macOS shard definition if needed.

  Serves: MS4, CL7.
- [ ] 7.6 Add the outside-the-class tests that CL7's scenarios state:
  - a configured command line;
  - a remapped `.gitmodules`;
  - `fetch --deepen` against `info/grafts`;
  - a sibling worktree's gitfile, against its administration directory;
  - a repository inside an ignored tree;
  - a directory deleted and remade ignored across spans, and both steps in one span.

  Serves: CL7, CL5.
- [ ] 7.7 Make sure CI can run the census: `strace` is installed by `.github/actions/setup-bubblewrap` on the Linux engine machines, and the census and in-box tests fall in a shard `scripts/test-shards.sh` runs there.
  - Check: read the action and `scripts/test-shards.sh`, and edit only if a gap exists.
  - Serves: MS3, MS7.
- [ ] 7.8 Commit group 7.
  - Serves: MS1, MS3, MS4, MS5.

## 8. Round 19's Low and Info items (checks: each item below shown fixed by a test or a grep)

- [ ] 8.1 One home per rule (D17).
  - Check: `grep -rn "fn read_small_file\|fn entry_io\|fn parse_gitfile_target\|160000" crates/` shows one definition each, and no duplicated gitfile parse.
  - Serves: CC12.
- [ ] 8.2 The errno tests in `crates/brokkr-runtime/src/bundle/pinned_refusal/tests.rs:104` and `bundle/tests/walk_908.rs`'s `assert_spawn_errno` match a typed `io::ErrorKind`, never `detail.ends_with`. Wherever `SkipError::Git` carries a string, it gains the kind.
  - Serves: CC10.
- [ ] 8.3 Wrap the long line in `docs/guides/journal-and-verification.md:182`.
  - Check: `cargo doc -p brokkr-runtime --no-deps` gives no broken intra-doc link warning for `arm_pinned_checkout`.
  - Serves: CL8.

## 9. Records: decisions, the guide and the security model (checks: the doc-truth tests green; `scripts/docs-lane.sh` or its tests where it applies)

- [ ] 9.1 Amend decision 0166 in place, keeping its number and `proposed`. It states:
  - the class;
  - the predicate;
  - the supported layouts by boundary;
  - the refusals 1 to 11 with 0164's;
  - items 1 to 7 of what lies outside;
  - the close's rules and order;
  - the box's claims: the operated repository alone, no symlink bind, no nested repository.

  It supersedes its ruling 2 (a pinned link, nested binds, out-of-root refusals) and ruling 3 (a symlinked data name's target walked). DD18's three readings are named as `proposed`. Serves: CL8, CL7.
- [ ] 9.2 Amend decisions 0164 and 0165 in place, each naming 0166 and keeping `proposed`:
  - 0164 ruling 4's box bullet: a tmpfs only on a real `hooks`, and `modules/*/config` removed from the paths it binds read-only, on item 58's reason (Q79). Its opening operator words of 2026-12-15 stay verbatim.
  - 0165 ruling 2: no nested repository is bound, with item 58 and the threat model's reason.
  - 0165 ruling 4: a symlink records its link, and what it names is recorded in its own right.
  - 0164 ruling 4's refusal of `extensions.worktreeConfig` at arm: every repository the arm records, judged on its own `config` and on the scopes Git lists, while the box's check at build stays the operated repository's (DD23).

  Update the decision index row. Serves: CL8.
- [ ] 9.3 Update `docs/guides/journal-and-verification.md`.
  - **The direction paragraph and box notes.**
  - **The refused-shapes table**, one row per `ArmRefusalKind::ALL` number with its remedy, and the box's refusals with their follow-up.
  - **Every cost and limit CL8 lists:** Q54, Q56, Q57, Q58, Q61, Q63, Q66, Q68, Q73, the 120-second deadline, Git older than 2.42, an indeterminate attempt, and the operator under another `HOME`. Also a stale worktree a boxed `git gc` cannot prune, with its remedy (Q75); the box's refusal of an operated symlinked `info/` or `worktrees/<name>/commondir` (Q82); and refusal 7's newline form (Q89). Also refusal 3's remedy for an operated bare repository, a worktree of it (Q105), and refusal 8's remedy for a refusal 10 whose diagnostic names a path Git could not expand (Q108). Also refusal 8's relative hooks path read by a repository with no region, with its remedy: set it in the operated repository's own configuration or spell it absolute, initialize a held module before the run or remove its key, and unset a template's `core.worktree` (Q110). Also refusal 8's template entries, with their remedy: replace a symlink by a copy of what it names, or link the template directory itself, and remove a `commondir`, alternates, `modules` or `worktrees` entry; a dot-named symlink, which Git does not copy, refuses too (Q114). Also decision 0164's `extensions.worktreeConfig` row, widened to every repository the arm records, with its measured remedy: in the repository's worktree, `git sparse-checkout disable`, then `git config --unset extensions.worktreeConfig`, a held module initialized first or its git directory removed, and no `git submodule update` needed after (Q115 to Q117, item 85).
  - **A doc-truth test** holds the table to `ArmRefusalKind::ALL` number for number. Its mutation is recorded: drop a row, or add a variant.

  Serves: CL8, CC2, CL3.
- [ ] 9.4 Update `docs/security-model.md`'s box claims and its paragraph on the writable git common directory. It names what the close refuses in place of the `extensions.worktreeConfig` route it called known-open.
  - Serves: CL8, BX4.
- [ ] 9.5 Keep the CLI's opener inventory and doc-truth tests true for the moved and removed readers.
  - Check: `cargo test -p brokkr-cli --test it -- opener doc_truth`, or the inventory's own test names.
  - Serves: CC12, CL8.
- [ ] 9.6 Commit groups 8 and 9.
  - Serves: CL8, CC12.

## 10. Exact coverage: every item of the commission's 390 (checks: a disposition row per item in `evidence.md`; the coverage gate pending CI)

- [ ] 10.1 For each of the 390 items the commission lists at `d089a694b3`, record in `evidence.md` whether its code was removed (DD16, by the task that removed it) or is covered (by the test that covers it). The items that remain go first:
  - in `brokkr-core`: `findings/word.rs`, `gate_read/record.rs`, `gate_read/carry.rs` and `policy.rs`;
  - in `brokkr-cli`: `verbs/backup/git.rs`, `folder.rs` and `hands.rs`;
  - in `brokkr-runtime`: `gate_read.rs`, `gate_read/carry.rs`, `gate_read/objects.rs`, `heads.rs`, `snapshot.rs`, `worktree/git.rs`, `decide.rs`, `places/ignored.rs`, `anchor.rs`, `bundle/gate_read.rs` and `carry/facts.rs`;
  - in `brokkr-hands`: `private_common/git.rs`, `private_common/promote.rs`, `git.rs:709` and `snapshot/git.rs`.

  Each gets a test that asserts an exact value or variant, or unreachable code is removed. The gate is never lowered. Serves: MS7.
- [ ] 10.2 Check every guard left out because the gate would count it unreachable (Q96; decision 0071 ruling 9).
  - Each has a comment at the omission, opening `guard omitted:`, that names the removal-control test of the invariant that makes the guard unreachable.
  - Check: `grep -rn "guard omitted:" crates/` lists each, and every test it names appears in `cargo test --workspace -- --list`. Each such test's binding mutation, the one that breaks the invariant, is recorded in `evidence.md`.
  - Serves: MS7.
- [ ] 10.3 Commit group 10.
  - Serves: MS7.

## 11. The workspace gates, and the handoff (checks: each command exits clean, or its output is recorded)

- [ ] 11.1 Run `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`.
  - Serves: all codes (house gates).
- [ ] 11.2 Run `cargo test --workspace --all-features --locked`, split by crate or target around the seat's command limit. A failure is fixed if it is this change's, and recorded by signature if not.
  - Serves: all codes.
- [ ] 11.3 Run `cargo run --locked -p brokkr-cli -- library compile --bundle recipes/self` and `… recipes/verify`.
  - Serves: all codes (house gates).
- [ ] 11.4 Run the quality gates by their own invocations (Q103).
  - **Locally:**
    - `bash quality/ratchet.sh files`;
    - `bash quality/ratchet.sh clones`, where jscpd is installed, and recorded pending otherwise;
    - `bash quality/ratchet.sh baselines d089a694b3`, so no baseline was raised;
    - `cargo test -p brokkr-cli --test it -- suppressions ratchets`, which hold the `#[expect]` and `#[allow]` counts to `quality/suppressions.txt`;
    - clippy (11.1), which holds function length 100, nesting 5 and arguments 7 (`clippy.toml`).
  - **Pending CI**, recorded so in `evidence.md`:
    - `quality/ratchet.sh crap`, which needs exact coverage's `target/coverage/lcov.info` and holds cyclomatic complexity (a new function within 15);
    - `quality/ratchet.sh api`, unless the pinned nightly and `cargo-public-api` are present.
  - There is no new `jscpd` clone and no new `#[allow]`.
  - Serves: all codes (ruling 4).
- [ ] 11.5 Check that `git diff --exit-code d089a694b3 -- contracts fixtures policy/phase-machine.json reference` is empty.
  - Serves: CL8 (frozen surfaces).
- [ ] 11.6 Record in `evidence.md` what only CI shows, as pending with no run id: the in-box tests and the census on Linux, the sweep and the canonical-path test on macOS, exact coverage, the public-API snapshot if not regenerated, and CI's Git versions. The seat does not push.
  - Serves: MS7.
- [ ] 11.7 Commit the gate fixes and the evidence.
  - Check: `git status --short` is clean.
  - Serves: MS7.

## 12. The archive (checks: `cargo test -p brokkr-cli --test it -- openspec_retention provenance` green)

- [ ] 12.1 Run `openspec archive 2026-12-19-1088-git-direction-routes --yes` last.
  - It folds the four capabilities into `openspec/specs/`.
  - Stage the moved paths before the retention tests (`tests/support/tracked.rs` reads `git ls-files`).
  - Keep each capability's provenance append-only, with one pointer to the archived directory.
  - Commit the fold.
  - Serves: CL8, MS7.
