# Change: Git's routes to a repository's direction, closed as a class (#1088, commissions 1088b21 and 1088b22)

Status: proposed. The commission is intent, not a specification (operator ruling, 2026-12-18); this record decides what to build.
Change: `2026-12-19-1088-git-direction-routes`.
Issue: refs [#1088](https://github.com/feedback-loop-ai/brokkr/issues/1088). Base `d089a694b3`, the head of round `1088b19`; revised on `09d3069d00`, `975ad1ddd0`, `a2f01683e2`, `681301ac8e` and `0f7b0be358`.
Decision: [0166](../../../docs/decisions/0166-nested-git-indirections.md), amended in place and kept `proposed` (S16). No new number is taken: main's `0166` is another decision, and landing renumbers this branch's, not this round.

## Visits

- 2026-12-19, drafted by the chief architect of run `commission-1088b21-1088-git-s-ro-f474ec13`. Read: the commission and both round-19 reviews; the triage framing `.forge/tasks/git-direction-routes.md`; `README.md`; decisions 0004, 0005, 0071, 0138, 0142 and 0164 to 0166; `docs/security-model.md` and the journal guide's direction paragraph; and, at `d089a694b3`, the hands code for pins, direction, observe, nested, snapshot, private common and the box's Git binds, with the runtime's arm and close. Git's routes were measured on this host before the class was written (Measured, below).
- 2026-12-19, revised by the chief architect of run `commission-1088b22-1088-git-s-ro-e2c186e4`, the spec round of commission `1088b22`.
  - **What it answers:** the clarifier's 18 open questions, each with a ruling and a scenario (Clarifications, Q1 to Q18). It also answers the triage framing's open items: S12 against the commission's list of layouts, the precedence and cost of tracked direction objects, and what each instrument cannot show.
  - **What it read:** the commission, the framing, and decisions 0138, 0142 and 0164 to 0166.
  - **The code it read, at `09d3069d00`:**
    - the engine's scrubbed Git invocation (`hands/git.rs`);
    - the close's Git listing (`git/nested.rs`, `observe_worktree_git`);
    - the direction walker and manifest;
    - the box's Git binds and hooks tmpfs (`namespace/workspace.rs`, `workspace/git_binds.rs`);
    - the house's deadline-bounded launch (`brokkr-protocol`, `process::launched`).
  - **Beyond the code:** the OpenSpec 1.12.0 validator's source, for the limits these artifacts keep. It measured more of Git 2.53.0 (Measured, items 9 to 13).
  - **What it changed:** decisions S2, S5, S6, S9, S10, S11 and S12 are amended in place, each saying so. S14 and S16 take the new resolver and supersession lines, and S18 to S27 are new.
- 2026-12-19, revised again by the chief architect of run `commission-1088b22-1088-git-s-ro-e2c186e4`, returned from its second clarify visit.
  - **What it answers:** the nine findings that visit left open at `975ad1ddd0` (Clarifications, Q19 to Q27). Two are Medium and bear on security: a seat could shrink the walked set, and a seat's process might outlive the close. Four of the seven Low ones are defects in the second visit's own answers to Q6, Q11, Q15 and Q16.
  - **What it read:** the findings; decisions 0006 (its addendum on the attempt's process tree), 0043, 0080, 0142 and 0164 to 0166; the engine's span close (`Engine::append`, `finish_gate_head_check`) and attempt settlement (`brokkr-protocol`'s `process.rs` and `process/tree.rs`); the container call (`container.rs`); the box's isolation flags; and the walker and manifest types (`snapshot.rs`, `git/nested.rs`, `git/direction/observe.rs`).
  - **What it measured:** more of Git 2.53.0 (Measured, items 14 to 19), and the OpenSpec validator again.
  - **What it changed:** S8, S16, S18, S22, S23 and S24 are amended in place, each saying so, and S28 to S33 are new.
- 2026-12-19, revised a third time by the chief architect of run `commission-1088b22-1088-git-s-ro-e2c186e4`, returned from its third clarify visit.
  - **What it answers:** the seven findings that visit left open at `a2f01683e2` (Clarifications, Q28 to Q34). Two are Medium. The walk's scope depended on the order of its traversal, a namespace-boxed reach. And the arm's Git check reached repositories that have no toplevel of their own in the walk. Three of the seven, Q28, Q31 and Q32, are defects in the third visit's own answers to Q19, Q21 and Q20.
  - **What it found besides:**
    - Answering Q28, it measured a second route of the same kind. Git's discovery from a followed symlink's target walks up through directories the walk does not enter, so a repository planted at such an ancestor beneath `objects/` took direction.
    - The close's ignored listing omits an empty ignored directory.
    - `git gc` prunes a stale worktree's administration directory, which the close refused.

    Each is closed under the question it bears on (S34, S35, S38).
  - **What it read:** the findings; decisions 0006 (its #403 addendum), 0142 and 0164 to 0166; the arm's scrubbed environment and pins (`hands/git.rs`: `keep_inherited_env`, `SCRUBBED_GIT_CONFIG_ARGS`, `git_command_for`); the close's listing (`git/nested.rs`); the span's close (`Engine::append`, `check_gate_span`); and the operator's release of an unresolved cleanup (`docs/guides/read-surfaces.md`).
  - **What it measured:** more of Git 2.53.0 (Measured, items 20 to 28), and the change with `openspec validate --strict`.
  - **What it changed:** S14, S18, S19, S22, S24, S25, S28 and S29 are amended in place, each saying so, and S34 to S38 are new.
- 2026-12-19, revised a fourth time by the chief architect of run `commission-1088b22-1088-git-s-ro-e2c186e4`, returned from its fourth clarify visit.
  - **What it answers:** the six findings that visit left open at `681301ac8e` (Clarifications, Q35 to Q40). Two are Medium, and each bears on security as a namespace-boxed reach:
    - a linked worktree a seat adds inside the checkout had direction of its own that no rule held;
    - a directory deleted in one span and made again, ignored, in the next left the walk's scope unrefused.

    Two of the six, Q36 and Q37, are defects in this record's answers to Q19 and Q28, and to Q22 and Q30.
  - **What it found besides:**
    - The first draft's allowance for a linked worktree added inside the checkout was this change's own addition. At `d089a694b3` the close refused one in a walked directory, naming its gitfile.
    - Git lists every linked worktree from the operated repository, one inside an ignored directory included, and a hook a seat writes into such a worktree runs there (Measured, item 29). So the narrowing covers ignored directories too (S39).
    - One span alone can make a new ignored directory inside a walked one and plant a repository there, which item 5 already admits (item 30). The answer to Q36 rests on that.
  - **What it read:**
    - the findings;
    - the close's allowance for new worktrees (`allowed_new_worktrees`, `is_back_pointing_worktree`), the nested walk (`nested_git_paths`, `observe_worktree_git`, `observe_nested`) and the walker's scopes;
    - the engine's span arm and close (`engine/heads.rs`), for what a run holds across spans;
    - the claude adapter's refused selectors (`adapters/claude.json`), for whether a seat's harness adds worktrees.
  - **What it measured:** more of Git 2.53.0 (Measured, items 29 to 35), and the change with `openspec validate --strict`.
  - **What it changed:** S5, S18, S19, S23, S25, S28, S34, S35, S36 and S38 are amended in place, each saying so, and S39 to S44 are new.
- 2026-12-19, revised a fifth time by the chief architect of run `commission-1088b22-1088-git-s-ro-e2c186e4`, returned from its fifth clarify visit.
  - **What it answers:** the four findings that visit left open at `0f7b0be358` (Clarifications, Q41 to Q44).
    - One is Medium, and bears on security as a namespace-boxed reach in an operator layout. A linked worktree the operator keeps in an ignored directory inside the checkout was held, so no rule recorded its gitfile, walked its worktree or recorded its hooks directory.
    - The three Low ones are defects in this record's answers: Q42 and Q43 in its answers to Q1 and Q38, and Q44 in its answers to Q14 and Q40.
  - **What it found besides:**
    - A stale linked worktree whose path lies inside the checkout comes back into `git worktree list` once a gitfile is written there. That is a second way into the first finding's route (Measured, item 37).
    - Git normalizes `GIT_CONFIG_SYSTEM` lexically before it reads it. `git var GIT_CONFIG_GLOBAL` reports a location lexically normalized, while Git's reader opens it as the kernel resolves it. So S42's "verbatim, as Git does" was wrong for a value with a `..` component (item 38).
  - **What it read:** the findings; the close's listing and the nested walk (`observe_worktree_git`, `nested_git_paths`); the managed worktree root's validation (`validate_worktree_root_with`, decision 0138 ruling 2); and the engine's pinned `safe.directory` (`hands/git.rs`).
  - **What it measured:** more of Git 2.53.0 (Measured, items 36 to 40), and the change with `openspec validate --strict`.
  - **What it changed:** S7, S19, S22, S27, S35, S39, S42 and S44 are amended in place, each saying so, and S45 to S48 are new.

## Why

Brokkr's delta reads (#1088 slice 1) hold only if the engine's own Git reads are honest. No seat may change what Git takes direction from: the git directory, common directory, configuration, hooks or object store of the operated repository or of any repository nested in it. That holds for the engine's Git and for the operator's next plain Git command. Rounds 18 and 19 were each specified one layout at a time, and each review found the next route. In round 19 the adversarial member held the round on a boxed reach through an in-worktree symlink on a gitfile's route, which neither the box nor the close-time manifest saw, and the correctness member found three fail-closed Mediums. The operator ruled on 2026-12-15 to close the class at the boundary, not one file at a time, and on 2026-12-18 that the spec round decides what to build.

## What Changes

- **The class is stated once** (`git-direction-class`).
  - **Direction** is what Git takes from the filesystem to choose a repository's git directory, common directory and worktree, its configuration files, its hooks directory and its object directories.
  - **A route** is every filesystem object Git traverses or reads to get there:
    - the discovery entry or bare repository;
    - every path component on the way, each symlink by its link and its target and each directory by its identity;
    - every file whose bytes name the next step: a gitfile, `commondir`, `objects/info/alternates`, and configuration setting `core.worktree`, `core.hooksPath`, `include.path` or `includeIf.<condition>.path`.
  - **Configuration** is every file Git reads for a repository in scope under the engine's environment, and every global location it probes there, present or absent (Q1, Q17). So is a system location that `GIT_CONFIG_SYSTEM` moves, present or absent, whatever `GIT_CONFIG_NOSYSTEM` holds (Q38, Q43). The engine's environment is named variable by variable, and includes the command scope it carries (Q30). A location variable it holds relative, or with a `.` or `..` component, refuses the arm (Q42).
  - **The repositories in scope** add embedded bare repositories to round 19's set, and `.git` entries under any name Git's discovery may open as `.git`: any ASCII case, and HFS+'s ignorable code points (Q14).
  - **Tracked or not:** a class member is direction whether or not the worktree tracks it, and the class takes precedence over a commission's work (Q3).
  - **When it holds:** at every span's close, before any engine read and before the operator's next plain Git command. While a span is open the checkout is the seat's (S20). It rests on no seat process running at the close, which the engine's settlement of the attempt's whole process tree already holds (S29, Q20). Where that settlement cannot be proven, the class claims nothing for the span, its release restores no claim, and the guide tells the operator what to do first (S37, Q32).
  - **The walk:** it enters the operated toplevel and the worktree of every linked worktree inside the checkout, an ignored one too (Q41), and every directory beneath them that qualifies by its own path, tracked or not ignored by its own repository's answers. It follows every symlink that qualifies so into the operated toplevel or a git or common directory in scope. It tests the ancestors discovery walks up through from a followed symlink's target. Its scope is defined by the tree, not by its traversal. A directory in it cannot stand at a span's close outside it without the close refusing it, and one removed and made again in a later span is new to that span (S28, S34, S38, S40; Q19, Q28, Q33, Q36).
  - **Who answers for a directory:** the repository whose `.git` entry is nearest above it: the operated repository for its own region, and a nested one only where its worktree is the entry's directory and Git's discovery opened the entry there at arm. Elsewhere nothing there is taken as ignored (S44, S48; Q40, Q44).
  - **Entered and held repositories:** the arm asks Git only about the repositories the walk finds the way to, a linked worktree the operator keeps inside the checkout among them (S45, Q41). A deinit'ed submodule's module git directory, and a sibling's or a stale linked worktree's administration directory, are held: recorded by Brokkr's own resolution, with the path a stale one names inside the checkout recorded as absent (S35, S45; Q29, Q41).
  - **Outside the class:** seven things, each named with its reason. Item 5 covers three cases (Q5, Q19, Q28, Q29, Q36, Q41):
    - a directory that does not qualify by its own path and did not at its span's arm, one absent then included, or that only a symlink no longer followed led to, other than a linked worktree's inside the checkout;
    - a `.git` entry's content reached by its own path;
    - every directory outside the operated toplevel and the git directories in scope, sibling linked worktrees among them.
- **The close check records routes, not only where they end** (`git-direction-close-check`).
  - Every route component, and every route's resolution, is recorded at arm and resolved again at close, so a seat that re-points `mods` is refused, naming `mods`.
  - Every git directory in scope is walked wherever it lies, beneath `objects/` included.
  - Configuration-named files, hooks directories, alternates and global locations are recorded, and an absent one is recorded as absent.
  - The close compares every recorded route before it asks Git anything. It then asks the pinned Git only for the index and the ignored paths, of each repository that answers for a region the walk enters (Q33, Q40). Every Git question at arm, at close and in the box's build has a deadline of 120 seconds, and a question that reaches it refuses typed (Q2, Q24).
  - Every object is recorded by the identity of its type: a directory by device and inode, a regular file by its digest and executable bit and never its inode, a symlink by its link alone, with what it names recorded in its own right (Q23).
  - The arm asks Git, for every entered repository, for every destination it takes, and refuses one the manifest does not hold. That measures Brokkr's resolver against Git on every run. Wherever Git answers with a failure short of the deadline, whatever the failure, the repository is recorded by Brokkr's own resolution. Every Git question ends in a typed outcome, and nothing is decided by Git's text (Q8, Q29, Q39).
  - A data name that is a symlink (`objects`, `refs`, `packed-refs`) is recorded by its link, and its target is not walked. `rr-cache/` and `shallow` join the data list, and `info/grafts` stays recorded (Q13). So do a split index's `sharedindex.*` and the built-in FSMonitor's socket and cookie directory (Q26).
  - A new linked worktree is ordinary work only outside the operated toplevel. One a seat adds inside it, in an ignored directory too, comes into scope and refuses, as one in a walked directory did at `d089a694b3` (Q35). One the operator keeps there is walked, and the path to its gitfile is recorded (Q41). `git gc`'s prune of a stale administration directory is ordinary work (Q29).
  - Every record counts against a named budget, and the walk's directories are not records (Q11, Q25). Every refusal names a canonical path, an absent one included. The close compares in one fixed order: each repository's routes by kind, with its own configuration scopes, and then the scopes every repository shares, in Git's reading order (Q15, Q16, Q22, Q37).
  - One resolver serves the pins, the manifest and the box.
- **The box claims what its mounts deliver** (`git-direction-box`).
  - **What it pins:** each repository's own direction objects, where it shows the seat a writable path:
    - its git or common directory beneath read-only leaves, bare repositories included, which are new;
    - its default hooks directory, where that is a real directory;
    - every gitfile, that of a linked worktree the operator keeps in an ignored directory included (Q41);
    - their parent chains.
  - **What it does not pin:** symlinks, absent paths, route directories that are no pinned object's parent, and configuration-named worktree content such as a tracked `.githooks`. The close check holds them (Q3, Q10).
  - **Where it mounts:** only on what exists, with the type it expects, and never on or through a symlink. It creates nothing on the host (Q4, Q18).
  - **Its own Git questions** run under the close check's deadline, so a FIFO an earlier call left cannot stall the next box's build (Q2). They settle which nested repository answers for its region as the arm does (Q44).
  - **What it leaves alone:** a path it does not show the seat writable, such as a private store's shadow or an unmounted path, is neither bound nor refused. So a private-common lane's linked-worktree submodule builds.
  - **How it binds:** every bind for this class is made from a handle.
  - **When it is built:** it pins the tree as the call finds it, so a later call's box pins a repository an earlier call made. Its agreement with the close check is with a manifest armed over that same tree, and is held by test (Q35).
  - **Unchanged:** a checkout whose `config` is a symlink keeps the box refusal it has had since before round 18 (S12).
- **Measurement is the evidence** (`git-direction-measurement`).
  - **Census:** traces Git with `strace` on Linux CI, where it is required. It runs through every corpus layout and operator command, between an arm and a close that must be clean, and classifies every path Git touches, found or absent, in classes defined by where a path lies (Q6, Q21). Its class 2 catches the walker's own omissions, and its close a newer Git's state (Q31).
  - **Mutation sweep:** runs on Linux and macOS CI. It mutates every recorded route component, every path Git probed or the repository layout names, and the walk's own scope, in pairs and across two spans (Q36). Each object it puts in place is a marker object of a stated content, and the sweep stays within a stated bound (Q7, Q19). It creates nothing the class leaves out, except what the same mutation brings into the class (Q34). The close check must refuse whenever Git's own report of its direction changes or a seat's marker program runs.
  - **Ordinary layouts:** they close clean after ordinary operations: unboxed, boxed where the box builds, and through `Engine::drive`.
  - **Reported routes:** each has a test that fails on `d089a694b3`.
  - **In-box tests** assert their own preconditions.
  - **Limits:** the evidence names what each instrument cannot show.
  - **Exact coverage** is 100%.
- **Decision 0166 is amended in place**, status `proposed`. Decision 0164 ruling 4 and decision 0165 rulings 2 and 4 are amended in place where they say otherwise (Q27). The guide's direction paragraph and the security model's box claims follow it. Round 19's Low and Info findings are fixed, or carried with a reason (S14).

## Capabilities

### New Capabilities

- `git-direction-class`: the class of Git's routes to a repository's direction, the configuration it covers, the premise that no seat process runs at the close and what an unresolved cleanup leaves, the repositories in scope, entered and held, the directories the walk enters and which repository answers for each, the symlinks it follows and its scope, the precedence of a tracked class member, what lies outside the class with its reasons, and where the class is recorded.
- `git-direction-close-check`: the arm-time manifest and its close-time comparison at both boundaries, covering:
  - route components and resolutions, identity by type, and their order;
  - Git's questions, after the comparison, with a deadline of 120 seconds and a typed outcome;
  - Git's own answer at arm, and its failures;
  - the data list;
  - ordinary work;
  - budgets, and the walk's bound;
  - typed canonical refusals;
  - one resolver.
- `git-direction-box`: what the namespace box pins, where it mounts, the deadline on its own Git questions, what it claims, what it leaves alone, how it binds, its agreement with the close check, its in-box evidence, and the refusal it keeps.
- `git-direction-measurement`: the evidence:
  - the route census and the mutation sweep;
  - the corpus;
  - ordinary work in ordinary layouts;
  - the reported routes;
  - binding, what ran where, and what each instrument cannot show;
  - exact coverage.

### Modified Capabilities

- None. No spec under `openspec/specs/` covers Git's direction.

## The class, decided once

One rule closes every route: the close check records it and refuses any change, at both boundaries. The namespace box pins each repository's own direction objects where the seat could write them, and claims nothing more (S2, S20). By route element:

| Route element | Close check, every boundary | Namespace box, where the seat could write it |
|---|---|---|
| `.git` directory; bare repository | identity; walked as a git directory | read-write self bind beneath read-only direction leaves |
| `.git` gitfile | bytes; its target's route | read-only self bind |
| `.git` symlink; any symlink on a route | its link; what it names is the route's next component, recorded in its own right (S30) | not pinned (mount(2) follows a symlink); the close check holds it |
| directory on a route; `core.worktree`'s target | identity: device and inode | self-bound where it is a pinned object's parent; otherwise the close check holds it (S9) |
| content of a git or common directory | walked; data skipped by name; a regular file by digest and executable bit, never its inode (S30) | `config`, `config.worktree`, `commondir`, `gitdir`, `info/` and `worktrees/*/{commondir,config.worktree,gitdir}` read-only (a leaf that is a symlink keeps today's refusal); the rest stays writable for Git's lock-and-rename protocol |
| default hooks directory | walked whole, or absent | where it is a directory: an empty tmpfs for the operated repository, read-only for another; absent or a symlink: no mount (S21) |
| `commondir` (followed once) | bytes; its target's route | read-only |
| a repository's configuration file, or a file one includes | digest, or absent | a git directory's `config` and `config.worktree`: read-only leaves; any other: not pinned (S20) |
| `core.hooksPath` directory | walked whole, or absent | not pinned (S20) |
| global configuration location; the system file | digest, or absent. A location `GIT_CONFIG_SYSTEM` names is recorded present or absent, whatever `GIT_CONFIG_NOSYSTEM` holds; the installation's own system location with no file is item 4. A location variable that is relative, or holds a `.` or `..` component, refuses the arm (S19, S42, S46, S47) | not pinned. Outside the worktree and every declared `rw` bind it is not writable in the box, and the close check holds it everywhere |
| a file the engine environment's command scope includes | digest, or absent, wherever it lies (S36) | not pinned; the close check holds it |
| `objects/info/alternates` | digest, or absent; each named directory's route and identity | not pinned (binding it would refuse a symlinked `objects`); the close check holds it |
| an entry a seat creates | refused as an addition, unless ruled ordinary | not preventable; the close check holds it |
| a directory the walk enters | entered at arm and close, by the answers of the repository whose entry is nearest above it: the operated repository's for its own region, and a nested one's where its worktree is the entry's directory and Git's discovery opened the entry there at arm; otherwise taking nothing as ignored (S44, S48). A path of the walk's scope that becomes a symlink, or stands at the close no longer qualifying by its own path, refuses; one removed is new to a later span that makes it again (S28, S34, S40) | not pinned; the close check holds it |
| a linked worktree a seat adds | outside the operated toplevel: its administration directory allowed, its worktree item 5's; inside it, in an ignored directory too: a repository that came into scope, refused (S39) | pinned by a later call's box, as the tree then stands (S39) |
| a linked worktree the operator keeps inside the checkout | entered, in an ignored directory too: its worktree walked as a region of its own, and the path its `gitdir` names recorded down to its gitfile; a stale one's path recorded as absent (S45) | its gitfile read-only, with its parent chain (S45) |
| a symlink in a walked directory | followed where it qualifies by its own path, or lies beneath a followed target, and names a directory beneath the operated toplevel or a git or common directory in scope; elsewhere, item 5. A followed one that comes to name anything else refuses (S28, S34, S38) | not pinned (mount(2) follows a symlink) |
| an ancestor of a followed symlink's target | tested for a `.git` entry and the bare shape, as discovery tests it on its way up (S34) | not pinned; the close check holds it |
| a Git question at arm or close | at close, asked only after the comparison, of each repository that answers for a region the walk enters; at both, a deadline of 120 seconds, and a typed outcome, never Git's text, deciding a failure short of it (S18, S31, S38, S43, S44) | the same deadline and outcomes in the box's build |

## Measured

On this host: Git 2.53.0, Linux, outside any namespace box (the seat cannot nest one), in scratch repositories under a per-call `/tmp`. Each item is asserted again by a CI test under `git-direction-measurement`. These are one-off measurements, and the claims rest on the CI tests, not on them. Items 1 to 8 were measured on the first visit, 9 to 13 on the second, 14 to 19 on the third, 20 to 28 on the fourth, 29 to 35 on the fifth, 36 to 40 on the sixth.

1. **`commondir` is followed once.** With `A/commondir` naming `B` and `B/commondir` naming `C`, `git --git-dir=A rev-parse --git-common-dir` answered `B`.
2. **Hooks run on the inspection path.** A `post-index-change` hook ran on `git status` and on `git diff` when they refreshed the index, and not on `git log`.
3. **A worktree file can be configuration.** With `include.path = ../tools/git.config` in `.git/config`, `git config --show-origin` answered `file:.git/../tools/git.config`, and that file's `core.fsmonitor` ran on `git status`.
4. **A condition follows HEAD.** With `includeIf.onbranch:feat/**.path` naming the same file, its `core.fsmonitor` did not run on `main` and ran once HEAD named `feat/x`.
5. **A relative hooks path resolves against the toplevel.** With `core.hooksPath = .githooks`, a `post-index-change` hook there ran with the toplevel as its working directory, from the toplevel and from a subdirectory. `git rev-parse --git-path hooks` answered `.githooks` and `../.githooks`.
6. **An embedded bare repository captures discovery.** A seat-creatable `src` holding a bare repository with `core.bare = false`, `core.worktree = ..` and a `core.fsmonitor`:
   - From `src` and from `src/refs/x`, `git rev-parse --absolute-git-dir` answered `src`.
   - `git status` there ran the fsmonitor.
   - `safe.bareRepository=explicit` refused it.
   - From the toplevel, `src/` was listed untracked and not entered.
7. **A trace shows the spelled route and the absent probes.** `strace -f` of `git status` in the round-19 adversarial layout showed `newfstatat("../mods/lib/HEAD")` and `access("lib/../mods/lib/objects")`. That is the spelled route through `mods`, which a census can walk. Git probed and found absent:
   - `commondir`, `hooks/post-index-change`, `info/attributes`, `info/grafts`, `objects/info/alternates` and `shallow`, in both `.git` and `.git/modules/lib`;
   - data names besides (`MERGE_HEAD`, `BISECT_LOG`, the commit-graph chain, and others).
8. **Git reports alternates.** `git count-objects -v` printed an `alternate:` line for each alternate.
9. **Git names its global locations.** `git var GIT_CONFIG_GLOBAL` answered `$HOME/.config/git/config` and `$HOME/.gitconfig`, one per line. It answered `$XDG_CONFIG_HOME/git/config` first where `XDG_CONFIG_HOME` was set, and the one file `GIT_CONFIG_GLOBAL` named where that was set. With `HOME` unset it answered nothing and exited 1. `git var GIT_CONFIG_SYSTEM` answered `/etc/gitconfig`, and nothing, exiting 1, under `GIT_CONFIG_NOSYSTEM=1`.
10. **Git probes absent configuration.** `strace -f` of `git status` in a fresh repository showed `access()` of `/etc/gitconfig`, `$HOME/.config/git/config` and `$HOME/.gitconfig`, each `ENOENT`, and probes of `$HOME/.config/git/ignore`, `$HOME/.config/git/attributes` and `/etc/gitattributes`. The clarifier of run `1088b21` measured that a `core.fsmonitor` in a `~/.gitconfig` created afterwards runs on `git status`.
11. **Git blocks on a FIFO.** Under a 3-second `timeout`, each of these was killed (exit 124):
    - `git ls-files --stage`, with a FIFO in place of `.git/index`;
    - `git ls-files --stage`, with a FIFO at an `include.path` target;
    - `git ls-files --others --ignored --directory --exclude-standard`, with a FIFO `.gitignore`, even under `core.excludesFile=/dev/null`.
12. **`.gitmodules` can neither run a program nor name a directory outside `modules/`.** `git submodule update --init` answered `fatal: invalid value for 'submodule.lib.update'` for `update = !touch …` set in `.gitmodules`, and ran nothing. For a submodule named `../../evil` it warned `ignoring suspicious submodule name: ../../evil`, and used no such name.
13. **Deepening rewrites `shallow`.** In a depth-1 clone, a plain `git fetch` and `git gc` left `shallow` unchanged, and `git fetch --deepen 1` rewrote it.
14. **Discovery through a symlink starts at its target.** With `A/lnk` a symlink to `../B/sub`, `git rev-parse --absolute-git-dir` run in `A/lnk` answered `B/.git`. With `helpers` a symlink to `.git/objects/evil/inner`, which held a repository, it answered `.git/objects/evil/inner/.git`. Through a symlink to a directory beneath `.git/objects` that held none, it answered the operated `.git`.
15. **Data can shrink the walk.** The clarifier's two cases, reproduced:
    - after `git rm -r --cached src` and `src/` in `.gitignore`, the ignored listing named `src/`, and `git status` run in `src` ran the `core.fsmonitor` of a repository created there;
    - with a tracked `sub` moved aside and replaced by a symlink to `.git/objects/evil`, which held a repository, `git rev-parse --absolute-git-dir` in `sub` answered `.git/objects/evil/.git`, and `git status` there ran its fsmonitor.
16. **A file inside a directory can take it out of the walk.** With `out/.gitignore` holding `*`, `git status --ignored` showed `!! out/`, and the ignored listing named `out/`.
17. **An equal rewrite changes a file's inode, not its bytes.** `git config -f tools/git.config core.editor vi`, the value the included file already held, left it with a new inode and the same SHA-256. In a git-new-workdir layout, `git config user.name` with the value it held, set through the checkout's `config` symlink, left the link as it was and the original repository's `.git/config` with a new inode and the same SHA-256.
18. **A split index writes its shared part.** Under `core.splitIndex=true`, `git add` and `git commit` wrote `.git/sharedindex.<40 hex>`.
19. **The close's two questions are fast.** Warm, on this checkout (5,327 tracked paths in 1,049 directories), `git ls-files --stage` took 0.006 seconds and the ignored-directory listing 0.024. On a synthetic checkout of 100,000 tracked paths in 10,101 directories, beside an ignored build tree of 100,000 files, they took 0.044 and 0.19 seconds.
20. **The command scope names configuration files.**
    - With `GIT_CONFIG_COUNT=1`, `GIT_CONFIG_KEY_0=include.path` and `GIT_CONFIG_VALUE_0` an absolute path, `git config --show-origin --show-scope --list` answered the scope `command` and the origin `command line:` for `include.path=<path>`, and the scope `command` and the origin `file:<path>` for each key of the included file. `GIT_CONFIG_PARAMETERS="'include.path'='<path>'"` answered the same, and a `core.fsmonitor` in that file ran on `git status`.
    - A relative path there, from either variable or from `git -c`, was refused with `error: relative config includes must come from files` and `fatal: unable to parse command-line config`, exit 128.
    - git(1) documents `GIT_CONFIG_COUNT` and its pairs, and not `GIT_CONFIG_PARAMETERS`. The seat's own process environment carried `GIT_CONFIG_PARAMETERS` (`'commit.gpgsign'='false'`).
21. **Discovery walks up from a symlink's target.** With `helpers` a symlink to `.git/objects/ab/cd` and a repository at `.git/objects/ab/.git`, `git rev-parse --absolute-git-dir` in `helpers` answered `.git/objects/ab/.git`. With `.git/objects/ab` holding `HEAD`, `objects` and `refs` instead, it answered `.git/objects/ab`, `--is-bare-repository` answered `true`, and `safe.bareRepository=explicit` refused it.
22. **The ignored listing and empty directories.** With `--no-empty-directory`, `git ls-files --others --ignored --directory --exclude-standard` omitted an empty `build/` that `.gitignore` names; without it, the listing named `build/`. After `git clean -fdq` left `out/` holding only an ignored `b.o`, the listing named `out/` and `out/b.o`, `git status --ignored` showed `!! out/`, `git status` showed nothing of it, and `git check-ignore out` matched no pattern.
23. **Ignored symlinks.** A pattern `lnk` put a symlink `lnk` in the ignored listing as a file. A pattern `lnk2/` left a symlink `lnk2` in the untracked listing.
24. **A submodule's own ignore rules.** In a superproject with an initialized submodule `lib` whose `.gitignore` holds `build/`, and a repository created at `lib/build/_deps/x-src`, the superproject's ignored and untracked listings named nothing beneath `lib/`, and its status was clean. `lib`'s own ignored listing named `build/`, and discovery in `lib/build/_deps/x-src` answered that repository.
25. **A sibling's relative hooks path.** With `core.hooksPath = .githooks` in the shared configuration, `git rev-parse --git-path hooks` answered `.githooks` in the operated worktree and in a sibling linked worktree, whose `--show-toplevel` answered the sibling.
26. **Repositories with no worktree to ask from.**
    - After `git worktree add ../gone` and `rm -rf ../gone`, Git run in `../gone` answered `fatal: cannot change to`, exit 128, and `git -c gc.worktreePruneExpire=now gc` removed `.git/worktrees/gone`.
    - After `git submodule deinit -f lib`, `lib` was an empty directory and `.git/modules/lib` remained. Git run in `lib` under `GIT_CEILING_DIRECTORIES` naming the toplevel answered `fatal: not a git repository`, exit 128.
27. **The order-dependent shrink, reproduced.** With a tracked symlink `include` naming a tracked `src/include`, the clarifier's sequence was run: `git rm -r --cached src/include`, `src/include/` added to `.gitignore`, `include` removed, and a repository with a `core.fsmonitor` created in `src/include`. The ignored listing then named `src/` and `src/include/`, and `git status` run in `src/include` ran the fsmonitor.
28. **Per-repository questions are fast.** In a superproject with 24 initialized submodules of 50 tracked files each, warm, the 48 questions (`ls-files --stage`, and the ignored listing, per submodule, through `--git-dir` and `--work-tree`) took 0.11 seconds together.
29. **A linked worktree a seat adds inside the checkout takes direction of its own.** With `core.hooksPath = .githooks` in the shared configuration, after `git worktree add wt2` inside the toplevel:
    - in `wt2`, `git rev-parse --git-path hooks` answered `.githooks`, and `--show-toplevel` answered `wt2`;
    - a `post-index-change` hook written into `wt2/.githooks` ran on `git status` there;
    - the operated repository's status listed `?? wt2/`;
    - `.git/worktrees/wt2` held `HEAD`, `ORIG_HEAD`, `commondir`, `gitdir`, `index`, `logs/HEAD` and an empty `refs/`.

    After `git worktree add build/wt`, where `.gitignore` names `build/`, the operated repository's status showed only `!! build/`. `git worktree list` still named `build/wt`, and a hook written into `build/wt/.githooks` ran on `git status` there.
30. **A deletion and a re-creation split across spans, and one span's new ignored directory.**
    - In a repository tracking `src/a.c`, these three left the ignored listing empty, and the status `D  src/a.c` and `?? .gitignore`: `git rm -r --cached src`, `src/` added to `.gitignore`, and `rm -rf src`. Making `src` again, with a repository whose `core.fsmonitor` names a marker, made the ignored listing name `src/`, and `git status` run in `src` ran the marker.
    - In one span instead: making `src/gen` with such a repository, and a `src/.gitignore` naming `gen/`, made the ignored listing name `src/gen/` and the status show only `?? src/.gitignore`. `git status` run in `src/gen` ran the marker.
31. **Git reads its scopes in one order.** `git config --show-origin --show-scope --list` named the scopes in this order:
    - the system file;
    - the global file;
    - `.git/config`;
    - the command scope: the include that `GIT_CONFIG_COUNT`'s pair carried and its file, then the include that `GIT_CONFIG_PARAMETERS` carried and its file.
32. **`GIT_CONFIG_SYSTEM` moves the system location anywhere.**
    - With it naming an absent file in the worktree, `git var GIT_CONFIG_SYSTEM` named that file and exited 0, and `git status` probed it with `access(2)`, `ENOENT`.
    - Once a file setting `core.fsmonitor` was there, `git status` ran it.
    - Under `GIT_CONFIG_NOSYSTEM=1` it did not, and `git var GIT_CONFIG_SYSTEM` exited 1.
    - Without the variable, `git var GIT_CONFIG_SYSTEM` named `/etc/gitconfig`, absent on this host, and exited 0.
33. **Git stops at a gitfile it cannot read.**
    - A nested `.git` file holding `garbage`, or empty, answered `fatal: invalid gitfile format: <path>`, exit 128. It did so to `git rev-parse --absolute-git-dir` with `GIT_CEILING_DIRECTORIES` naming its parent, to the same without it from inside the superproject, and to `git status` there. Git did not go on up to the superproject.
    - A gitfile naming a missing directory answered `fatal: not a git repository: <path>`, exit 128.
34. **A nested repository Git cannot list.**
    - Its `config` set `core.repositoryformatversion = 1` and an unknown `extensions.*` key. Then `git rev-parse`, `git ls-files --stage`, the ignored listing through `--git-dir` and `--work-tree`, and `git status` each answered `fatal: unknown repository extension found`, exit 128.
    - With its `index` cut short instead, `git ls-files --stage` and `git status` answered `index file smaller than expected`, exit 128.
35. **A nested repository can claim another directory as its worktree.** `vendor/y/.git` was a gitfile naming a git directory whose `core.worktree` names the operated toplevel.
    - `git rev-parse --show-toplevel` run in `vendor/y`, and in `vendor/y/build`, answered the toplevel.
    - `git status` there listed the toplevel's own files as untracked, and its `core.fsmonitor` ran with the toplevel as its working directory.
    - The superproject's listing named only `vendor/`.
    - An ordinary submodule's `core.worktree`, `../../../lib`, names `lib`, the directory holding its gitfile.

36. **An operator's linked worktree inside an ignored directory takes direction of its own.** With `.worktrees/` in `.gitignore`, `core.hooksPath = .githooks` in the shared configuration, and `git worktree add .worktrees/feature`:
    - the operated repository's status showed only `!! .worktrees/`, and `git worktree list --porcelain` named `.worktrees/feature`;
    - in `.worktrees/feature`, `git rev-parse --git-path hooks --show-toplevel` answered `.githooks` and `.worktrees/feature`, and a `post-index-change` hook written into `.worktrees/feature/.githooks` ran on `git status` there;
    - a repository was planted beneath `.git/objects/evil`, with `core.worktree` naming `.worktrees/feature` and a `core.fsmonitor`, and the worktree's gitfile rewritten to name it. The operated status and `git worktree list` were then unchanged, and `git status` in `.worktrees/feature` ran that fsmonitor. This reproduces the clarifier's measurement.
37. **A stale worktree's path, brought back.** After `git worktree add .worktrees/gone` and `rm -rf .worktrees/gone`, `git worktree list --porcelain` marked it `prunable gitdir file points to non-existent location`. A gitfile written back at `.worktrees/gone/.git`, naming `.git/worktrees/gone`, took that mark away, and a `post-index-change` hook in `.worktrees/gone/.githooks` ran on `git status` there. The operated status stayed `!! .worktrees/`.
38. **How Git reads the location variables.** Run from a subdirectory `sub`:
    - **Relative values.** `git var GIT_CONFIG_GLOBAL` answered `rel/.config/git/config` and `rel/.gitconfig` under `HOME=rel`, `rel/git/config` first under `XDG_CONFIG_HOME=rel`, `rel.cfg` under `GIT_CONFIG_GLOBAL=rel.cfg`, and `~/g.cfg` under `GIT_CONFIG_GLOBAL=~/g.cfg`: Git expands no `~` there. Under `GIT_CONFIG_GLOBAL=rel.cfg`, `git status` probed `rel.cfg` with `access(2)` in `sub`, and again after its `chdir` to the toplevel. The clarifier measured, besides, that Git run in a submodule read the submodule's own `rel.cfg`.
    - **Empty values.** Under an empty `HOME`, Git probed `/.config/git/config` and `/.gitconfig`. Under an empty `XDG_CONFIG_HOME`, it used `$HOME/.config/git/config`. Under an empty `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM`, it probed `access("")`, and read no other location for that scope; `git var GIT_CONFIG_GLOBAL` then exited 1.
    - **A `..` after a symlink.** Let `a` be a symlink to `other/deep`, so that `a/..` names `other` as the kernel resolves it and the directory holding `a` as written. Under `GIT_CONFIG_GLOBAL=<that directory>/a/../g.cfg`, `git var` named `<that directory>/g.cfg`, but `git status` opened the path as written, read `other/g.cfg`, and ran its `core.fsmonitor`. Under the same form of `GIT_CONFIG_SYSTEM`, `git status` opened `<that directory>/s.cfg` and ran its `core.fsmonitor`: Git normalizes that variable lexically before it reads it, and `git var GIT_CONFIG_SYSTEM` named the same file.
39. **Git reads `GIT_CONFIG_NOSYSTEM` as a boolean.** With `GIT_CONFIG_SYSTEM` naming a file that sets `core.fsmonitor`:
    - Git read the file, `git var GIT_CONFIG_SYSTEM` named it, and the fsmonitor ran, under `0`, `00`, `false`, `FALSE`, `no`, `off` and an empty value;
    - Git skipped it, and `git var` exited 1, under `1`, `2`, `-1`, `0x1`, `010`, `1k`, ` 1`, `true`, `TRUE`, `yes` and `on`;
    - under `maybe` and `1 `, every command answered `fatal: bad boolean environment value`, exit 128.
40. **An entry Git does not open bounds no region for Git.** On this host's case-sensitive volume, `X/.GIT` was a git directory whose `info/exclude` named `build/`, and `X/build/evil` held a repository whose configuration set `core.fsmonitor`.
    - The operated repository listed `X/` as untracked, and ignored nothing there.
    - `git rev-parse --absolute-git-dir` from `X`, with `GIT_CEILING_DIRECTORIES` naming the toplevel, answered `not a git repository`, exit 128.
    - `git --git-dir=X/.GIT --work-tree=X ls-files --others --ignored --directory --exclude-standard` named `build/`, exit 0.
    - `git status` in `X/build/evil` ran that fsmonitor. This reproduces the clarifier's measurement.

By reading, not run:

- **The box already refuses a symlinked `config`.** The box opens the operated repository's `config` with `openat2(RESOLVE_NO_SYMLINKS)` and holds it to one regular file (`sealed.rs` `retained`, `sealed/opened.rs` `below`). So a git-new-workdir or `repo` checkout, whose `config` is a symlink, is refused at box build today (S12). That refusal predates this story's rounds 17 to 19: it was in place when the crates split on 2026-12-01 (`170db98ecf`).
- **The private store copies module git dirs.** `copy_worktree_admin` copies `worktrees/<name>/modules/` into a private-common store.
- **Promotion carries no copy back.** Promotion fetches only objects and refs, with `fetch.fsckObjects`, so nothing from that copy reaches the host (cor-2, S9).
- **Round 19's walk skips what the operated repository ignores.** `observe_worktree_git` (`git/nested.rs`) passes `nested_git_paths` every directory the superproject's ignored listing names and holds no tracked path, as one to skip. So at `d089a694b3` no gitfile of a linked worktree in an ignored directory was recorded (S45).
- **Brokkr's own lanes lie outside every checkout.** `validate_worktree_root_with` refuses a managed worktree root inside a Git worktree (`InsideWorktree`, decision 0138 ruling 2).
- **Bubblewrap follows a symlink at a tmpfs destination, and makes a missing one.** Its `ensure_dir` `stat`s through a link, and `mkdir`s a destination that does not exist; mount(2) then follows the link. So the box's `--tmpfs <git>/hooks`:
  - lands on a symlinked hooks directory's target where the box shows it;
  - fails the box, untyped, where it does not;
  - makes an absent `hooks` on the host through the read-write self bind (S21).
- **The close runs Git before it compares.** `DirectionManifest::reobserve` (`git/direction.rs`) calls `observe_worktree_git` (`git/nested.rs`), which runs `git ls-files --stage` and `git ls-files --others --ignored --directory --exclude-standard`, before `verify` compares any entry (S18).
- **The attempt's tree ends before the close.** `finish` (`brokkr-protocol`, `process.rs`) ends the attempt's tree (`process/tree.rs`, `end`) before it builds the report, whose cleanup is `Settled` or `Unresolved`. The close (`finish_gate_head_check`) runs in `Engine::append` as the effect's settled outcome is journaled, after the report (S29).
- **One container call does not end a `setsid` process.** `execute_container` kills the call's process group only, and its own test kills the escaped grandchild by pid afterwards (`container/tests.rs`). The attempt's end records and ends it (S29).
- **The box ends its processes with it.** Every box opens with `--unshare-pid` (`namespace/isolation.rs`) and `--die-with-parent` (`namespace.rs`), and a hands server builds one box per call (decision 0043's addendum).
- **The walker records a symlink target's inode.** `TargetEntry::Regular` (`git/direction/observe.rs`) holds the target's device and inode beside its digest, so an equal rewrite of a symlinked `config`'s target is a change at `d089a694b3` (S30).
- **Git's built-in FSMonitor writes in the git directory.** Git's source names `fsmonitor--daemon.ipc` and makes `fsmonitor--daemon/cookies/` there. The clarifier read it; this visit relies on that reading and on macOS CI, since this host's Git does not build the daemon (S32).

Not measured here: any namespace box, exact coverage, macOS, an HFS+ volume, a Git older than 2.42, Git's built-in FSMonitor, and the Git versions on CI's runners.

## Clarifications

The clarifier of run `1088b21` returned 18 open questions, verbatim in commission `1088b22`. Each is answered below by a ruling and the scenarios that encode it, as the dialect places a clarify answer. Two were marked `security: true`. A clarify word cannot carry that flag, so this record carries the question's bearing on security in its severity and its text.

### Q1 — `absent-global-config-locations-unrecorded` (Medium; bears on security: a container-boundary reach)

- **Ruling.** The arm records every location of the global configuration scope under the engine's environment, present or absent, and a seat that creates one is refused. The system location where no file is there is outside the class, under item 4: creating a file there needs write access to Git's installation prefix, and a seat with that access can replace Git's programs.
- **Encoded in.**
  - `git-direction-class`: the configuration paragraph, item 4, *A global configuration location with no file (clarify Q1)* and *A system location with no file (clarify Q1)*.
  - `git-direction-close-check`: *A global location created after arm (clarify Q1)*.
  - `git-direction-measurement`: *A created global configuration file (clarify Q7)*, and the census's class 1.
- **Decision.** S19.
- **Narrowed on the fifth visit (Q38).** The reason given for the system location holds only for the installation's own location. A location `GIT_CONFIG_SYSTEM` names can lie anywhere, so it is recorded, present or absent (S42).
- **Completed on the sixth visit (Q42).** A location variable that is relative, or holds a `.` or `..` component, refuses the arm, and an empty one names what Git names (S46).

### Q2 — `close-observation-runs-git-that-can-block` (Medium)

- **Ruling.** The close compares every recorded route and walked directory before it runs any Git, so a FIFO at a recorded path refuses as a change. It then asks the pinned Git only two data questions, after holding the index to a regular file or absent. Every Git process at arm and at close has a deadline, kills its process group there, and refuses typed. The arm's questions take the same deadline.
- **Encoded in.**
  - `git-direction-close-check`: the requirement *The close asks Git only after the comparison, and every Git question has a deadline*, with its five scenarios.
  - `git-direction-box`: *The box's own Git questions have the close check's deadline*, and *A FIFO left by an earlier call (clarify Q2)*.
  - `git-direction-class`: the walk paragraph, and the statement of when the class holds.
- **Decision.** S18, amending S5.

### Q3 — `tracked-direction-objects-cost-undecided` (Medium)

- **Ruling.**
  - **Precedence:** the class comes first. A change to a class member parks the run even when the commission asked for it.
  - **In the box:** it no longer pins configuration-named worktree content, so a Git operation or a tool that rewrites one completes there. The close refuses a real change and passes an identical rewrite.
  - **Unchanged:** a repository's own git directory keeps its pins, a tracked bare repository's included.
- **Encoded in.**
  - `git-direction-class`: *A class member is direction whether or not it is tracked*, and its four scenarios.
  - `git-direction-box`: *Configuration-named worktree content stays writable (clarify Q3)*.
  - `git-direction-close-check`: *An identical rewrite (clarify Q3)*.
- **Decision.** S20, amending S2 and S10.

### Q4 — `symlinked-default-hooks-box-rule-missing` (Medium)

- **Ruling.** The box puts no mount on or through a symlink. A symlinked default hooks directory gets no mount, and the close holds its re-point and its target's content, wherever that lies.
- **Encoded in.** `git-direction-box`: the requirement *The box mounts only on what exists, and never on or through a symlink*, with *A symlinked default hooks directory outside the worktree (clarify Q4)*, an in-box test of an absolute out-of-worktree target, and *A symlinked default hooks directory inside the worktree (clarify Q4)*.
- **Decision.** S21.

### Q5 — `sibling-worktree-discovery-scope-unruled` (Medium; bears on security: a container-boundary reach)

- **Ruling.** Item 5 widens to every directory outside the operated toplevel, sibling linked worktrees among them, with three reasons:
  - under the namespace box, a sibling worktree is not mounted;
  - under the container boundary, the outer container bounds writes outside the operated checkout, and a seat there can rewrite every program a sibling's own builds run;
  - a sibling a Brokkr run operates is closed by that run's manifest.

  The common directory is still walked whole, so every sibling's administration directory in it stays recorded.
- **Encoded in.** `git-direction-class`: item 5, and *A sibling linked worktree (clarify Q5)*, a container-seat scenario.
- **Decision.** S22.

### Q6 — `census-class-precedence-unstated` (Low)

- **Ruling.** The census tries its classes in order, 1 to 5, and the first that fits wins. It fails on four things:
  - a class-1 path the manifest does not record;
  - a class-2 name the data list does not hold;
  - a class-3 probe outside the walk;
  - a program in no class.

  Classes 4 and 5 are catch-alls by design, and the sweep covers them.
- **Encoded in.** `git-direction-measurement`: the census requirement and *Class precedence (clarify Q6)*.
- **Decision.** S24.

### Q7 — `sweep-bounds-and-probe-content-unstated` (Low)

- **Ruling.**
  - **Content:** every created object is a marker object of a stated content, with a distinct marker per mutation.
  - **Oracle:** the oracle is the arm's direction questions plus the markers, and over-refusal does not fail the sweep.
  - **Reduction:** one representative stands for each group the close treats alike, and the evidence lists them.
  - **Bound:** 15 minutes per CI host. A layout that does not fit is split, never sampled further.
- **Encoded in.** `git-direction-measurement`: the sweep requirement, *A created global configuration file (clarify Q7)* and *A created data file (clarify Q7)*.
- **Decision.** S24.

### Q8 — `arm-git-query-failure-modes-unruled` (Low)

- **Ruling.**
  - **How the arm asks:** under the engine's environment, with decision 0164's program-running pins except `core.hooksPath`, and only through commands that run no hook. Discovery is bounded at the entry by running from the repository's toplevel under `GIT_CEILING_DIRECTORIES`.
  - **When Git refuses:** ownership, `safe.bareRepository`, malformed configuration, an unknown extension, or a question an older Git does not know. The repository is then recorded by Brokkr's own resolution, the evidence names the refusal, and the arm succeeds.
  - **At the deadline:** the arm refuses.
- **Encoded in.** `git-direction-close-check`: the arm's requirement and its four `(clarify Q8)` scenarios.
- **Decision.** S25.
- **Generalized on the fifth visit (Q39).** The refusals listed above are examples, not a set the arm checks. Every failure short of the deadline is tolerated, read from the question's typed outcome and never from Git's text (S43).

### Q9 — `symlinked-gitdir-subdirectory-walk-unstated` (Low)

- **Ruling.** A symlink in a git directory whose name is not data is recorded by its link and target. Its directory target is walked with the scope its name has in place, under the same budget (decision 0166 ruling 3, kept). A module git directory reached through a symlinked `modules/` is beneath that git directory, and in scope.
- **Encoded in.**
  - `git-direction-close-check`: the arm's first requirement and *A symlinked `info` in a git-new-workdir checkout (clarify Q9)*.
  - `git-direction-class`: *A module git directory through a symlinked `modules/` (clarify Q9)*.
- **Decision.** S26.

### Q10 — `s9-pin-rule-conflicts-with-box-table` (Low)

- **Ruling.** S9 is aligned with the box's table. The box pins objects, not route components: a repository's git directory and its leaves, its gitfile and its default hooks directory, each with its parent chain. Every other component is held by the close check. Every existing non-symlink object can be bound onto itself, so "no mount can pin it" names no case, and the refusal clause goes. The box refuses only as U8k does.
- **Encoded in.** `git-direction-box`: the pin requirement, *What the box does not show the seat writable is neither bound nor refused*, and *A route directory that is no pinned object's parent (clarify Q10)*.
- **Decision.** S9, amended.

### Q11 — `budget-for-records-outside-git-dirs-unassigned` (Low)

- **Ruling.** Each repository in scope has a budget for its records outside every git and hooks directory. The global and system configuration scopes share one of their own. All use the same 512 entries, 8 MiB and 1 MiB per file.
- **Encoded in.** `git-direction-close-check`: *Every record counts against a named budget, and a budget refuses typed*, and *A flood of includes (clarify Q11)*.
- **Decision.** S23.

### Q12 — `gitmodules-exclusion-reason-inaccurate` (Low)

- **Ruling.** The reason was wrong, and it is corrected. `.gitmodules` names URLs, paths and names, and none of them is direction:
  - a URL fetches objects, which are data;
  - a path is walked worktree content;
  - a name selects a directory under the recorded `<common>/modules/`, and Git ignores one that would leave it;
  - Git refuses a `!command` update mode taken from `.gitmodules`.
- **Encoded in.** `git-direction-class`: item 2, and *A remapped `.gitmodules` (clarify Q12)*, measured.
- **Decision.** S27.

### Q13 — `shallow-and-grafts-ruling-missing` (Low)

- **Ruling.** `shallow` joins the data list: it is history data that `git fetch --deepen` and `--unshallow` rewrite in ordinary work, measured. `info/grafts` stays recorded, because no ordinary command writes it. Fetching and gc in a shallow clone are ordinary work.
- **Encoded in.**
  - `git-direction-class`: item 3, and *History data (clarify Q13)*.
  - `git-direction-close-check`: the data list, *A deepened shallow clone (clarify Q13)* and *Grafts written (clarify Q13)*.
- **Decision.** S26.

### Q14 — `hfs-ignorable-dotgit-equivalence-unruled` (Low)

- **Ruling.** HFS+ volumes are not refused, and the equivalence is in scope. A name that is `.git` once HFS+'s ignorable code points are removed, as Git's `is_hfs_dotgit` judges, is a `.git` entry on every host. NTFS's equivalences are Windows-only.
- **Encoded in.** `git-direction-class`: the scope requirement and *A name HFS+ opens as `.git` (clarify Q14)*.
- **Decision.** S27.
- **Completed on the sixth visit (Q44).** "Holding it in scope refuses only a change no Git takes" held only while the entry bounded no region. On a volume where Git does not open such a name, the repository it resolves to now answers for no region, so the claim holds again (S48).

### Q15 — `absent-path-canonical-form-unstated` (Low)

- **Ruling.** A route resolves physically, as the kernel resolves Git's own calls, and `..` is never resolved lexically. An absent path's canonical form is its deepest existing ancestor's canonical path, joined with its first missing component.
- **Encoded in.** `git-direction-close-check`: the arm's first requirement and the refusals requirement, with *`..` after a symlink (clarify Q15)*, *An absent path behind a missing directory (clarify Q15)* and *An absent path behind a dangling symlink (clarify Q15)*.
- **Decision.** S23.

### Q16 — `refusal-order-across-routes-unstated` (Low)

- **Ruling.** The close compares in one fixed order:
  - repositories, the operated one first, then by the canonical path of their entry;
  - within each: the entry, then each route's components before its resolution, then its walked content;
  - then the global scope and the system file;
  - then additions.
- **Encoded in.** `git-direction-close-check`: the close requirement and *A component before a resolution, a change before an addition (clarify Q16)*.
- **Decision.** S23.
- **Corrected on the fifth visit (Q37).** Step 1 also compared each repository's configuration "in Git's reading order", which reaches the global and system files there too, and the command scope's includes had no place. Each repository's step now compares only its own scopes. The scopes every repository shares come once, after every repository, in Git's reading order: system, global, then command (S41).

### Q17 — `global-config-environment-owner-unstated` (Low)

- **Ruling.** The class covers the scopes of the engine's own process environment. Configuration Git reads only under another environment is item 4, and the guide tells an operator who runs Brokkr under a service user or another `HOME`.
- **Encoded in.** `git-direction-class`: the configuration paragraph, item 4, and *Configuration under another environment (clarify Q17)*.
- **Decision.** S19.

### Q18 — `box-mountpoints-left-on-host-unruled` (Low)

- **Ruling.** The box creates no host path to mount on. An absent default hooks directory gets no mount, and the close refuses its creation. An in-box test runs a box over three layouts and closes clean: an operated repository without hooks, a tracked bare repository without hooks, and a module made with `--template=`.
- **Encoded in.** `git-direction-box`: *A default hooks directory that does not exist (clarify Q18)*.
- **Decision.** S21.

### The second clarify visit

The clarifier's second visit, at `975ad1ddd0`, found Q1 to Q18 answered and nine questions open, Q19 to Q27 below by its finding ids. Two are Medium and bear on security; a clarify word carries that in its text and severity. Four of the Low ones are defects in this record's answers to Q6, Q11, Q15 and Q16, and are corrected where those answers stand.

### Q19 — `walked-set-steerable-by-seat-data` (Medium; bears on security: a namespace-boxed reach)

- **Ruling.** The walk's scope is part of the class, and a seat cannot shrink it unseen.
  - A directory the arm's walk entered by its own path, which the close finds a symlink or a directory its own walk would not enter, refuses, naming it. So untracking and ignoring `src/` refuses at the close of the span that did it, and no later span takes `src` out of the walk before the operator has read that refusal.
  - The walk follows every symlink in a directory it enters whose target is a directory beneath the operated toplevel, or beneath a git or common directory in scope, and enters that target and everything beneath it, once per canonical directory. Git's discovery through a symlink starts at its target (Measured, item 14), so a new symlink into `.git/objects` is followed, and a repository behind it refused.
  - A directory a build creates and Git ignores during the span was not entered at arm, and closes clean.
  - Item 5 names what the walk still does not enter, with reasons: an ignored directory the arm did not enter, a `.git` entry's content reached by its own path, and every directory outside the operated toplevel and the git directories in scope.
- **Encoded in.**
  - `git-direction-class`: the walk paragraphs, item 5, and the scenarios marked `(clarify Q19)`;
  - `git-direction-close-check`: the close's refusals and its order, and *A directory that leaves the walk (clarify Q19)*;
  - `git-direction-box`: *A repository the walk reaches through a symlink (clarify Q19)*;
  - `git-direction-measurement`: the corpus, the sweep's pairs and oracle, and the tests that fail on round 19's code.
- **Decision.** S28.
- **Corrected on the fourth visit (Q28).** The scope this ruling kept, the directories "entered by their own path, through no symlink", depended on the walk's order. Q28 defines the scope by the tree, holds the symlinks the walk follows, and tests the ancestors discovery walks up through (S34).
- **Corrected on the fifth visit (Q36).** "No later span takes `src` out of the walk" holds only while `src` stands. A seat that deletes it in one span and makes it again, ignored, in a later one is not refused, because the class holds no path across spans. Q36 names that route in item 5 with its reason, and corrects the claim (S40).

### Q20 — `seat-process-outliving-span-unruled` (Medium; bears on security: a container-boundary reach)

- **Ruling.** The premise is stated, and already held. The close runs after the attempt's report, and the report returns only once the attempt's whole process tree is proven gone, a `setsid` process included (decision 0006's addendum, #403). An end that cannot be proven parks the run `indeterminate`. The process-group kill of one container call is not the boundary's only end; the attempt's end is. Under the namespace box, each call's processes also end with the box's PID namespace. The settlement residuals the operator accepted on 2026-09-28 are this class's residuals too, and #472 closes them by construction.
- **Encoded in.**
  - `git-direction-class`: the premise paragraph, and the three scenarios marked `(clarify Q20)`;
  - `git-direction-measurement`: the premise's two tests, and the limits.
- **Decision.** S29.
- **Completed on the fourth visit (Q32).** "Until the operator settles it" did not say what settling restores. Q32 rules that the release restores no claim for the span, and names what the guide tells the operator (S37).

### Q21 — `census-classes-leave-git-dir-content-unclassified` (Low; corrects Q6's answer)

- **Ruling.** The census's classes are defined by where a path lies, so every path fits one and every failure can fire.
  - Class 2 is every other path beneath a git, common or hooks directory in scope, present or absent, and fails where the name is not data and the manifest neither records it nor refuses its creation.
  - Class 3 is a directory or discovery name beneath the toplevel or a followed symlink target, and fails in a directory the walk's rule enters that the arm's walk did not.
  - The shell Git runs a command line through is a program class. The census gives `git commit` its message, and runs with an output that is not a terminal, so Git starts no editor and no pager.
- **Encoded in.** `git-direction-measurement`: the census requirement and the scenarios marked `(clarify Q21)`.
- **Decision.** S24, amended.
- **Corrected on the fourth visit (Q31).** Its scenario for a newer Git's state file relied on class 2, whose failure cannot fire for such a name. Q31 replaces it with the census's close, and gives class 2 a scenario that can fail.

### Q22 — `refusal-order-incomplete-and-conflicting` (Low; corrects Q15's and Q16's answers)

- **Ruling.**
  - **The order:** within a repository, routes by kind: git directory, common directory, worktree, configuration in Git's reading order, hooks directory, object directories. A hooks directory outside the git directories is compared after their content. Changes found without Git come before the Git questions, and the walk's scope and its additions after them.
  - **The two scenarios:** a symlink is recorded by its link alone, and what it names in its own right, so the dangling-symlink scenario names `/opt/conf`, as it said. The global-location scenario now states which directories exist at arm, and names the first component a seat must create.
- **Encoded in.** `git-direction-close-check`: the close's order, the scenarios marked `(clarify Q22)`, and the two scenarios corrected.
- **Decision.** S23, amended; S30.
- **Completed on the fifth visit (Q37).** "Configuration in Git's reading order" now means a repository's own scopes, local and worktree. The shared scopes come in a step of their own (S41).

### Q23 — `file-identity-undefined` (Low)

- **Ruling.** Identity is defined by type.
  - A directory on a route, and a git, common or hooks directory: device and inode.
  - A directory in walked content: its presence, each entry beneath it in its own right.
  - A regular file: its bytes' digest and its executable bit, never its inode.
  - A symlink: its link bytes. A special file: its type. An absent path: absent.
  - So an equal rewrite by lock and rename closes clean, of an included file and of a symlinked `config`'s target alike (Measured, item 17).
- **Encoded in.** `git-direction-close-check`: the arm's first requirement, the ordinary-work allowance, and the two scenarios marked `(clarify Q23)`.
- **Decision.** S30.

### Q24 — `deadline-value-unstated` (Low)

- **Ruling.** The deadline is 120 seconds for every Git process, at arm, at close and in the box's build. It is a constant, not an operator's setting. A test that needs a shorter one passes it through a closure seam, and another test pins it. A large ordinary layout's questions finish far within it (Measured, item 19).
- **Encoded in.**
  - `git-direction-close-check`: the deadline requirement, and *A large ordinary layout stays within the deadline (clarify Q24)*;
  - `git-direction-box`: the box's own deadline.
- **Decision.** S31, amending S18.

### Q25 — `per-repository-budget-worktree-item-undefined` (Low; corrects Q11's answer)

- **Ruling.** "Its worktree" meant its worktree's route, `core.worktree`'s components and resolution, and now says so. The directories the walk enters are not records and count against no budget. The walk is bounded by the tree it walks: each directory once by canonical path, no open that can block, a path the kernel will not resolve refused typed. Its time and the scope the arm keeps grow linearly with the directories present. A seat's flood slows its own close and cannot pass it.
- **Encoded in.** `git-direction-close-check`: the budget requirement and the two scenarios marked `(clarify Q25)`.
- **Decision.** S23, amended; S28.

### Q26 — `ordinary-git-state-missing-from-data-list` (Low)

- **Ruling.** Both are ordinary state and join the data list.
  - **Split index:** every file whose name begins `sharedindex.` (Measured, item 18).
  - **Built-in FSMonitor:** its socket `fsmonitor--daemon.ipc` and its directory `fsmonitor--daemon/`.
  - **Measured from now on:** the census closes after its commands and must close clean, so an ordinary command that writes outside the data list fails it on Linux. The macOS ordinary-work test covers the daemon.
- **Encoded in.**
  - `git-direction-close-check`: the data list, and the two scenarios marked `(clarify Q26)`;
  - `git-direction-measurement`: the census's close, the corpus and the ordinary operations.
- **Decision.** S32.

### Q27 — `decisions-0164-0165-amendment-unstated` (Low)

- **Ruling.** Decision 0164 ruling 4 and decision 0165 rulings 2 and 4 are amended in place, each saying so and naming decision 0166. Both decisions keep `proposed`, and 0164 ruling 4 keeps verbatim the operator's words of 2026-12-15 it opens with. Ruling 4 of 0165 is amended too, since S30 changes how a symlink is recorded.
- **Encoded in.** `git-direction-class`: the records requirement, and *The amended neighbours (clarify Q27)*.
- **Decision.** S33.

### The third clarify visit

The clarifier's third visit, at `a2f01683e2`, found Q1 to Q27 answered and seven questions open, Q28 to Q34 below by its finding ids. Two are Medium, and Q28 bears on security, a namespace-boxed reach; a clarify word carries that in its text and severity. Three of the seven, Q28, Q31 and Q32, are defects in this record's answers to Q19, Q21 and Q20. Each of those answers says so where it stands, and the new answer corrects it.

### Q28 — `walk-scope-set-depends-on-traversal-order` (Medium; bears on security: a namespace-boxed reach)

- **Ruling.**
  - **The scope is the tree's.** It holds every path that qualifies by its own path, and is a directory or a symlink the walk follows. A path qualifies when it is reached from the toplevel through no symlink and no `.git` entry, and it is tracked, holds a tracked path, or is not ignored by its own repository. The tree and the arm's answers define the scope, not the walk's route, so a directory reached both by its own path and through a symlink is in it whichever route the walk took first.
  - **Refused at close.** A path of the scope refuses when it is now a symlink where it was a directory, or a symlink the walk would not follow where it was one the walk followed. It also refuses when it no longer qualifies by its own path, even where a symlink still leads the walk to it. So the reported sequence refuses, naming `src/include`. Its first half alone refuses too, which a later span could otherwise finish.
  - **What only a symlink led to.** A directory the arm's walk entered only through a symlink is item 5's once no followed symlink leads there: it is then reached only by its own path, which Git ignores or which lies beneath a `.git` entry. The symlink itself is held: re-pointed out of the class, made to name nothing, or ignored, it refuses. Beyond the scope, a directory or followed symlink, in a directory the close's walk enters too, refuses when it now names a directory the walk would not follow.
  - **Found besides, and closed.** Git's discovery from a followed symlink's target walks up through the target's ancestors (Measured, item 21). A repository planted at an ancestor the walk did not enter, beneath `objects/` or in an ignored directory, took direction there. The walk now tests every such ancestor for a `.git` entry and the bare shape, and a repository found there is in scope.
- **Encoded in.**
  - `git-direction-class`: the walk paragraphs, item 5, and the scenarios marked `(clarify Q28)`;
  - `git-direction-close-check`: the arm's record of the walk, the close's refusals and their order, and *The walk's scope before what the walk adds (clarify Q28)*;
  - `git-direction-box`: the agreement requirement, and its scenario marked `(clarify Q28)`;
  - `git-direction-measurement`: the corpus, discovery's way up among the behaviours, the census's class 3, the sweep's mutations, and the tests that fail on round 19's code.
- **Decision.** S34, amending S28.
- **Corrected on the fifth visit (Q36).** "A path of the scope refuses when it no longer qualifies" holds while the path stands. Removed in one span and made again, ignored, in a later one, it is new to that later span. Q36 says why that split, unlike this one, reaches nothing one span cannot (S40).

### Q29 — `arm-git-check-for-repositories-without-a-reachable-toplevel` (Medium)

- **Ruling.**
  - **Entered and held.** A repository in scope is entered when Git's discovery reaches it from a directory the walk enters or an ancestor it tests. Every other is held, since no `.git` entry the walk finds names it: a module git directory, deinit'ed or not yet initialized, and the administration directory of a sibling linked worktree or of a deleted one.
  - **Which the arm asks.** Only entered repositories, from the directory that holds the entry. Every destination Git reports for one is recorded, wherever it lies, and none is exempt: the arm asks no question whose answer is a sibling's own direction.
  - **Held repositories** are walked and recorded by Brokkr's own resolution, each with its own budget. A path that resolves inside a worktree outside the operated toplevel, a sibling's, is item 5's. No directory the walk enters leads Git to a held repository. Git takes direction from one only once an entry in a walked directory names it, which refuses, or from a sibling, which item 5 names.
  - **`not a git repository`** joins the failures the arm tolerates, for an entered repository whose `.git` entry names nothing Git can use: the operator's Git takes no direction there either.
  - **Found besides.** `git gc` prunes a stale administration directory once `gc.worktreePruneExpire` has passed (Measured, item 26), and the close refused that removal. Removing an administration directory that `git worktree prune` removes is now ordinary work.
- **Encoded in.**
  - `git-direction-class`: entered and held repositories in the scope requirement, item 5, *A held repository (clarify Q29)*, and the sibling scenario;
  - `git-direction-close-check`: the arm's check and its failures, the ordinary-work allowance, and the scenarios marked `(clarify Q29)`;
  - `git-direction-measurement`: the corpus, the behaviours, and the ordinary operations.
- **Decision.** S35, amending S25.
- **Generalized on the fifth visit (Q39).** `not a git repository` is one tolerated failure among all of them. The set is not closed, and the arm reads no Git text (S43).
- **Corrected on the sixth visit (Q41).** "Git takes direction from one only once an entry in a walked directory names it, ... or from a sibling" missed a third way: discovery from a linked worktree the operator keeps inside the checkout, in an ignored directory, whose administration directory this answer held. Such a worktree is now entered, since the walk enters its worktree, and a stale one's path there is recorded as absent (S45).

### Q30 — `engine-environment-git-config-variables-inconsistent` (Low)

- **Ruling.** The engine's environment is named variable by variable, and includes the command scope it carries.
  - **What the arm keeps:** exactly `HOME`, `XDG_CONFIG_HOME`, `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM` and `GIT_CONFIG_NOSYSTEM`; `GIT_CONFIG_COUNT`, with each `GIT_CONFIG_KEY_<n>` and `GIT_CONFIG_VALUE_<n>` below that count; `GIT_CONFIG_PARAMETERS`; and every variable not named `GIT_*`. That is `HostGlobal`'s set plus the command scope, which `HostGlobal` drops. S25 said otherwise, and is corrected.
  - **What is in the class:** every file a command-scope include names is configuration Git reads under the engine's environment. It is in the class wherever it lies, and the must-record rule holds for it. The command scope's own values are environment (item 4). Git refuses a relative include there (Measured, item 20).
  - **What is outside:** a command scope the engine's environment does not carry, such as the operator's own `git -c`, is item 4, as another environment is (Q17).
- **Encoded in.** `git-direction-class`: the configuration paragraph and item 4. `git-direction-close-check`: the arm's record, its check, its budget, and the two scenarios marked `(clarify Q30)`. `git-direction-measurement`: the corpus and the behaviours.
- **Decision.** S36, amending S19 and S25.
- **Completed on the fifth visit (Q37).** The files the command scope includes are compared once, after the global scope's, those of the `GIT_CONFIG_COUNT` pairs before those of `GIT_CONFIG_PARAMETERS` (S41).

### Q31 — `census-class-2-scenario-cannot-fail-as-stated` (Low; corrects Q21's answer)

- **Ruling.** The scenario relied on the wrong check, and is replaced by three.
  - A name a newer Git writes during a census command fails the census through its close, which must be clean. Before the change lands, the data list is amended with its reason, or the name is shown to be direction and stays recorded, its cost named.
  - Class 2's failure fires on the walker's own omission: a subtree of a git directory that it skips, though the data list does not name it. A mutation that makes the walk skip `info/` fails it.
  - A name present before arm is recorded and held as direction, so a change to it refuses. The census does not judge it, and keeps no closed list of Git's layout names. The class already treats every name off the data list as direction, and the census's close and the ordinary-work tests measure over-refusal.
- **Encoded in.** `git-direction-measurement`: the census, and the scenarios marked `(clarify Q31)`.
- **Decision.** S24, amended.

### Q32 — `indeterminate-span-claim-restoration-unstated` (Low; corrects Q20's answer; bears on security under the container boundary)

- **Ruling.**
  - **What the release restores:** no claim for that span. The span's close still runs, and refuses what it finds then. The class claims again from the next span's arm, which records the checkout as it then finds it. So a change a surviving process makes after the close is never refused.
  - **What the guide says:** it names this limit. It tells the operator, before `brokkr runs operator release`, to end every process the unresolved cleanup names, and to check the direction this class records or re-provision the worktree.
  - **No re-check on resume:** the manifest is not journaled, and keeping it across the park is the engine state S28 refused.
- **Encoded in.** `git-direction-class`: the premise paragraph, the guide's limits, and *An attempt whose end cannot be proven (clarify Q20, Q32)*. `git-direction-measurement`: the premise's limit.
- **Decision.** S37, amending S29.

### Q33 — `walk-over-refusal-costs-unnamed` (Low)

- **Ruling.** Both costs change, and the rest are named.
  - **(b), corrected.** S14's reason was wrong. The superproject's listings name nothing beneath a submodule, so the walk entered every submodule's build tree, and refused a repository a build made there (Measured, item 24). Each repository now answers for its own worktree: the arm and the close ask the two data questions of each entered repository whose worktree lies beneath the toplevel. The 48 questions of 24 submodules took 0.11 seconds (item 28).
  - **(a), narrowed and named.** In a directory the walk enters by its own path, a symlink is followed only where it qualifies by its own path, as a directory is entered, so an ignored `latest` is not followed. A visible symlink into an ignored build tree still makes the walk enter that tree, so a repository a build clones there refuses. The guide names this cost and its remedy, ignoring the link.
  - **Named besides:**
    - a directory Git names ignored at close because only ignored entries remain in it (item 22);
    - a directory only the operator's global or configured excludes ignore, which the pinned invocation does not read.

    The ignored listing is asked without `--no-empty-directory`, so a build that fills an empty ignored directory does not refuse it as having stopped qualifying.
- **Encoded in.** `git-direction-class`: the walk paragraphs, the guide's costs, and the scenarios marked `(clarify Q33)`. `git-direction-close-check`: the two questions per repository, and *Each submodule answers for its own worktree (clarify Q33)*. `git-direction-measurement`: the corpus, the behaviours and the ordinary operations.
- **Decision.** S38, amending S14, S18 and S28.
- **Completed on the fifth visit (Q40).** "Its own worktree" now means the region its `.git` entry holds. A repository answers for that region only where its worktree is the entry's directory; elsewhere nothing there is taken as ignored (S44).

### Q34 — `sweep-creates-in-item-5-directories` (Low)

- **Ruling.** The exclusion is narrowed so both rules hold. The sweep creates nothing the class leaves out, except a marker the same mutation brings into the class. That is a marker at the target of a symlink the mutation creates, re-points or takes out of the walk in a walked directory, or on discovery's way up from that target, where the oracle asks through that symlink.
- **Encoded in.** `git-direction-measurement`: the sweep's exclusion, and *A marker the mutation brings into the class (clarify Q34)*.
- **Decision.** S24, amended.

### The fourth clarify visit

The clarifier's fourth visit, at `681301ac8e`, found Q1 to Q34 answered and six questions open, Q35 to Q40 below by its finding ids. Two are Medium, and each bears on security as a namespace-boxed reach; a clarify word carries that in its text and severity. Q36 and Q37 are defects in this record's answers to Q19 and Q28, and to Q22 and Q30. Each of those answers says so where it stands.

### Q35 — `new-in-tree-linked-worktree-direction-unruled` (Medium; bears on security: a namespace-boxed reach)

- **Ruling.** The allowance narrows.
  - **Inside the checkout, refused.** A linked worktree a seat adds inside the operated toplevel, or inside a git or common directory in scope, is a repository that came into scope, and the close refuses it. That holds whether Git ignores the directory that holds it or not. The close names its new administration directory, which step 3 reaches before any Git runs.
  - **Outside, allowed as before.** The allowance keeps only a new administration directory whose worktree lies outside them, the sibling case of item 5. It holds nothing but data, its `commondir` and its `gitdir`. Its `commondir` resolves to the operated repository's common directory, and its `gitdir` names a gitfile that resolves back to it.
- **Why not hold the new worktree's own direction at close.** Its gitfile, its relative hooks directory and its worktree are direction no arm recorded. The close could only resolve and walk them afresh, take their content as the seat left it, and ask Git about a repository the arm never checked. The allowance that admitted it was the first draft's own addition: at `d089a694b3` the close refused one in a walked directory, naming its gitfile.
- **Why ignored directories too.** `git worktree list` names every linked worktree, wherever it lies, and an operator enters one to read the work done there. So item 5's reason for an ignored directory, that the operator's Git neither lists nor enters it, does not hold for a linked worktree (Measured, item 29).
- **The box.** It pins the tree as the call that builds it finds it, by the one resolver.
  - **A later call's box** in the same span pins a repository an earlier call made, as it pins any repository in scope. That includes the new worktree's gitfile, and its administration directory's leaves. The close refuses or allows the repository on its own rules, and pinning more weakens no refusal.
  - **The agreement** the box is held to is with a manifest armed over the tree the box is built from, not with the span's arm, which predates the earlier call.
  - **Its cost:** a later call cannot remove what the box pins, so a seat cannot undo, within the span, a worktree it added inside the checkout.
- **Cost.** A seat that adds a linked worktree inside the checkout parks the run, in an ignored directory too, which closed clean at `d089a694b3`. No harness this realm runs adds one: the claude adapter refuses its worktree selectors. The guide names the cost: a linked worktree belongs outside the checkout, where a boxed seat cannot make one.
- **Encoded in.**
  - `git-direction-class`: *A linked worktree a seat adds inside the checkout (clarify Q35)*, and the guide's costs;
  - `git-direction-close-check`: the ordinary-work allowance, and *A worktree added inside the checkout (clarify Q35)*;
  - `git-direction-box`: the pin requirement, the agreement requirement, and *A repository an earlier call made (clarify Q35)*;
  - `git-direction-measurement`: the ordinary operations, and the new members' tests.
- **Decision.** S39.
- **Completed on the sixth visit (Q41).** One the operator already keeps inside the checkout, in an ignored directory too, is entered: its worktree is walked, the path to its gitfile recorded, and its gitfile pinned (S45).

### Q36 — `scope-path-deleted-then-recreated-ignored-across-spans` (Medium; bears on security: a namespace-boxed reach; corrects Q19's and Q28's answers)

- **Ruling.** The route is named in item 5, and the claim it falsified is corrected.
  - **The claim, corrected.** A directory of a span's scope cannot stand at that span's close outside the scope without the close refusing it. Removed, or replaced by a file, it leaves no place for discovery to start, and refuses nothing on that account. A directory made later at its path is new to the span that makes it, since the class holds no path across spans.
  - **Item 5's first case** now names a directory absent at its span's arm, whatever an earlier span's scope held.
- **Why S34's split argument does not defeat this.** That argument weighs a rule against a split of the work across spans that reaches what one span cannot.
  - This split reaches what one span already reaches unrefused: a new directory Git ignores, holding what a seat made, at a path an operator may change into. One span makes a new ignored `src/gen/` beside the operator's own files, and plants a repository there (Measured, item 30).
  - S34 refuses a different change: a directory that stands at both ends of one span, with whatever the operator keeps in it, and leaves the scope. That change hides the operator's own directory in place, and one span's comparison sees it.
- **Why not hold the path.**
  - **(a), the clarifier's first option:** refuse a scope path now absent or retyped that a pattern now ignores. A seat splits that rule too: it deletes in one span, while no pattern ignores the path, and ignores and re-creates in the next, whose arm finds no `src`. The rule costs a Git question about absent paths, and refuses the deletion of a force-added ignored directory, for no closure.
  - **Across spans:** remembering a removed path is engine state no journal holds (S28, refused (a)). HEAD's tree is no substitute, since it loses the path once a seat commits the deletion.
  - **Ignored trees:** walking them is refused for its cost (S22, S28).
- **What the split leaves for the operator.** The deletion of tracked paths shows in the span's delta, which the gates and the operator read. The guide names the limit with item 5's: Git run inside a directory Git ignores takes direction from what a seat or a build left there, whatever the directory's name or history.
- **Encoded in.**
  - `git-direction-class`: the scope paragraph, item 5 and its reasons, the guide's limits, and *A directory deleted in one span and made again, ignored, in the next (clarify Q36)*;
  - `git-direction-measurement`: the sweep's mutation across two spans, and the test of the limit item 5 names.
- **Decision.** S40, amending S28 and S34.

### Q37 — `close-order-places-config-scopes-ambiguously` (Low; corrects Q22's and Q30's answers)

- **Ruling.** Each scope's files have one place in the order.
  - **Step 1, per repository:** the files of its own scopes, local and then worktree, in the order Git reads them, each include at the point Git reads it.
  - **Step 2, once, after every repository:** the scopes every repository shares, in Git's reading order (Measured, item 31), each file with its includes:
    - the system file, or the location `GIT_CONFIG_SYSTEM` names;
    - the global locations, `$XDG_CONFIG_HOME/git/config` before `$HOME/.gitconfig`, or the one file `GIT_CONFIG_GLOBAL` names;
    - the files the command scope includes, those of the `GIT_CONFIG_COUNT` pairs before those of `GIT_CONFIG_PARAMETERS`.
  - **Hooks directories:** a hooks directory that a shared scope names is a route of each repository, compared in step 1.
  - **First place wins:** an object two routes reach is still compared where the order first reaches it, so a global file that `.git/config` includes is compared in step 1.
  - **Reordered:** the first visit put the global scope before the system file. Step 2 now follows Git's reading order, the rule step 1 already used.
- **Encoded in.** `git-direction-close-check`: the close's order, and *A repository's own configuration before the shared scopes (clarify Q37)*.
- **Decision.** S41, amending S23 and S36.

### Q38 — `relocated-system-config-location-unruled` (Low)

- **Ruling.** Where the engine's environment sets `GIT_CONFIG_SYSTEM` and not `GIT_CONFIG_NOSYSTEM`, the location it names is recorded, present or absent, as the global locations are, with every file it includes. Item 4 keeps only the installation's own system location where no file is there, since its reason, write access to Git's prefix, holds for that location alone (Measured, item 32).
- **No new question at arm.** Brokkr takes the location from the variable verbatim, as Git does, so there is no model of Git to check. The behaviour test asserts on every CI host that Git reads a file created there.
- **Encoded in.**
  - `git-direction-class`: the configuration paragraph, item 4, *A system location the environment moves (clarify Q38)*, and *A system location with no file (clarify Q1)*, narrowed;
  - `git-direction-close-check`: the arm's record, the budget, and *A system location created after arm (clarify Q38)*;
  - `git-direction-measurement`: the corpus, the behaviours, the census's class 1 and the sweep.
- **Decision.** S42, amending S19.
- **Amended on the sixth visit (Q42, Q43).** The location is recorded whatever `GIT_CONFIG_NOSYSTEM` holds, since Git reads that variable as a boolean (S47). "Verbatim, as Git does" was wrong for a value with a `..` component, which Git normalizes lexically before reading it; such a value now refuses the arm (S46).

### Q39 — `arm-tolerated-git-failures-set-undefined` (Low)

- **Ruling.** The set is not closed, and nothing is decided by Git's text.
  - **A typed outcome.** Every Git question of this class ends in one of four outcomes, at arm, at close and in the box's build:
    - answered;
    - failed, with its exit status or signal, and Git's first diagnostic line kept as display text for the evidence;
    - the deadline reached;
    - not started, where the process could not be spawned, which refuses as the deadline does.
  - **At arm, for an entered repository's routes, and for the global question:** every failure is tolerated. The arm records what the question covers by Brokkr's own resolution, its evidence names the repository, the question, the status and the line, and it succeeds. The failures named before are examples: ownership, `safe.bareRepository`, malformed configuration, an unknown extension, `not a git repository`, and a question an older Git lacks. So is `invalid gitfile format` (Measured, item 33).
  - **Why every failure is safe.** The close's guarantee rests on the manifest's own resolution, which records the repository whatever Git answered. Git's answer measures that resolution, so a failure costs the measurement for that one repository, and the evidence names it. Where the operator's Git fails the same way, it takes no direction there: Git does not go on up past a gitfile it cannot read (item 33).
  - **The two data questions:** a failure of the operated repository's refuses, typed. A failure of a nested repository's leaves nothing in its region taken as ignored (S44), and the walk enters more, never less (item 34).
  - **The deadline** refuses, as before.
- **Encoded in.** `git-direction-close-check`: the deadline requirement's outcomes, the two questions' failures, the arm's failures, *An invalid gitfile (clarify Q39)*, and *A nested repository Git cannot list (clarify Q39)*, at arm and at close.
- **Decision.** S43, amending S25 and S35.

### Q40 — `nested-worktree-owner-undefined-under-core-worktree` (Low)

- **Ruling.** A repository answers for the region its `.git` entry holds, not for the worktree its configuration names.
  - **Regions.** A directory the walk reaches by its own path belongs to the nearest `.git` entry at or above it, up to the next entry beneath. The operated repository's own entry counts.
  - **Who answers.** The repository that entry resolves to answers for its region only where its worktree is the directory holding the entry. Every submodule's is (`core.worktree = ../../../lib` names `lib`), and so is the operated repository's, under the engine's pinned invocation.
  - **Elsewhere,** where its configuration's `core.worktree` names another directory, nothing in the region is taken as ignored. The repository is asked no data question, and the evidence names it.
  - **Where worktrees overlap,** the nearest entry decides, and a repository whose worktree lies elsewhere takes no directory out of the walk. Its `core.worktree` route stays recorded, as every route does.
- **Why the nearest entry.** Git's discovery from a directory stops at the nearest entry, so that entry's repository is the one Git uses there. Its answers describe the region only when its worktree is that region (Measured, item 35).
- **Encoded in.** `git-direction-class`: the walk paragraph, the guide's costs, and *A nested repository whose worktree is elsewhere (clarify Q40)*. `git-direction-close-check`: the two questions' requirement. `git-direction-measurement`: the corpus and the behaviours.
- **Decision.** S44, amending S38.
- **Completed on the sixth visit (Q44).** "The nearest entry" is the nearest one Git's discovery opens. A nested repository answers for its region only where the arm's question for its git directory showed Git opening its entry there (S48).

### The fifth clarify visit

The clarifier's fifth visit, at `0f7b0be358`, found Q1 to Q40 answered and four questions open, Q41 to Q44 below by its finding ids. One is Medium, and bears on security as a namespace-boxed reach in an operator layout; a clarify word carries that in its text and severity. The three Low ones are defects in this record's answers: Q42 and Q43 in its answers to Q1 and Q38, and Q44 in its answers to Q14 and Q40. Each of those answers says so where it stands.

### Q41 — `in-tree-ignored-linked-worktree-unheld` (Medium; bears on security: a namespace-boxed reach in an operator layout)

- **Ruling.** A linked worktree the operator keeps inside the checkout is entered, wherever it lies there, an ignored directory included.
  - **Which.** The worktree of every linked-worktree administration directory in scope whose `gitdir` names a gitfile inside the checkout, that is, inside the operated toplevel or inside a git or common directory in scope.
  - **Walked.** The walk enters that worktree as it enters the operated toplevel, whether the directories that hold it qualify or not. It is a region of its own, which the linked worktree answers for where S44 and S48 let it.
  - **Recorded.** The path its `gitdir` names is a route, from where it enters the checkout down to the gitfile: each directory by identity, each symlink by its link, and the gitfile by its bytes, with the gitfile's own route on to the administration directory. So re-pointing the gitfile, replacing a directory on that path, or removing the worktree is refused, naming the canonical path changed.
  - **Asked.** It is an entered repository. The arm asks Git about it from its worktree, and records every destination Git reports, a hooks directory a relative `core.hooksPath` names inside it among them.
  - **Pinned.** The box pins its gitfile and that gitfile's parent chain, as it pins every gitfile the manifest records.
  - **A stale one.** Where the path its `gitdir` names does not exist, the administration directory is held, and that path is recorded as absent, at its canonical form. Creating it brings the stale worktree back into `git worktree list` (Measured, item 37), and is refused, naming the first component created.
- **Why not item 5.** Item 5's reason for an ignored directory is that the operator's Git neither lists nor enters it. `git worktree list` names a linked worktree wherever it lies, and the operator enters it to work, as Q35 already ruled for one a seat adds. A namespace-boxed seat writes inside the checkout, so leaving such a worktree out is a namespace-boxed reach in an operator layout (Measured, item 36).
- **The claim it corrects.** Q29's answer said Git takes direction from a held repository only in two ways. It missed discovery from a linked worktree inside the checkout whose administration directory the arm held. Restated: Git takes direction from a held repository only through a `.git` entry that names it, and that entry is one of three:
  - an entry in a directory the walk enters, which the close refuses as an addition;
  - the gitfile at the path a stale administration directory names inside the checkout, whose absent record refuses its creation;
  - an entry in a directory item 5 names: a sibling worktree, or a directory Git ignores that `git worktree list` does not name.
- **Encoded in.**
  - `git-direction-class`: the scope requirement's entered and held repositories and its walk, item 5 and its reasons, the guide's costs, *A linked worktree the operator keeps in an ignored directory (clarify Q41)* and *A stale linked worktree inside the checkout (clarify Q41)*;
  - `git-direction-close-check`: the arm's record, the close's order, the held repository's record, the budgets, and the scenarios marked `(clarify Q41)`;
  - `git-direction-box`: the agreement requirement, and *A linked worktree the operator keeps in an ignored directory (clarify Q41)*;
  - `git-direction-measurement`: the corpus, the behaviours, the sweep, the ordinary operations, and the tests that fail on round 19's code.
- **Decision.** S45, amending S22, S35 and S39.

### Q42 — `relative-config-location-variables-unruled` (Low)

- **Ruling.** Each location variable the engine's environment sets is absolute, with no `.` or `..` component, or the arm refuses.
  - **The rule.** Each of `HOME`, `XDG_CONFIG_HOME`, `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_SYSTEM` that the engine's environment sets to a non-empty value must begin with `/`, and hold no component that is `.` or `..`. Otherwise the arm refuses before it asks Git anything, typed, naming the variable and its value.
  - **Empty values** name what Git names: an empty `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM` names no location for its scope, an empty `XDG_CONFIG_HOME` is unset, and an empty `HOME` gives `/.config/git/config` and `/.gitconfig` (Measured, item 38).
- **Why.** A relative value names a file in whichever directory Git reads it from, and a `.` or `..` component parts Git's reading from Git's own report (item 38). S46 gives the detail and the options refused.
- **Encoded in.** `git-direction-class`: the configuration paragraphs, item 4, and the guide's costs. `git-direction-close-check`: the arm's record, *A relative location (clarify Q42)*, *A location with a `..` component (clarify Q42)* and *Empty location variables (clarify Q42)*. `git-direction-measurement`: the behaviours, and the tests of the refusal.
- **Decision.** S46, amending S19 and S42.

### Q43 — `nosystem-value-read-as-presence` (Low)

- **Ruling.** The location `GIT_CONFIG_SYSTEM` names is recorded, present or absent, wherever the engine's environment sets it to a non-empty value, whatever `GIT_CONFIG_NOSYSTEM` holds. Brokkr does not read `GIT_CONFIG_NOSYSTEM` to decide what to record.
- **Why not read it as Git does.** Git reads it as a boolean, with Git's integer syntax besides (Measured, item 39):
  - `0`, `00`, `false`, `no`, `off` and an empty value read the system scope;
  - `1`, `2`, `-1`, `0x1`, `010`, `1k`, ` 1`, and `true`, `yes` or `on` in any case, skip it;
  - a value Git cannot read, such as `maybe` or `1 `, fails every command.

  Reading it so would port Git's boolean and integer parser, a model of Git (S1). Recording the location whatever the variable holds records more than Git reads where Git skips it, which refuses no less: the manifest may record more than Git reports.
- **The installation's own system file** stays recorded where Git reports reading it, so Git's own reading of the variable decides it, with no model.
- **Encoded in.** `git-direction-class`: the configuration paragraph, the guide's costs, *A system location the environment moves (clarify Q38)*, corrected, and *A false `GIT_CONFIG_NOSYSTEM` (clarify Q43)*. `git-direction-close-check`: the arm's record, and *A system location created after arm (clarify Q38)*, extended. `git-direction-measurement`: the corpus, the behaviours, and the tests that fail on round 19's code.
- **Decision.** S47, amending S42.

### Q44 — `region-boundary-for-entries-git-does-not-open` (Low)

- **Ruling.** A nested repository answers for its region only where Git's discovery opened its entry there at arm.
  - **The condition, beside S44's.** The arm's question for its git directory and worktree, asked by discovery from the directory holding the entry, answered the git directory that entry resolves to, the same directory by device and inode, with that directory as its toplevel.
  - **Otherwise** nothing in its region is taken as ignored, and it is asked no data question. That covers an entry the host's Git does not open, such as `.GIT` on a case-sensitive volume or a name HFS+ folds on any other volume. It covers too every failure of that question short of the deadline. Under the container trust, for one, the pinned invocation names the worktree in `safe.directory` (`git_command_for`), so its data questions can answer where the operator's Git refuses the repository's owner. The evidence names it.
  - **Still in scope.** Such a repository is entered, and recorded by Brokkr's own resolution (S43). Only its answers for the region are not taken.
  - **The operated repository** answers for its own region through the engine's pinned invocation, whatever its route question answered.
  - **At close and in the box.** The close asks Git for no route; it takes each repository's standing from the arm, whose records it has found unchanged. The box's build settles it as the arm does, by the same question under the same deadline.
- **Why.** A region's answers say what Git does there only where Git's discovery stops at that region's entry. Where it does not, Git takes the directories there by the enclosing repository's rules, or fails there (Measured, item 40). Taking nothing as ignored walks more, never less, on every volume. So holding a name in scope that Git does not open again refuses only a change no Git takes, as Q14's answer claims.
- **Encoded in.**
  - `git-direction-class`: the scope requirement's entered repositories and regions, the scenarios on case and HFS+, the guide's costs, and *An entry Git does not open answers for no region (clarify Q44)*;
  - `git-direction-close-check`: the two questions' requirement, and the arm's check;
  - `git-direction-box`: the box's own Git questions;
  - `git-direction-measurement`: the corpus, the behaviours, the case scenario, and the test that binds by mutation.
- **Decision.** S48, amending S7, S27 and S44.

### The framing's open items

- **S12 against the commission's list of layouts.** Boxed seats over git-new-workdir and `repo` are not in this round. Their box refusal predates rounds 17 to 19, so no run that worked before parks now. Boxed support is decision 0138's shared-refs question, for the operator. Encoded in `git-direction-box`'s last requirement; decision S12, amended.
- **What a seat's work may still change, and what S6 costs.** A seat's work may change nothing in the class; a change parks the run for the operator (S20). The operator's own mid-span edit of a global configuration file is refused (S19).
- **The instruments and what each cannot show.** Encoded in `git-direction-measurement`'s last requirement; decision S24.

## Round 19's findings and their dispositions

| Finding | Rated | Disposition |
|---|---|---|
| adversarial 1: nested-gitfile-symlink-hop-unbound-and-unwalked | High, hold | Closed: every route component and resolution is recorded, and every git directory in scope is walked wherever it lies (S3, S4). Tested through the pins, `Engine::drive` and the box, in its gitfile and `commondir` forms. |
| adversarial 2, correctness 1: symlinked-volatile-dir-walked-as-plain | Medium | Data is judged by name, a symlink included (S8). git-new-workdir and `repo` commits with at least 600 loose objects and a pack over 1 MiB close clean. |
| adversarial 3, correctness 3: nested-git-symlink-ro-bind-binds-the-target | Medium | The box binds no symlink and claims no such pin (S10). The ineffective bind and the overclaiming test name go. In the box, the re-point succeeds and the close refuses. |
| correctness 2: private-common-box-refuses-linked-worktree-submodule | Medium | What the box does not show the seat writable is neither bound nor refused (S9). In-box test. |
| correctness 4: no-fsmonitor-assertion-cannot-fail | Low | A marker is checked where Git runs the program: `lib/M`. |
| correctness 5: rules written twice | Low | One resolver, one small-file reader, one I/O error constructor (S14). |
| correctness 6: typed-error-still-flattened | Low | Each walk error is mapped by its variant, with no wildcard (S14). |
| correctness 7: carried items | Low | Fixed, the descent into a submodule's ignored trees included: each repository answers for its own worktree (S14, S38). |
| correctness 8: small items | Info | Fixed (S14). |
| adversarial 4: errno tests match text | Info | Matched by a typed kind (S14). |
| adversarial 5: broken intra-doc link | Info | Fixed (S14). |
| macOS: `/var` against `/private/var` | — | Refusals name canonical paths, and the test expects one (S23). |
| In-box `ENOENT` at `15f516cb3e` | — | In-box tests assert their preconditions, and the evidence records the runner (S15). |
| Exact coverage: 390 items | — | Each is covered, or its code removed. |

## Outside the class, and why

Each is restated as a requirement in `git-direction-class`, and named in decision 0166.

1. **Files a configured command line, or a hook, runs or reads in turn.** Examples: a `core.fsmonitor = tools/fsmon` script, or the `.husky/pre-commit` that husky's hook runs. The command line and the hook are in the class. What a shell command executes is no path Git resolves. An operator who configures it has delegated that work to the work product, as `make` does.
2. **Data Git reads from the worktree, and attribute and ignore rules of every scope:** tracked and untracked files, `.gitignore`, `.gitattributes`, `.mailmap`, `.gitmodules`, and the global and system attributes and excludes files.
   - Attribute and ignore rules select among programs the configuration names, and name none themselves.
   - `.gitmodules` names URLs, paths and names (S27, correcting the first visit's reason). Decision 0139 refuses active content filters on the engine's reads.
3. **What a seat writes into the object and ref stores Git uses, and the history beside them:** replace refs, rewritten existing objects, and `shallow`. A seat writes both stores by committing, and deepening a shallow clone rewrites `shallow` (S26). The class fixes which stores Git uses, not their content.
   - The engine's reads pin `core.useReplaceRefs=false` (decision 0164).
   - The security model already records that a boxed command can rewrite or corrupt the object store of a checkout whose common directory it writes.
   - A private-common lane (decision 0138) mounts the shared store read-only.
   - Verifying that a gate's base objects still hash to their names is a follow-up for the delta reads, not this class (S17).
   - `info/grafts` stays recorded.
4. **The operator's environment:** environment variables, the values of the command scope, the Git installation's own programs and templates, the installation's own system configuration location where no file is there, and configuration Git reads only under an environment other than the engine's, a command scope the engine's environment does not carry among them (S19, S36, S42).
   - Every configuration file Git reads under the engine's environment, a file its command scope includes among them, every global location it probes there, and a system location `GIT_CONFIG_SYSTEM` names, is in the class, wherever it lies, present or absent (S6, S36, S42). A location variable that is relative, or holds a `.` or `..` component, names no single location, and the arm refuses it (S46).
   - Under the namespace box a seat writes none of these values, programs or locations. A file another environment's configuration names in the checkout is one its operator has handed to the seat, and the guide says so.
   - Under the container boundary, which builds no mount namespace (decision 0142), a seat that can write the Git installation can replace Git itself. Decision 0142 leaves that, with every other repository in the container, to the outer container.
   - An unboxed seat is already the operator.
5. **Discovery started from a directory the walk does not enter** (S22, S28, S34, S35, S40, S45):
   - one that does not qualify by its own path, where it did not at its span's arm either, one absent then included, whatever an earlier span held; or one that only a symlink led the arm's walk to, where no followed symlink leads any longer. A linked worktree's worktree inside the checkout is none of these, nor is the path a stale one names there;
   - one beneath a `.git` entry, reached by its own path, other than an ancestor the walk tests;
   - any directory outside the operated toplevel and every git or common directory in scope, however it is reached, sibling linked worktrees among them, with a held repository's paths there.

   The reasons:
   - The operator's plain Git neither lists nor enters an ignored directory from the toplevel. Walking ignored build trees at every arm and close (this repository's own `target/`) is not affordable, and builds create repositories there in ordinary work. A directory that qualified at a span's arm cannot stand at its close outside the scope unrefused, and a visible symlink from a walked directory into an ignored one is followed.
   - A directory removed in one span and made again, ignored, in a later one is new to that later span, as every directory a seat makes and Git ignores is. One span can make a new ignored directory inside a walked one, beside the operator's own files, and plant a repository there (Measured, item 30). So splitting a deletion from a re-creation reaches nothing one span does not, and holding a removed path across spans would need engine state no journal holds. The deletion of tracked paths shows in the span's delta.
   - A linked worktree is no such directory. `git worktree list` names it wherever it lies. So inside the checkout, an ignored directory notwithstanding, one the operator keeps is entered and walked, and one a seat adds is refused (S39, S45).
   - A directory only a symlink led the walk to is reached, once no followed symlink leads there, only by its own path, which Git ignores or which lies beneath a `.git` entry. The symlink itself is held, and an ignored symlink, like an ignored directory, is hidden from the operator's listing.
   - No operator command starts inside a `.git` directory by its own path, and a symlink that leads into one from a walked directory is followed, with the ancestors discovery walks up through. A bare repository in the worktree is walked like any other directory.
   - A directory outside belongs to neither the operated repository nor a repository nested in it. Under the namespace box a seat writes there only through a read-write bind the operator declared. Under the container boundary, a seat that can write there can already rewrite the container user's shell startup files and the programs on its `PATH`.
6. **Which file a configuration condition selects.** Every file any condition names is in the class, whatever it answers. A seat that steers a condition (`onbranch:` follows HEAD) therefore chooses among files the class already holds, and writes no byte of them.
7. **A private-common lane's own store (decision 0138).** Only the box's Git reads it, and promotion reads only its objects and refs, with fsck.

## Not changed

- **The engine's pinned Git invocation and its hardening (decision 0164 ruling 4):**
  - `--git-dir`, `--work-tree` and `GIT_COMMON_DIR`;
  - the scrubbed environment and the `-c` pins;
  - the refusals of `extensions.worktreeConfig` and of a primary `commondir`.
- **Decision 0138's lanes:** private-common lanes, promotion, and what the private store copies.
- **The container boundary (decision 0142):** it builds no mount namespace, and its read-only seats keep the full-tree snapshot.
- **The box's pins of each git directory's own leaves** (decisions 0164 and 0165), and its refusal of a leaf that is a symlink (U8k).
- **Caps and in-progress state:**
  - the cap values: 512 entries and 8 MiB per budget, 1 MiB per file. Budgets are added (S23), and no value changes;
  - the allowed in-progress state (`rebase-merge/git-rebase-todo`, `sequencer/todo`), with the reason decision 0165 gives.
- **Delta-read semantics** beyond what honest reads require.
- **Frozen surfaces:** `contracts/`, `policy/phase-machine.json`, `reference/` and `fixtures/`.
- **Review and gates:** the review severity table, and every gate, ratchet and coverage threshold.
- **The box's refusal of a checkout whose `config` is a symlink (U8k).** A known limit with a follow-up (S12).
- **A reftable repository's `reftable/`** stays recorded, so a ref update there refuses. Reftable is not among the commission's layouts, and treating `reftable/` as ref data is a follow-up.
- **A repository-local `filter.lfs.*`** keeps decision 0139's content-filter refusal on engine reads. The git-lfs layout here configures its filter globally, as `git lfs install` does.
- **Pre-existing macOS failures:** the ones the commission lists as fixed on main after this lane's base.
- **Attempt settlement (decision 0006's addendum, #403):** the class relies on it (S29) and changes nothing in it, its accepted residuals included.
- **Windows** (decision 0063).

## Impact

Indicative; the design names modules and types.

- **`crates/brokkr-hands/src/hands/git` and `git/direction`:**
  - one resolver of routes (S14) and one canonical-path function (S23);
  - the manifest's records, budgets and ordered comparison;
  - the arm's question to Git, asked of entered repositories only, and the two data questions of each repository that answers for a region the walk enters, each under the 120-second deadline (S18, S31, S35, S38);
  - the engine environment as a value the arm takes, its command scope read once into a type (S19, S36);
  - held repositories, recorded by the resolver alone, and the prune allowance for a stale administration directory (S35);
  - the data list, with `sharedindex.*` and the built-in FSMonitor's state (S32);
  - identity by type, a symlink recorded by its link and what it names in its own right (S30);
  - the walk: symlinks it follows, the ancestors it tests, the scope the arm keeps as the tree defines it, and the refusal of a path that leaves it, as `DirectionChanged` naming the path (S28, S34);
  - the ignored listing asked without `--no-empty-directory` (S38);
  - the regions the walk asks each repository about, and the repositories that answer for none (S44);
  - the allowance for a new administration directory, narrowed to a worktree outside the operated toplevel (S39);
  - the worktree of every linked worktree inside the checkout entered as a region, the path to its gitfile recorded, and a stale one's path recorded as absent (S45);
  - the location variables refused where relative or holding a `.` or `..` component, and an empty one read as Git reads it (S46);
  - the `GIT_CONFIG_SYSTEM` location recorded whatever `GIT_CONFIG_NOSYSTEM` holds (S47);
  - each nested repository's standing for its region, from the arm's route question, which the box's build asks too (S48);
  - the system location `GIT_CONFIG_SYSTEM` names, recorded present or absent (S42);
  - every Git question's typed outcome, a closed enum with no Git text matched, and the arm's tolerance of every failure short of the deadline (S43).

  `observe.rs` is 532 code lines and `pins.rs` about 700. A new responsibility gets its own module, with its own type and invariants, never a sliced `impl` (decision 0135).
- **`crates/brokkr-hands/src/hands/namespace/workspace.rs` and `workspace/git_binds.rs`:**
  - the box's pin table and its rule for writable host paths;
  - the hooks rule (S21);
  - `GitArmRefusal::NestedGitOutsideWorktree` removed (S9).

  New in-box tests go in a module of their own, because `workspace/tests.rs` is at 1,748 of 2,000 test code lines.
- **`crates/brokkr-hands/src/hands/snapshot.rs` and `snapshot/git.rs`:** the nested walk's typed error mapping, the names Git's discovery may open as `.git` (S27), and one gitfile parser.
- **The deadline launch (S31):** each Git question leads a process group of its own, which the deadline kills and reaps. In the engine, which tracks seat attempts, the launch is registered with that tracker as the harness probe's is (`process::Launched`), so the tracker neither takes the question for a stray nor reaps it.
- **`crates/brokkr-runtime/src/engine/worktree.rs`, `engine/heads.rs`, `engine/heads/tree.rs`, `engine/gate_head_tests.rs` and the files the coverage list names:**
  - one gitlink parser, shared with the hands;
  - the deadline refusal mapped to its own `TreeEvidence` variant, with no wildcard;
  - the broken intra-doc link fixed;
  - markers at `lib/M`;
  - the new drive tests, the premise's `setsid` test among them (S29).
- **New test modules, split by responsibility:** the corpus builders, the census, the sweep, the reported routes and the ordinary layouts. `git/tests.rs` is at 1,925 of 2,000 test code lines and does not grow past its ceiling.
- **`crates/brokkr-cli`:**
  - the opener inventory and doc truth stay true;
  - the errno tests match a typed kind.
- **`quality/public-api/brokkr-hands.txt`** lists four of `GitPinError`'s nine variants at `09d3069d00` (framing, fact 2). It is regenerated with CI's pinned `cargo-public-api` 0.52.0 wherever a public item changes, or recorded as pending where the seat cannot run it.
- **Docs:**
  - decision 0166, amended;
  - decision 0164 ruling 4 and decision 0165 rulings 2 and 4, amended in place (S33);
  - its row in `docs/decisions/README.md`;
  - the direction paragraph and the box-refusal note of `docs/guides/journal-and-verification.md`, with the costs and limits the class records, the walk's costs (S38) and the operator's steps before releasing an attempt whose cleanup is unresolved (S37) among them;
  - the box claims in `docs/security-model.md`, whose known-open paragraph on the writable common directory names a route decision 0164 now refuses.
- **CI:**
  - The sweep may need a test of its own to fit its 15-minute bound (S24). Otherwise no workflow change is expected.
  - `strace` is already installed on the Linux engine machines by `setup-bubblewrap`, as test tooling, and a missing tracer fails where boundary evidence is required (decision 0065 slice two, U6c5c).
  - git-lfs is on the hosted images.

## Operator rulings

Verbatim. They bind the spec, the build and the review.

- 2026-12-15: "lock down .git: close the class at the boundary, not one file at a time".
- 2026-12-18, the threat model: "A seat without a boundary is already the operator: for it, .git direction findings are defence in depth (Medium at most), and a security hold needs a boxed (namespace/container) reach."
- 2026-12-18: "try to get it through end-to-end".
- 2026-12-18, on commissions: "you should NEVER write specs, the comission is a discussion, intent, that should go through a spec round!!!"

## Decisions

### S1 — The class is Git's resolution, not a list of files

**The problem with lists.** Rounds 17 to 19 named files and layouts, and each review found the next. Each list was correct for its layouts and silent on the next one.

**The decision.** The class is stated in terms of what Git resolves:

- **direction:** six things;
- **routes:** entries, path components, and the files that name the next step;
- **repositories in scope.**

Every rule below then applies to a route no one has reported. The measurement tests the statement against Git, not against a list.

**Refused:** extending round 19's list with the newly reported shapes (a symlinked `mods`, a symlinked `objects`). That is the one-file-at-a-time closing the operator ruled out on 2026-12-15.

### S2 — Pinned by the box where a mount can pin, refused by the close check everywhere else

**What "kept from changing" means.**

- Where a mount can pin a route, the box pins it, and the change is impossible.
- Where no mount can (a symlink's re-point, an entry the seat creates), the close check refuses the change at the span's close, before any engine read, naming the canonical path for the operator to delete before running Git.

**Why a refused change is not a reach.** This is decision 0165's model. Both round-19 members applied it when they rated a box gap the close check holds as Medium, not a hold. Under the 2026-12-18 ruling a hold needs a reach, and a change the close check refuses is not one.

**The consequence.** The class is closed by the close check at both boundaries. The box is the first line, and claims exactly what its mounts deliver.

**Amended on the second visit (Q3, Q10).** "Where a mount can pin a route" now reads "where the box's pin table names an object". The box pins each repository's own direction objects: its git or common directory and their leaves, its default hooks directory where that is a real directory, its gitfile, and their parent chains (S9). The close check holds every other route element, configuration-named worktree content included (S20). A change the close refuses is still not a reach, so leaving those objects to the close weakens no refusal.

**Refused, (a): refuse at box build any route that crosses a symlink the seat could write** (the third option of adversarial finding 1).

- git-new-workdir and `repo` place their route symlinks inside `.git`, which the box leaves writable so Git's lock-and-rename protocol works.
- So the rule would park the binding layouts, or need an exception that is itself a list.
- Once the close check records the symlink, refusing it adds no closure.

**Refused, (b): pin a symlink with the new mount API** (`open_tree` with `AT_SYMLINK_NOFOLLOW`, then `move_mount` without `MOVE_MOUNT_T_SYMLINKS`).

- Bubblewrap's argv cannot express it.
- A second mount mechanism beside bubblewrap, for one kind of entry, is a seam no contract needs (decision 0071 ruling 2).
- The close check already holds the re-point.

### S3 — Record the route and its resolution, both

Adversarial finding 1 named both halves.

- **The resolution** is the canonical object a route reaches, by identity. It makes the check complete for any re-pointing, however many symlinks it crosses.
- **The components** are each symlink's link and each directory's identity. They let the refusal name the link the seat moved, which is what the operator deletes.

Recording the resolution alone would refuse the reported layout naming `lib/.git`, whose bytes are unchanged, and send the operator to the wrong file.

### S4 — Every git directory in scope is walked wherever it lies

**The gap.** Round 19 did not walk a resolved directory beneath a pinned root, assuming the root's walk covered it. The root's walk skips data subtrees, and that is where the seat put its copy.

**The rule.** Every git directory in scope is walked under its own budget, unless the same canonical directory was already walked as a git directory.

### S5 — The arm asks Git about routes; the close asks only for data, after comparing

**Why Brokkr resolves routes itself.** The close can then re-resolve without running Git over files a seat may have written:

- a seat-made FIFO at an include path would block Git's open;
- Git would read a seat-written configuration.

**Why the arm still asks Git.** A resolver is a model of Git, and rounds 18 and 19 failed on model errors. At arm, before any seat runs in the span, Git is asked, in every repository in scope, for every destination it takes. A destination the manifest does not record refuses the arm. That makes the measurement part of every run, on the operator's actual layout, not only on the test corpus.

**Cost:** a bounded number of Git invocations per repository at arm. At close, two data questions of the operated repository, after the comparison (S18).

**Amended on the second visit (Q2).** The first visit said the close asks Git nothing. But the close has always asked the pinned Git for the index's gitlinks and the ignored directories (`observe_worktree_git`), and asked before comparing. It still asks those two data questions, because ordinary work changes their answers. It now asks only after every recorded route compared clean, and every Git question, at arm and at close, has a deadline (S18). It asks Git about no route.

**Amended on the fourth visit (Q29, Q33).** The arm asks Git only about entered repositories, and holds the rest (S35). The close's two data questions are asked of each repository whose worktree the walk enters, not of the operated one alone (S38).

**Refused: asking Git about routes at close as well.** It would read files the seat could write, a FIFO could stall it, and a change to the content Git would answer from is already refused by its digest.

**Amended on the fifth visit (Q40).** "Each repository whose worktree the walk enters" now reads: each repository that answers for a region the walk enters, which it does only where its worktree is the directory holding its `.git` entry (S44).

### S6 — Configuration from every scope, wherever it lies

**The difference between the two Gits.** The engine's own reads stay isolated from global and system configuration (decision 0164). The operator's plain Git is not isolated.

**How the arm observes.** It uses the configuration scopes the engine's own environment presents, as `git_identity_for` already reads the host's identity, and none of that configuration reaches an engine read. It records every configuration file Git reads for a repository in scope, and every path one names, wherever the file or path lies.

**Why wherever it lies.** A first draft recorded only files a namespace-boxed seat could write: those in the worktree, in the git directories, or under read-write binds. That spared operators a refusal when they edit their own `~/.gitconfig` mid-span. It was wrong for the container boundary, which builds no mount namespace (decision 0142): there a seat shares the container user's files, so a `core.fsmonitor` it wrote into that user's global configuration would be a boxed reach the class missed.

**The cost.** An operator who edits their own global configuration during a span sees a refusal naming the file. That is the cost this change accepts.

**Measured:** items 3 to 5 above, and 9 and 10.

**Amended on the second visit (Q1, Q17).** The arm also records every location of the global scope that holds no file, since Git probes each and a seat that creates one directs the next plain Git. "The engine's own environment" is now a defined value, and the only environment the class covers. The system location where no file is there is item 4 (S19).

### S7 — The repositories in scope gain the embedded bare repository and any ASCII case of `.git`

**Embedded bare repositories.** Measured, item 6. Git added `safe.bareRepository` for exactly this route. A directory is in scope when it holds a `HEAD` Git would read as one (a symbolic ref or symlink into `refs/`, or an object id), with either `objects` and `refs` or `commondir` beside it. That is Git's own test, widened so that it accepts any type for `objects`, `refs` and `commondir`. A near miss therefore refuses, never passes, and a source directory that merely holds files with those names is not taken for a repository.

**Case.** macOS's default volume is case-insensitive, so Git's discovery opens `.GIT` as `.git`. On a case-sensitive volume, holding it in scope refuses only a change Git would never take.

**Completed on the sixth visit (Q44).** That claim held only while the entry bounded no region. Where Git's discovery does not open `.GIT`, the repository it resolves to now answers for no region, so holding it in scope again refuses only more, and shrinks no walk (S48).

### S8 — Data is judged by its name, a symlink included

**The rule.** An entry whose name is on the data list is data whatever its type. A symlinked data name is recorded by its link, plus its directory's identity for a directory target. Its target is not walked.

**What it closes.** This closes adversarial finding 2 and correctness finding 1 without walking a git-new-workdir or `repo` object store.

**Why only the link, for a file.** Git rewrites the target of a symlinked `packed-refs` by lock and rename, never the link. Recording the target's identity would refuse an ordinary `git pack-refs`.

**`rr-cache/` joins the list.** It holds recorded merge resolutions. It names no configuration, program, hooks directory, object directory or repository, and rerere writes it on ordinary conflicted merges and `git gc`.

**`objects/info/alternates` leaves it.** It names an object directory. It is recorded, with each directory it names, while the objects stay data.

**Amended on the third visit (Q23).** "The target's identity" above meant its inode. S30 defines identity by type: a regular file by its digest and executable bit, never its inode. A symlinked data name is still recorded by its link, and a directory target by its device and inode.

### S9 — The box treats what it shows writable, and leaves alone what it does not

**The rule, as amended on the second visit (Q10).**

- An object of the box's pin table at a host path the box shows the seat writable is pinned. The table holds a repository's git or common directory and its leaves, its default hooks directory where that is a real directory, a gitfile, and their parent chains.
- The writable host paths are the worktree's mount, the common directory's mount where the box makes one, and every declared bind of mode `rw`. An overlay writes to its upper layer, not the host, so it is not one.
- An object the box does not mount, mounts read-only, or shadows with a private store is neither bound nor refused. The seat cannot change it, and the close check records it anyway.
- Every other route component is held by the close check alone: a directory that is no pinned object's parent, a symlink, and an absent path.
- The box refuses only as U8k already does: a leaf that is a symlink, and a handle it cannot open beneath its sealed source as resolved.

**Why the first visit's refusal clause goes.** It refused a non-symlink component that "no mount can pin". Every existing object that is not a symlink can be bound onto itself, and a symlink or an absent path is the close check's, so the clause named no case. The clarifier (Q10) found it in conflict with the box's own table, which pins a route directory only as a pinned object's parent.

**What it replaces.** Decision 0166 ruling 2's refusal of anything outside every mount root, which refused layouts the seat cannot touch. The reported case is a private-common lane's linked-worktree submodule (correctness finding 2). There the box shows the seat only the private store's copy of `worktrees/<name>/modules/<module>`. `GitArmRefusal::NestedGitOutsideWorktree` loses its cause, and goes (decision 0071 ruling 6).

### S10 — No bind for a symlink

**Why the bind does nothing.** Mount(2), and so bubblewrap, follows a symlink at a mount's destination. The `--ro-bind lib/.git lib/.git` round 19 emitted therefore landed on its target, and the link stayed movable.

**The fix.** The bind goes. The test name that claimed immovability goes with it. An in-box test asserts that the re-point succeeds and that the close refuses it.

**The one exception.** Only a git-directory leaf the box binds read-only (`config`, `info/`, and the rest) keeps today's refusal when it is a symlink. U8k holds each leaf to the type the box expects there, and loosening that is no part of this class. Every other symlink on a route is held by the close check.

**Amended on the second visit (Q3, Q4).** The first visit had a second exception: a configuration-named path that crosses a symlink would be pinned at the object it resolves to. It goes with S20, since configuration-named worktree content is no longer pinned at all. A default hooks directory that is a symlink gets no mount either (S21).

### S11 — The evidence is a census, a sweep, ordinary work and the reported routes

**What Git is asked.** Both instruments ask Git for its direction: `git rev-parse`, `git config --show-origin`, `git count-objects -v`, and marker programs.

**The census (Linux).** `strace` lists every path Git touches on its routes, found or absent. A class-1 path the manifest does not record fails the census, naming it. Absent paths matter: Git's probes for files that do not exist yet are the creation routes a seat would use.

**The sweep (Linux and macOS).** It mutates every recorded component, every path Git probed, every name in Git's repository layout, and every `.git` and bare shape in every walked directory. Git is the oracle: whenever Git's answer changes, or a seat's marker program runs, the close must refuse. The sweep is what "not only the ones reported so far" asks for: its mutations are generated from each layout, not hand-picked, and Git, not the test author, says which of them matter.

**Ordinary work.** The binding layouts and ordinary operations show the other side: no ordinary work refuses.

**Tooling precedent.** `strace` is test tooling with precedent: decision 0065 slice two, U6c5c, and `setup-bubblewrap`.

**Why macOS has no census.** It has no `strace`. The sweep runs there with the layout's names in place of the probe list, and the evidence says so.

**Amended on the second visit (Q6, Q7).** S24 states the census's class order and failures, the sweep's marker content, its representatives and its bound, and what each instrument cannot show.

### S12 — A checkout whose `config` is a symlink keeps the box's refusal

**Today.** git-new-workdir and `repo` checkouts are refused at box build, by the sealed reach that holds `config` to one regular file (U8k).

**What working boxed would take.** Mounting the original repository's object store and refs read-write into the box. That is the shared-refs question decision 0138 answered for linked worktrees with a private store, not a question of this class.

**What this change keeps true.**

- These layouts arm and close clean for unboxed and container seats.
- Their box refusal is unchanged, and named in the guide.
- Boxed support is a follow-up.

**Why that meets the commission.** Its list of layouts that must keep working guards against regressions. Every item on it broke in round 18 or 19, and these broke in the close check, not the box.

**Amended on the second visit: the framing's ruling.** The framing asks the record to rule whether boxed seats over these layouts are in this round, so the review can check the ruling against the commission's intent. They are not.

- **No regression.** Their box refusal predates rounds 17 to 19: the sealed reach held `config` to one regular file when the crates split on 2026-12-01 (`170db98ecf`). The commission asks that runs not park *because* a checkout uses these layouts. This change holds that for every boundary they worked under before: unboxed and container seats, whose close round 19 broke.
- **The operator's question.** Boxed support would mount another repository's object store and refs read-write into the box. That is the shared-refs question decision 0138 answered for linked worktrees with a private store, and it is the operator's to rule as a follow-up.
- **On the record.** The guide names the refusal and the follow-up.

### S13 — Outside the class, with reasons

The seven items above are the whole of what the class leaves out. Each is a requirement, so a review that finds a route outside the class can say which item it falls under, or show that it falls under none.

### S14 — Round 19's Low and Info findings

**Fixed, ruling 5 (one home):**

- One resolver for a `.git` entry, a gitfile target, `commondir`, worktree back-pointers, configuration-named paths, alternates and global locations, consumed by the pins, the manifest and the box. One function makes every canonical path a refusal names (S23).
- One small-file reader and one I/O error constructor.
- One gitlink parser across the hands and the runtime.
- One `Observer` construction.
- One submodule fixture builder.
- No one-line wrappers, and no aliased import with another function's name.

**Fixed, rulings 2 and 8 (typed errors):**

- `nested_git_paths` maps each `SnapshotError` variant to its own `GitPinError`, with no wildcard.
- The bundle errno tests match a typed `ErrorKind`, not message text.

**Fixed, small items:**

- `verify_gitlinks` keeps only the gitlink keys it reads.
- The subdirectory box test loses its unused directory and `let _`.
- The guide's long line is wrapped.
- The intra-doc link to `arm_pinned_checkout` is fixed.

**Carried: the nested walk's descent into a submodule's ignored trees.** It costs time, not safety: the walk sees more, never less. Using each submodule's own ignore rules would need Git to run inside every submodule at close, which S5 and S18 rule out: the close asks Git only two data questions, of the operated repository.

**Amended on the fourth visit (Q33).** That reason was wrong, and the item is no longer carried. The superproject's listings name nothing beneath a submodule (Measured, item 24), so the walk entered every submodule's build tree, and refused a repository a build made there: a cost to ordinary work, not only to time. Each repository now answers for its own worktree, asked after the comparison as the operated one is (S38).

### S15 — The in-box `ENOENT`

**What was measured.** At `15f516cb3e` (CI run 50321555167), `a_box_cannot_rename_direction_parent_chains` measured `ENOENT` for paths its fixture had made. At `d089a694b3` it passes.

**Why the code does not explain it.** The two commits between them change CLI tests only, so the difference is environmental. One candidate: the engine machines run on a self-hosted or a hosted runner, and the fixture's temporary directory may or may not lie beneath the box's private `/tmp`.

**What this change does.** Every in-box test of this class asserts, inside the box and before each probe, that the probed path exists as the fixture made it. On any other answer, it prints the box's mount entries for that path. The evidence records the runner for each in-box result.

**If the cause stays unknown.** The evidence says so. With the precondition asserted, a box that hides a path fails the test by name instead of passing or failing on an errno no one can read.

### S16 — Decision 0166 is amended in place

**The amendment.** The decision keeps its number and its `proposed` status, and states:

- the class, and what lies outside it;
- the close check's rules;
- the box's claims.

It supersedes ruling 2 where it claimed a pinned link and a refusal of every out-of-root indirection (S9, S10), and ruling 3 where it walked the target of a symlinked data name (S8). Ruling 3 otherwise stands: a non-data symlink's directory target is walked with the scope its name has in place (S26).

**Its neighbours.** Decisions 0164 and 0165 stay consistent with it.

**Amended on the third visit (Q27).** They say otherwise in three places, so each is amended in place, naming decision 0166 (S33).

**Its number.** No new number is taken in this round. Renumbering is the landing's.

### S17 — Object integrity is named, not claimed

**The risk.** A seat that can write a checkout's object store can rewrite an object already in it. Git verifies no object's hash on an ordinary read. So a gate's base could read differently from the base the operator committed.

**Where it stands.** That is data, not direction. The security model already records it, and a private-common lane mounts the shared store read-only.

**Why not here.** It is not this class. It is named so the operator can rule on it as a follow-up to the delta reads.

### S18 — The close compares before it asks Git, and every Git question has a deadline (Q2)

**What was wrong.** The close ran `git ls-files` before it compared anything (`DirectionManifest::reobserve`). As measured (Measured, item 11), that Git blocks without bound on a FIFO at an include path, in place of the index, or as a `.gitignore`. A boxed seat can make each of these, so it could stall the engine at close instead of being refused.

**The decision.**

- **Compare first.** The close resolves every recorded route and walks every git directory, running no Git, and compares. A FIFO at a recorded path (an include target, a file in `info/`) is then a change, refused by name before any Git runs.
- **Then two data questions.** Only after a clean comparison does the close ask the pinned Git for the index's gitlinks and tracked paths, and for the directories Git ignores. Before either question, at arm and at close, it holds the operated repository's index to a regular file or absent, and refuses anything else by name.
- **A deadline for every Git process** at arm, at close and in the box's build, the arm's check against Git included. The box's build asks Git between a seat's calls, through nested discovery and the directory questions, so a FIFO an earlier call left there could stall it too, as it could at `d089a694b3`. At the deadline the process group is killed, and the arm, the close or the box refuses with a typed reason naming the repository and the question. The design states the deadline, the same everywhere, and uses the house's process-group launch or says why not.

**Why the close still asks Git.** The two answers are data that ordinary work changes. Taken from the arm instead:

- a gitlink a seat stages under an ignored directory (`git add -f target/sub`) would go unseen, and the operator's next `git status` would enter that repository;
- a build tree a build creates during the span would be walked, and a repository a build tool clones there, as CMake's `FetchContent` does, would refuse ordinary work.

**Refused, (a): read the index without Git.** A second reader of the index (versions 2 to 4, split and sparse indexes) is a model of Git, which S1 avoids where Git can answer.

**Refused, (b): take the tracked paths and ignored directories from the arm,** for the reasons above.

**Refused, (c): no deadline, relying on the comparison.** A `.gitignore` and the index are data, which no comparison covers.

**Cost.** A seat that puts a FIFO in data parks its run with the typed deadline reason once the deadline passes. That reason names the repository and the question, not the FIFO.

**Amended on the third visit (Q24).** "The design states the deadline" is replaced: the deadline is 120 seconds, a constant, and S31 says how it is held.

**Amended on the fourth visit (Q33).** The two data questions are asked of each repository whose worktree the walk enters, the operated one first, not of the operated one alone. They come after the comparison, and are asked of no repository the arm did not record (S38).

**Amended on the fifth visit (Q39, Q40).** The two data questions are asked of each repository that answers for a region the walk enters (S44). Their outcome, and that of every other Git question here, is typed, and nothing is decided by Git's text (S43).

### S19 — Global locations, present or absent, under the engine's environment (Q1, Q17)

**What was missing.** S6 recorded only the configuration files Git reads. Git also probes the global locations that hold no file (Measured, item 10). A seat that creates one directs the next plain `git status`: the clarifier measured its `core.fsmonitor` run.

**The decision.**

- **Every global location, present or absent.** The arm records the file `GIT_CONFIG_GLOBAL` names, or else `$XDG_CONFIG_HOME/git/config` (`$HOME/.config/git/config` where `XDG_CONFIG_HOME` is unset or empty) and `$HOME/.gitconfig`, as git-config(1) documents them. Where Git is 2.42 or later, it checks them against `git var GIT_CONFIG_GLOBAL` (Measured, item 9).
- **Whose environment.** The engine's own process environment: its `HOME`, `XDG_CONFIG_HOME`, `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM` and `GIT_CONFIG_NOSYSTEM`, and the Git it runs.
  - Production builds it once from the process, as `git_identity_for` reads the host's identity, and passes it to the arm as a value.
  - A test passes its own. So no test reads the developer's `~/.gitconfig`, and none changes the process environment (decision 0071 rulings 1 and 9).
  - Configuration Git reads only under another environment is item 4.
- **The system location with no file** is item 4. Creating a file there needs write access to Git's installation prefix: `/etc` for a distribution's Git, Homebrew's prefix, a store path for Nix. A seat with that access can replace Git's own programs. A system file that is there is recorded, as Git reports it.

**Refused, (a): put the global configuration outside the class, under item 4.** A container seat that can write the container user's home could also replace the Git the operator runs, through shell startup files. But the commission names the configuration Git uses for the operated repository, and the global files are exactly that. Recording them closes Git's own routes, which is this class's claim. It does not claim the operator's shell, which item 4 names.

**Refused, (b): require Git 2.42 at arm.** That would refuse every run on an older Git, such as the 2.39 that Debian 12 ships, for the sake of a cross-check. Brokkr's own resolution follows git-config(1), the census measures it on CI's Git, and the evidence says when the cross-check went unasked (S25).

**Cost.** Beside S6's cost: creating a global configuration file during a span refuses the span, as editing one does. An older Git loses the cross-check of the global locations.

**Amended on the fourth visit (Q30).** The engine's environment also carries its command scope, `GIT_CONFIG_COUNT` with its pairs and `GIT_CONFIG_PARAMETERS`, and every file that scope includes is in the class (S36).

**Amended on the fifth visit (Q38).** "The system location with no file is item 4" now covers only the installation's own location. A location `GIT_CONFIG_SYSTEM` names can lie anywhere, the worktree included, so it is recorded, present or absent (S42).

**Amended on the sixth visit (Q42).** Each location variable the engine's environment sets to a non-empty value is absolute, with no `.` or `..` component, or the arm refuses. An empty `GIT_CONFIG_GLOBAL` names no location, and an empty `HOME` gives `/.config/git/config` and `/.gitconfig` (S46).

### S20 — A tracked class member is direction first; the box leaves configuration-named worktree content to the close (Q3)

**The question.** A tracked include file, a tracked `core.hooksPath` directory and a tracked bare repository are class members. The first visit pinned configuration-named files and hooks directories read-only in the box. It did not say what happens when a commission's work edits one, or when `git switch`, `rebase`, `merge` or `stash` rewrites one.

**Precedence: the class first.** A seat-written hook runs on the operator's next plain Git command (Measured, item 2), before anyone reviews the work. So a change to a class member parks the run even when the commission asked for it, and the operator reads the change before Git takes direction from it.

**The box no longer pins configuration-named worktree content.** Included files and `core.hooksPath` directories in the worktree stay writable in the box, as they were at `d089a694b3`. The reasons:

- Tools regenerate them with equal bytes: husky's `prepare` script rewrites `.husky/_` on every `npm install`. Only the close can tell an equal rewrite, which it passes, from a change, which it refuses. A read-only bind fails both, and fails the install.
- A Git operation that rewrites one would fail partway in the box, leaving a half-switched tree. The close refuses the operation whole.
- A real change is refused at close before any Git runs, which is not a reach (S2).

**What stays pinned.** Each repository's own git directory, as a mountpoint beneath its read-only leaves, a tracked bare repository's included. Decisions 0164 and 0165 pin those. Git in the box writes beside them by lock and rename, and no ordinary tool regenerates a leaf.

**When the class holds.** The close check is the class's guarantee, at each span's close, before any engine read and before the operator's next plain Git command after the span. While a span is open, the checkout is the seat's: no mount can pin a symlink's re-point or a created entry, at `d089a694b3` or now. So pins on configuration-named worktree content would narrow what a seat changes mid-span without making a guarantee, and the guide tells the operator not to rely on plain Git in a checkout a span holds.

**Cost.** A commission that edits a class member, or switches between branches whose class members differ, parks for the operator, boxed or not. In the box, a write to a tracked bare repository's `config` fails with `EROFS`.

**Refused: pin tracked class members in the box, as the first visit did.** It fails ordinary regeneration and leaves Git operations half done, for no closure the close check lacks.

### S21 — The box mounts only on what exists, and never on or through a symlink (Q4, Q18)

**What was wrong.** The box put a `--tmpfs` on `<git>/hooks` unconditionally (`workspace.rs`, `git_binds.rs`). By reading bubblewrap (Measured, the list read and not run):

- On a symlinked hooks directory, the tmpfs lands on the link's target where the box shows it, so a tracked `.githooks` reads as deleted in the box. Where the box does not show the target, the box fails untyped.
- On an absent hooks directory, bubblewrap makes the mountpoint on the host through the read-write self bind. The close then refuses a `hooks/` that no seat made.

**The decision.** The box mounts only on a host path that exists, has the type the mount expects, and is not a symlink. It creates nothing on the host. A default hooks directory that is absent or a symlink gets no mount, and the close check holds its creation, its re-point and its target's content.

**Refused, (a): put the tmpfs on the link's resolved target.** It hides tracked files in the box, and has nothing to land on where the target is not mounted.

**Refused, (b): refuse a symlinked hooks directory at box build.** It would park the shared-hooks layout the commission lists.

**Refused, (c): create the missing directory before building the box.** That is a host write the operator did not make, which the close would then have to allow as ordinary.

### S22 — Where the walk stops: sibling worktrees and ignored trees (Q5)

**The question.** The walk stops at the operated toplevel, and item 5's reason covered only ignored directories. So two objects were neither in the class nor named outside it: a sibling linked worktree's `.git` gitfile, and the in-sibling hooks directory a shared relative `core.hooksPath` names. Under the container boundary a seat can write both.

**The decision.** Item 5 covers every directory outside the operated toplevel, siblings among them. The reasons:

- **The namespace box:** a sibling worktree is not mounted, and a private-common lane shows the seat only a private copy of the shared store (decision 0138).
- **The container boundary:** the outer container bounds a seat's writes outside the operated checkout (decision 0142). A seat that can write a sibling worktree can rewrite every program that worktree's own builds and tests run, so holding only its Git direction would close nothing.
- **Lanes:** a sibling worktree that a Brokkr run operates is armed and closed by that run's own manifest.

The common directory is still walked whole, so every sibling's administration directory under its `worktrees/` stays recorded, as at `d089a694b3`.

**Refused, (a): bring sibling gitfiles in through `worktrees/*/gitdir`.** It closes a sibling's gitfile, but not its in-worktree hooks, includes and nested repositories. Those would need a walk of every sibling at every arm and close. A partial closure would claim more than it delivers.

**Refused, (b): walk ignored trees too.** It costs a walk of every build tree at every arm and close, and it refuses the repositories builds clone there.

**A limit, named.** An operator who runs Git from inside an ignored build tree, or inside a sibling worktree no run operates, takes direction from what is there. The guide says so.

**Amended on the third visit (Q19).** Item 5 is restated by S28: an ignored directory counts only where the span's arm did not enter it either; a `.git` entry's content reached by its own path is named; and "outside the operated toplevel" now reads "outside it and every git or common directory in scope, however reached".

**Amended on the fourth visit (Q28, Q29).** Item 5's first case now turns on qualifying by a path's own path, and also names a directory only a symlink led the arm's walk to, once no followed symlink leads there (S34). Its third case also names a held repository's paths in a sibling's worktree (S35).

**Amended on the sixth visit (Q41).** Item 5's first case no longer holds a linked worktree's worktree inside the checkout, which the walk enters, nor the path a stale one names there (S45).

### S23 — The manifest's order, canonical forms and budgets (Q11, Q15, Q16)

**Order.** The close compares in one fixed order:

1. repositories, the operated one first, then by the canonical path of their entry;
2. within each repository:
   - its entry;
   - then each route's components, from where Git starts to where it ends, and then that route's resolution;
   - then its walked content, by canonical path;
3. the global scope, then the system file;
4. last, every addition.

Comparing components before resolutions names the link a seat moved, not the gitfile it left unchanged (S3). Comparing changes before additions names the edited file in a copied subtree. The first visit's path-ordered map sorted a resolution keyed at `lib/.git` before `mods`, against its own scenario.

**Canonical forms.** A route resolves as the kernel resolves the path Git spells: each symlink is followed where it stands, and `..` is resolved against the directory reached, never lexically. Refusals name:

- an existing object, by its resolved path;
- a symlink, by its parent's canonical path and its own name;
- an object reached through a symlinked directory, by the target's canonical path;
- an absent path, by its deepest existing ancestor's canonical path joined with its first missing component, which is what a seat must create.

One function makes them all (decision 0071 ruling 5), and tests compare against them. So macOS's `/private/var` is named as it is.

**Budgets.** Every record counts against a named budget, at the unchanged 512 entries, 8 MiB and 1 MiB per file:

- each git directory, as before;
- each hooks directory outside every git directory;
- each repository in scope, for its records outside every git and hooks directory;
- the global and system configuration scopes together.

Per-repository budgets keep 24 submodules clean, and no route record grows without a bound.

**Amended on the third visit (Q22, Q25).**
- **Routes by kind.** The order above left a repository's several routes unranked, and a hooks directory outside its git directories unplaced. Within a repository, routes now come in this order: git directory, common directory, worktree, configuration in Git's reading order with each include where Git reads it, hooks directory, object directories. The content of its git and common directories comes before that of an outside hooks directory.
- **Two phases.** Every change and addition found without Git comes before the Git questions. The walk's scope and the additions the walk finds come after them, since only Git's answers say what the walk enters.
- **Symlinks.** A symlink is recorded by its link alone, and what it names in its own right (S30), so a change at a symlink's target names the target. The dangling-symlink scenario's `/opt/conf` is then what the order names, as it said.
- **Budgets.** "Its worktree" meant its worktree's route, `core.worktree`'s components and resolution, and now says so. The directories the walk enters are not records, and S28 states the walk's bound.

**Amended on the fifth visit (Q37).** Step 3 above, "the global scope, then the system file", now reads: the scopes every repository shares, once, in Git's reading order, system, global, then command, each with its includes. A repository's own step compares only its own scopes, local and worktree (S41).

### S24 — The census and the sweep: precedence, content, bound and limits (Q6, Q7)

**The census.** The census tries its classes in order, 1 to 5, and the first that fits wins. It fails on:

- a class-1 path the manifest does not record;
- a class-2 name the data list does not hold;
- a class-3 probe outside the walk;
- a program in no class.

Classes 4 and 5 are catch-alls by design. A path there bears direction only if Git neither reports it nor spells a route to it. The sweep covers that case: it creates every absent path the census saw Git probe, whatever its class.

**What the sweep puts in place.** Every object a mutation puts in place is a marker object:

- a file of a layout format names a marker repository in that format;
- any other file is executable marker configuration;
- a directory is a marker repository that is also a hooks directory.

Every mutation's marker is distinct, so a marker that runs names its mutation. The oracle is the arm's direction questions plus the markers. A refusal of a mutation that changed neither fails nothing. The sweep fails only on a change that closed clean.

**The sweep's bound.**

- **Representatives:** one stands for each group the close check treats alike: the sample hooks of one hooks directory, and the ordinary modules of the many-submodules layout. The evidence lists them.
- **Time:** the sweep prints its duration and fits within 15 minutes on each CI host. That leaves room in jobs that time out at 45 minutes on Linux and 60 on macOS (framing, fact 4).
- **Overflow:** a layout that does not fit is split into a test of its own, never sampled further.

**What each instrument cannot show**, as the evidence states:

- **the census:** Linux only, CI's Git versions, the corpus layouts and case-sensitive volumes;
- **the sweep:** the corpus layouts only, and on macOS the layout's names stand in for the probe list;
- **the in-box tests:** Linux CI only;
- **HFS+:** no host has such a volume, so the rule rests on reading Git;
- **an older Git:** shown only through a closure seam;
- **the seat:** Linux and Git 2.53.0, with no box, no macOS and no exact coverage.

**Amended on the third visit (Q19, Q21, Q26).**
- **Classes by location.** Q6's answer defined classes 2 and 3 so that their failures could not fire, and left a git directory's non-data content in no class. The classes are now defined by where a path lies: routes; anything else beneath a git, common or hooks directory in scope; discovery names and directories beneath the toplevel or a followed symlink's target; other worktree content; and the rest. Every path fits class 4 or 5 by location, so none is in no class, and each class's failure can fire on a real defect: an unrecorded route, git-directory content neither data nor recorded, a directory the walk's rule enters that the walk missed.
- **Programs.** The shell Git runs a command line or hook through is a program class. `git commit` is given `-m`, and the census's output is no terminal, so Git starts no editor and no pager.
- **Over-refusal measured.** The census now arms before its commands and closes after them, and that close must be clean, so an ordinary command whose writes the close would refuse fails the census.
- **The sweep.** It gains the walk's pairs (untrack and ignore a walked directory, then plant; replace one by a symlink), new symlinks into `objects/` and into an ignored directory, and an oracle asked from every directory the arm entered. It creates nothing the class names outside itself, which the first statement of "every class" would have done for the system location.

**Amended on the fourth visit (Q28, Q31, Q34).**
- **Class 2, measured where it can fail.** Q21's scenario for a newer Git's state file named class 2, whose failure cannot fire for it: a name absent at arm is covered by the refusal of additions, and one present at arm is recorded. Such a name fails the census through its close, when a census command writes it. Class 2's failure fires on the walker's own omission, a subtree it skips though the data list does not name it, and a mutation that skips `info/` binds it.
- **A name present before arm** is recorded and held as direction, and is not judged by the census. No closed list of Git's layout names is kept: the class already treats every name off the data list as direction, so such a list would add upkeep per Git version and no closure, and over-refusal is measured by the census's close and the ordinary-work tests.
- **What the sweep may create.** "Nothing the class names outside itself" contradicted the walk's own pairs, which plant beneath `objects/` and beneath an ignored directory. The sweep creates nothing the class leaves out, except a marker that the same mutation brings into the class through a symlink the walk follows, at its target or on discovery's way up from it.
- **New mutations.** A directory reached two ways is untracked, ignored and unlinked, then planted. Each followed symlink is re-pointed out of the class, made to name nothing, and ignored. Each ancestor the walk tests is planted, and each held module git directory is named by a new gitfile (S34, S35).

### S25 — The arm's questions: environment, pins, discovery and failures (Q8)

**How the arm asks.**

- **Environment:** the engine's (S19). Its `GIT_CONFIG_*` variables are kept and every other `GIT_*` variable is dropped, as the `HostGlobal` scope that `git_identity_for` uses already does.
- **Pins:** decision 0164 ruling 4's program-running keys, pinned off, except `core.hooksPath`, which is a question asked. Pinning it would make Git answer `/dev/null`.
- **Commands:** only commands that run no hook: `git rev-parse`, `git config`, `git var` and `git count-objects`.
- **Discovery bounded at the entry:** each question runs from the repository's own toplevel, or a bare repository's own directory, with `GIT_CEILING_DIRECTORIES` naming its parent. Discovery then passes through the repository's own entry, as the operator's Git would. A broken entry fails the question instead of answering with an enclosing repository's directories.

**When Git refuses.**

- **The cases:** Git refuses a repository's ownership, or an implicit bare repository under `safe.bareRepository=explicit`, or rejects malformed configuration or an unknown extension. Or an older Git does not know `git var GIT_CONFIG_GLOBAL`.
- **What the arm does:** it records what the question covers by Brokkr's own resolution, and its evidence names the repository, the question and Git's first diagnostic line. The arm succeeds.
- **Why that is safe:** if Git refuses a repository, the operator's Git cannot take direction from it either, and the manifest still records it, so any change is refused at close.
- **Why not refuse the arm:** that would park an operator whose checkout holds, say, a deliberately broken test fixture.

**At the deadline**, the arm refuses (S18).

**Amended on the fourth visit (Q29, Q30).**
- **Whom it asks.** The arm asks only entered repositories, from the directory that holds the entry, and records held ones by Brokkr's own resolution (S35).
- **A failure it tolerates.** `not a git repository`, for an entered repository whose `.git` entry names nothing Git can use, joins the failures above.
- **The environment.** "Its `GIT_CONFIG_*` variables are kept, as `HostGlobal` already does" was wrong: `HostGlobal` keeps three of them. The arm keeps exactly the variables S36 names: `HostGlobal`'s, plus the command scope.

**Amended on the fifth visit (Q39).** The failures listed under "When Git refuses" are examples, not a set the arm checks. Every failure short of the deadline is tolerated, read from the question's typed outcome and never from Git's text (S43).

### S26 — Data by name: `shallow` joins, `info/grafts` stays, and a non-data symlink is walked in place (Q9, Q13)

**`shallow` joins the data list.**

- **What it is:** a list of the commits whose parents Git treats as missing. That is history data, like replace refs (item 3), and it names no configuration, program, hooks directory, object directory or repository.
- **Who writes it:** `git fetch --deepen` and `--unshallow` rewrite it in ordinary work on shallow clones (Measured, item 13), and `repo` checkouts symlink it.
- **A symlinked `shallow`** is recorded by its link alone (S8).

**`info/grafts` stays recorded.** It also rewrites parents, but the class's data list names only what Git writes in ordinary work, and no ordinary command writes grafts. So recording it refuses no ordinary work.

**A non-data symlink in a git directory** (`info`, `modules`, `worktrees`, `remotes`, `hooks`, git-new-workdir's `svn`) is recorded by its link and target. Its directory target is walked with the scope its name has in place, under the same budget, as decision 0166 ruling 3 says. A module git directory reached through a symlinked `modules/` is beneath its git directory, and in scope.

### S27 — Names Git's discovery may open as `.git`, and what `.gitmodules` names (Q12, Q14)

**HFS+.** Git's own `is_hfs_dotgit` treats as `.git` any name that is `.git` once HFS+'s ignorable code points are removed, because an HFS+ volume opens such a name as `.git`. macOS is a supported host and can mount HFS+, so HFS+ volumes are not refused. The equivalence is in scope on every host, as the ASCII case is (S7). On another volume, holding it in scope refuses only a change no Git takes. NTFS's equivalences are Windows-only (decision 0063).

**`.gitmodules`.** The first visit said it names "no program, configuration file or repository". That was wrong: it names each submodule's URL, path and name. None of them is direction:

- the URL is where `git submodule update` fetches objects, which are data;
- the path is worktree content the walk enters;
- the name selects `<common>/modules/<name>`, inside a recorded common directory, and Git ignores a name that would leave it;
- Git refuses an `update = !command` taken from `.gitmodules` (Measured, item 12).

A module directory a later update would create is a repository coming into scope, refused at close.

**Completed on the sixth visit (Q44).** "On another volume, holding it in scope refuses only a change no Git takes" held only while the entry bounded no region. Where Git's discovery does not open such a name, the repository it resolves to now answers for no region, so the claim holds again (S48).

### S28 — The walk's scope is part of the class, and the walk follows symlinks into it (Q19, Q25)

**What was open.** The close walked only the directories that hold a tracked path or that Git does not ignore, by the close's own answers, and followed no symlink. Both inputs are data a seat writes. Measured (items 15 and 16): untracking and ignoring `src/`, or replacing a tracked `sub/` with a symlink into `.git/objects`, let a repository planted there direct the operator's plain Git run from that directory, while the close walked past it.

**The decision.**
- **A directory the arm entered cannot leave the walk unseen.** The close refuses, with `DirectionChanged` naming it, a directory the arm's walk entered by its own path that is now a symlink, or that the close's own walk would not enter. A directory removed, or replaced by a regular file, leaves no place for discovery to start, and refuses nothing on that account.
- **The walk follows symlinks into the class.** Git's discovery from a directory reached through a symlink starts at the target (item 14). So the walk follows every symlink in a walked directory whose target is a directory beneath the operated toplevel, or beneath a git or common directory in scope, and enters that target and everything beneath it, once per canonical directory. A symlink whose target lies elsewhere is item 5.
- **What the walk is not.** Its directories are not records, and no budget counts them; the arm keeps only their paths, for the close to compare. Its bound is the tree: each directory once by canonical path, so no symlink loops it; no open that can block; and a path the kernel will not resolve refuses typed. Its time and the kept paths grow linearly with the directories present, as decision 0142's full-tree snapshot does with every entry of the same tree. A flood slows the seat's own close, and cannot pass it.

**Why refuse, not walk the arm's set again.** Walking the union of both answers at close would close one span. The next span's arm would take the shrunk set as it found it, and a seat could plant there then. Refusing the shrink at the span that made it puts it before the operator before any later span relies on it.

**Refused, (a): carry the walked set across a run's spans.** It would be engine state no journal holds. It would be lost on every resume, and a seat can force one by parking its own run.

**Refused, (b): walk ignored trees too.** S22's reasons stand.

**Refused, (c): refuse every new symlink to a directory.** Ordinary work makes them (`ln -s build/bin bin`). Following one costs a walk of its target, and refuses only a repository behind it.

**Cost.** A commission that ignores a directory the arm entered, or replaces one by a symlink, parks. So does a build that writes a `.gitignore` of `*` into a directory that existed unignored at arm (item 16). A directory a build creates and ignores during the span was not entered at arm, and closes clean.

**Amended on the fourth visit (Q28, Q33).** The scope is defined by the tree and the arm's answers, not by the walk's route, and holds followed symlinks too. The walk tests the ancestors of a followed symlink's target (S34). In a directory it enters by its own path, a symlink is followed only where it qualifies by its own path, and each repository answers for its own worktree (S38).

**Amended on the fifth visit (Q36).** "A directory removed, or replaced by a regular file, ... refuses nothing on that account" stands, and a later span that makes it again finds it new, whatever this span's scope held. The class holds no path across spans, and item 5 names such a directory where Git ignores it (S40).

### S29 — No seat process runs at the close (Q20)

**The premise.** The class's guarantee at a span's close assumes that no process of the seat's attempt runs then. Otherwise a survivor could re-point `mods` after the close compared clean.

**Why it holds.**
- The close of an effect's span runs in `Engine::append`, when the engine journals the effect's settled outcome; a sequence step's, when the engine settles the step (`settle_step_with_head`). Each follows the attempt's report.
- The report returns only once the attempt's whole process tree is proven gone (decision 0006's addendum, #403): its group, and every descendant the engine recorded by pid and start time, a `setsid` process included. On Linux the engine and every driver are child subreapers, so an orphan stays in view.
- An end that cannot be proven settles the effect `indeterminate` with its unresolved cleanup, and the run parks.
- The process-group kill of one container call (`execute_container`) does not reach a `setsid` process, as its own test shows, but the attempt's end does.
- Under the namespace box, each call's processes also end with the box's PID namespace (`--unshare-pid`).

**Residuals.** The settlement residuals the operator accepted on 2026-09-28 are this class's too: the Linux table-read race, and on macOS a descendant reparented between two reads. Per-attempt cgroup containment (#472, decision 0080, accepted and unbuilt) closes them by construction. This change adds no second settlement.

**Evidence.** A test through `Engine::drive`, and an in-box test (`git-direction-measurement`).

**Refused: a close-time check of the process table.** It would be a second, weaker copy of #403's settlement, with the same races.

**Amended on the fourth visit (Q32).** "Until the operator settles it" is replaced: the release of an attempt whose cleanup is unresolved restores no claim for its span, and the guide tells the operator what to do before releasing it (S37).

### S30 — Identity by type, and a symlink by its link (Q22, Q23)

**Identity.**
- a directory on a route, and a git, common or hooks directory: device and inode;
- a directory in walked content: its presence, with each entry beneath it recorded in its own right;
- a regular file: its bytes' digest and its executable bit, never its inode;
- a symlink: its link bytes;
- a special file: its type;
- an absent path: absent, at its canonical form.

**Why not a file's inode.** Git and the tools around it rewrite files by lock and rename. Measured (item 17): `git config` with an unchanged value gives an included file, and a symlinked `config`'s target, a new inode and the same digest. Round 19 recorded a symlink target's inode, so such a rewrite in a git-new-workdir checkout parked.

**A symlink by its link alone.** What a symlink names is recorded in its own right: on a route, as the route's next component; elsewhere, at its target's canonical path. A refusal then names what changed: the link when it was re-pointed, the target when the target changed. The second visit kept the target in the link's own record too, which named `conf` for a change at `/opt/conf`, against its own scenario (Q22).

**Directories keep their inode.** A route directory replaced by an equal copy refuses. That is rare in ordinary work, and it keeps a swap visible without comparing everything beneath it.

**What it amends.** Decision 0165 ruling 4's "symlink entries record their target's identity and digest" (S33).

### S31 — The deadline is 120 seconds (Q24)

**The value.** 120 seconds for every Git process, at arm, at close and in the box's build, the same everywhere.

**How it was chosen.** Measured warm (item 19): the close's two questions took 0.006 and 0.024 seconds on this checkout, and 0.044 and 0.19 seconds on 100,000 tracked paths in 10,101 directories beside an ignored tree of 100,000 files. 120 seconds leaves more than two orders of magnitude for cold caches, slow disks and larger checkouts. Its cost is the wait before a FIFO's park, at most once per observation, since the first question to reach it ends the observation.

**Not a setting.** No operator layout is known to need more, and a knob would be data without a consumer (decision 0071 ruling 6). A host that needs more is the operator's follow-up.

**How it is held.** Each question leads a process group of its own, which the deadline kills and reaps, so every process Git started ends with it. In the engine, which tracks seat attempts, the launch is registered with that tracker as the harness probe's is (`process::Launched`), so the tracker neither takes the question for a stray nor reaps it. Tests pass a shorter deadline through a closure seam, and one test pins the constant.

**What it amends.** S18's "the design states the deadline".

### S32 — A split index and the built-in FSMonitor are data (Q26)

**The names.**
- **`sharedindex.<hex>`:** the shared part of a split index, which an ordinary `git add` and `git commit` write under `core.splitIndex` (item 18). It is index data, like `index`.
- **`fsmonitor--daemon.ipc` and `fsmonitor--daemon/`:** the socket and the cookie directory Git's built-in FSMonitor makes in the git directory on the first `git status` under `core.fsmonitor = true`, which `scalar` sets on macOS. This rests on the clarifier's reading of Git's source, since this host's Git does not build the daemon.

**Why they are data.** None names configuration, a program, a hooks directory, an object directory or a repository. The daemon is Git's own program, and which daemon runs is `core.fsmonitor`, which is configuration and recorded. The daemon is a descendant of the seat's attempt, and ends with it (S29).

**Measured from now on.** The census arms before its commands and closes after them, and its close must be clean, so an ordinary command that writes outside the data list fails it on Linux. The macOS ordinary-work test covers the daemon.

**Refused: name them as accepted refusals.** A split index and `scalar`'s FSMonitor are ordinary layouts, and refusing them would park every span in them.

### S33 — Decisions 0164 and 0165 are amended in place (Q27)

**The amendments.**
- **Decision 0164 ruling 4, its box bullet:** the default `hooks` is on a tmpfs only where it is a directory and not a symlink. An absent or symlinked `hooks` gets no mount, and decision 0166's close check holds it (S21).
- **Decision 0165 ruling 2:** a nested git directory's `hooks` is bound read-only only where it is a directory and not a symlink, under the same rule.
- **Decision 0165 ruling 4:** a symlink entry records its link bytes, and what it names is recorded in its own right: a regular file by its digest and executable bit, never its inode (S30).

**How.** Each amendment is made in place, says so, and names decision 0166. Both decisions keep `proposed`. Decision 0164 ruling 4 keeps verbatim the operator's words of 2026-12-15 it opens with. The index rows of 0164 and 0165 state neither rule, and stay as they are.

**Why amend, not supersede.** Their other rulings stand, and decision 0166 is this class's record. A reader of 0164 or 0165 meets the amendment where the old rule was.

### S34 — The walk's scope is the tree's, not the traversal's, and discovery's way up is tested (Q28)

**What was wrong.** S28 kept as the walk's scope the directories the arm's walk entered "by their own path, through no symlink". The walk enters each directory once, by canonical path, so a directory it reached first through a symlink was left out. A seat could then untrack and ignore it, remove the symlink and plant a repository, and no refusal fired (Measured, item 27).

**The decision.**
- **A scope the tree defines.** The scope is every path that qualifies by its own path and is a directory or a symlink the walk follows, as the tree and the arm's answers define it. The walk's route has no part in the definition, so the walk's order cannot change the scope.
- **Qualifying, not reached.** A path of the scope refuses when it no longer qualifies by its own path, even where a symlink still leads the walk to it. Refusing only when the walk no longer reaches it would let a seat split the work. In one span it ignores the directory, while the symlink still leads there. In the next, whose arm no longer counts the directory in its scope, it removes the symlink.
- **Symlinks are held.** A followed symlink of the scope refuses when it now names a directory the walk would not follow, or nothing, as a directory of the scope refuses when it becomes a symlink. Beyond the scope, a directory the arm entered or a symlink it followed, in a directory the close still enters, refuses when it now names a directory the walk would not follow. Otherwise an operator who changed into it through a visible symlink would be led out of the class.
- **What only a symlink led to.** A directory the arm entered only through a symlink, and that no followed symlink leads to at close, is item 5's. It is reached then only by its own path, which Git ignores or which lies beneath a `.git` entry.
- **Discovery's way up.** Git's discovery from a directory reached through a symlink starts at the target's canonical path, and walks up its ancestors (Measured, item 21). So the walk tests every ancestor of a followed symlink's target for a `.git` entry and the bare shape, up to the nearest directory it enters by its own path, or the git or common directory the target lies beneath. A repository found there comes into scope. That closes a route S28 left open: a repository at `.git/objects/ab/.git`, behind a symlink to `.git/objects/ab/cd`.
- **One result, whatever the order.** A directory reached both by its own path and through a symlink is entered as a symlink's target is, and counts in the scope by its own path.

**Refused, (a): refuse every directory the arm entered that the close does not enter.** It would refuse an ordinary re-point of a symlink within a build tree, such as a tool moving `latest` from one run's directory to the next. The old run's directory is then reached only by an ignored path.

**Refused, (b): refuse the symlink-only case whenever its symlink goes.** The same cost, for no closure: the directory left behind is one item 5 already names.

**Cost.** None beyond S28's: a commission that ignores a path of the scope parks, a symlink included.

**Amended on the fifth visit (Q36).** "Qualifying, not reached" holds while the path stands. A seat that deletes it in one span and makes it again, ignored, in a later one is not refused. S40 says why that split, unlike the one above, reaches nothing one span cannot.

### S35 — The arm asks Git about the repositories discovery reaches, and holds the rest (Q29)

**What was wrong.** S25 asked Git about every repository in scope, from its own toplevel.
- A linked-worktree administration directory's toplevel is a sibling worktree. There Git answers the sibling's own direction (Measured, item 25), which the must-record rule would then demand, against item 5.
- A stale administration directory, and a deinit'ed submodule's module git directory, have no toplevel to ask from. Git answers there with a failure the arm did not tolerate (item 26).

**The decision.**
- **Entered repositories** are those Git's discovery reaches from a directory the walk enters, or from an ancestor it tests. The arm asks Git about each, as the operator's plain Git would run there. It records every destination Git reports, wherever it lies, and none is exempt.
- **Held repositories** are every other repository in scope, found only by walking a git or common directory. The arm records each by Brokkr's own resolution, and asks Git nothing. A path that resolves inside a worktree outside the operated toplevel is item 5's.
- **Why holding them is enough.** No directory the walk enters leads Git to a held repository. Git takes direction from one only in two ways. A `.git` entry in a walked directory comes to name it, which the close refuses as a repository coming into scope. Or discovery starts in a sibling worktree, which item 5 names. Its git directory is walked and recorded, so a seat cannot prepare it unseen for the operator's own `git submodule update --init`.
- **`not a git repository`** is a failure the arm tolerates, for an entered repository whose `.git` entry names nothing Git can use. The operator's Git takes no direction there either, and the manifest records the entry and what it names.
- **`git gc`'s prune.** `git gc` runs `git worktree prune`. That removes an administration directory whose worktree is gone, once `gc.worktreePruneExpire` (three months by default) has passed (item 26). The close refused that removal at `d089a694b3`. Removing an administration directory that `git worktree prune` removes is now ordinary work: one with no `locked` file, whose `gitdir` was absent, empty, or named nothing that existed at arm. It takes no direction, since no worktree uses it.

**Refused, (a): ask Git about every repository with an explicit `--git-dir`.** With an explicit git directory, Git takes the directory it runs in for the worktree. It would then answer a sibling's relative hooks path inside the operated toplevel, an answer no operator's Git gives.

**Refused, (b): exempt item 5's destinations from the must-record rule.** It would put an exception into the cross-check that measures the resolver, for answers no Git the class covers gives.

**Cost.** Until an entry names it, a held repository's routes are checked against Brokkr's resolution only, never against Git.

**Amended on the fifth visit (Q39).** `not a git repository` is one tolerated failure among all of them. The set is not closed, and the arm reads no Git text (S43).

**Corrected on the sixth visit (Q41).** "Git takes direction from one only in two ways" missed a third: discovery from a linked worktree the operator keeps inside the checkout, in an ignored directory, whose administration directory this decision held. Such a worktree is now entered, and a stale one's path there is recorded as absent. S45 restates the claim.

### S36 — The engine's environment carries its command scope (Q30)

**What was wrong.**
- The class named five variables as the engine's environment. S25 kept "its `GIT_CONFIG_*` variables", which also match `GIT_CONFIG_COUNT`, its pairs and `GIT_CONFIG_PARAMETERS`.
- S25 also claimed that `HostGlobal` keeps them; it keeps only three.
- Git reports a file a command-scope include names as `file:<path>` (Measured, item 20). So the must-record rule reached a scope item 4 put outside.

**The decision.**
- **The variables.** The engine's environment is the Git it runs, plus these variables:
  - `HOME`, `XDG_CONFIG_HOME`, `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM` and `GIT_CONFIG_NOSYSTEM`;
  - the command scope: `GIT_CONFIG_COUNT`, each `GIT_CONFIG_KEY_<n>` and `GIT_CONFIG_VALUE_<n>` below that count, and `GIT_CONFIG_PARAMETERS`.

  Of the `GIT_*` variables, the arm keeps exactly those, and it keeps every variable not so named.
- **Why the command scope is in.** Q17 ruled that the class covers the scopes of the engine's own process environment. The command scope is one of Git's scopes, and a process environment can carry it: the seat that wrote this record ran with `GIT_CONFIG_PARAMETERS` set. Every Git that environment starts reads a command-scope include of a worktree file, and a namespace-boxed seat can write that file. So the files the scope names are recorded wherever they lie, as the global scope's are.
- **What stays out.** The command scope's values are environment, which no seat writes (item 4). A command scope the engine's environment does not carry, such as the operator's own `git -c` or an alias, is another environment (item 4, Q17).
- **One reader.** Brokkr reads the command scope as Git does, into a typed value at the edge (decision 0071 ruling 3): first the pairs `GIT_CONFIG_COUNT` names, then `GIT_CONFIG_PARAMETERS`. Git refuses a relative include from it, so every file it names has an absolute path or one under `~/`.

**Refused: drop the command scope, as `HostGlobal` does, and name it in item 4.** An exported include of a worktree file would then be configuration of the operator's next Git, which a boxed seat could write and no one would record, though the engine's own process environment shows the include.

**Cost.** If the engine's command scope includes a file and the operator edits that file during a span, the span refuses, as an edit of the global configuration does (S6).

**Amended on the fifth visit (Q37).** The files the command scope includes are compared once, in the close's step for the shared scopes, after the global scope's: those of the `GIT_CONFIG_COUNT` pairs before those of `GIT_CONFIG_PARAMETERS` (S41).

### S37 — An unresolved cleanup: the release restores no claim (Q32)

**The question.** S29 says the class claims nothing for a span whose attempt's end cannot be proven, "until the operator settles it". It did not say what settling restores.

**The decision.**
- **Nothing for that span.** The span's close still runs, and refuses any change it finds then. But a surviving process may change direction after the close, and the manifest is gone with the span. The operator's release of the attempt, `brokkr runs operator release`, restores no claim for it.
- **From the next arm.** The class claims again from the next span's arm, which records the checkout as it then finds it. A change made between the close and that arm is the next span's baseline, and no close refuses it.
- **What the guide tells the operator.** Before releasing such an attempt:
  - end every process its unresolved cleanup names, by pid and start time;
  - check the direction this class records in the checkout before running plain Git there: each git directory's `config` and the files it includes, its hooks directories, the nested `.git` entries, and the global configuration files. Or re-provision the worktree.

**Refused: re-check at the release, or at the resume.** The manifest is not journaled. Keeping it across the park is the engine state S28's refusal (a) names, and it would be lost on a restart. A digest alone could neither name what changed nor tell the operator's own repair from a survivor's change.

**Why that is enough.** An unresolved cleanup always parks the run, and only the operator's attestation releases it (decision 0006's addendum). Per-attempt cgroups (#472) close the settlement residuals by construction.

### S38 — Each repository answers for its own worktree, and the walk's costs are named (Q33)

**What was wrong.**
- **Submodules' build trees.** S14 carried the walk's descent into a submodule's ignored trees as costing "time, not safety". But the superproject's listings name nothing beneath an initialized submodule (Measured, item 24). So the walk entered every submodule's build tree, and refused a repository a build made there, such as CMake's `FetchContent` makes or a pip editable install. That parks ordinary work in the commission's many-submodules layout.
- **Ignored symlinks.** The walk followed every symlink in a walked directory, whatever Git answered for it, so an ignored `latest -> build` made it walk the build tree.
- **Empty ignored directories.** The close's listing (`observe_worktree_git`) passes `--no-empty-directory`, so an empty directory a pattern ignores was taken as not ignored (item 22). Under S28, a build that filled it would be refused, as if the directory had left the walk.

**The decision.**
- **Each repository answers for its own worktree.** The arm and the close ask the two data questions of each entered repository whose worktree lies beneath the toplevel, through the engine's pinned invocation with that repository's own directories. Its answers decide which directories qualify in its worktree. The close asks them only after the comparison, and asks nothing of a repository the arm did not record. The 48 questions of 24 submodules took 0.11 seconds (item 28).
- **A nested repository Git cannot list.** A question Git answers with a failure status, short of the deadline, leaves the walk taking nothing in that worktree as ignored. The walk enters more, never less, and the evidence names the failure.
- **Symlinks qualify as directories do.** In a directory the walk enters by its own path, a symlink is followed only where it qualifies by its own path. Beneath a followed target, every symlink into the class is followed, as every directory there is entered.
- **Empty ignored directories.** The ignored listing is asked without `--no-empty-directory`.
- **Costs, named in the guide:**
  - a visible symlink into an ignored build tree makes the walk enter that tree, so a repository a build clones there parks the run; ignoring the link removes the cost;
  - a directory that Git names ignored at close, because only ignored entries remain in it, as after `git clean -d`, parks the run. Git's own listing then hides it from the operator, as Q19's shrink does;
  - the pinned invocation reads no global or configured excludes file (decision 0164 pins `core.excludesFile=/dev/null`), so a directory only those ignore is walked. A repository a tool makes there parks the run, and listing the directory in the repository's own `.gitignore` removes the cost.

**Refused, (a): keep the superproject's answers, and name the cost.** It parks ordinary builds in submodules, a layout the commission lists.

**Refused, (b): read the global excludes in the walk's questions.** It would give the close's data questions a second, unpinned invocation beside decision 0164's. The walk entering more than the operator's Git lists is safe.

**Refused, (c): follow no symlink beneath a followed target.** An operator who changed into a followed target can change on into any directory there, as S28 says.

**Amended on the fifth visit (Q40).** "Each entered repository whose worktree lies beneath the toplevel" now reads: each repository that answers for a region the walk enters, which it does only where its worktree is the directory holding its `.git` entry. Elsewhere nothing in the region is taken as ignored (S44).

### S39 — A linked worktree a seat adds inside the checkout comes into scope; the box pins the tree as it stands (Q35)

**What was open.** The first draft allowed a new linked worktree inside the worktree: its administration directory, and its `.git` gitfile in a walked directory. But a new worktree is a repository with direction of its own. A relative `core.hooksPath` in the shared configuration names a hooks directory inside it, and its worktree can hold repositories a seat planted behind its own ignore rules. No rule said what the close records or refuses of either (Measured, item 29). The allowance was this change's own addition: at `d089a694b3` the close refused such a gitfile in a walked directory.

**The decision.**
- **Inside, refused.** A linked worktree whose gitfile lies inside the operated toplevel, or inside a git or common directory in scope, is a repository that came into scope. That holds whether Git ignores the directory that holds it or not. The close refuses its new administration directory, naming it, in its first phase, before any Git runs.
- **Outside, allowed as before.** A new administration directory beneath the operated repository's `worktrees/` closes clean only when all of these hold:
  - it holds nothing but data, its `commondir` and its `gitdir`;
  - its `commondir` resolves to the operated repository's common directory;
  - its `gitdir` names a gitfile that resolves back to it, outside the operated toplevel and every git or common directory in scope.

  Its worktree is then item 5's.
- **The box pins the tree as it stands.** The box is built per call, from the tree as the call finds it, by the one resolver (S14). A later call's box pins a repository an earlier call in the span made, as it pins any repository in scope. The close refuses or allows that repository on its own rules. The agreement the box is held to is with a manifest armed over the same tree, when the box is built.

**Why not hold its direction at close instead.** The close would resolve and walk a repository the arm never recorded. It would take as its baseline whatever the seat left there, and ask Git about it with no arm-time check (S5, S35). That is a second arm inside the close, for an operation no commission lists.

**Why ignored directories too.** `git worktree list` names every linked worktree, wherever it lies, and an operator enters one to read the work done there. So item 5's reason for an ignored directory, that the operator's Git neither lists nor enters it, does not hold for a linked worktree.

**Refused, (a): keep the in-tree allowance, and walk the new worktree at close taking nothing as ignored.** It finds the repositories planted there, but not a change in the relative hooks directory, whose content no record holds.

**Refused, (b): pin only what the span's arm recorded.** The box would need the arm's manifest, which the engine holds, in the hands server that builds the box. The pins a later call adds only narrow what that call can do.

**Cost.**
- A seat that adds a linked worktree inside the checkout parks the run. One added inside an ignored directory closed clean at `d089a694b3`, and now parks too.
- No harness this realm runs adds one, since the claude adapter refuses its worktree selectors.
- A later call cannot remove a worktree an earlier call added, because its box pins it.

**Completed on the sixth visit (Q41).** A linked worktree the operator already keeps inside the checkout, in an ignored directory too, is entered: its worktree is walked, the path to its gitfile recorded, and its gitfile pinned (S45).

### S40 — A directory removed in one span and made again in a later one is new to that span (Q36)

**What was wrong.** S28 and S34 said a path of the walk's scope cannot stop qualifying without the close refusing it. A seat can split that across spans (Measured, item 30):
- it deletes a directory of the scope in one span, which refuses nothing, since nothing stands there;
- it makes the directory again, ignored, in the next span, whose arm finds no such directory.

**The decision.**
- **The claim, corrected.** A directory of a span's scope cannot stand at that span's close outside the scope without the close refusing it. One removed, or replaced by a file, leaves no place for discovery to start. A directory made later at its path is new to the span that makes it, and is item 5's where Git ignores it.
- **The class holds no path across spans.** Each span's arm records the checkout as it finds it (S28, S37).

**Why S34's refusal still stands.** A rule is worth its cost when the split it prevents reaches what one span cannot.
- S34's split hid a directory that stands, with whatever the operator keeps in it, and one span can see that.
- The deletion split reaches what one span reaches unrefused anyway: a new directory Git ignores, holding what a seat made, where the operator may change into it. A new `src/gen/` beside the operator's own files does that in one span (item 30).

**Refused, (a): refuse a scope path now absent or retyped that a pattern now ignores.** A seat splits that rule too, deleting in one span and ignoring in the next. It costs a Git question about absent paths, and refuses the deletion of a force-added ignored directory, for no closure.

**Refused, (b): hold removed paths across spans.** That is engine state no journal holds (S28, refused (a)). HEAD's tree is no substitute, since it loses the path once a seat commits the deletion.

**Refused, (c): walk ignored trees.** S22 and S28 refused it for its cost.

**Cost.** None to ordinary work. The limit is named in the guide: Git run inside a directory Git ignores takes direction from what a seat or a build left there, whatever the directory's name or history. The deletion of tracked paths shows in the span's delta, which the gates and the operator read.

### S41 — Each configuration scope has one place in the close's order (Q37)

**What was open.** Step 1 compared each repository's "configuration files, in the order Git reads them". Git reads the system, global, local, worktree and command scopes for every repository (Measured, item 31). So the shared scopes could be compared in step 1 or in step 2, and the command scope's includes had no place at all.

**The decision.**
- **Step 1, per repository:** its own scopes, local then worktree, each include at the point Git reads it.
- **Step 2, once, after every repository:** the shared scopes, in Git's reading order:
  - the system file, or the location `GIT_CONFIG_SYSTEM` names;
  - the global locations, `$XDG_CONFIG_HOME/git/config` before `$HOME/.gitconfig`, or the one file `GIT_CONFIG_GLOBAL` names;
  - the files the command scope includes, the `GIT_CONFIG_COUNT` pairs before `GIT_CONFIG_PARAMETERS`.
- **A hooks directory** that a shared scope names is a route of each repository, compared in step 1.
- **First place wins:** an object two routes reach is compared where the order first reaches it, so a global file that `.git/config` includes is compared in step 1.

**What it amends.** S23's "the global scope, then the system file", which ran against Git's reading order; and S36, which gave the command scope's files no place.

### S42 — A system location the environment moves is recorded (Q38)

**What was wrong.** Item 4 left out the system location where no file is there, because creating a file there needs write access to Git's installation prefix. But the engine's environment includes `GIT_CONFIG_SYSTEM`, which moves the location anywhere, the worktree included (Measured, item 32).

**The decision.** Where the engine's environment sets `GIT_CONFIG_SYSTEM` and not `GIT_CONFIG_NOSYSTEM`, the location it names is recorded, present or absent, with every file it includes, as the global locations are. Item 4 keeps the installation's own system location where no file is there, for the reason S19 gives.

**No new question at arm.** Brokkr takes the location from the variable verbatim, as Git does, so there is no model to check against Git. The behaviour test asserts on every CI host that Git reads a file created there.

**What it amends.** S19's "the system location with no file is item 4", now the installation's own location only.

**Amended on the sixth visit (Q42, Q43).**
- **The condition.** The location is recorded wherever the engine's environment sets `GIT_CONFIG_SYSTEM` to a non-empty value, whatever `GIT_CONFIG_NOSYSTEM` holds (S47).
- **"Verbatim, as Git does" was wrong.** Git normalizes the value lexically before it reads it. A value with a `.` or `..` component now refuses the arm (S46). Any other value names the file Git reads, since lexical normalization changes it only in repeated slashes, which the kernel reads as one.

### S43 — A Git question ends in a typed outcome, and the arm tolerates every failure short of the deadline (Q39)

**What was open.** S25 and S35 listed the failures the arm tolerates. The list was neither closed nor typed. A gitfile Git cannot read answers with none of them, `invalid gitfile format` (Measured, item 33). So whether the arm refused or succeeded over one depended on the implementer's reading of Git's text.

**The decision.**
- **A typed outcome.** Every Git question of this class, at arm, at close and in the box's build, ends in one outcome of a closed enum (decision 0071 ruling 2):
  - answered;
  - failed, with its exit status or signal, and Git's first diagnostic line kept as display text for the evidence;
  - deadline reached;
  - not started, where the process could not be spawned.

  Brokkr decides by the outcome, never by Git's text (ruling 3). Git translates its messages under the locale the engine's environment keeps, and adds new ones between versions.
- **The arm's route questions, and its global question,** tolerate every failure. The arm records what the question covers by its own resolution, names the repository, the question, the status and the line in its evidence, and succeeds. The failures S25 and S35 named are examples, not a list the arm checks.
- **The two data questions:** a failure of the operated repository's refuses, typed. A failure of a nested repository's leaves nothing in its region taken as ignored (S44).
- **The deadline** refuses, as S18 rules, and so does a question that could not be started.

**Why every failure is safe to tolerate.** The close's guarantee rests on the manifest's own resolution, which records the repository whatever Git answered. Git's answer only measures that resolution. So a failure costs the measurement for one repository, and the evidence names it. Where the operator's Git fails the same way, it takes no direction there: Git does not continue up past a gitfile it cannot read (item 33).

**Refused: a closed list of tolerated diagnostics.** It would match Git's text, which varies by locale and version. A failure it did not list would then refuse an operator's checkout for a reason that does not bear on direction.

**What it amends.** S25's and S35's lists of failures, now examples.

### S44 — A repository answers for the region its entry holds (Q40)

**What was open.** S38 ruled that each repository answers for its own worktree. But a nested repository's `core.worktree` can name another directory, such as the operated toplevel, so two repositories claimed one directory (Measured, item 35). Which directories qualify, and so the walk's scope, was undefined.

**The decision.**
- **Regions.** A directory the walk reaches by its own path belongs to the nearest `.git` entry at or above it, up to the next entry beneath. The operated repository's own entry counts.
- **Who answers.** The repository that entry resolves to answers for its region only where its worktree is the directory holding the entry. Its worktree is taken from Brokkr's resolution, which the arm checks against Git's `--show-toplevel`. Every submodule's worktree is its entry's directory, and so is the operated repository's, under the engine's pinned invocation.
- **Elsewhere,** nothing in the region is taken as ignored, and the repository is asked no data question. The evidence names it.
- **Overlap.** Where worktrees overlap, the nearest entry decides, and a repository whose worktree lies elsewhere takes no directory out of the walk. Its `core.worktree` route stays recorded.

**Why the nearest entry.** Git's discovery from a directory stops at the nearest entry, so that repository is the one Git uses there. Its answers describe the region only when its worktree is the region; otherwise they describe another tree.

**Refused: take the worktree Git reports, and let that repository's answers rule there.** Two repositories would then answer for one directory, and either one's ignore rules could take it out of the walk.

**Cost.** A nested repository whose worktree lies elsewhere has its whole region walked, its build trees included. So a repository a build makes there parks the run.

**What it amends.** S38's "each repository answers for its own worktree".

**Amended on the sixth visit (Q44).** "Who answers" gains a condition: the arm's question for its git directory and worktree, asked by discovery from the directory holding the entry, showed Git opening that entry there. Where it did not, nothing in the region is taken as ignored (S48).

### S45 — A linked worktree the operator keeps inside the checkout is entered, wherever it lies there (Q41)

**What was open.** S39 refused a linked worktree a seat adds inside the checkout, in an ignored directory too, because `git worktree list` names it wherever it lies. One the operator already kept there was held. The walk did not enter an ignored directory, so no `.git` entry the walk found named its administration directory. No rule then recorded its gitfile, walked its worktree, or recorded a relative hooks directory inside it, and the box pinned none of them. A seat that rewrote the gitfile directed the operator's next `git status` there, and neither the operated status nor `git worktree list` changed (Measured, item 36). At `d089a694b3` the same held, since `observe_worktree_git` skips every directory the superproject ignores.

**The decision.**
- **Walked.** The walk enters the worktree of every linked-worktree administration directory in scope whose `gitdir` names a gitfile inside the checkout, that is, inside the operated toplevel or inside a git or common directory in scope, whether the directories that hold it qualify or not. It is a region of its own, which that linked worktree answers for where S44 and S48 let it. The repository its gitfile resolves to is entered, as any found by the walk is.
- **Its route.** The path its `gitdir` names is a route, recorded from where it enters the checkout down to the gitfile, with the gitfile's own route on to the administration directory. In the close's first step it comes before the entry, components first.
- **A stale one.** Where that path does not exist, the administration directory is held, and the path is recorded as absent, at its canonical form. A seat that creates it brings the worktree back into `git worktree list` (item 37), and is refused, naming the first component it created.
- **The box** pins the gitfile and its parent chain, as it pins every gitfile the manifest records.

**Why it closes the route.** Every object on the operator's way into the worktree, and every object Git takes direction from there, is now recorded:
- the directories on the path, and the gitfile;
- the administration directory, and the shared and per-worktree configuration;
- the hooks directory a relative `core.hooksPath` names inside it.

The close refuses any change to them before any Git runs, and the walk of the worktree refuses a repository planted where its own answers do not ignore.

**Why not item 5.** Its reason for an ignored directory, that the operator's Git neither lists nor enters it, does not hold for a directory `git worktree list` names. S39 found as much for a worktree a seat adds, and it holds as well for one the operator keeps. A namespace-boxed seat writes inside the checkout, so leaving such a worktree out was a namespace-boxed reach in an operator layout.

**Refused, (a): pin the gitfile in the box, and nothing more.** It leaves unboxed and container seats to no rule, and the objects behind the gitfile, such as a relative hooks directory, to none either.

**Refused, (b): enter every linked worktree, siblings included.** S22's reasons stand for a worktree outside the checkout.

**What it corrects.** S35 said Git takes direction from a held repository only in two ways. With such worktrees entered, and a stale one's path recorded, the claim reads: Git takes direction from a held repository only through a `.git` entry that names it, and that entry is one of three:
- an entry in a directory the walk enters, which refuses as an addition;
- the gitfile at the path a stale administration directory names inside the checkout, which refuses through that path's absent record;
- an entry in a directory item 5 names, a sibling worktree or a directory Git ignores that `git worktree list` does not name.

**Cost.**
- Each such worktree is walked at every arm and close, as a submodule is, and asked the two data questions of its region.
- A seat that removes it, re-points it, or makes a stale one's path parks the run. So does the operator's own `git worktree remove` of it during a span, as removing another worktree's administration directory already did.
- Work in it during a span, the operator's own included, is judged as work in the checkout is, so a change there that the close refuses in the checkout parks the run.
- Brokkr's own lanes never lie inside a checkout: decision 0138 ruling 2 refuses a managed worktree root inside a Git worktree (`validate_worktree_root_with`, `InsideWorktree`).

**What it amends.** S22's item 5, whose first case no longer holds a linked worktree's worktree inside the checkout; S35's held repositories, and its claim; and S39, which it completes for a worktree the arm finds.

### S46 — A location variable is absolute, with no `.` or `..` component, or the arm refuses (Q42)

**What was open.** The arm recorded the global and system locations once, taking each variable as it stood. A relative value names a file in whichever directory Git reads it from. A `.` or `..` component makes Git's reader and Git's own report name different files (Measured, item 38).

**The decision.**
- Each of `HOME`, `XDG_CONFIG_HOME`, `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_SYSTEM` that the engine's environment sets to a non-empty value must begin with `/`, and hold no component that is `.` or `..`. Otherwise the arm refuses, before it asks Git anything, with a typed reason naming the variable and its value.
- An empty value names what Git names: none for an empty `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM`, `$HOME`'s location for an empty `XDG_CONFIG_HOME`, and `/.config/git/config` and `/.gitconfig` for an empty `HOME`.

**Why refuse a relative value.** Git reads it from the directory it starts in, again from the toplevel after its `chdir`, and in a submodule from that submodule, so no one record holds it. Git expands no `~` in these variables, so `~/g.cfg` is relative too.

**Why refuse a `.` or `..` component.**
- Git's reader opens a global location as the kernel resolves it, but `git var GIT_CONFIG_GLOBAL` reports it lexically normalized. The arm's cross-check would then compare against a file Git does not read.
- Git normalizes `GIT_CONFIG_SYSTEM` lexically before it reads it, so after a symlink, `..` reads another file than the kernel's resolution names. S42's "verbatim, as Git does" was wrong there.
- A path with no such component normalizes to itself up to repeated slashes, which the kernel reads as one. So the value, Git's reader and `git var` name one file, and S23's physical resolution holds for it.

**Refused, (a): resolve a relative value per directory and per repository.** It would take one record per walked directory, for a value no ordinary environment holds.

**Refused, (b): leave it to item 4.** A relative location lands in the worktree, which a namespace-boxed seat writes. That is a namespace-boxed reach.

**Refused, (c): accept such a component, resolving `GIT_CONFIG_SYSTEM` lexically as Git does, and the global variables as the kernel does.** It needs a second resolution beside S23's for one variable, and a cross-check that discounts `git var`'s lexical report of the others, for values no ordinary environment holds.

**Cost.** An operator whose environment holds such a value parks every run, with the typed refusal naming it, until the value is made absolute. The guide names it.

**What it amends.** S19, which took the global variables as given, and S42, whose "verbatim, as Git does" was wrong for a value with a `..` component.

### S47 — The location `GIT_CONFIG_SYSTEM` names is recorded whatever `GIT_CONFIG_NOSYSTEM` holds (Q43)

**What was wrong.** S42 recorded the location only where the engine's environment set `GIT_CONFIG_SYSTEM` "and not `GIT_CONFIG_NOSYSTEM`". Git reads the latter as a boolean. So under `GIT_CONFIG_NOSYSTEM=0` Git read the system file while the arm recorded nothing, and a seat could create the file unrefused (Measured, item 39).

**The decision.** Where the engine's environment sets `GIT_CONFIG_SYSTEM` to a non-empty value, the location it names is recorded, present or absent, whatever `GIT_CONFIG_NOSYSTEM` holds. The installation's own system file stays recorded where Git reports reading it, so Git's own reading of the variable decides that one.

**Why not read the variable as Git does.** Git reads its boolean words, then an integer in decimal, octal or hexadecimal with an optional unit suffix, and fails every command on anything else. Porting that is a model of Git (S1), kept in step with Git's versions. Recording where Git skips only records more, which refuses no less, since the manifest may record more than Git reports.

**Cost.**
- An operator who sets `GIT_CONFIG_SYSTEM` and a `GIT_CONFIG_NOSYSTEM` that Git reads as true, and edits the named file during a span, is refused.
- Under a value Git cannot read, every Git command fails, the arm's route questions among them, so every nested repository answers for no region (S48). The operator's own Git fails there too.

**What it amends.** S42's condition.

### S48 — A nested repository answers for its region only where Git's discovery opened its entry (Q44)

**What was open.** S44's regions end at the nearest `.git` entry, under every name the class takes as `.git`. Where the host's Git does not open such a name, its discovery passes it by, and the enclosing repository's rules apply there. Taking the entry's own repository's answers then took out of the walk directories that Git lists as untracked, and a repository planted in one directed the operator's Git (Measured, item 40). The same held for any entry whose question for its git directory failed while its data questions answered. Under the container trust, for one, the pinned invocation names the worktree in `safe.directory`, and the operator's Git does not.

**The decision.**
- A nested repository answers for its region only where both hold:
  - S44's condition: its worktree, by Brokkr's resolution, is the directory holding its entry;
  - the arm's question for its git directory and worktree, asked by discovery from that directory, answered the git directory the entry resolves to, the same directory by device and inode, with that directory as its toplevel.
- Otherwise nothing in its region is taken as ignored, and it is asked no data question. It stays entered and recorded (S43), and the evidence names it.
- The operated repository answers for its own region through the engine's pinned invocation, whatever its own question answered.
- The close asks Git for no route. It takes each repository's standing from the arm, whose records the close has found unchanged before it walks. The box's build settles it as the arm does, by the same question under the same deadline, so it walks as a manifest armed over its tree walks.

**Why.** Git's discovery from a directory stops at the nearest entry it opens. A region's answers say what Git does there only where that entry is the one Git opens. Taking nothing as ignored walks more, never less, on every volume. So a name held in scope that Git does not open again refuses only a change no Git takes, as S7 and S27 claim.

**Why the operated repository is apart.** Its entry is the one decision 0164 pins and refuses to see change (`EntryChanged`, `NearerGit`), and a failure of its data questions refuses (S43). Where its question for its git directory fails, the operator's Git, run from the toplevel, lists nothing at all. So item 5's reason for its ignored directories, that the operator's Git neither lists nor enters them, holds there too.

**Refused: take the enclosing repository's answers in such a region.** On a case-sensitive volume that is what Git does. But it gives one region two sources of answers, which S44 refused, to walk less in a layout no ordinary checkout holds.

**Cost.** A nested repository whose entry the host's Git does not open, or cannot use, has its region walked whole, so a repository a build makes there parks the run.

**What it amends.** S44's "Who answers", and the claim S7 and S27 make for a name Git does not open.
