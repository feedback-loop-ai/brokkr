## ADDED Requirements

### Requirement: One corpus holds the ordinary layouts, the reported routes and every kind of route

The measurement SHALL build its layouts with one set of shared test builders (decision 0071 ruling 9). Every layout SHALL run its Git under an engine environment the test supplies, with its own `HOME`, and never the developer's or the runner's own. The corpus SHALL hold at least the following.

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
  - a sibling linked worktree outside the operated toplevel, as a layout outside the class.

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
- `git fetch --deepen 1` rewrites `shallow` in a shallow clone.

#### Scenario: A Git that behaves otherwise

- **WHEN** a CI host's Git behaves otherwise in any of these, for example by following `commondir` as a chain
- **THEN** that test fails, naming the behaviour and the Git version
- **AND** the class is amended before the change lands, never the test

#### Scenario: Case on a case-sensitive volume

- **WHEN** the case test runs on a case-sensitive volume, such as Linux CI's
- **THEN** it asserts that discovery does not open `.GIT` there, and the class still holds `.GIT` in scope
- **AND** on macOS's default volume it asserts that discovery does

#### Scenario: A Git without `git var GIT_CONFIG_GLOBAL`

- **WHEN** the host's Git is older than 2.42
- **THEN** that one assertion is skipped, saying so with the Git version, and the arm's fallback is shown by the closure seam that makes the question unanswered

### Requirement: A census measures every path Git touches on its routes

On Linux, where boundary evidence is required, a census SHALL trace with `strace -f` the operator's plain Git, and every process it starts. It SHALL run, in every corpus layout:

- `git status`, `git diff`, `git log -1 -p`, `git commit --allow-empty`, `git switch -c`, `git submodule status --recursive`, `git worktree list` and `git gc --auto`, from the toplevel;
- `git rev-parse --absolute-git-dir`, from every directory the walk enters.

It SHALL run under the layout's own engine environment, with an isolated `HOME` holding the layout's own global configuration. Every path named in a file-system call, found or absent, SHALL be resolved as the kernel resolved it and classified. The classes SHALL be tried in this order, and a path SHALL take the first class it fits:

1. A destination Git reports, or a directory or symlink on the path Git spelled to reach one. The destinations are:
   - its git, common and hooks directories, and its worktree;
   - its configuration files, its include paths, and the global configuration locations;
   - its alternates.
2. A path beneath a git or common directory in scope that the data list skips.
3. A discovery probe (a name Git's discovery may open as `.git`, `HEAD`, `objects`, `refs` or `commondir`) in a directory the walk enters, which the refusal of new repositories covers.
4. Other worktree content.
5. A path outside the worktree and every directory in scope, the system configuration location among them (item 4).

Every program executed SHALL be one of:

- the Git installation's own;
- a hook file the manifest records;
- the program named by a configuration command line in the layout.

The census SHALL fail, naming the path or program, on:

- a class-1 path that the arm-time manifest does not record, an absent one as absent, unless the manifest's refusal of additions in a directory it walks covers it;
- a class-2 path whose name the data list does not hold;
- a class-3 probe in a directory the walk does not enter;
- a program in none of the program classes.

Classes 4 and 5 take every other path by design, so the census alone cannot find a direction-bearing path there that Git neither reports nor spells as a route. The sweep covers them: it creates every path the census saw Git probe and find absent, whatever its class. The census SHALL print the Git version and its count for each class. A missing `strace` SHALL fail it where boundary evidence is required.

#### Scenario: The census on round 19's code

- **WHEN** the census runs on `d089a694b3`'s code in the reported gitfile layout
- **THEN** it fails, naming `mods`, a component of a spelled route, so class 1, which the manifest does not record

#### Scenario: The census after this change

- **WHEN** the census runs after this change
- **THEN** every path and every program is classified, and the census prints its count for each class and the Git version

#### Scenario: Class precedence (clarify Q6)

- **WHEN** a path fits class 1 and class 4, as `tools/git.config` does when an `include.path` names it
- **THEN** it takes class 1, and the census fails if the manifest does not record it

#### Scenario: A path a newer Git touches

- **WHEN** Git on a CI host touches a path that no class covers, as a newer Git might
- **THEN** the census fails, naming the path
- **AND** before the change lands, either the class is amended, or the path is classified with a reason

### Requirement: A mutation sweep shows every change to Git's direction is refused

On every CI host, Linux and macOS, a mutation sweep SHALL work through every corpus layout the same way. For each mutation it SHALL take a fresh copy of the layout, or a copy restored and checked equal to its armed state, then arm it, apply that one mutation, and close it.

The mutations SHALL be generated from the layout itself:

- re-pointing each symlink the manifest records;
- replacing each recorded directory and each recorded regular file, both by a marker object and by a symlink to one;
- appending marker configuration to each recorded regular file;
- on Linux, creating each path the census saw Git probe and find absent, in every class;
- in every git and common directory in scope, creating each name in Git's repository layout: `commondir`, `config.worktree`, `gitdir`, `hooks/post-index-change`, `info/attributes`, `info/grafts`, `objects/info/alternates` and `shallow`;
- creating each global configuration location the manifest records as absent;
- in every directory the walk enters, creating a `.git` gitfile, a `.git` directory and a `.git` symlink, each in two ASCII cases, and a bare repository.

Each object a mutation creates or puts in place SHALL be a marker object, and every mutation's marker SHALL be distinct, so a marker that runs names its mutation:

- a file whose name gives it a format in Git's repository layout (a `.git` gitfile, `commondir`, `gitdir`, `objects/info/alternates`) SHALL hold that format, naming a marker repository;
- any other file SHALL hold marker configuration: a `core.fsmonitor` that runs the marker, a `core.hooksPath` naming a marker hooks directory, and an `include.path` naming a marker configuration file. It SHALL be executable, and run the marker when executed;
- a directory SHALL be a marker repository: a `HEAD` naming `refs/heads/main`, empty `objects` and `refs`, marker configuration as its `config`, and an executable marker hook for every hook the swept commands run;
- a re-pointed symlink SHALL name a marker repository, or a marker file where it named a file.

After each mutation, the operator's plain Git SHALL be asked the arm's direction questions (`git-direction-close-check`), from the toplevel and from each repository in scope, and SHALL run `git status`. Whenever those answers differ from the answers at arm, or a marker program runs, the close check SHALL refuse. A refusal of a mutation that changed neither SHALL NOT fail the sweep.

The sweep SHALL apply every mutation kind to every candidate, with one exception. It SHALL take one representative from each group of objects the close check treats alike: the sample hooks of one hooks directory, and the modules of the many-submodules layout other than the first, the slashed, the nested and the uninitialized. The evidence SHALL list each representative and the group it stands for. The sweep SHALL print its duration, and SHALL fit within 15 minutes on each CI host. A layout that does not fit SHALL be split into a test of its own, never sampled beyond this rule.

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

#### Scenario: A created data file (clarify Q7)

- **WHEN** the sweep creates a worktree `.gitattributes`, absent at arm, holding marker configuration
- **THEN** the direction questions answer as at arm and no marker runs, and the sweep counts the mutation as one that changed no direction, whatever the close decides

### Requirement: Ordinary work in every ordinary layout closes clean

For every ordinary layout of the corpus, an ordinary operation between arm and close SHALL close clean in three ways:

- through the pins (`arm_direction`, `verify_entry`), on every CI host;
- inside the box, on Linux CI, for every layout the box builds;
- through `Engine::drive` for an unboxed work seat, in the submodule, linked-worktree, git-new-workdir and `repo` layouts.

The operations SHALL be:

- a commit;
- `git gc`;
- `git submodule update` of an initialized submodule;
- `git add` of an LFS-tracked file, through git-lfs's own filter;
- `git worktree add`: outside the worktree unboxed, and inside it boxed and unboxed;
- a commit in a git-new-workdir checkout, and in a `repo` checkout, each with an object store holding at least 600 loose objects and a pack over 1 MiB;
- `git fetch --deepen 1` in the shallow clone;
- a tool's rewrite of a hooks directory with the bytes it had;
- a boxed `true`, over the layouts with no default hooks directory and with a symlinked one.

Where git-lfs is missing, the LFS case SHALL fail where boundary evidence is required, and skip elsewhere, saying so.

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
- the symlinked default hooks directory, and the absent one, in the box.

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

- **The census:** Linux only; only CI's Git versions and the corpus layouts; only case-sensitive volumes. Outside every git directory it finds a destination only where Git reports it or spells a path to it, and the sweep covers the rest.
- **The sweep:**
  - only the corpus layouts;
  - on macOS, the layout's names stand in for the census's probe list, since macOS has no `strace`;
  - Git is its oracle only for the questions it asks and the hooks the swept commands run.
- **The in-box tests:** Linux CI only.
- **Volumes:** macOS CI's default volume shows the case rule. No host has an HFS+ volume, so the HFS+ rule rests on reading Git's `is_hfs_dotgit`.
- **Older Git:** no CI host runs a Git older than 2.42, so the fallback for an unanswered `git var` is shown through a closure seam.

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
