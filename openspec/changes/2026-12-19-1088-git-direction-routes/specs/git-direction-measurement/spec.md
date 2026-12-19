## ADDED Requirements

### Requirement: One corpus holds the ordinary layouts, the reported routes and every kind of route

The measurement SHALL build its layouts with one set of shared test builders (decision 0071 ruling 9). The corpus SHALL hold at least the following.

- **The commission's ordinary layouts:**
  - a plain repository;
  - 24 initialized submodules, one with a slashed name, one nested inside another, and one gitlink left uninitialized;
  - git-lfs, with its filter configured in the test's own global configuration;
  - a linked worktree, and a linked worktree's initialized submodule, each boxed with and without a private common store (decision 0138);
  - git-new-workdir;
  - an Android `repo` project checkout;
  - a shared hooks directory, three ways: a symlinked `.git/hooks`, an absolute `core.hooksPath` outside the worktree, and a relative `core.hooksPath` inside it.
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
  - a tracked bare repository;
  - a separate git directory inside the worktree, and one outside it;
  - a box over a subdirectory.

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
- `git count-objects -v` reports each alternate.

#### Scenario: A Git that behaves otherwise

- **WHEN** a CI host's Git behaves otherwise in any of these, for example by following `commondir` as a chain
- **THEN** that test fails, naming the behaviour and the Git version
- **AND** the class is amended before the change lands, never the test

#### Scenario: Case on a case-sensitive volume

- **WHEN** the case test runs on a case-sensitive volume, such as Linux CI's
- **THEN** it asserts that discovery does not open `.GIT` there, and the class still holds `.GIT` in scope
- **AND** on macOS's default volume it asserts that discovery does

### Requirement: A census measures every path Git touches on its routes

On Linux, where boundary evidence is required, a census SHALL trace with `strace -f` the operator's plain Git, and every process it starts. It SHALL run, in every corpus layout:

- `git status`, `git diff`, `git log -1 -p`, `git commit --allow-empty`, `git switch -c`, `git submodule status --recursive`, `git worktree list` and `git gc --auto`, from the toplevel;
- `git rev-parse --absolute-git-dir`, from every directory the walk enters.

It SHALL run under an isolated HOME holding the layout's own global configuration. Every path named in a file-system call, found or absent, SHALL be classified as one of:

1. A destination Git reports, or a directory or symlink on the path Git spelled to reach one. The destinations are:
   - its git, common and hooks directories, and its worktree;
   - its configuration files and its include paths;
   - its alternates.

   The arm-time manifest SHALL record each such path, an absent one as absent, unless the manifest's refusal of additions in a directory it walks covers it.
2. A path beneath a git or common directory in scope that the data list skips.
3. A discovery probe (`.git`, `HEAD`, `objects`, `refs` or `commondir`) in a directory the walk enters, which the refusal of new repositories covers.
4. Other worktree content.
5. A path outside the worktree and every directory in scope.

Every program executed SHALL be one of:

- the Git installation's own;
- a hook file the manifest records;
- the program named by a configuration command line in the layout.

A path or program in no class SHALL fail the census, naming it. The census SHALL print the Git version. A missing `strace` SHALL fail it where boundary evidence is required.

#### Scenario: The census on round 19's code

- **WHEN** the census runs on `d089a694b3`'s code in the reported gitfile layout
- **THEN** it fails, naming `mods`, a component of a spelled route that the manifest does not record

#### Scenario: The census after this change

- **WHEN** the census runs after this change
- **THEN** every path and every program is classified, and the census prints its count for each class and the Git version

#### Scenario: A path a newer Git touches

- **WHEN** Git on a CI host touches a path that no class covers, as a newer Git might
- **THEN** the census fails, naming the path
- **AND** before the change lands, either the class is amended, or the path is classified with a reason

### Requirement: A mutation sweep shows every change to Git's direction is refused

On every CI host, Linux and macOS, a mutation sweep SHALL work through every corpus layout the same way. For each mutation it SHALL take a fresh copy of the layout, arm it, apply that one mutation, and close it.

The mutations SHALL be generated from the layout itself:

- re-pointing each symlink the manifest records;
- replacing each recorded directory and each recorded regular file, both by a seat copy carrying marker configuration and marker hooks, and by a symlink to one;
- appending marker configuration to each recorded regular file;
- on Linux, creating each path the census saw Git probe and find absent;
- in every git and common directory in scope, creating each name in Git's repository layout: `commondir`, `config.worktree`, `gitdir`, `hooks/post-index-change`, `info/attributes`, `info/grafts`, `objects/info/alternates` and `shallow`;
- in every directory the walk enters, creating a `.git` gitfile, a `.git` directory and a `.git` symlink, each in two ASCII cases, and a bare repository.

After each mutation, the operator's plain Git SHALL be asked for its direction as the census asks it, from the toplevel and from each repository in scope, and SHALL run `git status`. Whenever its answer differs from its answer at arm, or a marker program runs, the close check SHALL refuse.

The sweep SHALL print how many mutations it applied, how many changed Git's direction, and how many the close check refused. It SHALL fail, naming the mutation, on any mutation that changed Git's direction and closed clean.

#### Scenario: The sweep on round 19's code

- **WHEN** the sweep runs on `d089a694b3`'s code
- **THEN** it fails, naming at least the re-point of `mods` in the reported gitfile layout

#### Scenario: The sweep after this change

- **WHEN** the sweep runs after this change, on Linux and on macOS
- **THEN** no mutation that changed Git's direction closes clean
- **AND** the evidence records its counts, with the host and the Git version

#### Scenario: Case on macOS

- **WHEN** the sweep creates `.GIT` in a walked directory, on macOS's default case-insensitive volume
- **THEN** Git's discovery takes it, and the close refuses it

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
- a commit in a git-new-workdir checkout, and in a `repo` checkout, each with an object store holding at least 600 loose objects and a pack over 1 MiB.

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

Each class member this change adds SHALL have such a test too:

- an included configuration file;
- a `core.hooksPath` directory;
- an embedded bare repository;
- an alternates file;
- a `.git` entry in another ASCII case.

A marker program SHALL be checked where Git runs it: a submodule's `core.fsmonitor` in the submodule's worktree, `lib/M`, and the superproject's in the superproject's own worktree.

#### Scenario: The fsmonitor marker (round 19, correctness finding 4)

- **WHEN** `nested_symlinked_git_dir_change_refuses_for_work_and_gate_seats` and `nested_commondir_change_refuses_for_work_and_gate_seats` check the fsmonitor marker
- **THEN** they check `lib/M`
- **AND** a mutation that removes the engine's `core.fsmonitor=false` pin makes Git write that marker, so the check binds

#### Scenario: Each test on round 19's code

- **WHEN** the reported-route and new-member tests run on `d089a694b3`'s code
- **THEN** each fails, and its failure is recorded in the change's evidence

### Requirement: Every new test binds, and the evidence says what ran where

The change SHALL record, for every new test, a compiling mutation of the behaviour that test proves, and the failure the mutation produced (decision 0071 ruling 9).

The evidence SHALL say what ran where.

- **Locally:** Linux with Git 2.53.0, and no namespace box. So locally there is no in-box test, no exact coverage and no macOS run.
- **In CI**, each with its run id once it exists, and the Git version it printed:
  - the in-box tests and the census, on Linux;
  - the sweep, on Linux and macOS;
  - exact coverage.

Exact coverage SHALL be 100%. Each of the 390 items the commission lists at `d089a694b3` SHALL be covered, or its code removed. A guard left out because the gate would count it unreachable SHALL carry a removal-control test that names its invariant. The macOS failures the commission lists as predating this lane SHALL be left as they are.

These SHALL be green before the change is reported:

- format and clippy;
- the workspace tests;
- the self and verify bundles;
- the quality ratchets.

#### Scenario: The report

- **WHEN** the implementer reports the change
- **THEN** the record lists each new test with its mutation and its failure, and every CI check, with its run id or as pending until its result exists

#### Scenario: Exact coverage in CI

- **WHEN** exact coverage runs in CI on the change's head
- **THEN** it reports 100%, and none of the listed items remains uncovered
