## ADDED Requirements

### Requirement: Git's routes to a repository's direction are one class

A repository's direction SHALL be what Git takes from the filesystem to decide, for that repository, which git directory, common directory and worktree it uses, which configuration files it reads, which hooks directory it runs hooks from, and which object directories it reads. A route SHALL be every filesystem object Git traverses or reads to reach any of these. That is:

- the `.git` entry or bare repository where its discovery stops;
- every component of every path it resolves on the way: each directory, and each symlink by its link and its target;
- every file whose bytes name the next step: a gitfile, a `commondir` file, an `objects/info/alternates` file, and a configuration file that sets `core.worktree`, `core.hooksPath`, `include.path` or `includeIf.<condition>.path`.

Configuration SHALL mean every configuration file Git reads for a repository in scope under the engine's environment, and every location of the global scope Git probes there, whether or not a file is there. Where that environment sets `GIT_CONFIG_SYSTEM` to a non-empty value, the system location it names SHALL be configuration too, whether or not a file is there, whatever `GIT_CONFIG_NOSYSTEM` holds. Git reads `GIT_CONFIG_NOSYSTEM` as a boolean, so `0`, `false` or an empty value still reads that location, and holding it where Git skips it holds more, never less. The engine's environment SHALL be the Git Brokkr's engine runs and exactly these variables of the process environment it runs in:

- `HOME`, `XDG_CONFIG_HOME`, `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM` and `GIT_CONFIG_NOSYSTEM`, which locate the global and system scopes;
- the command scope it carries: `GIT_CONFIG_COUNT`, each `GIT_CONFIG_KEY_<n>` and `GIT_CONFIG_VALUE_<n>` below that count, and `GIT_CONFIG_PARAMETERS`, through which Git hands `git -c` to the processes it starts.

The command scope's values are environment, outside the class (item 4). Every file a command-scope include names is configuration Git reads under the engine's environment, and is in the class wherever it lies. The installation's own system location, where `GIT_CONFIG_SYSTEM` does not move it and no file is there, is outside the class (item 4).

Each of `HOME`, `XDG_CONFIG_HOME`, `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_SYSTEM` that the engine's environment sets to a non-empty value SHALL be an absolute path with no component that is `.` or `..`. Otherwise the arm refuses (`git-direction-close-check`):

- a relative value names a file in whichever directory Git reads it from, and Git expands no `~` in these variables;
- a `.` or `..` component parts what Git reads from what Git reports. Git opens a global location as the kernel resolves it, while `git var GIT_CONFIG_GLOBAL` names it lexically normalized, and Git normalizes `GIT_CONFIG_SYSTEM` lexically before it reads it.

An empty value names what Git names: an empty `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM` names no location for its scope, an empty `XDG_CONFIG_HOME` is unset, and an empty `HOME` gives `/.config/git/config` and `/.gitconfig`.

The class SHALL be the routes of every repository in scope and everything they reach. It SHALL be closed by the rules of `git-direction-close-check` and `git-direction-box`. Those rules name only the data Git writes in ordinary work, and treat everything else on a route as direction. The class SHALL NOT be closed by a list of direction files.

The class SHALL hold at every span's close: the close check runs before any engine read and before the operator's next plain Git command after the span. While a span is open, the checkout is the seat's. No mount can pin a symlink's re-point or an entry a seat creates, so the box's pins narrow what a seat can change mid-span, and are not the class's guarantee. The guide SHALL say so.

That guarantee SHALL rest on no process of the seat's attempt running at the close. The close of an effect's span runs when the engine journals the effect's settled outcome, and the close of a sequence step's span when the engine settles the step, each after the attempt's report. The report returns only once the attempt's whole process tree is proven gone (decision 0006's addendum, #403): its process group, and every descendant the engine recorded, a `setsid` process included. An end that cannot be proven settles the effect `indeterminate` with its unresolved cleanup, and the run parks; the class claims nothing for that span. Its close still runs, and refuses any change it finds then. A process that outlives the close may change direction afterwards, and the operator's release of the attempt restores no claim for that span: the class claims again from the next span's arm, which records the checkout as it then finds it. The guide SHALL name this limit. It SHALL tell the operator, before releasing such an attempt, to end every process its cleanup names and to check the direction this class records in the checkout, or re-provision the worktree. Under the namespace box, every process of a call also ends with the box's PID namespace. The settlement residuals the operator accepted on 2026-09-28 are the class's residuals too; per-attempt cgroup containment (#472, decision 0080) closes them by construction.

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

#### Scenario: A `setsid` process a container-boundary call leaves (clarify Q20)

- **WHEN** a container-boundary seat's workspace call starts a `setsid` process that waits for the seat's driver to exit and then re-points `mods`
- **THEN** the call's process-group kill does not reach it, as `execute_container_enforces_deadline_even_when_setsid_grandchild_holds_pipes_open` shows, and the attempt's end does: the engine ends it with the attempt's tree before the report returns
- **AND** the span's close runs after that report, so `mods` names at the close what it names when the operator's next plain Git command runs
- **AND** a test through `Engine::drive` finds the process gone and `mods` unchanged when `drive` returns

#### Scenario: A process a namespace-boxed call leaves (clarify Q20)

- **WHEN** a namespace-boxed call starts a `setsid` process that re-points `mods` a second after the call's command exits
- **THEN** the process ends with the box's PID namespace, and `mods` is unchanged on the host

#### Scenario: An attempt whose end cannot be proven (clarify Q20, Q32)

- **WHEN** the engine cannot prove an attempt's tree gone, as when the kernel refuses a kill on a descendant that still runs
- **THEN** the effect settles `indeterminate` with its unresolved cleanup, and the run parks
- **AND** the span's close still runs, and refuses any change it finds then
- **AND** a change the surviving descendant makes after that close is refused neither by that span nor by the next span's arm, which records the checkout as it finds it: the operator's release of the attempt restores no claim for the span
- **AND** the guide tells the operator, before `brokkr runs operator release`, to end every process the cleanup names and to check the checkout's direction, or re-provision the worktree

#### Scenario: A global configuration location with no file (clarify Q1)

- **WHEN** the engine's environment sets `HOME` to `/h`, and sets neither `XDG_CONFIG_HOME` nor `GIT_CONFIG_GLOBAL`, and neither `/h/.gitconfig` nor `/h/.config/git/config` exists
- **THEN** both locations are in the class, as absent
- **AND** measured on Git 2.53.0, `git status` probes both with `access(2)`, and a `core.fsmonitor` in a `/h/.gitconfig` created afterwards runs on the next `git status`
- **AND** measured on Git 2.53.0, `git var GIT_CONFIG_GLOBAL` names both, one per line; with `XDG_CONFIG_HOME` set it names `$XDG_CONFIG_HOME/git/config` first; with `GIT_CONFIG_GLOBAL` set it names that file alone

#### Scenario: A system location the environment moves (clarify Q38)

- **WHEN** the engine's environment sets `GIT_CONFIG_SYSTEM` to an absent file in the worktree, and does not set `GIT_CONFIG_NOSYSTEM`
- **THEN** that location is in the class, as absent, and a seat that creates a file there is refused at close, naming it
- **AND** measured on Git 2.53.0, `git var GIT_CONFIG_SYSTEM` named that file while it was absent, `git status` probed it with `access(2)`, and a `core.fsmonitor` in a file created there ran on the next `git status`
- **AND** under `GIT_CONFIG_NOSYSTEM=1` Git read no file there, and the location is still held, which holds more than Git reads (clarify Q43)

#### Scenario: A false `GIT_CONFIG_NOSYSTEM` (clarify Q43)

- **WHEN** the engine's environment sets `GIT_CONFIG_SYSTEM` to an absent file in the worktree, and `GIT_CONFIG_NOSYSTEM` to `0`, `false` or an empty value
- **THEN** that location is in the class, as absent, and a seat that creates a file there is refused at close, naming it
- **AND** measured on Git 2.53.0, under each of those values `git var GIT_CONFIG_SYSTEM` named the file, and `git status` read a file created there and ran its `core.fsmonitor`
- **AND** Git skipped the file only under a value it reads as true, such as `1`, `yes`, `2` or `0x1`, and failed every command under one it cannot read, such as `maybe`

#### Scenario: Configuration under another environment (clarify Q17)

- **WHEN** the engine runs with `HOME=/srv/brokkr`, and the operator's own shell runs Git with `HOME=/home/op`
- **THEN** `/srv/brokkr/.gitconfig` and `/srv/brokkr/.config/git/config` are the global locations in the class
- **AND** `/home/op/.gitconfig` is outside the class, under item 4 of the requirement that names what lies outside, and the guide says so to an operator who runs Brokkr under a service user or another `HOME`

### Requirement: Every repository Git can enter from the worktree is in scope

The repositories in scope SHALL be:

- the operated repository;
- every module git directory and every linked-worktree administration directory beneath a git or common directory in scope. Beneath SHALL mean reached by the walk of that directory, through a symlinked `modules/` or `worktrees/` too;
- every repository Git's discovery would stop at from a directory the walk enters, or at an ancestor the walk tests. That is a `.git` entry of any type (directory, gitfile or symlink) under a name Git's discovery may open as `.git`: `.git` in any ASCII case, and any name that equals `.git` once the code points HFS+ ignores are removed, as Git's own `is_hfs_dotgit` judges. It is also a bare repository: a directory holding a `HEAD` that Git would read as one (a symbolic ref into `refs/`, a symlink into `refs/`, or an object id), together with either entries named `objects` and `refs`, or one named `commondir`. This test SHALL be no narrower than Git's own;
- by the same rules, every repository in scope from each of these.

A repository in scope SHALL be entered when the walk finds the way Git's discovery takes to it, from a directory the walk enters or an ancestor the walk tests: the operated repository, every repository a `.git` entry found there resolves to, under any name the class takes as `.git`, and every bare repository found there. A linked worktree the operator keeps inside the operated toplevel, or inside a git or common directory in scope, is among them, whether Git ignores the directory that holds it or not, since the walk enters its worktree. Whether the host's Git opens a `.git` entry, the arm's question for its git directory measures. Where it does not, the repository is still entered and recorded, and answers for no region.

Every other repository in scope SHALL be held: one that no `.git` entry the walk finds resolves to. That is:

- a module git directory after `git submodule deinit` or before `git submodule init`;
- the administration directory of a linked worktree whose worktree lies outside the operated toplevel and every git or common directory in scope, a sibling's;
- the administration directory of one whose worktree does not exist, a stale one's, or whose gitfile does not resolve back to it.

Where a stale administration directory's `gitdir` names a path inside the operated toplevel, or inside a git or common directory in scope, that path SHALL be recorded as absent (`git-direction-close-check`). No directory the walk enters leads Git's discovery to a held repository. Git takes direction from one only through a `.git` entry that names it, and that entry is one of three:

- an entry in a directory the walk enters, which the close refuses as a repository coming into scope;
- the gitfile at the path a stale administration directory names there, whose creation the close refuses through that path's absent record;
- an entry in a directory item 5 names: a sibling worktree, or a directory Git ignores that `git worktree list` does not name.

The walk SHALL enter the operated repository's toplevel. It SHALL also enter the worktree of each linked-worktree administration directory in scope, the directory holding the gitfile its `gitdir` names, where that directory lies inside the operated toplevel or inside a git or common directory in scope, whether the directories that hold it qualify or not. It SHALL enter every directory beneath each of these worktrees that qualifies by its own path. A path SHALL qualify by its own path when it is reached from one of these worktrees through no symlink and no `.git` entry, and it is tracked, holds a tracked path, or is not ignored, by the answers of the repository that answers for its region. A directory the walk reaches by its own path SHALL belong to the region of the nearest `.git` entry at or above it, the operated repository's own included, up to the next entry beneath, and no repository's answers are taken beneath that next entry. The operated repository SHALL answer for its own region, through the engine's pinned invocation. Any other repository an entry resolves to SHALL answer for that entry's region only where both of these hold. First, its worktree is the directory holding the entry, as Brokkr's resolution gives it. Second, the arm's question for its git directory and worktree, asked by discovery from that directory, answered the git directory the entry resolves to, the same directory by device and inode, with that directory as its toplevel: Git's discovery opened the entry there. Every initialized submodule answers for its region, and so does every linked worktree whose gitfile resolves back to it. Nothing in a region SHALL be taken as ignored, and its repository SHALL be asked no data question, where:

- the repository's worktree is another directory, as a `core.worktree` naming the operated toplevel makes it;
- Git's discovery did not open the entry, as on a volume that does not fold the entry's name to `.git`, or failed there, short of the deadline;
- the repository's data questions fail, short of the deadline (`git-direction-close-check`).

The close asks Git for no route, and takes each repository's standing from the arm, whose records it has found unchanged. Where worktrees overlap, the nearest entry decides, and the walk enters more, never less. The answers SHALL be Git's at the observation, through the engine's pinned invocation: at arm before any seat runs, and at close only after every recorded route compared clean. The ignored listing SHALL name a directory Git ignores whether or not it is empty. The pinned invocation reads a repository's own ignore files and its `info/exclude`, and no global, system or configured excludes file (decision 0164 pins `core.excludesFile=/dev/null`), so the walk enters every directory the operator's Git does not ignore, and more.

The walk SHALL follow a symlink that names a directory beneath the operated toplevel, or beneath a git or common directory in scope, where the symlink lies in a directory the walk enters through a symlink, or lies in one it enters by its own path and itself qualifies by its own path. It SHALL enter that target and every directory beneath it, whatever Git answers for them, since Git's discovery from a directory reached through a symlink starts at the target. Discovery then walks up from the target's canonical path. So the walk SHALL also test every ancestor of the target, up to the nearest directory it enters by its own path or the git or common directory the target lies beneath, for what discovery tests there: a `.git` entry under any name the class takes as `.git`, and the bare-repository shape. The walk SHALL enter each directory once, by its canonical path, and SHALL follow no other symlink. Its result SHALL NOT depend on the order it takes: a directory it reaches both by its own path and through a symlink is entered as a symlink's target is. It SHALL enter no `.git` entry by its own path: the git directory a `.git` entry resolves to is walked as a git directory (`git-direction-close-check`).

The walk's scope SHALL be part of the class. It is the set of paths that qualify by their own path and are a directory or a symlink the walk follows, as the tree and the arm's answers define it, whatever route the walk took to each first. At close, a path of the arm's scope SHALL refuse, naming it, when it is now:

- a symlink, where the arm found a directory;
- a symlink the walk would not follow, where the arm found one it followed: one naming a directory outside the operated toplevel and every git or common directory in scope, a path that does not exist, or no directory;
- a directory or symlink that no longer qualifies by its own path, even where a symlink still leads the walk to it.

Beyond the scope, a directory the arm's walk entered, or a symlink it followed, that lies in a directory the close's walk enters too, SHALL refuse, naming it, when it is now a symlink the walk would not follow. A path, of the scope or beyond it, that is now absent, or now neither a directory nor a symlink, leaves no place for discovery to start, and SHALL NOT refuse on that account. A directory made again at such a path in a later span is new to that span, whose arm records the checkout as it finds it: the class holds no path across spans, and item 5 names such a directory where Git ignores it. The directories the walk enters, and the ancestors it tests, are not records, and count against no budget.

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
- **AND** on a case-sensitive volume, Git's discovery does not open it, so its repository answers for no region, and holding it in scope refuses only a change no Git takes (clarify Q44)

#### Scenario: A name HFS+ opens as `.git` (clarify Q14)

- **WHEN** a walked directory holds an entry named `.g` U+200C `it`, where U+200C (zero width non-joiner) is a code point HFS+ ignores in names
- **THEN** it is a `.git` entry in scope, on every host
- **AND** on an HFS+ volume, discovery's `stat` of `.git` finds it, which is why Git's `is_hfs_dotgit` treats the name as `.git`; this rests on reading Git's source, since neither this host nor any CI host has an HFS+ volume
- **AND** on any other volume, Git's discovery does not open it, so its repository answers for no region, and holding it in scope refuses only a change no Git takes (clarify Q44)
- **AND** NTFS's equivalents of `.git` (short names, trailing dots and spaces) are Windows-only, and Windows is not a host (decision 0063)

#### Scenario: A module git directory through a symlinked `modules/` (clarify Q9)

- **WHEN** a git directory's `modules` is a symlink to a directory holding module git directories
- **THEN** each module git directory found there is a repository in scope, beneath that git directory, with its own budget

#### Scenario: A held repository (clarify Q29)

- **WHEN** `.git/modules/lib` remains after `git submodule deinit -f lib`, and `.git/worktrees/gone` remains after its worktree was deleted
- **THEN** both are repositories in scope, held: walked and recorded as git directories, each under its own budget
- **AND** a seat's change to `.git/modules/lib/config`, or to `.git/worktrees/gone/gitdir`, after arm is refused at close, naming it
- **AND** a seat that creates `lib/.git` naming `.git/modules/lib` is refused, as a repository that came into scope

#### Scenario: A linked worktree a seat adds inside the checkout (clarify Q35)

- **WHEN** a seat runs `git worktree add wt2` inside the operated toplevel, or `git worktree add build/wt` where `.gitignore` names `build/`
- **THEN** the new worktree is a repository that came into scope, and the close refuses, naming the canonical path of its new administration directory, `.git/worktrees/wt2` or `.git/worktrees/wt`
- **AND** measured on Git 2.53.0 with `core.hooksPath = .githooks` in the shared configuration, `git rev-parse --git-path hooks` in `wt2` answered `.githooks`, and a `post-index-change` hook a seat wrote into `wt2/.githooks` ran on `git status` there
- **AND** measured on Git 2.53.0, the operated repository's status showed only `!! build/`, `git worktree list` named `build/wt`, and a hook written into `build/wt/.githooks` ran on `git status` there, so an ignored directory gives no reason to leave a linked worktree out
- **AND** a linked worktree a seat adds outside the operated toplevel is item 5's, and its new administration directory closes clean (`git-direction-close-check`)

#### Scenario: A nested repository whose worktree is elsewhere (clarify Q40)

- **WHEN** `vendor/y/.git` is a gitfile naming a git directory whose `core.worktree` names the operated toplevel, and during the span a build clones a repository into `vendor/y/build/_deps/x-src`, which a `build/` pattern would ignore
- **THEN** the operated repository answers for its own region and nothing beneath `vendor/y`, and `y` answers for nothing, since its worktree is not `vendor/y`
- **AND** the walk takes nothing in `vendor/y`'s region as ignored, enters `vendor/y/build`, and the close refuses, naming the canonical `vendor/y/build/_deps/x-src/.git`
- **AND** `y`'s `core.worktree` route is recorded, so a seat that changes it is refused
- **AND** measured on Git 2.53.0, `git rev-parse --show-toplevel` run in `vendor/y` and in `vendor/y/build` answered the operated toplevel, `git status` there listed the toplevel's own files as untracked, and `y`'s `core.fsmonitor` ran with the toplevel as its working directory

#### Scenario: An entry Git does not open answers for no region (clarify Q44)

- **WHEN**, on a case-sensitive volume, a walked directory `X` holds a git directory named `.GIT` whose `info/exclude` names `build/`, and during the span a seat creates a repository in `X/build/evil`
- **THEN** the arm's route question from `X` fails, so the repository `.GIT` resolves to answers for no region, the walk takes nothing in `X`'s region as ignored and enters `X/build`, and the close refuses, naming the canonical `X/build/evil/.git`
- **AND** measured on Git 2.53.0, the operated repository listed `X/` as untracked and ignored nothing there, the route question from `X` answered `not a git repository`, exit 128, the explicit `--git-dir=X/.GIT` ignored listing named `build/`, and `git status` in `X/build/evil` ran the planted `core.fsmonitor`
- **AND** on a volume that folds `.GIT` to `.git`, as macOS's default does, Git's discovery opens it, the route question answers it, and its repository answers for its region

#### Scenario: A linked worktree the operator keeps in an ignored directory (clarify Q41)

- **WHEN** the operator's linked worktree `.worktrees/feature` exists at arm, `.gitignore` names `.worktrees/`, and the shared configuration sets `core.hooksPath = .githooks`
- **THEN** the walk enters `.worktrees/feature` as a region its repository answers for, and that repository is entered
- **AND** the manifest records the path its `gitdir` names, `.worktrees` and `.worktrees/feature` by identity and the gitfile by its bytes, and the hooks directory `.worktrees/feature/.githooks`, present or absent
- **AND** a seat that rewrites `.worktrees/feature/.git` to name a repository it planted beneath `.git/objects/`, or writes a hook into `.worktrees/feature/.githooks`, is refused at close, naming the canonical path it changed
- **AND** measured on Git 2.53.0, the operated status showed only `!! .worktrees/`, and `git worktree list` named the worktree, before the gitfile's rewrite and after it; `git status` in `.worktrees/feature` ran a hook written into its `.githooks`, and after the rewrite ran the planted repository's `core.fsmonitor`

#### Scenario: A stale linked worktree inside the checkout (clarify Q41)

- **WHEN** `.git/worktrees/gone` remains, and its `gitdir` names `.worktrees/gone/.git`, which does not exist at arm
- **THEN** the administration directory is held, and the manifest records the canonical `.worktrees/gone` as absent
- **AND** a seat that creates `.worktrees/gone/.git` naming `.git/worktrees/gone` is refused at close, naming the canonical `.worktrees/gone`
- **AND** measured on Git 2.53.0, `git worktree list --porcelain` marked the worktree `prunable` while its path was missing, and dropped that mark once a gitfile was written back there; a hook in `.worktrees/gone/.githooks` then ran on `git status` there

#### Scenario: An ignored build tree

- **WHEN** a directory that Git ignores holds no tracked path, as this repository's own `target/` does, the arm's walk did not enter it either, and no symlink the walk follows leads to it
- **THEN** the walk does not enter it, and a repository inside it is outside the class, for the reason this capability names

#### Scenario: A tracked path beneath an ignored directory

- **WHEN** a directory Git ignores holds a tracked path, such as a submodule's gitlink
- **THEN** the walk enters it, and every directory on the way to the tracked path

#### Scenario: A walked directory untracked and ignored (clarify Q19)

- **WHEN**, after arm, a seat untracks every path in a tracked `src/`, adds `src/` to `.gitignore`, and creates in `src` a repository whose configuration sets `core.fsmonitor`
- **THEN** the close refuses, naming the canonical `src`: it qualified by its own path at arm, and no longer does
- **AND** measured on Git 2.53.0, the ignored listing then names `src/`, and a plain `git status` run in `src` runs that fsmonitor

#### Scenario: A walked directory replaced by a symlink (clarify Q19)

- **WHEN**, after arm, a seat moves a tracked `sub/` aside and puts in its place a symlink to `.git/objects/evil`, which holds a repository whose configuration sets `core.fsmonitor`
- **THEN** the close refuses, naming the canonical `sub`, a directory of the arm's scope that is now a symlink
- **AND** measured on Git 2.53.0, `git rev-parse --absolute-git-dir` run in `sub` answers `.git/objects/evil/.git`, and a plain `git status` there runs that fsmonitor

#### Scenario: A new symlink into a git directory's data (clarify Q19)

- **WHEN**, after arm, a seat creates in a walked directory a symlink `helpers` to `.git/objects/evil`, which holds a `.git` entry
- **THEN** the walk follows `helpers` and enters `.git/objects/evil`, and the close refuses, naming the canonical `.git/objects/evil/.git`, a repository that came into scope
- **AND** measured on Git 2.53.0, `git rev-parse --absolute-git-dir` run through a symlink answers for the symlink's target, not for the directory holding the link

#### Scenario: A symlink to a directory the walk already enters

- **WHEN** a walked directory holds a symlink to another walked directory, or to one of its own ancestors
- **THEN** the walk enters no directory twice, and nothing refuses on that account

#### Scenario: A directory reached by its own path and through a symlink (clarify Q28)

- **WHEN** a tracked `src/` holds `main.c` and a tracked directory `include/`, the toplevel holds a tracked symlink `include` naming `src/include`, and after arm a seat untracks every path in `src/include`, adds it to `.gitignore`, removes the symlink, and creates in `src/include` a repository whose configuration sets `core.fsmonitor`
- **THEN** the close refuses, naming the canonical `src/include`: it qualified by its own path at arm, whichever route the walk took to it first
- **AND** measured on Git 2.53.0 with `src/include` the only directory in `src`, the ignored listing then named `src/` and `src/include/`, and a plain `git status` run in `src/include` ran that fsmonitor

#### Scenario: A directory ignored while a symlink still leads to it (clarify Q28)

- **WHEN**, after arm, a seat untracks and ignores `src/include` in the same layout, and leaves the symlink `include` in place
- **THEN** the close refuses, naming the canonical `src/include`, though the walk still enters it through `include`
- **AND** so no later span can remove the symlink and plant a repository there unrefused, as that span's arm would no longer count `src/include` in its scope

#### Scenario: A directory the walk entered only through a symlink (clarify Q28)

- **WHEN** an untracked symlink `out` that Git does not ignore names `build/out`, `build/` is ignored, and after arm a seat removes `out` and creates a repository in `build/out`
- **THEN** no refusal of this class follows, under item 5: no symlink the walk follows leads to `build/out` any longer, and its own path is ignored
- **AND** a seat that instead re-points `out` to a directory outside the operated toplevel, or to a path that does not exist, or adds `out` to `.gitignore`, is refused, naming the canonical `out`

#### Scenario: A repository on discovery's way up from a symlink's target (clarify Q28)

- **WHEN**, after arm, a seat creates `.git/objects/ab/cd` and a repository at `.git/objects/ab/.git`, and in a walked directory a symlink `helpers` naming `.git/objects/ab/cd`
- **THEN** the walk follows `helpers`, tests `.git/objects/ab` on discovery's way up, and the close refuses, naming the canonical `.git/objects/ab/.git`, a repository that came into scope
- **AND** a seat that gives `.git/objects/ab` itself a `HEAD`, `objects` and `refs` instead is refused the same way, naming the canonical `.git/objects/ab`
- **AND** measured on Git 2.53.0, `git rev-parse --absolute-git-dir` run in `helpers` answered `.git/objects/ab/.git`; with the bare shape instead it answered `.git/objects/ab`, which `--is-bare-repository` called bare

#### Scenario: A symlink in a directory reached through a symlink (clarify Q28)

- **WHEN** a followed symlink `latest` names `build/x`, which holds a symlink `y` naming `src/z`, and after arm a seat re-points `y` to a directory outside the operated toplevel
- **THEN** the close refuses, naming the canonical `build/x/y`: the arm's walk followed it, the close's walk enters `build/x`, and `y` now names a directory the walk would not follow

#### Scenario: A submodule's own ignored build tree (clarify Q33)

- **WHEN** an initialized submodule `lib` holds a `.gitignore` of `build/`, and during the span a build clones a repository into `lib/build/_deps/x-src`
- **THEN** the walk takes `lib`'s own answers in `lib`'s worktree, does not enter `lib/build`, and the close is clean
- **AND** measured on Git 2.53.0, the superproject's ignored and untracked listings named nothing beneath `lib/`, its status was clean, and `lib`'s own ignored listing named `build/`

#### Scenario: A visible symlink into an ignored build tree (clarify Q33)

- **WHEN** an untracked symlink `latest` that Git does not ignore names the ignored `build/`, and during the span a build clones a repository into `build/_deps/x-src`
- **THEN** the walk follows `latest`, enters `build/_deps/x-src`, and the close refuses, naming its canonical `.git`
- **AND** the run parks, which is a cost this change accepts and the guide names, with its remedy: a symlink `.gitignore` names is not followed

#### Scenario: An ignored symlink (clarify Q33)

- **WHEN** `.gitignore` names a symlink `latest` that names the ignored `build/`, and during the span a build clones a repository into `build/_deps/x-src`
- **THEN** the walk does not follow `latest`, and the close is clean
- **AND** measured on Git 2.53.0, a pattern `lnk` puts a symlink `lnk` in the ignored listing as a file, and a pattern `lnk2/` leaves a symlink `lnk2` untracked

#### Scenario: A directory only ignored entries now fill (clarify Q33)

- **WHEN** an untracked directory `out/` that Git does not ignore holds `notes.txt` and `b.o` at arm, `*.o` is ignored, and a seat's `git clean -d -f` removes `notes.txt`
- **THEN** the close refuses, naming the canonical `out`: Git now names `out/` in its ignored listing, so it no longer qualifies by its own path
- **AND** the run parks, which is a cost this change accepts and the guide names
- **AND** measured on Git 2.53.0, `git status --ignored` then showed `!! out/`, the ignored listing named `out/`, and `git check-ignore out` matched no pattern

#### Scenario: An empty directory a pattern ignores (clarify Q33)

- **WHEN** an empty `build/` exists at arm, `.gitignore` holds `build/`, and a build fills it during the span
- **THEN** the arm's ignored listing named `build/`, the walk entered it neither at arm nor at close, and the close is clean
- **AND** measured on Git 2.53.0, the ignored listing names an empty `build/` only when asked without `--no-empty-directory`, which `observe_worktree_git` passes at `d089a694b3`

#### Scenario: A directory only the operator's global excludes ignore (clarify Q33)

- **WHEN** the repository's own ignore files do not name `.venv/`, the operator's global excludes file does, and during the span a tool clones a repository into `.venv/src/pkg`
- **THEN** the walk enters `.venv`, and the close refuses, naming the canonical `.venv/src/pkg/.git`
- **AND** the run parks, which is a cost this change accepts and the guide names, with its remedy: listing the directory in the repository's own `.gitignore`

#### Scenario: A directory a build creates and ignores (clarify Q19)

- **WHEN** a seat's build creates, during the span, a directory that Git ignores at close, as pytest makes `.pytest_cache` with a `.gitignore` of `*`
- **THEN** the arm's walk did not enter it, and the close neither enters it nor refuses it

#### Scenario: A commission that ignores a directory the arm entered (clarify Q19)

- **WHEN** a commission's work adds to `.gitignore` an untracked directory `out/` that existed, unignored, at arm, or a build writes a `.gitignore` of `*` into it
- **THEN** the close refuses, naming the canonical `out`, and the run parks for the operator, which is a cost this change accepts
- **AND** measured on Git 2.53.0, a `.gitignore` of `*` inside `out/` makes the ignored listing name `out/`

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
4. **The operator's environment:** environment variables, the values of the command scope, the Git installation's own programs and templates, the installation's own system configuration location where `GIT_CONFIG_SYSTEM` does not move it and no file is there, and configuration Git reads only under an environment other than the engine's, a command scope the engine's environment does not carry among them.
   - Under the namespace box a seat writes none of these values, programs or locations.
   - Creating a file at the installation's own system location needs write access to the Git installation's own prefix, and a seat with that access can replace Git's programs. That reason does not hold for a location `GIT_CONFIG_SYSTEM` names, which can lie anywhere, so such a location is in the class, present or absent.
   - Brokkr observes the environment it runs in: the global locations it selects, and the command scope it carries. An operator who runs Git under another environment, whose configuration names a file a seat can write, has handed that file to the seat, as `git -c core.hooksPath=<a worktree directory>` hands that directory. The guide says so.
   - A location variable the engine's environment holds relative, or with a `.` or `..` component, names no single location. The arm refuses it, so this item leaves no such value out.
   - Under the container boundary, which builds no mount namespace (decision 0142), the outer container is what bounds a seat's writes to the installation and to every home directory in it.

   This item covers no configuration file Git reads under the engine's environment, a file its command scope includes among them, no global location it probes there, and no system location `GIT_CONFIG_SYSTEM` names: those are in the class, wherever they lie.
5. **Discovery started from a directory the walk does not enter:**
   - a directory that does not qualify by its own path, where it did not qualify at its span's arm either, one absent then included, whatever an earlier span's scope held; or one that only a symlink led the arm's walk to, where no symlink the walk follows leads any longer. A linked worktree's worktree inside the operated toplevel, or inside a git or common directory in scope, is none of these, and neither is the path a stale one names there;
   - a directory beneath a `.git` entry, reached by its own path, other than an ancestor the walk tests on discovery's way up from a followed symlink's target;
   - any directory outside the operated toplevel and every git or common directory in scope, however it is reached, a sibling linked worktree among them, with the paths a held repository's configuration resolves against such a worktree.

   The reasons:
   - The operator's plain Git, run from the toplevel, neither lists nor enters an ignored directory. Walking ignored build trees at every arm and close is not affordable, and build tools create repositories there in ordinary work, such as CMake's `FetchContent` and npm's Git dependencies. A directory that qualified by its own path at a span's arm cannot stand at that span's close outside the scope without the close refusing it, and a visible symlink that leads from a walked directory into an ignored one is followed.
   - A directory removed in one span and made again, ignored, in a later one is new to that later span, as every directory a seat makes and Git ignores is. One span can make a new ignored directory inside a walked one, beside the operator's own files, and plant a repository there. So splitting a deletion from a re-creation across spans reaches nothing one span does not, and holding a removed path across spans would need engine state no journal holds. The deletion of tracked paths shows in the span's delta, which the gates and the operator read.
   - A linked worktree is no such directory: `git worktree list` names it wherever it lies, and the operator enters it to read the work. Inside the operated toplevel, whether Git ignores the directory that holds it or not, one the operator keeps is entered and walked, a stale one's path is recorded as absent, and one a seat adds is refused (`git-direction-close-check`).
   - A directory the arm's walk entered only through a symlink is reached, once no followed symlink leads there, only by its own path, which Git ignores or which lies beneath a `.git` entry. A followed symlink that is re-pointed out of the class, made to name nothing, or ignored is refused. An ignored symlink is not followed, as an ignored directory is not entered: Git's listing hides both from the operator.
   - No operator command starts inside a `.git` directory by its own path. A symlink that leads into one from a walked directory is followed, with the ancestors discovery walks up through, and a bare repository in the worktree is walked like any other directory.
   - A directory outside the operated toplevel and every git or common directory in scope belongs to neither the operated repository nor a repository nested in it, which is what the class covers.
   - Under the namespace box, a seat writes outside the checkout only through a bind the operator declared read-write, or not at all. A sibling worktree is not mounted, and a private-common lane shows the seat only a private copy of the shared store (decision 0138).
   - Under the container boundary, the outer container bounds a seat's writes outside the operated checkout. A seat that can write there can already rewrite the container user's shell startup files and every program in a directory of that user's `PATH` it can write, and a seat that can write a sibling worktree can rewrite every program that worktree's own builds and tests run. Holding only Git's direction there would close nothing.
   - A sibling worktree that a Brokkr run operates is armed and closed by that run's own manifest.
   - The common directory is walked whole, so every sibling's administration directory under its `worktrees/` is recorded with it, as at `d089a694b3`.
   - A held repository's paths that resolve against a sibling's worktree are the sibling's own direction, which Git takes only when discovery starts in the sibling.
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

- **WHEN** the engine's environment does not set `GIT_CONFIG_SYSTEM`, no file is at the installation's own system location, such as `/etc/gitconfig`, and a seat creates one
- **THEN** no refusal of this class follows, under item 4
- **AND** a namespace-boxed seat cannot create one there, and a container-boundary seat that can could equally replace the Git the operator runs

#### Scenario: A sibling linked worktree (clarify Q5)

- **WHEN** a container-boundary seat rewrites the `.git` gitfile of a sibling linked worktree outside the operated toplevel, or writes a hook into that sibling's `.githooks`, which a relative `core.hooksPath` in the shared configuration names there
- **THEN** no refusal of this class follows, under item 5
- **AND** a namespace-boxed seat cannot reach that sibling, because the box mounts no sibling worktree
- **AND** a seat that changes the sibling's administration directory under the common directory's `worktrees/` is refused at close, naming it, since the common directory is walked whole
- **AND** the arm asks Git nothing of that administration directory, which is held, so the sibling's `.githooks` is neither asked about nor recorded (clarify Q29)

#### Scenario: A symlink that leaves the operated toplevel (clarify Q19)

- **WHEN** a walked directory holds a symlink to a directory outside the operated toplevel and every git or common directory in scope
- **THEN** the walk does not follow it, and a repository behind it is outside the class, under item 5
- **AND** a seat that replaces a directory the arm's walk entered by such a symlink is still refused, naming that directory, as a walked directory that is now a symlink
- **AND** a seat that re-points a symlink the arm's walk followed to such a directory is refused, naming the symlink (clarify Q28)

#### Scenario: A repository inside an ignored tree

- **WHEN** a seat creates a repository inside a directory that Git ignores, that holds no tracked path, and that the arm's walk did not enter
- **THEN** no refusal of this class follows
- **AND** the reason is that the operator's plain Git, run from the toplevel, neither lists nor enters that directory, that walking ignored build trees at every arm and close is not affordable, and that build tools create repositories there in ordinary work
- **AND** the guide names this as a limit: an operator who runs Git inside an ignored build tree takes direction from whatever repository a build or a seat left there

#### Scenario: A directory deleted in one span and made again, ignored, in the next (clarify Q36)

- **WHEN**, in one span, a seat untracks every path in a walked `src/`, adds `src/` to `.gitignore`, and removes `src`, and in the next span makes `src` again holding a repository whose configuration sets `core.fsmonitor`
- **THEN** the first span's close does not refuse on `src`'s account, since nothing stands there, and the second span's arm finds no `src`, so `src` is not in its scope
- **AND** the second span's close does not refuse, under item 5: `src` is a directory made during the span that Git ignores, as a new `src/gen/` made and ignored in one span is
- **AND** measured on Git 2.53.0, the ignored listing was empty after the first span's steps and named `src/` after the second's, and `git status` run in `src` ran the fsmonitor; a new `src/gen/` ignored by a new `src/.gitignore`, holding such a repository, was named `src/gen/` by the ignored listing, and `git status` run there ran its fsmonitor
- **AND** the guide names this limit with item 5's, and a test pins it (`git-direction-measurement`)
- **AND** a seat that does both steps in one span is refused at its close, naming the canonical `src`, as a directory of the scope that stands outside it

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

It SHALL supersede its own rulings 2 and 3 where they claim more than this change delivers. Decisions 0164 and 0165 SHALL be amended in place where they say otherwise, each amendment saying so and naming decision 0166, each decision keeping `proposed`, and decision 0164 ruling 4 keeping verbatim the operator's words of 2026-12-15 it opens with:

- decision 0164 ruling 4's box bullet: the default `hooks` is on a tmpfs only where it is a directory and not a symlink. An absent or symlinked `hooks` gets no mount, and decision 0166's close check holds it;
- decision 0165 ruling 2: a nested git directory's `hooks` is bound read-only only where it is a directory and not a symlink, under the same rule;
- decision 0165 ruling 4: a symlink entry records its link bytes, and what it names is recorded in its own right, a regular file by its bytes' digest and executable bit and never by its inode.

Four further records SHALL say the same:

- the decision index row;
- the direction paragraph of `docs/guides/journal-and-verification.md`;
- the box's claims in `docs/security-model.md`;
- the guide's note on layouts the box refuses.

The guide SHALL also name the costs and limits this change accepts:

- a seat's change to a class member is refused, the commission's work included;
- the class claims nothing for a plain Git command run in a checkout while a span holds it;
- the operator's own edit of a global configuration file, or of a system file `GIT_CONFIG_SYSTEM` names, during a span is refused, whatever `GIT_CONFIG_NOSYSTEM` holds;
- configuration read under another environment, a command scope the engine's environment does not carry among them, and a sibling worktree, are outside the class;
- discovery from inside a directory Git ignores is outside it too, whatever the directory's name or history, one a seat removed in an earlier span and made again included;
- a seat that adds a linked worktree inside the checkout parks the run, in an ignored directory too, and cannot remove it in a later call of the span, whose box pins it;
- a linked worktree the operator keeps inside the checkout, in an ignored directory too, is walked as the checkout is. A change there that the close refuses in the checkout parks the run, the operator's own during a span included, and so do removing or re-pointing that worktree and making a stale one's path there;
- a nested repository whose `core.worktree` names another directory, or whose entry the host's Git does not open or cannot use, has its whole region walked, so a repository a build makes there parks the run;
- a commission that ignores a directory or symlink of the walk's scope, or replaces a directory by a symlink, parks;
- a directory of the walk's scope that Git names ignored at close because only ignored entries remain in it, as after `git clean -d`, parks;
- a visible symlink into an ignored build tree makes the walk enter that tree, so a repository a build makes there parks the run; a symlink `.gitignore` names is not followed;
- a directory only the operator's global or configured excludes file ignores is walked, so a repository a tool makes there parks the run; listing it in the repository's own `.gitignore` removes that cost;
- a Git question that reaches its deadline of 120 seconds parks the run;
- a location variable that is relative, or holds a `.` or `..` component, refuses every arm until it is made absolute;
- a Git older than 2.42 cannot name the global locations at arm;
- the class claims nothing for a span whose attempt's end could not be proven, and the attempt's release restores no claim. So before releasing it, the operator ends the processes its cleanup names and checks the checkout's direction, or re-provisions the worktree.

This round SHALL take no new decision number.

#### Scenario: The records after this change

- **WHEN** this change lands
- **THEN** decision 0166 says the box pins no symlink, and that the close check holds a symlink's re-point and every entry a seat creates
- **AND** the journal guide no longer says that a box refuses every nested indirection outside its mounts, and names the git-new-workdir and `repo` box refusal with its follow-up
- **AND** the security model's paragraph on the writable git common directory names what the close check refuses, in place of the `extensions.worktreeConfig` route it calls known-open, which decision 0164 now refuses
- **AND** the guide names each cost and limit above

#### Scenario: The amended neighbours (clarify Q27)

- **WHEN** this change lands
- **THEN** decision 0164 ruling 4 and decision 0165 rulings 2 and 4 each carry, in place, an amendment that names decision 0166 and states the rule above
- **AND** decision 0164 ruling 4 still opens with the operator's words of 2026-12-15, and both decisions keep `proposed`
