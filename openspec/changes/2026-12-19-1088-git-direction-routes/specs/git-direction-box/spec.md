## ADDED Requirements

### Requirement: The box pins each repository's own direction objects where the seat could write them

In the namespace workspace box, the following SHALL be pinned by a mount, wherever they exist when the box is built and lie at a host path the box shows the seat writable:

- **Every repository in scope:** its git or common directory, which Git writes, by a read-write self bind that makes it a mountpoint. Beneath it, these are read-only where they exist:
  - `config`, `config.worktree`, `commondir`, `gitdir` and `info/`;
  - every `worktrees/*/{commondir,config.worktree,gitdir}`.

  A leaf that is a symlink SHALL keep the refusal the box makes for it today, because each leaf is held to the type the box expects there (U8k).
- **Its default hooks directory, where it is a directory and not a symlink:** an empty tmpfs for the operated repository, and read-only for any other repository (decision 0164 ruling 4 and decision 0165 ruling 2, as amended).
- **Every gitfile:** by a read-only self bind.
- **Every pinned object's parent chain inside a writable mount:** self-bound before it.

The box SHALL pin nothing else of this class. The close check alone SHALL hold:

- every other route component: a directory that is no pinned object's parent, a symlink, and an absent path;
- every configuration-named object outside a git directory's leaves: an included file, a `core.hooksPath` directory, a template directory (clarify Q58), and a global or system configuration file;
- every `objects/info/alternates` file. Binding one would refuse any checkout whose `objects` is a symlink.

The mounts SHALL be ordered so that no later mount, a declared bind included, uncovers an earlier one. The box SHALL take the tree as the call that builds it finds it, by the resolver the close check uses, and not from the span's arm. So a later call's box SHALL pin a supported repository an earlier call in the span made, as it pins any repository in scope. That narrows what the later call can do and weakens no refusal.

#### Scenario: Pinned directories are immovable

- **WHEN** a boxed command renames or removes a nested git directory, a module git directory, or the parent of a pinned gitfile
- **THEN** it fails with `EBUSY` for a mountpoint, or `EXDEV` for a rename out of a bound parent, and the host directory is unchanged

#### Scenario: Direction leaves are read-only

- **WHEN** a boxed command writes a nested gitfile, or the `config` of a nested git directory or of a module git directory
- **THEN** it fails with `EROFS`, and the host file is unchanged

#### Scenario: Configuration-named worktree content stays writable (clarify Q3)

- **WHEN** `core.hooksPath = .githooks` names a tracked directory, and `include.path = ../tools/git.config` names a tracked file
- **THEN** the box emits no mount for `.githooks` or `tools/git.config`
- **AND** a boxed command that writes a hook into `.githooks`, or changes `tools/git.config`, succeeds, and the span's close refuses, naming the canonical path it wrote
- **AND** a boxed rewrite of every file in `.githooks` with the bytes and modes they had exits zero, and the span's close is clean

#### Scenario: A route directory that is no pinned object's parent (clarify Q10)

- **WHEN** a nested gitfile holds `gitdir: ../x/y/../../.git/modules/lib`
- **THEN** the box builds, and emits no mount for `x` or `x/y`
- **AND** a boxed command that replaces `x/y` with a symlink succeeds, and the span's close refuses, naming the canonical `x/y`

#### Scenario: Ordinary work in the box

- **WHEN** a boxed command runs `git add`, `git commit` and `git gc` in the operated repository and in an initialized submodule
- **THEN** each exits zero, and the span closes clean
- **AND** `git gc` reports the `info/refs` it cannot write beneath the read-only `info/`, and exits zero

#### Scenario: A boxed submodule initialization (clarify Q56)

- **WHEN** a boxed seat runs `git submodule update --init` for a gitlink the operator left uninitialized, in a box with or without a private common store
- **THEN** the command fails: `git submodule init` writes the operated repository's `config` by lock and rename before it clones, and that `config` is a read-only mount
- **AND** the host's `.git/config` is unchanged, no `.git/modules/lib` is made, and the span's close is clean
- **AND** this rests on reading the box at `d089a694b3`, and the in-box test asserts it on Linux CI

### Requirement: The box refuses what the arm refuses from the tree

The box's build SHALL walk the checkout as the arm walks it, by the same regions and the same two data questions of each repository with a region (`git-direction-close-check`), and SHALL ask Git nothing else. It SHALL refuse, with the arm's variant and canonical path, every shape of the arm's refusals 1, 2, 3, 5 and 6 that the close check's resolution finds in the tree as the call finds it, refusal 5 by each linked-worktree administration directory's `gitdir`. Every Git process it runs SHALL have the close check's deadline of 120 seconds and typed outcome, and every outcome but answered SHALL refuse the box, typed, naming the repository and the question. So a call cannot get a box over such a shape an earlier call in the span made, and the span's close refuses that shape as well.

Two judgments SHALL be the arm's alone:

- **Refusal 5's judgment of the operated repository's main worktree,** from Git's answers (clarify Q54, Q57). No call moves the main worktree without moving the common directory or changing its `config`. The close compares both, and the box shows that `config` read-only wherever it shows it.
- **Refusal 4 (clarify Q59).** It needs Git's answer to the arm's worktree question, which the box does not ask, and no second parser of Git's configuration exists. A nested repository whose worktree lies elsewhere, made by an earlier call, came into scope. One whose configuration a call changed is a changed record. So the span's close refuses either, and until then the box pins its git directory as any repository's.

#### Scenario: A linked worktree an earlier call added (clarify Q35)

- **WHEN** a seat's first boxed call in a span runs `git worktree add wt2` inside the worktree, and the seat's second call needs a box
- **THEN** the second box's build refuses with refusal 5, naming the canonical `wt2`
- **AND** the span's close refuses, naming the canonical `.git/worktrees/wt2`

#### Scenario: A symlink an earlier call made into a git directory (clarify Q19)

- **WHEN** a seat's boxed call creates in a walked directory a symlink `helpers` naming `.git/objects/x`, and the seat's next call needs a box
- **THEN** the box's build refuses with refusal 6, naming the canonical `helpers`

#### Scenario: A nested repository whose worktree lies elsewhere, made by an earlier call (clarify Q59)

- **WHEN** a seat's boxed call makes `vendor/y`, a nested repository whose `config` sets `core.worktree` to the operated toplevel, in a directory the walk enters, and the seat's next call needs a box
- **THEN** the box builds, pins `vendor/y/.git` and its leaves as any repository's, and asks Git only its two data questions
- **AND** the span's close refuses, naming the canonical `vendor/y/.git`, a repository that came into scope, and the next span's arm would refuse it with refusal 4

#### Scenario: A FIFO left by an earlier call (clarify Q2)

- **WHEN** a seat's boxed call leaves a FIFO named `.gitignore` in a walked directory, and the seat's next call needs a box
- **THEN** the box's build refuses with the typed deadline reason once the deadline passes, and does not wait without bound

### Requirement: The box mounts only on what exists, and never on or through a symlink

The box SHALL place a mount of this class only on a host path that exists when the box is built, has the type the mount expects (a directory for a self bind or a tmpfs, a regular file for a file bind), and is not a symlink. It SHALL create no file or directory on the host to mount on. A default hooks directory that is absent or a symlink SHALL get no mount. The close check holds what a seat can then do: create the directory, re-point the link, or change the directory the link names, wherever it lies.

#### Scenario: A symlinked default hooks directory outside the worktree (clarify Q4)

- **WHEN** the operated repository's `.git/hooks` is a symlink to an absolute directory outside every mount the box makes
- **THEN** the box builds, emits no mount for `.git/hooks`, and a boxed `git commit` exits zero and runs no hook
- **AND** the host's target directory is unchanged, and the span's close is clean

#### Scenario: A symlinked default hooks directory inside the worktree (clarify Q4)

- **WHEN** `.git/hooks` is a symlink to the tracked directory `../.githooks`
- **THEN** the box emits no mount for `.git/hooks` or `.githooks`, so the tracked hooks stay visible in the box
- **AND** a boxed write of `.githooks/post-index-change` succeeds, and the span's close refuses, naming it

#### Scenario: A default hooks directory that does not exist (clarify Q18)

- **WHEN** the box is built over an operated repository with no `.git/hooks`, and a module git directory made with `--template=`
- **THEN** the box builds, a boxed `true` exits zero, and no `hooks` directory exists on the host afterwards
- **AND** a boxed command that creates `.git/hooks/post-commit` succeeds, and the span's close refuses, naming the canonical `.git/hooks`

### Requirement: The box claims no pin a mount cannot make

The box SHALL emit no bind for a symlink, because mount(2), and so bubblewrap, follows a symlink at a mount's destination. A symlink on a route, and every entry a seat creates, SHALL be held by the close check. The box's documentation, decision 0166 and every test name SHALL say so, and none SHALL claim an immovability the mounts do not deliver.

#### Scenario: A symlinked nested `.git` re-pointed in the box (round 19, adversarial finding 3 and correctness finding 3)

- **WHEN** a boxed command removes a symlinked nested `lib/.git`, and links it to a copied git directory with a seat-written `config`
- **THEN** the box answers success, and the span's close refuses with `DirectionChanged`, naming the canonical `lib/.git`
- **AND** the in-box test asserts both answers

#### Scenario: No bind for a symlinked nested `.git`

- **WHEN** the box is built over a checkout whose `lib/.git` is a symlink to a git directory in an ignored directory of the worktree
- **THEN** its argv binds that git directory and its read-only leaves, and holds no bind whose source or destination is `lib/.git`
- **AND** the test that asserted `--ro-bind lib/.git lib/.git` is renamed for what it proves

### Requirement: What the box does not show the seat writable is neither bound nor refused

The box SHALL neither bind nor refuse a git directory, gitfile or default hooks directory that it shows the seat at no writable host path: one the box does not mount, mounts read-only, or shadows with a private store. The writable host paths SHALL be:

- the worktree's mount;
- the common directory's mount, where the box makes one;
- every declared bind of mode `rw`.

An overlay's writes go to its upper layer, not to the host, so an overlay is not a writable host path. An object of the pin table at a writable host path SHALL be pinned, never left alone. Beside the refusals it shares with the arm, decision 0164's and 1, 2, 3, 5 and 6, and its own Git questions' outcomes, the box SHALL refuse only these (clarify Q47, Q59, Q66):

- as U8k already does, a leaf that is a symlink, and a handle it cannot open beneath its sealed source as resolved;
- the operated repository's store, or an object directory its alternates name, that no mount shows, as the last requirement below states.

The close check SHALL record every route, whatever the box shows.

#### Scenario: A linked worktree's submodule in a private-common lane (round 19, correctness finding 2)

- **WHEN** a private-common lane (decision 0138) boxes a linked worktree whose initialized submodule's git directory is `<common>/worktrees/<name>/modules/<module>`
- **THEN** the box builds, the seat's Git reads and writes only the private store's copy, and `git -C lib status` succeeds there
- **AND** the host's module git directory is unchanged at the close, which is clean

#### Scenario: A route outside every mount (clarify Q47)

- **WHEN** a nested `vendor/x/.git` gitfile names a git directory outside every mount the box makes, as `git clone --separate-git-dir=/srv/git/x.git` makes it
- **THEN** the box builds, binds `vendor/x/.git` read-only, and neither binds that git directory nor refuses on its account, though Git in the box cannot use it
- **AND** the close check records the gitfile and walks that git directory
- **AND** `GitArmRefusal::NestedGitOutsideWorktree`, which no longer has a cause, is removed (decision 0071 ruling 6)

#### Scenario: A nested repository whose store no mount shows (clarify Q47)

- **WHEN** a nested repository's git directory lies in the worktree, and its `objects` is a symlink naming a directory outside every mount the box makes
- **THEN** the box builds, pins that git directory and its leaves, and refuses nothing on the store's account, since the store refusal holds for the operated repository alone
- **AND** the close check records the `objects` link and its target's identity

#### Scenario: A route beneath a read-write declared bind

- **WHEN** a nested gitfile's route resolves beneath a declared bind of mode `rw`
- **THEN** the git directory it reaches is pinned beneath that bind, from a handle opened beneath the bind's sealed source, its pins after that bind's mount

### Requirement: The box binds from handles and follows no seat-writable symlink

Every bind the box makes for this class beneath a seat-writable mount SHALL be made from a handle opened beneath its sealed source, following no symlink (U8k). A tmpfs, which bubblewrap takes only by path, SHALL be placed only on a path the box observed to hold no symlink. So bubblewrap SHALL never resolve a path that a seat could have re-pointed.

#### Scenario: The argv of every corpus layout

- **WHEN** the box's argv is built for each corpus layout the box builds
- **THEN** every bind of this class beneath the worktree, or beneath a writable git directory, is made from a handle the box holds, and none is path-based
- **AND** every tmpfs of this class lies on a path whose every component the box observed as a directory

### Requirement: The box and the close check treat the same routes

For every corpus layout the box builds, the box SHALL pin every one of the following that a manifest armed over the same tree records at a host path the box shows the seat writable:

- every git directory of a repository in scope, with its leaves, a held repository's included;
- every gitfile;
- every default hooks directory that is a directory.

The box SHALL pin nothing such a manifest does not record. That manifest is armed over the tree the box is built from, not the span's arm. The rest of a writable git directory's content, and every configuration-named object in the worktree, is held by the close check alone. The box and the close check SHALL read one resolution of the routes, and refuse the same shapes.

#### Scenario: Agreement over the corpus

- **WHEN** each corpus layout's box is built, and its manifest armed
- **THEN** every such object the manifest records at a writable host path is among the box's held handles, or under its tmpfs
- **AND** every handle the box holds for this class is one of an object the manifest records

#### Scenario: A module git directory an earlier call made (clarify Q56)

- **WHEN** the operator registered a submodule's `url` with `git submodule init` and never cloned it, a seat's first boxed call in a span runs `git submodule update`, making `.git/modules/lib` and `lib/.git`, and the seat's second call needs a box
- **THEN** the second box pins `.git/modules/lib` and its leaves, and `lib/.git` by a read-only self bind
- **AND** the span's close refuses, naming the canonical `.git/modules/lib`, a repository that came into scope, whatever the second call did with it
- **AND** measured on Git 2.53.0, after `git submodule init` alone, `git submodule update` wrote nothing to `.git/config`

### Requirement: In-box evidence states and checks its own preconditions

Every in-box test of this class SHALL assert, inside the box and before each probe, that the path it probes exists as its fixture made it. When a probe answers otherwise, the test SHALL print the box's mount entries for the probed paths. An `ENOENT` SHALL never be an accepted answer for a path the fixture made. The evidence SHALL record the runner of each in-box result, and say whether the `ENOENT`s that `a_box_cannot_rename_direction_parent_chains` measured at `15f516cb3e` (run 50321555167) are explained. If they are not, it SHALL say why the asserted precondition makes the box's claim hold regardless.

#### Scenario: A box that hides a probed path

- **WHEN** the box shows a probed path missing
- **THEN** the test fails on its precondition before any errno is read, naming the path and printing the box's mounts for it

### Requirement: A checkout whose store the box cannot serve is refused by the box

A boxed seat over a checkout whose git directory's `config`, or another leaf the box binds read-only, is a symlink SHALL keep the refusal the sealed reach makes at box build, unchanged by this change (U8k). git-new-workdir and Android `repo`'s classic form make such a checkout. That refusal predates rounds 17 to 19: the sealed reach already held `config` to one regular file when the crates split on 2026-12-01 (`170db98ecf`).

The box SHALL also refuse at build, typed and naming the symlink's canonical path, where the operated repository's git or common directory holds an `objects` or `refs` that is a symlink naming a directory no mount of the box shows, as `repo`'s current form makes. This refusal is new with this change (clarify Q47):

- **Why.** The seat's own Git uses those directories. In such a box its store dangles, so the box would build and every Git command of the commission would fail. By reading, the box at `d089a694b3` builds over the current form: besides the system directories and its own views, it mounts only the worktree and that git directory.
- **Its scope.** It SHALL hold for the operated repository's directories alone. For every other repository in scope, the box pins what it shows writable and leaves the rest alone, as the requirement above states, whatever that repository's `objects` or `refs` names.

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

#### Scenario: A boxed seat over git-new-workdir

- **WHEN** a box is built for a seat over a git-new-workdir checkout
- **THEN** it refuses at build, as at `d089a694b3`, naming the checkout's `.git/config`
- **AND** an unboxed seat over the same checkout arms, commits and closes clean

#### Scenario: A boxed seat over `repo`'s current form

- **WHEN** a box is built for a seat over a `repo` project checkout whose `.git` is a symlink to `.repo/projects/<project>.git`, whose `objects` names `.repo/project-objects/`, outside every mount the box makes
- **THEN** it refuses at build, typed, naming the canonical `objects` symlink of the operated repository's git directory
- **AND** an unboxed seat over the same checkout arms, commits and closes clean
