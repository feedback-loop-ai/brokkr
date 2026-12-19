## ADDED Requirements

### Requirement: The arm records every route and everything it reaches

At a span's arm, the direction manifest SHALL record the following, for every repository in scope.

- **Every route component:**
  - a directory, by its device and inode;
  - a regular file, by its bytes' digest and its executable bit;
  - a symlink, by its link and its target's identity, and a regular target also by its digest;
  - a special file, by its type;
  - a path a route names that does not exist, as absent.
- **The resolution of every route:** the canonical path and identity of the object the route reaches.
- **The direction content of every git and common directory in scope:** walked as an administrative directory under its own budget, wherever it lies, including beneath a subtree the walk otherwise skips as data.
- **The direction content of every hooks directory in scope:** walked whole.

Only a span's arm SHALL record the manifest and only its close SHALL check it, as decision 0165 rules.

#### Scenario: The route of a gitfile through an in-worktree symlink

- **WHEN** a span arms over a checkout whose `lib/.git` holds `gitdir: ../mods/lib`, and whose `mods` is a symlink naming `.git/modules`
- **THEN** the manifest records `mods` by its link `.git/modules` and its target directory's identity
- **AND** the manifest records `lib/.git` by its bytes, and the route's resolution as `.git/modules/lib` with that directory's identity

#### Scenario: A git directory beneath a skipped subtree

- **WHEN** a route reaches a git directory that lies beneath `objects/`, `refs/` or another subtree the walk skips as data
- **THEN** that directory is walked as a git directory under its own budget, and its `config` and its hooks are recorded

#### Scenario: A route names a path that does not exist

- **WHEN** a configuration file includes a path that does not exist, or a gitfile, a `commondir` or a `core.hooksPath` names one
- **THEN** the manifest records that path as absent, so a seat that creates it changes a recorded object

### Requirement: The close resolves every route again and refuses any change, naming the canonical path

At the span's close, the manifest SHALL be observed again by the same resolution. That observation SHALL read no file through a symlink it does not record, and SHALL open no file that can block.

The close SHALL refuse with `GitPinError::DirectionChanged` when any of the following holds. The two cases decision 0164 already refuses keep their own refusals: a change to the operated repository's own `.git` entry (`EntryChanged`), and a `.git` entry that appears between the operated directory and the toplevel (`NearerGit`).

- a recorded object was added, removed, retyped, re-pointed or changed;
- a route resolves to another object;
- a repository came into scope.

The refusal SHALL name the canonical path of the first component found changed. The changes the data and ordinary-work requirements allow SHALL NOT refuse. A change to a recorded object SHALL be reported before an addition. The canonical path of a symlink SHALL be its parent's canonical path joined with its own name, so the refusal names the link and not its target.

#### Scenario: The reported gitfile route, re-pointed (round 19, adversarial finding 1)

- **WHEN**, after arm, a seat copies `.git/modules/lib` to `.git/objects/evil/lib`, sets `core.worktree` and `core.fsmonitor` in the copy, and re-points `mods` to `.git/objects/evil`
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `mods`
- **AND** it refuses so through `GitPins::verify_entry`, and through `Engine::drive` for an unboxed `ContainsWork` seat and an unboxed `AllGate` seat, whose evidence carries `{"direction_changed": "<canonical mods>"}`
- **AND** no engine read writes the marker in the submodule's worktree, `lib/M`

#### Scenario: A `commondir` routed through an in-worktree symlink

- **WHEN** a module git directory's `commondir` names its common directory through a symlink in the worktree
- **AND**, after arm, a seat re-points that symlink to a directory beneath a pinned root, holding a copied common directory with a seat-written `config`
- **THEN** the close refuses with `DirectionChanged`, naming the canonical symlink

#### Scenario: A route directory replaced by a symlink

- **WHEN**, after arm, a seat renames a directory on a route aside and puts in its place a symlink to an equal copy
- **THEN** the close refuses, naming the directory's canonical path, though every byte the route reaches is equal

#### Scenario: A repository comes into scope

- **WHEN**, after arm, a seat creates in a walked directory a `.git` directory, gitfile or symlink in any ASCII case, or a bare repository
- **THEN** the close refuses, naming the new entry's canonical path

#### Scenario: A file that configuration names is changed

- **WHEN**, after arm, a seat writes the file an `include.path` names, or adds or changes an entry in the `core.hooksPath` directory
- **THEN** the close refuses, naming that file

### Requirement: The arm checks its own resolution against Git's

At arm, the manifest SHALL ask the host's Git, for every repository in scope that Git reads, for:

- its git directory, common directory and worktree;
- its hooks directory;
- its configuration files, with their origins;
- its include paths and its alternates.

It SHALL ask as the operator's plain Git would run there:

- with the configuration scopes the engine's own environment presents;
- with every program-running key pinned off;
- with discovery bounded at the repository's entry.

Every destination Git reports SHALL be one the manifest records, wherever it lies; that includes a system or global configuration file, and every path such a file names. One it does not record SHALL refuse the arm with a typed reason naming the destination and the repository's entry. The manifest MAY record more than Git reports, and SHALL NOT record less. A repository Git refuses to read because of its ownership SHALL be recorded by the manifest's own resolution alone. The close SHALL ask Git for no route.

#### Scenario: A resolver that misses a route

- **WHEN** the manifest's resolution omits a destination Git reports, as a mutation that drops include paths from the resolver would make it
- **THEN** the arm refuses, typed and naming the destination, and the span does not arm unchecked

#### Scenario: Every ordinary layout agrees with Git

- **WHEN** each layout of the measurement corpus arms
- **THEN** every destination Git reports there is recorded, and the arm succeeds

#### Scenario: Configuration from the engine's own environment

- **WHEN** the global configuration the engine's environment presents includes a file inside the worktree
- **THEN** the arm records that file, and the close refuses a seat's change to it

#### Scenario: Configuration in the operator's home

- **WHEN** the global configuration the engine's environment presents names a hooks directory in that home, and a container-boundary seat, which shares the container user's files, writes a hook there
- **THEN** the arm recorded that directory, and the close refuses, naming the hook
- **AND** an operator who edits their own global configuration during a span sees the same refusal, naming the file, which is the cost the change accepts

### Requirement: Data Git writes in ordinary work is skipped by its name, a symlink included

Within a git or common directory, the walk SHALL skip as data exactly:

- **the directories** `objects/` (except its `info/alternates`), `refs/`, `logs/`, `rr-cache/`, `sequencer/`, `rebase-merge/`, `rebase-apply/`, `lfs/objects/` and `lfs/tmp/`;
- **the files** `packed-refs`, `index`, `HEAD`, `ORIG_HEAD`, `COMMIT_EDITMSG`, `AUTO_MERGE`, `FETCH_HEAD`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `SQUASH_MSG`, `gc.pid`, `gc.log` and `info/refs`;
- every file whose name begins `MERGE_`, `REBASE_` or `BISECT_`;
- every `*.lock` file.

An entry with one of those names that is a symlink SHALL be recorded by its link alone, and, where its target is a directory, also by that directory's identity. Its target SHALL NOT be walked. A directory SHALL never match a file's name on the list, nor a file a directory's.

Every `objects/info/alternates` file of an object directory in scope SHALL be recorded. So SHALL the route and identity of every directory it names, and, recursively, their own alternates files. The objects those directories hold are data.

#### Scenario: A git-new-workdir checkout (round 19, adversarial finding 2 and correctness finding 1)

- **WHEN** a git-new-workdir checkout arms; its `.git` holds symlinks to the original repository's `config`, `refs`, `logs/refs`, `objects`, `info`, `hooks`, `packed-refs`, `remotes`, `rr-cache` and `svn`
- **AND** the object store holds at least 600 loose objects and a pack over 1 MiB
- **AND** an ordinary `git add` and `git commit` run in it
- **THEN** the arm records `objects`, `refs` and `packed-refs` by their links (and the two directories' identities) without walking them
- **AND** no cap refuses, and the close is clean

#### Scenario: An Android `repo` checkout

- **WHEN** a `repo` project checkout arms; its `.git` symlinks `objects`, through `.repo/projects/<project>.git/objects`, to `.repo/project-objects/<project>.git/objects`, and also symlinks `refs`, `logs`, `packed-refs`, `config`, `hooks` and `info`
- **AND** it holds the same object store, and a commit runs in it
- **THEN** the close is clean

#### Scenario: A symlinked data name re-pointed

- **WHEN**, after arm, a seat re-points the `objects` symlink of such a checkout
- **THEN** the close refuses, naming the canonical `objects` symlink

#### Scenario: Packed refs rewritten through a symlink

- **WHEN** `git pack-refs` rewrites the file a symlinked `packed-refs` names
- **THEN** the close is clean: Git replaced the target by lock and rename, and the link is unchanged

#### Scenario: A rerere resolution

- **WHEN** rerere records a conflict resolution in `rr-cache/`
- **THEN** the close is clean

#### Scenario: An alternate added

- **WHEN**, after arm, a seat writes an `objects/info/alternates` file naming a directory in the worktree
- **THEN** the close refuses, naming the canonical alternates file

#### Scenario: A data name on the wrong type

- **WHEN** a directory named `index`, or `FETCH_HEAD.lock`, holds a file
- **THEN** the walk records the directory and the file

### Requirement: Ordinary Git work and this repository's own new worktrees close clean

Beside data, the close SHALL allow only:

- a changed gitlink object id, for a nested `.git` entry and git directory that are otherwise unchanged;
- a new linked-worktree administration directory under `worktrees/`, whose `commondir` resolves to this repository's common directory and whose `gitdir` names a gitfile that resolves back to it;
- a new `.git` gitfile in a walked directory, where it is the gitfile such a new administration directory names.

Every other added or removed repository SHALL refuse, as SHALL every added or removed gitlink at a nested entry and every added or removed worktree administration directory.

#### Scenario: A worktree added outside the worktree

- **WHEN** an unboxed seat runs `git worktree add ../other`
- **THEN** the close is clean

#### Scenario: A worktree added inside the worktree

- **WHEN** a boxed or unboxed seat runs `git worktree add wt2` inside the worktree
- **THEN** the close is clean, since the new `wt2/.git` is the gitfile its new administration directory names

#### Scenario: A worktree added outside the box

- **WHEN** a boxed seat runs `git worktree add ../other`, a path outside every mount the box makes on the host
- **THEN** one of two things happens:
  - Git fails inside the box, and nothing changes on the host;
  - the new administration directory reaches the host with a `gitdir` that resolves back through no gitfile there, and the close refuses, naming it.
- **AND** in neither case does a close pass an administration directory that does not point back

#### Scenario: A submodule's commit moves

- **WHEN** a submodule's checked-out commit changes and the superproject commits the gitlink
- **THEN** the close is clean

#### Scenario: A submodule the operator had not initialized

- **WHEN** a seat initializes a submodule the operator had not, creating its module git directory and its `.git` gitfile
- **THEN** the close refuses, naming the new entry, since a repository came into scope

#### Scenario: Another worktree removed

- **WHEN** a seat removes another worktree's administration directory
- **THEN** the close refuses, naming it

### Requirement: Caps are per git directory and refuse typed

Each git directory in scope SHALL have its own budget of 512 recorded entries and 8 MiB hashed, with 1 MiB per file. The git directories in scope are:

- the operated repository's git and common directories;
- each module git directory;
- each linked-worktree administration directory;
- each nested or bare repository.

So SHALL each hooks directory in scope that lies outside every git directory.

A budget exceeded SHALL refuse the arm, naming the path, with `DirectionManifestTooLarge`, `DirectionManifestBytesTooLarge` or `DirectionEntryTooLarge`. A symlinked data name SHALL count one entry and no bytes.

#### Scenario: Many submodules

- **WHEN** a checkout with 24 initialized submodules, one with a slashed name, arms, commits and closes
- **THEN** the arm and the close are clean

#### Scenario: A flood in one module

- **WHEN** one module git directory holds more than 512 recorded entries
- **THEN** the arm refuses with `DirectionManifestTooLarge`, naming a path in that module

#### Scenario: A sparse file

- **WHEN** a recorded file is a 1 TiB sparse file
- **THEN** the arm refuses with `DirectionEntryTooLarge`, on the file's size and before a byte is read

### Requirement: Every refusal is typed and names a canonical path

Every refusal at arm or close SHALL be a typed variant (decision 0071 ruling 8) carrying the canonical path of what it names, and the journal's evidence SHALL carry the same path. Tests SHALL compare against canonical paths.

#### Scenario: A macOS temporary directory

- **WHEN** `refuse_primary_commondir` refuses a directory under macOS's `/var/folders`, which is a symlink to `/private/var/folders`
- **THEN** the refusal names `/private/var/folders/…/commondir`
- **AND** `pins_public_entry_points_cover_bare_expected_dirs_and_commondir_refusals` expects that canonical path

#### Scenario: Evidence and refusal agree

- **WHEN** a close refuses on a nested route
- **THEN** the evidence's `direction_changed` path equals the path in the refusal

### Requirement: An unboxed seat's close check is defence in depth

A seat without a boundary SHALL receive the same arm and close checks, and the same refusals, as a boxed seat. Under the operator's ruling of 2026-12-18 that seat is already the operator. A finding against its check is therefore defence in depth, rated Medium at most, and only a boxed seat's reach is a security hold.

#### Scenario: The same refusal unboxed

- **WHEN** an unboxed seat makes any change the close refuses for a boxed seat
- **THEN** the same typed refusal parks its run, with the same evidence

### Requirement: Git's routes are resolved once

Brokkr SHALL resolve each of the following with one resolver:

- a `.git` entry and a gitfile;
- a `commondir`;
- a linked worktree's back-pointers;
- every configuration-named path;
- every alternates file.

The pins, the direction manifest and the namespace box SHALL all consume that resolver's typed result (decision 0071 ruling 5). Within a git directory, one reader SHALL read a small file, and one constructor SHALL make an I/O failure. One parser SHALL parse the index's gitlinks for the hands and the runtime. The nested walk SHALL map each error it meets by its variant, with no wildcard arm that decides the error (rulings 2 and 8).

#### Scenario: One home for each rule

- **WHEN** this change lands
- **THEN** each of the following has one home:
  - the three parses of a gitfile's target (in `resolve_nested_git`, `observe_gitfile_target` and `is_back_pointing_worktree`);
  - the two `read_small_file` functions;
  - `entry_io` beside `observe_error`;
  - the gitlink parsers of `git/nested.rs` and `engine/worktree.rs`;
  - the block `bind_nested_entry` repeats for a git and a common directory.
- **AND** `bind_worktree_relative`, and the import that renames `self_bind_parent_chain_parts` to another function's name, are gone

#### Scenario: Typed walk errors

- **WHEN** the nested walk meets a `SnapshotError`
- **THEN** it maps each variant to its own `GitPinError`, and `nested_git_paths` has no `other =>` arm
