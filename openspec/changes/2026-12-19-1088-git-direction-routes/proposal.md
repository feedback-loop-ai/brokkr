# Change: Git's routes to a repository's direction, closed as a class (#1088, commission 1088b21)

Status: proposed. The commission is intent, not a specification (operator ruling, 2026-12-18); this record decides what to build.
Change: `2026-12-19-1088-git-direction-routes`.
Issue: refs [#1088](https://github.com/feedback-loop-ai/brokkr/issues/1088). Base `d089a694b3`, the head of round `1088b19`.
Decision: [0166](../../../docs/decisions/0166-nested-git-indirections.md), amended in place and kept `proposed` (S16). No new number is taken: main's `0166` is another decision, and landing renumbers this branch's, not this round.

## Visits

- 2026-12-19, drafted by the chief architect of run `commission-1088b21-1088-git-s-ro-f474ec13`. Read: the commission and both round-19 reviews; the triage framing `.forge/tasks/git-direction-routes.md`; `README.md`; decisions 0004, 0005, 0071, 0138, 0142 and 0164 to 0166; `docs/security-model.md` and the journal guide's direction paragraph; and, at `d089a694b3`, the hands code for pins, direction, observe, nested, snapshot, private common and the box's Git binds, with the runtime's arm and close. Git's routes were measured on this host before the class was written (Measured, below).

## Why

Brokkr's delta reads (#1088 slice 1) hold only if the engine's own Git reads are honest. No seat may change what Git takes direction from: the git directory, common directory, configuration, hooks or object store of the operated repository or of any repository nested in it. That holds for the engine's Git and for the operator's next plain Git command. Rounds 18 and 19 were each specified one layout at a time, and each review found the next route. In round 19 the adversarial member held the round on a boxed reach through an in-worktree symlink on a gitfile's route, which neither the box nor the close-time manifest saw, and the correctness member found three fail-closed Mediums. The operator ruled on 2026-12-15 to close the class at the boundary, not one file at a time, and on 2026-12-18 that the spec round decides what to build.

## What Changes

- **The class is stated once** (`git-direction-class`).
  - **Direction** is what Git takes from the filesystem to choose a repository's git directory, common directory and worktree, its configuration files, its hooks directory and its object directories.
  - **A route** is every filesystem object Git traverses or reads to get there:
    - the discovery entry or bare repository;
    - every path component on the way, each symlink by its link and its target and each directory by its identity;
    - every file whose bytes name the next step: a gitfile, `commondir`, `objects/info/alternates`, and configuration setting `core.worktree`, `core.hooksPath`, `include.path` or `includeIf.<condition>.path`.
  - **The repositories in scope** add embedded bare repositories, and `.git` entries in any ASCII case, to round 19's set.
  - **Outside the class:** seven things, each named with its reason.
- **The close check records routes, not only where they end** (`git-direction-close-check`).
  - Every route component, and every route's resolution, is recorded at arm and resolved again at close, so a seat that re-points `mods` is refused, naming `mods`.
  - Every git directory in scope is walked wherever it lies, beneath `objects/` included.
  - Configuration-named files, hooks directories and alternates are recorded, and an absent one is recorded as absent.
  - The arm asks Git for every destination it takes, and refuses one the manifest does not hold. That measures Brokkr's resolver against Git on every run.
  - A data name that is a symlink (`objects`, `refs`, `packed-refs`) is recorded by its link, and its target is not walked. `rr-cache/` joins the data list.
  - A new linked worktree's gitfile inside the worktree is allowed beside its back-pointing administration directory.
  - Every refusal names a canonical path.
  - One resolver serves the pins, the manifest and the box.
- **The box claims what its mounts deliver** (`git-direction-box`).
  - **What it pins:** where it shows the seat a writable path:
    - every repository in scope, including bare repositories, which are new;
    - every gitfile;
    - every configuration-named file and hooks directory, with its parent chain, which are new.

    A git-directory leaf that is a symlink keeps today's refusal.
  - **What it does not pin:** symlinks. It emits no bind for one, and says the close check holds a symlink's re-point and every entry a seat creates.
  - **What it leaves alone:** a path it does not show the seat writable, such as a private store's shadow or an unmounted path, is neither bound nor refused. So a private-common lane's linked-worktree submodule builds.
  - **How it binds:** every bind for this class is made from a handle.
  - **Agreement:** the box and the close check are held to treat the same routes, by test.
  - **Unchanged:** a checkout whose `config` is a symlink keeps the box refusal it has today.
- **Measurement is the evidence** (`git-direction-measurement`).
  - **Census:** traces Git with `strace` on Linux CI, where it is required. It runs through every corpus layout and operator command, and classifies every path Git touches, found or absent.
  - **Mutation sweep:** runs on Linux and macOS CI. It mutates every recorded route component, and every path Git probed or the repository layout names. The close check must refuse whenever Git's own report of its direction changes or a seat's marker program runs.
  - **Ordinary layouts:** they close clean after ordinary operations: unboxed, boxed where the box builds, and through `Engine::drive`.
  - **Reported routes:** each has a test that fails on `d089a694b3`.
  - **In-box tests** assert their own preconditions.
  - **Exact coverage** is 100%.
- **Decision 0166 is amended in place**, status `proposed`. The guide's direction paragraph and the security model's box claims follow it. Round 19's Low and Info findings are fixed, or carried with a reason (S14).

## Capabilities

### New Capabilities

- `git-direction-class`: the class of Git's routes to a repository's direction, the repositories in scope, the directories the walk enters, what lies outside the class with its reasons, and where the class is recorded.
- `git-direction-close-check`: the arm-time manifest and its close-time comparison at both boundaries, covering:
  - route components and resolutions;
  - Git's own answer at arm;
  - the data list;
  - ordinary work;
  - caps;
  - typed canonical refusals;
  - one resolver.
- `git-direction-box`: what the namespace box pins, what it claims, what it leaves alone, how it binds, its agreement with the close check, its in-box evidence, and the refusal it keeps.
- `git-direction-measurement`: the evidence:
  - the route census and the mutation sweep;
  - the corpus;
  - ordinary work in ordinary layouts;
  - the reported routes;
  - binding, and what ran where;
  - exact coverage.

### Modified Capabilities

- None. No spec under `openspec/specs/` covers Git's direction.

## The class, decided once

One rule closes every route: the close check records it and refuses any change, at both boundaries. Where a mount can pin a route, the namespace box pins it first, and it claims nothing more (S2). By route element:

| Route element | Close check, every boundary | Namespace box, where the seat could write it |
|---|---|---|
| `.git` directory; bare repository | identity; walked as a git directory | read-write self bind beneath read-only direction leaves |
| `.git` gitfile | bytes; its target's route | read-only self bind |
| `.git` symlink; any symlink on a route | link, and target identity | not pinned (mount(2) follows a symlink); the close check holds it |
| directory on a route; `core.worktree`'s target | identity | self-bound where it is a pinned object's parent; otherwise the close check holds it |
| content of a git or common directory | walked; data skipped by name | `config`, `config.worktree`, `commondir`, `gitdir`, `info/` and `worktrees/*/{commondir,config.worktree,gitdir}` read-only (a leaf that is a symlink keeps today's refusal); default hooks: an empty tmpfs for the operated repository, otherwise read-only where they exist and an empty tmpfs where they do not |
| `commondir` (followed once) | bytes; its target's route | read-only |
| configuration file; included file | digest, or absent | the object its path resolves to, read-only (a symlink on the path is held by the close check) |
| hooks directory (`core.hooksPath` or default) | walked whole, or absent | read-only (the operated repository's default: empty tmpfs) |
| `objects/info/alternates` | digest, or absent; each named directory's route and identity | not pinned (binding it would refuse a symlinked `objects`); the close check holds it |
| an entry a seat creates | refused as an addition, unless ruled ordinary | not preventable; the close check holds it |

## Measured

On this host: Git 2.53.0, Linux, outside any namespace box (the seat cannot nest one), in scratch repositories under a per-call `/tmp`. Each item is asserted again by a CI test under `git-direction-measurement`. These are one-off measurements, and the claims rest on the CI tests, not on them.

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

By reading, not run:

- **The box already refuses a symlinked `config`.** The box opens the operated repository's `config` with `openat2(RESOLVE_NO_SYMLINKS)` and holds it to one regular file (`sealed.rs` `retained`, `sealed/opened.rs` `below`). So a git-new-workdir or `repo` checkout, whose `config` is a symlink, is refused at box build today (S12).
- **The private store copies module git dirs.** `copy_worktree_admin` copies `worktrees/<name>/modules/` into a private-common store.
- **Promotion carries no copy back.** Promotion fetches only objects and refs, with `fetch.fsckObjects`, so nothing from that copy reaches the host (cor-2, S9).

Not measured here: any namespace box, exact coverage, macOS, and the Git versions on CI's runners.

## Round 19's findings and their dispositions

| Finding | Rated | Disposition |
|---|---|---|
| adversarial 1: nested-gitfile-symlink-hop-unbound-and-unwalked | High, hold | Closed: every route component and resolution is recorded, and every git directory in scope is walked wherever it lies (S3, S4). Tested through the pins, `Engine::drive` and the box, in its gitfile and `commondir` forms. |
| adversarial 2, correctness 1: symlinked-volatile-dir-walked-as-plain | Medium | Data is judged by name, a symlink included (S8). git-new-workdir and `repo` commits with at least 600 loose objects and a pack over 1 MiB close clean. |
| adversarial 3, correctness 3: nested-git-symlink-ro-bind-binds-the-target | Medium | The box binds no symlink and claims no such pin (S10). The ineffective bind and the overclaiming test name go. In the box, the re-point succeeds and the close refuses. |
| correctness 2: private-common-box-refuses-linked-worktree-submodule | Medium | Reachability decides whether to bind, leave alone or refuse (S9). In-box test. |
| correctness 4: no-fsmonitor-assertion-cannot-fail | Low | A marker is checked where Git runs the program: `lib/M`. |
| correctness 5: rules written twice | Low | One resolver, one small-file reader, one I/O error constructor (S14). |
| correctness 6: typed-error-still-flattened | Low | Each walk error is mapped by its variant, with no wildcard (S14). |
| correctness 7: carried items | Low | Fixed, except the descent into a submodule's ignored trees, which is carried with its reason (S14). |
| correctness 8: small items | Info | Fixed (S14). |
| adversarial 4: errno tests match text | Info | Matched by a typed kind (S14). |
| adversarial 5: broken intra-doc link | Info | Fixed (S14). |
| macOS: `/var` against `/private/var` | — | Refusals name canonical paths, and the test expects one. |
| In-box `ENOENT` at `15f516cb3e` | — | In-box tests assert their preconditions, and the evidence records the runner (S15). |
| Exact coverage: 390 items | — | Each is covered, or its code removed. |

## Outside the class, and why

Each is restated as a requirement in `git-direction-class`, and named in decision 0166.

1. **Files a configured command line, or a hook, runs or reads in turn.** Examples: a `core.fsmonitor = tools/fsmon` script, or the `.husky/pre-commit` that husky's hook runs. The command line and the hook are in the class. What a shell command executes is no path Git resolves. An operator who configures it has delegated that work to the work product, as `make` does.
2. **Worktree content Git reads as data:** tracked and untracked files, `.gitignore`, `.gitattributes`, `.gitmodules`, `.mailmap`. They select among programs the configuration names, and name no program, configuration file or repository. Decision 0139 refuses active content filters on the engine's reads.
3. **What a seat writes into the object and ref stores Git uses,** replace refs and rewritten existing objects included. A seat writes both stores by committing. The class fixes which stores Git uses, not their content. The engine's reads pin `core.useReplaceRefs=false` (decision 0164). The security model already records that a boxed command can rewrite or corrupt the object store of a checkout whose common directory it writes. A private-common lane (decision 0138) mounts the shared store read-only. Verifying that a gate's base objects still hash to their names is a follow-up for the delta reads, not this class (S17).
4. **The operator's environment.** This covers environment variables, command-line configuration, and the Git installation's own programs and templates. It covers no configuration file: every one Git reads for a repository in scope is in the class, wherever it lies (S6). Under the namespace box a seat reaches none of these. Under the container boundary, which builds no mount namespace (decision 0142), a seat that can write the Git installation can replace Git itself, and decision 0142 leaves that, with every other repository in the container, to the outer container. An unboxed seat is already the operator.
5. **Discovery started from a directory the walk does not enter:** one Git ignores that holds no tracked path. The operator's plain Git neither lists nor enters it from the toplevel. Walking ignored build trees at every arm and close (this repository's own `target/`) is not affordable.
6. **Which file a configuration condition selects.** Every file any condition names is in the class, whatever it answers. A seat that steers a condition (`onbranch:` follows HEAD) therefore chooses among files the class already holds, and writes no byte of them.
7. **A private-common lane's own store (decision 0138).** Only the box's Git reads it, and promotion reads only its objects and refs, with fsck.

## Not changed

- **The engine's pinned Git invocation and its hardening (decision 0164 ruling 4):**
  - `--git-dir`, `--work-tree` and `GIT_COMMON_DIR`;
  - the scrubbed environment and the `-c` pins;
  - the refusals of `extensions.worktreeConfig` and of a primary `commondir`.
- **Decision 0138's lanes:** private-common lanes, promotion, and what the private store copies.
- **The container boundary (decision 0142):** it builds no mount namespace, and its read-only seats keep the full-tree snapshot.
- **Caps and in-progress state:**
  - the cap values: 512 entries and 8 MiB per budget, 1 MiB per file;
  - the allowed in-progress state (`rebase-merge/git-rebase-todo`, `sequencer/todo`), with the reason decision 0165 gives.
- **Delta-read semantics** beyond what honest reads require.
- **Frozen surfaces:** `contracts/`, `policy/phase-machine.json`, `reference/` and `fixtures/`.
- **Review and gates:** the review severity table, and every gate, ratchet and coverage threshold.
- **The box's refusal of a checkout whose `config` is a symlink (U8k).** A known limit with a follow-up (S12).
- **A reftable repository's `reftable/`** stays recorded, so a ref update there refuses. Reftable is not among the commission's layouts, and treating `reftable/` as ref data is a follow-up.
- **A repository-local `filter.lfs.*`** keeps decision 0139's content-filter refusal on engine reads. The git-lfs layout here configures its filter globally, as `git lfs install` does.
- **Pre-existing macOS failures:** the ones the commission lists as fixed on main after this lane's base.
- **Windows** (decision 0063).

## Impact

Indicative; the design names modules and types.

- **`crates/brokkr-hands/src/hands/git` and `git/direction`:** one resolver of routes (S14), the manifest's records and comparison, the arm's question to Git, and the data list.
  - `observe.rs` is 532 code lines and `pins.rs` about 700. A new responsibility gets its own module, with its own type and invariants, never a sliced `impl` (decision 0135).
- **`crates/brokkr-hands/src/hands/namespace/workspace.rs` and `workspace/git_binds.rs`:** the box's pins and its reachability rule. New in-box tests go in a module of their own, because `workspace/tests.rs` is at 1,748 of 2,000 test code lines.
- **`crates/brokkr-hands/src/hands/snapshot.rs` and `snapshot/git.rs`:** the nested walk's typed error mapping, and one gitfile parser.
- **`crates/brokkr-runtime/src/engine/worktree.rs`, `engine/gate_head_tests.rs` and the files the coverage list names:**
  - one gitlink parser, shared with the hands;
  - the broken intra-doc link fixed;
  - markers at `lib/M`;
  - the new drive tests.
- **New test modules, split by responsibility:** the corpus builders, the census, the sweep, the reported routes and the ordinary layouts. `git/tests.rs` is at 1,925 of 2,000 test code lines and does not grow past its ceiling.
- **`crates/brokkr-cli`:**
  - the opener inventory and doc truth stay true;
  - the errno tests match a typed kind;
  - the public-API snapshot is regenerated if a public item changes.
- **Docs:**
  - decision 0166, amended;
  - its row in `docs/decisions/README.md`;
  - the direction paragraph of `docs/guides/journal-and-verification.md`;
  - the box claims in `docs/security-model.md`.
- **CI:** no workflow change expected.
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

### S5 — The arm asks Git; the close does not

**Why Brokkr resolves routes itself.** The close can then re-resolve without running Git over files a seat may have written:

- a seat-made FIFO at an include path would block Git's open;
- Git would read a seat-written configuration.

**Why the arm still asks Git.** A resolver is a model of Git, and rounds 18 and 19 failed on model errors. At arm, before any seat runs in the span, Git is asked, in every repository in scope, for every destination it takes. A destination the manifest does not record refuses the arm. That makes the measurement part of every run, on the operator's actual layout, not only on the test corpus.

**Cost:** a bounded number of Git invocations per repository at arm, and none at close.

**Refused: asking Git at close as well.** It would read files the seat could write, a FIFO could stall it, and a change to the content Git would answer from is already refused by its digest.

### S6 — Configuration from every scope, wherever it lies

**The difference between the two Gits.** The engine's own reads stay isolated from global and system configuration (decision 0164). The operator's plain Git is not isolated.

**How the arm observes.** It uses the configuration scopes the engine's own environment presents, as `git_identity_for` already reads the host's identity, and none of that configuration reaches an engine read. It records every configuration file Git reads for a repository in scope, and every path one names, wherever the file or path lies.

**Why wherever it lies.** A first draft recorded only files a namespace-boxed seat could write: those in the worktree, in the git directories, or under read-write binds. That spared operators a refusal when they edit their own `~/.gitconfig` mid-span. It was wrong for the container boundary, which builds no mount namespace (decision 0142): there a seat shares the container user's files, so a `core.fsmonitor` it wrote into that user's global configuration would be a boxed reach the class missed.

**The cost.** An operator who edits their own global configuration during a span sees a refusal naming the file. That is the cost this change accepts.

**Measured:** items 3 to 5 above.

### S7 — The repositories in scope gain the embedded bare repository and any ASCII case of `.git`

**Embedded bare repositories.** Measured, item 6. Git added `safe.bareRepository` for exactly this route. A directory is in scope when it holds a `HEAD` Git would read as one (a symbolic ref or symlink into `refs/`, or an object id), with either `objects` and `refs` or `commondir` beside it. That is Git's own test, widened so that it accepts any type for `objects`, `refs` and `commondir`. A near miss therefore refuses, never passes, and a source directory that merely holds files with those names is not taken for a repository.

**Case.** macOS's default volume is case-insensitive, so Git's discovery opens `.GIT` as `.git`. On a case-sensitive volume, holding it in scope refuses only a change Git would never take.

### S8 — Data is judged by its name, a symlink included

**The rule.** An entry whose name is on the data list is data whatever its type. A symlinked data name is recorded by its link, plus its directory's identity for a directory target. Its target is not walked.

**What it closes.** This closes adversarial finding 2 and correctness finding 1 without walking a git-new-workdir or `repo` object store.

**Why only the link, for a file.** Git rewrites the target of a symlinked `packed-refs` by lock and rename, never the link. Recording the target's identity would refuse an ordinary `git pack-refs`.

**`rr-cache/` joins the list.** It holds recorded merge resolutions. It names no configuration, program, hooks directory, object directory or repository, and rerere writes it on ordinary conflicted merges and `git gc`.

**`objects/info/alternates` leaves it.** It names an object directory. It is recorded, with each directory it names, while the objects stay data.

### S9 — The box treats what it shows writable, and leaves alone what it does not

**The rule.**

- A route component the box shows the seat at a writable host path is pinned. If no mount can pin it, and it is not a symlink, the box refuses.
- A component the box does not mount, mounts read-only, or shadows with a private store is neither bound nor refused. The seat cannot change it, and the close check records it anyway.
- A component beneath a read-write declared bind is pinned or refused, never left alone.

**What it replaces.** Decision 0166 ruling 2's refusal of anything outside every mount root, which refused layouts the seat cannot touch. The reported case is a private-common lane's linked-worktree submodule (correctness finding 2). There the box shows the seat only the private store's copy of `worktrees/<name>/modules/<module>`.

### S10 — No bind for a symlink

**Why the bind does nothing.** Mount(2), and so bubblewrap, follows a symlink at a mount's destination. The `--ro-bind lib/.git lib/.git` round 19 emitted therefore landed on its target, and the link stayed movable.

**The fix.** The bind goes. The test name that claimed immovability goes with it. An in-box test asserts that the re-point succeeds and that the close refuses it.

**The one exception.** A configuration-named path that crosses a symlink is pinned at the object it resolves to. Only a git-directory leaf the box binds read-only (`config`, `info/`, and the rest) keeps today's refusal when it is a symlink. U8k holds each leaf to the type the box expects there, and loosening that is no part of this class. Every other symlink on a route is held by the close check.

### S11 — The evidence is a census, a sweep, ordinary work and the reported routes

**What Git is asked.** Both instruments ask Git for its direction: `git rev-parse`, `git config --show-origin`, `git count-objects -v`, and marker programs.

**The census (Linux).** `strace` lists every path Git touches on its routes, found or absent. A path in no class fails the census, naming it. Absent paths matter: Git's probes for files that do not exist yet are the creation routes a seat would use.

**The sweep (Linux and macOS).** It mutates every recorded component, every path Git probed, every name in Git's repository layout, and every `.git` and bare shape in every walked directory. Git is the oracle: whenever Git's answer changes, or a seat's marker program runs, the close must refuse. The sweep is what "not only the ones reported so far" asks for: its mutations are generated from each layout, not hand-picked, and Git, not the test author, says which of them matter.

**Ordinary work.** The binding layouts and ordinary operations show the other side: no ordinary work refuses.

**Tooling precedent.** `strace` is test tooling with precedent: decision 0065 slice two, U6c5c, and `setup-bubblewrap`.

**Why macOS has no census.** It has no `strace`. The sweep runs there with the layout's names in place of the probe list, and the evidence says so.

### S12 — A checkout whose `config` is a symlink keeps the box's refusal

**Today.** git-new-workdir and `repo` checkouts are refused at box build, by the sealed reach that holds `config` to one regular file (U8k).

**What working boxed would take.** Mounting the original repository's object store and refs read-write into the box. That is the shared-refs question decision 0138 answered for linked worktrees with a private store, not a question of this class.

**What this change keeps true.**

- These layouts arm and close clean for unboxed and container seats.
- Their box refusal is unchanged, and named in the guide.
- Boxed support is a follow-up.

**Why that meets the commission.** Its list of layouts that must keep working guards against regressions. Every item on it broke in round 18 or 19, and these broke in the close check, not the box.

### S13 — Outside the class, with reasons

The seven items above are the whole of what the class leaves out. Each is a requirement, so a review that finds a route outside the class can say which item it falls under, or show that it falls under none.

### S14 — Round 19's Low and Info findings

**Fixed, ruling 5 (one home):**

- One resolver for a `.git` entry, a gitfile target, `commondir`, worktree back-pointers, configuration-named paths and alternates, consumed by the pins, the manifest and the box.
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

**Carried: the nested walk's descent into a submodule's ignored trees.** It costs time, not safety: the walk sees more, never less. Using each submodule's own ignore rules would need Git to run inside every submodule at close, which S5 rules out.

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

It supersedes its own rulings 2 and 3 where they claimed a pinned link and a refusal of every out-of-root indirection.

**Its neighbours.** Decisions 0164 and 0165 stay consistent with it.

**Its number.** No new number is taken in this round. Renumbering is the landing's.

### S17 — Object integrity is named, not claimed

**The risk.** A seat that can write a checkout's object store can rewrite an object already in it. Git verifies no object's hash on an ordinary read. So a gate's base could read differently from the base the operator committed.

**Where it stands.** That is data, not direction. The security model already records it, and a private-common lane mounts the shared store read-only.

**Why not here.** It is not this class. It is named so the operator can rule on it as a follow-up to the delta reads.
