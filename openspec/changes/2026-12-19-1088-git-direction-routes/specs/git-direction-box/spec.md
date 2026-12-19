## ADDED Requirements

### Requirement: The box pins each repository's own direction objects where the seat could write them

In the namespace workspace box, the following SHALL be pinned by a mount, wherever they exist when the box is built and lie at a host path the box shows the seat writable:

- **Every repository in scope:** its git or common directory, which Git writes, by a read-write self bind, which makes it a mountpoint. Beneath it, these are read-only where they exist:
  - `config`, `config.worktree`, `commondir`, `gitdir` and `info/`;
  - every `worktrees/*/{commondir,config.worktree,gitdir}`.

  A leaf that is a symlink SHALL keep the refusal the box makes for it today, because each leaf is held to the type the box expects there (U8k).
- **Its default hooks directory, where it is a directory and not a symlink:** an empty tmpfs for the operated repository, and read-only for any other repository, as decision 0164 ruling 4 and decision 0165 ruling 2 say once amended (`git-direction-class`).
- **Every gitfile:** by a read-only self bind.
- **Every pinned object's parent chain inside a writable mount:** self-bound before it.

The box SHALL pin nothing else of this class. The close check alone SHALL hold:

- every other route component: a directory that is no pinned object's parent, a symlink, and an absent path;
- every configuration-named object outside a git directory's leaves: an included file, a `core.hooksPath` directory, and a global or system configuration file, a location `GIT_CONFIG_SYSTEM` names included;
- every `objects/info/alternates` file. Binding one would refuse any checkout whose `objects` is a symlink.

The mounts SHALL be ordered so that no later mount, a declared bind included, uncovers an earlier one.

The box SHALL take the tree as the call that builds it finds it, by the resolver the close check uses (`git-direction-close-check`), and not from the span's arm. So a later call's box SHALL pin a repository an earlier call in the same span made, a linked worktree added inside the checkout included, as it pins any repository in scope. The span's close refuses or allows that repository by its own rules. Pinning it narrows what the later call can do, and weakens no refusal; that call cannot remove what the box pins.

#### Scenario: Pinned directories are immovable

- **WHEN** a boxed command renames or removes any of these:
  - a nested git directory, a bare repository in scope, or a module git directory;
  - the parent of a pinned gitfile
- **THEN** it fails with `EBUSY` for a mountpoint, or `EXDEV` for a rename out of a bound parent, and the host directory is unchanged

#### Scenario: Direction leaves are read-only

- **WHEN** a boxed command writes a nested gitfile, or the `config` of a nested git directory, of a module git directory or of a bare repository in scope
- **THEN** it fails with `EROFS`, and the host file is unchanged

#### Scenario: Configuration-named worktree content stays writable (clarify Q3)

- **WHEN** `core.hooksPath = .githooks` names a tracked directory, and `include.path = ../tools/git.config` names a tracked file
- **THEN** the box emits no mount for `.githooks` or `tools/git.config`
- **AND** a boxed command that writes a hook into `.githooks`, or changes `tools/git.config`, succeeds, and the span's close refuses, naming the canonical path it wrote
- **AND** a boxed `git switch` to a branch whose `.githooks/pre-commit` differs exits zero, and the span's close refuses, naming that file
- **AND** a boxed rewrite of every file in `.githooks` with the bytes and modes they had exits zero, and the span's close is clean

#### Scenario: A configured path through a symlink

- **WHEN** `core.hooksPath = .githooks`, and `.githooks` is a symlink to `tools/hooks` in the worktree
- **THEN** the box emits no mount for `.githooks` or `tools/hooks`
- **AND** a boxed command that re-points `.githooks` succeeds, and the span's close refuses, naming the canonical `.githooks`

#### Scenario: A route directory that is no pinned object's parent (clarify Q10)

- **WHEN** a nested gitfile holds `gitdir: ../x/y/../../.git/modules/lib`
- **THEN** the box builds, and emits no mount for `x` or `x/y`
- **AND** a boxed command that replaces `x/y` with a symlink succeeds, and the span's close refuses, naming the canonical `x/y`

#### Scenario: A leaf that is a symlink

- **WHEN** a nested repository's `info` is a symlink
- **THEN** the box refuses, typed and naming it, as it does at `d089a694b3`

#### Scenario: Ordinary work in the box

- **WHEN** a boxed command runs `git add`, `git commit` and `git gc` in the operated repository and in an initialized submodule
- **THEN** each exits zero, and the span closes clean
- **AND** `git gc` reports the `info/refs` it cannot write beneath the read-only `info/`, and exits zero: measured on Git 2.53.0 with a non-writable `info/`

### Requirement: The box mounts only on what exists, and never on or through a symlink

The box SHALL place a mount of this class only on a host path that exists when the box is built, has the type the mount expects (a directory for a self bind or a tmpfs, a regular file for a file bind), and is not a symlink. It SHALL create no file or directory on the host to mount on.

A default hooks directory that is absent or a symlink SHALL get no mount. The close check holds what a seat can then do: create the directory, re-point the link, or change the directory the link names, wherever it lies. Inside the box, such a link resolves to whatever the box shows at its target, or to nothing.

#### Scenario: A symlinked default hooks directory outside the worktree (clarify Q4)

- **WHEN** the operated repository's `.git/hooks` is a symlink to an absolute directory outside every mount the box makes
- **THEN** the box builds, and emits no mount for `.git/hooks`
- **AND** inside the box the link names nothing, and a boxed `git commit` exits zero and runs no hook
- **AND** the host's target directory is unchanged, and the span's close is clean
- **AND** at `d089a694b3` the box's `--tmpfs` on that link would fail the box with an untyped error; this rests on reading bubblewrap's `ensure_dir` and mount(2), which follow the link, and was not measured

#### Scenario: A symlinked default hooks directory inside the worktree (clarify Q4)

- **WHEN** `.git/hooks` is a symlink to the tracked directory `../.githooks`
- **THEN** the box emits no mount for `.git/hooks` or `.githooks`, so the tracked hooks stay visible in the box and a boxed `git status` shows none of them deleted
- **AND** a boxed write of `.githooks/post-index-change` succeeds, and the span's close refuses, naming it

#### Scenario: A default hooks directory that does not exist (clarify Q18)

- **WHEN** the box is built over an operated repository with no `.git/hooks`, a tracked bare repository with no `hooks`, and a module git directory made with `--template=`
- **THEN** the box builds, and a boxed `true` exits zero
- **AND** no `hooks` directory exists on the host afterwards, and the span's close is clean
- **AND** a boxed command that creates `.git/hooks/post-commit` succeeds, and the span's close refuses, naming the canonical `.git/hooks`

### Requirement: The box's own Git questions have the close check's deadline

The box's build asks Git about the checkout: its directories, and its nested entries through the index and ignored paths of each repository that answers for a region, as the walk asks them, taking each question's outcome as the walk does (`git-direction-class`). It settles which nested repository answers for its region as the arm does, by the same route question under the engine's environment (`git-direction-close-check`), so it walks as a manifest armed over its tree walks. A seat's earlier call in the same span may have left a FIFO in that checkout's data. So every Git process the box's build runs SHALL have the deadline of `git-direction-close-check`, 120 seconds, and one that reaches it SHALL refuse the box, typed, naming the repository and the question.

#### Scenario: A FIFO left by an earlier call (clarify Q2)

- **WHEN** a seat's boxed call leaves a FIFO named `.gitignore` in a walked directory, and the seat's next call needs a box
- **THEN** the box's build refuses with the typed deadline reason once the deadline passes, and does not wait without bound
- **AND** the span's close then refuses the same way, as `git-direction-close-check` requires

### Requirement: The box claims no pin a mount cannot make

The box SHALL emit no bind for a symlink, because mount(2), and so bubblewrap, follows a symlink at a mount's destination. A symlink on a route, and every entry a seat creates, SHALL be held by the close check. The box's documentation, decision 0166 and every test name SHALL say so, and none SHALL claim an immovability the mounts do not deliver.

#### Scenario: A symlinked nested `.git` re-pointed in the box (round 19, adversarial finding 3 and correctness finding 3)

- **WHEN** a boxed command removes a symlinked nested `lib/.git`, and links it to a copied git directory with a seat-written `config`
- **THEN** the box answers success
- **AND** the span's close then refuses with `DirectionChanged`, naming the canonical `lib/.git`
- **AND** the in-box test asserts both answers

#### Scenario: The reported gitfile route re-pointed in the box (round 19, adversarial finding 1)

- **WHEN** a boxed command re-points the in-worktree symlink `mods` on a submodule's gitfile route
- **THEN** the box answers success, and the span's close refuses, naming the canonical `mods`

#### Scenario: No bind for a symlinked nested `.git`

- **WHEN** the box is built over a checkout whose `lib/.git` is a symlink to an in-worktree git directory
- **THEN** its argv binds that git directory and its read-only leaves, and holds no bind whose source or destination is `lib/.git`
- **AND** the test that asserted `--ro-bind lib/.git lib/.git` is renamed for what it proves, the binds of the resolved git directory

### Requirement: What the box does not show the seat writable is neither bound nor refused

The box SHALL neither bind nor refuse a git directory, gitfile or default hooks directory that it shows the seat at no writable host path. That means one the box does not mount, mounts read-only, or shadows with a private store. The writable host paths SHALL be:

- the worktree's mount;
- the common directory's mount, where the box makes one;
- every declared bind of mode `rw`.

An overlay's writes go to its upper layer, not to the host, so an overlay is not a writable host path. An object of the pin table at a writable host path SHALL be pinned, never left alone. The box SHALL refuse only as U8k already does: a leaf that is a symlink, and a handle it cannot open beneath its sealed source as resolved. The close check SHALL record every route, whatever the box shows.

#### Scenario: A linked worktree's submodule in a private-common lane (round 19, correctness finding 2)

- **WHEN** a private-common lane (decision 0138) boxes a linked worktree whose initialized submodule's git directory is `<common>/worktrees/<name>/modules/<module>`
- **THEN** the box builds
- **AND** the seat's Git in the box reads and writes only the private store's copy, and `git -C lib status` succeeds there
- **AND** the host's module git directory is unchanged at the close, which is clean

#### Scenario: A route outside every mount

- **WHEN** a nested gitfile's route resolves to a git directory outside every mount the box makes
- **THEN** the box builds without binding that directory, and the close check records it
- **AND** `GitArmRefusal::NestedGitOutsideWorktree`, which no longer has a cause, is removed (decision 0071 ruling 6)

#### Scenario: A route beneath a read-write declared bind

- **WHEN** a nested gitfile's route resolves beneath a declared bind of mode `rw`
- **THEN** the git directory it reaches is pinned beneath that bind, from a handle opened beneath the bind's sealed source, and its pins come after that bind's mount
- **AND** it is never left writable and unpinned

### Requirement: The box binds from handles and follows no seat-writable symlink

Every bind the box makes for this class beneath a seat-writable mount SHALL be made from a handle opened beneath its sealed source, following no symlink (U8k). A tmpfs, which bubblewrap takes only by path, SHALL be placed only on a path the box observed to hold no symlink. So bubblewrap SHALL never resolve a path that a seat could have re-pointed.

#### Scenario: The argv of every corpus layout

- **WHEN** the box's argv is built for each corpus layout the box builds
- **THEN** every bind of this class beneath the worktree, or beneath a writable git directory, is made from a handle the box holds, and none is path-based
- **AND** every tmpfs of this class lies on a path whose every component the box observed as a directory

### Requirement: The box and the close check treat the same routes

For every corpus layout the box builds, the box SHALL pin, as this capability requires, every one of the following that a manifest armed over the same tree records at a host path the box shows the seat writable:

- every git directory of a repository in scope, with its leaves: a repository the walk reaches through a symlink it follows, one it finds at an ancestor it tests, and a held repository included;
- every gitfile, that of a linked worktree the operator keeps in a directory Git ignores included;
- every default hooks directory that is a directory.

The box SHALL pin nothing such a manifest does not record. That manifest is armed over the tree the box is built from, not the span's arm, which predates the span's earlier calls. The rest of a writable git directory's content, and every configuration-named object in the worktree, is held by the close check alone. The box and the close check SHALL read one resolution of the routes.

#### Scenario: A repository the walk reaches through a symlink (clarify Q19)

- **WHEN** a walked directory holds a symlink `helpers` to `.git/objects/x`, which holds a repository when the box is built
- **THEN** the box pins that repository's git directory and its leaves, as it pins any repository in scope at a writable host path
- **AND** the box binds nothing at `helpers`, a symlink
- **AND** where `helpers` names `.git/objects/x/y` instead, and the repository lies at `.git/objects/x`, an ancestor the walk tests, the box pins it the same way (clarify Q28)

#### Scenario: A repository an earlier call made (clarify Q35)

- **WHEN** a seat's first boxed call in a span runs `git worktree add wt2` inside the worktree, and the seat's second call needs a box
- **THEN** the second box pins `wt2/.git` by a read-only self bind, and the leaves of `.git/worktrees/wt2` read-only, as it pins any repository in scope
- **AND** the span's close refuses, naming the canonical `.git/worktrees/wt2`, whatever the second call did beside them

#### Scenario: A linked worktree the operator keeps in an ignored directory (clarify Q41)

- **WHEN** the box is built over a checkout holding the operator's linked worktree `.worktrees/feature`, which `.gitignore` names
- **THEN** the box pins `.worktrees/feature/.git` by a read-only self bind, after self binds of `.worktrees` and `.worktrees/feature`, and the leaves of `.git/worktrees/feature` read-only
- **AND** a boxed rewrite of that gitfile fails with `EROFS`, and the host file is unchanged
- **AND** a boxed write of a hook into `.worktrees/feature/.githooks`, which a relative `core.hooksPath` names, succeeds, and the span's close refuses, naming it

#### Scenario: Agreement over the corpus

- **WHEN** each corpus layout's box is built, and its manifest armed
- **THEN** every such object the manifest records at a writable host path is among the box's held handles, or under its tmpfs
- **AND** every handle the box holds for this class is one of an object the manifest records

### Requirement: In-box evidence states and checks its own preconditions

Every in-box test of this class SHALL assert, inside the box and before each probe, that the path it probes exists as its fixture made it. When a probe answers otherwise, the test SHALL print the box's mount entries for the probed paths. An `ENOENT` SHALL never be an accepted answer for a path the fixture made.

The evidence SHALL record which runner each in-box result came from. It SHALL also say whether the `ENOENT`s that `a_box_cannot_rename_direction_parent_chains` measured at `15f516cb3e` (run 50321555167) are explained. If they are not, it SHALL say why the asserted precondition makes the box's claim hold regardless.

#### Scenario: A box that hides a probed path

- **WHEN** the box shows a probed path missing
- **THEN** the test fails on its precondition before any errno is read, naming the path and printing the box's mounts for it

### Requirement: A git directory whose `config` is a symlink keeps the box's refusal

A boxed seat over a checkout whose git directory's `config` is a symlink, as git-new-workdir and Android `repo` make, SHALL keep the refusal the sealed reach makes at box build because `config` is not one regular file (U8k), unchanged by this change. Such a checkout SHALL arm and close clean for unboxed and container seats. The guide SHALL name the box's refusal and its follow-up.

That refusal predates rounds 18 and 19: the sealed reach already held `config` to one regular file when the crates split on 2026-12-01 (`170db98ecf`). The commission asks that runs not park because a checkout uses these layouts, and this change holds that for every boundary the layouts worked under before. Boxed support would mount another repository's object store and refs read-write into the box, which is decision 0138's shared-refs question. It is the operator's to rule as a follow-up, and this change does not decide it.

#### Scenario: A boxed seat over git-new-workdir

- **WHEN** a box is built for a seat over a git-new-workdir checkout
- **THEN** it refuses at build, as at `d089a694b3`, naming the checkout's `.git/config`
- **AND** an unboxed seat over the same checkout arms, commits and closes clean
