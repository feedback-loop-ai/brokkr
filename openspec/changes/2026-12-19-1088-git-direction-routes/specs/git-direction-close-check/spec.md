## ADDED Requirements

### Requirement: The arm records every route and everything it reaches

At a span's arm, the direction manifest SHALL record the following, for every repository in scope and for the configuration scopes of the engine's environment.

- **Every route component, and every object a symlink names**, each by the identity of its type:
  - a directory, by its device and inode;
  - a regular file, by its bytes' digest and its executable bit, and never by its inode, since Git and the tools around it rewrite files by lock and rename;
  - a symlink, by its link bytes alone. What it names is recorded in its own right: on a route, as the route's next component; elsewhere, as the object at its target's canonical path;
  - a special file, by its type;
  - a path a route names that does not exist, as absent, at its canonical form.
- **The resolution of every route:** the canonical path and identity of the object the route reaches.
- **The path to every linked worktree inside the checkout:** for each linked-worktree administration directory in scope whose `gitdir` names a path inside the checkout, that is, inside the operated toplevel or inside a git or common directory in scope, that path, as a route from where it enters that directory down to the gitfile, each component by the identity of its type, present or absent (`git-direction-class`).
- **The direction content of every git and common directory in scope:** walked as an administrative directory under its own budget, wherever it lies, including beneath a subtree the walk otherwise skips as data. A directory in that content is recorded by its presence, and each entry beneath it in its own right, so a directory rewritten as an equal copy is unchanged. A symlink there whose name is not on the data list SHALL be recorded by its link, its target in its own right, and a directory target SHALL be walked with the scope that name has in place, under the same budget: `modules` and `worktrees` as those containers, `info` as `info/`, any other name whole (decision 0166 ruling 3, kept).
- **The direction content of every hooks directory in scope:** walked whole.
- **Every location of the global configuration scope**, present or absent: the file `GIT_CONFIG_GLOBAL` names where the engine's environment sets it to a non-empty value, none where it sets it empty, and otherwise `$XDG_CONFIG_HOME/git/config` (or `$HOME/.config/git/config` where `XDG_CONFIG_HOME` is unset or empty) and `$HOME/.gitconfig`, as git-config(1) documents them. Where `HOME` is unset and nothing else names one, the scope has no location; where `HOME` is empty, its locations are `/.config/git/config` and `/.gitconfig`, as Git names them.
- **The system configuration location:** where the engine's environment sets `GIT_CONFIG_SYSTEM` to a non-empty value, the location it names, present or absent, whatever `GIT_CONFIG_NOSYSTEM` holds; where it sets it empty, none; otherwise the file Git reports reading at the installation's own location, where one is there. Every file a system file includes is recorded with it. The installation's own location where no file is there is outside the class (`git-direction-class`, item 4).
- **The values those locations come from:** each of `HOME`, `XDG_CONFIG_HOME`, `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_SYSTEM` that the engine's environment sets to a non-empty value SHALL be an absolute path with no component that is `.` or `..`. Otherwise the arm SHALL refuse, before it asks Git anything, with a typed reason naming the variable and its value.
- **Every file the command scope of the engine's environment includes**, with every file it includes in turn, and every hooks directory that scope names, present or absent. Git refuses a relative include there, so each such file is named by an absolute path or one under `~/`.
- **The walk's scope, and what the walk entered:** the paths that qualify by their own path and are a directory or a symlink the walk follows, and the paths of every other directory the walk entered and symlink it followed, which the close compares (`git-direction-class`). They are not records.

A route SHALL be resolved as the kernel resolves the path Git spells: component by component, following each symlink where it stands, and resolving `..` against the directory actually reached, never lexically.

Only a span's arm SHALL record the manifest and only its close SHALL check it, as decision 0165 rules.

#### Scenario: The route of a gitfile through an in-worktree symlink

- **WHEN** a span arms over a checkout whose `lib/.git` holds `gitdir: ../mods/lib`, and whose `mods` is a symlink naming `.git/modules`
- **THEN** the manifest records `mods` by its link `.git/modules`, and `.git/modules`, the route's next component, by its identity
- **AND** the manifest records `lib/.git` by its bytes, and the route's resolution as `.git/modules/lib` with that directory's identity

#### Scenario: A git directory beneath a skipped subtree

- **WHEN** a route reaches a git directory that lies beneath `objects/`, `refs/` or another subtree the walk skips as data
- **THEN** that directory is walked as a git directory under its own budget, and its `config` and its hooks are recorded

#### Scenario: A route names a path that does not exist

- **WHEN** a configuration file includes a path that does not exist, or a gitfile, a `commondir` or a `core.hooksPath` names one
- **THEN** the manifest records that path as absent, so a seat that creates it changes a recorded object

#### Scenario: A global location created after arm (clarify Q1, Q22)

- **WHEN** the engine's environment sets `HOME` to `/h`, and at arm `/h/.config/git` exists while neither `/h/.gitconfig` nor `/h/.config/git/config` does
- **AND**, after arm, a container-boundary seat creates `/h/.gitconfig` setting `core.fsmonitor`
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `/h/.gitconfig`
- **AND** a seat that creates `/h/.config/git/config` instead is refused, naming the canonical `/h/.config/git/config`, and one that creates the one file `GIT_CONFIG_GLOBAL` names, where the environment sets it, is refused naming that file
- **AND** where `/h/.config` did not exist at arm, a seat that creates `/h/.config/git/config` is refused, naming the canonical `/h/.config`, the first component it had to create

#### Scenario: A system location created after arm (clarify Q38)

- **WHEN** the engine's environment sets `GIT_CONFIG_SYSTEM` to `<worktree>/tools/system.gitconfig`, which does not exist at arm while `tools` does, and does not set `GIT_CONFIG_NOSYSTEM`
- **AND**, after arm, a namespace-boxed seat creates that file setting `core.fsmonitor`
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `<worktree>/tools/system.gitconfig`
- **AND** where the environment sets no `GIT_CONFIG_SYSTEM`, the installation's own location with no file is not recorded, and nothing is refused on its account
- **AND** the location is recorded, and its creation refused, under a `GIT_CONFIG_NOSYSTEM` of `0`, `false` or an empty value, which Git reads as false, and under `1` too, where Git reads no file there (clarify Q43)

#### Scenario: A relative location (clarify Q42)

- **WHEN** the engine's environment sets `GIT_CONFIG_GLOBAL=rel.cfg`, or `HOME=rel`, `XDG_CONFIG_HOME=rel` or `GIT_CONFIG_GLOBAL=~/g.cfg`
- **THEN** the arm refuses before it asks Git anything, with the typed reason naming the variable and its value, and the span does not arm
- **AND** measured on Git 2.53.0, run from a subdirectory under `GIT_CONFIG_GLOBAL=rel.cfg`, `git status` probed `rel.cfg` there, and again in the toplevel after its `chdir`
- **AND** measured on Git 2.53.0, `git var GIT_CONFIG_GLOBAL` answered `rel/.config/git/config` and `rel/.gitconfig` under `HOME=rel`, and `~/g.cfg`, unexpanded, under `GIT_CONFIG_GLOBAL=~/g.cfg`

#### Scenario: A location with a `..` component (clarify Q42)

- **WHEN** the engine's environment sets `GIT_CONFIG_GLOBAL` to `<d>/a/../g.cfg`, or `GIT_CONFIG_SYSTEM` to `<d>/a/../s.cfg`, where `<d>/a` is a symlink to `<d>/other/deep`
- **THEN** the arm refuses, with the typed reason naming the variable and its value
- **AND** measured on Git 2.53.0, `git status` read `<d>/other/g.cfg` for the global value, as the kernel resolves it, while `git var GIT_CONFIG_GLOBAL` named `<d>/g.cfg`
- **AND** for the system value, `git status` read `<d>/s.cfg`, which Git's lexical normalization names, and `git var GIT_CONFIG_SYSTEM` named the same

#### Scenario: Empty location variables (clarify Q42)

- **WHEN** the engine's environment sets `GIT_CONFIG_GLOBAL` empty, `GIT_CONFIG_SYSTEM` empty, or `HOME` empty
- **THEN** the arm records no location for the scope an empty `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM` locates, records `/.config/git/config` and `/.gitconfig`, present or absent, for an empty `HOME`, and succeeds
- **AND** measured on Git 2.53.0, `git status` probed `access("")` for an empty `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM`, and read no other location for that scope; it probed `/.config/git/config` and `/.gitconfig` for an empty `HOME`

#### Scenario: A symlinked `info` in a git-new-workdir checkout (clarify Q9)

- **WHEN** a checkout's `.git/info` is a symlink to the original repository's `.git/info`
- **THEN** the manifest records the link, and walks its target as `info/` under the checkout's git-directory budget, skipping `info/refs`
- **AND** a seat that writes the target's `exclude` after arm is refused at close, naming the target's canonical path

#### Scenario: `..` after a symlink (clarify Q15)

- **WHEN** a gitfile holds `gitdir: ../x/y/../../.git/modules/lib`, where `x/y` is a directory at arm
- **AND**, after arm, a seat replaces `x/y` with a symlink to a directory elsewhere, so that the `..` after it leads somewhere else
- **THEN** the close refuses, naming the canonical `x/y`, the first component found changed

### Requirement: The close resolves every route again and refuses any change, naming the canonical path

At the span's close, the manifest SHALL be observed again by the same resolution, before the close asks Git anything. That observation SHALL read no file through a symlink it does not record. The walk the close makes after the Git questions SHALL follow only the symlinks the walk's rules follow (`git-direction-class`). Neither SHALL open a file that can block.

The close SHALL refuse with `GitPinError::DirectionChanged` when any of the following holds. The two cases decision 0164 already refuses keep their own refusals, and are checked first: a change to the operated repository's own `.git` entry (`EntryChanged`), and a `.git` entry that appears between the operated directory and the toplevel (`NearerGit`).

- a recorded object was added, removed, retyped, re-pointed or changed;
- a route resolves to another object;
- a repository came into scope;
- a path of the arm's walk's scope, or another directory the arm's walk entered or symlink it followed, changed as `git-direction-class` refuses.

The changes the data and ordinary-work requirements allow SHALL NOT refuse. The close SHALL compare in one fixed order and name the first change it finds. It compares in two phases, since the walk needs Git's answers and no Git runs before every recorded route compared clean. Without Git:

1. each repository the arm recorded, the operated repository first and then the others by the canonical path of their entry, or of their git directory where they have none. Within one repository:
   - for a linked worktree whose `gitdir` names a path inside the checkout, that path's components, from where it enters the checkout, present or absent;
   - then its entry;
   - then its routes, in this order of kind: its git directory; its common directory (`commondir`); its worktree (`core.worktree`); the files of its own configuration scopes, local and then worktree, in the order Git reads them, each include at the point Git reads it; its hooks directory, whichever scope names it; and its object directories, `objects` first and then each alternate in the order its file lists it, depth first. Within a route, its components from where Git starts to where it ends, and then its resolution;
   - then the content walked in its git and common directories, and then in its hooks directory where that lies outside them, by canonical path;
   - an object that two repositories or two routes reach is compared at the first place this order reaches it, so a global file that a repository's `config` includes is compared there;
2. the scopes every repository shares, once, in the order Git reads them, each file with its includes at the point Git reads them:
   - the system file, or the location `GIT_CONFIG_SYSTEM` names;
   - then the global locations: `$XDG_CONFIG_HOME/git/config` (or `$HOME/.config/git/config`) before `$HOME/.gitconfig`, or the one file `GIT_CONFIG_GLOBAL` names;
   - then the files the command scope includes, those of the `GIT_CONFIG_COUNT` pairs before those of `GIT_CONFIG_PARAMETERS`;
3. every addition found without Git: a new object in a walked git, common or hooks directory, by canonical path, a new linked worktree's administration directory that the ordinary-work requirement does not allow among them.

Then, for each repository that answers for a region the walk enters, the operated one first and the others in the order of step 1, the hold on its index and its two Git questions. With Git's answers:

4. the walk's scope and what the walk entered: each path the walk's rules refuse (`git-direction-class`), and each gitlink added or removed at a nested entry, by canonical path;
5. every addition the walk finds: a repository that came into scope, in a directory the walk enters or at an ancestor it tests, by the canonical path of its entry.

#### Scenario: The reported gitfile route, re-pointed (round 19, adversarial finding 1)

- **WHEN**, after arm, a seat copies `.git/modules/lib` to `.git/objects/evil/lib`, sets `core.worktree` and `core.fsmonitor` in the copy, and re-points `mods` to `.git/objects/evil`
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `mods`
- **AND** it refuses so through `GitPins::verify_entry`, and through `Engine::drive` for an unboxed `ContainsWork` seat and an unboxed `AllGate` seat, whose evidence carries `{"direction_changed": "<canonical mods>"}`
- **AND** no engine read writes the marker in the submodule's worktree, `lib/M`

#### Scenario: A `commondir` routed through an in-worktree symlink

- **WHEN** a module git directory's `commondir` names its common directory through a symlink in the worktree
- **AND**, after arm, a seat re-points that symlink to a directory beneath a pinned root, holding a copied common directory with a seat-written `config`
- **THEN** the close refuses with `DirectionChanged`, naming the canonical symlink

#### Scenario: A linked worktree the operator keeps in an ignored directory, re-pointed (clarify Q41)

- **WHEN** a span arms over a checkout holding the operator's linked worktree `.worktrees/feature`, which `.gitignore` names, and after arm a seat rewrites `.worktrees/feature/.git` to name a repository it planted beneath `.git/objects/`
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `.worktrees/feature/.git`, through `GitPins::verify_entry` and through `Engine::drive` for an unboxed `ContainsWork` seat
- **AND** a seat that instead replaces `.worktrees` by a symlink to an equal copy is refused, naming the canonical `.worktrees`, which the close compares before the gitfile
- **AND** at `d089a694b3`, by reading `observe_worktree_git`, which skips every directory the superproject's ignored listing names, the close recorded no gitfile there and closed clean

#### Scenario: A route directory replaced by a symlink

- **WHEN**, after arm, a seat renames a directory on a route aside and puts in its place a symlink to an equal copy
- **THEN** the close refuses, naming the directory's canonical path, though every byte the route reaches is equal

#### Scenario: A repository comes into scope

- **WHEN**, after arm, a seat creates in a walked directory a `.git` directory, gitfile or symlink under any name Git's discovery may open as `.git`, or a bare repository
- **THEN** the close refuses, naming the new entry's canonical path

#### Scenario: A file that configuration names is changed

- **WHEN**, after arm, a seat writes the file an `include.path` names, or adds or changes an entry in the `core.hooksPath` directory
- **THEN** the close refuses, naming that file

#### Scenario: A component before a resolution, a change before an addition (clarify Q16)

- **WHEN**, after arm, a seat re-points `mods` on the route of `lib/.git`, and also creates a new repository `src/new/.git`
- **THEN** the close names the canonical `mods`: it compares the route's components before the resolution keyed at `lib/.git`, and every change before any addition

#### Scenario: A directory that leaves the walk (clarify Q19)

- **WHEN**, after arm, a seat adds a walked, untracked directory `scratch/` to `.gitignore`, and creates a repository in it
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `scratch`, though its own walk no longer enters `scratch` and never sees the repository

#### Scenario: The walk's scope before what the walk adds (clarify Q28)

- **WHEN**, after arm, a seat untracks and ignores a walked `src/`, and also plants a repository at `.git/objects/ab/.git` behind a new symlink `helpers` naming `.git/objects/ab/cd`
- **THEN** the close names the canonical `src`: step 4, the walk's scope, comes before step 5, a repository that came into scope at an ancestor the walk tests
- **AND** with `src` left as it was, the close names the canonical `.git/objects/ab/.git`

#### Scenario: Routes in their order of kind (clarify Q22)

- **WHEN**, after arm, a seat changes both a nested repository's `commondir` and a file its configuration includes
- **THEN** the close names the canonical `commondir`: a repository's common-directory route comes before its configuration

#### Scenario: A hooks directory outside the git directory (clarify Q22)

- **WHEN** `core.hooksPath = .githooks`, and after arm a seat changes both `.githooks/pre-commit` and `.git/info/exclude`
- **THEN** the close names the canonical `.git/info/exclude`: a repository's git-directory content comes before its hooks directory's

#### Scenario: A change found without Git comes before any Git question (clarify Q22)

- **WHEN**, after arm, a seat writes a new file into `.git/info/`, and leaves a FIFO `.gitignore` in a walked directory
- **THEN** the close refuses, naming the new file, and runs no Git

#### Scenario: A repository's own configuration before the shared scopes (clarify Q37)

- **WHEN**, after arm, a seat changes both `.git/config` and the global `$HOME/.gitconfig` of the engine's environment
- **THEN** the close names the canonical `.git/config`: a repository's own scopes come in step 1, and the shared scopes in step 2
- **AND** where it changes both `$HOME/.gitconfig` and a file the command scope includes, the close names the canonical `$HOME/.gitconfig`, since step 2 follows Git's reading order
- **AND** measured on Git 2.53.0, `git config --show-origin --show-scope --list` named the system, global, local and command scopes in that order, the include `GIT_CONFIG_COUNT`'s pair carried before the one `GIT_CONFIG_PARAMETERS` carried

### Requirement: The close asks Git only after the comparison, and every Git question has a deadline

Besides the arm's check against Git, the arm and the close SHALL ask Git only two questions of each repository that answers for a region the walk enters (`git-direction-class`): the operated repository, and each entered repository whose worktree is the directory holding its `.git` entry, and whose entry Git's discovery opened there at arm, in a directory the walk enters. Any other repository SHALL be asked neither, and nothing in its region SHALL be taken as ignored. They SHALL be asked through the engine's pinned invocation (decision 0164), with that repository's git, common and worktree directories: its index's gitlinks and tracked paths, and the paths Git ignores in its worktree, an empty ignored directory included. These are data that ordinary work changes, so the close SHALL ask them afresh, not reuse the arm's answers:

- a gitlink or tracked path a seat adds under an ignored directory must be seen;
- a build tree a build creates during the span must stay unwalked.

The close SHALL ask them only after every recorded route and walked directory compared clean. It SHALL ask nothing of a repository the arm did not record: that repository came into scope, and refuses. Before either question of a repository, at arm and at close, its index SHALL be held to a regular file or absent; anything else refuses, typed and naming it. A question of the operated repository whose outcome is a failure refuses, typed. A question of a nested repository whose outcome is a failure, short of the deadline, leaves the walk taking nothing in that repository's region as ignored. The evidence names the repository, the question, the exit status and Git's first diagnostic line; the operator's Git cannot list that repository either.

Every Git process the arm, the close or the namespace box's build runs, the arm's check against Git included, SHALL have a deadline of 120 seconds, the same everywhere. The deadline SHALL be a constant, not a setting an operator can change. A test that needs a shorter one SHALL pass it through a closure seam (decision 0071 ruling 2), and another test SHALL pin the constant. At the deadline, Git and every process it started SHALL be killed and reaped, and the arm, the close or the box's build SHALL refuse with a typed reason naming the repository's canonical toplevel (or a bare repository's directory) and the question. The first question to reach the deadline SHALL end the observation, so one observation waits out at most one deadline. No Git question SHALL pass, or wait without bound.

Every Git question of this class, at arm, at close and in the box's build, SHALL end in one outcome of a closed set, matched exhaustively (decision 0071 ruling 2):

- answered;
- failed, with its exit status or the signal that ended it, and Git's first diagnostic line, kept as display text for the evidence;
- deadline reached;
- not started, where the process could not be spawned, which refuses, typed, as the deadline does.

Brokkr SHALL decide by the outcome, and never by Git's text (ruling 3): Git translates its messages under the locale the engine's environment keeps, and changes them between versions.

#### Scenario: A FIFO at an include path (clarify Q2)

- **WHEN**, after arm, a seat replaces the file an `include.path` in `.git/config` names with a FIFO
- **THEN** the close refuses with `DirectionChanged`, naming that path, and runs no Git
- **AND** measured on Git 2.53.0, `git ls-files --stage` blocks on such a FIFO until a 3-second timeout kills it (exit 124)

#### Scenario: A FIFO in place of the index (clarify Q2)

- **WHEN**, after arm, a seat replaces `.git/index` with a FIFO
- **THEN** the close refuses, typed and naming the canonical `.git/index`, and runs no Git
- **AND** measured on Git 2.53.0, `git ls-files --stage` blocks on such an index until a 3-second timeout kills it

#### Scenario: A FIFO `.gitignore` (clarify Q2)

- **WHEN**, after arm, a seat creates a FIFO named `.gitignore` in a walked directory
- **THEN** the close's question for the ignored directories reaches its deadline, its process group is killed, and the close refuses with the typed deadline reason, naming the operated repository's toplevel and that question
- **AND** measured on Git 2.53.0, `git ls-files --others --ignored --directory --exclude-standard` blocks on such a file even with `core.excludesFile=/dev/null`, until a 3-second timeout kills it

#### Scenario: A FIFO left before a span arms (clarify Q2)

- **WHEN** a FIFO `.gitignore` is in a walked directory when a span arms
- **THEN** the arm refuses with the typed deadline reason, and the span does not arm

#### Scenario: A large ordinary layout stays within the deadline (clarify Q24)

- **WHEN** a checkout whose index holds 100,000 paths in 10,000 directories, beside an ignored build tree of 100,000 files, arms and closes
- **THEN** every Git question finishes within the deadline, and the test prints each question's duration
- **AND** measured on this host with Git 2.53.0 and a warm cache, the index question took 0.044 seconds and the ignored-directory question 0.19 seconds

#### Scenario: Each submodule answers for its own worktree (clarify Q33)

- **WHEN** a checkout with 24 initialized submodules arms and closes
- **THEN** the arm and the close ask the two questions of the operated repository, then of each submodule, and the test prints their durations
- **AND** measured on this host with Git 2.53.0, warm, the 48 questions of 24 submodules of 50 tracked files each took 0.11 seconds together

#### Scenario: Why the close asks Git afresh (clarify Q2)

- **WHEN**, after arm, a seat places a repository in an ignored `target/sub` and stages it with `git add -f target/sub`
- **THEN** the close's own listing sees the new gitlink, enters `target`, and refuses, naming the canonical `target/sub/.git`
- **AND** a build that clones a repository into an ignored `build/_deps/x-src` during the span closes clean, where no symlink the walk follows leads into `build/`

### Requirement: The arm checks its own resolution against Git's

At arm, the manifest SHALL ask the host's Git the following:

- for every entered repository (`git-direction-class`):
  - its git directory, common directory and worktree;
  - its hooks directory;
  - its configuration files, with their origins;
  - its include paths and its alternates;
- once per arm, the global configuration locations, with `git var GIT_CONFIG_GLOBAL`.

It SHALL ask as the operator's plain Git would run there:

- under the engine's environment (`git-direction-class`). Of the variables whose names begin `GIT_`, it keeps exactly `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM`, `GIT_CONFIG_NOSYSTEM`, `GIT_CONFIG_COUNT`, each `GIT_CONFIG_KEY_<n>` and `GIT_CONFIG_VALUE_<n>` below that count, and `GIT_CONFIG_PARAMETERS`, and drops every other. It keeps `HOME`, `XDG_CONFIG_HOME` and every variable whose name does not begin `GIT_`. That is what the `HostGlobal` scope keeps, plus the command scope, which `HostGlobal` drops;
- with the program-running keys of decision 0164 ruling 4 pinned off, except `core.hooksPath`, which is a question asked;
- only through commands that run no hook: `git rev-parse`, `git config`, `git var` and `git count-objects`;
- from the directory that holds the repository's `.git` entry, or a bare repository's own directory, with `GIT_CEILING_DIRECTORIES` naming that directory's parent, so discovery passes through the repository's own entry and stops there.

Every destination Git reports for an entered repository SHALL be one the manifest records, wherever it lies. That includes a system, global or command-scope configuration file, every path such a file names, and a path in a sibling worktree that the repository's own configuration names; no destination is exempt. One the manifest does not record SHALL refuse the arm with a typed reason naming the destination and the repository's entry. The manifest MAY record more than Git reports, and SHALL NOT record less.

The arm's question for the git directory and worktree of an entered repository other than the operated one SHALL also settle whether that repository answers for its region (`git-direction-class`). It does only where Git, asked by discovery from the directory holding its entry, answered the git directory that entry resolves to, the same directory by device and inode, with that directory as its toplevel. The operated repository answers for its own region through the engine's pinned invocation, whatever its route question answered.

The arm SHALL ask nothing of a held repository. It SHALL record a held repository by the manifest's own resolution: its git directory, its `commondir`, the files its configuration includes, its alternates, its `core.worktree` route, a hooks path its configuration names, and, for a stale linked worktree's administration directory, the path its `gitdir` names, as absent, where that path lies inside the operated toplevel or inside a git or common directory in scope. A relative hooks path resolves against the worktree its `core.worktree` names, or, for an administration directory, the worktree whose gitfile its `gitdir` names. A path that resolves inside a worktree outside the operated toplevel, a sibling's or a stale one's, is item 5's, and is not recorded.

Whenever a question for an entered repository, or the global question, ends in a failure short of the deadline, whatever the failure, the arm SHALL record what that question covers by the manifest's own resolution alone, and SHALL succeed. Its evidence SHALL name the repository, the question, the exit status and Git's first diagnostic line. The failures are not a closed set, and the arm SHALL NOT read Git's text to decide. Measured examples:

- Git refuses the repository's ownership, or an implicit bare repository under `safe.bareRepository=explicit`;
- it rejects the repository's configuration, or an unknown repository extension;
- it finds no repository, answering `not a git repository` for a `.git` entry that names a missing directory, or `invalid gitfile format` for one it cannot parse;
- being older than 2.42, it does not know `git var GIT_CONFIG_GLOBAL`.

A question that reaches its deadline SHALL refuse the arm. The close SHALL ask Git for no route.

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

#### Scenario: A bare repository Git refuses to discover (clarify Q8)

- **WHEN** the engine's environment's global configuration sets `safe.bareRepository=explicit`, and a walked directory holds an embedded bare repository
- **THEN** Git refuses the arm's questions there, the arm records the repository by its own resolution, its evidence names the repository and Git's diagnostic, and the arm succeeds
- **AND** a seat's change to that repository's `config` after arm is refused at close, naming it

#### Scenario: Configuration Git rejects (clarify Q8)

- **WHEN** a nested repository's `config` is malformed, or sets an unknown `extensions.*` key under `core.repositoryformatversion = 1`
- **THEN** the arm records that repository by its own resolution, and succeeds
- **AND** a seat that repairs that configuration after arm is refused at close, naming it

#### Scenario: A Git that cannot name the global locations (clarify Q8)

- **WHEN** the host's Git is older than 2.42, so `git var GIT_CONFIG_GLOBAL` fails
- **THEN** the arm records the global locations git-config(1) documents for the engine's environment, its evidence says the question went unanswered, and the arm succeeds

#### Scenario: Discovery bounded at the entry (clarify Q8)

- **WHEN** a nested repository's `.git` is a gitfile naming a directory that does not exist
- **THEN** the arm's question from that repository's toplevel fails, and never answers with the enclosing repository's directories
- **AND** the arm records the gitfile and its absent target
- **AND** that failure, `not a git repository`, is one the arm tolerates (clarify Q29)

#### Scenario: An invalid gitfile (clarify Q39)

- **WHEN** a walked directory `vendor/bad` holds a `.git` file whose bytes are `garbage`, or that is empty, when a span arms
- **THEN** the arm's questions from `vendor/bad` fail, the arm records the gitfile by its bytes, its evidence names the entry, the question, exit status 128 and Git's line, and the arm succeeds
- **AND** a seat that rewrites that gitfile after arm, to name a git directory, is refused at close, naming its canonical path
- **AND** measured on Git 2.53.0, Git run in `vendor/bad`, with `GIT_CEILING_DIRECTORIES` naming its parent and without it, answered `fatal: invalid gitfile format: <path>`, exit 128, and did not go on up to the superproject

#### Scenario: A nested repository Git cannot list (clarify Q39)

- **WHEN** a nested repository `vendor/ext`, whose `config` sets `core.repositoryformatversion = 1` and an unknown `extensions.*` key, holds a `.gitignore` of `build/` and a directory `build`, when a span arms
- **THEN** its route questions and its two data questions fail, and the arm records it by its own resolution, takes nothing in its region as ignored, enters `vendor/ext/build`, and succeeds, its evidence naming each failure
- **AND** at close the questions fail again, and a repository a build cloned into `vendor/ext/build/_deps/x-src` during the span is refused, naming its canonical `.git`
- **AND** measured on Git 2.53.0, `git rev-parse`, `git ls-files --stage`, the ignored listing and `git status` there each answered `fatal: unknown repository extension found`, exit 128

#### Scenario: A sibling linked worktree with a relative hooks path (clarify Q29)

- **WHEN** the shared configuration sets `core.hooksPath = .githooks`, and a sibling linked worktree lies outside the operated toplevel
- **THEN** the arm asks Git from the operated toplevel, and records `.githooks` in the operated worktree
- **AND** it asks nothing of the sibling's administration directory, which is held: the manifest records that directory with the common directory, records nothing in the sibling's worktree, and the arm succeeds
- **AND** measured on Git 2.53.0, `git rev-parse --git-path hooks` answered `.githooks` in both worktrees, and `--show-toplevel` answered the sibling in the sibling

#### Scenario: A submodule after `git submodule deinit` (clarify Q29)

- **WHEN** `git submodule deinit -f lib` left `lib` an empty directory and `.git/modules/lib` in place
- **THEN** the arm asks Git nothing of `.git/modules/lib`, which is held, records it by its own resolution, and succeeds
- **AND** measured on Git 2.53.0, Git run in `lib` under `GIT_CEILING_DIRECTORIES` naming the toplevel answered `fatal: not a git repository`, exit 128

#### Scenario: A stale worktree's administration directory (clarify Q29)

- **WHEN** `.git/worktrees/gone` remains after its worktree was deleted
- **THEN** the arm asks Git nothing of it, since it is held, records it, and succeeds
- **AND** measured on Git 2.53.0, Git could not start in the deleted worktree: it answered `cannot change to`, exit 128
- **AND** where its `gitdir` names a path inside the operated toplevel, such as `.worktrees/gone/.git`, the manifest records the canonical `.worktrees/gone` as absent, and a seat that creates it is refused, naming it (clarify Q41)

#### Scenario: A command-scope include in the engine's environment (clarify Q30)

- **WHEN** the engine's environment sets `GIT_CONFIG_COUNT=1`, `GIT_CONFIG_KEY_0=include.path`, and `GIT_CONFIG_VALUE_0` to the canonical path of `tools/git.config` in the worktree
- **THEN** the arm records that file, and the close refuses a seat's change to it, naming it
- **AND** the same holds for that include carried in `GIT_CONFIG_PARAMETERS`
- **AND** measured on Git 2.53.0, `git config --show-origin --show-scope --list` reported the key in the `command` scope with origin `command line:`, and the included file's keys with origin `file:<path>`. A `core.fsmonitor` in that file ran on `git status`, and Git refused a relative path there, from either variable or from `git -c`, with `relative config includes must come from files`

#### Scenario: The variables the arm keeps (clarify Q30)

- **WHEN** the engine's process environment sets `GIT_DIR`, `GIT_WORK_TREE`, `GIT_INDEX_FILE`, `GIT_CONFIG_COUNT` with its pairs, and `GIT_CONFIG_PARAMETERS`
- **THEN** the arm's questions run with the command scope's variables, and without `GIT_DIR`, `GIT_WORK_TREE` and `GIT_INDEX_FILE`
- **AND** one test pins the exact set of `GIT_*` variables the arm keeps

### Requirement: Data Git writes in ordinary work is skipped by its name, a symlink included

Within a git or common directory, the walk SHALL skip as data exactly:

- **the directories** `objects/` (except its `info/alternates`), `refs/`, `logs/`, `rr-cache/`, `sequencer/`, `rebase-merge/`, `rebase-apply/`, `lfs/objects/`, `lfs/tmp/` and `fsmonitor--daemon/`;
- **the files** `packed-refs`, `index`, `HEAD`, `ORIG_HEAD`, `COMMIT_EDITMSG`, `AUTO_MERGE`, `FETCH_HEAD`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `SQUASH_MSG`, `shallow`, `gc.pid`, `gc.log`, `info/refs` and the socket `fsmonitor--daemon.ipc`;
- every file whose name begins `MERGE_`, `REBASE_`, `BISECT_` or `sharedindex.`;
- every `*.lock` file.

An entry with one of those names that is a symlink SHALL be recorded by its link, and, where its target is a directory, that directory by its identity, in its own right. Its target SHALL NOT be walked. A directory SHALL never match a file's name on the list, nor a file a directory's. `info/grafts` is not data: no ordinary Git command writes it, so it stays recorded with the rest of `info/`.

Every `objects/info/alternates` file of an object directory in scope SHALL be recorded. So SHALL the route and identity of every directory it names, and, recursively, their own alternates files. The objects those directories hold are data.

#### Scenario: A git-new-workdir checkout (round 19, adversarial finding 2 and correctness finding 1)

- **WHEN** a git-new-workdir checkout arms; its `.git` holds symlinks to the original repository's `config`, `refs`, `logs/refs`, `objects`, `info`, `hooks`, `packed-refs`, `remotes`, `rr-cache` and `svn`
- **AND** the object store holds at least 600 loose objects and a pack over 1 MiB
- **AND** an ordinary `git add` and `git commit` run in it
- **THEN** the arm records `objects`, `refs` and `packed-refs` by their links (and the two directories' identities) without walking them
- **AND** no cap refuses, and the close is clean

#### Scenario: An Android `repo` checkout

- **WHEN** a `repo` project checkout arms; its `.git` symlinks `objects`, through `.repo/projects/<project>.git/objects`, to `.repo/project-objects/<project>.git/objects`, and also symlinks `refs`, `logs`, `packed-refs`, `shallow`, `config`, `hooks` and `info`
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

#### Scenario: A deepened shallow clone (clarify Q13)

- **WHEN** a seat runs `git fetch --deepen 1` in a shallow clone, and Git rewrites `shallow`
- **THEN** the close is clean

#### Scenario: A commit under a split index (clarify Q26)

- **WHEN** a repository sets `core.splitIndex = true`, and a seat runs `git add` and `git commit`
- **THEN** the close is clean
- **AND** measured on Git 2.53.0, they write `.git/sharedindex.<40 hex>`

#### Scenario: Git's built-in FSMonitor (clarify Q26)

- **WHEN** a repository sets `core.fsmonitor = true`, and a seat's plain `git status` starts Git's built-in daemon, on a host whose Git has one
- **THEN** the close is clean, though the git directory now holds `fsmonitor--daemon.ipc` and `fsmonitor--daemon/cookies/`
- **AND** the daemon, a descendant of the seat's attempt, is ended with the attempt's tree before the close (`git-direction-class`)
- **AND** these names rest on reading Git's source, since this host's Git answers `fsmonitor--daemon not supported on this platform`; macOS CI measures them

#### Scenario: Grafts written (clarify Q13)

- **WHEN**, after arm, a seat writes `info/grafts`
- **THEN** the close refuses, naming the canonical `info/grafts`

#### Scenario: An alternate added

- **WHEN**, after arm, a seat writes an `objects/info/alternates` file naming a directory in the worktree
- **THEN** the close refuses, naming the canonical alternates file

#### Scenario: A data name on the wrong type

- **WHEN** a directory named `index`, or `FETCH_HEAD.lock`, holds a file
- **THEN** the walk records the directory and the file

### Requirement: Ordinary Git work, and a new linked worktree outside the checkout, close clean

Beside data, the close SHALL allow only:

- a recorded regular file rewritten with the bytes and executable bit it had, whatever its inode, and a recorded symlink rewritten with the link it had;
- a changed gitlink object id, for a nested `.git` entry and git directory that are otherwise unchanged;
- a new linked-worktree administration directory under the operated repository's `worktrees/` where all of these hold:
  - it holds nothing but data, its `commondir` and its `gitdir`;
  - its `commondir` resolves to the operated repository's common directory;
  - its `gitdir` names a gitfile that resolves back to it, and that gitfile lies outside the operated toplevel and every git or common directory in scope;

  and `worktrees/` itself, where it is new and holds only such directories;
- the removal of a linked-worktree administration directory that `git worktree prune`, and so `git gc`, removes: one with no `locked` file, whose `gitdir` file was absent or empty at arm, or named a path that did not exist at arm.

Every other added or removed repository SHALL refuse, as SHALL every added or removed gitlink at a nested entry and every other added or removed worktree administration directory. A linked worktree a seat adds inside the operated toplevel, or inside a git or common directory in scope, SHALL refuse, whether Git ignores the directory that holds it or not. Its gitfile, its relative hooks directory and its worktree are direction no arm recorded, and `git worktree list` names it wherever it lies. The close names its new administration directory, in step 3.

#### Scenario: A worktree added outside the worktree

- **WHEN** an unboxed seat runs `git worktree add ../other`
- **THEN** the close is clean

#### Scenario: A worktree added inside the checkout (clarify Q35)

- **WHEN** a boxed or unboxed seat runs `git worktree add wt2` inside the worktree
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `.git/worktrees/wt2`, the new administration directory, which step 3 reaches before any Git runs
- **AND** a seat that runs `git worktree add build/wt`, where `.gitignore` names `build/`, is refused the same way, naming the canonical `.git/worktrees/wt`, though the walk does not enter `build`
- **AND** at `d089a694b3`, by reading `allowed_new_worktrees` and `nested_git_paths`, the close refused the first, naming `wt2/.git`, and closed the second clean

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

- **WHEN** a seat initializes a submodule the operator had not, creating its module git directory `.git/modules/lib` and its `.git` gitfile
- **THEN** the close refuses, since a repository came into scope, naming the canonical `.git/modules/lib`, which step 3 reaches before the new gitfile

#### Scenario: Another worktree removed

- **WHEN** a seat removes another worktree's administration directory
- **THEN** the close refuses, naming it

#### Scenario: `git gc` prunes a stale worktree (clarify Q29)

- **WHEN** the worktree of `.git/worktrees/gone` did not exist at arm, and a seat's `git gc` prunes `gone` once `gc.worktreePruneExpire` has passed
- **THEN** the close is clean
- **AND** measured on Git 2.53.0, `git -c gc.worktreePruneExpire=now gc` removed `.git/worktrees/gone`
- **AND** a seat that removes the administration directory of a worktree that exists is still refused, naming it

#### Scenario: An identical rewrite (clarify Q3)

- **WHEN** a tool deletes and recreates every file of a `core.hooksPath` directory with the bytes and executable bits they had, and keeps the directory
- **THEN** the close is clean, though every file has a new inode

#### Scenario: An included file rewritten with the bytes it had (clarify Q23)

- **WHEN** `git config -f tools/git.config core.editor vi` rewrites an included file with the value it already held
- **THEN** the close is clean
- **AND** measured on Git 2.53.0, the file then has a new inode and the same digest, since Git rewrote it by lock and rename

#### Scenario: A symlinked configuration's target rewritten with the bytes it had (clarify Q23)

- **WHEN**, in a git-new-workdir checkout, `git config user.name` sets, through the checkout's `config` symlink, the value it already held
- **THEN** the close is clean
- **AND** measured on Git 2.53.0, the link is unchanged, and the original repository's `.git/config` has a new inode and the same digest
- **AND** a value that differs is refused, naming the canonical path of the original repository's `.git/config`

### Requirement: Every record counts against a named budget, and a budget refuses typed

Each of the following SHALL have its own budget of 512 recorded entries and 8 MiB hashed, with 1 MiB per file:

- each git directory in scope:
  - the operated repository's git and common directories;
  - each module git directory;
  - each linked-worktree administration directory;
  - each nested or bare repository;
- each hooks directory in scope that lies outside every git directory;
- each repository in scope, for its records outside every git and hooks directory:
  - its entry and gitfile;
  - its routes' components and resolutions, its worktree's route (`core.worktree`) among them, and, for a linked worktree, the path its `gitdir` names inside the checkout;
  - the files its configuration names;
  - the routes of the object directories its alternates name;
- the global, system and command configuration scopes together: the global locations, present or absent, the system file, or the location `GIT_CONFIG_SYSTEM` names, present or absent, the files any of them includes, and their routes.

A budget exceeded SHALL refuse the arm, naming the path, with `DirectionManifestTooLarge`, `DirectionManifestBytesTooLarge` or `DirectionEntryTooLarge`. A symlinked data name SHALL count one entry and no bytes.

The directories the walk enters, and the ancestors it tests, are not records, and SHALL count against no budget; a repository it finds counts against its own. The walk SHALL be bounded by the tree it walks. It enters each directory once, by canonical path, so no symlink can loop it. It opens only the small files a discovery test reads, under the per-file cap and without blocking. A path the kernel will not resolve refuses typed. Its time, and the walk's scope the arm keeps, grow linearly with the directories present, as decision 0142's full-tree snapshot does with every entry of the same tree. A seat that floods the worktree with directories slows its own close in proportion to what it created, and SHALL NOT make the close pass.

#### Scenario: Many submodules

- **WHEN** a checkout with 24 initialized submodules, one with a slashed name, arms, commits and closes
- **THEN** the arm and the close are clean

#### Scenario: A flood in one module

- **WHEN** one module git directory holds more than 512 recorded entries
- **THEN** the arm refuses with `DirectionManifestTooLarge`, naming a path in that module

#### Scenario: A flood of includes (clarify Q11)

- **WHEN** a configuration file of the global scope includes more than 512 files
- **THEN** the arm refuses with `DirectionManifestTooLarge`, naming a path among them
- **AND** a repository whose own configuration includes more than 512 files refuses the same way, against that repository's budget

#### Scenario: This repository's own checkout (clarify Q25)

- **WHEN** a span arms and closes over this repository's own checkout, whose 1,049 directories hold tracked paths
- **THEN** no budget counts a walked directory, and the arm and the close are clean

#### Scenario: A flood of directories (clarify Q25)

- **WHEN**, after arm, a seat creates 2,048 empty directories, four entry budgets' worth, in a walked directory
- **THEN** the close walks them, records none of them, and is clean

#### Scenario: A sparse file

- **WHEN** a recorded file is a 1 TiB sparse file
- **THEN** the arm refuses with `DirectionEntryTooLarge`, on the file's size and before a byte is read

### Requirement: Every refusal is typed and names a canonical path

Every refusal at arm or close SHALL be a typed variant (decision 0071 ruling 8) carrying the canonical path of what it names, and the journal's evidence SHALL carry the same path. Tests SHALL compare against canonical paths. A canonical path SHALL be:

- for an existing object, its path with every symlink resolved and every `..` resolved against the directory actually reached;
- for a symlink, its parent's canonical path joined with its own name, so the refusal names the link and not its target;
- for an object reached through a symlinked directory, the target's canonical path joined with the rest;
- for an absent path, the canonical path of the deepest ancestor that exists on its resolution, joined with the first component that does not. That component is what a seat must create to change the route.

The deadline refusal SHALL name the repository's canonical toplevel, or a bare repository's directory, and the question by a closed set of names.

#### Scenario: A macOS temporary directory

- **WHEN** `refuse_primary_commondir` refuses a directory under macOS's `/var/folders`, which is a symlink to `/private/var/folders`
- **THEN** the refusal names `/private/var/folders/…/commondir`
- **AND** `pins_public_entry_points_cover_bare_expected_dirs_and_commondir_refusals` expects that canonical path

#### Scenario: Evidence and refusal agree

- **WHEN** a close refuses on a nested route
- **THEN** the evidence's `direction_changed` path equals the path in the refusal

#### Scenario: An absent path behind a missing directory (clarify Q15)

- **WHEN** an `include.path` names `tools/cfg/git.config`, `tools` exists and `tools/cfg` does not
- **THEN** the manifest records `<canonical tools>/cfg` as absent
- **AND** a seat that creates `tools/cfg/git.config` is refused, naming `<canonical tools>/cfg`

#### Scenario: An absent path behind a dangling symlink (clarify Q15)

- **WHEN** an `include.path` names `conf/git.config`, `conf` is a symlink to `/opt/conf`, and `/opt` exists but `/opt/conf` does not
- **THEN** the manifest records `conf` by its link, and `/opt/conf`, the route's next component, as absent
- **AND** a seat that creates `/opt/conf/git.config` is refused, naming `/opt/conf`: the link `conf` is unchanged, and `/opt/conf` is the first component found changed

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
- every alternates file;
- every global configuration location, and the command scope of the engine's environment.

The pins, the direction manifest and the namespace box SHALL all consume that resolver's typed result (decision 0071 ruling 5). One function SHALL make every canonical path a refusal names. Within a git directory, one reader SHALL read a small file, and one constructor SHALL make an I/O failure. One parser SHALL parse the index's gitlinks for the hands and the runtime. The nested walk SHALL map each error it meets by its variant, with no wildcard arm that decides the error (rulings 2 and 8).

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
