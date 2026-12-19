# Change: Git's routes to a repository's direction, closed as a class (#1088, commissions 1088b21 and 1088b22)

Status: proposed. The commission is intent, not a specification (operator ruling, 2026-12-18); this record decides what to build.
Change: `2026-12-19-1088-git-direction-routes`.
Issue: refs [#1088](https://github.com/feedback-loop-ai/brokkr/issues/1088). Base `d089a694b3`, the head of round `1088b19`; revised on `09d3069d00`.
Decision: [0166](../../../docs/decisions/0166-nested-git-indirections.md), amended in place and kept `proposed` (S16). No new number is taken: main's `0166` is another decision, and landing renumbers this branch's, not this round.

## Visits

- 2026-12-19, drafted by the chief architect of run `commission-1088b21-1088-git-s-ro-f474ec13`. Read: the commission and both round-19 reviews; the triage framing `.forge/tasks/git-direction-routes.md`; `README.md`; decisions 0004, 0005, 0071, 0138, 0142 and 0164 to 0166; `docs/security-model.md` and the journal guide's direction paragraph; and, at `d089a694b3`, the hands code for pins, direction, observe, nested, snapshot, private common and the box's Git binds, with the runtime's arm and close. Git's routes were measured on this host before the class was written (Measured, below).
- 2026-12-19, revised by the chief architect of run `commission-1088b22-1088-git-s-ro-e2c186e4`, the spec round of commission `1088b22`.
  - **What it answers:** the clarifier's 18 open questions, each with a ruling and a scenario (Clarifications, Q1 to Q18). It also answers the triage framing's open items: S12 against the commission's list of layouts, the precedence and cost of tracked direction objects, and what each instrument cannot show.
  - **What it read:** the commission, the framing, and decisions 0138, 0142 and 0164 to 0166.
  - **The code it read, at `09d3069d00`:**
    - the engine's scrubbed Git invocation (`hands/git.rs`);
    - the close's Git listing (`git/nested.rs`, `observe_worktree_git`);
    - the direction walker and manifest;
    - the box's Git binds and hooks tmpfs (`namespace/workspace.rs`, `workspace/git_binds.rs`);
    - the house's deadline-bounded launch (`brokkr-protocol`, `process::launched`).
  - **Beyond the code:** the OpenSpec 1.12.0 validator's source, for the limits these artifacts keep. It measured more of Git 2.53.0 (Measured, items 9 to 13).
  - **What it changed:** decisions S2, S5, S6, S9, S10, S11 and S12 are amended in place, each saying so. S14 and S16 take the new resolver and supersession lines, and S18 to S27 are new.

## Why

Brokkr's delta reads (#1088 slice 1) hold only if the engine's own Git reads are honest. No seat may change what Git takes direction from: the git directory, common directory, configuration, hooks or object store of the operated repository or of any repository nested in it. That holds for the engine's Git and for the operator's next plain Git command. Rounds 18 and 19 were each specified one layout at a time, and each review found the next route. In round 19 the adversarial member held the round on a boxed reach through an in-worktree symlink on a gitfile's route, which neither the box nor the close-time manifest saw, and the correctness member found three fail-closed Mediums. The operator ruled on 2026-12-15 to close the class at the boundary, not one file at a time, and on 2026-12-18 that the spec round decides what to build.

## What Changes

- **The class is stated once** (`git-direction-class`).
  - **Direction** is what Git takes from the filesystem to choose a repository's git directory, common directory and worktree, its configuration files, its hooks directory and its object directories.
  - **A route** is every filesystem object Git traverses or reads to get there:
    - the discovery entry or bare repository;
    - every path component on the way, each symlink by its link and its target and each directory by its identity;
    - every file whose bytes name the next step: a gitfile, `commondir`, `objects/info/alternates`, and configuration setting `core.worktree`, `core.hooksPath`, `include.path` or `includeIf.<condition>.path`.
  - **Configuration** is every file Git reads for a repository in scope under the engine's environment, and every global location it probes there, present or absent (Q1, Q17).
  - **The repositories in scope** add embedded bare repositories to round 19's set, and `.git` entries under any name Git's discovery may open as `.git`: any ASCII case, and HFS+'s ignorable code points (Q14).
  - **Tracked or not:** a class member is direction whether or not the worktree tracks it, and the class takes precedence over a commission's work (Q3).
  - **When it holds:** at every span's close, before any engine read and before the operator's next plain Git command. While a span is open the checkout is the seat's (S20).
  - **Outside the class:** seven things, each named with its reason. Item 5 now covers every directory outside the operated toplevel, sibling linked worktrees among them (Q5).
- **The close check records routes, not only where they end** (`git-direction-close-check`).
  - Every route component, and every route's resolution, is recorded at arm and resolved again at close, so a seat that re-points `mods` is refused, naming `mods`.
  - Every git directory in scope is walked wherever it lies, beneath `objects/` included.
  - Configuration-named files, hooks directories, alternates and global locations are recorded, and an absent one is recorded as absent.
  - The close compares every recorded route before it asks Git anything. It asks the pinned Git only for the index and the ignored directories. Every Git question at arm and at close has a deadline, and a question that reaches it refuses typed (Q2).
  - The arm asks Git for every destination it takes, and refuses one the manifest does not hold. That measures Brokkr's resolver against Git on every run. A repository Git refuses to read is recorded by Brokkr's own resolution (Q8).
  - A data name that is a symlink (`objects`, `refs`, `packed-refs`) is recorded by its link, and its target is not walked. `rr-cache/` and `shallow` join the data list, and `info/grafts` stays recorded (Q13).
  - A new linked worktree's gitfile inside the worktree is allowed beside its back-pointing administration directory.
  - Every record counts against a named budget (Q11). Every refusal names a canonical path, an absent one included, and the close compares in one fixed order (Q15, Q16).
  - One resolver serves the pins, the manifest and the box.
- **The box claims what its mounts deliver** (`git-direction-box`).
  - **What it pins:** each repository's own direction objects, where it shows the seat a writable path:
    - its git or common directory beneath read-only leaves, bare repositories included, which are new;
    - its default hooks directory, where that is a real directory;
    - every gitfile;
    - their parent chains.
  - **What it does not pin:** symlinks, absent paths, route directories that are no pinned object's parent, and configuration-named worktree content such as a tracked `.githooks`. The close check holds them (Q3, Q10).
  - **Where it mounts:** only on what exists, with the type it expects, and never on or through a symlink. It creates nothing on the host (Q4, Q18).
  - **Its own Git questions** run under the close check's deadline, so a FIFO an earlier call left cannot stall the next box's build (Q2).
  - **What it leaves alone:** a path it does not show the seat writable, such as a private store's shadow or an unmounted path, is neither bound nor refused. So a private-common lane's linked-worktree submodule builds.
  - **How it binds:** every bind for this class is made from a handle.
  - **Agreement:** the box and the close check are held to treat the same routes, by test.
  - **Unchanged:** a checkout whose `config` is a symlink keeps the box refusal it has had since before round 18 (S12).
- **Measurement is the evidence** (`git-direction-measurement`).
  - **Census:** traces Git with `strace` on Linux CI, where it is required. It runs through every corpus layout and operator command, and classifies every path Git touches, found or absent, in a stated order of classes (Q6).
  - **Mutation sweep:** runs on Linux and macOS CI. It mutates every recorded route component, and every path Git probed or the repository layout names. Each object it puts in place is a marker object of a stated content, and the sweep stays within a stated bound (Q7). The close check must refuse whenever Git's own report of its direction changes or a seat's marker program runs.
  - **Ordinary layouts:** they close clean after ordinary operations: unboxed, boxed where the box builds, and through `Engine::drive`.
  - **Reported routes:** each has a test that fails on `d089a694b3`.
  - **In-box tests** assert their own preconditions.
  - **Limits:** the evidence names what each instrument cannot show.
  - **Exact coverage** is 100%.
- **Decision 0166 is amended in place**, status `proposed`. The guide's direction paragraph and the security model's box claims follow it. Round 19's Low and Info findings are fixed, or carried with a reason (S14).

## Capabilities

### New Capabilities

- `git-direction-class`: the class of Git's routes to a repository's direction, the configuration it covers, the repositories in scope, the directories the walk enters, the precedence of a tracked class member, what lies outside the class with its reasons, and where the class is recorded.
- `git-direction-close-check`: the arm-time manifest and its close-time comparison at both boundaries, covering:
  - route components and resolutions, and their order;
  - Git's questions, after the comparison and with a deadline;
  - Git's own answer at arm, and its failures;
  - the data list;
  - ordinary work;
  - budgets;
  - typed canonical refusals;
  - one resolver.
- `git-direction-box`: what the namespace box pins, where it mounts, the deadline on its own Git questions, what it claims, what it leaves alone, how it binds, its agreement with the close check, its in-box evidence, and the refusal it keeps.
- `git-direction-measurement`: the evidence:
  - the route census and the mutation sweep;
  - the corpus;
  - ordinary work in ordinary layouts;
  - the reported routes;
  - binding, what ran where, and what each instrument cannot show;
  - exact coverage.

### Modified Capabilities

- None. No spec under `openspec/specs/` covers Git's direction.

## The class, decided once

One rule closes every route: the close check records it and refuses any change, at both boundaries. The namespace box pins each repository's own direction objects where the seat could write them, and claims nothing more (S2, S20). By route element:

| Route element | Close check, every boundary | Namespace box, where the seat could write it |
|---|---|---|
| `.git` directory; bare repository | identity; walked as a git directory | read-write self bind beneath read-only direction leaves |
| `.git` gitfile | bytes; its target's route | read-only self bind |
| `.git` symlink; any symlink on a route | link, and target identity | not pinned (mount(2) follows a symlink); the close check holds it |
| directory on a route; `core.worktree`'s target | identity | self-bound where it is a pinned object's parent; otherwise the close check holds it (S9) |
| content of a git or common directory | walked; data skipped by name | `config`, `config.worktree`, `commondir`, `gitdir`, `info/` and `worktrees/*/{commondir,config.worktree,gitdir}` read-only (a leaf that is a symlink keeps today's refusal); the rest stays writable for Git's lock-and-rename protocol |
| default hooks directory | walked whole, or absent | where it is a directory: an empty tmpfs for the operated repository, read-only for another; absent or a symlink: no mount (S21) |
| `commondir` (followed once) | bytes; its target's route | read-only |
| a repository's configuration file, or a file one includes | digest, or absent | a git directory's `config` and `config.worktree`: read-only leaves; any other: not pinned (S20) |
| `core.hooksPath` directory | walked whole, or absent | not pinned (S20) |
| global configuration location; the system file | digest, or absent; the system location with no file is item 4 (S19) | not writable in the box |
| `objects/info/alternates` | digest, or absent; each named directory's route and identity | not pinned (binding it would refuse a symlinked `objects`); the close check holds it |
| an entry a seat creates | refused as an addition, unless ruled ordinary | not preventable; the close check holds it |
| a Git question at arm or close | at close, asked only after the comparison; at both, a deadline (S18) | — |

## Measured

On this host: Git 2.53.0, Linux, outside any namespace box (the seat cannot nest one), in scratch repositories under a per-call `/tmp`. Each item is asserted again by a CI test under `git-direction-measurement`. These are one-off measurements, and the claims rest on the CI tests, not on them. Items 1 to 8 were measured on the first visit, 9 to 13 on the second.

1. **`commondir` is followed once.** With `A/commondir` naming `B` and `B/commondir` naming `C`, `git --git-dir=A rev-parse --git-common-dir` answered `B`.
2. **Hooks run on the inspection path.** A `post-index-change` hook ran on `git status` and on `git diff` when they refreshed the index, and not on `git log`.
3. **A worktree file can be configuration.** With `include.path = ../tools/git.config` in `.git/config`, `git config --show-origin` answered `file:.git/../tools/git.config`, and that file's `core.fsmonitor` ran on `git status`.
4. **A condition follows HEAD.** With `includeIf.onbranch:feat/**.path` naming the same file, its `core.fsmonitor` did not run on `main` and ran once HEAD named `feat/x`.
5. **A relative hooks path resolves against the toplevel.** With `core.hooksPath = .githooks`, a `post-index-change` hook there ran with the toplevel as its working directory, from the toplevel and from a subdirectory. `git rev-parse --git-path hooks` answered `.githooks` and `../.githooks`.
6. **An embedded bare repository captures discovery.** A seat-creatable `src` holding a bare repository with `core.bare = false`, `core.worktree = ..` and a `core.fsmonitor`:
   - From `src` and from `src/refs/x`, `git rev-parse --absolute-git-dir` answered `src`.
   - `git status` there ran the fsmonitor.
   - `safe.bareRepository=explicit` refused it.
   - From the toplevel, `src/` was listed untracked and not entered.
7. **A trace shows the spelled route and the absent probes.** `strace -f` of `git status` in the round-19 adversarial layout showed `newfstatat("../mods/lib/HEAD")` and `access("lib/../mods/lib/objects")`. That is the spelled route through `mods`, which a census can walk. Git probed and found absent:
   - `commondir`, `hooks/post-index-change`, `info/attributes`, `info/grafts`, `objects/info/alternates` and `shallow`, in both `.git` and `.git/modules/lib`;
   - data names besides (`MERGE_HEAD`, `BISECT_LOG`, the commit-graph chain, and others).
8. **Git reports alternates.** `git count-objects -v` printed an `alternate:` line for each alternate.
9. **Git names its global locations.** `git var GIT_CONFIG_GLOBAL` answered `$HOME/.config/git/config` and `$HOME/.gitconfig`, one per line. It answered `$XDG_CONFIG_HOME/git/config` first where `XDG_CONFIG_HOME` was set, and the one file `GIT_CONFIG_GLOBAL` named where that was set. With `HOME` unset it answered nothing and exited 1. `git var GIT_CONFIG_SYSTEM` answered `/etc/gitconfig`, and nothing, exiting 1, under `GIT_CONFIG_NOSYSTEM=1`.
10. **Git probes absent configuration.** `strace -f` of `git status` in a fresh repository showed `access()` of `/etc/gitconfig`, `$HOME/.config/git/config` and `$HOME/.gitconfig`, each `ENOENT`, and probes of `$HOME/.config/git/ignore`, `$HOME/.config/git/attributes` and `/etc/gitattributes`. The clarifier of run `1088b21` measured that a `core.fsmonitor` in a `~/.gitconfig` created afterwards runs on `git status`.
11. **Git blocks on a FIFO.** Under a 3-second `timeout`, each of these was killed (exit 124):
    - `git ls-files --stage`, with a FIFO in place of `.git/index`;
    - `git ls-files --stage`, with a FIFO at an `include.path` target;
    - `git ls-files --others --ignored --directory --exclude-standard`, with a FIFO `.gitignore`, even under `core.excludesFile=/dev/null`.
12. **`.gitmodules` can neither run a program nor name a directory outside `modules/`.** `git submodule update --init` answered `fatal: invalid value for 'submodule.lib.update'` for `update = !touch …` set in `.gitmodules`, and ran nothing. For a submodule named `../../evil` it warned `ignoring suspicious submodule name: ../../evil`, and used no such name.
13. **Deepening rewrites `shallow`.** In a depth-1 clone, a plain `git fetch` and `git gc` left `shallow` unchanged, and `git fetch --deepen 1` rewrote it.

By reading, not run:

- **The box already refuses a symlinked `config`.** The box opens the operated repository's `config` with `openat2(RESOLVE_NO_SYMLINKS)` and holds it to one regular file (`sealed.rs` `retained`, `sealed/opened.rs` `below`). So a git-new-workdir or `repo` checkout, whose `config` is a symlink, is refused at box build today (S12). That refusal predates this story's rounds 17 to 19: it was in place when the crates split on 2026-12-01 (`170db98ecf`).
- **The private store copies module git dirs.** `copy_worktree_admin` copies `worktrees/<name>/modules/` into a private-common store.
- **Promotion carries no copy back.** Promotion fetches only objects and refs, with `fetch.fsckObjects`, so nothing from that copy reaches the host (cor-2, S9).
- **Bubblewrap follows a symlink at a tmpfs destination, and makes a missing one.** Its `ensure_dir` `stat`s through a link, and `mkdir`s a destination that does not exist; mount(2) then follows the link. So the box's `--tmpfs <git>/hooks`:
  - lands on a symlinked hooks directory's target where the box shows it;
  - fails the box, untyped, where it does not;
  - makes an absent `hooks` on the host through the read-write self bind (S21).
- **The close runs Git before it compares.** `DirectionManifest::reobserve` (`git/direction.rs`) calls `observe_worktree_git` (`git/nested.rs`), which runs `git ls-files --stage` and `git ls-files --others --ignored --directory --exclude-standard`, before `verify` compares any entry (S18).

Not measured here: any namespace box, exact coverage, macOS, an HFS+ volume, a Git older than 2.42, and the Git versions on CI's runners.

## Clarifications

The clarifier of run `1088b21` returned 18 open questions, verbatim in commission `1088b22`. Each is answered below by a ruling and the scenarios that encode it, as the dialect places a clarify answer. Two were marked `security: true`. A clarify word cannot carry that flag, so this record carries the question's bearing on security in its severity and its text.

### Q1 — `absent-global-config-locations-unrecorded` (Medium; bears on security: a container-boundary reach)

- **Ruling.** The arm records every location of the global configuration scope under the engine's environment, present or absent, and a seat that creates one is refused. The system location where no file is there is outside the class, under item 4: creating a file there needs write access to Git's installation prefix, and a seat with that access can replace Git's programs.
- **Encoded in.**
  - `git-direction-class`: the configuration paragraph, item 4, *A global configuration location with no file (clarify Q1)* and *A system location with no file (clarify Q1)*.
  - `git-direction-close-check`: *A global location created after arm (clarify Q1)*.
  - `git-direction-measurement`: *A created global configuration file (clarify Q7)*, and the census's class 1.
- **Decision.** S19.

### Q2 — `close-observation-runs-git-that-can-block` (Medium)

- **Ruling.** The close compares every recorded route and walked directory before it runs any Git, so a FIFO at a recorded path refuses as a change. It then asks the pinned Git only two data questions, after holding the index to a regular file or absent. Every Git process at arm and at close has a deadline, kills its process group there, and refuses typed. The arm's questions take the same deadline.
- **Encoded in.**
  - `git-direction-close-check`: the requirement *The close asks Git only after the comparison, and every Git question has a deadline*, with its five scenarios.
  - `git-direction-box`: *The box's own Git questions have the close check's deadline*, and *A FIFO left by an earlier call (clarify Q2)*.
  - `git-direction-class`: the walk paragraph, and the statement of when the class holds.
- **Decision.** S18, amending S5.

### Q3 — `tracked-direction-objects-cost-undecided` (Medium)

- **Ruling.**
  - **Precedence:** the class comes first. A change to a class member parks the run even when the commission asked for it.
  - **In the box:** it no longer pins configuration-named worktree content, so a Git operation or a tool that rewrites one completes there. The close refuses a real change and passes an identical rewrite.
  - **Unchanged:** a repository's own git directory keeps its pins, a tracked bare repository's included.
- **Encoded in.**
  - `git-direction-class`: *A class member is direction whether or not it is tracked*, and its four scenarios.
  - `git-direction-box`: *Configuration-named worktree content stays writable (clarify Q3)*.
  - `git-direction-close-check`: *An identical rewrite (clarify Q3)*.
- **Decision.** S20, amending S2 and S10.

### Q4 — `symlinked-default-hooks-box-rule-missing` (Medium)

- **Ruling.** The box puts no mount on or through a symlink. A symlinked default hooks directory gets no mount, and the close holds its re-point and its target's content, wherever that lies.
- **Encoded in.** `git-direction-box`: the requirement *The box mounts only on what exists, and never on or through a symlink*, with *A symlinked default hooks directory outside the worktree (clarify Q4)*, an in-box test of an absolute out-of-worktree target, and *A symlinked default hooks directory inside the worktree (clarify Q4)*.
- **Decision.** S21.

### Q5 — `sibling-worktree-discovery-scope-unruled` (Medium; bears on security: a container-boundary reach)

- **Ruling.** Item 5 widens to every directory outside the operated toplevel, sibling linked worktrees among them, with three reasons:
  - under the namespace box, a sibling worktree is not mounted;
  - under the container boundary, the outer container bounds writes outside the operated checkout, and a seat there can rewrite every program a sibling's own builds run;
  - a sibling a Brokkr run operates is closed by that run's manifest.

  The common directory is still walked whole, so every sibling's administration directory in it stays recorded.
- **Encoded in.** `git-direction-class`: item 5, and *A sibling linked worktree (clarify Q5)*, a container-seat scenario.
- **Decision.** S22.

### Q6 — `census-class-precedence-unstated` (Low)

- **Ruling.** The census tries its classes in order, 1 to 5, and the first that fits wins. It fails on four things:
  - a class-1 path the manifest does not record;
  - a class-2 name the data list does not hold;
  - a class-3 probe outside the walk;
  - a program in no class.

  Classes 4 and 5 are catch-alls by design, and the sweep covers them.
- **Encoded in.** `git-direction-measurement`: the census requirement and *Class precedence (clarify Q6)*.
- **Decision.** S24.

### Q7 — `sweep-bounds-and-probe-content-unstated` (Low)

- **Ruling.**
  - **Content:** every created object is a marker object of a stated content, with a distinct marker per mutation.
  - **Oracle:** the oracle is the arm's direction questions plus the markers, and over-refusal does not fail the sweep.
  - **Reduction:** one representative stands for each group the close treats alike, and the evidence lists them.
  - **Bound:** 15 minutes per CI host. A layout that does not fit is split, never sampled further.
- **Encoded in.** `git-direction-measurement`: the sweep requirement, *A created global configuration file (clarify Q7)* and *A created data file (clarify Q7)*.
- **Decision.** S24.

### Q8 — `arm-git-query-failure-modes-unruled` (Low)

- **Ruling.**
  - **How the arm asks:** under the engine's environment, with decision 0164's program-running pins except `core.hooksPath`, and only through commands that run no hook. Discovery is bounded at the entry by running from the repository's toplevel under `GIT_CEILING_DIRECTORIES`.
  - **When Git refuses:** ownership, `safe.bareRepository`, malformed configuration, an unknown extension, or a question an older Git does not know. The repository is then recorded by Brokkr's own resolution, the evidence names the refusal, and the arm succeeds.
  - **At the deadline:** the arm refuses.
- **Encoded in.** `git-direction-close-check`: the arm's requirement and its four `(clarify Q8)` scenarios.
- **Decision.** S25.

### Q9 — `symlinked-gitdir-subdirectory-walk-unstated` (Low)

- **Ruling.** A symlink in a git directory whose name is not data is recorded by its link and target. Its directory target is walked with the scope its name has in place, under the same budget (decision 0166 ruling 3, kept). A module git directory reached through a symlinked `modules/` is beneath that git directory, and in scope.
- **Encoded in.**
  - `git-direction-close-check`: the arm's first requirement and *A symlinked `info` in a git-new-workdir checkout (clarify Q9)*.
  - `git-direction-class`: *A module git directory through a symlinked `modules/` (clarify Q9)*.
- **Decision.** S26.

### Q10 — `s9-pin-rule-conflicts-with-box-table` (Low)

- **Ruling.** S9 is aligned with the box's table. The box pins objects, not route components: a repository's git directory and its leaves, its gitfile and its default hooks directory, each with its parent chain. Every other component is held by the close check. Every existing non-symlink object can be bound onto itself, so "no mount can pin it" names no case, and the refusal clause goes. The box refuses only as U8k does.
- **Encoded in.** `git-direction-box`: the pin requirement, *What the box does not show the seat writable is neither bound nor refused*, and *A route directory that is no pinned object's parent (clarify Q10)*.
- **Decision.** S9, amended.

### Q11 — `budget-for-records-outside-git-dirs-unassigned` (Low)

- **Ruling.** Each repository in scope has a budget for its records outside every git and hooks directory. The global and system configuration scopes share one of their own. All use the same 512 entries, 8 MiB and 1 MiB per file.
- **Encoded in.** `git-direction-close-check`: *Every record counts against a named budget, and a budget refuses typed*, and *A flood of includes (clarify Q11)*.
- **Decision.** S23.

### Q12 — `gitmodules-exclusion-reason-inaccurate` (Low)

- **Ruling.** The reason was wrong, and it is corrected. `.gitmodules` names URLs, paths and names, and none of them is direction:
  - a URL fetches objects, which are data;
  - a path is walked worktree content;
  - a name selects a directory under the recorded `<common>/modules/`, and Git ignores one that would leave it;
  - Git refuses a `!command` update mode taken from `.gitmodules`.
- **Encoded in.** `git-direction-class`: item 2, and *A remapped `.gitmodules` (clarify Q12)*, measured.
- **Decision.** S27.

### Q13 — `shallow-and-grafts-ruling-missing` (Low)

- **Ruling.** `shallow` joins the data list: it is history data that `git fetch --deepen` and `--unshallow` rewrite in ordinary work, measured. `info/grafts` stays recorded, because no ordinary command writes it. Fetching and gc in a shallow clone are ordinary work.
- **Encoded in.**
  - `git-direction-class`: item 3, and *History data (clarify Q13)*.
  - `git-direction-close-check`: the data list, *A deepened shallow clone (clarify Q13)* and *Grafts written (clarify Q13)*.
- **Decision.** S26.

### Q14 — `hfs-ignorable-dotgit-equivalence-unruled` (Low)

- **Ruling.** HFS+ volumes are not refused, and the equivalence is in scope. A name that is `.git` once HFS+'s ignorable code points are removed, as Git's `is_hfs_dotgit` judges, is a `.git` entry on every host. NTFS's equivalences are Windows-only.
- **Encoded in.** `git-direction-class`: the scope requirement and *A name HFS+ opens as `.git` (clarify Q14)*.
- **Decision.** S27.

### Q15 — `absent-path-canonical-form-unstated` (Low)

- **Ruling.** A route resolves physically, as the kernel resolves Git's own calls, and `..` is never resolved lexically. An absent path's canonical form is its deepest existing ancestor's canonical path, joined with its first missing component.
- **Encoded in.** `git-direction-close-check`: the arm's first requirement and the refusals requirement, with *`..` after a symlink (clarify Q15)*, *An absent path behind a missing directory (clarify Q15)* and *An absent path behind a dangling symlink (clarify Q15)*.
- **Decision.** S23.

### Q16 — `refusal-order-across-routes-unstated` (Low)

- **Ruling.** The close compares in one fixed order:
  - repositories, the operated one first, then by the canonical path of their entry;
  - within each: the entry, then each route's components before its resolution, then its walked content;
  - then the global scope and the system file;
  - then additions.
- **Encoded in.** `git-direction-close-check`: the close requirement and *A component before a resolution, a change before an addition (clarify Q16)*.
- **Decision.** S23.

### Q17 — `global-config-environment-owner-unstated` (Low)

- **Ruling.** The class covers the scopes of the engine's own process environment. Configuration Git reads only under another environment is item 4, and the guide tells an operator who runs Brokkr under a service user or another `HOME`.
- **Encoded in.** `git-direction-class`: the configuration paragraph, item 4, and *Configuration under another environment (clarify Q17)*.
- **Decision.** S19.

### Q18 — `box-mountpoints-left-on-host-unruled` (Low)

- **Ruling.** The box creates no host path to mount on. An absent default hooks directory gets no mount, and the close refuses its creation. An in-box test runs a box over three layouts and closes clean: an operated repository without hooks, a tracked bare repository without hooks, and a module made with `--template=`.
- **Encoded in.** `git-direction-box`: *A default hooks directory that does not exist (clarify Q18)*.
- **Decision.** S21.

### The framing's open items

- **S12 against the commission's list of layouts.** Boxed seats over git-new-workdir and `repo` are not in this round. Their box refusal predates rounds 17 to 19, so no run that worked before parks now. Boxed support is decision 0138's shared-refs question, for the operator. Encoded in `git-direction-box`'s last requirement; decision S12, amended.
- **What a seat's work may still change, and what S6 costs.** A seat's work may change nothing in the class; a change parks the run for the operator (S20). The operator's own mid-span edit of a global configuration file is refused (S19).
- **The instruments and what each cannot show.** Encoded in `git-direction-measurement`'s last requirement; decision S24.

## Round 19's findings and their dispositions

| Finding | Rated | Disposition |
|---|---|---|
| adversarial 1: nested-gitfile-symlink-hop-unbound-and-unwalked | High, hold | Closed: every route component and resolution is recorded, and every git directory in scope is walked wherever it lies (S3, S4). Tested through the pins, `Engine::drive` and the box, in its gitfile and `commondir` forms. |
| adversarial 2, correctness 1: symlinked-volatile-dir-walked-as-plain | Medium | Data is judged by name, a symlink included (S8). git-new-workdir and `repo` commits with at least 600 loose objects and a pack over 1 MiB close clean. |
| adversarial 3, correctness 3: nested-git-symlink-ro-bind-binds-the-target | Medium | The box binds no symlink and claims no such pin (S10). The ineffective bind and the overclaiming test name go. In the box, the re-point succeeds and the close refuses. |
| correctness 2: private-common-box-refuses-linked-worktree-submodule | Medium | What the box does not show the seat writable is neither bound nor refused (S9). In-box test. |
| correctness 4: no-fsmonitor-assertion-cannot-fail | Low | A marker is checked where Git runs the program: `lib/M`. |
| correctness 5: rules written twice | Low | One resolver, one small-file reader, one I/O error constructor (S14). |
| correctness 6: typed-error-still-flattened | Low | Each walk error is mapped by its variant, with no wildcard (S14). |
| correctness 7: carried items | Low | Fixed, except the descent into a submodule's ignored trees, which is carried with its reason (S14). |
| correctness 8: small items | Info | Fixed (S14). |
| adversarial 4: errno tests match text | Info | Matched by a typed kind (S14). |
| adversarial 5: broken intra-doc link | Info | Fixed (S14). |
| macOS: `/var` against `/private/var` | — | Refusals name canonical paths, and the test expects one (S23). |
| In-box `ENOENT` at `15f516cb3e` | — | In-box tests assert their preconditions, and the evidence records the runner (S15). |
| Exact coverage: 390 items | — | Each is covered, or its code removed. |

## Outside the class, and why

Each is restated as a requirement in `git-direction-class`, and named in decision 0166.

1. **Files a configured command line, or a hook, runs or reads in turn.** Examples: a `core.fsmonitor = tools/fsmon` script, or the `.husky/pre-commit` that husky's hook runs. The command line and the hook are in the class. What a shell command executes is no path Git resolves. An operator who configures it has delegated that work to the work product, as `make` does.
2. **Data Git reads from the worktree, and attribute and ignore rules of every scope:** tracked and untracked files, `.gitignore`, `.gitattributes`, `.mailmap`, `.gitmodules`, and the global and system attributes and excludes files.
   - Attribute and ignore rules select among programs the configuration names, and name none themselves.
   - `.gitmodules` names URLs, paths and names (S27, correcting the first visit's reason). Decision 0139 refuses active content filters on the engine's reads.
3. **What a seat writes into the object and ref stores Git uses, and the history beside them:** replace refs, rewritten existing objects, and `shallow`. A seat writes both stores by committing, and deepening a shallow clone rewrites `shallow` (S26). The class fixes which stores Git uses, not their content.
   - The engine's reads pin `core.useReplaceRefs=false` (decision 0164).
   - The security model already records that a boxed command can rewrite or corrupt the object store of a checkout whose common directory it writes.
   - A private-common lane (decision 0138) mounts the shared store read-only.
   - Verifying that a gate's base objects still hash to their names is a follow-up for the delta reads, not this class (S17).
   - `info/grafts` stays recorded.
4. **The operator's environment:** environment variables, command-line configuration, the Git installation's own programs and templates, the system configuration location where no file is there, and configuration Git reads only under an environment other than the engine's (S19).
   - Every configuration file Git reads under the engine's environment, and every global location it probes there, is in the class, wherever it lies (S6).
   - Under the namespace box a seat reaches none of these.
   - Under the container boundary, which builds no mount namespace (decision 0142), a seat that can write the Git installation can replace Git itself. Decision 0142 leaves that, with every other repository in the container, to the outer container.
   - An unboxed seat is already the operator.
5. **Discovery started from a directory the walk does not enter:** one Git ignores that holds no tracked path, and any directory outside the operated toplevel, sibling linked worktrees among them (S22).
   - The operator's plain Git neither lists nor enters an ignored directory from the toplevel.
   - Walking ignored build trees at every arm and close (this repository's own `target/`) is not affordable, and builds create repositories there in ordinary work.
6. **Which file a configuration condition selects.** Every file any condition names is in the class, whatever it answers. A seat that steers a condition (`onbranch:` follows HEAD) therefore chooses among files the class already holds, and writes no byte of them.
7. **A private-common lane's own store (decision 0138).** Only the box's Git reads it, and promotion reads only its objects and refs, with fsck.

## Not changed

- **The engine's pinned Git invocation and its hardening (decision 0164 ruling 4):**
  - `--git-dir`, `--work-tree` and `GIT_COMMON_DIR`;
  - the scrubbed environment and the `-c` pins;
  - the refusals of `extensions.worktreeConfig` and of a primary `commondir`.
- **Decision 0138's lanes:** private-common lanes, promotion, and what the private store copies.
- **The container boundary (decision 0142):** it builds no mount namespace, and its read-only seats keep the full-tree snapshot.
- **The box's pins of each git directory's own leaves** (decisions 0164 and 0165), and its refusal of a leaf that is a symlink (U8k).
- **Caps and in-progress state:**
  - the cap values: 512 entries and 8 MiB per budget, 1 MiB per file. Budgets are added (S23), and no value changes;
  - the allowed in-progress state (`rebase-merge/git-rebase-todo`, `sequencer/todo`), with the reason decision 0165 gives.
- **Delta-read semantics** beyond what honest reads require.
- **Frozen surfaces:** `contracts/`, `policy/phase-machine.json`, `reference/` and `fixtures/`.
- **Review and gates:** the review severity table, and every gate, ratchet and coverage threshold.
- **The box's refusal of a checkout whose `config` is a symlink (U8k).** A known limit with a follow-up (S12).
- **A reftable repository's `reftable/`** stays recorded, so a ref update there refuses. Reftable is not among the commission's layouts, and treating `reftable/` as ref data is a follow-up.
- **A repository-local `filter.lfs.*`** keeps decision 0139's content-filter refusal on engine reads. The git-lfs layout here configures its filter globally, as `git lfs install` does.
- **Pre-existing macOS failures:** the ones the commission lists as fixed on main after this lane's base.
- **Windows** (decision 0063).

## Impact

Indicative; the design names modules and types.

- **`crates/brokkr-hands/src/hands/git` and `git/direction`:**
  - one resolver of routes (S14) and one canonical-path function (S23);
  - the manifest's records, budgets and ordered comparison;
  - the arm's question to Git, and the close's two data questions, each under a deadline (S18);
  - the engine environment as a value the arm takes (S19);
  - the data list.

  `observe.rs` is 532 code lines and `pins.rs` about 700. A new responsibility gets its own module, with its own type and invariants, never a sliced `impl` (decision 0135).
- **`crates/brokkr-hands/src/hands/namespace/workspace.rs` and `workspace/git_binds.rs`:**
  - the box's pin table and its rule for writable host paths;
  - the hooks rule (S21);
  - `GitArmRefusal::NestedGitOutsideWorktree` removed (S9).

  New in-box tests go in a module of their own, because `workspace/tests.rs` is at 1,748 of 2,000 test code lines.
- **`crates/brokkr-hands/src/hands/snapshot.rs` and `snapshot/git.rs`:** the nested walk's typed error mapping, the names Git's discovery may open as `.git` (S27), and one gitfile parser.
- **The deadline launch:** the house's process-group launch in `brokkr-protocol` (`process::launched`) is the candidate. The design chooses it or says why not.
- **`crates/brokkr-runtime/src/engine/worktree.rs`, `engine/heads.rs`, `engine/heads/tree.rs`, `engine/gate_head_tests.rs` and the files the coverage list names:**
  - one gitlink parser, shared with the hands;
  - the deadline refusal mapped to its own `TreeEvidence` variant, with no wildcard;
  - the broken intra-doc link fixed;
  - markers at `lib/M`;
  - the new drive tests.
- **New test modules, split by responsibility:** the corpus builders, the census, the sweep, the reported routes and the ordinary layouts. `git/tests.rs` is at 1,925 of 2,000 test code lines and does not grow past its ceiling.
- **`crates/brokkr-cli`:**
  - the opener inventory and doc truth stay true;
  - the errno tests match a typed kind.
- **`quality/public-api/brokkr-hands.txt`** lists four of `GitPinError`'s nine variants at `09d3069d00` (framing, fact 2). It is regenerated with CI's pinned `cargo-public-api` 0.52.0 wherever a public item changes, or recorded as pending where the seat cannot run it.
- **Docs:**
  - decision 0166, amended;
  - its row in `docs/decisions/README.md`;
  - the direction paragraph and the box-refusal note of `docs/guides/journal-and-verification.md`, with the costs and limits the class records;
  - the box claims in `docs/security-model.md`, whose known-open paragraph on the writable common directory names a route decision 0164 now refuses.
- **CI:**
  - The sweep may need a test of its own to fit its 15-minute bound (S24). Otherwise no workflow change is expected.
  - `strace` is already installed on the Linux engine machines by `setup-bubblewrap`, as test tooling, and a missing tracer fails where boundary evidence is required (decision 0065 slice two, U6c5c).
  - git-lfs is on the hosted images.

## Operator rulings

Verbatim. They bind the spec, the build and the review.

- 2026-12-15: "lock down .git: close the class at the boundary, not one file at a time".
- 2026-12-18, the threat model: "A seat without a boundary is already the operator: for it, .git direction findings are defence in depth (Medium at most), and a security hold needs a boxed (namespace/container) reach."
- 2026-12-18: "try to get it through end-to-end".
- 2026-12-18, on commissions: "you should NEVER write specs, the comission is a discussion, intent, that should go through a spec round!!!"

## Decisions

### S1 — The class is Git's resolution, not a list of files

**The problem with lists.** Rounds 17 to 19 named files and layouts, and each review found the next. Each list was correct for its layouts and silent on the next one.

**The decision.** The class is stated in terms of what Git resolves:

- **direction:** six things;
- **routes:** entries, path components, and the files that name the next step;
- **repositories in scope.**

Every rule below then applies to a route no one has reported. The measurement tests the statement against Git, not against a list.

**Refused:** extending round 19's list with the newly reported shapes (a symlinked `mods`, a symlinked `objects`). That is the one-file-at-a-time closing the operator ruled out on 2026-12-15.

### S2 — Pinned by the box where a mount can pin, refused by the close check everywhere else

**What "kept from changing" means.**

- Where a mount can pin a route, the box pins it, and the change is impossible.
- Where no mount can (a symlink's re-point, an entry the seat creates), the close check refuses the change at the span's close, before any engine read, naming the canonical path for the operator to delete before running Git.

**Why a refused change is not a reach.** This is decision 0165's model. Both round-19 members applied it when they rated a box gap the close check holds as Medium, not a hold. Under the 2026-12-18 ruling a hold needs a reach, and a change the close check refuses is not one.

**The consequence.** The class is closed by the close check at both boundaries. The box is the first line, and claims exactly what its mounts deliver.

**Amended on the second visit (Q3, Q10).** "Where a mount can pin a route" now reads "where the box's pin table names an object". The box pins each repository's own direction objects: its git or common directory and their leaves, its default hooks directory where that is a real directory, its gitfile, and their parent chains (S9). The close check holds every other route element, configuration-named worktree content included (S20). A change the close refuses is still not a reach, so leaving those objects to the close weakens no refusal.

**Refused, (a): refuse at box build any route that crosses a symlink the seat could write** (the third option of adversarial finding 1).

- git-new-workdir and `repo` place their route symlinks inside `.git`, which the box leaves writable so Git's lock-and-rename protocol works.
- So the rule would park the binding layouts, or need an exception that is itself a list.
- Once the close check records the symlink, refusing it adds no closure.

**Refused, (b): pin a symlink with the new mount API** (`open_tree` with `AT_SYMLINK_NOFOLLOW`, then `move_mount` without `MOVE_MOUNT_T_SYMLINKS`).

- Bubblewrap's argv cannot express it.
- A second mount mechanism beside bubblewrap, for one kind of entry, is a seam no contract needs (decision 0071 ruling 2).
- The close check already holds the re-point.

### S3 — Record the route and its resolution, both

Adversarial finding 1 named both halves.

- **The resolution** is the canonical object a route reaches, by identity. It makes the check complete for any re-pointing, however many symlinks it crosses.
- **The components** are each symlink's link and each directory's identity. They let the refusal name the link the seat moved, which is what the operator deletes.

Recording the resolution alone would refuse the reported layout naming `lib/.git`, whose bytes are unchanged, and send the operator to the wrong file.

### S4 — Every git directory in scope is walked wherever it lies

**The gap.** Round 19 did not walk a resolved directory beneath a pinned root, assuming the root's walk covered it. The root's walk skips data subtrees, and that is where the seat put its copy.

**The rule.** Every git directory in scope is walked under its own budget, unless the same canonical directory was already walked as a git directory.

### S5 — The arm asks Git about routes; the close asks only for data, after comparing

**Why Brokkr resolves routes itself.** The close can then re-resolve without running Git over files a seat may have written:

- a seat-made FIFO at an include path would block Git's open;
- Git would read a seat-written configuration.

**Why the arm still asks Git.** A resolver is a model of Git, and rounds 18 and 19 failed on model errors. At arm, before any seat runs in the span, Git is asked, in every repository in scope, for every destination it takes. A destination the manifest does not record refuses the arm. That makes the measurement part of every run, on the operator's actual layout, not only on the test corpus.

**Cost:** a bounded number of Git invocations per repository at arm. At close, two data questions of the operated repository, after the comparison (S18).

**Amended on the second visit (Q2).** The first visit said the close asks Git nothing. But the close has always asked the pinned Git for the index's gitlinks and the ignored directories (`observe_worktree_git`), and asked before comparing. It still asks those two data questions, because ordinary work changes their answers. It now asks only after every recorded route compared clean, and every Git question, at arm and at close, has a deadline (S18). It asks Git about no route.

**Refused: asking Git about routes at close as well.** It would read files the seat could write, a FIFO could stall it, and a change to the content Git would answer from is already refused by its digest.

### S6 — Configuration from every scope, wherever it lies

**The difference between the two Gits.** The engine's own reads stay isolated from global and system configuration (decision 0164). The operator's plain Git is not isolated.

**How the arm observes.** It uses the configuration scopes the engine's own environment presents, as `git_identity_for` already reads the host's identity, and none of that configuration reaches an engine read. It records every configuration file Git reads for a repository in scope, and every path one names, wherever the file or path lies.

**Why wherever it lies.** A first draft recorded only files a namespace-boxed seat could write: those in the worktree, in the git directories, or under read-write binds. That spared operators a refusal when they edit their own `~/.gitconfig` mid-span. It was wrong for the container boundary, which builds no mount namespace (decision 0142): there a seat shares the container user's files, so a `core.fsmonitor` it wrote into that user's global configuration would be a boxed reach the class missed.

**The cost.** An operator who edits their own global configuration during a span sees a refusal naming the file. That is the cost this change accepts.

**Measured:** items 3 to 5 above, and 9 and 10.

**Amended on the second visit (Q1, Q17).** The arm also records every location of the global scope that holds no file, since Git probes each and a seat that creates one directs the next plain Git. "The engine's own environment" is now a defined value, and the only environment the class covers. The system location where no file is there is item 4 (S19).

### S7 — The repositories in scope gain the embedded bare repository and any ASCII case of `.git`

**Embedded bare repositories.** Measured, item 6. Git added `safe.bareRepository` for exactly this route. A directory is in scope when it holds a `HEAD` Git would read as one (a symbolic ref or symlink into `refs/`, or an object id), with either `objects` and `refs` or `commondir` beside it. That is Git's own test, widened so that it accepts any type for `objects`, `refs` and `commondir`. A near miss therefore refuses, never passes, and a source directory that merely holds files with those names is not taken for a repository.

**Case.** macOS's default volume is case-insensitive, so Git's discovery opens `.GIT` as `.git`. On a case-sensitive volume, holding it in scope refuses only a change Git would never take.

### S8 — Data is judged by its name, a symlink included

**The rule.** An entry whose name is on the data list is data whatever its type. A symlinked data name is recorded by its link, plus its directory's identity for a directory target. Its target is not walked.

**What it closes.** This closes adversarial finding 2 and correctness finding 1 without walking a git-new-workdir or `repo` object store.

**Why only the link, for a file.** Git rewrites the target of a symlinked `packed-refs` by lock and rename, never the link. Recording the target's identity would refuse an ordinary `git pack-refs`.

**`rr-cache/` joins the list.** It holds recorded merge resolutions. It names no configuration, program, hooks directory, object directory or repository, and rerere writes it on ordinary conflicted merges and `git gc`.

**`objects/info/alternates` leaves it.** It names an object directory. It is recorded, with each directory it names, while the objects stay data.

### S9 — The box treats what it shows writable, and leaves alone what it does not

**The rule, as amended on the second visit (Q10).**

- An object of the box's pin table at a host path the box shows the seat writable is pinned. The table holds a repository's git or common directory and its leaves, its default hooks directory where that is a real directory, a gitfile, and their parent chains.
- The writable host paths are the worktree's mount, the common directory's mount where the box makes one, and every declared bind of mode `rw`. An overlay writes to its upper layer, not the host, so it is not one.
- An object the box does not mount, mounts read-only, or shadows with a private store is neither bound nor refused. The seat cannot change it, and the close check records it anyway.
- Every other route component is held by the close check alone: a directory that is no pinned object's parent, a symlink, and an absent path.
- The box refuses only as U8k already does: a leaf that is a symlink, and a handle it cannot open beneath its sealed source as resolved.

**Why the first visit's refusal clause goes.** It refused a non-symlink component that "no mount can pin". Every existing object that is not a symlink can be bound onto itself, and a symlink or an absent path is the close check's, so the clause named no case. The clarifier (Q10) found it in conflict with the box's own table, which pins a route directory only as a pinned object's parent.

**What it replaces.** Decision 0166 ruling 2's refusal of anything outside every mount root, which refused layouts the seat cannot touch. The reported case is a private-common lane's linked-worktree submodule (correctness finding 2). There the box shows the seat only the private store's copy of `worktrees/<name>/modules/<module>`. `GitArmRefusal::NestedGitOutsideWorktree` loses its cause, and goes (decision 0071 ruling 6).

### S10 — No bind for a symlink

**Why the bind does nothing.** Mount(2), and so bubblewrap, follows a symlink at a mount's destination. The `--ro-bind lib/.git lib/.git` round 19 emitted therefore landed on its target, and the link stayed movable.

**The fix.** The bind goes. The test name that claimed immovability goes with it. An in-box test asserts that the re-point succeeds and that the close refuses it.

**The one exception.** Only a git-directory leaf the box binds read-only (`config`, `info/`, and the rest) keeps today's refusal when it is a symlink. U8k holds each leaf to the type the box expects there, and loosening that is no part of this class. Every other symlink on a route is held by the close check.

**Amended on the second visit (Q3, Q4).** The first visit had a second exception: a configuration-named path that crosses a symlink would be pinned at the object it resolves to. It goes with S20, since configuration-named worktree content is no longer pinned at all. A default hooks directory that is a symlink gets no mount either (S21).

### S11 — The evidence is a census, a sweep, ordinary work and the reported routes

**What Git is asked.** Both instruments ask Git for its direction: `git rev-parse`, `git config --show-origin`, `git count-objects -v`, and marker programs.

**The census (Linux).** `strace` lists every path Git touches on its routes, found or absent. A class-1 path the manifest does not record fails the census, naming it. Absent paths matter: Git's probes for files that do not exist yet are the creation routes a seat would use.

**The sweep (Linux and macOS).** It mutates every recorded component, every path Git probed, every name in Git's repository layout, and every `.git` and bare shape in every walked directory. Git is the oracle: whenever Git's answer changes, or a seat's marker program runs, the close must refuse. The sweep is what "not only the ones reported so far" asks for: its mutations are generated from each layout, not hand-picked, and Git, not the test author, says which of them matter.

**Ordinary work.** The binding layouts and ordinary operations show the other side: no ordinary work refuses.

**Tooling precedent.** `strace` is test tooling with precedent: decision 0065 slice two, U6c5c, and `setup-bubblewrap`.

**Why macOS has no census.** It has no `strace`. The sweep runs there with the layout's names in place of the probe list, and the evidence says so.

**Amended on the second visit (Q6, Q7).** S24 states the census's class order and failures, the sweep's marker content, its representatives and its bound, and what each instrument cannot show.

### S12 — A checkout whose `config` is a symlink keeps the box's refusal

**Today.** git-new-workdir and `repo` checkouts are refused at box build, by the sealed reach that holds `config` to one regular file (U8k).

**What working boxed would take.** Mounting the original repository's object store and refs read-write into the box. That is the shared-refs question decision 0138 answered for linked worktrees with a private store, not a question of this class.

**What this change keeps true.**

- These layouts arm and close clean for unboxed and container seats.
- Their box refusal is unchanged, and named in the guide.
- Boxed support is a follow-up.

**Why that meets the commission.** Its list of layouts that must keep working guards against regressions. Every item on it broke in round 18 or 19, and these broke in the close check, not the box.

**Amended on the second visit: the framing's ruling.** The framing asks the record to rule whether boxed seats over these layouts are in this round, so the review can check the ruling against the commission's intent. They are not.

- **No regression.** Their box refusal predates rounds 17 to 19: the sealed reach held `config` to one regular file when the crates split on 2026-12-01 (`170db98ecf`). The commission asks that runs not park *because* a checkout uses these layouts. This change holds that for every boundary they worked under before: unboxed and container seats, whose close round 19 broke.
- **The operator's question.** Boxed support would mount another repository's object store and refs read-write into the box. That is the shared-refs question decision 0138 answered for linked worktrees with a private store, and it is the operator's to rule as a follow-up.
- **On the record.** The guide names the refusal and the follow-up.

### S13 — Outside the class, with reasons

The seven items above are the whole of what the class leaves out. Each is a requirement, so a review that finds a route outside the class can say which item it falls under, or show that it falls under none.

### S14 — Round 19's Low and Info findings

**Fixed, ruling 5 (one home):**

- One resolver for a `.git` entry, a gitfile target, `commondir`, worktree back-pointers, configuration-named paths, alternates and global locations, consumed by the pins, the manifest and the box. One function makes every canonical path a refusal names (S23).
- One small-file reader and one I/O error constructor.
- One gitlink parser across the hands and the runtime.
- One `Observer` construction.
- One submodule fixture builder.
- No one-line wrappers, and no aliased import with another function's name.

**Fixed, rulings 2 and 8 (typed errors):**

- `nested_git_paths` maps each `SnapshotError` variant to its own `GitPinError`, with no wildcard.
- The bundle errno tests match a typed `ErrorKind`, not message text.

**Fixed, small items:**

- `verify_gitlinks` keeps only the gitlink keys it reads.
- The subdirectory box test loses its unused directory and `let _`.
- The guide's long line is wrapped.
- The intra-doc link to `arm_pinned_checkout` is fixed.

**Carried: the nested walk's descent into a submodule's ignored trees.** It costs time, not safety: the walk sees more, never less. Using each submodule's own ignore rules would need Git to run inside every submodule at close, which S5 and S18 rule out: the close asks Git only two data questions, of the operated repository.

### S15 — The in-box `ENOENT`

**What was measured.** At `15f516cb3e` (CI run 50321555167), `a_box_cannot_rename_direction_parent_chains` measured `ENOENT` for paths its fixture had made. At `d089a694b3` it passes.

**Why the code does not explain it.** The two commits between them change CLI tests only, so the difference is environmental. One candidate: the engine machines run on a self-hosted or a hosted runner, and the fixture's temporary directory may or may not lie beneath the box's private `/tmp`.

**What this change does.** Every in-box test of this class asserts, inside the box and before each probe, that the probed path exists as the fixture made it. On any other answer, it prints the box's mount entries for that path. The evidence records the runner for each in-box result.

**If the cause stays unknown.** The evidence says so. With the precondition asserted, a box that hides a path fails the test by name instead of passing or failing on an errno no one can read.

### S16 — Decision 0166 is amended in place

**The amendment.** The decision keeps its number and its `proposed` status, and states:

- the class, and what lies outside it;
- the close check's rules;
- the box's claims.

It supersedes ruling 2 where it claimed a pinned link and a refusal of every out-of-root indirection (S9, S10), and ruling 3 where it walked the target of a symlinked data name (S8). Ruling 3 otherwise stands: a non-data symlink's directory target is walked with the scope its name has in place (S26).

**Its neighbours.** Decisions 0164 and 0165 stay consistent with it.

**Its number.** No new number is taken in this round. Renumbering is the landing's.

### S17 — Object integrity is named, not claimed

**The risk.** A seat that can write a checkout's object store can rewrite an object already in it. Git verifies no object's hash on an ordinary read. So a gate's base could read differently from the base the operator committed.

**Where it stands.** That is data, not direction. The security model already records it, and a private-common lane mounts the shared store read-only.

**Why not here.** It is not this class. It is named so the operator can rule on it as a follow-up to the delta reads.

### S18 — The close compares before it asks Git, and every Git question has a deadline (Q2)

**What was wrong.** The close ran `git ls-files` before it compared anything (`DirectionManifest::reobserve`). As measured (Measured, item 11), that Git blocks without bound on a FIFO at an include path, in place of the index, or as a `.gitignore`. A boxed seat can make each of these, so it could stall the engine at close instead of being refused.

**The decision.**

- **Compare first.** The close resolves every recorded route and walks every git directory, running no Git, and compares. A FIFO at a recorded path (an include target, a file in `info/`) is then a change, refused by name before any Git runs.
- **Then two data questions.** Only after a clean comparison does the close ask the pinned Git for the index's gitlinks and tracked paths, and for the directories Git ignores. Before either question, at arm and at close, it holds the operated repository's index to a regular file or absent, and refuses anything else by name.
- **A deadline for every Git process** at arm, at close and in the box's build, the arm's check against Git included. The box's build asks Git between a seat's calls, through nested discovery and the directory questions, so a FIFO an earlier call left there could stall it too, as it could at `d089a694b3`. At the deadline the process group is killed, and the arm, the close or the box refuses with a typed reason naming the repository and the question. The design states the deadline, the same everywhere, and uses the house's process-group launch or says why not.

**Why the close still asks Git.** The two answers are data that ordinary work changes. Taken from the arm instead:

- a gitlink a seat stages under an ignored directory (`git add -f target/sub`) would go unseen, and the operator's next `git status` would enter that repository;
- a build tree a build creates during the span would be walked, and a repository a build tool clones there, as CMake's `FetchContent` does, would refuse ordinary work.

**Refused, (a): read the index without Git.** A second reader of the index (versions 2 to 4, split and sparse indexes) is a model of Git, which S1 avoids where Git can answer.

**Refused, (b): take the tracked paths and ignored directories from the arm,** for the reasons above.

**Refused, (c): no deadline, relying on the comparison.** A `.gitignore` and the index are data, which no comparison covers.

**Cost.** A seat that puts a FIFO in data parks its run with the typed deadline reason once the deadline passes. That reason names the repository and the question, not the FIFO.

### S19 — Global locations, present or absent, under the engine's environment (Q1, Q17)

**What was missing.** S6 recorded only the configuration files Git reads. Git also probes the global locations that hold no file (Measured, item 10). A seat that creates one directs the next plain `git status`: the clarifier measured its `core.fsmonitor` run.

**The decision.**

- **Every global location, present or absent.** The arm records the file `GIT_CONFIG_GLOBAL` names, or else `$XDG_CONFIG_HOME/git/config` (`$HOME/.config/git/config` where `XDG_CONFIG_HOME` is unset or empty) and `$HOME/.gitconfig`, as git-config(1) documents them. Where Git is 2.42 or later, it checks them against `git var GIT_CONFIG_GLOBAL` (Measured, item 9).
- **Whose environment.** The engine's own process environment: its `HOME`, `XDG_CONFIG_HOME`, `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM` and `GIT_CONFIG_NOSYSTEM`, and the Git it runs.
  - Production builds it once from the process, as `git_identity_for` reads the host's identity, and passes it to the arm as a value.
  - A test passes its own. So no test reads the developer's `~/.gitconfig`, and none changes the process environment (decision 0071 rulings 1 and 9).
  - Configuration Git reads only under another environment is item 4.
- **The system location with no file** is item 4. Creating a file there needs write access to Git's installation prefix: `/etc` for a distribution's Git, Homebrew's prefix, a store path for Nix. A seat with that access can replace Git's own programs. A system file that is there is recorded, as Git reports it.

**Refused, (a): put the global configuration outside the class, under item 4.** A container seat that can write the container user's home could also replace the Git the operator runs, through shell startup files. But the commission names the configuration Git uses for the operated repository, and the global files are exactly that. Recording them closes Git's own routes, which is this class's claim. It does not claim the operator's shell, which item 4 names.

**Refused, (b): require Git 2.42 at arm.** That would refuse every run on an older Git, such as the 2.39 that Debian 12 ships, for the sake of a cross-check. Brokkr's own resolution follows git-config(1), the census measures it on CI's Git, and the evidence says when the cross-check went unasked (S25).

**Cost.** Beside S6's cost: creating a global configuration file during a span refuses the span, as editing one does. An older Git loses the cross-check of the global locations.

### S20 — A tracked class member is direction first; the box leaves configuration-named worktree content to the close (Q3)

**The question.** A tracked include file, a tracked `core.hooksPath` directory and a tracked bare repository are class members. The first visit pinned configuration-named files and hooks directories read-only in the box. It did not say what happens when a commission's work edits one, or when `git switch`, `rebase`, `merge` or `stash` rewrites one.

**Precedence: the class first.** A seat-written hook runs on the operator's next plain Git command (Measured, item 2), before anyone reviews the work. So a change to a class member parks the run even when the commission asked for it, and the operator reads the change before Git takes direction from it.

**The box no longer pins configuration-named worktree content.** Included files and `core.hooksPath` directories in the worktree stay writable in the box, as they were at `d089a694b3`. The reasons:

- Tools regenerate them with equal bytes: husky's `prepare` script rewrites `.husky/_` on every `npm install`. Only the close can tell an equal rewrite, which it passes, from a change, which it refuses. A read-only bind fails both, and fails the install.
- A Git operation that rewrites one would fail partway in the box, leaving a half-switched tree. The close refuses the operation whole.
- A real change is refused at close before any Git runs, which is not a reach (S2).

**What stays pinned.** Each repository's own git directory, as a mountpoint beneath its read-only leaves, a tracked bare repository's included. Decisions 0164 and 0165 pin those. Git in the box writes beside them by lock and rename, and no ordinary tool regenerates a leaf.

**When the class holds.** The close check is the class's guarantee, at each span's close, before any engine read and before the operator's next plain Git command after the span. While a span is open, the checkout is the seat's: no mount can pin a symlink's re-point or a created entry, at `d089a694b3` or now. So pins on configuration-named worktree content would narrow what a seat changes mid-span without making a guarantee, and the guide tells the operator not to rely on plain Git in a checkout a span holds.

**Cost.** A commission that edits a class member, or switches between branches whose class members differ, parks for the operator, boxed or not. In the box, a write to a tracked bare repository's `config` fails with `EROFS`.

**Refused: pin tracked class members in the box, as the first visit did.** It fails ordinary regeneration and leaves Git operations half done, for no closure the close check lacks.

### S21 — The box mounts only on what exists, and never on or through a symlink (Q4, Q18)

**What was wrong.** The box put a `--tmpfs` on `<git>/hooks` unconditionally (`workspace.rs`, `git_binds.rs`). By reading bubblewrap (Measured, the list read and not run):

- On a symlinked hooks directory, the tmpfs lands on the link's target where the box shows it, so a tracked `.githooks` reads as deleted in the box. Where the box does not show the target, the box fails untyped.
- On an absent hooks directory, bubblewrap makes the mountpoint on the host through the read-write self bind. The close then refuses a `hooks/` that no seat made.

**The decision.** The box mounts only on a host path that exists, has the type the mount expects, and is not a symlink. It creates nothing on the host. A default hooks directory that is absent or a symlink gets no mount, and the close check holds its creation, its re-point and its target's content.

**Refused, (a): put the tmpfs on the link's resolved target.** It hides tracked files in the box, and has nothing to land on where the target is not mounted.

**Refused, (b): refuse a symlinked hooks directory at box build.** It would park the shared-hooks layout the commission lists.

**Refused, (c): create the missing directory before building the box.** That is a host write the operator did not make, which the close would then have to allow as ordinary.

### S22 — Where the walk stops: sibling worktrees and ignored trees (Q5)

**The question.** The walk stops at the operated toplevel, and item 5's reason covered only ignored directories. So two objects were neither in the class nor named outside it: a sibling linked worktree's `.git` gitfile, and the in-sibling hooks directory a shared relative `core.hooksPath` names. Under the container boundary a seat can write both.

**The decision.** Item 5 covers every directory outside the operated toplevel, siblings among them. The reasons:

- **The namespace box:** a sibling worktree is not mounted, and a private-common lane shows the seat only a private copy of the shared store (decision 0138).
- **The container boundary:** the outer container bounds a seat's writes outside the operated checkout (decision 0142). A seat that can write a sibling worktree can rewrite every program that worktree's own builds and tests run, so holding only its Git direction would close nothing.
- **Lanes:** a sibling worktree that a Brokkr run operates is armed and closed by that run's own manifest.

The common directory is still walked whole, so every sibling's administration directory under its `worktrees/` stays recorded, as at `d089a694b3`.

**Refused, (a): bring sibling gitfiles in through `worktrees/*/gitdir`.** It closes a sibling's gitfile, but not its in-worktree hooks, includes and nested repositories. Those would need a walk of every sibling at every arm and close. A partial closure would claim more than it delivers.

**Refused, (b): walk ignored trees too.** It costs a walk of every build tree at every arm and close, and it refuses the repositories builds clone there.

**A limit, named.** An operator who runs Git from inside an ignored build tree, or inside a sibling worktree no run operates, takes direction from what is there. The guide says so.

### S23 — The manifest's order, canonical forms and budgets (Q11, Q15, Q16)

**Order.** The close compares in one fixed order:

1. repositories, the operated one first, then by the canonical path of their entry;
2. within each repository:
   - its entry;
   - then each route's components, from where Git starts to where it ends, and then that route's resolution;
   - then its walked content, by canonical path;
3. the global scope, then the system file;
4. last, every addition.

Comparing components before resolutions names the link a seat moved, not the gitfile it left unchanged (S3). Comparing changes before additions names the edited file in a copied subtree. The first visit's path-ordered map sorted a resolution keyed at `lib/.git` before `mods`, against its own scenario.

**Canonical forms.** A route resolves as the kernel resolves the path Git spells: each symlink is followed where it stands, and `..` is resolved against the directory reached, never lexically. Refusals name:

- an existing object, by its resolved path;
- a symlink, by its parent's canonical path and its own name;
- an object reached through a symlinked directory, by the target's canonical path;
- an absent path, by its deepest existing ancestor's canonical path joined with its first missing component, which is what a seat must create.

One function makes them all (decision 0071 ruling 5), and tests compare against them. So macOS's `/private/var` is named as it is.

**Budgets.** Every record counts against a named budget, at the unchanged 512 entries, 8 MiB and 1 MiB per file:

- each git directory, as before;
- each hooks directory outside every git directory;
- each repository in scope, for its records outside every git and hooks directory;
- the global and system configuration scopes together.

Per-repository budgets keep 24 submodules clean, and no route record grows without a bound.

### S24 — The census and the sweep: precedence, content, bound and limits (Q6, Q7)

**The census.** The census tries its classes in order, 1 to 5, and the first that fits wins. It fails on:

- a class-1 path the manifest does not record;
- a class-2 name the data list does not hold;
- a class-3 probe outside the walk;
- a program in no class.

Classes 4 and 5 are catch-alls by design. A path there bears direction only if Git neither reports it nor spells a route to it. The sweep covers that case: it creates every absent path the census saw Git probe, whatever its class.

**What the sweep puts in place.** Every object a mutation puts in place is a marker object:

- a file of a layout format names a marker repository in that format;
- any other file is executable marker configuration;
- a directory is a marker repository that is also a hooks directory.

Every mutation's marker is distinct, so a marker that runs names its mutation. The oracle is the arm's direction questions plus the markers. A refusal of a mutation that changed neither fails nothing. The sweep fails only on a change that closed clean.

**The sweep's bound.**

- **Representatives:** one stands for each group the close check treats alike: the sample hooks of one hooks directory, and the ordinary modules of the many-submodules layout. The evidence lists them.
- **Time:** the sweep prints its duration and fits within 15 minutes on each CI host. That leaves room in jobs that time out at 45 minutes on Linux and 60 on macOS (framing, fact 4).
- **Overflow:** a layout that does not fit is split into a test of its own, never sampled further.

**What each instrument cannot show**, as the evidence states:

- **the census:** Linux only, CI's Git versions, the corpus layouts and case-sensitive volumes;
- **the sweep:** the corpus layouts only, and on macOS the layout's names stand in for the probe list;
- **the in-box tests:** Linux CI only;
- **HFS+:** no host has such a volume, so the rule rests on reading Git;
- **an older Git:** shown only through a closure seam;
- **the seat:** Linux and Git 2.53.0, with no box, no macOS and no exact coverage.

### S25 — The arm's questions: environment, pins, discovery and failures (Q8)

**How the arm asks.**

- **Environment:** the engine's (S19). Its `GIT_CONFIG_*` variables are kept and every other `GIT_*` variable is dropped, as the `HostGlobal` scope that `git_identity_for` uses already does.
- **Pins:** decision 0164 ruling 4's program-running keys, pinned off, except `core.hooksPath`, which is a question asked. Pinning it would make Git answer `/dev/null`.
- **Commands:** only commands that run no hook: `git rev-parse`, `git config`, `git var` and `git count-objects`.
- **Discovery bounded at the entry:** each question runs from the repository's own toplevel, or a bare repository's own directory, with `GIT_CEILING_DIRECTORIES` naming its parent. Discovery then passes through the repository's own entry, as the operator's Git would. A broken entry fails the question instead of answering with an enclosing repository's directories.

**When Git refuses.**

- **The cases:** Git refuses a repository's ownership, or an implicit bare repository under `safe.bareRepository=explicit`, or rejects malformed configuration or an unknown extension. Or an older Git does not know `git var GIT_CONFIG_GLOBAL`.
- **What the arm does:** it records what the question covers by Brokkr's own resolution, and its evidence names the repository, the question and Git's first diagnostic line. The arm succeeds.
- **Why that is safe:** if Git refuses a repository, the operator's Git cannot take direction from it either, and the manifest still records it, so any change is refused at close.
- **Why not refuse the arm:** that would park an operator whose checkout holds, say, a deliberately broken test fixture.

**At the deadline**, the arm refuses (S18).

### S26 — Data by name: `shallow` joins, `info/grafts` stays, and a non-data symlink is walked in place (Q9, Q13)

**`shallow` joins the data list.**

- **What it is:** a list of the commits whose parents Git treats as missing. That is history data, like replace refs (item 3), and it names no configuration, program, hooks directory, object directory or repository.
- **Who writes it:** `git fetch --deepen` and `--unshallow` rewrite it in ordinary work on shallow clones (Measured, item 13), and `repo` checkouts symlink it.
- **A symlinked `shallow`** is recorded by its link alone (S8).

**`info/grafts` stays recorded.** It also rewrites parents, but the class's data list names only what Git writes in ordinary work, and no ordinary command writes grafts. So recording it refuses no ordinary work.

**A non-data symlink in a git directory** (`info`, `modules`, `worktrees`, `remotes`, `hooks`, git-new-workdir's `svn`) is recorded by its link and target. Its directory target is walked with the scope its name has in place, under the same budget, as decision 0166 ruling 3 says. A module git directory reached through a symlinked `modules/` is beneath its git directory, and in scope.

### S27 — Names Git's discovery may open as `.git`, and what `.gitmodules` names (Q12, Q14)

**HFS+.** Git's own `is_hfs_dotgit` treats as `.git` any name that is `.git` once HFS+'s ignorable code points are removed, because an HFS+ volume opens such a name as `.git`. macOS is a supported host and can mount HFS+, so HFS+ volumes are not refused. The equivalence is in scope on every host, as the ASCII case is (S7). On another volume, holding it in scope refuses only a change no Git takes. NTFS's equivalences are Windows-only (decision 0063).

**`.gitmodules`.** The first visit said it names "no program, configuration file or repository". That was wrong: it names each submodule's URL, path and name. None of them is direction:

- the URL is where `git submodule update` fetches objects, which are data;
- the path is worktree content the walk enters;
- the name selects `<common>/modules/<name>`, inside a recorded common directory, and Git ignores a name that would leave it;
- Git refuses an `update = !command` taken from `.gitmodules` (Measured, item 12).

A module directory a later update would create is a repository coming into scope, refused at close.
