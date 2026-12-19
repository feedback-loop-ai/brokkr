## ADDED Requirements

### Requirement: Git's routes to a repository's direction are one class

A repository's direction SHALL be what Git takes from the filesystem to decide, for that repository, which git directory, common directory and worktree it uses, which configuration files it reads, which hooks directory it runs hooks from, and which object directories it reads. A route SHALL be every filesystem object Git traverses or reads to reach any of these. That is:

- the `.git` entry or bare repository where its discovery stops;
- every component of every path it resolves on the way: each directory, and each symlink by its link and its target;
- every file whose bytes name the next step: a gitfile, a `commondir` file, an `objects/info/alternates` file, and a configuration file that sets `core.worktree`, `core.hooksPath`, `include.path` or `includeIf.<condition>.path`.

Configuration SHALL mean every configuration file Git reads for a repository in scope under the engine's environment, and every location of the global scope Git probes there, whether or not a file is there. The engine's environment SHALL be the process environment Brokkr's engine runs in: its `HOME`, `XDG_CONFIG_HOME`, `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM` and `GIT_CONFIG_NOSYSTEM`, and the Git it runs.

The class SHALL be the routes of every repository in scope and everything they reach. It SHALL be closed by the rules of `git-direction-close-check` and `git-direction-box`. Those rules name only the data Git writes in ordinary work, and treat everything else on a route as direction. The class SHALL NOT be closed by a list of direction files.

The class SHALL hold at every span's close: the close check runs before any engine read and before the operator's next plain Git command after the span. While a span is open, the checkout is the seat's. No mount can pin a symlink's re-point or an entry a seat creates, so the box's pins narrow what a seat can change mid-span, and are not the class's guarantee. The guide SHALL say so.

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

#### Scenario: A plain Git command while a span is open

- **WHEN** the operator runs `git status` in the checkout while a seat's span is open, after the seat re-pointed `mods`
- **THEN** the class claims nothing for that command
- **AND** the span's close refuses, naming `mods`, before any engine read, and the guide names this limit

#### Scenario: A global configuration location with no file (clarify Q1)

- **WHEN** the engine's environment sets `HOME` to `/h`, and sets neither `XDG_CONFIG_HOME` nor `GIT_CONFIG_GLOBAL`, and neither `/h/.gitconfig` nor `/h/.config/git/config` exists
- **THEN** both locations are in the class, as absent
- **AND** measured on Git 2.53.0, `git status` probes both with `access(2)`, and a `core.fsmonitor` in a `/h/.gitconfig` created afterwards runs on the next `git status`
- **AND** measured on Git 2.53.0, `git var GIT_CONFIG_GLOBAL` names both, one per line; with `XDG_CONFIG_HOME` set it names `$XDG_CONFIG_HOME/git/config` first; with `GIT_CONFIG_GLOBAL` set it names that file alone

#### Scenario: Configuration under another environment (clarify Q17)

- **WHEN** the engine runs with `HOME=/srv/brokkr`, and the operator's own shell runs Git with `HOME=/home/op`
- **THEN** `/srv/brokkr/.gitconfig` and `/srv/brokkr/.config/git/config` are the global locations in the class
- **AND** `/home/op/.gitconfig` is outside the class, under item 4 of the requirement that names what lies outside, and the guide says so to an operator who runs Brokkr under a service user or another `HOME`

### Requirement: Every repository Git can enter from the worktree is in scope

The repositories in scope SHALL be:

- the operated repository;
- every module git directory and every linked-worktree administration directory beneath a git or common directory in scope. Beneath SHALL mean reached by the walk of that directory, through a symlinked `modules/` or `worktrees/` too;
- every repository Git's discovery would stop at from a directory the walk enters. That is a `.git` entry of any type (directory, gitfile or symlink) under a name Git's discovery may open as `.git`: `.git` in any ASCII case, and any name that equals `.git` once the code points HFS+ ignores are removed, as Git's own `is_hfs_dotgit` judges. It is also a bare repository: a directory holding a `HEAD` that Git would read as one (a symbolic ref into `refs/`, a symlink into `refs/`, or an object id), together with either entries named `objects` and `refs`, or one named `commondir`. This test SHALL be no narrower than Git's own;
- by the same rules, every repository in scope from each of these.

The walk SHALL enter the operated repository's toplevel, and every directory beneath it that holds a tracked path or that Git does not ignore, as Git answers both at the observation: at arm before any seat runs, and at close only after every recorded route compared clean (`git-direction-close-check`). It SHALL follow no symlink into a directory, and SHALL leave the operated toplevel nowhere but along a recorded route.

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

#### Scenario: A name HFS+ opens as `.git` (clarify Q14)

- **WHEN** a walked directory holds an entry named `.g` U+200C `it`, where U+200C (zero width non-joiner) is a code point HFS+ ignores in names
- **THEN** it is a `.git` entry in scope, on every host
- **AND** on an HFS+ volume, discovery's `stat` of `.git` finds it, which is why Git's `is_hfs_dotgit` treats the name as `.git`; this rests on reading Git's source, since neither this host nor any CI host has an HFS+ volume
- **AND** on any other volume, holding it in scope refuses only a change no Git takes
- **AND** NTFS's equivalents of `.git` (short names, trailing dots and spaces) are Windows-only, and Windows is not a host (decision 0063)

#### Scenario: A module git directory through a symlinked `modules/` (clarify Q9)

- **WHEN** a git directory's `modules` is a symlink to a directory holding module git directories
- **THEN** each module git directory found there is a repository in scope, beneath that git directory, with its own budget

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

### Requirement: A class member is direction whether or not it is tracked

A class member SHALL be direction whether or not the worktree tracks it: a tracked file an `include.path` names, a tracked `core.hooksPath` directory and a tracked bare repository are all in the class. The class SHALL take precedence over a commission's work. A change a seat makes to a class member SHALL be refused at close, naming it, whatever the commission asked; the run parks, and the operator reads the change before any plain Git command takes direction from it. A rewrite that leaves a recorded object's identity and bytes as recorded SHALL close clean. Configuration-named objects that are worktree content SHALL stay writable in the namespace box, so a tool's identical rewrite completes there and a real change is refused at close (`git-direction-box`). A repository's git directory keeps its pins in the box.

#### Scenario: A commissioned edit of a tracked hook (clarify Q3)

- **WHEN** `core.hooksPath = .githooks` names a tracked directory, and a seat's commissioned work edits `.githooks/pre-commit`
- **THEN** the edit completes, boxed or unboxed, and the close refuses with `DirectionChanged`, naming the canonical `.githooks/pre-commit`
- **AND** the run parks with that evidence, so no plain Git command runs the edited hook before the operator has read it

#### Scenario: A switch across branches whose hooks differ (clarify Q3)

- **WHEN** a seat runs `git switch other`, and the tracked `.githooks/pre-commit` differs on `other`
- **THEN** the switch exits zero, boxed or unboxed, and the close refuses, naming the canonical `.githooks/pre-commit`

#### Scenario: A hooks directory a tool regenerates with equal bytes (clarify Q3)

- **WHEN** `core.hooksPath = .husky/_`, and a tool rewrites every file in `.husky/_` with the bytes and modes they had, as husky's `prepare` script does on `npm install`
- **THEN** the rewrite exits zero, boxed or unboxed, and the close is clean

#### Scenario: A tracked bare repository (clarify Q3)

- **WHEN** the worktree tracks a bare repository `fixtures/remote.git`, and a seat's work rewrites its `config`
- **THEN** in the namespace box the write fails with `EROFS`, as for any repository in scope, and the host file is unchanged
- **AND** an unboxed seat's rewrite completes, and the close refuses, naming the canonical `fixtures/remote.git/config`

### Requirement: What lies outside the class is named, with its reason

The class SHALL leave out exactly the following. Decision 0166 SHALL name each, with its reason:

1. **Files a configured command line, or a hook, executes or reads in turn.** A shell command names no path Git resolves, and an operator who configures one has delegated that work to the work product, as `make` does.
2. **Data Git reads from the worktree, and attribute and ignore rules of every scope:** tracked and untracked files, `.gitignore`, `.gitattributes`, `.mailmap` and `.gitmodules`, and the attributes and excludes files of the global and system scopes.
   - Attribute and ignore rules select among programs the configuration names and name none themselves, and `.mailmap` names identities.
   - `.gitmodules` names each submodule's URL, path and name. The URL is where `git submodule update` fetches objects, which are data (item 3). The path is worktree content the walk enters. The name selects `<common>/modules/<name>`, which lies in a common directory in scope and is recorded. Git ignores a name that would leave that directory, and refuses an `update = !command` taken from `.gitmodules`.
   - A git directory's `info/attributes` and `info/exclude` lie in its `info/`, which the manifest records anyway.
3. **What a seat writes into the object and ref stores Git uses, and the history data beside them:** replace refs, rewritten existing objects, and `shallow`. The seat writes both stores by committing, and `git fetch --deepen` or `--unshallow` rewrites `shallow` in ordinary work. So the class fixes which stores Git uses, not their content. `info/grafts` stays recorded, because no ordinary Git command writes it.
4. **The operator's environment:** environment variables, command-line configuration, the Git installation's own programs and templates, the system configuration location where no file is there, and configuration Git reads only under an environment other than the engine's.
   - Under the namespace box a seat reaches none of these.
   - Creating a system configuration file needs write access to the Git installation's own prefix, and a seat with that access can replace Git's programs.
   - Brokkr observes the environment it runs in. An operator who runs Git under another environment that a seat can write has handed that environment to the seat.
   - Under the container boundary, which builds no mount namespace (decision 0142), the outer container is what bounds a seat's writes to the installation and to every home directory in it.

   This item covers no configuration file Git reads under the engine's environment, and no global location it probes there: those are in the class, wherever they lie.
5. **Discovery started from a directory the walk does not enter:** a directory Git ignores that holds no tracked path, and any directory outside the operated toplevel, a sibling linked worktree among them.
   - The operator's plain Git, run from the toplevel, neither lists nor enters an ignored directory. Walking ignored build trees at every arm and close is not affordable, and build tools create repositories there in ordinary work, such as CMake's `FetchContent` and npm's Git dependencies.
   - Under the namespace box, a sibling worktree is not mounted, and a private-common lane shows the seat only a private copy of the shared store (decision 0138).
   - Under the container boundary, the outer container bounds a seat's writes outside the operated checkout. A seat that can write a sibling worktree can rewrite every program that worktree's own builds and tests run, so holding only its Git direction would close nothing.
   - A sibling worktree that a Brokkr run operates is armed and closed by that run's own manifest.
   - The common directory is walked whole, so every sibling's administration directory under its `worktrees/` is recorded with it, as at `d089a694b3`.
6. **Which file a configuration condition selects,** since every file any condition names is in the class.
7. **A private-common lane's own store (decision 0138).** Only the box's own Git reads it, and promotion reads only its objects and refs, with fsck.

#### Scenario: A configured command line

- **WHEN** the repository configuration sets `core.fsmonitor = tools/fsmon`
- **THEN** the configuration file is in the class and `tools/fsmon` is not
- **AND** a seat that edits `tools/fsmon` changes the work product, which the gates read, and draws no refusal of this class

#### Scenario: A hook that runs a tracked script

- **WHEN** `core.hooksPath = .husky/_` names a hooks directory whose hooks run `.husky/pre-commit`
- **THEN** `.husky/_`, with every entry in it, is in the class and `.husky/pre-commit` is not

#### Scenario: A remapped `.gitmodules` (clarify Q12)

- **WHEN** a seat changes `.gitmodules` to give a submodule another URL, a name holding `..`, or `update = !touch M`
- **THEN** no refusal of this class follows
- **AND** measured on Git 2.53.0, `git submodule update --init` answers `fatal: invalid value for 'submodule.lib.update'` for the `!command` and runs nothing, and warns `ignoring suspicious submodule name: ../../evil` and uses no such name
- **AND** a module git directory that a later `git submodule update` would create lies under `<common>/modules/`, so creating one during a span is refused at close, as a repository that came into scope

#### Scenario: Data in the stores Git uses

- **WHEN** a seat writes `refs/replace/<oid>`, or rewrites an object already in the object store
- **THEN** no refusal of this class follows
- **AND** the engine's reads pin `core.useReplaceRefs=false` (decision 0164)
- **AND** the security model records that a boxed command can rewrite the object store of a checkout whose common directory it writes
- **AND** the change names this as outside the class, for the operator's ruling on a follow-up

#### Scenario: History data (clarify Q13)

- **WHEN** a seat runs `git fetch --deepen 1` in a shallow clone, rewriting `shallow`
- **THEN** no refusal of this class follows
- **AND** measured on Git 2.53.0 in a depth-1 clone, a plain `git fetch` and `git gc` left `shallow` unchanged, and `git fetch --deepen 1` rewrote it
- **AND** a seat that writes `info/grafts` is refused at close, naming it

#### Scenario: A system location with no file (clarify Q1)

- **WHEN** no file is at the system configuration location, such as `/etc/gitconfig`, and a seat creates one
- **THEN** no refusal of this class follows, under item 4
- **AND** a namespace-boxed seat cannot create one there, and a container-boundary seat that can could equally replace the Git the operator runs

#### Scenario: A sibling linked worktree (clarify Q5)

- **WHEN** a container-boundary seat rewrites the `.git` gitfile of a sibling linked worktree outside the operated toplevel, or writes a hook into that sibling's `.githooks`, which a relative `core.hooksPath` in the shared configuration names there
- **THEN** no refusal of this class follows, under item 5
- **AND** a namespace-boxed seat cannot reach that sibling, because the box mounts no sibling worktree
- **AND** a seat that changes the sibling's administration directory under the common directory's `worktrees/` is refused at close, naming it, since the common directory is walked whole

#### Scenario: A repository inside an ignored tree

- **WHEN** a seat creates a repository inside a directory that Git ignores and that holds no tracked path
- **THEN** no refusal of this class follows
- **AND** the reason is that the operator's plain Git, run from the toplevel, neither lists nor enters that directory, that walking ignored build trees at every arm and close is not affordable, and that build tools create repositories there in ordinary work
- **AND** the guide names this as a limit: an operator who runs Git inside an ignored build tree takes direction from whatever repository a build or a seat left there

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

The guide SHALL also name the costs and limits this change accepts:

- a seat's change to a class member is refused, the commission's work included;
- the class claims nothing for a plain Git command run in a checkout while a span holds it;
- the operator's own edit of a global configuration file during a span is refused;
- configuration read under another environment, and a sibling worktree, are outside the class;
- discovery from inside an ignored build tree is outside it too;
- a Git older than 2.42 cannot name the global locations at arm.

This round SHALL take no new decision number.

#### Scenario: The records after this change

- **WHEN** this change lands
- **THEN** decision 0166 says the box pins no symlink, and that the close check holds a symlink's re-point and every entry a seat creates
- **AND** the journal guide no longer says that a box refuses every nested indirection outside its mounts, and names the git-new-workdir and `repo` box refusal with its follow-up
- **AND** the security model's paragraph on the writable git common directory names what the close check refuses, in place of the `extensions.worktreeConfig` route it calls known-open, which decision 0164 now refuses
- **AND** the guide names each cost and limit above
