# git-direction-box Specification

## Purpose
Define which operated Git paths the namespace box protects, which layouts it refuses independently at build, and which remaining changes the span must detect at close.

## Requirements

### Requirement: The box pins the operated repository's own direction objects, and no nested repository's

In the namespace workspace box, the following SHALL be pinned by a mount, wherever they exist when the box is built and lie at a host path the box shows the seat writable:

- **The operated repository's `.git` entry:**
  - a `.git` directory, by a read-write self bind that makes it a mountpoint;
  - a `.git` gitfile, by a read-only self bind;
  - a git or common directory a gitfile names inside the worktree, by a read-write self bind.
- **Beneath the operated repository's git and common directories, read-only where they exist:**
  - `config`, `config.worktree`, `commondir`, `gitdir` and `info/`;
  - every `worktrees/*/{commondir,config.worktree,gitdir}`.

  A leaf that is a symlink SHALL keep the refusal the box makes for it today, because each leaf is held to the type the box expects there (U8k).
- **The operated repository's default hooks directory, its common directory's `hooks` (clarify Q111), where it is a directory and not a symlink:** an empty tmpfs (decision 0164 ruling 4, as amended).
- **Every pinned object's parent chain inside a writable mount:** self-bound before it.

The box SHALL pin nothing of any other repository in scope: a submodule's module git directory, a nested clone, their gitfiles, their `config` or their hooks (design DD12). The close check alone SHALL hold those, and these besides:

- every other route component: a directory that is no pinned object's parent, a symlink, and an absent path;
- every configuration-named object outside the operated repository's leaves: an included file, a `core.hooksPath` directory, a template directory (clarify Q58), and a global or system configuration file;
- every `objects/info/alternates` file. Binding one would refuse any checkout whose `objects` is a symlink.

Why no nested repository (design DD12):

- **The pins broke ordinary work.** `git submodule update` rewrites each initialized module's `config` by lock and rename, and fails where it cannot (measured on Git 2.53.0), so a read-only module `config` made it fail in the box.
- **They held nothing the close does not.** The close records every nested route and refuses any change at both boundaries before any engine read, and the container boundary never had these pins.

The mounts SHALL be ordered so that no later mount, a declared bind included, uncovers an earlier one.

#### Scenario: The operated `.git` entry is immovable

- **WHEN** a boxed command renames or removes the operated repository's `.git` directory or gitfile, or the parent of a pinned object
- **THEN** it fails with `EBUSY` for a mountpoint, or `EXDEV` for a rename out of a bound parent, and the host entry is unchanged

#### Scenario: The operated repository's direction leaves are read-only

- **WHEN** a boxed command writes the operated repository's `config`, its `info/exclude`, or a linked worktree's `worktrees/<name>/gitdir`
- **THEN** it fails with `EROFS`, and the host file is unchanged

#### Scenario: Configuration-named worktree content stays writable (clarify Q3)

- **WHEN** `core.hooksPath = .githooks` names a tracked directory, and `include.path = ../tools/git.config` names a tracked file
- **THEN** the box emits no mount for `.githooks` or `tools/git.config`
- **AND** in separate spans a boxed command writes a mode-0644 `.githooks/pre-commit` or changes `fixture.observation` in `tools/git.config`. Each write succeeds. Verify the host bytes and the close refusal at the exact canonical file
- **AND** a boxed rewrite of every file in `.githooks` with the bytes and modes they had exits zero, and the span's close is clean

#### Scenario: The external module link remains writable (clarify Q150)

- **WHEN** a Linux boxed span arms on CC4’s external layout and a command replaces only `R/mods` with a link to the second prepared store
- **THEN** the box builds without a nested mount. The command succeeds even without a mount for either external directory. Check the link bytes on the host and the unchanged gitfile and stores. The host close returns `DirectionChanged` at canonical `R/mods`. CC4 checks the module selection and configuration on a separate control
- **AND** keep this separate from the operator’s in-tree link, which refusal 6 stops before any seat box builds

#### Scenario: A route directory that is no pinned object's parent (clarify Q10)

- **WHEN** a nested gitfile holds `gitdir: ../x/y/../../.git/modules/lib`
- **THEN** the box builds, and emits no mount for `x`, `x/y` or the gitfile
- **AND** a boxed command that replaces `x/y` with a symlink succeeds, and the span's close refuses, naming the canonical `x/y`

#### Scenario: A symlink on a hooks or template route (clarify Q104)

- **WHEN** `core.hooksPath = .hk/hooks` reaches its hooks directory through the tracked symlink `.hk`; `.git/hooks` is a symlink to `../.hk2/hooks` through the tracked symlink `.hk2` (clarify Q112); an operated linked worktree's common `hooks` is a symlink to `<worktree>/.hk3/hooks` through the tracked symlink `.hk3` (clarify Q111); or the engine's global configuration sets `init.templateDir` to `<worktree>/tl/tpl` through the worktree symlink `tl`
- **THEN** the box builds, and emits no mount for `.hk`, `.hk2`, `.hk3`, `tl`, a symlinked `hooks`, or the directories they name
- **AND** a boxed command that re-points `.hk`, `.hk2`, `.hk3` or `tl` succeeds, and the span's close refuses, naming the canonical link
- **AND** check the changed host link itself. Use CC4’s separate controls for the selected hooks base and child or the fresh template copy

#### Scenario: Ordinary work in the box

- **WHEN** a boxed command runs `git add`, `git commit` and `git gc` in the operated repository and in an initialized submodule, and `git submodule update` over submodules the operator initialized
- **THEN** each exits zero, and the span closes clean
- **AND** `git gc` reports the `info/refs` it cannot write beneath the read-only `info/`, and exits zero
- **AND** measured on Git 2.53.0, `git submodule update` rewrote the module's `config` under a new inode. Wherever it could not write that file, it failed with `fatal: could not set 'core.worktree'`, exit 128 (design DD12)

#### Scenario: A boxed filtered add creates the store (clarify Q143)

- **WHEN** the LFS operation from MS5 runs with the fixture’s global filter in the private home, once with no host `.git/lfs` at arm and once with a prepopulated store
- **THEN** each command succeeds, the host has the expected pointer in its index and the exact payload in the object store, and both spans close clean
- **AND** in separate fresh runs a successful write of `lfs/extra` beside the data reaches the host and the close gives `DirectionChanged` at the canonical `.git/lfs/extra`

#### Scenario: A stale worktree's administration directory in the box (analyze Q75)

- **WHEN** the operated repository's `.git/worktrees/gone` names a worktree outside the checkout that no longer exists, past `gc.worktreePruneExpire`, and a boxed command runs `git gc`
- **THEN** the command exits 0, and on the host the administration directory remains, its `gitdir` and `commondir` unchanged in bytes and inode, since the box pins them and self-binds their parents
- **AND** the span's close is clean: whatever Git removed there before it met a pinned leaf is data
- **AND** the in-box test asserts that host postcondition, and the guide names the cost and its remedy, `git worktree prune` outside the box
- **AND** measured on Git 2.53.0, with such a directory made undeletable, `git gc` and `git worktree prune` printed `error: failed to delete` and exited 0, and the directory stayed

#### Scenario: A nested repository's direction changed in the box (design DD12)

- **WHEN** a boxed command edits `fixture.observation` in `.git/modules/lib/config` or writes a mode-0644 `vendor/x/.git/hooks/post-checkout` in a nested clone
- **THEN** the command succeeds, and the span's close refuses with `DirectionChanged`, naming the canonical path it changed, before any engine read
- **AND** verify the exact host bytes and MS6’s early stop. From the corresponding nested top on the control check the configuration row or the declared child at the selected hooks base

#### Scenario: A boxed submodule initialization (clarify Q56)

- **WHEN** a boxed seat runs `git submodule update --init` for a gitlink the operator left uninitialized, in a box with or without a private common store
- **THEN** the command fails: `git submodule init` writes the operated repository's `config` by lock and rename before it clones, and that `config` is a read-only mount
- **AND** the host's `.git/config` is unchanged, no `.git/modules/lib` is made, and the span's close is clean
- **AND** this rests on reading the box at `d089a694b3`, and the in-box test asserts it on Linux CI

### Requirement: The box mounts only the operated repository's own, and judges no arm refusal

Every mount of this class SHALL be one of the operated repository's own, opened beneath the box's sealed reach (U8k). The box SHALL mount nothing for a nested repository, a symlink, or any other entry the tree holds, so nothing a seat makes in the tree steers a mount.

The box SHALL run no route or region walk at build, and SHALL judge none of refusals 1 to 11 there (design DD12, superseding clarify Q59 and the box's half of clarify Q35):

- a shape a call makes during a span is refused at that span's close, as a change or an addition, and again at the next arm (`git-direction-close-check`);
- a later call's box over such a shape gives the seat only direction the seat itself wrote;
- no plain Git of the operator's or the engine's runs before the close;
- refusal 5's judgment of the operated repository's main worktree stays the arm's (clarify Q54, Q57). No call moves the main worktree without moving the common directory or changing its `config`, which the close compares and the box shows read-only.

The box SHALL keep decision 0164's refusals at build, in every box it builds, inside a span or not (analyze Q80):

- **The checks** (analyze Q118, Q120). Before choosing the private or ordinary mount path the build SHALL check for a primary `commondir` without Git. For a sealed repository it SHALL check the sealed git and common directories and judge the host common `config` alone with `--no-includes`, then separately with `--includes`. An enabled last value in either listing refuses immediately with `GitArmRefusal::WorktreeConfigEnabled` naming the canonical common `config`. The private overlay receives that host file. A staged copy cannot answer for it. Other repositories are judged only by the arm.
- **Why the box keeps them.** The box is also built where no arm runs, for `brokkr exec` and the doctor's probe, so no arm's record can stand in for them.
- **Bounded reads.** These file listings are the only Git processes this build runs. Each SHALL meet the deadline and typed outcomes of `git-direction-close-check`. Any unanswered listing SHALL stop the build with `ConfigUnanswered` naming the file, listing and cause.

#### Scenario: A linked worktree an earlier call added (clarify Q35)

- **WHEN** a seat's first boxed call in a span runs `git worktree add wt2` inside the worktree, and the seat's second call needs a box
- **THEN** the second box builds, pins `wt2`'s administration leaves as the operated repository's, and mounts nothing in `wt2`
- **AND** the host has the new administration entry and unchanged config. With ordinary absolute paths the close gives `DirectionChanged` at the canonical `.git/worktrees` if new or `.git/worktrees/wt2` beside a live external sibling (clarify Q147)
- **AND** repeat under ignored `build/wt`. Only the sibling case changes its diagnostic, to `.git/worktrees/wt`. Assert the exact pin path and `direction_changed` evidence in each case

#### Scenario: A symlink an earlier call made into a git directory (clarify Q19)

- **WHEN** a seat's boxed call creates in a walked directory a symlink `helpers` naming `.git/objects/x`, and the seat's next call needs a box
- **THEN** the box builds, and mounts nothing for `helpers`
- **AND** the span's close refuses, naming the canonical `helpers`

#### Scenario: A nested repository whose worktree lies elsewhere, made by an earlier call (clarify Q59)

- **WHEN** a seat's boxed call makes `vendor/y`, a nested repository whose `config` sets `core.worktree` to the operated toplevel, in a directory the walk enters, and the seat's next call needs a box
- **THEN** the box builds, mounts nothing of `vendor/y`, and asks no Git question about `vendor/y`
- **AND** the span's close refuses, naming the canonical `vendor/y/.git`, a repository that came into scope, and the next span's arm would refuse it with refusal 4

#### Scenario: A FIFO left by an earlier call (clarify Q2)

- **WHEN** a seat's boxed call leaves a FIFO named `.gitignore` at the operated toplevel, and the seat's next call needs a box
- **THEN** the box builds without waiting, since neither decision 0164 listing reads `.gitignore`
- **AND** the span’s close refuses with `CloseQuestion` at the operated top for `Ignored` with `Deadline`. CC10 preserves that failure in the settlement and park (clarify Q154)

#### Scenario: Decision 0164's refusals at build (analyze Q80)

- **WHEN** a box is built over an operated repository whose common directory's `config` sets `extensions.worktreeConfig = true`, or whose `.git` directory holds a primary `commondir`, for a seat's call or for `brokkr exec`
- **THEN** the build refuses with `GitArmRefusal::WorktreeConfigEnabled`, naming the canonical `config`, or with `GitArmRefusal::PrimaryCommonDir`, naming the canonical `commondir`

#### Scenario: An independent check before the private mount (analyze Q118, Q120)

- **WHEN** a linked worktree's sealed host common `config` enables the extension before including a file setting it false, with no `config.worktree`, and a box is built directly without a span arm
- **THEN** the private-common and ordinary builds each refuse with `GitArmRefusal::WorktreeConfigEnabled` naming the canonical host `config` before emitting the store mounts or launching a command
- **AND** the private fixture proves a clean build with the extension disabled and the same staged store and host metadata layout. A bare enable refuses as well
- **AND** a later enabled included value alone still triggers the supplementary check. With both listings reporting false the build proceeds

#### Scenario: A FIFO an include names, at build (analyze Q80)

- **WHEN** the operated repository's `config` sets `include.path` to a file a seat replaced with a FIFO, and a box is built
- **THEN** the independent own-file listing succeeds, the include-aware listing reaches its deadline, its tree is ended, and the build refuses, typed, naming the question
- **AND** the test passes a short deadline through the closure seam; where the box serves a seat's call, the span's close also refuses the FIFO, a changed recorded object
- **AND** forcing the first listing to time out instead gives `ConfigUnanswered` for the own file and zero include-aware launches (analyze Q118)

#### Scenario: A held module's two independent files (analyze Q131)

- **WHEN** a deinitialized module retains its store, its included `tools/x.cfg` and a writable absolute hooks directory inside the checkout, and a boxed command changes the included `fixture.observation` or creates a mode-0644 `post-checkout` there in separate spans
- **THEN** each write succeeds, the host sees the written bytes, and the close refuses with `DirectionChanged` naming exactly that canonical file. CC4 compares the include edit in step 1 and the new hook in step 3 (clarify Q155)
- **AND** cover both CL5 spellings of the slashed module. Check activation, included origin and value or selected entry on independent controls after settlement (MS2)

#### Scenario: A module git directory an earlier call made (clarify Q56)

- **WHEN** the operator registered a submodule's `url` with `git submodule init` and never cloned it, a seat's first boxed call in a span runs `git submodule update`, making `.git/modules/lib` and `lib/.git`, and the seat's second call needs a box
- **THEN** the second box mounts nothing of `.git/modules/lib` or `lib/.git`
- **AND** the host has both new entries and unchanged config. The close gives `DirectionChanged` at the canonical `.git/modules` when the parent was absent, or `.git/modules/lib` beside an initialized sibling. Assert the same exact path through the pins and in the boxed span’s `direction_changed` evidence (clarify Q147)
- **AND** measured on Git 2.53.0, after `git submodule init` alone, `git submodule update` wrote nothing to `.git/config`

#### Scenario: The argv over every corpus layout

- **WHEN** the box's argv is built for each corpus layout the box builds
- **THEN** every mount of this class is one of the operated repository's, from a handle the box holds, or a tmpfs on a path whose every component the box observed as a directory
- **AND** no mount of this class has its source or destination in a nested repository, or at a symlink

### Requirement: The box mounts only on what exists, and never on or through a symlink

The box SHALL place a mount of this class only on a host path that exists when the box is built, has the type the mount expects (a directory for a self bind or a tmpfs, a regular file for a file bind), and is not a symlink. It SHALL create no file or directory on the host to mount on. A default hooks directory that is absent or a symlink SHALL get no mount. The close check holds what a seat can then do: create the directory, re-point the link, or change the directory the link names, wherever it lies.

#### Scenario: A symlinked default hooks directory outside the worktree (clarify Q4)

- **WHEN** the operated repository's `.git/hooks` is a symlink to an absolute directory outside every mount the box makes
- **THEN** the box builds and emits no mount for `.git/hooks`. Verify the link and its unreachable target inside the box. A boxed `git commit` exits zero with no hook invocation
- **AND** the host's target directory is unchanged, and the span's close is clean

#### Scenario: A symlinked default hooks directory inside the worktree (clarify Q4)

- **WHEN** `.git/hooks` is a symlink to the tracked directory `../.githooks`
- **THEN** the box emits no mount for `.git/hooks` or `.githooks`, so the tracked hooks stay visible in the box
- **AND** a boxed write of a mode-0644 `.githooks/post-index-change` succeeds. Check the host entry and the close refusal naming it

#### Scenario: A default hooks directory that does not exist (clarify Q18)

- **WHEN** the box is built over an operated repository with no `.git/hooks`, and a module git directory made with `--template=`
- **THEN** the box builds, a boxed `true` exits zero, and no `hooks` directory exists on the host afterwards
- **AND** a boxed command that creates `.git/hooks/post-commit` at mode 0644 succeeds. Check the new host directory and file. The close refuses, naming the canonical `.git/hooks`

### Requirement: The box claims no pin a mount cannot make

The box SHALL emit no bind for a symlink, because mount(2), and so bubblewrap, follows a symlink at a mount's destination. A symlink on a route, every nested repository, and every entry a seat creates SHALL be held by the close check. The box's documentation, decision 0166 and every test name SHALL say so, and none SHALL claim an immovability the mounts do not deliver.

#### Scenario: A symlinked nested `.git` re-pointed in the box (round 19, adversarial finding 3 and correctness finding 3)

- **WHEN** a boxed command removes a symlinked nested `lib/.git`, and links it to a copied git directory with a distinct `fixture.observation` in `config`
- **THEN** the box answers success, and the span's close refuses with `DirectionChanged`, naming the canonical `lib/.git`
- **AND** verify both answers, the new link bytes on the host and the copied configuration. Check Git’s new directory selection and configuration origin and value on the separate control

#### Scenario: No bind for a symlinked nested `.git`

- **WHEN** the box is built over a checkout whose `lib/.git` is a symlink to a git directory in an ignored directory of the worktree
- **THEN** its argv holds no bind whose source or destination is `lib/.git`, that git directory or any of its leaves
- **AND** the test that asserted `--ro-bind lib/.git lib/.git` goes with the nested binds (design DD12)

### Requirement: What the box does not pin is neither bound nor refused

The box SHALL neither bind nor refuse a nested repository's git directory, gitfile or default hooks directory, wherever it lies: in the worktree, beneath a declared bind, shadowed by a private store, or outside every mount (design DD12). The writable host paths SHALL be:

- the worktree's mount;
- the common directory's mount, where the box makes one;
- every declared bind of mode `rw`.

An overlay's writes go to its upper layer, not to the host, so an overlay is not a writable host path. An object of the operated repository's pin table at a writable host path SHALL be pinned, never left alone.

Beside decision 0164's refusals, the box SHALL refuse only these (clarify Q47, Q66):

- as U8k already does, a leaf that is a symlink, and a handle it cannot open beneath its sealed source as resolved;
- the operated repository's store, or an object directory its alternates name, that no mount shows, as the last requirement below states.

The close check SHALL record every route, whatever the box shows.

#### Scenario: A linked worktree's submodule in a private-common lane (round 19, correctness finding 2)

- **WHEN** a private-common lane (decision 0138) boxes a linked worktree whose initialized submodule's git directory is `<common>/worktrees/<name>/modules/<module>`
- **THEN** the box builds, the seat's Git reads and writes only the private store's copy, and `git -C lib status` succeeds there
- **AND** the host's module git directory is unchanged at the close, which is clean

#### Scenario: A route outside every mount (clarify Q47)

- **WHEN** a nested `vendor/x/.git` gitfile names a git directory outside every mount the box makes, as `git clone --separate-git-dir=/srv/git/x.git` makes it
- **THEN** the box builds, and neither binds `vendor/x/.git` or that git directory nor refuses on their account, though Git in the box cannot use it
- **AND** the close check records the gitfile and walks that git directory
- **AND** `GitArmRefusal::NestedGitOutsideWorktree`, which no longer has a cause, is removed (decision 0071 ruling 6)

#### Scenario: A nested repository whose store no mount shows (clarify Q47)

- **WHEN** a nested repository's git directory lies in the worktree, and its `objects` is a symlink naming a directory outside every mount the box makes
- **THEN** the box builds, mounts nothing of that repository, and refuses nothing on the store's account, since the store refusal holds for the operated repository alone
- **AND** the close check records the `objects` link and its target's identity

#### Scenario: A route beneath a read-write declared bind

- **WHEN** a nested gitfile's route resolves beneath a declared bind of mode `rw`
- **THEN** the box mounts nothing of the git directory it reaches beyond that bind
- **AND** a boxed edit to `fixture.observation` in that git directory’s `config` succeeds. Check the host bytes and the close refusal naming it

### Requirement: The box binds from handles and follows no seat-writable symlink

Every bind the box makes for this class beneath a seat-writable mount SHALL be made from a handle opened beneath its sealed source, following no symlink (U8k). A tmpfs, which bubblewrap takes only by path, SHALL be placed only on a path the box observed to hold no symlink. So bubblewrap SHALL never resolve a path that a seat could have re-pointed.

#### Scenario: The handles of the operated repository's pins

- **WHEN** the box's argv is built for each corpus layout the box builds
- **THEN** every bind of this class beneath the worktree, or beneath a writable git directory, is made from a handle the box holds, and none is path-based

### Requirement: In-box evidence states and checks its own preconditions

Use MS1’s inert inputs for direction writes. For each probe separate
the in-box result and host state from plain Git’s selection on the
independent control. Before crediting a successful change verify the
exact host bytes, mode or link text and destination as applicable. A
blocked change requires the specified denial and unchanged host state.
Use MS6’s launch counts and settlement checks for measured spans.

Every in-box test of this class SHALL assert the fixture state inside the box before each probe. Check existence and kind for existing paths. For creation cases assert the intended absence and the nearest existing parent’s kind, then verify the created paths on the host (clarify Q143, Q147). When a probe answers otherwise, the test SHALL print the box's mount entries for the probed paths. An `ENOENT` SHALL never be an accepted answer for a path the fixture made. The evidence SHALL record the runner of each in-box result, and say whether the `ENOENT`s that `a_box_cannot_rename_direction_parent_chains` measured at `15f516cb3e` (run 50321555167) are explained. If they are not, it SHALL say why the asserted precondition makes the box's claim hold regardless.

#### Scenario: A box that hides a probed path

- **WHEN** the box shows a probed path missing
- **THEN** the test fails on its precondition before any errno is read, naming the path and printing the box's mounts for it

### Requirement: A checkout whose store the box cannot serve is refused by the box

A boxed seat over a checkout whose git directory's `config`, or another leaf the box binds read-only, is a symlink SHALL keep the refusal the sealed reach makes at box build, unchanged by this change (U8k). git-new-workdir and Android `repo`'s classic form make such a checkout. That refusal predates rounds 17 to 19: the sealed reach already held `config` to one regular file when the crates split on 2026-12-01 (`170db98ecf`).

The box SHALL also refuse at build, typed and naming the symlink's canonical path, where the operated repository's git or common directory holds an `objects` or `refs` that is a symlink naming a directory no mount of the box shows, as `repo`'s current form makes. This refusal is new with this change (clarify Q47):

- **Why.** The seat's own Git uses those directories. In such a box its store dangles, so the box would build and every Git command of the commission would fail. By reading, the box at `d089a694b3` builds over the current form: besides the system directories and its own views, it mounts only the worktree and that git directory.
- **Its scope.** It SHALL hold for the operated repository's directories alone. For every other repository in scope the box mounts and refuses nothing, as the requirement above states, whatever that repository's `objects` or `refs` names.
- **How it is decided.** By one query over the mounts the box's own plan holds, once the plan is final, and by the close check's resolver (design DD12).

The box SHALL also refuse at build, typed and naming the directory's canonical path, where an alternates file of the operated repository's store names, recursively, an existing object directory that no mount of the box shows (clarify Q66):

- **Why.** It is the same failure: the seat's own Git cannot read the objects it borrows there, so `git status` and `git commit` fail.
- **Its remedy.** An alternate is only read, never written, so a declared read-only bind of that directory serves it, and so does `git repack -a -d` with `objects/info/alternates` removed. The guide SHALL name both. A private-common box shows the host's `objects` read-only for the private store's alternates, so the check reaches through it to any further alternate.
- **Its scope** is the operated repository's store, as above. An absent directory is left to Git, which meets it as it does outside the box.

Such checkouts SHALL arm and close clean for unboxed and container seats, and the guide SHALL name the box's refusals and their follow-up. Boxed support would mount another repository's object store and refs read-write into the box. That is decision 0138's shared-store question, for the operator to rule as a follow-up, and this change does not decide it.

#### Scenario: A boxed seat over a `--reference` clone whose mirror no mount shows (clarify Q66)

- **WHEN** a box is built for a seat over an operated `git clone --reference` of a mirror outside every mount the box makes, whose `objects/info/alternates` names the mirror's object directory
- **THEN** it refuses at build, typed, naming the mirror's canonical object directory
- **AND** with a declared read-only bind of that directory, the box builds, a boxed `git commit` exits zero, and the span's close is clean
- **AND** measured on Git 2.53.0, with the mirror moved away, `git status` in the clone failed with `fatal: bad object HEAD` and `git commit` with `fatal: could not parse HEAD`, each exit 128, and after `git repack -a -d` and the removal of the alternates file both succeeded

#### Scenario: An operated repository whose pinned leaf is a symlink (analyze Q82)

- **WHEN** a box is built over an operated repository whose `.git/info` is a symlink, or whose `.git/worktrees/<name>/commondir` is a symlink, as two corpus layouts beyond the floor are
- **THEN** it refuses at build by U8k's refusal of a symlinked leaf, naming that leaf, as it refuses git-new-workdir's `config`
- **AND** each layout's route is tested through the pins and through `Engine::drive`, where it arms

#### Scenario: A boxed seat over git-new-workdir

- **WHEN** a box is built for a seat over a git-new-workdir checkout
- **THEN** it refuses at build, as at `d089a694b3`, naming the checkout's `.git/config`
- **AND** an unboxed seat over the same checkout arms, commits and closes clean

#### Scenario: A boxed seat over `repo`'s current form

- **WHEN** a box is built for a seat over a `repo` project checkout whose `.git` is a symlink to `.repo/projects/<project>.git`, whose `objects` names `.repo/project-objects/`, outside every mount the box makes
- **THEN** it refuses at build, typed, naming the canonical `objects` symlink of the operated repository's git directory
- **AND** an unboxed seat over the same checkout arms, commits and closes clean

## Provenance

- `2026-12-19-1088-git-direction-routes` — folded 2026-12-21
