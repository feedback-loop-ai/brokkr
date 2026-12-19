## ADDED Requirements

### Requirement: Git's routes to a repository's direction are one class

A repository's direction SHALL be what Git takes from the filesystem to decide, for that repository, which git directory, common directory and worktree it uses, which configuration files it reads, which hooks directory it runs hooks from, and which object directories it reads. A route SHALL be every filesystem object Git traverses or reads to reach any of these. That is:

- the `.git` entry or bare repository where its discovery stops;
- every component of every path it resolves on the way: each directory, and each symlink by its link and its target;
- every file whose bytes name the next step: a gitfile, a `commondir` file, an `objects/info/alternates` file, and a configuration file of any scope Git reads that sets `core.worktree`, `core.hooksPath`, `include.path` or `includeIf.<condition>.path`.

The class SHALL be the routes of every repository in scope and everything they reach. It SHALL be closed by the rules of `git-direction-close-check` and `git-direction-box`. Those rules name only the data Git writes in ordinary work, and treat everything else on a route as direction. The class SHALL NOT be closed by a list of direction files.

#### Scenario: A gitfile's route through an in-worktree symlink

- **WHEN** a submodule's `lib/.git` holds `gitdir: ../mods/lib` and `mods` is a symlink in the worktree naming `.git/modules`
- **THEN** `mods`, by its link and its target, is a component of the submodule's route, and `.git/modules/lib`, which the route reaches, is a git directory in the class
- **AND** Git takes this route: measured on Git 2.53.0, a plain `git status` in the superproject opens `lib/../mods/lib/HEAD`

#### Scenario: `commondir` is one step, not a chain

- **WHEN** a git directory's `commondir` names a second directory whose own `commondir` names a third
- **THEN** the route ends at the second, which is the common directory in the class, and the third is not on it
- **AND** measured on Git 2.53.0, `git rev-parse --git-common-dir` answers the second

#### Scenario: Configuration names routes

- **WHEN** a configuration file Git reads for the repository sets `include.path = ../tools/git.config` and `core.hooksPath = .githooks`
- **THEN** `tools/git.config` and the `.githooks` directory, with every entry in it, are in the class
- **AND** each relative path is resolved as Git resolves it: an include against the including file's directory, a hooks path against the worktree's toplevel
- **AND** measured on Git 2.53.0, a plain `git status` runs a `core.fsmonitor` that the included file sets, and a `post-index-change` hook in `.githooks`, from the toplevel and from a subdirectory alike

#### Scenario: A file a condition may include

- **WHEN** a configuration file sets `includeIf.onbranch:feat/**.path`, or `includeIf` with any other condition
- **THEN** the file it names is in the class, whatever the condition answers when the class is observed
- **AND** measured on Git 2.53.0, a `core.fsmonitor` that the file sets runs on `git status` once HEAD names a branch the condition matches, and not before

#### Scenario: The worktree a configuration names

- **WHEN** a module git directory's configuration sets `core.worktree = ../../../lib`
- **THEN** that path, resolved against the git directory, is a route, and every directory on it is a component in the class

### Requirement: Every repository Git can enter from the worktree is in scope

The repositories in scope SHALL be:

- the operated repository;
- every module git directory and every linked-worktree administration directory beneath a git or common directory in scope;
- every repository Git's discovery would stop at from a directory the walk enters. That is a `.git` entry of any type (directory, gitfile or symlink) whose name is `.git` in any ASCII case. It is also a bare repository: a directory holding a `HEAD` that Git would read as one (a symbolic ref into `refs/`, a symlink into `refs/`, or an object id), together with either entries named `objects` and `refs`, or one named `commondir`. This test SHALL be no narrower than Git's own;
- by the same rules, every repository in scope from each of these.

The walk SHALL enter the operated repository's toplevel, and every directory beneath it that holds a tracked path or that Git does not ignore, as Git answers both at the observation. It SHALL follow no symlink into a directory.

#### Scenario: An embedded bare repository

- **WHEN** a walked directory `src` holds a `HEAD` reading `ref: refs/heads/main`, and `objects` and `refs` directories
- **THEN** `src` is a repository in scope, and its configuration, its hooks and its every other route are in the class
- **AND** this was measured on Git 2.53.0 under the default `safe.bareRepository`, with `core.bare = false`, `core.worktree` and a `core.fsmonitor` set in `src/config`
- **AND** `git rev-parse --absolute-git-dir` run in `src`, or beneath it, answers `src`
- **AND** `git status` run there runs that fsmonitor

#### Scenario: A source directory that only looks like a repository

- **WHEN** a walked directory holds a file named `HEAD` whose content Git would not read as a HEAD, beside directories named `objects` and `refs`
- **THEN** it is not a repository in scope, and the files in it are worktree content

#### Scenario: A `.git` entry in another case

- **WHEN** a walked directory holds an entry named `.GIT`
- **THEN** it is a `.git` entry in scope
- **AND** on a case-insensitive volume, such as macOS's default, Git's discovery opens it as `.git`
- **AND** on a case-sensitive volume, holding it in scope refuses only a change no Git takes

#### Scenario: An ignored build tree

- **WHEN** a directory that Git ignores holds no tracked path, as this repository's own `target/` does
- **THEN** the walk does not enter it, and a repository inside it is outside the class, for the reason this capability names

#### Scenario: A tracked path beneath an ignored directory

- **WHEN** a directory Git ignores holds a tracked path, such as a submodule's gitlink
- **THEN** the walk enters it, and every directory on the way to the tracked path

#### Scenario: A symlink to a directory

- **WHEN** a walked directory holds a symlink to a directory
- **THEN** the walk does not descend through it
- **AND** the symlink is recorded where it lies on a route, and the directory it names is entered only where it is itself a walked directory

### Requirement: What lies outside the class is named, with its reason

The class SHALL leave out exactly the following. Decision 0166 SHALL name each, with its reason:

1. **Files a configured command line, or a hook, executes or reads in turn.** A shell command names no path Git resolves, and an operator who configures one has delegated that work to the work product, as `make` does.
2. **Worktree content Git reads as data:** tracked and untracked files, `.gitignore`, `.gitattributes`, `.gitmodules` and `.mailmap`. They select among programs the configuration names, and they name no program, configuration file or repository.
3. **What a seat writes into the object and ref stores Git uses,** replace refs and rewritten existing objects included. The seat writes both stores by committing, so the class fixes which stores Git uses, not their content.
4. **The operator's environment:** environment variables, command-line configuration, and the Git installation's own programs and templates. This item covers no configuration file: every one Git reads for a repository in scope is in the class, wherever it lies. Under the namespace box a seat reaches none of these. Under the container boundary, which builds no mount namespace (decision 0142), a seat that can write the Git installation can replace Git itself, and decision 0142 leaves that, with every other repository in the container, to the outer container.
5. **Discovery started from a directory the walk does not enter.**
6. **Which file a configuration condition selects,** since every file any condition names is in the class.
7. **A private-common lane's own store (decision 0138).** Only the box's own Git reads it, and promotion reads only its objects and refs, with fsck.

#### Scenario: A configured command line

- **WHEN** the repository configuration sets `core.fsmonitor = tools/fsmon`
- **THEN** the configuration file is in the class and `tools/fsmon` is not
- **AND** a seat that edits `tools/fsmon` changes the work product, which the gates read, and draws no refusal of this class

#### Scenario: A hook that runs a tracked script

- **WHEN** `core.hooksPath = .husky/_` names a hooks directory whose hooks run `.husky/pre-commit`
- **THEN** `.husky/_`, with every entry in it, is in the class and `.husky/pre-commit` is not

#### Scenario: Data in the stores Git uses

- **WHEN** a seat writes `refs/replace/<oid>`, or rewrites an object already in the object store
- **THEN** no refusal of this class follows
- **AND** the engine's reads pin `core.useReplaceRefs=false` (decision 0164)
- **AND** the security model records that a boxed command can rewrite the object store of a checkout whose common directory it writes
- **AND** the change names this as outside the class, for the operator's ruling on a follow-up

#### Scenario: A repository inside an ignored tree

- **WHEN** a seat creates a repository inside a directory that Git ignores and that holds no tracked path
- **THEN** no refusal of this class follows
- **AND** the reason is that the operator's plain Git, run from the toplevel, neither lists nor enters that directory, and walking ignored build trees at every arm and close is not affordable

#### Scenario: A condition the seat steers

- **WHEN** a seat moves HEAD to a branch that an `onbranch:` condition in the configuration matches
- **THEN** no refusal follows from the selection
- **AND** the reason is that the file the condition names is either recorded whatever the condition answered, so a seat's write to it is refused, or lies outside every place a boxed seat can write; either way the seat chose no byte that Git reads

### Requirement: The class is recorded where operators read it

Decision 0166 SHALL be amended in place, keeping its number and its `proposed` status. It SHALL state:

- the class;
- what lies outside it;
- the close check's rules;
- the box's claims.

It SHALL supersede its own rulings 2 and 3 where they claim more than this change delivers. Decisions 0164 and 0165 SHALL stay consistent with it. Four further records SHALL say the same:

- the decision index row;
- the direction paragraph of `docs/guides/journal-and-verification.md`;
- the box's claims in `docs/security-model.md`;
- the guide's note on layouts the box refuses.

This round SHALL take no new decision number.

#### Scenario: The records after this change

- **WHEN** this change lands
- **THEN** decision 0166 says the box pins no symlink, and that the close check holds a symlink's re-point and every entry a seat creates
- **AND** the journal guide no longer says that a box refuses every nested indirection outside its mounts, and names the git-new-workdir and `repo` box refusal with its follow-up
- **AND** the security model's paragraph on the writable git common directory names what the close check refuses
