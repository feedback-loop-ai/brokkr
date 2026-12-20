# Git's routes to a repository's direction, closed as a class (#1088): tasks

Status: proposed. Change: `2026-12-19-1088-git-direction-routes`. Refs #1088. Commission `1088b25r2`.
Build to the four deltas amended at `ff7ffa729f` and `design.md` (DD1–DD27) reconciled at `f3fd0e2f26`. The proposal’s D1–D18 and Q1–Q158 preserve the clarified record and attribute the historical measurements. DD15 and DD27 govern the revised checks. The production baseline is round 19’s `d089a694b3`.

## How this file is worked

- **Order.** Work the groups in the design's build order, starting with the round-19 baseline and ending with records, gates and the archive. Pass each group's focused local checks before the next group. For work that requires CI, record local compilation and any host checks separately, keep the test outcome pending, and carry the unchecked acceptance to 11.8. A later group cannot certify an earlier check.
- **Requirements.** Every task names the requirements it serves by the codes in the table below.
- **Progress is recorded here as the work goes, not at commit time.**
  - Before a group's first edit, its heading gains `(in progress)`, and the group's checks line stays as written.
  - Tick a task after observing its implementation and focused checks. Under the task add `Evidence n.m:` with the command and observed result before starting the next group. On re-entry read the current artifacts and worktree, reconcile each existing tick with the surviving edit and cited verification, and return a task whose work no longer holds to pending with the reason.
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
| CC10 | `git-direction-close-check` | Every refusal is typed and names its canonical path or offending variable |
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
| MS6 | `git-direction-measurement` | Each refusal, reported route and new rule has a binding test |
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

## 0. The tree the work starts from (checks: reconcile `git status --short` and `git diff --stat d089a694b3 HEAD -- crates docs quality .github` against the ledger)

- [ ] 0.1 Reconcile the worktree before the first edit.
  - Verify the history with `git log --oneline -12`. Read the current proposal, four deltas, design and task ledger. Verify the inert amendments at `ff7ffa729f` and reconciliation at `f3fd0e2f26`. Reconcile intervening edits and existing ticks against the current worktree and their evidence (Q113).
  - `git status --short` shows nothing, or else each surviving edit is read against the design. One that matches is kept, never erased because it is unremembered. Anything else is named in `notes`.
  - `git diff --stat d089a694b3 HEAD -- crates docs quality .github` is empty, so "round 19's code" is the tree as it stands. If it is not empty, the difference is named here, and group 1 runs in an export of `d089a694b3` instead (1.3).
  - Serves: MS6 (the base every "fails on round 19's code" claim is measured on).
- [ ] 0.2 Create `openspec/changes/2026-12-19-1088-git-direction-routes/evidence.md`, the change's evidence (MS7). It has these sections:
  - **Ran locally:** host, Git version, no namespace box.
  - **Round-19 baseline:** group 1.
  - **Binding:** one row per new test with the test path, compiling mutation, command and failing assertion, and restored result. Keep an unrun CI observation pending.
  - **CI:** each check with its run id, or `pending`.
  - **Instrument limits:** MS7's list, verbatim in substance.
  - **Coverage dispositions:** group 10.
  - **The in-box `ENOENT`:** D18.

  Serves: MS7.

## 1. Corpus builders and the round-19 baseline

Focused checks are the test-only corpus build and the bounded baseline probes in 1.3. Record an observed result or the precise pending CI check for each planned probe.

- [ ] 1.1 Add the corpus builders as test-only code, before any production edit.
  - Place: `crates/brokkr-hands/src/hands/git/corpus/{mod.rs,ordinary.rs,routes.rs,refused.rs}`, declared `pub` in `hands/git.rs` and re-exported as `brokkr_hands::hands::corpus` from `crates/brokkr-hands/src/hands.rs`. Gate both with `#[cfg(any(test, feature = "test-support"))]`, following the parent re-export for `stage_seat_store_in` (DD15, Q95). `crates/brokkr-runtime/Cargo.toml` gains the dev-dependency edge `brokkr-hands = { workspace = true, features = ["test-support"] }`, as `brokkr-drivers` has, so `Cargo.lock` does not move.
  - Shape: `enum Layout` with `const ALL`, and one builder per layout. Every builder runs Git under a test-supplied environment with its own `HOME`, its own `XDG_CONFIG_HOME` unset or set, and its own command scope or none. It never uses the runner's environment and never changes the process environment (ruling 9).
  - Layouts: every one MS1 lists.
    - The ordinary floor.
    - Round 19's reported routes, in both forms.
    - The shapes beyond the floor.
    - Every route kind, Q58, Q61, Q63 to Q65 and Q68 to Q71 among them. Include BX5's Q47 fixture with the nested git directory inside the worktree and only its `objects` target outside all mounts. Keep it separate from the external nested git directory and the operated hidden store.
    - One layout per refused shape, refusal 7's six variables and refusal 8's forms included, and ruling 1's three forms.
    - git-new-workdir, and both `repo` forms built by hand, each with at least 600 loose objects, a pack over 1 MiB and alternates naming a mirror. The mirror lies outside the checkout (Q66).
    - The analyze visit's (Q75 to Q103): the reported gitfile route's armable form, `mods` naming a directory outside the checkout with no `core.worktree` in the module (item 68, Q98); a module's `core.worktree = ../../../w/lib` through a tracked symlink `w` naming the toplevel (item 62, Q84); a symlinked `modules/` naming a directory at the same depth (item 63); an empty shared `init.templateDir` (Q76); refusal 7's newline form (Q89); refusal 8's command-scope form with its key in another case (Q91); `GIT_DIR` beside a primary `commondir` (Q81); a stale worktree's administration directory outside the checkout (Q75).
    - The seventh clarify visit's (Q104 to Q108): `core.hooksPath = .hk/hooks` through a tracked symlink `.hk` naming `tools`, a `.git/hooks` symlink to `../.hk2/hooks` through a tracked symlink `.hk2`, and a global `init.templateDir` of `<worktree>/tl/tpl` through a worktree symlink `tl` naming `good` (item 69, Q104); an operated bare repository, a subdirectory of one, and a bare shape between an operated subdirectory and its `.git` ancestor (item 70, Q105); an absolute `HOME` holding `~` (item 71, Q106); refusal 8's `%(prefix)/` forms on an include that applies and on a `core.hooksPath`, its `~<no such user>/` form in an inactive include, and refusal 10's forms Git cannot expand where it reads them (item 73, Q108); and a bare shape at `a` beside a `.GIT` at `z` (Q108).
    - The eighth clarify visit's (Q110 to Q112): the deinit'ed submodule whose module `config` includes `../../../tools/x.cfg` and names an existing absolute hooks directory within the writable worktree (item 75, Q131). Assert that `.git/modules/lib` remains after deinit and that the test hook is initially absent. Also include refusal 8's relative hooks path read by a repository with no region, in the global configuration beside that submodule, in the module's own `config` and in a template's `config` (items 74 and 76); a template whose `config` includes an absolute file, includes a relative one, or sets `core.worktree` (item 77); and an operated linked worktree whose common directory's `hooks` is a symlink to `<worktree>/.hk3/hooks` through a tracked `.hk3` naming `tools3` (item 78). The corpus's shared relative hooks layout sets `core.hooksPath` in the operated repository's own `config`, and its global hooks directory is absolute (Q110).
    - The ninth clarify visit's (Q114): a global `init.templateDir` naming a template outside the checkout whose `hooks` is a relative symlink into the superproject's worktree `hk`, beside an uninitialized gitlink `lib` with no `.git/modules/lib` in a fresh nonrecursive clone (items 79 and 89, Q122); templates holding a symlinked `hooks/post-commit`, an `objects` symlink to a store of more than 512 loose objects, an absolute `commondir` naming a repository in an ignored directory (item 80), an `objects/info/alternates` (item 81), a `modules/lib` and a `worktrees/x` (item 82); and a template of directories and regular files holding a `HEAD`, an `info/exclude`, `hooks/pre-commit` and a root `gitdir` (item 83).
    - The second design visit's (Q115 to Q117, DD23): a submodule after `git sparse-checkout set d1`, that submodule deinit'ed, and a plain nested clone whose own `config` enables `extensions.worktreeConfig` (items 84 and 85); a nested clone whose `config` sets no extension but includes a file that does, beside a `config.worktree` with an inert `fixture.observation` value (item 84); a submodule whose sparse checkout the operator undid with `git sparse-checkout disable` and `git config --unset extensions.worktreeConfig` in both item 90 histories, with and without a `submodule update` after sparse setup before the remedy (Q132); and a global `init.templateDir` naming a template whose `config.worktree` includes the absolute path of a tracked file, while its `config` sets no extension (item 86).
    - Q118–Q127. An own true followed by included false with no `config.worktree`, in a primary and a linked fixture for both stores. An empty `GIT_DIR`, command-scope refusal 8, a FIFO index, a held and a shared include reaching a template via the same two files, a subdirectory within hooks and stale-worktree fixtures with and without a live sibling.
    - Q141–Q149. Extend the converging reader fixture with CC9’s exact totals. Build the disposable `F/home` and device routes, ordinary `src` and configured `.githooks`, and both global template value forms. Add fresh and prepopulated LFS stores with the global filter. Prepare item 93’s registered modules and absolute-path worktrees with and without live siblings. Use one plain builder for CC9’s post-arm flood and CC10’s changed index.
    - Q150–Q158. In the external `mods` fixture keep two separate stores and just one route to the original (CC4). Keep `F` outside any enclosing repository. Include MS3’s independent tracked `src/one` start and directory links. Parameterize the held module by slashed name, regular or linked `config` and hook presence. Use a separate shared file for CC4’s ordering tests. Build CC2’s effective and inactive hooks values and both command encodings in both conditions. Use the plain layout for CC5’s operated invalid index and FIFO ignore cases. Reuse the initialized submodule builder for the second invalid-index close. Confirm a valid module index, the module’s canonical toplevel and the resolved module git directory before applying that case. Keep DD27’s plain nested clone as a separate fixture.
  - Add the five DD27 scenarios to the fixture inventory. Distinguish the three-byte nested index from an unknown extension, keep the four inactive or active file-include cases, represent the pure destination misses as data, and provide both IPC kinds and discovery-name occupancy controls as prescribed there.
  - Freeze the ordered independent cases before arm for each revision, copy and instrument. Key observations by parameterized case, boundary, phase, absolute start spelling, operation, planned occurrence and question or relative entry. Plan new starts from the edit. Preserve sequence and multiplicity. Fail on any missing, extra, duplicate, reordered or substituted observation (DD15, MS1).
  - Use `fixture.observation` and distinct valid inert values or non-executable 0644 files. Check mode-only changes as filesystem records. Use only disposable fixture data for direction inputs. Ordinary installed helpers, real LFS, built-in FSMonitor and test driver signals retain their separate roles.
  - Use the shared `Expect` and operation table in 5.5 once the refusal kinds exist. Complete the boxed coverage in group 7. One shared submodule-fixture builder replaces the three copies (D17).
  - Check:
    - `cargo test -p brokkr-hands --lib -- hands::git::corpus` builds every layout.
    - A test asserts that `git status` exits 0 at each supported layout's toplevel (MS1 scenario "Every supported layout is one Git reads").

  Serves: MS1, CL4, CC5.
- [ ] 1.2 Write bounded baseline probes using only the public behaviours of `d089a694b3`, including `GitPins::arm_direction` and `verify_entry`, `Engine::drive` and the namespace build and mount description.
  - Use the same parameterized inert cases on both revisions. Build the span and independent controls separately from the same starting state. Check initial entries, settings, working directories and store state within each copy. Take the clean observations before mutation. After settlement repeat the inert edit only on the independent control. For arm and build refusals run the separate control with no span body or close. Keep follow-up Git off the refused checkout.
  - For each case compare plain Git's selected locations and applicable ordered configuration rows. Inspect the declared child when selection is unchanged. For creation check absence, successful creation, copied mode and bytes or link text and its destination from the copy. For activation check the retained or newly created store and selected module top, base, origins, values and child. Compare copies by substituting only their declared roots. Keep write, launch, verdict and location evidence separate.
  - Cover all MS6 arm refusals except 9, including the three forms of ruling 1, missing Git, the three optional-path forms, the set `GIT_TEMPLATE_DIR`, the template relative-hooks form, the bare cases, the budget and resolution cases, and the per-worktree configuration cases. Measure actual start, write, close or build outcomes at the boundary the revision exposes. Use inert template-copy and retained-store controls for Q58, Q63, Q110, Q114 and Q122. Use independent discovery and selected content for Q105. Record what the masked own enable does at the pin, before namespace dispatch and in both standalone build paths.
  - Keep three separate gitfile cases. Recheck the reported in-tree gitfile and commondir with inert data. For CC4's external case inspect both stores, the unchanged gitfile and sole route before and after the link-only edit. Require the clean arm and unchanged close, and record the actual changed close. The prediction is `DirectionChanged` at `F/old/lib`. On independent controls check both selected directories and their ordered configuration rows at the module top. Measure the separate gitfile rewrite at `lib/.git` (Q150).
  - Measure `w`, `.hk`, `.hk2`, `.hk3` and `tl` independently. Observe the selected worktree and hooks base and child for the first four, and fresh copied template data for `tl`. Record the actual old `.hk2` and `.hk3` results even if they differ. Compare both held writes for deinitialized `lib` and for each slashed module config form using retained activation. For moved and new gitlinks check the actual module top, selected relative hooks base and inert child, including fetched data. Use the template include and sparse-copy controls to compare exact origins and inert values.
  - Compare the ordinary git-new-workdir and both `repo` layouts, the private-common linked-worktree submodule, and the symlinked nested entry. Record mount descriptions as argv evidence. Register separate pending Linux CI rows for the nested-link command and close and the private-common submodule build and operation at `d089a694b3`, owned by 7.7. For the private-common case record the exact stopping stage and canonical typed reason if build refuses. In that case the body operation is not reached. Carry the Q83 inert nested configuration edits through both available instruments.
  - Cover MS6's changed outcomes and preserved successes, including literal tilde in `HOME`, both LFS states, administration paths with and without siblings, both flood cases, FIFO observations and Q151–Q156's configuration, held-store and data cases. Record unavailable old internals separately. Include DD27's nested-index and file-origin controls and keep the pure refusal-9 decision out of the round-19 harness.
  - Check MS4's two named old closes for untrack-and-ignore and a new symlink into the object directory. The separate MS3 trace comparisons for `conf`, its include and the newly active hooks destination are owned by 7.4 and 7.7. Preserve the compiling mutation control for every new test, including preserved successes.
  - Register two separate round-19 CL3 process-settlement controls for 7.7. Reuse 5.5's `Engine::drive` container-boundary case and 6.4's namespace PID lifecycle case, adapting the drivers to the old public entry points. Both use a non-executable sentinel in a disposable recorded route and check host state after settlement. Keep them distinct from the nested-link and private-common layout cases.
  - Give each potentially blocking arm, close, build and control its own timeout. Serves: CL3, MS1, MS2, MS3, MS4, MS6.
- [ ] 1.3 Run the probes on round 19's code, and record each result in `evidence.md` under "Round-19 baseline", naming the probe and the observed outcome.
  - Where 0.1 found the tree equal to `d089a694b3`, the probes run in the worktree in a scratch module that is removed afterwards.
  - Otherwise they run in a `git archive d089a694b3` export under `target/r19-baseline/` with its own `CARGO_TARGET_DIR`, as round 19's reviewers ran theirs.
  - Command: `cargo test -p brokkr-hands --lib -- r19_baseline` and `cargo test -p brokkr-runtime --lib -- r19_baseline`. Each output is saved under `.forge/scratch/1088b25r2/`. Require the runtime probe build to import 1.1's corpus as `brokkr_hands::hands::corpus` through the dev-dependency, and check that the runtime command executes the intended probes. The regular feature-off API remains covered by 11.4.
  - Record revision, host, Git version, starting state, operations attempted, controls, exact result and location. Log disagreements and earlier stops as observed and name them in `notes`. Keep predictions, changed verdicts, changed paths, preserved results, new internal assertions and pending observations distinct. Record the command and result for each evidence line.
  - Record the two MS3 census cases, the nested-link and private-common namespace cases, and both CL3 settlement controls from 1.2 as separate pending Linux CI rows in the baseline ledger. Remove the local public-behaviour scratch probes after their run. Task 7.7 supplies committed test-only drivers and staging for the separate CI runs, with 7.4 supplying the census harness. Task 11.8 records the outcomes. Check `git status --short` against the reconciled worktree, including the task ledger, 1.1's builders and `evidence.md`.

  Serves: CL3, MS3, MS6.
- [ ] 1.4 Commit group 1 in the repository's message style ("hands: corpus builders for Git's direction routes, and round 19's baseline").
  - Check: `git show --stat HEAD` names only the corpus modules, their `mod` declaration in `hands/git.rs`, the gated parent re-export in `hands.rs`, the dev-dependency edge in `crates/brokkr-runtime/Cargo.toml`, `evidence.md` and this file (Q113). Any other path is named in `notes`.
  - Serves: MS1, MS6.

## 2. Paths, routes, refusals, Git's environment and Git's questions (checks: `cargo test -p brokkr-hands --lib -- hands::git::route hands::git::refusal hands::git::env hands::git::ask hands::git::tests::git_behaviour` green; each new test's mutation recorded; every new type has a production consumer in the group that adds it, Q97)

- [ ] 2.1 Add `hands/git/route.rs` (DD2) and `hands/git/refusal.rs`, consumed in this task by `GitPins::resolve`, the direction walker and the nested walk (Migration Plan, step 2; Q97).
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
  - **Typed replacements** (DD10, Q139). Land refusal 1 with its producer. Migrate every `pins.rs` construction, including discovery disagreements, unusable gitfiles, wrong kinds and I/O, to the appropriate typed cause with `CanonicalPath`. Keep `PrimaryCommonDir`, `WorktreeConfigEnabled` and `UnresolvableEntry` distinct. Preserve operator text and pin it once per module (rulings 2 and 8).
  - Move the `nested_git_paths` conversion in `hands/snapshot.rs` here from 3.5. Match every `SnapshotError` explicitly. Preserve `Pin` and I/O causes, and the extension's own path. Keep directory and regular-file failures distinguishable under the typed entry error. No wildcard or string fallback. Exercise the mapping with exact variants. Retire the old error once 2.3 migrates the remaining data-question producers in this same group.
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
    - an absolute `HOME` holding `~` arms (the preserved baseline success of Q128), and the mutation that refuses any `~` fails it (Q106); `GIT_WORK_TREE` and `GIT_DIR` set together name `GIT_DIR` (Q108).

  Serves: CL2, CC2, CC6, CL7.
- [ ] 2.3 Add `hands/git/ask.rs` and `hands/git/answers.rs` (DD7), consumed in this task by every Git process the arm and the close run, and by decision 0164’s listings (Q97).
  - **Two kinds of question** (Q86): `RouteQuestion` (`GitDir`, `CommonDir`, `Toplevel`, `HooksPath`, `ConfigList`, `ConfigFile(CanonicalPath)`, `CountObjects`, `WorktreeList`, `Version`, `VarGlobal`) and `EngineQuestion` (`Data(DataQuestion)` or `Decision0164(Listing)`). `DataQuestion` restricts the close to `IndexStage` and `Ignored` (Q154). `Listing` selects `Guard`, `OwnFile` or `IncludingFile` (DD7).
  - **Two argv builders** (ruling 10): `route_argv` under `ObservedEnv`, from the entry's directory with `GIT_CEILING_DIRECTORIES` naming its parent and decision 0164 ruling 4's program pins except `core.hooksPath`; `engine_argv` under `EngineReadEnv` with `PinnedDirs` and every pin, `core.hooksPath=/dev/null` included. Table tests assert each variant's argv and `GIT_` environment, and that the route pins hold no route key: `include.path`, `includeIf.*`, `core.hooksPath`, `core.worktree` and `init.templateDir`.
  - **Framing** (Q89; items 64 and 65), as DD7's table states it: one `rev-parse` directory answer a process, read less one final newline; `-z` for the configuration listings, `git worktree list` and both `ls-files`; `count-objects -v` by line with C-unquoted alternates; `git version` and `git var` by line.
  - **Configuration records** (Q123). Parse `ConfigValue::Bare` versus `Explicit(bytes)` at the first LF of each NUL-terminated entry, preserving empty and multiline values. DD7's file listings carry no prefix, `Guard` has scope and NUL, `ConfigList` scope and NUL then origin and NUL. Share the typed entry parser with the other scoped consumers.
  - **`Ran`** (Q87, Q90): `Exited { status: ExitStatusKind::{Code, Signal}, stdout, first_line }`, `Deadline`, `NotStarted(io::ErrorKind)`, `Unsettled(Unsettled)`, `ReadFailed(io::ErrorKind)` or `OverBound`. `Question::answers` admits exit 1 with an empty stdout for `VarGlobal` alone.
  - **Typed parses** (Q88): `ConfigListing`, whose `ConfigOrigin::{File(SpelledPath), CommandLine}` gives `Malformed(UnknownOrigin)` for any other origin; `GitVersion`, `Malformed(UnparsableVersion)` and never "older"; `CountObjects`, `WorktreeList`, the directory answers, `IndexStage` and `Ignored`, each `Malformed(IncompleteRecord)` or `Malformed(UnknownLine)` where its output breaks its framing. Refusal 10's variant, with its closed `Unanswered` cause, lands here with these producers. `ConfigListing` types its scope column as the closed `ListedScope { System, Global, Local, Worktree, Command }`, any other `Malformed(UnknownScope)` (Q115, DD23).
  - **Decision 0164** (Q118). Replace `worktree_config_enabled(list, with_scope)` with the one predicate on parsed entries of one listing and a separate scope check. Preserve the guard, content-filter preflight and promotion checks. Implement the build's independent `--no-includes` reading before its existing `--includes` reading (DD12, DD23). Either enabled result immediately refuses at the canonical host common `config`. Reuse the same decision at arm in 3.4.
  - **Whole answers** (Q90): `launch_question` reads standard output through a reader of its own up to `GIT_ANSWER_BOUND = 64 MiB`, ending the tree and returning `OverBound` past it, and `ReadFailed` on a read error. Standard error drains to its end on a thread, keeping its first line. `drain_bounded` is not used and stays the box command's.
  - **The launch** spawns through `brokkr_protocol::process::Launched`, polls to the deadline, and ends the tree through `Launched::end()`, which now returns `Result<ExitStatus, Unsettled>`. The harness probe (`brokkr-drivers/src/probe/observe.rs`) takes `.code()` from it, and the protocol's own `Launched` test is updated (Q87).
  - **The seam** is the closure `ask_with(launch)` with `Limits { deadline, answer_bound }`. One test pins `GIT_QUESTION_DEADLINE = 120 s` and `GIT_ANSWER_BOUND = 64 MiB`.
  - Move pin discovery, the two data questions, the read-only guard's scoped listing and both build file readings onto `ask_with`. A build read failure gives `GitArmRefusal::ConfigUnanswered { path, listing, cause }`. Keep the 120-second deadline for each.
  - Map `nested.rs` question failures and malformed stage records at arm to refusal 10. At close construct `GitPinError::CloseQuestion` with the canonical region top, `DataQuestion`, `Unanswered` and display line if present. Add DD11’s `QuestionEvidence` and `TreeEvidence::CloseQuestion` with the first runtime match here. Test the exact typed variants and both CC10 close encodings (Q154). With 2.1's snapshot conversion in place, remove `GitPinError::Refused`. Migrate all affected matches and tests in hands, runtime and CLI, including `pin_error_evidence`'s existing exhaustive match, in this group. Check for remaining constructors and pattern uses before clippy (Q139).
  - **Tests:**
    - each `Ran` through `ask_with`: a short deadline, a FIFO `.gitignore` reaching `Deadline` with its tree reaped, a missing program giving `NotStarted`, a killed Git giving `Signal`, a launch whose read fails giving `ReadFailed`, and an answer over a short bound giving `OverBound`;
    - an exit-0 answer with a `blob:` origin, and an unparsable version, as refusal 10 with their `AnswerShape`;
    - a directory answer whose path holds a newline, read whole (item 64);
    - an alternate C-quoted by Git, decoded (item 65);
    - `git var`'s exit 1 read as no value;
    - a canned `ConfigListing` with a scope Git does not print, as refusal 10 with `Malformed(UnknownScope)` (Q115);
    - exact parsed rows in each DD7 framing for bare, empty, multiline and adjacent values. A truncated entry or prefix refuses typed. Collapsing bare into empty fails both parsing and decision tests (Q123),
    - the own true then included false and bare variant refuse even without a worktree row. Include-only enable still refuses on the operated supplementary path. An explicit empty own value with included false proceeds. Drop the own check to show the masked case fails (Q118),
    - `is_git_bool_enabled` by a table: `false`, `no`, `off`, `0` and the empty value disabled, and a bare key, `true`, `yes`, `1`, `2` and an unknown word enabled, each of decision 0164's four callers through its parsed listing, where the mutation reads an unknown word as disabled (DD23).

  Serves: CC5, CC6, CC2, CC10, BX2.
- [ ] 2.4 Add `crates/brokkr-hands/src/hands/git/tests/git_behaviour.rs`. Run the DD15 independent controls with each fixture environment and record the host and Git version. Share one test-only observer in the corpus with the DD7 wire readers. Return a closed, exhaustively matched `Observation`. Validate the expected typed sequence directly for named cases. Only 7.5 needs a `ControlSnapshot` for arbitrary comparisons.
  - It asserts every behaviour MS2 lists, the design's additions included:
    - command scope order `count`, `params`, `dashc` with inert values. Independently assert exact engine argv, environment and the effect of final `-c core.fsmonitor=false` over both encodings and included values. Use plain Git without the engine hooks override for selection; separately check the fixed hooks base with an absent and a present inert child, and the earlier changed origin when a later row is constant (DD8, DD15, item 57);
    - the module `config` rewrite, and its exit 128 where the file is unwritable (item 58);
    - the first relative worktree's `extensions.relativeWorktrees` (item 59);
    - an unreadable global file, and an include loop (item 60);
    - supply item 61's `GIT_DIR` directly for both the main and linked forms; require refusal 7 at the variable and verify that unsetting it removes that refusal (MS2);
    - items 62 to 68: a module's `core.worktree` route through a symlink and its base; each question's framing; the C-quoted alternate; the command-scope key's form and order; `git gc` exiting 0 over a stale worktree it cannot prune; and the reported route moved by its symlink alone;
    - items 79 to 83: a template's symlink copied as written and resolved from each copy, a `config` link written through, its `commondir`, alternates, `modules/` and `worktrees/` carried into each new repository, and what Git neither copies nor reads from it: a dot-named entry, a special file and a root `gitdir` (Q114);
    - items 84 to 86: Git takes `extensions.worktreeConfig` from a repository's own `config` alone, at format 0 or 1 and as a bare key, and not from an include, the global scope or the command scope; under it, `config.worktree` and a linked worktree's `worktrees/<id>/config.worktree` are read at the scope `worktree`, and `core.worktree` there moves the toplevel; a listing gives five scopes; a submodule's sparse checkout, its updates, its deinit and its undoing, with the two histories below; and `git clone --sparse` reading a template's `config.worktree` (Q115 to Q117, DD23).
    - items 87–90. Capture raw output with scope and origin, scope alone and no prefixes. Show the absent and present worktree row. Assert the exact parent and sibling after each prune, the copy versus retained-store control from 1.2 and bytes and inode after each update in both sparse histories.
    - items 91–93. Use `git -C` to check directory, file-link and lost-start outcomes. Pin file-only and scoped template framing and the copied sample set against an unset control. Check all six administration additions and verify unchanged registration, parent and child sets and initial sibling state (Q142, Q146, Q147).
    - items 94–99. Assert both hooks queries, inactive raw entries, command origins or empty failure output from each independent control, module include base and activation in both forms, the two discovery outcomes and the invalid index exit (MS2). Capture first lines only for comparison with the evidence. The script ancestry and syscall observations belong to the Linux trace in 7.4.
    - DD27 scenario 1: independently ask the nested route, file, object and data questions with the regular three-byte `bad` index and exact ceiling and pins. Require the four directory answers and the two config listings and object answer, and separately require exit 128, empty stdout and the first diagnostic naming the nested index for each data question. Keep the separate unknown-extension fixture.
    - CC5’s initialized module: reuse 1.1’s initialized fixture on a separate control. Run its pinned `IndexStage` independently with only the module’s regular index invalid and capture exit 128, empty stdout and the first diagnostic naming the module’s resolved index. Keep this control separate from the operated case and DD27’s nested clone.
    - DD27 scenario 2: for bare and explicit-empty file includes, compare the inactive raw suffixes, parsed variants and all successful queries. Switch only the condition and compare the no-includes success, `GitDir` failure with empty stdout and both lists failing after partial output. Preserve the first diagnostic and reject a partial failed listing.
  - A Git older than 2.42 skips only the `git var` assertion, saying so with the version.
  - A behaviour that differs fails the test, naming the behaviour and the version, and the class is amended, never the test.
  - Check: the module is green on this host, and the Git version printed is recorded in `evidence.md`.

  Serves: MS2, CC2, CC5, CC6.
- [ ] 2.5 Commit group 2.
  - Check: `cargo fmt --all -- --check`, and `cargo clippy -p brokkr-hands --all-targets --all-features --locked -- -D warnings`.
  - After `Launched::end` changes, regenerate `quality/public-api/brokkr-protocol.txt` with the pinned tools, or name that file as pending under 11.4 (Q140).
  - Serves: CC12, CC10, CL2, CC5, CC6, MS2, MS7.

## 3. Records, data, budgets, the walk and the close (checks: `cargo test -p brokkr-hands --lib -- hands::git` green; the git-new-workdir and `repo` commits close clean through the pins; mutations recorded)

- [ ] 3.1 Records by type (DD3).
  - `Record` is `Present`, `Identified { dev, ino }`, `Regular { digest, executable }`, `Symlink { link }`, `Special { format, rdev }`, `Absent` or `Unreadable`.
  - Replace `TargetEntry` with DD3's shared observation per canonical entry. Retain each ordered route use, its terminal record, and the walk root and scope that required it. Merge presence and identity at the stronger observation while keeping both uses. Project comparison keys and owners from uses. Record a symlink's required destination independently.
  - `Unreadable` is made only by the configuration-location recorder (3.4). Inside a git directory, `EACCES` stays a typed I/O refusal.
  - Test: an equal rewrite through a symlinked `config` compares equal, and a changed byte refuses, naming the target's canonical path (CC8 scenario "An included file rewritten with the bytes it had").

  Serves: CC1, CC8.
- [ ] 3.2 Add `direction/data.rs` (DD4).
  - `classify(scope, name, kind) -> Classified` is pure and exhaustive. `FileKind` is `Dir`, `File`, `Symlink` or `Special`, and `Classified` is `Data`, `DataLink`, `Record` or `Descend(Scope)`.
  - `DataLink(Objects)` also records the target's `info/alternates` (Q55).
  - `Scope` is `Admin`, `Info`, `Lfs`, `Modules`, `Worktrees`, `Store`, `Whole` and `Template` (Q85, Q114). `Admin` is the root of every git or common directory, module git directory and administration directory; `Whole` is a hooks directory and every other subdirectory of walked content but a template's; `Template` is a template directory and every directory in it, where a symlink is `Record`, its link alone, never followed (Q114); `Store` a real `objects`, recording only its `info/alternates`. `Plain` goes, and so do `child_scope`'s `_ => Plain` and `is_volatile_name(is_dir, is_file)`.
  - A table test holds CC7's data list against `DataName` in both directions, and the module's doc comment states that table once. The restatement in `direction.rs:1-41` goes.
  - Tests:
    - assert `classify(Admin, "objects", Dir) == Descend(Scope::Store)`. Pin the exact records within a real store with loose objects and a pack, for present and absent `info/alternates`. Mutating to `Whole` or skipping the descent must fail (Q138).
    - check `Descend(Scope::Lfs)` for a real parent and exact classifications for each real data child, equivalent link names and an extra file. Keep the parent record and direct child kinds for 3.6. Skipping the entire parent fails the extra-file case (Q143).
    - a symlinked `objects`, `refs`, `logs`, `rr-cache` and `lfs/objects` each record their link and their target's identity, unwalked. The mutation that walks a `DataLink` target fails it;
    - DD27 scenario 4 classifies the exact IPC name by no-follow kind. Only the Admin socket is `Data`, and the link is `DataLink`. FIFO and regular file record, and a real directory descends in `Whole`. Check sockets of the same name under hooks and templates as content. Use a short socket path and close the listener before removing its entry.
    - `classify(Admin, "index", File)` is `Data(Index)` and `classify(Template, "index", File)` is `Record`, so a template walked whole records an `index` its git directory would skip (Q85). `classify(Template, "hooks", Symlink)` is `Record`, never `Descend`, where the mutation that descends makes the template store layout meet refusal 11 before refusal 8 (Q114).

  Serves: CC7.
- [ ] 3.3 Add `direction/budget.rs` (DD5).
  - `BudgetOwner` is `GitDir`, `HooksOrTemplate`, `Repository` or `SharedConfig`. One `owner_of` assigns each charge. Bill known owners immediately. Reserve pending records and listings under DD5’s combined bound until DD9’s readers stabilize, then settle once per owner, records before ordered listings. Keep the per-file limit and every final per-owner limit (Q141).
  - A symlinked data name costs one entry and no bytes. An alternates file behind a symlinked `objects` is charged to the git directory holding the link.
  - The `outer_budgets` stack and its `None` arm go.
  - Tests:
    - 24 submodules arm;
    - a flood in one module refuses `DirectionManifestTooLarge` naming a path in it;
    - an include flood refuses against `SharedConfig`, or the repository's own budget;
    - test CC9’s owner priority, distinct bases, no second byte charge, exact limit and first crossing key. Assert a single-owner loop cannot reserve beyond its cap. A provisional refusal or treating the combined bound as the final budget must fail (Q141).
    - a 1 TiB sparse file refuses `DirectionEntryTooLarge` before a byte is read;
    - 2,048 empty directories made after arm close clean.

  Serves: CC9.
- [ ] 3.4 Add `hands/git/config_record.rs` (DD9).
  - **Locations:** Use DD3's terminal observation for this location decision. Distinguish regular, absent, directory, FIFO, socket, character device and unreadable without a second path observation. List only regular files. Preserve DD9's `Unreadable` on `EACCES` and keep other errors typed.
  - **Global and system locations** are computed from `ObservedEnv` by D5's rules: an empty or unset `HOME`, `XDG_CONFIG_HOME` alone, an empty `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM`, and a set `GIT_CONFIG_SYSTEM` whatever `GIT_CONFIG_NOSYSTEM` holds.
  - **Discovery:** start from `ConfigListing`'s files, and from each held module git directory's own `config` and `config.worktree` and each template directory's (Q110). Then call `ConfigFile` on each listable file by its canonical path, a held module's or a template's from the operated repository's entry directory.
    - **`Readers`** (DD9, Q126). Hold sets of region toplevels and later readers (`Shared`, `HeldModule`, `Template`). Cache each pair's listing and edges. Propagate newly added readers to all previously visited descendants until no set grows. Only `Shared` activates template selection. Keep the own-file role separate.
    - Nonempty file-origin includes of any condition resolve through `NextStepFile::Include` from the spelled path of the including file (Q65). For DD27 scenario 2 retain the setting file and the exact `BareInclude` or `EmptyInclude` candidate. Assert that there is no edge or destination for either value. Bind omission of the candidate and conflation of the encodings separately.
    - `core.hooksPath` values give hooks directories: absolute, `~/` with `HOME`, or relative beneath each region's canonical toplevel where the later set is empty, each with its `Route` from that `SpelledPath`, and each repository's default hooks directory the `Route` of `<common directory>/hooks` (Q104, Q111).
    - The shared scopes' `init.templateDir` gives template directories, each with its `Route` from its absolute or `~/` spelling (Q104).
    - **A template's content** (DD9, Q114): the walk records it in `Scope::Template`, and `decide_template(root, records)`, pure, gives refusal 8's template form: the first, by canonical path, of a `Symlink` record beneath the root, or a record of any kind at `commondir`, `objects/info/alternates`, `modules` or `worktrees` beneath it. `TemplateEntry` is `Symlink`, `Commondir`, `Alternates`, `Modules` or `Worktrees`, carried in refusal 8's variant. A root `gitdir` is none of them.
    - Refusal 8's forms are parsed from the raw values: an include in another form, an empty hooks path, `~user/`, `%(prefix)/`, a relative template directory, and `:(optional)` on the hooks path or the template directory. Match `Bare` and `Explicit` at the template key. A bare key and an explicit empty value both arm without contributing a route. Retain all other configured paths (Q76, Q146). A literal `:(optional)` include is held as written. Also refused: a relative hooks path whose later set is nonempty, and in a template's own file, a relative include and any `core.worktree` (Q110). Refusal 8's variant lands here.
    - Preserve unsupported raw forms until step 4. Never invent a base for a command-scope relative include. Exercise DD8 origin matching in both encodings and assert no relative route was built. A file reached by an absolute or home-relative command include retains its own base. Retain an inactive empty hooks value for refusal at its canonical file (Q151, Q156).
    - A command-scope key's variable is found by position, each pair checked against `canonical_key` of its `GIT_CONFIG_KEY_<n>`, a mismatch `Malformed(UnmatchedCommandKey)` (Q91).
    - Each repository with a region whose own `config` sets `core.worktree` gets that value's `Route` from its git directory, through `NextStepFile::Worktree`, under the repository's budget (Q84). A held module's gives none (Q110).
  - **Loops:** the visited set is `(CanonicalPath file, CanonicalPath kernel-resolved base)`, and each new pair reserves one entry before listing. Propagation and cache hits cost no extra listing. Apply 3.3’s owner rule after convergence (Q141).
  - **Tests**, each with its mutation recorded:
    - the literal `HOME` fixture of 2.2 also records its exact global path with `~` preserved (Q128),
    - shared and held paths converge on `a.cfg` which includes `b.cfg` with an absolute `init.templateDir`. Force both arrival orders, including the late shared reader. Assert exact readers, a single listing per pair, the template route and a refusal on change. Remove propagation to visited children and separately replace union with overwrite (Q126).
    - repeat both orders with CC9’s 508 and 509 other shared entries and 511 held. Pin the two unique file records, byte sum, exact listing counts and debits, no charge to the held budget for these pairs, successful totals and overflow at canonical `z/b.cfg`. Mutate to charge the first reader, then to charge on every arrival (Q141).
    - every location type of Q64, where the mutation lists every location;
    - `/dev/null` global and system: assert each observation directly at the configuration-recording layer, with `CharDevice` at the canonical `/dev/null` and no file listing for the device. Run the compiling omission mutation here and observe both record assertions fail. Task 4.2 owns the global refusal 9 integration control once the report check exists (Q99);
    - mode-000 `~/.gitconfig` and an unsearchable `~/.config/git`: the record `Unreadable` at exactly `/h/.gitconfig` and `/h/.config/git` (Q107), and the close refusing their removal and their being made readable, where the mutation records `Unreadable` as `Absent`, failing the record assertion and closing the removal clean (Q77);
    - the inactive include loop: `ask_with`'s counting wrapper shows one listing of `.git/a.cfg` for the base `.git`, and the arm arms, where the mutation keys pairs on spelled text and meets refusal 11; the test's own timeout guards only a hang (Q78);
    - `GIT_CONFIG_KEY_0=core.hooksPath` with the prefix, naming `GIT_CONFIG_KEY_0`, and a mixed-case `GIT_CONFIG_PARAMETERS`, naming it (Q91);
    - both item 92 entries. Assert distinct raw value variants, retained configuration file and no configured directory for either. A mutation that treats a bare template key as an unsupported path must fail (Q146).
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
    - **Step 2** (Q118, Q119). Call the operated check unconditionally in `GitPins::arm_direction` after resolving the pin and before any region traversal. Evaluate own `ConfigFile` without includes, supplementary `Decision0164(IncludingFile)`, then `ConfigList` for worktree scope. Stop on the first enabled or unanswered result. Reuse both route answers for the manifest. Test the masked enable with a competing step 4 refusal, asserting no nested question. Check that the ordinary success lists the own file once per pair.
    - **Step 4** (Q115, Q116, DD23). Apply pure `decide_worktree_config(record)` to each other repository. Use a region’s own common `config` and `ConfigListing`, or a held module’s own `config`. Return `WorktreeConfigEnabled` for the enabling file or the first `Worktree` origin in canonical path order. Test the sparse submodule, its deinitialized form and a nested clone. Check the exact file for each. Restricting the check to the operated repository must let all three arm. Omitting held modules must let the deinitialized one arm. A nested clone with the extension set only in an include arms, which checking every included file would prevent. A canned `Worktree` row through `ask_with` must refuse at its origin, which dropping the scope check would miss.
    - the template whose `config.worktree` includes an absolute tracked file, with no extension in its `config`: the file is recorded, and a seat's change to it refuses at close, where the mutation lists a template's `config.worktree` only under the extension and the close is clean. The separate `git clone --sparse` control requires copied data and a `worktree` row with the included file’s expected origin and inert value. Compare the selected location and value independently of the typed close refusal (DD15, DD23).

  Serves: CL2, CC1, CC6, CC2, CL1.
- [ ] 3.5 Add `direction/walk.rs` and `hands/git/index.rs`, the region walk and the two data questions (DD13, DD14).
  - **`nested.rs` becomes `index.rs`.** It owns the no-follow index precondition and the ordered data pair, including the ignored listing without `--no-empty-directory`. It consumes the single `IndexStage` parser in `answers.rs`, which also derives the `160000` gitlink keys. Runtime preflight consumes that same parser directly (2.3, 5.3, DD7, DD14). The link-following `read_small_file` and `entry_io` go.
  - **Each region** holds its index to a regular file or absent, asks its two questions, and walks through `snapshot.rs:459`'s `walk_workspace` with a skip closure from that region's answers. It follows no symlink. A `.git` entry opens the nested region.
  - Implement CL5’s single module-root decision at the `Modules` descent using DD13’s no-follow `HEAD` observation. Keep prefixes under the enclosing budget and start `Admin` at the root independently of `config` kind. Carry over the metadata error test. Keep the transitional box caller compiling until 6.1 (Q152).
  - **Refusals 2, 3 and 6** are observed during the walk and decided after it. Their variants land here, with this producer (Q97).
  - **The scope** is a `BTreeSet<CanonicalPath>` that counts against no budget.
  - Reuse 2.1's typed snapshot conversion. Add `GitPinError::NonRegularIndex { path }` with this producer for both observations, projected as refusal 10 at arm (Q149). Use the same no-follow inspection at arm and close. A real I/O error keeps its cause (Q125).
  - **Tests:**
    - for a FIFO index present at arm and separately one made after arm, assert the typed precondition, canonical index and zero calls to each data question during the failing phase under an outer timeout. Removing the inspection fails the count or outcome (Q125).
    - the invalid regular index and a FIFO `.gitignore` at the operated toplevel in separate post-arm spans. Assert CC5's exact failures, ordered calls and reaped tree on timeout. For DD27 scenario 1 use the nested three-byte index and 2.4's independent diagnostics. At arm require refusal 10 at the nested top for `IndexStage`. For the changed close require exactly the operated `IndexStage`, operated `Ignored`, nested `IndexStage` prefix and the exact `CloseQuestion` at the nested top with `Failed(Code(128))`. No later region call follows. Bind continuing after failure and accepting empty stdout as a listing to separate assertions (Q154).
    - repeat CC5’s invalid regular-index close in 1.1’s initialized module. Arm with both indexes valid and change only the module’s resolved index. Require the exact close prefix of operated `IndexStage` and `Ignored` successes followed by module `IndexStage` with `Failed(Code(128))` at the canonical module toplevel and 2.4’s first diagnostic. Assert no module `Ignored` or later question. Changing the reported region or continuing the data pair must fail.
    - a submodule's own ignored `build/` is not entered;
    - an empty ignored `build/` is not entered;
    - a global-excludes-only `.venv` is walked;
    - a tracked symlink to a walked directory is not followed;
    - `git add -f` of a nested repository under ignored `target/` is entered at close.

  Serves: CL5, CC2, CC5, CC10, CC12.
- [ ] 3.6 The arm's record and `direction/close.rs`, the close (DD6).
  - `Observer` is built once by the manifest's one constructor (D17). It walks every git and common directory in scope through `classify` and `owner_of`, a directory beneath a skipped subtree included. It records every route via `resolve`, every hooks and template directory, every configuration location, and the walk's scope.
  - Records live in a `BTreeMap<CompareKey, Record>`, where `CompareKey` is `(Phase, RepositoryOrder, RecordClass, CanonicalPath)`.
  - `compare_without_git` returns the zero-sized `ComparedClean`. Steps 1 to 4 run without Git. The index hold and the two data questions take `&ComparedClean`, and steps 5 to 7 come after.
  - Compare existing keys before scanning additions. Retain listing charges without relisting. Charge additions once in canonical order, stop on a budget error, otherwise report the least disallowed path after allowances. Never decide on a partial set (DD6, Q147, Q148).
  - Ordinary work:
    - a gitlink OID change at an unchanged entry, where `verify_gitlinks` keeps keys only;
    - accept only CC7’s first real LFS parent. Judge each child and all independent routes separately (Q143).
    - a new back-pointing administration directory, with a relative `gitdir` from the administration directory (`AdminGitdir`);
    - a prunable administration entry's removal and disappearance of its real parent only under CC8. Cache arm facts for prune eligibility. Compare the `gitdir` bytes alone for an existing entry (Q121, Q135).
  - Tests, through `GitPins::arm_direction`/`verify_entry` in `git/tests/routes.rs`:
    - every CC4 scenario, with its order: a component before a resolution, a change before an addition, a repository's `config` before the shared one, and the scope symlink beside a FIFO `.gitignore` refused with no Git run;
    - for BX5's Q47 nested hidden store, use 1.1's fixture and assert the exact recorded link and its resolved host target identity against independently read metadata. A compiling mutation that omits the nested link or its target identity must fail the record assertion. Pair this host test with the successful box build in 6.4 (CC1, BX5, MS6);
    - test the first LFS add and the existing synthetic large object case. Verify a clean close, a recorded parent on the next arm, exact refusals for an empty parent, extra file and links, and independent route precedence. Drop just the parent allowance and separately omit the extra record (Q143).
    - for all six item 93 additions assert the exact CC4 parent or child path, no Git launches at close, and CC8’s external worktree and unregistered controls. A mutation suppressing new parents must fail (Q147).
    - extend `direction_manifest_refuses_an_entry_count_over_its_cap` with CC9’s 510-charge fixture and 520 reverse-created names. Verify the independent starting count, limit 512 and canonical `entry-001`. With an earlier config change assert `DirectionChanged` at config. Run neither data question in either case. Returning the first addition before completing accounting or charging additions before checking config must fail (Q148).
    - compare CC4’s external case against 1.3. Record the new revision and exact arm and close results, including `DirectionChanged` at canonical `F/repo/mods` after the re-point. Omitting only that component must fail the path assertion even if a resolution check still refuses (Q150). Retain the separate inert gitfile edit control naming `lib/.git` on both revisions.
    - a module's `core.worktree` route with only `w` re-pointed, refused naming `w` (Q84);
    - a hooks directory's route with only `.hk` or `.hk2` re-pointed, refused naming that link in step 1, and a template directory's with only `tl` re-pointed, refused naming `tl` in step 2 (Q104);
    - a linked worktree's default hooks route with only `.hk3` re-pointed, refused naming `.hk3` in step 1 (Q111);
    - for deinitialized `lib` and both held `vendor/lib` configuration spellings write the inert setting in `tools/x.cfg` and create a 0644 `post-checkout` separately in the existing absolute hooks directory. Check both writes, exact bytes and canonical paths. On the independent activation controls verify retained store identity, module top, own and included origin and value, hooks base and the selected child. Verify that the config link survives in the linked form. The edit refuses in step 1 and the addition in step 3. Add a shared edit beside the creation and separately beside an edit of an existing hook. Assert CC4’s opposite first paths and no Git calls. Moving all additions into step 1 must fail. Keep the template’s absolute include edit as a separate step 2 test (Q110, Q131, Q155).
    - exercise CL5’s two retained `vendor/lib` fixtures. Assert exact roots, reader sets, CC9 owners, listings by canonical file and actual base, no repository discovery, scoped listing or data queries for the held root, unchanged close and all four independent change paths. Restore the regular-pair test in a compiling mutation and separately derive the include from the target’s directory. Each must fail the linked case (Q152).
    - the `commondir` route re-pointed outside the checkout. For `w`, `.hk`, `.hk2`, `.hk3` and `tl` pair each exact refusal with the independent 2.4 selection and child or copy facts.
    - Q83’s ignored nested git directory and common mirror. Require successful arm, exact inert `fixture.observation` edit and `DirectionChanged` at the canonical edited `config`. On a separate control from the module top compare the git, common and worktree directories and the row's scope, raw origin, resolved location and value.
    - DD27 scenario 4: a new Admin IPC socket and its removal close clean. FIFO, file, link and directory additions refuse at the canonical entry and each closes clean when present unchanged at arm. Refuse socket-to-recorded and recorded-to-socket replacements at that entry. Assert no opening of the FIFO and include hooks and template scopes. Bind removing the socket allowance and conflating special kinds separately.
    - CC7's git-new-workdir and both `repo` commits closing clean;
    - CC8's ordinary work: a worktree added outside, a relative worktree first add refused naming `.git/config` and the later add clean, `git gc`'s prune with the administration directory gone on the host (Q75), a submodule commit moving, and `--init --recursive` over initialized submodules.
    - test the sole stale entry, an empty parent and a live sibling. Assert host presence for the sibling and its parent. Losing the parent with a live, locked or unrelated entry refuses naming the parent. Replacing it by a link refuses too. A changed `gitdir` refuses at the file while disappearance of the external target alone closes clean (Q121, Q135).

  Serves: CC1, CC4, CC5, CC7, CC8, CC9, CL5, CL6, BX5, MS6.
- [ ] 3.7 Remove `direction/observe.rs`'s replaced code: `TargetEntry`, the race-only arms, `end_git_dir`'s `None`, the second `Observer` constructions (`direction.rs:99`, `:117`, `:150`) and `observe_gitfile_target`.
  - Check: `cargo test -p brokkr-hands --lib -- hands::git hands::snapshot` green, and `bash quality/ratchet.sh files` holds.
  - Serves: CC12.
- [ ] 3.8 Commit group 3.
  - Check: `cargo fmt --all -- --check`, and clippy for `brokkr-hands`.
  - Serves: CC1, CC2, CC4, CC7, CC8, CC9.

## 4. Refusals and the arm's check against Git (checks: `cargo test -p brokkr-hands --lib -- hands::git::refusal hands::git::tests::refusals` green; every refusal's pins test matches its variant and typed location)

- [ ] 4.1 Complete `hands/git/refusal.rs` (DD10). Its first variants landed with their producers in groups 2 and 3 (Q97).
  - Complete `ArmRefusal` for 1 to 10. Introduce the remaining variants with their deciding production consumer in 4.2. Match typed path-bearing variants except 7's direction or location variable and 8's command origin. Distinguish the question failure from the shared `GitPinError::NonRegularIndex` in 3.5. Both are refusal 10 at arm (DD10, Q124, Q125, Q149).
  - Test these concrete variants directly. The projection for journal evidence and its public kinds arrive with their first production call in 5.2 (Q137).
  - Refusal 11 keeps its three variants.
  - Every `Display` keeps the operator's text, and tests pin each module's text once (ruling 8).

  Serves: CC10, CC2, CC9.
- [ ] 4.2 Check Git's report. Ask for the git, common and worktree directories, `HooksPath`, `ConfigList` and `CountObjects` for each region, reusing discovery and step 2 answers. Ask `WorktreeList` once for the operated repository. Ask `Version` once and `VarGlobal` once from 2.42 on, recording the documented fallback on older hosts (Q136).
  - The answers parse into a typed `GitReport`.
  - `decide_reported(&Destinations, &GitReport)` subtracts `(CanonicalPath, DestinationKind)` pairs and chooses the least remaining path for refusal 9. Install the shared `expected_checkout` discovery, including the first `.git` or nearer bare-ancestor decision, here so 4.3 can exercise it before runtime installs the typed `SpanPin` in 5.1.
  - Refusal 5 (Q100):
    - `WorktreeList` is asked of the operated repository alone, and refuses the worktrees it names inside the checkout;
    - only where the operated repository is a linked worktree: a main entry that is the common directory and not `bare`, and a common `config` whose listing origin sets `core.worktree`;
    - each in-scope administration directory's `gitdir`, wherever the directory lies, resolving its target at arm only (Q135).

    Refusal 4 comes from the nested repository's toplevel answer.
  - Positive tests (Q100): a plain nested clone, a submodule whose module `config` sets `core.worktree = ../../../lib`, and a submodule operated from its own worktree each arm, with `WorktreeList` asked once, of the operated repository. Count one call there, zero at every nested region and zero at close. A per-region mutation must fail this count (Q136).
  - Order (DD10), as the close-check delta states it (Q81, Q105, Q108): 7 first, of several variables the first by name; then refusal 3 at the operated directory or an ancestor nearer than any `.git` entry, met by the shared `expected_checkout` walk, and 0164’s unconditional check in 3.4, with an unanswered prerequisite stopping immediately; then 10 and 11 as met; then 1, 2, 3, 6, 4, 5 and 8, kind by kind and by canonical path within a kind, refusal 8's command-scope variables after its files and template entries (Q114); then 9. The combined test is 2.2's. A test pins step 4's key: a bare shape at `a` beside a `.GIT` at `z` refuses with refusal 2, naming `z/.GIT`, and two bare shapes name the first by canonical path (Q108). Step 4 ends with decision 0164's `WorktreeConfigEnabled` for every repository but the operated one (Q115): a test pins that a nested clone enabling the extension beside a template holding a symlink refuses with refusal 8, naming the link, and beside an operated primary `commondir` with `PrimaryCommonDir`.
  - Test refusal 9 through the pure decision. Keep Git’s complete typed report from the include-layout arm intact and remove only the included file’s pair from the arm manifest destinations. Assert the exact refusal 9 variant and the canonical included-file path. Restore the pair and require success with the same report. A compiling mutation that skips the comparison must fail the refusal assertion. Exercise no resolver or engine seam for this case (Q52, CC6, MS6).
  - In DD27 scenario 3 let the least miss be a config file and then an alternate. Check both input orders, restoring the first pair and then both, a mismatched kind at the minimum path and equal missing paths. A kind-first decision must fail.
  - On Git 2.42 or newer, run the global `/dev/null` arm through the completed report check. Assert that `VarGlobal` names the device and the arm succeeds. Repeat 3.4’s record-omission mutation and require refusal 9 naming canonical `/dev/null`. Record that integration result here. On older Git record the version and the unavailable `VarGlobal` observation. The direct system and global assertions remain in 3.4 (Q99).

  Serves: CC6, CC2, CL4, MS6.
- [ ] 4.3 Add `git/tests/refusals.rs`: one pins test per refusal layout of 1.1.
  - It covers refusals 1 to 8, 10 and 11:
    - refusal 7's six variables including empty `GIT_DIR`, and its newline form (Q89);
    - refusal 8's include form with `%(prefix)/` on an include that applies and `~<no such user>/` in an inactive include, its `core.hooksPath` form with `%(prefix)/` (Q108), its relative-template, inactive empty-hooks and three `:(optional)` forms, its command-scope form with the key in another case (Q91), and its forms read by a repository with no region: a relative hooks path in the global configuration beside the deinit'ed submodule, in that module's own `config` and in a template's, and a template's relative include and `core.worktree`, each naming the file that sets it (Q110), and its template-content forms, each naming the entry: a relative `hooks` link, a symlinked hook file, an `objects` link refused before any budget, a `commondir`, alternates, `modules/lib` and `worktrees/x` (Q114);
    - refusal 3 in its operated form: an operated bare repository and a subdirectory of one, naming the bare repository, and a bare shape between an operated subdirectory and its `.git` ancestor, naming it, while one beyond the `.git` entry arms (Q105);
    - refusal 10's unlistable nested repository, its directory, socket and FIFO where Git reads configuration, an active include loop, its not-started program, an answer that exits 0 but does not parse, or is read short (Q88, Q90), and an include or `core.hooksPath` of `~<no such user>/`, or an include of `~/` under an unset `HOME`, where Git reads it (Q108);
    - CC2’s effective and inactive pairs. Count actual queries and compare with the independent plain Git results from 2.4. At step 2 the active relative command include gives refusal 10 at `GitDir`. At step 3 the effective empty hooks setting gives 10 at `HooksPath`. Assert `Failed(Code(128))` and canonical toplevel. At step 4 match `UnsupportedRoute` (8) with `RelativeCommandInclude` at each inactive command variable or `EmptyHooksPath` at the inactive hooks file. A premature refusal 8, use of a hook filename for the directory or a guessed include base must each fail (Q151, Q156).
    - DD27 scenario 2's four file-origin cases. For the inactive pair require `UnsupportedRoute` at the canonical setting file with `BareInclude` and `EmptyInclude`. On activation require refusal 10 at `GitDir` and canonical toplevel, `Failed(Code(128))` and the independent first diagnostic. Assert no later queries; bind preference of the raw candidate over the failed query.
    - the in-tree operator fixture from 1.2 in both gitfile and `commondir` forms. Assert refusal 6 at the link and no close. Record this comparison separately from 3.6’s changed path (Q150).
    - ruling 1's three forms;
    - the Q54 layouts that arm;
    - decision 0164's `WorktreeConfigEnabled` in a repository other than the operated one: the sparse submodule, its deinit'ed form and the plain nested clone, each naming its canonical `config` (Q115, Q116).
    - the operated masked enable and bare variant refuse in step 2 (Q118–Q119), and a FIFO index gives refusal 10 with `NonRegularIndex` before any data question (Q125).
  - Each asserts the exact variant and the canonical path made by `CanonicalPath::of` or the exact typed variable for 7 and command-scope 8, and records the mutation that removes the refusal.
  - Fix `pins_public_entry_points_cover_bare_expected_dirs_and_commondir_refusals` (`git/tests.rs:2233`) to expect the canonical path. Its macOS run is pending CI.

  Serves: CC2, CC10, MS6, CL4.
- [ ] 4.4 Commit group 4.
  - Check formatting and clippy for `brokkr-hands`. Its public surface changes again in 5.2. Use 6.6 and 11.4 for the final snapshot (Q140).
  - Serves: CC2, CC6, CC10.

## 5. The engine: a refused arm launches nothing, by type (checks: `cargo test -p brokkr-runtime --lib -- engine` green; `dispatch.rs`, `sequence.rs` and `worktree.rs` within 800 code lines)

- [ ] 5.1 `SpanPin` (DD11).
  - Drop `Default`, and make it `Pinned(Box<PinnedCheckout>) | Unchecked(NoRepository) | Refused(RefusedArm)`.
  - `NoRepository` is `DirectoryAbsent` or `NoRepositoryInAncestors`, decided without Git by 4.2's shared `expected_checkout` walk. Preserve refusal 3 for a nearer bare shape and typed resolution errors. Keep scripted test reads and ordinary non-span reads on their established paths.
  - The effect and step slots each become `Option<SpanPin>`. Keep the effect's observation across a step. Clear the step on end or abandon. A present unchecked step is still selected, and a refused slot supplies its own typed cause.
  - `Refused(None)`, `ArmCheckoutError::{Spawn, Refused}` and the `NotFound` → `Spawn` mapping in `resolve_pinned` (`worktree.rs:211-222`) go.
  - `TreeReads::Git` already carries the `GitEnvironment` the engine captures at its edge (2.2), so refusal 7 is judged on the inherited environment (Q72).

  Serves: CC3, CC2.
- [ ] 5.2 The arm token and the park.
  - `begin_effect_span` and `begin_step_span` install their slot before gate or container reads and issue one private zero-sized `ArmedSpan<T>` only on success. Use `Dispatch` and `StepAt` as its role parameter. The marker is neither `Copy` nor `Clone`. Take the typed refusal out for the one failing exit.
  - Replace the dispatch flags tuple with the launch parameter object holding gate, protection, guard and the effect permit. Carry it through admission and patch preparation. Preserve the setup failure without issuing a new permit. `provisioned_body` and the step dispatch consume their own marker by value. Step dispatch consumes it once across single, panel and dialect bodies.
  - Two park paths (Q93):
    - before the attempt's start is journaled, as dispatch arms an effect's span: `park_refused_arm` in `heads.rs` parks by `Park::ruled`, with the refusal's typed evidence;
    - after start, share `settle_refused_arm` for sequence steps and verify after snapshot. Append a single `EffectIndeterminate` through `append_gate_defect`, marked `GATE-CHANGED-TREE` with the second refusal's evidence. End the step or return from `run_with_snapshot` immediately. Replay must fold to park (Q93, Q130).
  - `arm_observation` moves from `dispatch.rs` to `heads.rs`.
  - Thread the initial token into `run_with_snapshot`. A snapshot branch consumes it before `snapshot_and_resync`, preserving the setup-failure exit. Re-arm after successful resync, replacing the effect pin and token before `verify_armed_delta_head`. Only that fresh success reaches `provisioned_body`. The no-snapshot path consumes its initial token directly (Q130).
  - Introduce `ArmRefusalKind` with `ALL` and `number()`, `RefusalKind`, `Decision0164Kind` and `GitPinError::refusal_kind` with their DD10 mappings here, in the same commit as `pin_error_evidence`, their first production consumer. Map every budget kind to 11 and preserve unnumbered decision and I/O evidence. Update all affected matches (Q137, rulings 5 and 6).
  - Encode `TreeEvidence::ArmRefused` with DD11’s typed `RefusalLocation` and closed `ArmCause`. Derive refusal numbers and decision kinds from the projection. Match CC10's complete variable and index shapes. Only a question carries its outcome and diagnostic. No wildcard, fabricated path or process result (Q94, Q124, Q125).
  - Match the observation stage in `pin_error_evidence`. At arm project the index inspection to 10 and limits to 11. At close add `TreeEvidence::NonRegularIndex` and keep the existing limit and change encodings. Preserve the marked reason and structured park copy without changing any contract (DD11, Q148, Q149).
  - Reuse 2.3’s typed question projection within the numbered arm cause. Keep `CloseQuestion` outside `refusal_kind`’s numbered projection. Exercise every failure variant without branching on diagnostic text. Test CC2 and CC10 field names, code versus signal, and absent diagnostics (Q151, Q154, Q156).

  Serves: CC3, CC10, CC11.
- [ ] 5.3 The panel span and the gitlink parser.
  - Use the active `PinnedCheckout` in `PanelSpan::open_under` and borrow again at close, with an explicit no-repository case. Remove `arm_pinned_checkout_result`, its second arm and the panel's separate refusal state.
  - Run the DD6 check at the first return from settled work to host reads, including `close_under` in panel and sequence, carry reads, promotion, gate HEAD and subsequent tree and decision reads. Preserve the typed failure through one settlement, with no retry or fallback Git. Keep physical revalidation on later ordinary reads. A checked step cannot discharge the effect, and a new body, checkout-changing operation or re-arm invalidates a prior clean observation. Preserve cleanup and private-store disposition. Assert one arm per panel span and zero subsequent carry reads for an invalid close.
  - Replace `worktree.rs:268`'s gitlink parser with the stage parser in `answers.rs` that `index.rs` also consumes (DD7, DD14). Runtime preflight needs only the stage result.
  - Fix the broken intra-doc link to `arm_pinned_checkout`. Check `cargo doc -p brokkr-runtime --no-deps` for the diagnostic.

  Serves: CL3, CC3, CC4, CC5, CC10, CC12.
- [ ] 5.4 Add `engine/arm_refusal_tests.rs`, which goes through `Engine::drive`.
  - Add DD15's test-only launch recorder outside the checkout and inaccessible to the boxed body. Record attempted spawn separately from started process. Keep the supplied program’s length-delimited working directory, full argv and pinned coordinates. Decode once and match the exact ordered prefix by phase, region, operation and occurrence, using independent driver and build signals. Reject missing, unknown or incomplete traces. Use matched clean controls with real gate HEAD, host tree and private tree reads. Remove each read or recorder result separately and require its precise missing call. For a missing program require one attempted spawn, typed `NotStarted` and zero starts. For each refusal layout of 4.3 but refusal 9, the run parks before the seat launches, its evidence names the canonical path or typed variable, and the seat's marker does not exist. This includes:
  - ruling 1's three forms;
  - `GIT_TEMPLATE_DIR`;
  - exact CC10 evidence for `GIT_DIR` empty, the `GIT_CONFIG_KEY_0` and `GIT_CONFIG_PARAMETERS` cases of 8, and a FIFO index. Check no path for variables and no fabricated outcome fields. For the FIFO check one ruled `RunParked`, no attempt start, data question, body launch or `EffectIndeterminate` and the same park on replay (Q124, Q125, Q149).
  - drive each CC2 hooks and command pair. Assert the exact initial refusal JSON with the first line from the independent Git control where applicable, one ruled park, no start, launch, marker or settlement and identical replay. Include both command variables. Also check CC10’s initial FIFO `.gitignore` under a short test deadline (Q151, Q154, Q156).
  - an unguarded namespace work effect with a true own enable followed by an included false and no worktree file. Assert the exact decision 0164 kind and canonical common config, no attempt start, zero builds and zero launches. A mutation relying only on `container_ro` must fail. A disabled control reaches dispatch (Q118, Q119),
  - refusal 8's optional-path forms, global relative hooks path beside the deinitialized module and relative hooks link in an external template. Require exact pre-launch refusals. Use 1.2 and 2.4's independent selection and inert content controls, including fresh copy and retained activation (Q110, Q114, Q122).
  - DD27 scenario 2's four file-include cases, with exact CC10 arm evidence. The two inactive cases name canonical `R/.git/config` with refusal 8 and the active ones use refusal 10's typed question evidence at the canonical region. Assert a single initial park, no attempt start or body and identical replay.
  - a Git program that cannot start (`GitEnvironment.program`);
  - a module over its entry budget and the over-budget convergence variant. Check the latter’s refusal 11 at canonical `z/b.cfg`. Update the existing arm-budget evidence test for DD11’s numbered arm form (Q141, Q148),
  - a sequence step whose arm refuses: a two-step sequence under a supplied Git program that fails the arm's route questions once a marker file outside the checkout exists, which the first step's driver writes. The first step closes clean; no driver of the second step launches; the effect settles `EffectIndeterminate` with the typed evidence; and replaying the journal folds to the park (Q93);
  - verify with snapshot enabled. Arrange for the supplied Git program to fail a route question only on the second arm after a successful snapshot and resync. Assert two arms, one durable start, zero post-resync delta checks and body launches, one `EffectIndeterminate` with the second refusal evidence, no in-flight `RunParked` and replay to park. A successful control consumes the fresh pin and launches once. Record the failure when re-arm is skipped and the original token used (Q130),
  - a git directory removed between the arm's two reads;
  - an operated bare repository, and a subdirectory of one, refused with refusal 3 where `d089a694b3`'s engine armed the span unchecked (Q105);
  - the reported gitfile route through `mods`;
  - the visible `.libgit` and `mirror.git` layouts of round 19's two engine tests, refused with refusal 3 (Q83);
  - the sparse submodule, its deinitialized form and the plain nested clone whose own `config` enables `extensions.worktreeConfig`, refused with decision 0164's `WorktreeConfigEnabled`, where `d089a694b3`'s engine armed the span and the seat ran (Q115).

  It also checks that a span outside any repository arms unchecked and runs. Each test records its mutation. Serves: CC3, MS6, CC11, CC10.
- [ ] 5.5 Add `engine/direction_tests.rs`, also through `Engine::drive`.
  - CC4’s external layout with only `mods` re-pointed refuses for unboxed `ContainsWork` and `AllGate` seats, naming `mods`. Assert that exact `direction_changed` path, which distinguishes the old external diagnostic. Verify the link change and unchanged gitfile and stores (Q98, Q150). The route made whole by a seat, and its `commondir` form, refuse with `{"direction_changed": "<canonical lib/.git>"}`.
  - Drive CC4’s external `commondir` scenario through `Engine::drive` with `Boundary::Container`. Use 3.6’s inert fixture and independent module-top control for the common-directory selection and configuration origin and value. Verify one settled body, the host edit at the changed link, and exact `direction_changed` evidence naming that canonical route component. With 5.4’s recorder require zero close Git launches, carry reads, ordinary reads and promotions. Require one `EffectIndeterminate` with `GATE-CHANGED-TREE` and compact evidence, followed by one ruled park with identical structured evidence, no in-flight park or success, and replay to that park with zero Git calls. A matched clean container control exercises the applicable reads. Bind the path and early stop separately. Keep this container result distinct from 6.5’s namespace results (CC4, CC10, MS6, DD15, DD18).
  - Move `gate_head_tests.rs`'s `nested_symlinked_git_dir_change_refuses_for_work_and_gate_seats` and `nested_commondir_change_refuses_for_work_and_gate_seats` to Q83's ignored layouts. Exercise `ContainsWork` and `AllGate` for each. Check one body, the exact host `fixture.observation` edit and canonical `direction_changed` at the nested or common `config`. After settlement require zero close Git launches, carry or ordinary reads and promotions. Assert one `EffectIndeterminate` with `GATE-CHANGED-TREE` and compact evidence followed by one ruled park, identical structured evidence, no in-flight park or success, and replay with zero Git calls. Use 3.6's independent module-top control for selection and the edited row separately. Drop the comparison, an earlier origin and the matched clean HEAD read in separate binding runs. Visible layouts stay in 5.4.
  - Introduce `expect(layout, boundary)` and `operations(layout, boundary)` in the shared corpus here with their first engine consumer (DD15, Q129). Iterate every `Arms` layout for an unboxed work seat and every applicable unboxed operation. Assert the exact executed pairs, exit, host result and clean close, including both sparse histories and both prune cases. Removing an applicable pair from the engine iteration must fail. Retain the separate negative cases for first relative worktree creation and uninitialized module activation, both naming `.git/config`.
  - Add one global LFS operation to the shared table. Run it on both starting states with MS5’s pointer and host object checks. Independently write `lfs/extra` beside the data and assert the exact refusal (Q143).
  - Use quiet work seats for the two CC9 floods and the FIFO introduced by a running seat. Compare with 5.4’s initial FIFO. For each close assert one launch, zero close-time data queries, the exact CC10 `EffectIndeterminate` reason, subsequent ruled park and complete evidence, no success and the replayed park. Test under a timeout. Mutate the stage choice, map the FIFO to unreadable, and replace a budget defect with a path change in separate runs (Q148, Q149).
  - In two further quiet work effects leave a FIFO `.gitignore` or item 99’s invalid regular index after successful arm. Use DD7’s test limits and an outer timeout. Assert each CC10 call sequence, cause, diagnostic where present, single launch, single `EffectIndeterminate` and subsequent ruled park with identical structured evidence. Assert no success and replay without new Git reads. Mapping either failure to end-unreadable or a numbered arm cause must fail (Q154).
  - Drive a separate quiet work effect for DD27 scenario 1. Arm with both indexes valid, then the single body writes the three bytes `bad` only to `R/nested/.git/index`. Assert exactly the close prefix `R:IndexStage` success, `R:Ignored` success, `R/nested:IndexStage` failure. Require no nested `Ignored`, later question or engine read. Check CC10's complete `close_question` evidence at the canonical nested top, with `index-stage`, `Failed(Code(128))` and 2.4's independently observed first diagnostic line. Require one `EffectIndeterminate` with `GATE-CHANGED-TREE` and the compact evidence, followed by one ruled park with identical structured evidence. There is no in-flight park or success. Replay yields the same park without Git calls. Repeat the close through the engine with 3.5’s initialized module. Only the module’s resolved regular index changes. Require the same ordered prefix with the module as the failing region, the module’s canonical toplevel in the exact evidence and its own independent diagnostic from 2.4. Apply the same settlement and replay checks. Substituting the operated top in the journal projection must fail each exact path assertion (CC5, CC10, MS6).
  - Repeat both 3.6 held writes through unboxed work for deinitialized `lib` and for the regular and linked `vendor/lib` forms. Assert success, exact bytes and `direction_changed` at the canonical edited or created path, with the early-close trace and settlement. On separately activated controls check store retention, module top, origins, values, hooks base and changed inert row or child. Dropping the held reader or selected child must lose its specific assertion (Q110, Q131, Q152, Q155).
  - CL3's container-boundary control through `Engine::drive` uses a `setsid` child prepared to write a non-executable sentinel under `.githooks` after the driver exits. Observe the child started and confirm it is gone and `.githooks` is unchanged when `drive` returns. The mutation leaves recorded descendants running. Use the same control at `d089a694b3` in 7.7.

  Serves: CC4, CC5, CC7, CC8, CC9, CC10, CL3, CL6, MS5, MS6, CC11.
- [ ] 5.6 Commit group 5.
  - Check: fmt, clippy for `brokkr-runtime`, and `bash quality/ratchet.sh files`.
  - Serves: CC3, CC11.

## 6. The box claims what its mounts deliver (checks: `cargo test -p brokkr-hands --lib -- hands::namespace` green outside the box, both box test modules compile and their Linux CI outcomes and mutations are tracked in 11.8)

- [ ] 6.1 Cut the nested-repository mounts (DD12).
  - Remove:
    - `bind_modules`, `bind_nested_git_dir`'s nested use and `bind_nested_entry`;
    - `nested_git_mounts`, `discover_nested_git` and `MountRoots`;
    - the build’s nested walk and route queries, leaving only decision 0164 file checks,
    - `GitArmRefusal::NestedGitOutsideWorktree`;
    - with the nested binds, the read-only binds of every `modules/*/config` (Q79).
  - Remove the tests that asserted those mounts, among them `symlinked_nested_git_dir_is_bound_immovably`, and the subdirectory test's unused `elsewhere` and `let _` (D17).
  - Remove the obsolete box-only `is_git_dir` wrapper and regular-pair predicate with the module binds. Confirm CL5’s marker decision and metadata-error control remain in DD13 (Q152).
  - Remove `bind_worktree_relative`, `self_bind_parent_chain` and the aliased import of `self_bind_parent_chain_parts` (D17).
  - Preserve U8k sealed pins and final verification. In `namespace/workspace.rs::git` move the primary marker and private missing-metadata checks ahead of the `private_common` branch. Invoke `refuse_unsafe_git_at_arm` once on sealed git and common paths before either mount plan. Use the host common `config` for the two ordered listings, and pass the checked Git metadata to both branches. Apply the same preflight to `brokkr exec` and doctor (DD12, Q120).
  - Keep outermost-first real parent self-binds for the operated objects in every writable view. Keep the outside common bind below entry pins when it contains the worktree and preserve the private overlay order. Assert final ordered mounts from held handles across the buildable corpus.
  - Add direct `build_lockdown_box` tests without a span arm, including the private linked fixture. Check a disabled success, true then included false without a worktree file, bare enable, include-only enable and an included FIFO under a short deadline. Force a deadline on the own-file listing too and assert that it stops before the include-aware question. Assert `GitArmRefusal::WorktreeConfigEnabled` and canonical host `config` for each enable, and `ConfigUnanswered` with the precise listing and deadline for the FIFO. Moving the check below the private return must fail independently of the engine (Q118, Q120).

  Serves: BX1, BX2, BX4, BX5, CC12, MS6.
- [ ] 6.2 The hooks rule.
  - On both mount paths apply `--tmpfs hooks` only where `hooks` is a real directory, observed with no symlink on its path. There is no mount where it is absent or a symlink. It stays on the common directory's `hooks`, the default hooks directory Git takes in a linked worktree too (Q111).
  - Tests over the argv: no `.git/hooks` mount for the symlinked (in and out of the worktree) and absent forms. Every mount of this class is the operated repository's from a handle, or a tmpfs on an observed directory path, over every corpus layout the box builds.

  Serves: BX3, BX6, BX2.
- [ ] 6.3 The store refusals (D10, Q66).
  - Evaluate `Namespace::shows` in `Workspace::finished` at final handoff, after admission and source opening and before descriptors consume the bind table. Reuse descriptor placement and optional-source handling. A dropped optional bind has no effect; an unopened overlay lower keeps its refusal.
  - Reuse the bind table's argv positions, host and target, and `Layer`. In `covered.rs` record emitted mask positions and targets following admission. Directory creation has no masking effect. Scan both lists backward by component prefix, choose the last effective covering placement, and require the mapped host suffix to name the intended object. Account for overlay lower visibility and an unrelated mapping. Test a read-only bind, later mask, later visible rebind, absent optional rebind and an intervening directory creation. A later covering mask must also make the mirror case refuse.
  - Add `GitArmRefusal::StoreNotShown`, for an operated `objects` or `refs` symlink no mount shows, and `AlternateNotShown`, naming an existing alternate object directory hidden from the box. Use DD2 on the operated stores only, follow recursive alternates including through the private store, and leave an absent alternate to Git.
  - Tests, outside any namespace:
    - `repo`'s current form refuses, naming the `objects` symlink;
    - git-new-workdir keeps its symlinked-`config` refusal;
    - the `--reference` clone with its mirror outside refuses, naming the mirror's object directory, and builds with a declared read-only bind;
    - a private-common box reaches through to a further alternate.

  Serves: BX8, BX5.
- [ ] 6.4 Add `namespace/workspace/direction_box_tests.rs`, the namespace and pin tests (Linux CI only). Assert mounts, command outcomes, host state and the typed pin close here. Task 6.5 owns all boxed engine launch, journal and replay assertions. First assert each fixture precondition inside the box. For creation cases verify absence and the nearest existing parent. For all existing paths verify kind and presence. On any mismatch print the mount entries (D18, BX7). Tests:
  - the operated `.git` is immovable (`EBUSY`/`EXDEV`), and its leaves are `EROFS`;
  - configuration-named worktree content stays writable, and the close refuses it;
  - each intermediate component changed in the box succeeds, and the close refuses, naming it (Q101): `mods` re-pointed on CC4’s external route, with host link bytes changed, gitfile and stores unchanged and no required mount of the external stores (Q150); `x/y` replaced by a symlink on a gitfile's route and on a `commondir`'s; `w` re-pointed on a module's `core.worktree` route (Q84); and `.hk`, `.hk2`, `.hk3` and `tl` re-pointed on a hooks directory's and a template directory's route (Q104, Q111, Q112);
  - Run both held writes for deinitialized `lib` and for both `vendor/lib` configuration spellings in separate fresh spans. Assert the retained store and the include base for each fixture. Check the writable locations and initial child absence in the box. Edit the inert setting in `tools/x.cfg` and separately create the 0644 `post-checkout` in the existing absolute hooks directory. Require successful commands, exact host bytes and mode, and `DirectionChanged` at each canonical file. Use 3.6's independent activation controls for all three fixtures. Omit the held reader and the selected-child observation in separate removal controls (D14, CC4, Q110, Q131, Q152, Q155).
  - Check the include as an existing record and the new hook as an addition (Q155). For BX2’s FIFO ignore case assert the subsequent box builds, then the host close returns the typed deadline for `Ignored` with CC10’s location (Q154).
  - a symlinked nested `lib/.git` re-pointed in the box succeeds, and the close refuses;
  - separate fresh spans for the initialized module's `.git/modules/lib/config`, the plain nested clone's `vendor/x/.git/config` and `vendor/x/.git/hooks/post-checkout`, and the `config` of the git directory reached by a nested gitfile beneath a declared `rw` bind (CL4, BX1, BX5). Check the relevant entry or absent child and parent in the box first. Assert that the box adds no mount for those nested entries or directories beyond the declared bind. Require each inert edit or creation to succeed, with exact host bytes, mode 0644 for the new child and `DirectionChanged` at each canonical edited or created path. In independent control copies compare the selected git directory and exact configuration row with origin and value from each corresponding nested top, or the selected hooks base and exact new child separately. Keep the module, plain clone and declared-bind cases distinct from the held-module writes;
  - BX5's Q47 nested hidden store uses 1.1's fixture. Assert that the box builds with no nested mounts. In the box check that the nested git directory and its `objects` link are present and that the link's target is unavailable. Require a clean, unchanged host close and pair it with the exact host record and removal controls in 3.6. Keep 6.3's operated-store refusal as the separate scope control (BX5, BX7, CC1, MS6);
  - a boxed `submodule update --init` of an uninitialized gitlink fails, and the host is unchanged;
  - a boxed `git gc` beside a stale worktree’s administration directory in each of the two sibling layouts exits 0, and on the host the directory stays with its `gitdir` and `commondir` unchanged in bytes and inode, and the close is clean (Q75);
  - a linked worktree's initialized submodule in a private-common lane builds, `git -C lib status` and ordinary updates succeed with the private administration copy, and the host module is unchanged;
  - a later call’s box over a `helpers` symlink, a `vendor/y` whose worktree lies elsewhere or a FIFO `.gitignore` builds at once, and the close refuses,
  - Run all six item 93 additions in ordinary host-backed boxes with a visible local module source. Verify initial parent state, successful creation, host entries, untouched config and the second box’s mounts. Assert the typed pin `DirectionChanged` at exactly BX2’s parent or child path, including ignored `build/wt`. Supply the same case data to 6.5 for the journal evidence. Dropping first parents fails the no-sibling cases (Q147).
  - Use 5.5’s shared LFS operation on both starting states to exercise BX1’s extra-file case in separate runs, checking initial state, successful write, host bytes and refusal at the extra file (Q143).
  - decision 0164's refusals at build, for a seat's call and for `brokkr exec`: `WorktreeConfigEnabled` and `PrimaryCommonDir`, each naming its canonical path, and the include-aware listing over a FIFO an include names refusing at a short deadline through the seam (Q80);
  - an operated repository whose `.git/info`, or `.git/worktrees/<name>/commondir`, is a symlink refuses at build, naming the leaf (Q82);
  - the symlinked and the absent default hooks;
  - CL3's namespace settlement control checks that the `setsid` child started, ends with the PID namespace and leaves the host sentinel absent through CL3's one-second delayed write window. Use a non-executable sentinel under `.githooks` as in 5.5. Record the mutation that drops `--unshare-pid`. Run the same control on `d089a694b3` in 7.7;
  - the alternates layout's boxed commit with its declared bind.

  Boxed ordinary work over every layout the box builds is task 7.3 (Q102). Check blocked writes separately for actual denial and unchanged host state. Successful writes require the exact host bytes and mode or link text and independently resolved destination before crediting refusal. Pair applicable selection or content controls on an independent copy. Record runner and mutation, with unrun failures and passes pending under 11.8. `evidence.md` records whether the `ENOENT`s of run 50321555167 are explained, or why the asserted precondition makes the claim hold regardless. Serves: BX7 (each test's asserted preconditions), BX1 to BX8, CL3, CL4, CL6, MS5, MS6.
- [ ] 6.5 Add Linux-only `crates/brokkr-runtime/src/engine/direction_tests/boxed.rs`, reached by `Engine::drive` with actual namespace seats. Reuse 5.4's protected launch recorder and the shared corpus's inert cases from 6.4. Use the existing runtime namespace prerequisite and require boundary evidence in CI. Check that the Linux runtime shard runs this module, with `cargo test -p brokkr-runtime --lib -- engine::direction_tests::boxed` as the focused invocation.
  - Drive CC4's external `mods` case in a fresh span with one boxed body. Verify the link write, unchanged gitfile and stores, and that the external stores need no mount. Assert exact canonical `direction_changed` at `R/mods`. Use the independent module-top selection and configuration controls from 1.2 and 3.6.
  - Drive all six item 93 administration additions. In each span the first boxed call creates the entries and the second actually builds and runs a boxed call with the BX2 mount rules. Check two build and two body starts in order, in-box and host preconditions, successful creation, exact new entries and unchanged config. Assert canonical `direction_changed` at `.git/worktrees` or `.git/modules` when the parent was absent, and at `.git/worktrees/wt2`, `.git/worktrees/wt` or `.git/modules/lib` beside a live sibling. Use 2.4's independent administration controls and 3.6's pin expectations.
  - Apply the same engine checks to 6.4's other successful writes with a refused close, including both held writes for deinitialized `lib` and for both `vendor/lib` configuration spellings (six fresh spans), each nested config or hook write and the separate declared-bind edit. Require the include's existing-record refusal and the hook's addition refusal with the matching activation controls for each held fixture. Keep the in-box and host write observations separate from the independent Git controls. For BX2's later call over a FIFO `.gitignore` require both builds and bodies, then the CC5 close prefix ending at the operated `Ignored` deadline and CC10's exact typed close evidence.
  - For steps 1–4 compare MS6's exact ordered invocation prefix through the last settled body, distinguishing build listings, spawn attempts and starts, then require zero close Git launches, carry or ordinary reads and promotions. Matched clean controls must observe gate HEAD, host tree and private tree reads in the applicable paths, so an empty recorder cannot pass. For each refused span require one `EffectIndeterminate` with `GATE-CHANGED-TREE` and exact compact evidence, followed by one ruled park with identical structured evidence, no in-flight park or success and replay to the same park with zero Git calls. Record each test's compiling mutation and specific failing assertion, including bypassed comparison, misattributed link or parent, and a missing expected clean read. Record the observed Linux run under 11.8.
  - Serves: CL4, CC4, CC5, CC10, BX1, BX2, BX5, BX7, MS6.
- [ ] 6.6 Commit group 6.
  - Check: fmt, clippy for `brokkr-hands` and `brokkr-runtime`, `bash quality/ratchet.sh files`, and `workspace/tests.rs` not grown.
  - Regenerate `quality/public-api/brokkr-hands.txt` after the pin and box API edits or mark its regeneration pending under 11.4 (Q140).
  - Serves: BX1 to BX8, MS7.

## 7. Measurement: corpus expectations, ordinary work, census and sweep (checks: `cargo test -p brokkr-hands --lib -- hands::git::tests` green on this host; record any available local measurements separately from the required CI census and sweep)

- [ ] 7.1 Complete and check the corpus mappings introduced in 5.5.
  - `fn expect(layout, boundary) -> Expect` is exhaustive, where `Expect` is `Arms`, `RefusedAtArm(RefusalKind)` (5.2) or `BoxRefused(BoxRefusal)`, and `BoxRefusal` is `LeafIsSymlink(leaf)`, `StoreNotShown` or `AlternateNotShown`. Under the namespace box, `LeafIsSymlink` is the expectation of git-new-workdir, `repo`'s classic form, and the operated symlinked `info/` and `worktrees/<name>/commondir` layouts (Q82).
  - `corpus/operations.rs` holds the one operation table, `fn operations(layout, boundary) -> &'static [Operation]` (Q102). Each `Operation` runs its command and asserts its host postcondition, never its exit alone. Beside a stale worktree, `git gc` leaves the administration directory gone unboxed with the parent removed only in the sole-entry case, and kept in the box with its pinned leaves unchanged (Q75). `git worktree add` outside the checkout applies unboxed only.
  - A test asserts that every `ArmRefusalKind` but refusal 9 has a layout naming it, `Budget` among them (Q92).
  - The layouts of Q110 and Q111 expect: the held module's include layout and the template's absolute include `Arms`; the relative hooks paths a repository with no region reads, and the template's relative include and `core.worktree`, `RefusedAtArm` with refusal 8's kind; the `.hk3` layout `Arms` under every boundary. The template layouts of Q114 expect `RefusedAtArm` with refusal 8's kind, but the plain template, which `Arms`, under every boundary.
  - `Expect::RefusedAtArm` takes a `RefusalKind` (DD10, DD23). The layouts of Q115 to Q117 expect, under every boundary: the sparse submodule, its deinit'ed form and the nested clone `RefusedAtArm(Decision0164(WorktreeConfigEnabled))`; the nested clone whose include sets the extension, both histories of the remedied submodule, and the template whose `config.worktree` includes a tracked file, `Arms`.
  - The operated masked enable is `RefusedAtArm(Decision0164(WorktreeConfigEnabled))`, even when a standalone build test also expects refusal. The 508-entry convergence fixture arms and its 509-entry variant refuses with 11. Both template forms and both LFS starting states arm (Q141, Q143, Q146). Verify every supported layout has its applicable operations in the table (Q118, Q126, Q129).
  - Map both retained slashed fixtures to `Arms`. Map MS1’s active command include and effective empty hooks value to refusal 10 and their inactive cases to 8. Keep the two `mods` layouts separate (Q150–Q152, Q156).
  - Map BX5's Q47 nested hidden store to `Arms`. For the namespace boundary the applicable ordinary operations use the operated repository, since the nested store is outside the mounts. Its dedicated observation is in 6.4.
  - Serves: MS1, MS5, CL4, BX5.
- [ ] 7.2 Add `git/tests/ordinary.rs`: every operation `operations` applies through the pins, in every layout whose `expect` is `Arms` there.
  - Compare the exact unboxed operation pairs executed here and in 5.5 against the shared table, including the layouts the namespace box rejects. Run both test modules. A truncated enumeration in either fails (Q129).
  - The large deadline layout (100,000 paths) stays outside the corpus, and prints each question's duration.
  - For 24 initialized submodules, assert the ordered `IndexStage`, `Ignored` pair for the operated repository followed by the pair for each initialized submodule, at arm and again at close. Report each question's duration and assert exactly 50 data calls per phase (100 total). Proposal item 28's historical 48 counts only the submodule calls (CC5, Q33).
  - In both sparse histories assert `core.worktree` presence before each update and compare config bytes, executable bit and inode before and after each command. No intervening update gives an absent key and stable inode. An update between sparse setup and remedy leaves the key and both later updates replace the inode. Require clean closes in all four cases (Q132, item 90).
  - Run the sole and sibling prune cases with `gc.worktreePruneExpire=now`. Require the exact remaining administration entries and parent presence on disk, as well as a clean close (Q121).
  - Run 5.5’s LFS operation from both MS5 starting states. Verify the actual global filter origin, tracked attributes and host tree before arm, then the exact indexed pointer and object bytes and the list of direct children with their kinds. Check the seeded object survives. Confirm clean closes, and exercise the extra-file failures independently. Record the measured trees, Git and LFS versions. Omitting the filter must fail the pointer assertion (Q143).
  - A missing git-lfs fails where boundary evidence is required and skips elsewhere. Exercise built-in FSMonitor when supported, including the DD27 socket classification paired with 3.2 and 3.6; record the version for an unavailable built-in operation.
  - Serves: MS5, CC5, CC7, CC8, CL4.
- [ ] 7.3 Add the boxed ordinary work to `namespace/workspace/direction_box_tests.rs` (Linux CI only; Q102). It enumerates every layout whose `expect` under the namespace box is `Arms`, and every operation `operations` applies there: among them the LFS-filtered add, `git fetch --deepen 1`, `git submodule update --init --recursive` over initialized submodules, the commit in a plain nested clone, the split-index commit, and `git gc` beside a stale worktree. Check the exact executed pairs against the buildable table, including both sparse histories and the two prune fixtures. For each LFS starting state, supply the global filter in the private home and run MS5’s same pointer, host and close checks (Q143). For each it asserts the command's exit, its host postcondition and a clean close, and records its mutation, pending CI.
  - Serves: MS5, BX1, CC8.
- [ ] 7.4 Add `git/tests/census.rs`, Linux only (MS3).
  - Trace the complete process tree for every `Expect::Arms` layout with `strace -f` between arm and clean close, under the layout environment. Schedule MS3's full command set including the external `git init`. After the last operation ask CC6's complete questions with the operated-only and version-dependent rules.
  - Freeze the independent fixture plan before arm. Preserve each tracked parent, region top and eligible directory link by spelling. Merge actual starts without losing fixture starts. Check every scheduled start and operation against MS3’s typed expectations, including both `lib` and the isolated external `mods` negative discovery. Verify the commit, new branch, init contents and complete final answer set, including the newly active hooks route. A missing result cannot fall back to the arm (Q157–Q158).
  - Parse the trace through process termination. Join split calls by task and reconstruct child ancestry across fork and exec. Classify every successful exec using MS3’s program classes and resolved image, preserving uninterrupted installed-script lineage or separately recorded configured invocation ancestry. An intervening exec ends script lineage, a nested Git image gets a fresh classification, and a failed exec is only a probe. Record paths, ancestry, completion and class counts. Compare the item 97 observed trace and the pinned parser input, allowing for the documented installation differences. Reject foreign programs, unresolved ancestry and incomplete captures before publishing any probe list (Q153, Q158).
  - It classifies paths into the five classes, and fails on the three failure kinds and on a foreign program. It prints the version and the class counts.
  - A missing `strace` fails it where boundary evidence is required.
  - Bindings, each recorded:
    - the dropped-symlink mutation names `conf`;
    - the dropped template directories name a path in `tpl`;
    - the dropped listed hooks directories name the conditional hooks directory;
    - the hooks and template directories recorded by their resolution alone name `.hk` and `tl`, the census's routes taking in the path Git spells to the template it copies (Q104);
    - the walker that skips `info/` names `.git/info/attributes`.
    - omit tracked `src` in a compiling arm-walk mutation alone. Require a real Git start in `src`, its `ENOENT` probe of `src/.git`, exit 0 with the enclosing git directory and a class-3 failure naming that exact probe. Restore the walk and verify the same probe passes (Q157).
    - for the installed script and shell children assert the precise helper classes. Feed MS3’s three foreign exec substitutions at the parser boundary. Mutations removing the script utility class, skipping ancestry checks or accepting all descendants must each fail an assertion (Q153).
    - exercise a failed switch, unchanged branch, missing final hooks answer, mismatched discovery exits and truncated trace with MS3’s exact failure sites. Mutate the completeness checks one at a time and record the failing assertions. Verify a clean close cannot mask these failures (Q158).
  - Add the focused Linux tests `r19_census_conf_include` and `r19_census_active_hooks` in the round-19 export prepared by 7.7. Share 7.4's fixture plan, trace collection, final Git questions and class-1 checks between revisions. Compile the baseline drivers against `d089a694b3`, using a test-only adapter in the export that supplies coverage from the baseline's actual arm records and addition checks. Keep the shared trace and classification code independent of either revision's production record types. Keep this adapter out of 1.2's public behaviour probes.
  - Require a completed trace and clean close on each revision before comparing class-1 coverage. In the first layout check Git's traced access to the included file, the selected origin and the spelled route through `conf`. The round-19 classifier must report separate class-1 misses at the canonical `conf` link and the canonical included file. In the second layout verify the switch actually selects `refs/heads/census`, and the final traced questions name the now-applicable hooks destination, absent at arm. Require a separate round-19 class-1 miss at that canonical directory. Collect all missing paths so an earlier miss cannot hide a named one. Check each trace's terminal records and the final answers before accepting any miss. The same cases on the implementation head must pass with the named paths covered. Keep the expected baseline misses, actual traces and current-head removal mutations as separate evidence. A failed arm, incomplete trace, missing final answer or membership check alone cannot establish either baseline case.
  - Record the census limit for held modules in `evidence.md`. Supply the absent probe inventory to 7.5 only after the trace passes the complete event and terminal-status checks. Held activation uses separate sweep controls (Q110).

  Serves: MS3.
- [ ] 7.5 Add `git/tests/sweep.rs`, Linux and macOS (MS4).
  - Mutations are generated from the armed manifest's records, plus D14's fixed creation list, made in every template directory as in every git and common directory (Q114), the walk mutations, the cross-span pair and the census's absent probes on Linux.
  - Match each `Record` kind per DD15, including both replacements for `Present`. Test the generator's exact cases for a hooks subdirectory and the supported `:(optional)inc.cfg`, including the file append. Removing the `Present` branch or filtering that literal include must fail (Q127, Q134).
  - Before executing any case, apply the disposable root boundary to every destination. Inventory each excluded record and withheld operation separately from omitted census probes. Compare MS4’s exact ancestor sets and five eligible mutations for `/dev/null` and `F/home/.gitconfig`. Test link and target separately. Mutate this planner only in memory, never execute a faulty plan (Q144).
  - Select MS4’s eligible subdirectories before mutation. For `src` assert a clean first close, one new arm and refusal at `src/.git` against the original baseline. Removing the tracked `.githooks` route refuses at the directory with no rearm. Also check the independent absent-route case. Mutate eligibility to include recorded subtrees (Q145).
  - Apply DD27 scenario 5 before generating discovery writes. Use the actual volume's directory entry bytes and no-follow lookup. A dangling link occupies its spelling. Confirm any case alias, preserve separate names even for hard links and abort on ambiguity or an unexpected lookup error. In the case-sensitive root plan 3 creations at `.GIT`, withhold 3 at `.git` and keep 2 existing replacements. In the case-folding root withhold all 6 creations and keep 2 replacements. At an empty child plan 6 separate creations on either kind of volume. Keep withheld counts separate. Check both lookup tables in memory and the actual volume plan before any write.
  - Use valid, distinct inert values and content for each mutation. Count worktree `.gitattributes` and git or common `shallow` once per layout and path across the fixed list and census. They are exactly two attempts, two controls, zero changes and zero refusals with identical direction and selected content. Keep template `shallow` in the direction set (Q133).
  - Collect the complete ordered baseline before mutation and compare after close on separate controls, with independent planned starts and occurrences. Repeat old starts, enter new directory links by spelling and query the consumers of file links without starting Git there. Keep lost starts, status success and available empty answers distinct from a Git failure. On separate fresh controls compare external init, sparse clone and recursive activation in MS4 order, each followed by status. Require exact selected entry, copy and fresh or retained activation facts, alongside the ordinary route answers.
  - Return a typed `Result<Comparison, MeasurementError>` using DD15's complete `Unchanged` or `Changed { first, rest }` and separate failure variants. A missing baseline yields zero attempts. Failed required controls, missing or duplicate observations, unsafe operations, restoration failures and an incomplete collection yield zero detection credit. Preserve a collected post-change exit, signal, deadline or malformed answer as a difference when it loses a required answer. Compare the exact ordered difference and keep all remaining differences.
  - Count one attempt per applied mutation or completed two-span pair, at most one change and independently one actual close refusal. Assert `(3, 2, 3)` for the three real link cases, `(1, 1, 1)` for each of the held-child and sparse template cases, and `(1, 1, 1)` with a refusal versus `(1, 1, 0)` and failure for an unavailable required answer with clean close. Keep the absent-global creation and the ignored-directory limit separate. A complete unchanged control cannot waive an expected refusal.
  - Bind the observer and totals by independently dropping a required answer, substituting a duplicate, omitting creation or activation and counting per question. Check the precise missing or duplicate key or wrong total. Bind the occupancy planner in memory by dropping the occupancy or alias check, collapsing absent spellings or counting withheld cases as attempts.
  - Record representatives, all exclusions and missing probes, lost starts and unavailable answers in `evidence.md`. Print the MS4 counts and duration.
  - Fail on any MS4 case counted as changed that closed clean.
  - A test outside the sweep pins item 5's ignored re-creation limit.
  - Apply the exact MS4 representative groups with no further sampling. Report duration on both hosts and split a long layout into its own CI test to keep the 15-minute bound.

  Serves: MS4, CL7.
- [ ] 7.6 Add the outside-the-class tests that CL7's scenarios state:
  - a configured command line;
  - a remapped `.gitmodules`;
  - `fetch --deepen` against `info/grafts`;
  - a sibling worktree's gitfile, against its administration directory;
  - a repository inside an ignored tree;
  - a directory deleted and remade ignored across spans, and both steps in one span.

  Serves: CL7, CL5.
- [ ] 7.7 Wire the paired census and the round-19 boundary baseline into Linux CI. Use `strace` from `.github/actions/setup-bubblewrap` on the Linux engine machines. Verify that `scripts/test-shards.sh` runs both the hands and runtime in-box tests and the current census. Make the pinned round-19 commit available and export it into a fresh scratch directory with a separate Cargo target directory. Stage only 7.4’s test harness and revision adapter for the census run.
  - Run `cargo test -p brokkr-hands --lib -- r19_census --nocapture` in that export and `cargo test -p brokkr-hands --lib -- hands::git::tests::census --nocapture` on the candidate. Assert that the baseline command runs both named tests and records the three required class-1 misses after complete traces. Preserve both revisions' trace outputs and run IDs under 11.8. Installation, export, compile and trace failures are CI failures.
  - Add a separate Linux boundary baseline step for 1.2's four pending cases. Use a fresh `d089a694b3` export and separate Cargo target directory. Keep the drivers and staging inputs in the checkout as test-only sources. Reuse 5.5's and 6.4's inert fixtures and stage only the drivers and their test support. Compile against the old engine, namespace and pin entry points. Run `cargo test -p brokkr-hands --lib -- r19_namespace_baseline --nocapture` in the export and require one observation each from `r19_namespace_baseline_nested_link`, `r19_namespace_baseline_private_common_module` and `r19_namespace_baseline_settlement`. Run `cargo test -p brokkr-runtime --lib -- r19_container_baseline_settlement --nocapture` there for the `Engine::drive` settlement control. Require the real boundary prerequisites in CI.
  - For the nested link, measure the inert fixture command and the old close separately. The close must still refuse at the canonical link on an observed successful write. Record the host result and independent inert control separately. For private common, attempt the actual build, recording its typed refusal and canonical path if it stops there. On a successful build, run 6.4’s `git -C lib status` and ordinary module updates and check the private store, host store and close separately. Preserve unexpected results for comparison. Missing fixtures, skipped tests, or absent observations of a reached stage fail CI.
  - For the two settlement controls, require the child-start observation, process exit and unchanged host route after the write window. For `Engine::drive` require the process gone and the route unchanged when the call returns. Record the two results separately and compare with 5.5 and 6.4. Use the existing per-probe deadline and fail the baseline step if either observation is skipped or missing. Track the corresponding compiling removal-control results with their own run IDs (CL3, MS6).
  - Preserve the baseline command, revision, host, Git version, run ID and per-case results for 11.8. Edit the existing action or shards only where needed for the planned checks.
  - Serves: CL3, MS3, MS6, MS7.
- [ ] 7.8 Compare the implementation head with 1.3 using the same inert cases and the equivalent public boundary where it exists. Record the observed revision, host, Git version, starting state, commands, controls and exact typed location and result. Keep changed verdict, changed path, preserved outcome, new internal observation and pending CI rows distinct. Compare Q150's two arms and clean closes, old changed-close result, new canonical `mods` result and the preserved gitfile rewrite separately. Include `.hk2`, `.hk3`, both held writes for deinitialized `lib` and both `vendor/lib` spellings, Q83 and the separate write, selection, copy, activation, launch and replay facts. Compare each CL3 settlement control with its 7.7 baseline when both observations exist. No historical execution report supplies a test result. Check the evidence against MS7's instrument limits.
  - Serves: CL3, MS1, MS2, MS6, MS7, CC4, CC10.
- [ ] 7.9 Commit group 7.
  - Serves: MS1, MS3, MS4, MS5.

## 8. Round 19's Low and Info items (checks: each item below shown fixed by a test or a grep)

- [ ] 8.1 One home per rule (D17).
  - Check: `grep -rn "fn read_small_file\|fn entry_io\|fn parse_gitfile_target\|160000" crates/` shows one definition each, and no duplicated gitfile parse.
  - Serves: CC12.
- [ ] 8.2 The errno tests in `crates/brokkr-runtime/src/bundle/pinned_refusal/tests.rs:104` and `bundle/tests/walk_908.rs`'s `assert_spawn_errno` match a typed `io::ErrorKind`, never `detail.ends_with`. Carry the I/O kind with `SkipError::Git` and assert the accepted ENOTDIR or ENOENT variants with their platform reason.
  - Regenerate `quality/public-api/brokkr-runtime.txt` after this and the earlier engine changes or mark its regeneration pending under 11.4 (Q140).
  - Serves: CC10, MS7.
- [ ] 8.3 Wrap the long line in `docs/guides/journal-and-verification.md:182`.
  - Check: `git diff --check` and review the changed paragraph for a wrap-only diff.
  - Serves: CL8.

## 9. Records: decisions, the guide and the security model (checks: the doc-truth tests green; `scripts/docs-lane.sh` or its tests where it applies)

- [ ] 9.1 Amend decision 0166 in place, keeping its number and `proposed`. It states:
  - the class;
  - the predicate;
  - the supported layouts by boundary;
  - the refusals 1 to 11 with 0164's;
  - items 1 to 7 of what lies outside;
  - the close’s rules and order including first LFS use, shared charges and overflow precedence (Q141, Q143, Q148),
  - the box's claims for the operated repository, including mounts from an operated subdirectory, real default hooks, the module marker and linked configuration, link identity and the widened per-worktree configuration judgement.

  It supersedes its ruling 2 (a pinned link, nested binds, out-of-root refusals) and ruling 3 (a symlinked data name's target walked). DD18's three readings are named as `proposed`. Serves: CL8, CL7.
- [ ] 9.2 Amend decisions 0164 and 0165 in place, each naming 0166 and keeping `proposed`:
  - 0164 ruling 4's box bullet: a tmpfs only on a real `hooks`, and `modules/*/config` removed from the paths it binds read-only, on item 58's reason (Q79). Its opening operator words of 2026-12-15 stay verbatim.
  - 0165 ruling 2: no nested repository is bound, with item 58 and the threat model's reason.
  - 0165 ruling 4: a symlink records its link, and what it names is recorded in its own right.
  - 0164 ruling 4's refusal of `extensions.worktreeConfig` at arm: every repository the arm records, judged on its own `config` and on the scopes Git lists, with an unconditional step 2 check and the independent build preflight over the host common file before either store path (DD23–DD24).

  Update the decision index row. Serves: CL8.
- [ ] 9.3 Update `docs/guides/journal-and-verification.md`.
  - **The direction paragraph and box notes.** Include MS7's separate instrument limits where the guide describes the assurance, the need to inspect or restore a refused checkout before plain Git, and CL3's release rule after unproven cleanup.
  - **The refused-shapes table**, one row per `ArmRefusalKind::ALL` number with its remedy, and the box's refusals with their follow-up.
  - State when a refusal names a variable instead of a path, the first disallowed administration path and CC10’s distinct arm and close evidence for limits, the index precondition and failed data questions. Give CC2’s remedies for a relative command include and an empty hooks path, distinguishing Git failures from refused raw forms (Q124, Q125, Q147–Q149, Q151, Q154, Q156).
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

  Record removed code by revision and replacement responsibility. For covered code record the precise test and assertion. Keep all 16 core items in the ledger and preserve core and view production behaviour. Mark the measured coverage result pending until the gate runs. Serves: MS7.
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
  - **API inventory** (Q140, rulings 3 and 11). Recheck every affected crate after its final public change, including `brokkr-protocol.txt` (2.5), `brokkr-hands.txt` (6.6) and `brokkr-runtime.txt` (8.2) under `quality/public-api/`. Regenerate any further changed snapshots with the pinned tools, review each diff and run `bash quality/ratchet.sh api` across all libraries. If tooling is unavailable, record each pending path and the gate separately in `evidence.md`. Never claim a pass from regeneration alone.
  - There is no new `jscpd` clone and no new `#[allow]`.
  - Serves: all codes (ruling 4).
- [ ] 11.5 Check that `git diff --exit-code d089a694b3 -- contracts fixtures policy/phase-machine.json reference` is empty.
  - Serves: CL8 (frozen surfaces).
- [ ] 11.6 Prepare the external handoff in `evidence.md`. List every 11.8 check with its command or job, the host required and its status. Record a pending check without an invented run ID. Include the 390 dispositions, the open `ENOENT` measurement and the CI-only mutations. Verify that every outstanding CI obligation has an owner in 11.8. Serves: MS7.
- [ ] 11.7 Commit the completed local work, gate fixes and observed evidence for the implementation candidate.
  - Check: `git status --short` is clean and the candidate commit contains the recorded local results and pending external handoff.
  - Serves: MS7.
- [ ] 11.8 Reconcile the external acceptance checks in `evidence.md`. Start pending. For each result record the tested revision, host, command or job, Git version, run ID and observed outcome when available. Require Linux and macOS workspace checks, the Linux hands and runtime in-box tests (6.4–6.5), both Linux census revisions with 7.4’s separate baseline cases, 7.7’s four Linux boundary baseline results at `d089a694b3` for comparison with the nested-link and private-common checks and both CL3 settlement controls in 5.5 and 6.4, the sweep and its timing on both hosts, macOS canonical-path coverage, and 100% exact lines, branches and functions. Track remaining API and quality checks from 11.4 by their own outcomes. Close the pending CI acceptances listed in earlier groups only when their evidence exists. Keep the unrelated macOS failures attributed to the baseline. The seat never pushes.
  - Record the CL3 container and namespace outcomes and their removal-control evidence separately. Track the six held-write cases in each boxed instrument and the BX5 host identity observation in 3.6 and its Linux in-box result in 6.4.
  - Append observed remote evidence and commit it separately from the fold.
  - Serves: CL3, CC4, BX5, MS6, MS7.

## 12. The archive (checks: `cargo test -p brokkr-cli --test it -- openspec_retention provenance` green)

- [ ] 12.1 Run `openspec archive 2026-12-19-1088-git-direction-routes --yes` last.
  - Require observed completion of preceding work and gates, including the applicable CI-only evidence tracked in 11.8. Keep the fold pending while those results are pending.
  - Check that the operation folds all four capabilities into `openspec/specs/`. Append exactly one `- \`<archived-directory-name>\` — folded <YYYY-MM-DD>` under the final `## Provenance` of each affected living spec, using the actual directory and date and preserving prior lines.
  - Stage the moved paths before the retention tests (`tests/support/tracked.rs` reads `git ls-files`). Run the focused retention and provenance tests and strict OpenSpec validation of the archived change. Record the evidence and tick this task in the moved ledger, then commit the fold.
  - Serves: CL8, MS7.
