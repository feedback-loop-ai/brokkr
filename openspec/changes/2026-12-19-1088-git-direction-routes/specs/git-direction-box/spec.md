## ADDED Requirements

### Requirement: The box pins each route component a mount can pin, where the seat could write it

In the namespace workspace box, the following SHALL be pinned by a mount, wherever it exists when the box is built and lies at a host path the box shows the seat writable.

- **Every repository in scope:** its git or common directory, which Git writes, by a read-write self bind. Beneath it, these are read-only where they exist:
  - `config`, `config.worktree`, `commondir`, `gitdir` and `info/`;
  - every `worktrees/*/{commondir,config.worktree,gitdir}`.

  Its default hooks directory is an empty tmpfs for the operated repository. For any other repository in scope, it is read-only where it exists and an empty tmpfs where it does not.

  A leaf that is a symlink SHALL keep the refusal the box makes for it today, because each leaf is held to the type the box expects there (U8k).
- **Every gitfile:** by a read-only self bind.
- **Every file or directory that configuration names as an include or as a hooks directory:** the object its path resolves to, by a read-only bind. A symlink on that path is held by the close check.
- **Every pinned object's parent chain inside a writable mount:** self-bound before it.

The mounts SHALL be ordered so that no later mount uncovers an earlier one. An `objects/info/alternates` file is not pinned by the box: the close check records it, and binding it would refuse any checkout whose `objects` is a symlink.

#### Scenario: Pinned directories are immovable

- **WHEN** a boxed command renames or removes any of these:
  - a nested git directory, a bare repository in scope, or a module git directory;
  - the parent of a pinned gitfile, or of a pinned included file
- **THEN** it fails with `EBUSY` for a mountpoint, or `EXDEV` for a rename out of a bound parent, and the host directory is unchanged

#### Scenario: Direction files are read-only

- **WHEN** a boxed command writes any of these:
  - a nested gitfile, or a nested `config`;
  - an included configuration file in the worktree;
  - a file in a `core.hooksPath` directory in the worktree
- **THEN** it fails with `EROFS`, and the host file is unchanged

#### Scenario: A configured path through a symlink

- **WHEN** `core.hooksPath = .githooks`, and `.githooks` is a symlink to `tools/hooks` in the worktree
- **THEN** the box binds `tools/hooks` read-only, and emits no bind for `.githooks`
- **AND** a boxed command that re-points `.githooks` succeeds, and the span's close refuses, naming the canonical `.githooks`

#### Scenario: A leaf that is a symlink

- **WHEN** a nested repository's `info` is a symlink
- **THEN** the box refuses, typed and naming it, as it does at `d089a694b3`

#### Scenario: Ordinary work in the box

- **WHEN** a boxed command runs `git add`, `git commit` and `git gc` in the operated repository and in an initialized submodule
- **THEN** each exits zero, and the span closes clean
- **AND** `git gc` reports the `info/refs` it cannot write beneath the read-only `info/`, and exits zero: measured on Git 2.53.0 with a non-writable `info/`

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

The box SHALL neither bind nor refuse a route component or direction source that it shows the seat at no writable host path: one the box does not mount, mounts read-only, or shadows with a private store. A component beneath a read-write declared bind SHALL be pinned as this capability requires, or refuse; it SHALL NOT be left alone. A component the box shows writable, which is not a symlink and which no mount can pin, SHALL refuse the box with a typed reason naming its canonical path. The close check SHALL record every route, whatever the box shows.

#### Scenario: A linked worktree's submodule in a private-common lane (round 19, correctness finding 2)

- **WHEN** a private-common lane (decision 0138) boxes a linked worktree whose initialized submodule's git directory is `<common>/worktrees/<name>/modules/<module>`
- **THEN** the box builds
- **AND** the seat's Git in the box reads and writes only the private store's copy, and `git -C lib status` succeeds there
- **AND** the host's module git directory is unchanged at the close, which is clean

#### Scenario: A route outside every mount

- **WHEN** a nested gitfile's route resolves to a git directory outside every mount the box makes
- **THEN** the box builds without binding that directory, and the close check records it

#### Scenario: A route beneath a read-write declared bind

- **WHEN** a nested gitfile's route resolves beneath a declared bind of mode `rw`
- **THEN** the git directory it reaches is pinned beneath that bind, or the box refuses typed, naming it; it is never left writable unpinned

### Requirement: The box binds from handles and follows no seat-writable symlink

Every bind the box makes for this class beneath a seat-writable mount SHALL be made from a handle opened beneath its sealed source, following no symlink (U8k). So bubblewrap SHALL never resolve a path that a seat could have re-pointed.

#### Scenario: The argv of every corpus layout

- **WHEN** the box's argv is built for each corpus layout the box builds
- **THEN** every mount of this class beneath the worktree, or beneath a writable git directory, is made from a handle the box holds, and none is path-based

### Requirement: The box and the close check treat the same routes

For every corpus layout the box builds, the box SHALL pin, as this capability requires, every one of the following that the close check records at a host path the box shows the seat writable, and that is not a symlink:

- every git directory;
- every gitfile;
- every configuration-named file and hooks directory.

The box SHALL pin nothing the close check does not record. The rest of a writable git directory's content is held by the close check alone. The box and the close check SHALL read one resolution of the routes.

#### Scenario: Agreement over the corpus

- **WHEN** each corpus layout's box is built, and its manifest armed
- **THEN** every such object the manifest records at a writable host path is among the box's held handles
- **AND** every handle the box holds for this class is one of an object the manifest records

### Requirement: In-box evidence states and checks its own preconditions

Every in-box test of this class SHALL assert, inside the box and before each probe, that the path it probes exists as its fixture made it. When a probe answers otherwise, the test SHALL print the box's mount entries for the probed paths. An `ENOENT` SHALL never be an accepted answer for a path the fixture made.

The evidence SHALL record which runner each in-box result came from. It SHALL also say whether the `ENOENT`s that `a_box_cannot_rename_direction_parent_chains` measured at `15f516cb3e` (run 50321555167) are explained. If they are not, it SHALL say why the asserted precondition makes the box's claim hold regardless.

#### Scenario: A box that hides a probed path

- **WHEN** the box shows a probed path missing
- **THEN** the test fails on its precondition before any errno is read, naming the path and printing the box's mounts for it

### Requirement: A git directory whose `config` is a symlink keeps the box's refusal

A boxed seat over a checkout whose git directory's `config` is a symlink, as git-new-workdir and Android `repo` make, SHALL keep the refusal the sealed reach makes today at box build because `config` is not one regular file (U8k), unchanged by this change. Such a checkout SHALL arm and close clean for unboxed and container seats. The guide SHALL name the box's refusal and its follow-up.

#### Scenario: A boxed seat over git-new-workdir

- **WHEN** a box is built for a seat over a git-new-workdir checkout
- **THEN** it refuses at build, as at `d089a694b3`, naming the checkout's `.git/config`
- **AND** an unboxed seat over the same checkout arms, commits and closes clean
