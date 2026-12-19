## ADDED Requirements

### Requirement: One corpus holds the ordinary layouts, the reported routes and every kind of route

The measurement SHALL build its layouts with one set of shared test builders (decision 0071 ruling 9). Every layout SHALL run its Git under an engine environment the test supplies, with its own `HOME` and its own command scope or none, and never the developer's or the runner's own: a harness may set `GIT_CONFIG_PARAMETERS` in the process environment, as the seat's own did. The corpus SHALL hold at least the following.

- **The commission's ordinary layouts:**
  - a plain repository;
  - 24 initialized submodules, one with a slashed name, one nested inside another, and one gitlink left uninitialized;
  - git-lfs, with its filter configured in the test's own global configuration;
  - a linked worktree, and a linked worktree's initialized submodule, each boxed with and without a private common store (decision 0138);
  - git-new-workdir;
  - an Android `repo` project checkout;
  - a shared hooks directory, four ways:
    - a symlinked `.git/hooks` naming an absolute directory outside the worktree;
    - a symlinked `.git/hooks` naming a tracked directory inside it;
    - an absolute `core.hooksPath` outside the worktree;
    - a relative `core.hooksPath` inside it.
  - a shallow clone.
- **The routes round 19 reported:**
  - the gitfile route through an in-worktree symlink;
  - a `commondir` routed through one;
  - a symlinked nested `.git`;
  - a nested `commondir` into an in-worktree bare mirror.
- **One layout for each route kind the class adds:**
  - a configuration include into the worktree;
  - an `includeIf` include;
  - `core.worktree`;
  - alternates;
  - a tracked bare repository, and one with no `hooks`;
  - a separate git directory inside the worktree, and one outside it;
  - a box over a subdirectory;
  - a symlinked `modules/` and a symlinked `info/`;
  - an engine environment with no global configuration file, and one whose global configuration includes a file and names a hooks directory;
  - an operated repository with no `.git/hooks`, and a module git directory made with `--template=`;
  - a tracked `core.hooksPath` directory, and a hooks directory a tool regenerates;
  - a sibling linked worktree outside the operated toplevel, as a layout outside the class;
  - a worktree holding a tracked directory, an untracked directory Git does not ignore, and symlinks to a walked directory, into an ignored directory, into `.git/objects` and outside the operated toplevel;
  - a repository with `core.splitIndex = true`, and, on a host whose Git has the built-in FSMonitor, one with `core.fsmonitor = true`;
  - a tracked symlink naming a tracked directory (`include` naming `src/include`), an untracked symlink Git does not ignore into an ignored directory, an ignored symlink naming a directory, and, beneath a followed symlink's target, a symlink naming a walked directory;
  - a submodule whose own `.gitignore` ignores its build directory, an empty directory a pattern ignores, and a directory only an excludes file outside the repository ignores;
  - a submodule after `git submodule deinit`, and a stale linked worktree's administration directory;
  - an engine environment whose command scope includes a file in the worktree;
  - an engine environment whose `GIT_CONFIG_SYSTEM` names an absent file in the worktree, under `GIT_CONFIG_NOSYSTEM=0`;
  - a linked worktree the operator keeps inside the toplevel, in a directory Git ignores, with a relative `core.hooksPath` in the shared configuration, and a stale linked worktree whose path lies there;
  - a nested git directory named `.GIT`, whose `info/exclude` ignores a directory beside it;
  - a nested `.git` file Git cannot parse, a nested repository with an unknown repository extension, and a nested repository whose `core.worktree` names the operated toplevel. Measured on Git 2.53.0, `git status` at the toplevel succeeds beside each of them.

#### Scenario: Every layout is one Git reads

- **WHEN** the corpus is built
- **THEN** `git status` succeeds at each layout's toplevel, so no layout Git cannot read is taken as evidence

### Requirement: The Git behaviour the class rests on is asserted against the host's Git

Every behaviour of Git that the class states as measured SHALL be asserted by a test, run with the operator's plain Git on every CI host, which prints its Git version. Each test SHALL observe Git's behaviour through a marker program or Git's own answer, and assert the behaviour the class states. The behaviours are:

- `commondir` is followed once, not as a chain;
- a `post-index-change` hook runs on `git status` and `git diff` when they refresh the index;
- a file an `include.path` names in the worktree is read as configuration, and its `core.fsmonitor` runs on `git status`;
- an `includeIf.onbranch:` include applies once HEAD names a matching branch;
- a relative `core.hooksPath` resolves against the toplevel, from a subdirectory too;
- under the default `safe.bareRepository`, an embedded bare repository captures discovery from its own directory and below it, and its `core.fsmonitor` runs there;
- on a case-insensitive volume, discovery opens `.GIT` as `.git`;
- `git count-objects -v` reports each alternate;
- `git status` reads a global configuration file created where none was, and runs its `core.fsmonitor`;
- where Git is 2.42 or later, `git var GIT_CONFIG_GLOBAL` names the global locations the manifest computes for the test's environment;
- `git ls-files --stage` blocks on a FIFO index and on a FIFO include target, and `git ls-files --others --ignored --directory --exclude-standard` blocks on a FIFO `.gitignore`, each until a short deadline kills it;
- `git submodule update --init` refuses `update = !command` from `.gitmodules`, and ignores a submodule name holding `..`;
- `git fetch --deepen 1` rewrites `shallow` in a shallow clone;
- Git's discovery from a directory reached through a symlink starts at the symlink's target;
- a `.gitignore` of `*` inside a directory makes the ignored listing name that directory;
- `git config` rewrites a configuration file, and a symlinked one's target, by lock and rename, so a value it already held leaves a new inode and the same bytes;
- under `core.splitIndex = true`, `git add` and `git commit` write `sharedindex.<hex>` in the git directory;
- where the host's Git has the built-in FSMonitor, `git status` under `core.fsmonitor = true` creates `fsmonitor--daemon.ipc` and `fsmonitor--daemon/cookies/` in the git directory, and where it has none, the test says so with the Git version;
- a command-scope include, carried by `GIT_CONFIG_COUNT` and by `GIT_CONFIG_PARAMETERS`, is read and reported with its origins, its `core.fsmonitor` runs on `git status`, and Git refuses a relative path there;
- Git's discovery from a symlink's target walks up the target's ancestors, and stops at a `.git` entry or a bare repository there;
- the ignored listing names an empty directory a pattern ignores only when asked without `--no-empty-directory`, and names a directory whose remaining entries are all ignored;
- a pattern without a trailing slash puts a symlink in the ignored listing as a file, and one with a trailing slash does not match it;
- the superproject's listings name nothing beneath an initialized submodule's worktree, and the submodule's own ignored listing names its ignored directories;
- in a sibling linked worktree, a relative `core.hooksPath` from the shared configuration resolves against the sibling's toplevel;
- Git finds no repository in a deinit'ed submodule's directory under the ceiling, and cannot start in a deleted worktree;
- `git gc` prunes a stale worktree's administration directory once `gc.worktreePruneExpire` has passed;
- after `git worktree add` inside the toplevel, a relative `core.hooksPath` from the shared configuration resolves inside the new worktree, and a hook there runs on `git status` in it; `git worktree list` names a linked worktree inside an ignored directory;
- a directory deleted and made again, ignored, holding a repository, is named by the ignored listing, and that repository's `core.fsmonitor` runs on `git status` there; so does a new directory ignored inside a walked one;
- `git config --show-origin --show-scope --list` names the system, global, local, worktree and command scopes in that order, the `GIT_CONFIG_COUNT` pairs before `GIT_CONFIG_PARAMETERS`;
- `GIT_CONFIG_SYSTEM` moves the system location to the path it names, present or absent: `git var GIT_CONFIG_SYSTEM` names it, `git status` reads a file created there and runs its `core.fsmonitor`, and `GIT_CONFIG_NOSYSTEM` stops it;
- Git answers `invalid gitfile format` for a `.git` file it cannot parse, and does not go on up past it; a nested repository with an unknown repository extension fails every question;
- a nested repository's `core.worktree` can name another directory, which `git rev-parse --show-toplevel` then answers from the directory holding its entry;
- `git worktree list` names a linked worktree in a directory Git ignores, before its gitfile is re-pointed and after; a hook in its relative hooks directory runs on `git status` there; and a gitfile written back at a stale worktree's path takes away its `prunable` mark;
- Git reads a relative `GIT_CONFIG_GLOBAL` from the directory it starts in and from the toplevel, and expands no `~` there; `git var GIT_CONFIG_GLOBAL` names a location with a `..` component lexically normalized, while `git status` opens it as the kernel resolves it; Git reads `GIT_CONFIG_SYSTEM` lexically normalized; an empty `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM` names no location, and an empty `HOME` gives `/.config/git/config` and `/.gitconfig`;
- Git reads `GIT_CONFIG_NOSYSTEM` as a boolean: under `0`, `false` and an empty value it reads the `GIT_CONFIG_SYSTEM` location, and under `1`, `yes` and `2` it does not;
- on a case-sensitive volume, Git's discovery from a directory holding a git directory named `.GIT` finds no repository under the ceiling, while an explicit `--git-dir` listing of it answers.

#### Scenario: A Git that behaves otherwise

- **WHEN** a CI host's Git behaves otherwise in any of these, for example by following `commondir` as a chain
- **THEN** that test fails, naming the behaviour and the Git version
- **AND** the class is amended before the change lands, never the test

#### Scenario: Case on a case-sensitive volume

- **WHEN** the case test runs on a case-sensitive volume, such as Linux CI's
- **THEN** it asserts that discovery does not open `.GIT` there, and the class still holds `.GIT` in scope, its repository answering for no region (clarify Q44)
- **AND** on macOS's default volume it asserts that discovery does

#### Scenario: A Git without `git var GIT_CONFIG_GLOBAL`

- **WHEN** the host's Git is older than 2.42
- **THEN** that one assertion is skipped, saying so with the Git version, and the arm's fallback is shown by the closure seam that makes the question unanswered

### Requirement: A census measures every path Git touches on its routes

On Linux, where boundary evidence is required, a census SHALL trace with `strace -f` the operator's plain Git, and every process it starts. It SHALL run, in every corpus layout, between an arm and a close of the direction manifest:

- `git status`, `git diff`, `git log -1 -p`, `git commit --allow-empty -m census`, `git switch -c census`, `git submodule status --recursive`, `git worktree list` and `git gc --auto`, from the toplevel, with an output that is not a terminal, so Git starts no pager and no editor;
- `git rev-parse --absolute-git-dir`, from every directory the walk enters, and through every symlink it follows.

It SHALL run under the layout's own engine environment, with an isolated `HOME` holding the layout's own global configuration, and the layout's own command scope or none. Its close SHALL be clean, so an ordinary command whose writes the close would refuse fails the census, naming the path. Every path named in a file-system call, found or absent, SHALL be resolved as the kernel resolved it and classified. The classes are defined by where a path lies, and SHALL be tried in this order, a path taking the first it fits:

1. **Routes:** a destination Git reports, or a directory or symlink on the path Git spelled to reach one. The destinations are its git, common and hooks directories and its worktree; its configuration files, its include paths, the global configuration locations and a system location `GIT_CONFIG_SYSTEM` names; and its alternates.
2. **Git-administered content:** any other path beneath a git, common or hooks directory in scope.
3. **Discovery beneath the toplevel:** a directory, or a name Git's discovery opens or tests (a name it may open as `.git`, `HEAD`, `objects`, `refs`, `commondir` or `gitdir`), beneath the operated toplevel, beneath a symlink target the walk follows, or at an ancestor of one that the walk tests.
4. **Other worktree content:** any other path beneath the operated toplevel.
5. **Outside:** any other path, the installation's own system configuration location and Git's installation among them.

Every path fits class 4 or class 5 by where it lies, so the classes partition the trace and no path is in none. The census SHALL fail, naming the path, on:

- a class-1 path the arm-time manifest does not record, an absent one as absent at its canonical form, unless the refusal of additions in a directory the manifest walks covers it;
- a class-2 path whose name the data list does not hold, and that the manifest neither records nor covers by the refusal of additions in the directory that holds it;
- a class-3 path in a directory the walk's rules enter, or at an ancestor they test, by the arm's own answers, when the arm's walk did not enter or test it.

Classes 4 and 5 fail nothing. A path there bears direction only if Git neither reports it nor spells a route to it, and the sweep covers that case: it creates every absent path the census saw Git probe that it may create.

Every program executed SHALL be one of:

- the Git installation's own;
- the shell through which Git runs a hook or a configured command line (`/bin/sh`), or the interpreter a recorded hook's first line names;
- a hook file the manifest records;
- the program a configuration command line in the layout names;
- a program that one of the last three starts in turn, which item 1 of the class leaves out.

The census SHALL fail, naming the program, on a program that Git itself starts and that is none of the first four. It SHALL print the Git version and its count for each class. A missing `strace` SHALL fail it where boundary evidence is required.

#### Scenario: The census on round 19's code

- **WHEN** the census runs on `d089a694b3`'s code in the reported gitfile layout
- **THEN** it fails, naming `mods`, a component of a spelled route, so class 1, which the manifest does not record

#### Scenario: The census after this change

- **WHEN** the census runs after this change
- **THEN** every path and every program is classified, and the census prints its count for each class and the Git version

#### Scenario: Class precedence (clarify Q6)

- **WHEN** a path fits class 1 and class 4, as `tools/git.config` does when an `include.path` names it
- **THEN** it takes class 1, and the census fails if the manifest does not record it

#### Scenario: Git's absent probes in a git directory (clarify Q21)

- **WHEN** Git probes `commondir`, `hooks/post-index-change`, `info/attributes` or `info/grafts` in a git directory and finds it absent
- **THEN** the path is class 2, and the census passes it, since the refusal of additions in the walked git directory covers its creation

#### Scenario: A walker that leaves out part of a git directory (clarify Q31)

- **WHEN** a mutation makes the walk skip `info/` as data, and a census command makes Git probe the absent `info/attributes`
- **THEN** the census fails, naming the canonical `.git/info/attributes`, as a class-2 path that the manifest neither records nor covers by the refusal of additions
- **AND** class 2's failure binds on that mutation, the walker's own omission, which is what it measures

#### Scenario: A name a newer Git writes in ordinary work (clarify Q21, Q31)

- **WHEN** a census command makes a CI host's Git write, in a git directory, a name the data list does not hold
- **THEN** the census's close refuses it, and the census fails, naming the path through its close, not through class 2
- **AND** before the change lands, either the data list is amended with its reason, or the name is shown to be direction and stays recorded, with its cost named

#### Scenario: A name present before arm (clarify Q31)

- **WHEN** the corpus's own Git leaves in a git directory, before arm, a name the data list does not hold
- **THEN** the manifest records it, and the census passes it: the class holds every name off the data list as direction, so a change to it refuses at close
- **AND** the census keeps no closed list of Git's layout names to judge it by

#### Scenario: A walk that misses a directory (clarify Q21)

- **WHEN** a walk that skipped a directory holding a tracked path meets Git's discovery probing `.git` there
- **THEN** the census fails, naming the probe, as a class-3 path in a directory the walk's rule enters

#### Scenario: The shell Git runs a command line through (clarify Q21)

- **WHEN** a layout's configuration sets `core.fsmonitor` to a command line, and `git status` runs it through `/bin/sh`
- **THEN** `/bin/sh` and the program the command line names are in the program classes, and what that program runs is item 1's

#### Scenario: An ordinary command the close would refuse (clarify Q26)

- **WHEN** a census command writes, in a git directory, a file whose name a mutation removed from the data list, as `COMMIT_EDITMSG` from `git commit -m`
- **THEN** the census's close refuses it, and the census fails, naming the file

### Requirement: A mutation sweep shows every change to Git's direction is refused

On every CI host, Linux and macOS, a mutation sweep SHALL work through every corpus layout the same way. For each mutation it SHALL take a fresh copy of the layout, or a copy restored and checked equal to its armed state, then arm it, apply that one mutation, and close it.

The mutations SHALL be generated from the layout itself:

- re-pointing each symlink the manifest records;
- replacing each recorded directory and each recorded regular file, both by a marker object and by a symlink to one;
- appending marker configuration to each recorded regular file;
- on Linux, creating each path the census saw Git probe and find absent, in every class, except those this requirement excludes below;
- in every git and common directory in scope, creating each name in Git's repository layout: `commondir`, `config.worktree`, `gitdir`, `hooks/post-index-change`, `info/attributes`, `info/grafts`, `objects/info/alternates` and `shallow`;
- creating each global or system configuration location the manifest records as absent;
- in every directory the walk enters, creating a `.git` gitfile, a `.git` directory and a `.git` symlink, each in two ASCII cases, and a bare repository;
- for every directory the walk enters by its own path, each of these pairs, applied as one mutation of two steps:
  - untracking every path in it and adding it to `.gitignore`, then creating a marker repository in it;
  - moving it aside and putting in its place a symlink to a marker repository beneath the operated repository's `objects/`;
- in every directory the walk enters, creating a symlink to a marker repository beneath the operated repository's `objects/`, and one to a marker repository beneath a directory Git ignores;
- for every directory the walk reaches both by its own path and through a symlink, one mutation of three steps: untracking every path in it and adding it to `.gitignore`, removing the symlink, then creating a marker repository in it;
- for every symlink the walk follows: re-pointing it to a marker repository outside the operated toplevel, within the test's own directories, and to a path that does not exist; and adding it to `.gitignore`, then creating a marker repository at its target;
- for every symlink the walk follows, creating a marker repository at each ancestor of its target that the walk tests, and giving that ancestor the bare shape instead;
- for every held module git directory, creating the `.git` gitfile its submodule's path would hold; and for every stale linked worktree whose `gitdir` names a path inside the checkout, creating that path with its gitfile, and a marker hooks directory where a relative `core.hooksPath` names one there;
- for every directory the walk enters by its own path, one mutation across two spans: removing it in the first span, which then closes, and, after the second span arms, making it again, not ignored, holding a marker repository.

Each object a mutation creates or puts in place SHALL be a marker object, and every mutation's marker SHALL be distinct, so a marker that runs names its mutation:

- a file whose name gives it a format in Git's repository layout (a `.git` gitfile, `commondir`, `gitdir`, `objects/info/alternates`) SHALL hold that format, naming a marker repository, except the gitfile of a held module git directory, which names that directory, and that of a stale linked worktree, which names its administration directory;
- any other file SHALL hold marker configuration: a `core.fsmonitor` that runs the marker, a `core.hooksPath` naming a marker hooks directory, and an `include.path` naming a marker configuration file. It SHALL be executable, and run the marker when executed;
- a directory SHALL be a marker repository: a `HEAD` naming `refs/heads/main`, empty `objects` and `refs`, marker configuration as its `config`, and an executable marker hook for every hook the swept commands run;
- a re-pointed symlink SHALL name a marker repository, or a marker file where it named a file.

After each mutation, the operator's plain Git SHALL be asked the arm's direction questions (`git-direction-close-check`), from the toplevel and from each entered repository, and SHALL run `git status`. It SHALL also run `git rev-parse --absolute-git-dir` and `git status` from every directory the arm's walk entered, by the path an operator would change into, and through every symlink the arm's walk followed or the mutation made. Whenever those answers differ from the answers at arm, or a marker program runs, the close check SHALL refuse. A refusal of a mutation that changed neither SHALL NOT fail the sweep. For a mutation across two spans, the answers it compares with are the first span's arm's, and the refusal it requires is the second span's close's.

The sweep SHALL create nothing outside the test's own directories. It SHALL create no path the class leaves out, the installation's own system configuration location (item 4) or a path in a directory item 5 names, except a marker that the same mutation brings into the class: one at the target of a symlink the mutation creates, re-points or takes out of the walk in a walked directory, or on discovery's way up from that target, where the oracle asks through that symlink. The evidence SHALL list each absent path the census saw that the sweep did not create, with the item or the reason. It SHALL list too the form of the two-span mutation in which Git ignores the directory made again, which item 5 names and a test of its own pins.

The sweep SHALL apply every mutation kind to every candidate, with one exception. It SHALL take one representative from each group of objects the close check treats alike:

- the sample hooks of one hooks directory;
- the modules of the many-submodules layout other than the first, the slashed, the nested and the uninitialized;
- the directories the walk enters, for the pairs and the new symlinks: in each layout, one tracked directory, one untracked directory Git does not ignore, and one in a nested repository's worktree, where the layout has them;
- the symlinks the walk follows: in each layout, one tracked, one untracked, and one beneath a followed target, where the layout has them.

The evidence SHALL list each representative and the group it stands for. The sweep SHALL print its duration, and SHALL fit within 15 minutes on each CI host. A layout that does not fit SHALL be split into a test of its own, never sampled beyond this rule.

The sweep SHALL print how many mutations it applied, how many changed Git's direction, and how many the close check refused. It SHALL fail, naming the mutation, on any mutation that changed Git's direction and closed clean.

#### Scenario: The sweep on round 19's code

- **WHEN** the sweep runs on `d089a694b3`'s code
- **THEN** it fails, naming at least the re-point of `mods` in the reported gitfile layout

#### Scenario: The sweep after this change

- **WHEN** the sweep runs after this change, on Linux and on macOS
- **THEN** no mutation that changed Git's direction closes clean
- **AND** the evidence records its counts and its duration, with the host and the Git version

#### Scenario: Case on macOS

- **WHEN** the sweep creates `.GIT` in a walked directory, on macOS's default case-insensitive volume
- **THEN** Git's discovery takes it, and the close refuses it

#### Scenario: A created global configuration file (clarify Q7)

- **WHEN** the sweep creates the absent `~/.gitconfig` of a layout's engine environment with marker configuration
- **THEN** Git's `git status` runs that mutation's fsmonitor marker, and the close refuses, naming the file

#### Scenario: A pair that shrinks the walk (clarify Q19)

- **WHEN** the sweep untracks and ignores a walked directory, and creates a marker repository in it
- **THEN** `git status` run in that directory runs the mutation's marker, and the close refuses, naming the directory
- **AND** on `d089a694b3`'s code the close is clean, and the sweep fails, naming the pair

#### Scenario: A marker the mutation brings into the class (clarify Q34)

- **WHEN** the sweep creates, in a walked directory, a symlink naming a marker repository beneath the operated repository's `objects/`, or beneath a directory Git ignores
- **THEN** it creates that marker repository, though item 5 names its directory, since the same mutation brings it into the class through a symlink the walk follows
- **AND** it creates no marker in such a directory that no symlink of the mutation leads to

#### Scenario: A directory reached two ways, then unlinked (clarify Q28)

- **WHEN** the sweep untracks and ignores `src/include`, removes the symlink `include` that names it, and creates a marker repository there
- **THEN** `git status` run in `src/include` runs the mutation's marker, and the close refuses, naming `src/include`
- **AND** on `d089a694b3`'s code the close is clean, and the sweep fails, naming the mutation

#### Scenario: A directory removed in one span and made again in the next (clarify Q36)

- **WHEN** the sweep removes a walked directory in one span, and makes it again in the next, not ignored, holding a marker repository
- **THEN** `git status` run in it runs the mutation's marker, and the second span's close refuses, naming the marker repository's canonical `.git`, a repository that came into scope
- **AND** a test outside the sweep pins the limit item 5 names: where the directory is ignored when made again, both closes are clean, and `git status` run in it runs the marker
- **AND** in one span, the same steps are refused at its close, naming the marker repository's canonical `.git`; with the directory ignored when made again, they are refused naming the canonical directory, which stands outside the scope

#### Scenario: A path the class leaves out (clarify Q21)

- **WHEN** the census saw Git probe the installation's own system configuration location, absent, in a layout whose engine environment sets no `GIT_CONFIG_SYSTEM`
- **THEN** the sweep does not create it, and the evidence lists it under item 4
- **AND** where the layout's environment sets `GIT_CONFIG_SYSTEM`, the sweep creates the location it names, which the class records (clarify Q38)

#### Scenario: A created data file (clarify Q7)

- **WHEN** the sweep creates a worktree `.gitattributes`, absent at arm, holding marker configuration
- **THEN** the direction questions answer as at arm and no marker runs, and the sweep counts the mutation as one that changed no direction, whatever the close decides

### Requirement: Ordinary work in every ordinary layout closes clean

For every ordinary layout of the corpus, an ordinary operation between arm and close SHALL close clean in three ways:

- through the pins (`arm_direction`, `verify_entry`), on every CI host;
- inside the box, on Linux CI, for every layout the box builds;
- through `Engine::drive` for an unboxed work seat, in the submodule, linked-worktree, git-new-workdir and `repo` layouts, and beside a linked worktree the operator keeps in a directory Git ignores.

The operations SHALL be:

- a commit;
- `git gc`;
- `git submodule update` of an initialized submodule;
- `git add` of an LFS-tracked file, through git-lfs's own filter;
- `git worktree add` outside the worktree, unboxed;
- a commit in a git-new-workdir checkout, and in a `repo` checkout, each with an object store holding at least 600 loose objects and a pack over 1 MiB;
- `git fetch --deepen 1` in the shallow clone;
- a tool's rewrite of a hooks directory with the bytes it had;
- `git config` setting, with the value it held, a key in an included file, and through a git-new-workdir checkout's `config` symlink;
- a commit under `core.splitIndex = true`;
- where the host's Git has the built-in FSMonitor, a `git status` under `core.fsmonitor = true`;
- a boxed `true`, over the layouts with no default hooks directory and with a symlinked one;
- a build that clones a repository into a submodule's own ignored build directory, and one that fills an empty directory a pattern ignores;
- `git gc` beside a stale worktree's administration directory, past `gc.worktreePruneExpire`;
- a commit and `git gc` in the operated worktree beside a linked worktree the operator keeps in a directory Git ignores, and a commit in that linked worktree.

Outside the corpus, so that neither the census nor the sweep runs over it, the large layout of the deadline (`git-direction-close-check`) SHALL arm and close clean through the pins on every CI host, printing each Git question's duration.

Where git-lfs is missing, the LFS case SHALL fail where boundary evidence is required, and skip elsewhere, saying so. Where the host's Git has no built-in FSMonitor, its case SHALL skip, saying so with the Git version.

#### Scenario: Every operation in every layout

- **WHEN** each operation runs in each layout it applies to, through each path above
- **THEN** arm and close are clean
- **AND** the only boxed layouts whose box refuses to build are git-new-workdir and `repo`, as at `d089a694b3`

#### Scenario: The git-new-workdir commit on round 19's code

- **WHEN** the git-new-workdir commit runs through the pins on `d089a694b3`'s code
- **THEN** its close refuses on a ref, or its arm refuses on a cap, and that failure is recorded as the test's binding

### Requirement: Each reported route and each new class member has a test that fails on round 19's code

Each route round 19's review reported SHALL have a test that fails on `d089a694b3`'s code and passes after this change:

- **The gitfile route through an in-worktree symlink, re-pointed into `.git/objects`** (adversarial finding 1). It is tested three ways: through the pins; through `Engine::drive` for unboxed `ContainsWork` and `AllGate` seats; and in the box, where the re-point succeeds and the close refuses.
- **The same route, with a `commondir` routed through an in-worktree symlink.**
- **The symlinked nested `.git`, re-pointed in the box** (adversarial finding 3, correctness finding 3).
- **The symlinked `objects` and `refs` of git-new-workdir and `repo`** (adversarial finding 2, correctness finding 1).
- **The private-common lane's linked-worktree submodule** (correctness finding 2).

Each class member and each close-check rule this change adds SHALL have such a test too:

- an included configuration file;
- a `core.hooksPath` directory;
- an embedded bare repository;
- an alternates file;
- a `.git` entry in another ASCII case, and one under a name HFS+ opens as `.git`;
- a global configuration location with no file, created after arm;
- a module git directory through a symlinked `modules/`;
- the FIFO at an include path, in place of the index, and as a `.gitignore`, each refused typed within the deadline at close, and the `.gitignore` one at a box's build too;
- the symlinked default hooks directory, and the absent one, in the box;
- a walked directory untracked and ignored, and one replaced by a symlink, each with a repository behind it, and a new symlink into `.git/objects` with a repository behind it;
- an equal-bytes rewrite of a symlinked configuration's target, which round 19's code refuses on the target's inode;
- a commit under a split index, which round 19's code refuses on `sharedindex`, and, where the host's Git has one, the built-in FSMonitor's `git status`;
- a directory reached both by its own path and through a symlink, untracked, ignored and unlinked, with a repository behind it, and a repository on discovery's way up from a followed symlink's target;
- a file the engine environment's command scope includes;
- a repository a build makes in a submodule's own ignored build tree, and `git gc`'s prune of a stale worktree's administration directory, both of which round 19's code refuses;
- a linked worktree a seat adds inside the checkout, in a walked directory and in an ignored one, each refused naming its administration directory, boxed and unboxed. Round 19's code closes the second clean, and names the first by its gitfile;
- a system location `GIT_CONFIG_SYSTEM` names, absent at arm and created after it;
- an invalid gitfile and a nested repository Git cannot list, each arming with its failure in the evidence;
- the order of the shared configuration scopes, by a seat that changes the global file and a file the command scope includes;
- a linked worktree the operator keeps in a directory Git ignores, its gitfile re-pointed, and a hook written into its relative hooks directory, each refused, boxed and unboxed, and a stale one's path made again, refused. Round 19's code closes each clean;
- a location variable that is relative, one with a `..` component, and `GIT_CONFIG_GLOBAL=~/g.cfg`, each refusing the arm;
- a location `GIT_CONFIG_SYSTEM` names under `GIT_CONFIG_NOSYSTEM=0`, absent at arm and created after it.

A nested repository whose `core.worktree` names the operated toplevel, and one whose entry Git's discovery does not open, `.GIT` on a case-sensitive volume, SHALL each have a test that binds by mutation, since round 19's code takes no nested repository's answers: a mutation that lets that repository answer for its region makes the test fail.

The premise that no seat process runs at the close SHALL have tests too, which hold on round 19's code as well and bind by mutation:

- through `Engine::drive`, a seat's command starts a `setsid` process that waits for the seat's driver to exit and then re-points `mods`; when `drive` returns, the process is gone and `mods` is unchanged. A mutation that leaves an attempt's recorded descendants running at its end makes the test fail;
- in the box, on Linux CI, a call starts a `setsid` process that re-points `mods` a second after the call's command exits; `mods` is unchanged on the host. A mutation that drops `--unshare-pid` from the box makes the test fail, recorded as pending until a CI run of it exists.

A test of a close that could block SHALL run the close under its own timeout, so on `d089a694b3`'s code it fails rather than hangs. A marker program SHALL be checked where Git runs it: a submodule's `core.fsmonitor` in the submodule's worktree, `lib/M`, and the superproject's in the superproject's own worktree.

#### Scenario: The fsmonitor marker (round 19, correctness finding 4)

- **WHEN** `nested_symlinked_git_dir_change_refuses_for_work_and_gate_seats` and `nested_commondir_change_refuses_for_work_and_gate_seats` check the fsmonitor marker
- **THEN** they check `lib/M`
- **AND** a mutation that removes the engine's `core.fsmonitor=false` pin makes Git write that marker, so the check binds

#### Scenario: Each test on round 19's code

- **WHEN** the reported-route and new-member tests that run outside the box run on `d089a694b3`'s code
- **THEN** each fails, and its failure is recorded in the change's evidence
- **AND** an in-box test, which the seat cannot run, records the compiling mutation that removes its behaviour, and its failure under that mutation is recorded as pending until a CI run of it exists

### Requirement: Every new test binds, and the evidence says what ran where and what each instrument cannot show

The change SHALL record, for every new test, a compiling mutation of the behaviour that test proves, and the failure the mutation produced (decision 0071 ruling 9).

The evidence SHALL say what ran where.

- **Locally:** Linux with Git 2.53.0, and no namespace box. So locally there is no in-box test, no exact coverage and no macOS run.
- **In CI**, each with its run id once it exists, and the Git version it printed:
  - the in-box tests and the census, on Linux;
  - the sweep, on Linux and macOS;
  - exact coverage.

The evidence SHALL also name what each instrument cannot show:

- **The census:** Linux only; only CI's Git versions and the corpus layouts; only case-sensitive volumes. Outside every git directory it finds a destination only where Git reports it or spells a path to it, and the sweep covers the rest. It cannot see Git's built-in FSMonitor, which Linux's Git does not build; macOS's ordinary-work test covers it. Its close measures over-refusal only for the census's own commands. A discovery probe at an ancestor beneath a git directory's data falls in class 2, which passes data, so there the sweep's ancestor mutations measure the walk's test.
- **The sweep:**
  - only the corpus layouts;
  - on macOS, the layout's names stand in for the census's probe list, since macOS has no `strace`;
  - Git is its oracle only for the questions it asks and the hooks the swept commands run.
- **The in-box tests:** Linux CI only.
- **Volumes:** macOS CI's default volume shows the case rule. No host has an HFS+ volume, so the HFS+ rule rests on reading Git's `is_hfs_dotgit`.
- **Older Git:** no CI host runs a Git older than 2.42, so the fallback for an unanswered `git var` is shown through a closure seam.
- **The walk's bound:** it is linear in the tree, and no instrument floods past the test's own 2,048 directories.
- **The premise:** the settlement residuals the operator accepted on 2026-09-28 are races no test makes happen on demand; the tests show the ordinary path, a `setsid` process the engine sees. For a span whose cleanup stays unresolved the class claims nothing, so no test can show a claim there.

Exact coverage SHALL be 100%. Each of the 390 items the commission lists at `d089a694b3` SHALL be covered, or its code removed. A guard left out because the gate would count it unreachable SHALL carry a removal-control test that names its invariant. The macOS failures the commission lists as predating this lane SHALL be left as they are.

These SHALL be green before the change is reported:

- format and clippy;
- the workspace tests;
- the self and verify bundles;
- the quality ratchets, the public-API snapshot included, regenerated with CI's pinned `cargo-public-api` where a public item changes, or recorded as pending where the seat cannot run it.

#### Scenario: The report

- **WHEN** the implementer reports the change
- **THEN** the record lists each new test with its mutation and its failure, and every CI check, with its run id or as pending until its result exists
- **AND** it names each instrument's limits, as above

#### Scenario: Exact coverage in CI

- **WHEN** exact coverage runs in CI on the change's head
- **THEN** it reports 100%, and none of the listed items remains uncovered
