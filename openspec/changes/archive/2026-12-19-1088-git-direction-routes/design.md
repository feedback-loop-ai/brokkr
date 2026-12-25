# Design — Protect the routes Git follows for repository direction (#1088)

Status is **proposed** for `2026-12-19-1088-git-direction-routes`. Refs #1088.
Commission `1088b25r2` adopts the proposal and four deltas at
`ff7ffa729f` after `CLARIFY-CLEAR`. The operator directed adoption of
DD1 and DD15 at `0851d13a2b`. The specification now requires their inert
controls. This resolves the earlier return from tasks. D1–D18, Q1–Q158
and DD1–DD27 stand, including DD27's five answers carried from clarify.

## Context

A span covers one effect or sequence step. At arm the engine decides whether
it can observe Git's direction in the current checkout. After the seat's
processes settle, close checks that observation before the engine trusts
another read. The operator can rely on a **clean close** for the next plain
Git command in scope under the recorded environment. A refusal parks the run
and leaves the checkout on disk. Inspect or restore it before running Git.

The production tree, docs, quality baselines and workflows still match
`d089a694b3`. Three facts explain the design.

1. `hands/git/direction/observe.rs:531–585` treats containment under a pinned
   root as proof of traversal and canonicalizes a gitfile target without its
   intermediate path. Roots have skipped subtrees. Several spellings may
   reach one directory at arm and change independently. Conversely, the
   no-follow kind test at lines 249 and 593 descends into a symlinked data
   store, charging ordinary object writes to the manifest.
2. `hands/git.rs:681–725` reduces the listing it receives to a last value.
   Item 87 shows that an included false can mask an own enable with no
   per-worktree file yet. `engine/heads.rs:503–525` arms the checkout before
   the optional container guard. `namespace/workspace.rs:332–348` takes the
   private branch before the common-file check. Each caller needs a current,
   independent check of the actual input it uses.
3. `engine/heads.rs:179–185,408–417,546–568` defaults a pin to unchecked,
   collapses a spawn classification into that state and reports a refusal
   at close. `engine/worktree.rs:211–239` can produce that classification
   on a resolution error. `dispatch.rs:264–282,396–401` starts the attempt
   between two possible arms. `sequence.rs:383` arms each step after start.
   The journal admits different responses on either side of start.

Decisions 0164, 0167 and 0168 are proposed. Their current descriptions of read-only
module configuration and immovable links need revision together. Git rewrites
a module's `config` by lock and rename during an ordinary update (item 58).
A mount at a symlink can cover its target while the link remains replaceable.
The namespace narrows changes during the span. CL3 requires the same close
on both boxed boundaries. An unboxed seat already has the operator's powers
under the 2026-12-18 ruling. Its protection is defence in depth, Medium at most.

### Evidence used in the decisions

The proposal holds the fixture details and versions. Earlier design
observations M1–M8 correspond to these Git 2.53.0 Linux measurements.

| Observation | Proposal | Consequence |
|---|---|---|
| M1 | 57, 66 | Git reads counted pairs, then parameters, then `-c`. Preserve route origins and apply program pins last. |
| M2 | 58 | An initialized module update can replace its configuration inode. An unwritable file location breaks the update. |
| M3 | 59 | The first relative worktree add can change the repository format and extension. Subsequent adds preserve them. |
| M4 | 60 | Git skips a global file denied by permissions. A change to readability matters. Inactive include cycles can arm. |
| M5 | 61 | A linked worktree's alias or hook may export `GIT_DIR`. A direct start avoids refusal 7. |
| M6 | 84, 87 | A repository's own enable controls `config.worktree`. An include cannot cancel it. A worktree row independently proves use. |
| M7 | 85, 90 | Sparse checkout moves `core.worktree`. Whether an update intervened changes later inode behaviour after the remedy. |
| M8 | 86 | A sparse clone can enable the extension itself and use the template's `config.worktree`. |

Decision 0135 and ruling 4 constrain the build. The starting counts are
787, 764 and 752 code lines for `dispatch.rs`, `sequence.rs` and
`worktree.rs`, and 1,925 and 1,748 for `git/tests.rs` and the namespace
workspace tests. Move span setup to its state owner, replace the duplicate
parser and add focused test modules. Measure the 800/2,000 limits with the
ratchet. Keep functions within 100 lines, nesting five, seven parameters and
complexity 15 or the permitted existing baseline. Use parameter objects at
dispatch, preserve documentation and introduce no suppression or clone.

## Goals / Non-Goals

- Record every supported route, including missing destinations, and refuse
  unsupported shapes with typed evidence before launch. Apply the same
  physical, direction and scope comparisons to work and gate spans.
- Keep ordinary Git operations working within CL4's boundary matrix. Measure
  both Git's own observations and the engine's behaviour. DD18 makes the
  namespace exceptions explicit for operator review.
- Keep all effects in Rust above `brokkr-core` and `brokkr-view` and journal
  the decision through existing settlement. Preserve delta admission, the
  evaluator, storage and all frozen bytes (0004, 0005, 0009, 0071 rulings 1, 7).
- Exclude concurrent operator commands during a span, automatic repair,
  introduction of a shared writable store and any guarantee following
  unproven cleanup. D12 and CL7 bound the claim. No new contract, crate,
  agent, policy input or extension interface is needed.

## Decisions

### DD1 — Council decisions

#### Council for `1088b25r2` at `ff7ffa729f`

Both `.forge/design/positions/robustness.md` and
`.forge/design/positions/simplicity.md` judge the tasks return resolved.
I agree. The return concerned MS6 at lines 447 and 532 of `63406321f3`.
The amendment at `ff7ffa729f` covers all three dependencies identified
in the 2026-12-20 design at `0851d13a2b`.

| Owning text | What now supplies the evidence |
|---|---|
| Proposal Q83, review disposition, impact and D14 | Keep historical observations attributed. Prove the edit, selection and read order independently on the two revisions where observable. |
| Class examples, CC2, CC4 and BX writes | Inert settings and content, with separate checks of the selected location, the actual child, the host write or denial and the typed outcome. |
| MS1–MS2, MS4, MS6 and MS7 | Independent controls, at most one change per mutation or completed pair, separate revision results and explicit limits. MS3's census, MS5's operations and MS7's gates still apply. |

I reconcile the remaining claims under decision 0071 as follows.

- **Ownership (simplicity cuts 1–3).** Retire the obsolete handoff and
  use DD3's terminal record for DD9's configuration locations. Keep the
  module boundaries below. Plain Git controls consume DD7's wire readers
  independently of the launcher. DD14 owns the precondition and sequence
  across two questions. DD6 owns temporary comparison state, leaving
  the manifest's methods together. DD4 classifies a single entry while
  DD5 settles charges across readers. Each has a separate invariant and
  test. The proposed file sizes are estimates. The ratchet decides
  (rulings 2–6, 8, 10).
- **Mount order (cut 4).** Combine the compact mask list with robustness's
  final visibility check. The descriptor rewrite consumes the bind table
  and can drop an absent source. DD12 checks the effective order while
  placement is known (rulings 2, 5, 9, 10).
- **Measurements (cut 5).** Adopt direct assertions for named cases
  and reserve snapshots for the sweep. Require robustness's complete
  ordered observations in both. Reject a trace reduced to working
  directory and subcommand. DD15's two file listings share both but
  give different answers. A failed required control also needs its own
  error because collection can complete with a wrong result
  (rulings 2, 3, 5, 6, 8, 9).
- **Scope (cut 6).** Adopt the narrow protocol change in DD7 and retire
  the displaced round 19 paths with their last consumers. Preserve
  robustness's ordered route uses, converged reader sets, single-use
  permits and independent preflights. Keep core and view production
  behaviour unchanged. The commission lists 16 core coverage items
  across four files, including both in `policy.rs`. Cover all in DD16
  (rulings 1–3, 5–10). CL3 defines when a close can be trusted. The
  operator still reviews DD18 and the removal of nested binds.

#### Second council at `63406321f3`

Both members recommended the inert controls adopted in DD15. A selected
path, a successful write, a refusal and a process start are different facts.

| Second council proposal | Disposition and evidence | 0071 rulings |
|---|---|---|
| Simplicity cuts 1 and 8, robustness's independent observations | Combine. Use one test corpus and DD7's parsers. Require both the selected base and evidence for the relevant child. The base stayed identical in the control below. Reject a hooks override on the selection probe because it changed the answer. | 2, 3, 5, 9 |
| Robustness on ordering, failures and settlement | Adopt. A DD7 question counter misses ordinary HEAD and tree reads. DD11 and DD15 use the actual launch sequence and the journal. Incomplete controls fail the measurement. Preserve the checkout warning and DD18's build limitations. | 1–3, 8–10 |
| Simplicity cut 2, four new files | Keep the ownership table. Runtime preflight also uses the index parser, the environment is judged before launch, and independent instruments use the answer readers. The close module owns comparison state. `quality/rs-lines.py` already counts 665 code lines in `pins.rs` and 532 in `observe.rs`. Estimates for combining responsibilities cannot settle the file gate. | 4–6, 10 |
| Cut 3 and robustness's route dependencies | Share one observation per entry and keep ordered uses. Retain DD6's key order. Taking a minimum after scanning all records can observe an unreachable tail or hit a later budget after CC4 already required a stop. No separate arena or error queue is needed. | 2–5, 9 |
| Cut 4 and robustness's reader convergence | Use two checked pending totals over the possible owners, then settle once. Count a record or listing on first insertion only. Retain DD9's fixed point and CC9's final per-owner limits. A late shared reader can change who pays. | 3, 5, 9, 10 |
| Cut 5 and robustness's current observation | Keep the two roles on one private `ArmedSpan<T>`. Two free unit permits would still need DD11's consumption and replacement at resync. Keep the launch object because `run_with_snapshot` already takes seven arguments including the receiver, with the three flags in a tuple. | 2, 4–6, 9, 10 |
| Cut 6, reverse mount lookup | Adopt the reverse lookup in DD12. Reuse emitted binds with their layer and order. A bind-or-mask pair without the layer loses the distinction between an overlay lower and a direct bind. | 2, 5, 10 |
| Cut 7, remove earlier decisions | Retain stable references. The proposal cites DD17 and DD23, the task record cites DD18 and DD24–DD26, and DD24 maps all 23 findings. Keep the mechanism in its owning decision and retire superseded assertions there. | 5, 6 |

Retain the independent decisions at operated arm and both build paths,
the own-file check in DD23 and all five DD27 scenarios. Both positions
preserve the operator's layout rulings and coverage gate.

#### First council at `0e3bb274b7`

The controlling tests are the scenarios in CL (class), CC (close check),
BX (box) and MS (measurement). Ruling numbers below refer to decision 0071.
The five robustness answers are adopted with the qualifications and controls
in DD27. The remaining choices follow the evidence below.

| Council claim | Decision and evidence | Rulings |
|---|---|---|
| Simplicity C1, four new files | Combine by responsibility. Fold single-use helpers into their owner. Keep the boundaries in the table below. The proposed 620-line manifest estimate combines classification, accounting and two different close phases before any measurements. Those have different inputs and invariants. Retire `nested.rs` once its last caller moves. | 4–6, 10 |
| C2, force shared readers first and debit on discovery | Reject. CC9 requires a shared reader arriving **after** both listings to produce the same result. A held budget of 511 cannot absorb the two records even provisionally. A cycle also defeats an ordering of files. Adopt one cached listing per pair and propagate only new reader memberships as robustness proposes (DD5, DD9). Sorted roots can improve repeatability but convey no ownership. | 3, 5, 9, 10 |
| C3, match errors directly and return an optional number | Keep the small projections required by Q92, Q124 and Q137. A number alone loses 0164 kinds and the difference between variable and file evidence. Collapse the mapping into one exhaustive projection, with a borrowed location at the serialization edge. No second diagnostic hierarchy or remedy table (DD10–DD11). | 2, 3, 5, 6, 8 |
| C4, rely on two consecutive calls | Keep a private comparison proof scoped to one manifest's verification. Bind the continuation to its ordered regions as robustness requests. A call to an arbitrary pin with another comparison's proof must be unavailable (DD6). | 2, 6, 9 |
| C5, allow raw paths in base selection | Keep `SpelledPath` at the six base decisions. Q65 has the same file with different relative includes. A canonical argument at this boundary can silently name another valid file. Ordinary filesystem operations still take `&Path` (DD2). | 3, 5 |
| C6, eliminate the third environment copy | Adopt the storage cut. Keep `EngineReadEnv` as a borrowed view applying the existing isolated scrub. Only a judged `ObservedEnv` can build route argv. A second environment snapshot would make the questions disagree (DD7–DD8). | 3, 5, 6 |
| C7, `Result<(), RefusedArm>` and `must_use` | Reject as the launch contract. Handling a result somewhere does not associate it with the body about to launch. Keep single-use effect and step permits together with their dispatch inputs. Consume the old one before snapshot setup. Preserve the two settlement paths both members require (DD11). | 2–6, 9, 10 |
| C8, ordinary and route families with composable fixtures | Adopt the builders and small closed families inside one inventory. Reject reducing census and sweep to representative layouts. MS1, MS3–MS5 require each supported layout and every applicable operation. A refusal-only fixture still has an expectation (DD15). | 2, 5, 9 |
| C9, remove nested mounts and the panel's second arm | Adopt both. M2 requires an equal rewrite to work. A private overlay can hide the host module store. CL3 makes the settled close authoritative. Panel carry consumes the same active pin as other reads. Keep robustness's independent build check, visibility test and settlement limit (DD11–DD12). | 1, 5, 9, 10 |
| C10, give the implementer one current design | Adopt. DD2–DD16 own the mechanisms, DD23 owns the shared file judgement. The earlier visit references point to those decisions and the proposal's evidence. | 5 |
| S1, refuse unreadable configuration everywhere | Reject. M4 and CC6 require recording the unreadable location so a permission change is visible. Outside this narrow case keep typed I/O failure. | 3, 8, 9 |
| S2, merge repository and directory budgets | Reject. CC9's slashed module charges its config and its external hooks route to different owners. Merging them changes when a supported layout parks. | 2, 5, 9 |
| S3, refuse includes of held modules and included relative hooks | Reject. CL4 and Q110 cover retained modules with absolute hooks and external includes. A relative hooks value has a defined base for each live reader. Refuse it only where a later reader has no such base. | 5, 9 |
| S4, filter the Git variable scan by guessed substrings | Reject. D15 needs an independent check for future names. The explicit test inventory forces review of an unfamiliar name without making the production scrub parse it. | 2, 5, 9 |

The earlier councils' route, kind, budget and permission decisions survive
where the corresponding controls still bind. DD12 keeps their removal of
nested mounts, DD18 their three proposed readings and DD23 their widened
0164 check, corrected for Q118–Q120. Superseded alternatives and the original
votes remain available in `0e3bb274b7:openspec/changes/2026-12-19-1088-git-direction-routes/design.md`.

#### Ownership and size

Use private modules under `brokkr-hands/src/hands/git/`. The module owns
the named invariant and the indicated caller consumes it. Use private
visibility within the owner first, `pub(crate)` where needed and public
types only for cross-crate callers. The starting counts from
`quality/rs-lines.py` are 665 in `pins.rs`, 532 in `direction/observe.rs`
and 327 in `direction.rs`. Measure each increment. Keep a type's methods
together and extract state with its invariant if a file outgrows its limit.

| Home | Owned contract and consumer | Rulings |
|---|---|---|
| `route.rs` | Spelling, canonical location, kernel traversal and the small-file reader for pins, observation and store visibility | 3, 5, 8 |
| `env.rs` | Captured Git inputs, one variable classification and the judged command views for both builders | 2, 3, 5 |
| `ask.rs` and `answers.rs` | A bounded tracked launch and its terminal outcome in the first, complete typed wire frames consumed by observation and preflight in the second | 1–3, 8, 10 |
| `index.rs`, replacing the data part of `nested.rs` | A region's index precondition, ordered data queries and path sets. Runtime preflight shares the stage parser in `answers.rs`. | 2, 3, 5, 8 |
| `config_record.rs` | File and base cache, reader propagation and route candidates for the arm | 2, 3, 5, 10 |
| `refusal.rs` | Typed pin errors, decision order and destination coverage for pins and runtime evidence | 2, 5, 8, 10 |
| `direction.rs` and `direction/observe.rs` | Existing manifest owns comparison obligations. One observer builds the records, routes and roots. | 4, 5 |
| `direction/data.rs` and `direction/budget.rs` | Pure scope and kind classification for both walks, then separate ownership and accounting for arm and close | 2, 5, 10 |
| `direction/walk.rs` and `direction/close.rs` | Region frontier and walk scope for discovery, then a short-lived prefix cache and continuation for a single verification | 2–5, 10 |
| Runtime `engine/heads.rs` and `heads/tree.rs` | Current span state and typed evidence at the journal edge, used by dispatch, sequence, settlement and panel carry | 1–5, 8 |
| `namespace/workspace.rs` and `git_binds.rs` | Preflight and operated mounts from sealed inputs. `Namespace` owns the final visibility query. | 2, 5, 10 |
| Protocol `process/tree.rs` and `process/launched.rs` | Preserve the reaped leader's status for Git and the existing harness probe after settlement | 1–3, 5, 6, 8 |
| Test-only `corpus/` and instrument modules | Shared layouts, expectations and operations feed independent observers. Keep tool parsers at the test edge. | 2, 3, 5, 9 |

### DD2 — Spelling, traversal and diagnostic paths

`git/route.rs` serves pins, the manifest, refusal decisions and the two
store checks. Keep non-UTF-8 bytes through lookup, ordering and hashing.
Only display converts to text (rulings 3, 5, 8).

- `SpelledPath` preserves the path Git opened, including components before
  `..`. Construct it from an observed spelling or a path rule with an
  explicit base. Give it no conversion from `CanonicalPath`. For default
  hooks the rule constructs `<common>/hooks`. Relative hooks start at the
  reading region's canonical top. Both remain routes.
- `CanonicalPath::of` is the one constructor for keys and filesystem
  diagnostics. It uses the same component walker as `resolve`. An existing
  target gives its resolved name. A link entry gives its canonical parent
  plus the link name. Absence gives the deepest existing ancestor plus the
  first missing component. For an unsearchable directory stop at that
  directory (Q107). Assert independent expected values in the constructor
  tests, including the macOS `/private/var` spelling. Use the constructor
  for expected locations at all other call sites.
- `NextStepFile::base(read_by: &SpelledPath)` exhaustively handles
  `Gitfile`, `Commondir`, `AdminGitdir`, `Include` and `Worktree` from
  the directory of the file as opened. `Worktree` uses the git directory
  Git entered for its own config. `Alternates` uses the object directory
  holding `info/`. Q65's symlink tests distinguish those bases from the
  directory of a resolved file. Q68's administration back-pointer uses
  this function at arm and when judging a new external worktree.

`resolve(&SpelledPath)` returns a `Route` with its spelling, ordered steps
and a terminal `Resolution`. Visit `/` on absolute routes. Keep a prefix
of `Step::Dir` (canonical location and directory identity) and `Step::Link`
(location and raw link bytes). Expand each link at its parent, restart at
root for an absolute target and process a following `..` at the directory
actually reached. At most 40 link hops are allowed. A nested entry loop
is a refusal 1 candidate. Other loops return typed `ELOOP`. Propagate
other lookup errors except for the explicit terminal cases below.

Encode the terminal choice in `Resolution`. It holds a reached location and
its DD3 identity, a missing step or an unreadable step with its location.
Keep `Missing` and `Unreadable` only as terminal steps. No resolved suffix
can follow either. The caller decides whether that terminal is admissible.
The close replays the spelling and stops at the first differing step
(DD6). Equality of two final directory identities alone cannot test a link
that has changed.

Move `parse_gitfile_target` from `snapshot/git.rs` here. Use it at nested
entries, route observation and back-pointing worktrees. One small-file
reader opens the already resolved file with `O_NOFOLLOW | O_NONBLOCK`,
checks the opened kind and limit, and refuses truncated or failed reads.
Keep a single I/O error constructor with location and cause. Remove the
copies in `nested.rs` and `direction/observe.rs` (D17, CC12).

### DD3 — Keep observations distinct from their uses

A `Record` represents an observation at an entry. Share one such value
per canonical entry for the span. A route keeps **ordered references** to
its observations and its end. A content walk retains the root and scope
that made each record necessary. A reporting key and a budget owner are
two projections of those uses (rulings 2, 3, 5).

| Record | Comparison |
|---|---|
| `Present` | A directory in walked content still exists as a directory. |
| `Identified { dev, ino }` | A route directory, its directory resolution or a git or common directory retains identity. |
| `Regular { digest, executable }` | Equal bytes and executable bit permit lock-and-rename rewrites. |
| `Symlink { link }` | Compare link bytes. Record required targets in their own right. |
| `Special { format, rdev }` | Keep the actual kind and device identifier where applicable. |
| `Absent`, `Unreadable` | Preserve the distinct stopping locations and recheck the condition. |

If one use needs identity and another needs only presence, retain the
stronger fact and both uses. An allowance for one use cannot cancel another.
An unreadable location is a DD9 configuration observation only. A git
directory entry or executable hook that cannot be read refuses as I/O.
Remove `TargetEntry`. It recorded an inode even for a regular target behind
a config link. A byte-preserving rewrite through that link must close clean.

### DD4 — Classify data by scope, name and kind

`direction/data.rs` owns the pure exhaustive decision
`classify(Scope, &OsStr, FileKind) -> Classified`. Reuse DD3's no-follow
metadata conversion. `FileKind` distinguishes directory, regular file,
symlink and `Special(format)`, including the socket/FIFO distinction.
This needs no second metadata read. Look up open names in one CC7 table.
Match closed kinds and scopes exhaustively (rulings 2, 5, 10).

- `Data(DataName)` skips a matching real kind. Directory and file patterns
  are disjoint. Only a socket qualifies at `fsmonitor--daemon.ipc` in
  `Admin` (DD27 scenario 4).
- `DataLink(DataName)` records link bytes and, for a directory target, its
  identity. No bulk contents are walked. `DataLink(Objects)` still starts
  the alternates observation. This keeps large symlinked stores, refs and
  LFS data usable.
- `Record` retains everything else that needs no directory descent. A
  non-data link continues with the name's in-place scope, except in a
  template. `Descend(Scope)` gives each real directory its role.

| Scope | Rule |
|---|---|
| `Admin` | Each git or common root, module root and linked administration directory uses the CC7 table. |
| `Info`, `Lfs` | Only the named direct children qualify. Retain the real LFS parent by presence and direct child kinds for DD6. |
| `Modules`, `Worktrees` | Discover administrative roots under DD13. Ordinary container prefixes remain content. |
| `Store` | A real `objects` gives `Descend(Scope::Store)`. Record the route to `info/alternates` even when absent. Traverse named stores recursively, preserving each route and suppressing repeat expansion of the same store. Skip packs and loose objects. |
| `Whole` | Walk hooks and other ordinary content completely, including link targets. |
| `Template` | Walk the entire tree. A symlink contributes its link alone. Git copies it as written, so DD9 judges the entry before any traversal of its target. |

Remove `Plain`, the wildcard scope fallback and `is_volatile_name`.
Bind `DataName` to the CC7 list in both directions. Check `index` as data
in `Admin` and content in `Template`, the exact store record set with and
without alternates, a template link to a large store, and the IPC kinds.
Keep one module comment tied to the table (Q85, Q114, Q138, ruling 9).

### DD5 — Charge the owner of the record

`direction/budget.rs` replaces `outer_budgets` with `BudgetOwner` and one
`owner_of` function (rulings 2, 3, 5, 10). CC9 gives **each** owner
512 entries and 8 MiB hashed, with 1 MiB per regular file. Reject an
oversized file from metadata before reading it and bound the read as
well. One canonical regular record consumes one entry and its bytes once.
A symlinked data name costs one entry and no hashed bytes. Mere walk
membership costs nothing.

| Owner | Charge |
|---|---|
| `GitDir(path)` | Contents of each distinct administrative root, including the alternates file behind its `objects` link and a held module's own configuration. |
| `HooksOrTemplate(path)` | Contents of a hooks or template directory outside all git directories. Inside one, charge that git directory. |
| `Repository(path)` | Outside records and routes for a repository, including hooks routes, worktree routes and alternates destinations. |
| `SharedConfig` | System, global and command inputs, shared config routes and template selection routes. |

For shared include charges, separate the **record** from the **listing**.
A listing costs one entry and no bytes per distinct (canonical file,
kernel-resolved base) pair. Union the readers of all uses of a record and
of each listing separately. A separately owned content record stays with
that owner. Otherwise use CC9 priority for the include record, components
and listing. Shared or template readership gives `SharedConfig`, then the
least held module gives its `GitDir`, then the least live reader gives
its `Repository`. Compare paths within each group. Neither the order of
arrival nor the comparison order determines the charge.

1. Charge definite records once. For pending includes use two totals,
   entries and bytes. Use first insertion in DD3's records or DD9's
   listing cache to count the record before reading or the pair before
   launch. Check both totals against the combined remaining capacity of
   possible owners from the roots, counting each once. Check arithmetic
   and stop on exhaustion. A single-owner loop cannot borrow unrelated
   capacity. Propagating another reader changes neither total.
2. After DD9 converges, discard the totals and charge pending records
   in canonical order before listings in (file, base) order per owner.
   Settle shared, held and then region charges, each group by path.
   Enforce each owner's own limits. No pending charge can itself authorize
   an arm. Preserve the final owners and listing counts for close.
3. At either stage stop at the crossing key with `DirectionEntryTooLarge`,
   `DirectionManifestBytesTooLarge` or `DirectionManifestTooLarge` as
   applicable. Only an arm projects these to refusal 11.

In Q152 charge `G/modules` and `G/modules/vendor` to `GitDir(G)`, the
root `M` and its linked or regular config, target, external include and
both listings to `GitDir(M)`. Its external hooks route uses `Repository(M)`
and the contents use `HooksOrTemplate(H)`. DD9 tests convergence at the
limit. A single stack for directory depth cannot represent either case.

### DD6 — Compare before asking Git

Keep `DirectionManifest` and its methods in `direction.rs`. Its
`verify` lends the armed records and regions to `direction/close.rs`,
which owns the prefix cache, remaining budgets and continuation for
that verification alone. None survives a return. Keep the physical
entry check and `NearerGit` first in `GitPins::verify_entry`. Preserve
decision 0164's physical inode checks separately from DD3's
regular-file content rule (rulings 2–5, 8, 10).

**Order.** Use one `BTreeMap<CompareKey, Record>` for DD3's observations.
The key is (phase, repository order, record class, canonical path).
Routes keep ordered references to records. No second map of copied
observations is needed. Compare the phases in sequence. In the repository
phase put the operated repository first, then each entry path or the git
directory for a held root. Within one repository use
`Entry < Component < Resolution < Content`. For shared
configuration, additions and scope links only the phase and canonical
path vary. Compare an object at its earliest applicable key and charge
it once.

**Dependencies.** A canonical sort alone could select a stale tail. To
test a record through a route, first establish its armed prefix in traversal
order, caching the component comparisons. At the first divergence make
only that step's armed location eligible for that route. Consult the
cached result at its ordered key. Stop using the former tail, including
its content. An independent route or root still contributes its obligations.
Compare eligible failures by the key above. A prefix lookup cannot charge
later content or let a later error win. Test two spellings of one endpoint,
a re-point with an earlier-sorting former tail, and a competing independent
change (Q150). A set of resolved roots loses the spelling that moved.

| CC4 step | Action and stop condition |
|---|---|
| 1–2 | Compare repository records, then shared records. Carry listing charges without relisting. Charge surviving files at current size. Stop at the first mismatch or limit on that key. |
| 3 | Scan additions under still-reached roots in canonical order using the remaining budgets. Bound stored candidates. A limit stops the scan immediately. Only a completed scan can yield the least disallowed addition, parent before child. |
| 4 | Inspect armed walk directories for replacement by links. A scope-only removal is allowed. |
| Between 4 and 5 | In armed repository order run DD14 for each recorded region, stopping at its first failure. Never discover a new repository by asking it questions during close. |
| 5–7 | Recompute scope under each region's own answers. Check lost eligibility, then refused shapes including links, then new repositories and gitlink key changes at nested entries. Order each group by canonical path. |

**Proof of comparison.** Keep `ComparedClean` as a private zero-sized
success marker for `compare_without_git`. Scope its consumer to the one
`verify` call. The continuation borrows that manifest's ordered regions
before comparison, accepts `&ComparedClean` and obtains its data requests
only from that borrow. Keep construction and consumption private to the
close operation. Expose no API taking a free token and a separately chosen
manifest or pin. The same DD14 routine can still run at arm. No ordinary
read is authorized until step 7 succeeds. A change beside a FIFO ignore
file must produce zero queries (Q60). A marker passed to arbitrary readers
would prove only that some comparison succeeded.

**Allowances.** Keep these as decisions on classified facts. They never
excuse a separate record.

- DD3 allows equal regular and link rewrites. A gitlink may change object
  ID while its key, nested entry and directory remain unchanged. Preserve
  only the keys needed for comparison.
- Allow a first real `lfs` parent only with a real direct `objects` or
  `tmp` directory. Judge extra children and links individually, including
  `lfs/extra`. An empty parent, parent link, removal or change of kind
  gets no allowance (Q143).
- A new real external worktree administration directory must contain
  only data and its two back-pointers. Its `commondir` must resolve to the
  operated common directory. Its `gitdir` must name an external gitfile
  pointing back to that administration directory. Allow a new real
  `worktrees` parent only if all children qualify. For rejected first
  additions name the parent, or the new child beside a sibling (Q147).
- At arm remember which administration entries have no `locked` and an
  absent or empty `gitdir` or a missing target. Compare existing `gitdir`
  bytes without re-reading the external target. Allow removal of eligible
  entries and a real `worktrees` parent only if **all** its original
  children qualify and disappear, including an initially empty parent.
  Apply the allowance before treating missing descendants as changes.
  Replacement and removal with other contents still refuse (Q121, Q135).

Q148's 510-charge fixture overflows on `info/flood/entry-001`. Its earlier
config change wins in a separate combined run. In Q155 a changed existing
held hook is step 1. A previously unrecorded new hook under the same
directory is step 3. A step 2 shared edit wins only against the latter.
Never invent absence records for arbitrary hook names.

### DD7 — Ask Git once per required answer

`git/ask.rs` owns `Question::Route(RouteQuestion)` and
`Question::Engine(EngineQuestion)`, their argv builders and the launch.
`git/answers.rs` owns the frame readers and typed answers. Reuse these
parsers in the instruments. The instruments invoke plain Git separately
(rulings 1–3, 5, 8–10).

| Builder | Required inputs | Uses |
|---|---|---|
| `route_argv` | `ObservedEnv`, entry directory, boundary trust, ceiling at the entry directory's parent, program pins except `core.hooksPath` | Discovery, scoped report, hooks and alternates for each region. File-only questions include held and template files from the operated entry directory. |
| `engine_argv` | `EngineReadEnv`, 0164 pins including `core.hooksPath=/dev/null`, appropriate pinned coordinates or the sealed file | `Data(IndexStage / Ignored)` and `Decision0164(Guard / OwnFile / IncludingFile)`. File checks outside spans need only the host file. |

Start repository discovery in `GitPins::resolve` with `GitDir`. Reuse
the directory answers and the successful DD23 listings in the arm.
Ask `WorktreeList` once on a complete arm, only for the operated repository
and only for refusal 5. Ask `Version` once and `VarGlobal` once where
available. At close the only questions are the DD14 pair per armed region.
At build the only questions are DD12's two common-file listings. Assert
argv, environment, order and counts for every variant. Do not send a
host-global discovery query where a pinned engine read is required.

#### Wire formats

| Question | Asked as | Read as |
|---|---|---|
| `GitDir`, `CommonDir`, `Toplevel`, `HooksPath` | `git rev-parse --path-format=absolute` with one of `--absolute-git-dir`, `--git-common-dir`, `--show-toplevel` or `--git-path hooks` | One process per answer. Strip exactly the last newline and preserve embedded newlines (0164 ruling 3). |
| `ConfigList` | `git config --list --show-origin --show-scope -z` | scope, NUL, origin, NUL, entry |
| `ConfigFile` | `git config --file <f> --no-includes --list -z` | entry |
| `CountObjects` | `git count-objects -v` | lines of `key: value` with an `alternate` value unquoted from Git's C quoting where quoted. Skip other keys |
| `WorktreeList` | `git worktree list --porcelain -z` | attributes each ended by NUL, a worktree ended by an empty one |
| `Version` | `git version` | one line, `git version <major>.<minor>…` |
| `VarGlobal` | `git var GIT_CONFIG_GLOBAL` | one location a line, which refusal 7 keeps unambiguous (DD8) |
| `IndexStage` | `git ls-files --stage -z` | entries of mode, space, object id, space, stage, tab, path, NUL |
| `Ignored` | `git ls-files -z --others --ignored --exclude-standard --directory` | paths each ended by NUL, a directory's with `/` |
| `Decision0164(Guard)` | `git config --show-scope --null --list` | scope, NUL, entry |
| `Decision0164(OwnFile)` | `git config --file <common>/config --no-includes --null --list` | entry |
| `Decision0164(IncludingFile)` | `git config --file <common>/config --includes --null --list` | entry |

Use one configuration entry parser. The listing kind selects the prefix.
Require each prefix field and its terminator. Split each nonempty
NUL-terminated entry at its **first** LF. A nonempty key alone gives
`ConfigValue::Bare`. LF gives `Explicit(bytes)` including empty and
embedded LF values. Empty streams contain no entries. Test adjacent
records, bare, empty, multiline, missing fields and truncated records in
all three framings (Q123, DD27 scenario 2).

`ListedScope` accepts System, Global, Local, Worktree and Command.
`ConfigOrigin` accepts `File(SpelledPath)` and `CommandLine` for Git's
`file:` and `command line:` fields. Preserve raw names and values at the
edge. Return a typed `ConfigListing`, `GitVersion`, `CountObjects`,
`WorktreeList`, directory or location answer, `IndexStage` or `Ignored`.
`Malformed(AnswerShape)` distinguishes `UnknownScope`, `UnknownOrigin`,
`UnparsableVersion`, `IncompleteRecord`, `UnknownLine` and
`UnmatchedCommandKey`. An unknown version cannot select the old-Git path.

#### Launch and outcome

`ask_with` accepts a single `Fn(&Invocation, Limits) -> Ran`. Production
passes `launch_question`. Tests can pass counting or short-limit
launchers, earlier versions, failed reads, a `blob:` origin or other
complete answers. Pin the production constants `GIT_QUESTION_DEADLINE`
(120 seconds) and `GIT_ANSWER_BOUND` (64 MiB). Neither is configurable.

1. Use `brokkr_protocol::process::Launched::question` so the attempt tracker
   owns the session. It is `Launched::spawn` on fewer reads of the process
   table (amended in round 11, see below). Drain both pipes concurrently. Bound stdout by
   detecting the first byte past the limit. Keep the first stderr line for
   display, draining the rest. The box display helper keeps only 262,144
   bytes and cannot supply an answer (Q90).
2. Monitor reader failures, overflow, `exited()` and the deadline together.
   End every started tree via `Launched::end`, including an overrun or
   deadline. Finish the drains under bounded cleanup. Never wait on a pipe
   held by a descendant before ending the tree. Unproven cleanup takes
   precedence, including an outstanding pipe under the existing
   `Unsettled` cases.
3. Return the leader's `ExitStatus` from the successful `try_wait` in
   `process/tree.rs::reap`. Pass it through `tree::end` only after all
   existing settlement checks pass. `Launched::end` returns that
   `Result<ExitStatus, Unsettled>` directly. Its second wait currently
   discards errors and conflates them with signals. The harness probe
   takes `.code()` on success. Preserve the driver's existing cleanup
   result. Question limits and pipe readers stand in `git/bounded.rs`,
   which `ask.rs` and every other engine read share (amended in round 12).
4. `Ran` distinguishes `Exited { status, stdout, first_line }` and
   `Unanswered(Unanswered)`, whose causes include `Deadline`,
   `NotStarted(io::ErrorKind)`, `Unsettled(Unsettled)`,
   `ReadFailed(io::ErrorKind)` and `OverBound`. Preserve
   `ExitStatusKind::Code` and `Signal` separately. `Question::answers`
   accepts status zero and, only for `VarGlobal`, code 1 with empty stdout.
   Parse only whole successful answers. A failed process can emit perfectly
   framed entries (DD27). Preserve the first diagnostic when present.

Map failures once to `Unanswered` (DD10). Report the failing question at
its own stage. The first failure ends observation, including a failed
nested `IndexStage` with a regular file (DD27 scenario 1).

**Process-table reads (round 11).** `Launched::spawn` reads the host's full
process table before the fork, at the kill, at settlement and at most tracker
ticks. The smallest dispatch measured asks 34 questions, so that made a dispatch 7 to
15 times slower. On Linux a question now takes none of those reads while it leaves
nothing behind:

- **Spawn.** `before` is the engine's own children, read under the registry's
  lock, and the leader's start stamp. A process born before the leader is not
  its descendant.
- **End.** The leader is its tree's subreaper and the engine is the next one.
  The kernel moves a dying leader's children to the engine before the exit can
  be observed. So once the leader has exited, whatever is left of the tree is
  under a direct child of the engine. If each child is accounted for, the
  question is over and only its leader is left to reap.
- **Whole reads.** A `children` file skips an entry only when an entry it
  already listed goes. Every listed child's row is therefore read afterwards,
  and a child or thread that went fails the try. After eight failed tries the
  question takes the full reads.
- **Everything else** takes the existing path, with its full reads and kills:
  a child not accounted for, a descendant the tracker saw, a doubted orphan, a
  leader stopped at a deadline or an overrun, a host that refused the
  subreaper or a pidfd, and macOS.

The children only say whether something may be left. They never attribute, so
decision 0099's rule that the snapshot attributes still holds. No answer is
cached and no question was dropped.

**Engine reads outside the direction questions (round 12).** The rules above
held the direction questions alone. Any other engine Git read of a repository a
seat may have written could still meet a FIFO and never return. Each now runs
through `git/bounded.rs`:

- **One runner.** `bounded::run` starts the child as a question, drains both
  pipes, ends the tree and proves it settled, and only then hands bytes on.
  `launch_question`, `bounded_output`, `bounded_output_within` (a smaller
  answer bound, never a larger one) and `bounded_output_with_input` are its
  callers. The two production constants are unchanged and still not
  configurable. An exit code is an answer. A signal, a stall or a failed start
  is not.
- **Input.** A batch is written beside the reads of its answer. A success that
  did not take the whole batch is `InputRefused`, because it answers only part
  of the question. A Git that exits with a failure keeps its own complaint.
- **No answer is not "no repository".** `git_answer` gives the bytes of a
  success, none for any other exit, and `GitPinError::Unanswered` otherwise.
  So `git_facts`, `git_dirs_for`, `drifted` and the identity read return a
  `Result`. One case still reads as none, as before: a Git that never started
  where no `.git` entry stands.
- **One wait an observation.** Every reader stops at its first unanswered
  question. `gate_read` has many readers in one observation, so they share a
  `Questions` latch. The latch lives as long as the observation and holds no
  answer. Separate observations, such as a refused close and the run's anchor
  after it, each wait at most once.
- **An unanswered read refuses with its cause.** A gate's tree is held as its
  `HEAD` is: `heads/tree.rs` keeps the pin's refusal or the unanswered cause
  apart from an answer that is no tree. The first refuses the arm, settles the
  close, or settles the attempt admission had just re-read it for, whose lease
  is then released. The second still closes as an unreadable tree. Beyond a
  gate, `Unanswered` is a case of its own in `GitCandidate`,
  `CandidateReading` and the dispatch refusal of a delta `gate_read`. The fold
  keeps a ship's inputs fail-closed, dirty and drifted, but a row they select
  or miss is no ruling on an unread worktree, so the decision parks with the
  cause. A rule's own park keeps its reason. `phase/entered` still omits a head
  it could not read, as `phase-entered-head.v1` says: the arm after it is what
  refuses.
- **`objects/info/alternates`.** Git from 2.56 opens it in every `rev-parse`.
  `GitPins::resolve`, `resolve_explicit_bare` and `git_dirs_for` refuse one that
  is not a regular file before Git is asked. A file further along the chain it
  names is left to the deadline.
- **Shared doubt.** Two questions that end together can each doubt one orphan,
  and both refused a healthy answer. A question's doubts now end with the
  table read that proves them all gone. A doubt that comes later stands, and a
  driver's doubts are kept.

- **The mark.** More processes ask questions now, and some hold children of
  their own: a dispatcher's drivers, a doctor's probes. On Linux the question's
  leader lowers its hard `RLIMIT_RTTIME` between fork and exec (`mark.rs`).
  Every descendant inherits it, and none can raise it without
  `CAP_SYS_RESOURCE`. A child above the mark is therefore no question's, and a
  question neither ends nor reaps it. A limit that does not read proves
  nothing, so the child is judged as before. A child in the asking process's
  own session is no attempt's either. A question admitted on the full table is
  still a question: what an attempt runs is recorded (`Runs`), never read from
  how it was admitted, and the read before its fork knows what it is admitting.
  Off Linux no process adopts an orphan, so every child is one the asker
  started and none is a question's. The mark tells children apart and
  contains nothing. It narrows round 11's last instant to an engine that
  already runs under the limit.
- **Questions fork beside each other.** One registry lock held each fork and
  exec, so many threads' questions waited for one another. A question now
  holds `FORKING` shared, from its read of the children to its registration.
  Every table read, driver admission, end and stop holds it alone, and so still
  finds every running leader registered. A process that serves no driver no
  longer takes the reaper's lock to spawn.
- **Stop signals.** A process's first question takes only the stop signals
  nothing answers yet. Its first driver takes every one not ignored, as before.
  `hands serve` observes its signals before its first question, and
  `process::stop_and_exit` is the one end of both: live attempts are ended with
  their trees and none other starts, the session's tree is removed, and the
  process exits. `Termination::session` holds the end off while a session is
  made, and the end is held to the exit, so no signal leaves a session tree to
  the next start's reaper.
- **A mounted administrative directory.** A box with a private common store
  shows the store's own `worktrees/<name>` over the worktree's administrative
  directory, whose `commondir` names the store. The pins refused that layout,
  and so every bundle compiled in such a box. It is now a linked worktree's,
  but only while the store's canonical `worktrees/<name>` and the
  administrative directory are one directory, by device and inode. Only a mount
  does that. A symlink, or a second directory of the same layout, is refused as
  before.

The ledger's reads (`brokkr-cli` `ledger.rs`) run through `git_answer` too: a
ship seat runs `brokkr stats ledger`, so one of them can hold a run. The first
refusal is stated in the ledger and nothing more is asked. The operator's other
foreground verbs (`backup`, the folder migration and `recipe add`) keep their
plain reads. They hold no run.

### DD8 — One captured environment and two invocation policies

Capture `GitEnvironment { program, inherited }` at runtime's edge and pass
it with `TreeReads::Git`. Tests supply a private home, command inputs and
program per fixture. A missing executable is testable without changing
process state. `InheritedEnv` retains native names and empty values
(rulings 1–3, 5, 9).

`classify_env` is the one table for `Location(LocationVar)`,
`CommandScope(CommandScopeVar)`, `Direction(DirectionVar)`, `OtherGit`
and `NotGit`. Both `keep_inherited_env` and refusal 7 consume it.
Test all 234 reviewed names against their classes. On Linux CI extract
`GIT_[A-Z0-9_]+` names from the installed Git programs under its exec path.
A name outside the reviewed inventory fails that check for review (D15).

- `ObservedEnv::judge(&InheritedEnv)` runs before filesystem access or
  Git. Reject each of CC2's six direction variables even when empty, and
  validate every nonempty path in `HOME`, `XDG_CONFIG_HOME`,
  `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_SYSTEM`. Reject relative paths,
  dot or parent components and newlines. A tilde inside an absolute
  path stays literal. Choose the first offending name in name order.
  The judged view passes non-Git variables, location variables and
  command scope to the route questions.
- `EngineReadEnv` borrows the same captured inputs for the existing
  `ConfigScope::Isolated` builder. Clear ambient Git settings, isolate
  home and global configuration and retain the existing hardening.
  Keep `HostGlobal` identity operations separate. The two DD7 builders
  cannot substitute one view for the other.
- Git parses command parameters. Match the first `GIT_CONFIG_COUNT`
  command-line origins to `GIT_CONFIG_KEY_<n>` in order, normalizing only
  the section and variable name and preserving subsection bytes. Reject
  mismatches. Remaining command-line **route keys** belong to
  `GIT_CONFIG_PARAMETERS`. Assert the trailing program pins contain no
  route keys, and verify M1's order and effective program settings on
  both hosts. Never implement a second parser for Git's command language.

Use the typed variable name for refusal 7 or a command-origin refusal 8.
A mixed-case key retains the same indexed origin. DD11 keeps its value
out of structured evidence.

### DD9 — Configuration depends on both the spelling and the readers

`git/config_record.rs` owns configuration discovery and its typed refusal
candidates (rulings 2, 3, 5, 8–10). An active-only listing loses conditional
includes. Following every include with a single visited flag loses the
meaning of files that acquire another reader later.

**Roots and locations.** Seed the files named by each scoped listing,
common configurations, file locations and command inputs from DD8.
Compute D5's locations once for all readers, including absent files.

- A set `GIT_CONFIG_GLOBAL` selects just its path, or none if empty.
  Otherwise use `$XDG_CONFIG_HOME/git/config` for a nonempty XDG value,
  falling back to `$HOME/.config/git/config`. Also include `$HOME/.gitconfig`.
  Unset `HOME` drops both home-derived entries. Empty `HOME` roots them at `/`.
- Record a nonempty `GIT_CONFIG_SYSTEM` even when `GIT_CONFIG_NOSYSTEM`
  disables reads. An empty override selects no location. With no override
  include the installation file when Git reports it.

Check global locations with `VarGlobal` on Git 2.42 or later. Report an
older Git with the question unasked. Check the system `/dev/null` record
directly.

Seed both `config` and `config.worktree` for each held module and each
selected template. These files can first be used at activation or creation.
A held administrative directory of an external worktree contributes its
recorded content without becoming a region. Use the one DD7 file question
for regular files by canonical path. Retain the spelling that determines
their relative includes. DD23's operated own-file answer enters the same
cache.

Use the terminal `Record` of each resolved configuration location
directly. A second `ConfigLocation` enum would repeat DD3's kind and
device distinctions. Match the terminal record exhaustively. Only a
readable `Regular` permits a listing. Keep a link as its own step, so
the linked `config` in Q152 still uses the module base. Preserve
directory identity where required and distinguish FIFO, socket and
character device with `rdev` through `Special` (rulings 2, 3, 5).

Treat `EACCES` at a configuration location as `Unreadable` under CC6.
A nonsearchable ancestor uses DD2's terminal form. Keep the separate
fail-closed checks for an unreadable administrative file and the
operated preflight. Other I/O errors remain typed. An active Git read of
an unsuitable location can fail first. A location's kind, removal or
regained readability is observable at close. Assert both `Unreadable`
records and their removal, plus system and global device records (M4,
Q64, Q69, Q77, Q99, Q107).

**Reader propagation.** Use a work queue keyed by (canonical file,
kernel-resolved directory of the opening spelling). `Readers` holds
region toplevels and a set of `Later` values, `Shared`,
`HeldModule(path)` or `Template(path)`. Preserve the own-file role
separately. Sharing an include never makes that file a repository's own
config. Preserve each incoming route even when the pair is cached.

1. For a new pair check DD5's pending totals, cache one file-only listing
   and discover its outgoing edges once, including inactive conditions.
   Keep the route from the actual spelling at which the edge arose.
2. Union incoming memberships. Forward the whole current set on a new
   edge, and only newly added memberships on existing edges. A pair
   propagates each reader once. A repeated pair with no new reader ends
   that expansion. This terminates inactive cycles without an arbitrary
   depth cutoff or unbounded expansion of `d/../` spellings.
3. When a file first acquires `Shared`, apply its template settings and
   enqueue the selected templates' own files, including when a descendant
   was visited before its shared ancestor. Template readership alone never
   selects another template. Resolve relative hooks against the final
   readers. Settle DD5 charges and judge candidates in DD10 order.

**Route decisions from raw values.** Use Git's per-file keys and the
command rows from the scoped listing. Defer unsupported forms to step 4.
An earlier failed question wins.

| Key or role | Route or refusal |
|---|---|
| `include.path` and `includeIf.*.path` | Follow absolute and `~/` paths with the required home, and nonempty relative paths from the file's spelling. `:(optional)inc.cfg` is literal. An inactive bare or empty file value has no usable spelling (DD27 scenario 2). A relative command value has no base even when inactive (Q156). A template's own relative include depends on the future copy. All three unsupported cases give 8. Relative includes inside an absolute included file still use that file's own base. |
| `core.hooksPath` | Follow absolute and home-relative spellings. A relative path resolves from each reading region top only when there is no later reader. Any later reader, an empty value or the optional prefix gives 8. Record `<common>/hooks` by route independently, also for a linked worktree. Traverse its resolution once for that role. |
| Shared `init.templateDir` | Record each explicit absolute or usable home-relative path. Bare leaves the installation default available. Explicit empty disables copying. Neither introduces a configured route. Refuse nonempty relative and optional-prefix forms. A repository-local setting selects no template. |
| `core.worktree` | Follow the region's own common-file value from the git directory Git entered. Record every component including `w` (Q84). A template's own setting gives 8. Included, shared and command values supply no worktree. Activation determines a held module's worktree from data (Q110). DD23 excludes per-worktree overrides. |

Unsupported expansions follow CC2. Keep `%(prefix)/` and unsupported user
home forms as candidates even where Git expands them. An actual query
failure takes precedence (Q108, Q151). A template's own file means either
of its two files. Walk template content in `Scope::Template`. The pure
`decide_template` returns the least canonical prohibited entry. Match
`TemplateEntry` as Symlink anywhere underneath, or Commondir, Alternates
(`objects/info/alternates`), Modules or Worktrees at their fixed locations.
A root `gitdir` remains ordinary content. A link leading **to** the
template is a recorded route. A link **inside** it is copied as written
and refuses without following the target (items 79–83).

**Controls.** Count one listing for the inactive loop at its resolved
base, and independent listings at distinct bases. Run Q126's converging
held and inactive shared includes in both arrival orders, including
delivery of `Shared` after `z/b.cfg` has been visited via `z/a.cfg`.
Assert exact reader sets, recorded template, bytes and one listing per
pair. With 508 other shared and 511 held charges expect 512 shared and
511 held. With 509 other shared charges the `a.cfg` listing fills slot
512 and `z/b.cfg` gives refusal 11. Both files and both listings remain
entirely shared. Mutations that drop a later reader, omit forwarding,
charge first arrival or charge a second listing must each fail (CC9).
Check independent edits to held and template includes and the template
link to a large store. Dropping later roots or following the template
link must change the expected result.

### DD10 — Typed refusals and a deterministic decision

Use `thiserror` for `GitPinError` and `ArmRefusal`. Keep operator text in
`Display` and pin it once per module. Remove `Refused { detail: String }`.
Filesystem causes retain `CanonicalPath` and any relevant typed I/O kind
and errno. No human diagnostic selects behaviour (rulings 2, 3, 5, 8).

`ArmRefusal` carries the numbered causes 1–10 from CC2. The two locations
of a bare shape share cause 3. Use a typed main-worktree reason for 5.
For 7 retain the offending variable and display value. For 8 use
`UnsupportedRoute` with an origin appropriate to its case. Template entries
name the entry. `EmptyHooksPath` can name a file or command origin,
`RelativeCommandInclude` only a command origin, and `BareInclude` and
`EmptyInclude` the file in DD27. Never give other causes optional paths.

| Pin error | Meaning at the reporting edge |
|---|---|
| `Arm(Question { repository, question, cause, diagnostic })` | Refusal 10 after a failed question, including a failed launch. |
| `NonRegularIndex { path }` | Inspection precondition at arm (10) or at close (unnumbered). No launch or synthetic errno. |
| `CloseQuestion { repository, question: DataQuestion, cause, diagnostic }` | Only a failed pinned data question at close, with canonical region top, never an arm number. |
| DD5's three budget variants | Refusal 11 at arm. Preserve the existing close limit evidence. |
| `PrimaryCommonDir`, `WorktreeConfigEnabled`, `UnresolvableEntry` | Distinct decision 0164 errors. Use a closed cause for unusable entries and discovery disagreement. |
| `Unanswered { repository, cause }` | An engine read outside the arm's and the close's own questions gave no answer (round 12). It has no refusal number. |
| Physical, direction and I/O errors | Preserve their own variants. A resolution error, including `NotFound` after discovery, cannot authorize an unchecked launch. |

`Unanswered` carries `Failed(ExitStatusKind)`, `Deadline`, `NotStarted`,
`Unsettled`, `ReadFailed`, `OverBound`, `InputRefused` or
`Malformed(AnswerShape)` with
DD7's typed details. Keep optional first-line text separate.

**Projection.** Introduce `GitPinError::refusal_kind` with its first
production consumer `pin_error_evidence` (group 5). Match exhaustively into
`RefusalKind::Numbered(ArmRefusalKind)`, `Decision0164(Decision0164Kind)`
or explicitly no arm projection for close-only changes and I/O.
`ArmRefusalKind::ALL` includes all eleven kinds, grouping both forms of 10
and all three limits under 11. Its exhaustive `number()` is the only
number mapping. `Decision0164Kind` preserves the three unnumbered reasons.
The corpus and guide test share those projections. The guide alone owns
remedy prose. Match the eleven rows both ways and check the extra 0164
and box expectations separately (Q92, Q137).

**Arm order.** Stop immediately at the first applicable step in CC2.

1. Judge refusal 7 against the inherited variables before any file access
   or Git call. It wins even beside an existing primary `commondir`.
2. Check ancestors for refusal 3, then resolve the pin under decision 0164.
   Start Git discovery with `GitDir`. Every repository arm calls DD23
   inside `GitPins::arm_direction` before the region walk. An unanswered
   prerequisite gives 10 immediately.
3. Finish observation. Process failures and budgets give 10 or 11 as met.
   `HooksPath` asks for the absolute hooks directory. An effective empty
   value fails here. A hook-file query is only a measurement control.
4. Decide candidates by kind in the order **1, 2, 3, 6, 4, 5, 8**, then
   DD23 for other regions and held modules. Within a kind take the least
   canonical path. For 8, command variables follow files and entries in
   Git listing order. Check that `z/.GIT` wins over a bare shape at `a`
   and a template link over a nested extension. Judge 6 only against the
   completed scope.
5. Apply `decide_reported` to the completed record and typed Git report.

For 4 compare a nested top with its entry directory. For 5 use the
operated `WorktreeList` and each in-scope administration `gitdir`. Refuse
a named worktree inside the checkout other than the operated top even
when ignored, missing or prunable. A git or common directory in scope
names no worktree merely by appearing on that list. Apply the unnamed
non-bare main-worktree and own `core.worktree` checks only for an
operated linked worktree (Q54, Q57). Bind the three in-tree main-worktree
cases, plus ordinary nested clones, operated submodules and bare parents'
linked worktrees as positive controls.

For 9, `decide_reported(&Destinations, &GitReport)` is pure. Include only
CC6's git, common, worktree and hooks destinations, configuration file
origins, reported alternates and global locations. Use typed
`DestinationKind` tags and the same canonicalization for both sets.
A report is a constraint on what observation recorded. Never fill a
missing destination by copying the report into the manifest. Extra
observations are permitted. Subtract exact pairs and choose the least
missing path as in DD27 scenario 3. `WorktreeList` has no input here.

### DD11 — Launch only from the current successful arm

Move `arm_observation` to `engine/heads.rs` with `Spans`. It owns the
current effect and step, independent of whether the seat records a gate
head or uses a read-only container guard. Preserve `observed` versus
`checked` and the delayed container baseline after patch publication
(rulings 1–6, 8–10).

**Pin states.** Remove `Default` from `SpanPin`. Keep
`Pinned(Box<PinnedCheckout>)`, `Unchecked(NoRepository)` and
`Refused(RefusedArm)`. Represent an unarmed slot by `None` for both effect
and step, so initial, abandoned and completed step states need no fake
pin. Keep the effect pin for the decision after a clean close. Select
the step while present, including an actually unchecked step. Ending or
abandoning a step clears only its slot. A refused state holds its own
typed error for settlement and cannot select another pin.

After DD8 judgement use one `expected_checkout` walk from the canonical
operated directory. At each level look for a `.git` entry first, then
the bare shape (DD13). Stop at the first entry. A nearer bare shape is
refusal 3 even when operating below it. The only `NoRepository` reasons
are `DirectoryAbsent` at the initial existence check and
`NoRepositoryInAncestors` after a complete negative walk. Keep scripted
test reads separate. A missing executable, failed metadata inspection,
disappearing marker or discovery disagreement is a refusal. Retire
`ArmCheckoutError::{Spawn, Refused}`, the `NotFound` remapping and
`Refused(None)`. Preserve ordinary non-span reads without arming a manifest.

**Launch ownership.** `begin_effect_span` and `begin_step_span` install
their own current result before gate or container reads. Only a pinned or
explicitly unchecked result can yield `Ok(ArmedSpan)`. On refusal take
the typed `RefusedArm` out for the one failing exit. Skip all remaining
start observations. No old pin or permit can stand in for the failed one.

Keep the private, non-`Clone`, non-`Copy` zero-sized `ArmedSpan` marker
specific to the body kind. Use the existing `Dispatch` and `StepAt`
types as the role parameter of `ArmedSpan<T>`. No role registry or
runtime role flag is necessary. Move the marker with its dispatch inputs,
while the corresponding slot in `Spans` owns the only active pin for
that role. Only `heads.rs` can issue it, as part of installing that pin.
The body consumes it exactly once. Make the permitted transitions explicit
in the following call sites.

| Site | State transition | Failure |
|---|---|---|
| `start_dispatch` and `finish_admitted_dispatch` | Carry a successful initial effect arm through `start_admitted` and patch preparation. Replace the flags tuple with the launch parameter object (gate, protection, guard and effect permit). Preserve the existing snapshot preflight error exit without manufacturing a permit. | Before start, `park_refused_arm` uses `Park::ruled` once. No start, build, driver, delta read or settlement follows a refused arm. |
| `run_with_snapshot` | Without a snapshot move the initial permit to `provisioned_body`. With a snapshot consume it **before** `snapshot_and_resync`. On successful resync replace the effect pin and permit via `arm_observation`, then `verify_armed_delta_head`, then body. | Preserve setup failure on snapshot or resync error. A refused second arm returns immediately through `settle_refused_arm`. |
| `sequence_step` | Arm a fresh step. Perform any gate checks with that pin and consume only its step permit at the match dispatching single, panel or dialect bodies. Keep the enclosing effect pin intact. | Use the same post-start helper and return `StepVerdict::Ended`. No next step or second settlement. |
| `execute_panel` and `panel_step` | `PanelSpan::open_under` reads the active span's checkout for carry. Borrow again at close, so no reference across mutable dispatch or second independent arm is needed. Handle the explicit no-repository case separately. | No member launches on a refused arm. Drop `arm_pinned_checkout_result`, its obsolete doc link and the panel's separate refusal state. |

**Close and settlement.** Run the DD6 check at the first transition back
from a settled attempt to a host read. Include panel carry end readings,
step settlement, any private promotion needing the host, gate head and
tree reads and subsequent decision reads. In particular
`panel.rs` and `sequence.rs` call `close_under` before the later verdict
check. Feed them the same active observation. A failing check must stop
before either carry reader can retry, lose the typed cause or fall back
to fresh discovery. Retain the checked result through that settlement.
Never cache a clean verdict across a body launch, checkout-changing
operation or re-arm. Preserve physical revalidation on later ordinary
reads. A step's comparison cannot discharge the enclosing effect.

After start, `settle_refused_arm` calls `append_gate_defect` once for the
in-flight attempt. A failed close uses that same indeterminate path with
close evidence. Preserve existing cleanup and private-store disposition.
Write `EffectIndeterminate` with `GATE-CHANGED-TREE`, a space and compact
evidence in a quiet fixture. The fold parks with the same structured
evidence. `fold/relation.rs` forbids `RunParked` while in flight. Replay
runs no Git. CL3 requires proof the seat's process tree ended. If cleanup
is unproven, keep the indeterminate outcome and any observed defect. A
subsequent release supplies no retrospective clean claim.

**Encoding.** At the runtime edge, `pin_error_evidence` takes
`ObservationStage::Arm` or `Close`. Re-arming after start is still an arm.
Project typed `TreeEvidence` once into the existing opaque reason. No
event field, core admission rule or replay parser changes.

- `ArmRefused { arm_refused, cause }` uses a borrowed `RefusalLocation` at
  the serialization edge. Encode a canonical path in the existing display
  form, or only `{"variable":"<name>"}` for a variable. Never serialize
  the value, a placeholder path or a null location.
- `ArmCause` is a numbered refusal, `Decision0164 { kind }`
  (`primary-commondir`, `worktree-config-enabled` or `unresolvable-entry`)
  or `Resolution { errno }`. For 10 include either the question fields
  or just `"precondition":"non-regular-index"` beside the number. Project
  all three arm limits to 11.
- A single serialize-only `QuestionEvidence` encodes stable kebab-case
  question names, typed outcomes including code versus signal and an
  optional first diagnostic line. Flatten it into the numbered arm cause
  or the cause of `CloseQuestion { close_question, cause }`. The latter
  names the canonical region top, with no number.
- A read outside the direction questions that got no answer, in practice a
  gate's `HEAD` or its tracked tree, is `{"arm_refused":<path>,"cause":{"unanswered":<cause>}}` at
  arm and `{"close_unanswered":<path>,"cause":<cause>}` at close (round 12). It
  names no question and no number.
- Use `NonRegularIndex { non_regular_index }` at close. Retain
  `DirectionChanged`, `DirectionManifestTooLarge` for all three close
  limits, `EntryChanged` and `NearerGit`. No conversion by message text,
  debug formatting or generic end-unreadable fallback.

**Controls.** Through `Engine::drive` assert CC10's complete initial and
post-start records, DD15's launch trace and replay. In the two-step case fail
route questions only after step one leaves an external marker. That
step's two data questions still succeed. In verify fail only the second
arm after successful resync. Expect two arms, one start, zero post-resync
delta checks, zero body launches and one indeterminate settlement.
A successful control checks the new head and one launch. Bind with a
compiling mutation that bypasses re-arm using the initial success.
Check the panel paths with one arm per span and an invalid closing index
with no subsequent carry Git read. The unguarded namespace work control
for Q119 must park with no build, while the disabled control reaches
dispatch.

### DD12 — The namespace pins only operated objects

The namespace uses its existing ordered builder, sealed handles (U8k)
and private-store isolation (0138). The close applies equally to
namespace and container spans. The operator's plain Git during a span
is outside that guarantee (CL3, rulings 1, 2, 5, 9, 10).

**Independent preflight.** In `namespace/workspace.rs::git` check the
primary marker even without sealed Git metadata. Preserve the ordinary
no-metadata path and `ScopeRefusal::MissingGitMetadata` for a private
store without it. With metadata, run `refuse_unsafe_git_at_arm` once on
the sealed git and common directories **before** dispatching to
`git_private` or ordinary mounts. Move `MissingGitMetadata` into this
preflight. Pass the checked `&crate::hands_data::Git` to `git_private`
in place of `&Sealed`. Ordinary mounts use the same checked borrow.
Run this preflight for every build, including `brokkr exec` and doctor
without an engine arm.

Check for a primary `commondir` without Git. Apply DD23 to the host common
`config` that `git_private` binds. Use `Decision0164(OwnFile)` then
`Decision0164(IncludingFile)` with the DD7 deadline for each. Stop on
either enable or unanswered listing. Return
`GitArmRefusal::WorktreeConfigEnabled` or
`ConfigUnanswered { path, listing, cause }` at the canonical host file.
Never substitute the staged store or the arm's answer. Direct builds
with both store choices must cover masked and bare enables, a last
included enable alone, clean controls and timeouts at each listing.
The first timeout leaves zero launches of the second. Keep
`PrimaryCommonDir` and the sealed symlink-leaf refusal distinct.

**Mount contract.** Emit only from the sealed operated reach. For every
host-writable view (worktree, mounted common and declared read-write
binds), self-bind the existing real parent chain outermost first.
Keep an outside common mount below the worktree entry pins when it
contains the worktree. Preserve the private path's own overlay order.

- Self-bind the real `.git` directory read-write or the regular gitfile
  read-only. Self-bind the git and common directories it names inside
  the worktree. Retain the read-only existing `config`, `config.worktree`,
  `commondir`, `gitdir`, `info/` and
  `worktrees/*/{commondir,config.worktree,gitdir}` beneath their sealed
  handles. Keep the 0138 private mounts and trusted substitutions.
- Apply the same no-follow real-directory check to the hooks tmpfs on
  either path. For default hooks use the common directory. Mount only
  where the destination and its components are real directories.
  Neither an absent path nor a link authorizes creation of a host path.
  Preserve the final sealed-handle confirmation.
- Remove `bind_modules`, nested entry and directory binds,
  `nested_git_mounts`, `discover_nested_git`, `MountRoots` and
  `NestedGitOutsideWorktree`. Remove redundant wrappers and aliases in
  D17. No build-time region discovery or repetition of refusals 1–11.
  A later call can see the seat's own changes. DD6 still checks them
  before accepting a close. Keeping only some nested mounts would still
  let tree discovery choose mounts and duplicate the region walk.

**Visibility.** In `Workspace::finished` check the final plan at the
handoff to `Namespace::held`, after destination admission and opening
the sources. Do this before `held.rs::descriptors` consumes `binds`.
Share its placement decision. Skip a dropped optional mount and preserve
the refusal for an unopened overlay lower. A planned but absent source
cannot supply the store or hide an earlier mount.

Use `Namespace::shows` for the path Git would use inside the box.
Keep `Bind.at`, `host`, `target` and `Layer` from `mount` and `overlay`. In
`covered.rs`, record only the additional `(argv position, target)` pairs
for masks. Record them at emission after `admits` succeeds in `made`
(tmpfs, proc and dev) and `mask`. A directory creation hides nothing.
Masks have no source for the descriptor rewrite or server inventory.
This avoids a new `Layer` variant, a merged table and an argv parser.

Find the last effective bind and the last mask covering the requested
box path by component prefix, scanning each list backwards. The greater
position wins. A winning mask or no covering bind means hidden. For a
winning bind map the suffix back to its host source and require the
intended object. An unrelated destination cannot satisfy the check.
Count an overlay lower only where it supplies the path. Upper writes
do not make the host writable. A read-only mapping can serve an alternate.
Test a bind, a later covering mask and a still later visible rebind,
including a dropped optional rebind and an intervening directory creation.

Use DD2 on the operated git and common stores only. An `objects` or
`refs` link to a directory no mapping supplies gives `StoreNotShown`
naming the **link**. For recursive alternates follow the actual object
directory, including the host objects behind the private store. An
existing directory hidden from the box gives `AlternateNotShown` naming
the **directory**. Leave an absent alternate to Git. Never infer that
a host prefix guarantees final visibility. Test a read-only mirror bind,
its absence, a later shadow and a further alternate through a private
store. Do not mount another repository to satisfy the check (BX8).

**Operational costs.** Keep pinned leaves in stale administration
directories. Check that boxed `git gc` succeeds and leaves their bytes
and inodes unchanged. For a linked worktree's initialized module the
private store's `copy_worktree_admin` supplies the private copy beneath
the mounted administration directory. Prove `git -C lib status` and
ordinary updates in the real box, with the host module unchanged.
A host module hidden by this mapping gives no nested store refusal.
Keep DD15's mount preconditions separate from these command outcomes.

### DD13 — Discover roots separately from region membership

`direction/walk.rs` owns the region frontier. Start at the pinned
toplevel even when the working directory is below it. Reuse
`snapshot::walk_workspace` with a skip decision from each region's own
DD14 answers. A region enters its own top and directories that are
tracked, contain tracked paths or are not ignored. Skip the operated git
and common directories. Never descend a worktree link or a `.git` entry.
A nested marker ends the parent region there. Resolve it once, recording
a refusal 1 candidate if no usable directory with `HEAD` exists. Only a
valid entry supplies another region. A held module or external linked
administration directory has no region (CL5, rulings 2, 3, 5, 10).

- Keep walk scope as a `BTreeSet<CanonicalPath>`. Inspect entries,
  including ignored links in entered directories, before pruning.
  Collect alternate `.git` spellings (ASCII case and Git's HFS test),
  bare shapes and links. The bare shape is `HEAD` with either
  `objects` and `refs` together or `commondir` in a directory with no
  `.git` entry. Share that predicate with DD11. Refusal 6 compares a
  non-entry link's in-checkout directory destination with the final
  scope. An ignored directory is still outside that scope.
- One `Observer` builds the manifest. Expand content by canonical
  directory **and semantic scope**, preserving all incoming paths.
  Use a single root identity per canonical git directory. A prior
  `Store` visit or containment under a root proves nothing about an
  independent `Admin` obligation beneath skipped data. Keep linked
  `modules`, `worktrees` and `info` roles when walking their targets.
- At each `Modules` prefix inspect `HEAD` without following it. A regular
  file or link makes the directory an `Admin` root under its own budget.
  A missing marker or directory named `HEAD` leaves a prefix under the
  enclosing owner. Retain special entries as records. Propagate
  inspection errors other than absence. Repeat under the root's own
  `modules`. The kind or absence of `config` cannot decide this (Q152).
  Remove the regular-pair predicate and its box wrapper when the last
  box caller goes. Keep the metadata-error control.
- Convert each `SnapshotError` in `nested_git_paths` by variant when the
  old `GitPinError::Refused` constructors move. Preserve typed pin,
  directory, file, extension and I/O failures. Never decide via a
  wildcard or a rendered message (Q139, ruling 8).

### DD14 — One index precondition and two data questions

Move the data part of `nested.rs` to `git/index.rs`. Inspect the
region's index without following links at arm and after DD6 step 4 at
close. Absence or a regular file permits the pair. Another observed kind
gives `NonRegularIndex` at the canonical entry before either command.
A metadata error stays an I/O failure. Check zero data launches for the
failing observation alone. A successful preceding arm has its own calls.

Ask `IndexStage` then `Ignored` with that region's pinned directories under
DD7's isolated builder. A stage failure cannot supply empty path sets.
Only a complete parsed answer allows the next question. Keep tracked
paths and gitlink keys from DD7's one stage parser in `answers.rs`.
Runtime's `preflight_pinned_tree` consumes that parser directly in place
of `worktree.rs`'s duplicate. It needs no region walk or ignored query.
Parse the stage framing without retaining unused object IDs. Include
empty ignored directories by omitting `--no-empty-directory`. Supply
each region only its own results. Apply DD10 at the first failure,
including the FIFO ignore-file deadline after a successful stage query
and DD27's regular invalid index (rulings 2, 3, 5, 8, 9).

### DD15 — One corpus, independent measurements

Use `hands/git/corpus/` under `cfg(any(test, feature = "test-support"))`.
Enable the existing feature on the runtime dev-dependency as drivers
already do. Share builders across pins, engine and namespace tests.
Keep the shipped library and normal API snapshots free of test support.
Give each layout a disposable root `F` outside any enclosing repository,
an isolated home and explicit Git environment. Require plain `git status`
to succeed for every supported layout (rulings 2, 3, 5, 6, 9, 10).

**Inventory.** Keep `Layout::ALL` as the exhaustive inventory, with
`Ordinary`, `Route` and `Refusal` families parameterized by the cases
of MS1. The files `ordinary.rs`, `routes.rs` and `refused.rs` compose
the same builders. Parameterize origins, value forms, initial states
and siblings. No universal match on dozens of individual test names.
A stable case identity includes the parameters. A builder emits
independent expected roots and discovery starts before the arm runs.

- `expect(layout, boundary)` returns `Arms`, `RefusedAtArm(RefusalKind)`
  or `BoxRefused(BoxRefusal)`. Every layout has an expectation for every
  boundary. `BoxRefusal` identifies the symlinked leaf, unseen store
  or unseen alternate. Direct build tests also exercise decision 0164
  independently. DD18 gives the boundary distinctions.
- `operations(layout, boundary)` in `operations.rs` supplies one
  applicability table. Check every supported case has applicable work
  and no duplicate identity. Keep regression assertions on the same
  builders. A supported route case participates even if it is outside
  the commission's ordinary list. An arm refusal supplies no clean
  observation for the census or sweep. A namespace refusal leaves the
  unboxed case in both.
- Require a fixture for each `ArmRefusalKind` except 9, including 11.
  Assert concrete variants and canonical locations through the pins
  and no driver launch and exact park evidence through `Engine::drive`.
  Test 9 at its pure decision (DD27). Count actual launches, including
  the post-start cases of DD11.

#### Independent inert controls (MS1, MS2, MS4, MS6)

Use one test-only observer in the shared corpus. The production resolver
cannot supply its expected paths. The two independent checks are what
plain Git selects on a disposable control and what Brokkr permits on the
measured span. A final refusal alone says nothing about an earlier read
(0071 rulings 1–3, 5, 6, 8–10).

Build the control and span separately from the same case. Check their
initial entries, configuration, working directories and store state.
Use each copy's absolute paths for its own assertions. When comparing
copies, substitute only the fixture root in declared paths. Preserve
spelling, aliases, raw origins and order. Collect the clean control
before mutation. After settlement repeat the inert edit on an independent
copy. **Never run follow-up Git on a refused checkout.** For an arm or
build refusal exercise plain Git separately, with no body or close.

Use a distinct harmless `fixture.observation` value for each configuration
case, valid data for files with a prescribed format, and non-executable
regular files (0644) for content. Never install a fixture command, hook
program or external filesystem monitor through Git direction. Test a
mode-only change separately by comparing filesystem records without
a Git consumer. Keep installed Git helpers, MS5's real LFS filter and
built-in FSMonitor, driver launch signals and CL3 settlement tests
independent of these inputs.

Freeze the builder's ordered expectations before arm, separately for
each revision, instrument and copy. Within each, identify an observation
by parameterized case, boundary, phase, absolute start spelling, operation,
occurrence and question or relative entry. Assign occurrences in the plan
before collection. Derive new-start obligations from the planned change.
Check the full sequence, including multiplicity. Fail on the first missing,
extra, duplicate, reordered or substituted key. Sorting or overwriting by
key can conceal a missing repeated call (MS1, ruling 9).

The shared probes return variants of a test-only `Observation` enum.
Match them exhaustively at collection and comparison. Parse Git's
answers once with DD7. Keep CC6's operated-only and version-dependent
scopes.
MS2, BX7, Q83 and Q155 can assert the planned sequence and its typed values
directly. Only MS4 needs a `ControlSnapshot` to hold a complete observation
sequence for comparison across arbitrary mutations. A direct test still
fails if it omits a planned observation.

| Fact | Required independent observation |
|---|---|
| Selection | Ask plain Git at the declared start for git, common, worktree and hooks directories, configuration locations and alternates as applicable. Preserve each absolute answer and separately check the intended destination. Compare only locations in the worktree list and alternate rows in object counts. |
| Configuration | Compare ordered scope, origin, key and typed value for route keys and the fixture key. Check the raw origin and, for file rows, its location from this start. Keep duplicates, bare and empty forms. For conditional inputs compare the declared inactive and active states. |
| Selected entry | Use Git's selected base and a predeclared relative name. Inspect without following the last component. Assert absence or the exact kind, mode and bytes for a file, or link bytes and independently checked destination for a link. Inspect only relevant fixture content within `F`. |
| Creation | Prove absence first. Require success on the clean control, the new git directory, copied bytes and mode under the child's umask or exact link text resolved from the copy, and the applicable directory and configuration answers. |
| Activation | Check store identity before and after within each copy. Require successful activation on the clean control, module top and store selection, own and included origins and values, hooks base and the individual entry. A new store cannot prove retention. |

Selection uses plain Git under the fixture environment. Substituting
engine pins on that query would mask the location being tested. Test
the engine's pins separately by exact argv, environment, scope order
and effective values with inert inputs (M1). Inspect selected content
even if the directory answer stays equal. Comparing every edited file
would incorrectly count an unused sample as a selection change.

**Git observations at `0851d13a2b`.** The previous design visit used
disposable Linux fixtures with Git 2.53.0, private homes and system
configuration disabled. These measurements cover plain Git alone.

- Adding `fixture-only` at mode 0644 left the hooks answer
  `F/repo/tools/hooks` and the scoped listing unchanged. Querying with
  the engine's hooks override instead returned `/dev/null`.
- A local `fixture.observation` from `file:.git/config` changed from
  `arm` to `close`. The following local row from
  `file:F/repo/fixture.cfg` stayed `other`. Checking just the last value
  would miss the first change. The raw first origin was relative.
- A fresh sparse clone copied `fixture-info` and reported the inert
  value `sparse` with scope `worktree` and origin
  `file:.git/config.worktree`. Separately, a fresh module acquired
  `fixture-info` during initialization. A deinitialized module retained
  its store inode and reactivated without acquiring that file. Both
  reported the expected module top.

**Git observations for `1088b25r2`.** On Linux with Git 2.53.0,
isolated homes and system configuration disabled, I repeated the fixed
hooks base, override and earlier-row checks above. Two further checks
show why the trace and the origin spelling matter.

- From one directory, `git config --file <config>` returned one
  `fixture.observation` row with `--no-includes` and two with
  `--includes`. Keeping just the directory and verb would hide a
  substitution between the two listings.
- I reactivated `vendor/lib` on four independent copies. For each
  configuration form (regular and linked), I edited the include in one
  copy and added a mode-0644 `post-checkout` in the other. All four
  retained the store. I verified the module top, hooks base and child
  state. With `M = R/.git/modules/vendor/lib`, Git reported
  `file:M/config` and `file:M/../../../../tools/x.cfg` in order in
  both forms. The first resolved to `F/saved.cfg` in the linked case.
  The include still resolved to `R/tools/x.cfg`. Both values matched.

These are controls for plain Git. The pin, engine and box results still
require independent measurements.

#### Enforcement and launch counts (CC3–CC5, CC10, BX7, MS6)

At pin level count typed invocations at `ask_with`. That count cannot
see ordinary gate HEAD reads in `worktree.rs::git_head_pinned_trust` or
host and private reads in `heads/tree.rs`. Route all those readers through
DD8's supplied Git program in tests. Use the existing test driver and
build records to identify phase boundaries and body starts independently
of Git. Keep the recorder outside the checkout and inaccessible to the
boxed seat. Separate setup and plain controls from engine calls.

Use a small test launcher for the supplied program. Preserve the working
directory, complete argument boundaries and relevant pinned coordinates
in length-delimited records. Decode once. Match the ordered calls to the
planned phase, region, operation and occurrence using those boundaries and
the driver and build events. Keep exact arguments for calls that share a
verb. No second command grammar or production journal field is needed.
Require matched clean runs with real gate HEAD, host tree and private
tree reads. Dropping any one of these must lose its expected call.

Compare the exact prefix and first stopping cause. Count attempts at
the launch call and starts at the supplied program. With the program
missing, require one attempted spawn, typed `NotStarted` and zero starts.
Silence alone proves neither. A broken recorder, missing record, unknown
call or truncated frame fails measurement. Check the typed pin or build
error and canonical location or variable before DD11's complete CC3 and
CC10 event sequences. For a refusal after attempt start in a quiet run
require one `EffectIndeterminate`, no in-flight `RunParked` or intervening
success, then one ruled park with the same evidence. Replay reproduces
the park with zero Git calls. Add no production hook.

| Stopping point | Required evidence |
|---|---|
| Initial arm | One ruled park with arm evidence. Zero attempt starts, builds, bodies, closes and indeterminate settlements. Keep refusal 9's pure test in DD27. |
| Standalone namespace preflight | Exercise both stores directly without an engine arm. Require the exact DD12 cause and listing counts, zero bodies. A masked own enable stops after one own listing and zero include-aware listings. |
| Step or verify re-arm | Count earlier work separately. Require one in-flight settlement with arm evidence and the same park on replay. No refused body, later delta check or second settlement. Verify has exactly two arms and one attempt start. |
| Early close divergence | After the body settles, zero close Git launches, carry reads, ordinary reads and promotions. One `EffectIndeterminate` with exact close evidence followed by one ruled park. Replay yields the same park. |
| Close data failure | Require the ordered DD14 prefix and no later call. A rejected index kind has zero data launches for that region. An unsuccessful question retains its own outcome. |

For allowed writes establish the precondition, success and actual host
bytes and mode or link text and destination before crediting detection.
For a blocked write require the expected in-box entry, actual denial
and unchanged host state. Keep the host assertion separate from the
independent selection control.

#### Scenario — Nested configuration changes (Q83)

**When** the nested git directory or common mirror is under the ignored
directory, run both `ContainsWork` and `AllGate` cases. **Then** through
the pins require a successful arm, the exact inert edit and
`GitPinError::DirectionChanged` at the canonical nested or common
`config`. Through `Engine::drive` require one body, the same host edit,
`{"direction_changed":"<canonical edited file>"}` and the early-close
trace, settlement and replay above. On the separate control from the
module top check the git, common and worktree directories and the changed
row's scope, raw origin, resolved file and value. The visible variants
still give refusal 3 before launch.

Replace both superproject marker assertions in
`engine/gate_head_tests.rs:1485–1598`. Neither absence of a file nor
a later execution can prove how many reads preceded the refusal.
Omitting the comparison must lose the exact refusal. Dropping the
earlier origin or the successful control's HEAD read must fail the
corresponding observation assertion. Verify the effective
`core.fsmonitor=false` pin separately under MS2. An early refusal
cannot exercise a later engine read.

#### Scenario — Selected content and retained stores (Q110, Q131, Q152, Q155)

**When** a held module has an existing absolute hooks directory, change
the included `tools/x.cfg` and add a non-executable `post-checkout` in
separate runs. **Then** require exact host bytes and refusal at the
include in step 1 or the new file in step 3 through pins, unboxed work
and the Linux box. Exercise both configuration spellings of the slashed
module. On each independent activation control require the retained
store, module top, own and included origins and values, selected hooks
base and child. Verify the changed row from the include or the transition
from absence to the declared bytes under the same base. For the linked
configuration check that the link survives.

Keep DD6's competing shared edit in both initial states. Dropping the
held reader, checking only the directory or treating a new child as an
existing record must each lose its specific assertion.

#### Host behaviour and baseline (MS2, MS6)

Use `git/tests/git_behaviour.rs` for the selection, parsing and copy
facts behind M1–M8, items 87–99 and DD27. Print the host and Git version.
Historical reports of execution remain attributed to the proposal
visits and round 19 reviewers. For item 61 supply `GIT_DIR` directly
for the reported main and linked cases. Assert refusal 7 and its removal
when unset. Give every potentially blocking probe on either revision
its own deadline, including builds, pin checks and controls.

| Case | Required distinctions |
|---|---|
| Q98, Q150 (`R = F/repo`) | On both revisions require a successful arm and unchanged close for the external layout. In a fresh span change only `R/mods`. Check the exact link, intact stores and unchanged gitfile. From `R/lib` on the controls verify both git and common selections move from `F/old/lib` to `F/new/lib` with their respective configuration origins and values. The old diagnostic at `F/old/lib` is a prediction. Require canonical `R/mods` on the new code even with endpoint checks intact. |
| In-tree routes and edited gitfile | Recheck the old reported clean close with inert data. On the new code require refusal 6 at arm in both in-tree link cases, with no body or close. A separate rewrite of `lib/.git` after arm must refuse at that file on both revisions. |
| Q61, Q84, Q104, Q111 | Check worktree and hooks selection, including default and conditional locations, and relevant entry facts. For templates check copied data. Verify each component independently even when the printed path stays fixed. Keep exact refusals at `w`, `.hk`, `.hk2`, `.hk3` and `tl` for the armable cases. |
| Q58, Q63, Q110, Q114, Q122 | Start module creation with an uninitialized gitlink and absent store. Check the new file and copied link at the destination and resolve the link from the copy. Retained activation copies neither fresh entry. Check relative hooks and their inert child at the actual module top, including a moved gitlink and a fetched file on creation. Keep the arm refusals for unsupported settings and template entries. |
| Q105 | Check the old unchecked arm, body start and inert write separately from bare discovery, hooks selection and the selected entry. On the new code require refusal 3 at the bare ancestor before Git. |
| DD23 | Prove the sparse clone reads the copied per-worktree configuration by a `worktree` row and the expected included origin and inert value. Omitting the template's second listing must lose the close refusal on its include. |
| Q106, Q128 | Record an absolute home containing a literal tilde as a preserved success. Assert the new canonical location and make a compiling mutation lose it. |

Apply the same inert cases on `d089a694b3` and implementation head through
the public behaviours each exposes. For every reported route keep separate
records of revision, host, Git version, starting state, operations attempted,
control results, actual verdict and exact location. Record disagreements
with predictions, including an unexpected earlier stop. In particular
measure the old `.hk2` and `.hk3` closes independently. Separate changed
verdicts, changed paths, preserved results, new internal assertions and
pending observations. Never manufacture an old result from source or
from a newer API. Apply DD16 even to preserved successes.

#### Linux census (MS3)

`git/tests/census.rs` schedules the full MS3 command set, including
external `git init` and all final route observations. Collect a complete
`strace -f` of each scheduled process tree between arm and clean close.
An unavailable tracer fails required boundary evidence.

1. Union the builder's expected starts with actual walk and link starts
   by absolute spelling. Require an independent expectation for every
   start. Preserve the full `src/.git` probe when testing a dropped
   tracked `src`. Only a predeclared outside link can give negative
   discovery. Require successful entry, missing target probe, no ancestor
   repository, exit 128 and empty stdout in that case.
2. Require the exact (layout, start, operation) set, terminal statuses
   and independent postconditions, including the new commit, switch to
   `refs/heads/census` at that commit and copied template. Ask CC6 again
   for every region with the appropriate operated and version-dependent
   queries. Require the newly active hooks destination. No arm answer
   can fill a hole in the final report.
3. Parse file and process events once. Pair split calls per process,
   reconcile interleaved child creation, track cwd, descriptors and
   images across fork and exec, and check every terminal record against
   collection. Require complete traces before judging paths. Use MS3's
   first matching class for each found or missing path. Check route
   obligations, non-data administrative content and required discovery
   probes against actual coverage. Account for other worktree and
   outside paths separately. Neither missing starts nor missing events
   can shrink the required set.
4. Judge successful execs separately by resolved image and lineage.
   Require installed Git, the specific reviewed installed-script utility
   and uninterrupted interpreter lineage, or recorded hook or configured
   invocation ancestry. An intervening exec ends script lineage. A nested
   Git binary gets a fresh classification. Failed execs supply probes
   only. Test the three foreign substitutions as inputs to the pure
   classifier. An incomplete census supplies no probe list to MS4.

Bind the census by removing an intermediate link, template recording,
tracked start, successful switch, final hooks answer or child trace one
at a time. Assert the precise missing path or failed schedule key.

#### Independent sweep (MS4)

`git/tests/sweep.rs` works on both hosts. Plan from records, eligible
walk entries, fixed creations, and on Linux the completed census probes.
Apply MS4's exact representative groups. No further sampling.

1. Check every destination, parent, rename, restoration, command write
   and content inspection against the strict interior of its own `F`.
   Keep external read-only route facts in the inventory. Resolve missing tails
   from the deepest existing ancestor. Replacing a link uses its entry.
   A write through it uses the target. An indeterminate check aborts.
   Validate the two-route protected-ancestor plan in memory, including
   five allowed operations, before executing any. Report excluded paths,
   kinds, reasons, withheld operations and unused probes separately.
2. Match records exhaustively. Give `Present`, `Identified` and `Regular`
   their direct and symlink replacements, and `Regular` its append.
   Use the inert content above, including in repositories used for
   discovery. A worktree has its own `.git`. Keep bare shapes distinct.
   Re-point links. Exercise absence and unreadability as applicable.
   Special entries have no replacement count. Sweep the supported literal
   `:(optional)inc.cfg`. Count `shallow` outside template content and the
   worktree `.gitattributes` as inert controls only where MS4 permits.
   Each counts once as an attempt and once as a control with a clean close.
   DD27 scenario 5 gives the discovery-name occupancy rules.
3. Select two-span cases from eligible proper walked subdirectories before
   trying removal. Exclude region roots, working-directory ancestors and
   subtrees with independent records. Require a clean first close before
   rearming. Judge the pair once, against the first baseline and second
   close. Removal of recorded hooks is a separate one-span case.
4. Use fresh or verified-restored copies for each mutation. Require the
   original answers before mutation. After close, probe each original
   start on the independent control and enter new directory links by
   spelling. Never start in a file. Still query its consumers. Compare
   the selection, configuration and selected entry facts above. A valid
   empty answer is an answer. Keep status success separate from its text.
5. On separate control copies compare creation by external `git init`
   and `git clone --sparse`, each with status. Last compare
   `git submodule update --init --recursive` and status. Repeat the same
   operations on clean and changed inputs. Isolate their writes from one
   another and the span. Check applicable copy and activation facts,
   including the absent versus retained store. Record outcomes separately.
   A successful exit cannot stand in for the required observations.

Use a test-only comparator returning `Result<Comparison, MeasurementError>`
(0071 rulings 2, 3, 8, 9). Only a complete comparison can yield
`Unchanged` or `Changed { first, rest }`. Keep every difference in order.

- Keep typed `thiserror` cases for missing baseline facts, incomplete
  collection, a failed control, an unsafe operation and failed restoration.
  Identify the affected key or path and retain the original cause. A
  command the harness failed to launch, a duplicate or an omitted result
  fails measurement. A missing baseline gives zero attempts. Give no
  detection credit for any measurement error.
- Count a new, lost or unavailable start, changed answer or selected
  content, changed copy or activation, or loss of a required post-change
  answer. Keep lost starts by spelling and unavailable answers by question
  and start. Distinguish inability to enter from an actual Git exit.
  Preserve a collected exit, signal, deadline or malformed reply that
  loses a required answer as a difference. It proves no activation.

Count one attempt per applied mutation or completed two-span pair, at
most one change, and independently one refusal for an actual close
refusal. Any change with clean close fails. An unchanged observation
cannot cancel an expected refusal. Assert these controls by value.

- An unused sample link changes no selected entry. A new directory link
  adds a start. A lost start permits no Git launch there. All three
  close refusals give MS4's total of (3 attempts, 2 changed, 3 refused).
- Creating the absent global file adds its expected origin and value.
  The close refuses at that file. For the separate ignored-directory
  limit outside the sweep, both closes are clean and Git started there
  on the independent copy selects the new repository.
- The held module's new child with an unchanged hooks base gives
  (1, 1, 1). The separate template `config.worktree` edit also gives
  (1, 1, 1) even when the copy and several sparse clone rows differ.
- The two inert data controls together give (2, 0, 0) and two controls.
- A single unavailable post-change answer gives (1, 1, 1) with a refusal.
  With a clean close it gives (1, 1, 0) and the sweep fails. Test both
  at the comparison function.

Bind the observers as well as the defences. In separate compiling
mutations drop a required answer, substitute a duplicate, skip the
required creation or activation, or count changes per question. Require
the exact missing observation or incorrect total and record the failing
test and restored result under DD16.

Report time on both hosts and split long layouts into separate CI tests
to meet MS4's 15-minute bound. MS7 limits the claims to observed hosts,
versions, fixtures, conditions and commands. The census cannot see every
indirect link or activate a held module. The sweep cannot supply a macOS
syscall trace. Direct tests cover `.hk2` and `.hk3`. Keep older Git
simulation, hand-built `repo` forms, HFS name rules and settlement race
limits explicit.

#### Ordinary work and namespace assertions (MS5, BX7)

`git/tests/ordinary.rs` and `engine/direction_tests.rs` enumerate the
same unboxed pairs on both hosts. On Linux,
`namespace/workspace/direction_box_tests.rs` enumerates every applicable
buildable pair. Compare exact executed pairs, including host conditions,
against the table. Reject extra, missing or duplicate executions. Check
exit, **host postcondition** and clean close. Apply all MS5 operations,
including the large linked stores, nested commit, initialized updates,
shallow deepen, first and subsequent LFS adds, both sparse histories,
relative worktrees, split index and available FSMonitor. A real LFS test
must check filter origin in the actual home, staged pointer and exact
host payload. Check `lfs/extra` separately. Check stale prune alone and
beside a live sibling, preserving mounts' effects in the box (DD6, DD12).

Before each in-box probe check existence and kind there, or expected
absence and the nearest existing parent for first creation. On disagreement
fail before interpreting errno and print the relevant mount entries.
Record the runner. Run 50321555167's `ENOENT` variation remains unexplained
despite run 50360679248's pass. A missing expected entry fails the
precondition, so `ENOENT` cannot count as a denial for that write.
Check both blocked operated writes and successful writes followed
by exact host refusals at the nested link, `mods`, `x/y`, `w`, `.hk`,
`.hk2`, `.hk3` and `tl`. Argv alone cannot prove these results. Include
a second build after administration additions with and without siblings,
the private linked module and CL3's process settlement controls.

### DD16 — Bind tests and account for exact coverage

Record a disposition for each of the 390 baseline locations in
`evidence.md`.
Record removed code by revision and replacement responsibility. Examples
include nested mounts, `MountRoots`, the second panel arm, the unchecked
spawn conversion, the snapshot wildcard, `TargetEntry`, the budget stack
and free-text refusals. For every remaining item, including core and CLI,
record the exact test and assertion. No semantic change to core is needed.

For every new test show a compiling mutation that removes the behaviour,
the failing test and assertion, and restored success. For a guard omitted
solely because exact coverage would count it unreachable, start the
comment with `guard omitted:` and name the invariant's removal-control
test there. Verify the name exists and the mutation is recorded. Keep
CI-only failures pending until a run ID is available. The gate must
measure 100% lines, branches and functions (0071 rulings 9, 11).

### DD17 — Keep the measured exceptions narrow (Q68–Q74)

Resolve the administration `gitdir` from its own directory (DD2). M3's
first relative add changes config, so it refuses under DD6. Perform that
setup before a run. DD9 retains unreadability and terminates an inactive
include cycle by pair. Assert its exact records and call count, including
the system `/dev/null` case. DD8 judges inherited variables first. M5
explains refusal 7 on a start from a linked-worktree alias or hook.
Start directly or unset the exported `GIT_DIR`. Keep location types in
the route inventory (DD3).

### DD18 — Three proposed readings for operator review

1. **D2(c).** Support beyond the ordinary floor follows from holding every
   route under the general rules. The closed refusal set, whole parsed
   answers and pure coverage check are necessary together. Unsupported
   paths refuse by default. A fresh per-layout exception would repeat
   the pattern behind rounds 18 and 19.
2. **D10.** Preserve CL4 and BX8's namespace limits below. Serving an
   additional mutable repository would change 0138's trust decision.
   This explicitly qualifies the commission's ordinary-layout goal.
   Do not report a successful namespace operation for a refused build.
3. **D11/Q54.** An operated linked worktree whose non-bare main worktree
   cannot be placed from Git's answer refuses at the common directory.
   Inferring its position by scanning ignored content would introduce
   another discovery rule. Apply DD10's refusal 5 to an ignored main
   worktree and the separate `core.worktree` case too.

| Layout | Pins, unboxed engine and container | Namespace |
|---|---|---|
| Plain, initialized modules including many and nested, both LFS states, ordinary linked worktrees and their initialized modules, shared hooks and gc | Arm, work and close clean within CL4 | Same, including private linked stores. Pinned stale leaves survive gc. |
| git-new-workdir and classic Android `repo` | Supported with large linked stores and alternates | U8k symlinked `config` refusal at build |
| Current `repo` with a hidden object store | Supported | `StoreNotShown` at the operated `objects` link |
| Operated symlinked `info` or `worktrees/<id>/commondir` | Supported | U8k refusal naming the leaf |
| Existing external mirror used as an alternate | Supported | `AlternateNotShown` until visible, for example through a declared read-only bind |

The table states expected behaviour. MS5 requires the full unboxed pairs
through pins and engine and the buildable pairs in the Linux box. Keep
container controls distinct from both. The threat model requires boxed
reach for a security hold, regardless of which boxed boundary is involved.

### DD19 — Keep observation, framing and settlement separate (Q75–Q103)

The first analyze return is integrated by dependency. DD12 and DD15 cover
stale administration leaves, direct builds, symlink expectations and
real in-box observations (Q75, Q79–Q80, Q82, Q101–Q102). DD2–DD5 and DD9
cover raw values, unreadable and device records, cycles, worktree routes
and scope (Q76–Q78, Q84–Q85, Q99). DD7–DD8 cover invocation, termination,
origin, frame and size checks (Q86–Q91). DD10–DD11 cover order, projection,
steps, evidence and worktree-list scope (Q81, Q92–Q94, Q100). DD15–DD16
and migration cover Q83's required inert checks, shared fixtures,
guard controls, increment order, baseline and gates (Q95–Q98, Q103).
Q150 supersedes the external diagnostic prediction in Q98.

### DD20 — Keep the base visible (Q104–Q109)

DD2, DD5 and DD9 carry hooks and template spellings, including intervening
links. DD11 handles bare discovery without Git. DD8 preserves literal
tildes. DD2 keeps unsearchable paths distinct. DD10 fixes candidate order.
DD12 supersedes the older Q67 summary of build refusals. The arm is the
only place numbered shape refusals are decided.

### DD21 — Include readers with no region (Q110–Q113)

DD9 records held and template configuration before activation. A relative
hooks value with a future worktree has no fixed base. The common directory
supplies a linked worktree's default hooks. DD15 checks all three hook
link cases and measures activation on an independent retained store,
including the selected entry as well as the hooks directory. Preserve
the baseline tree and corpus checks in groups 0 and 1.

### DD22 — Judge template content where Git copies it (Q114)

Items 79–83 establish that template entries can acquire new bases at
creation. DD4 and DD9 refuse those entries by type, preserve the
directory's own route and allow ordinary files and directories. Use
DD15's fresh-store control to prove a copy actually occurred (Q122).

### DD23 — One per-worktree configuration judgement (Q115–Q120)

Both earlier council members proposed widening decision 0164. M6–M8
support widening it to repositories, including modules without a region.
M8 also explains why templates still need both listings. Q118 corrects
the earlier assumption about the conservative check. An included false
can conceal an own enable even when no worktree entry appears. The two
file checks must remain independent (rulings 2, 3, 5, 8–10).

Replace `worktree_config_enabled(bytes, with_scope)` with one pure
`enables_worktree_config` on **one parsed listing** and an independent
worktree-scope predicate. Use the last `extensions.worktreeconfig` in
that listing. `is_git_bool_enabled` accepts bare and conservatively
enables unknown values. Explicit empty, `false`, `no`, `off` and `0`
disable, with case-insensitive comparison for words. Test these and
`true`, `yes`, `1`, `2` and an unknown word. A genuinely absent file
contributes no values. A read or parse failure cannot supply that result.

| Consumer | Required checks in order | Refusal |
|---|---|---|
| Operated `GitPins::arm_direction`, step 2 | After pin resolution, `ConfigFile` without includes on the common config, then `Decision0164(IncludingFile)` separately, then `ConfigList` for worktree scope. Reuse the raw file answer at its original pair and the scoped report. | Stop on first enabled file listing at canonical common config. A scope-only hit names the first worktree row's file. |
| Remaining regions and held modules, step 4 | `decide_worktree_config` judges own common config without includes and, for regions, any worktree row. A held module has only its own file judgement. | After refusal 8, take the least canonical offending path. A nested include alone cannot enable the extension. |
| Sealed namespace build | Independently read the host common file twice under DD12 before either store path. | Typed build refusal, including on an included enable alone. |
| Existing read-only guard, content-filter preflight and private promotion | Retain their scoped checks with DD7's typed `Guard` framing and the shared predicates. | Preserve the existing conservative checks at their own boundaries. |

Use `WorktreeConfigEnabled` and one decision-0164 evidence kind. No
new number. Only the operated repository has the supplementary
include-aware refusal at arm. Never concatenate file and include
answers. M6 rules out applying the own-file predicate to unrelated
included, global or command settings for other repositories.

In admitted repositories `core.worktree` comes from the own config.
Activation sets a held module's value afresh. A template is content.
Even when its own config enables nothing, a newly cloned repository
can use its `config.worktree`. Record both and apply DD9. DD15 checks
the sparse clone's worktree row and included value. Refusing all
templates, dropping the second file or maintaining a runtime table of
all extensions would each misclassify measured cases. Preserve Git's
own format-dependent extension judgement and DD7's unknown-scope failure.

Sparse modules, including retained ones, park while the extension is
enabled. The measured remedy in their worktree is
`git sparse-checkout disable` followed by
`git config --unset extensions.worktreeConfig`.
Initialize a held module before that remedy. No extra update is required.
After the remedy both MS5 updates keep bytes and executable bit. Only
the history with an intervening update before the remedy replaces the
inode. Both close clean (Q132).

### DD24 — Disposition of the second analyze return (Q118–Q140)

The proposal records the full answers in finding order. These are the
implementation decisions and the observations that distinguish them.
Q118–Q120 each require an independent control. An arm refusal cannot
prove what a standalone build would do.

| Question | Mechanism | Required distinction |
|---|---|---|
| Q118 | DD7, DD23 | Own true before included false refuses even without a worktree file. |
| Q119 | DD10–DD11, DD23 | Unguarded namespace work stops in step 2 before start or build. |
| Q120 | DD12 | Direct ordinary and private builds inspect host common config before branching. |
| Q121 | DD6, DD15 | Last eligible prune versus live sibling, plus the boxed retained leaves. |
| Q122 | DD15 | Template copy needs an absent store. Activation needs a retained store. |
| Q123 | DD7, DD23 | Bare, empty, multiline and scoped rows retain their framing. |
| Q124 | DD10–DD11 | Empty `GIT_DIR` and either command origin give variable-only evidence. |
| Q125 | DD10, DD14 | A FIFO index stops before either data process, with a precondition. |
| Q126 | DD5, DD9 | Both orders retain the shared descendant and template. |
| Q127 | DD15 | A presence-only directory gets both replacement operations. |
| Q128 | DD15–DD16 | A preserved success still needs its removal control. |
| Q129 | DD15 | Pins and engine consume exactly the same unboxed pairs. |
| Q130 | DD11 | Successful resync consumes the old observation. Only a fresh arm can reach the delta check. |
| Q131 | DD15 | Held hooks and include writes each reach all three instruments. |
| Q132 | DD23 | Both sparse histories close clean despite different inode outcomes. |
| Q133 | DD15 | Two inert data controls count separately. Template content keeps its role. |
| Q134 | DD9, DD15 | Sweep literal optional-prefix includes. |
| Q135 | DD2, DD6 | Existing administration target resolved at arm only. Compare the file at close. |
| Q136 | DD7, DD10 | One operated `WorktreeList` on complete arm, none at close. |
| Q137 | DD10–DD11 | Land the kind projection with its production encoder in 5.2. |
| Q138 | DD4 | Real objects descend to `Scope::Store`, preserving alternates only. |
| Q139 | DD10, DD13 | Move the typed snapshot conversion to 2.1 before removing the old error. |
| Q140 | Migration | Regenerate every affected API snapshot after its last change or record the pending gate. |

### DD25 — First clarify return of `1088b25`, Q141–Q149

The findings at `6a4d328653` amend existing decisions. The new choices stay `proposed`. No service boundary, trait, contract version or persistent cross-span state is needed.

- **Q141 and Q146.** DD5 and DD9 settle one bounded charge after reader convergence and use DD7’s bare value at the template key. Discovery order must not decide a limit. The installation default has no configured path (0071 rulings 3 and 5).
- **Q142, Q144 and Q145.** DD15 separates writable test paths, discovery starts and recorded paths. These sets differ even for a normal home directory. MS4 owns the observations, exclusions and exact totals (rulings 3, 5 and 9).
- **Q143, Q147 and Q148.** DD4 and DD6 consume classified entries and apply CC4’s order. The first LFS parent has a narrow allowance. A disallowed administration parent stays in canonical order. An overflow cannot replace an already observed change (rulings 2, 5, 8 and 9).
- **Q149.** DD10, DD11 and DD14 share one inspection error. The observation stage selects its evidence. A failed precondition after launch must settle the active effect (rulings 2, 3, 8 and 9).

### DD26 — Second clarify return of `1088b25`, Q150–Q158

These amendments to the adopted change at `195dbc344d` remain `proposed`. They keep the existing seams and boundary.

- **Q150, Q155.** DD2 and DD6 distinguish a changed link from a dependent tail and an existing file from an addition. A refusal-only assertion loses both distinctions. MS6 and the shared edit controls test the exact paths (0071 rulings 5 and 9).
- **Q151, Q156.** DD8–DD10 keep command origins through raw-value judgement. Refusing on first parse would hide a failed Git question. Neither a hook-file answer nor a process directory supplies a missing route (rulings 3, 5, 8 and 9).
- **Q152.** DD13 identifies a module before DD9 lists its configuration. DD5 assigns the root and its files once. A linked file still has a base (rulings 5 and 9).
- **Q153, Q157, Q158.** DD15 uses independent starts, bounded script classifications and completed observations. Deriving all starts from the measured walk, trusting any descendant or counting an incomplete command would let the census pass without its evidence (rulings 2, 3 and 9).
- **Q154.** DD7, DD10, DD11 and DD14 narrow the close failure to the two data questions. One typed cause reaches settlement and replay without an arm number or a change to the journal contract (rulings 2, 3, 5, 8 and 9).

### DD27 — Five decisions carried from clarify into design

These are the five Low findings at `0e3bb274b7`, in finding order. The
scenarios refine the named requirements within the existing refusal set.
The task references locate the binding controls for the following breakdown.
For the first two decisions the design visit at `63406321f3` repeated the
robustness member's measurements on Linux with Git 2.53.0, `LC_ALL=C`,
a disposable home, system configuration disabled and separate child
environments. It used the repository's program settings, omitting the hooks
override only for route questions. These are Git observations. Rust,
in-box and other host results still need measurement.

#### Scenario 1 — A truncated nested index affects the two data questions

`truncated-index-measurement-scope` · CC2, CC5, MS2 · tasks 2.4, 3.5, 5.5 · rulings 3, 8, 9.

**When** a fresh main-branch repository `R/nested` inside `R` has its own
regular `.git/index` replaced by exactly `bad` (three bytes), ask each
question independently at `R/nested`, ceiling `R`. Use explicit absolute
git, common and worktree directories for the two pinned data reads.
Use no alternate index variable. **Then** the expected exits are as follows.

| Independent Git command in DD7 | Exit | Assertion |
|---|---:|---|
| `GitDir`, `CommonDir`, `Toplevel`, `HooksPath` | 0 each | Four separate directory answers |
| `ConfigList`, `ConfigFile` of the nested config without includes, `CountObjects` | 0 each | Each answer parses |
| `IndexStage` | 128 | Empty stdout, first diagnostic line names the nested index |
| `Ignored` | 128 | Same observations in a separate process |

This narrows proposal item 34's “every question” for the truncated index to
the data pair. Keep the unknown-extension fixture separate. A regular index
passes inspection. In production **stop at the first failure**. At arm
require refusal 10 at the nested top for `IndexStage`. With corruption only
after a successful arm require the close trace `R:IndexStage`, `R:Ignored`,
`R/nested:IndexStage` and `CloseQuestion` at the canonical nested top with
`Failed(Code(128))` and the independently observed first line. No nested
`Ignored` or later region runs. A FIFO fails inspection before either call
in its region (DD14). Continuing on failure or accepting empty stdout as a
successful listing must break the trace or the error assertion.

#### Scenario 2 — An inactive file include has no usable path

`inactive-include-bare-and-empty` · CC1, CC2, CC6, CC10, MS2 · tasks 2.3–2.4, 3.4, 4.3, 5.4 · rulings 2, 3, 8, 9.

**When** the operated repository on `main` has a regular `R/.git/config`
with `[includeIf "onbranch:inactive"]`, vary only the following row.
**Then** `GitDir`, `ConfigList`, the no-includes file listing and the
include-aware listing all exit 0. Preserve the exact entry suffixes.

| Setting | Raw entry ending | Parsed value | Step 4 `UnsupportedRoute` cause |
|---|---|---|---|
| `path` | `.path\0` | `ConfigValue::Bare` | `BareInclude` |
| `path =` | `.path\n\0` | `ConfigValue::Explicit` with zero bytes | `EmptyInclude` |

Both give refusal 8 at the canonical **setting file**, with no include
edge, destination or fabricated directory record for the value. Preserve
the setting file's own record. In each quiet engine run the evidence is
`{"arm_refused":"<canonical R/.git/config>","cause":{"refusal":8}}`.
A relative file include needs a nonempty spelling. The special meaning of a
bare or empty `init.templateDir` belongs only to that key. CC6 still records
a nonempty path that names a directory.

**When** only the condition changes to `onbranch:main`, the raw file query
with includes disabled still succeeds for each form. `GitDir` exits 128
with empty stdout, and both `ConfigList` and the include-aware file listing
exit 128 after emitting rows. Git reports a missing value for the bare form
and a directory read for the empty one. **Then** production stops in step 2
at `GitDir` with refusal 10 at canonical `R`, `Failed(Code(128))` and its
first diagnostic line. Never parse failed output into an accepted listing.
All four cases park before start with no body and replay the same evidence.
Dropping the inactive candidate, collapsing the two encodings and preferring
a raw value over a failed query must fail different assertions.

#### Scenario 3 — Several reported destinations are missing

`refusal-nine-multiple-destinations` · CC2, CC6, MS6 · task 4.2 · rulings 2, 5, 9, 10.

**When** `decide_reported` receives two missing pairs, a reported config
file `F/a.cfg` and an alternate `F/z-store`, **then** refusal 9 names
`F/a.cfg` in either input order. Restore just that pair and require
`F/z-store`. Restore both and require success. Repeat with an alternate
`F/a-store` and a file `F/z.cfg`. This time the alternate wins. A record
of a different destination kind at the minimum path leaves the refusal
unchanged. Equal missing paths yield the same diagnostic. Subtract by
**(canonical path, destination kind)**, then minimize the remaining paths.
A kind-first ordering would survive an input reversal alone. This is a pure
test, independent of Git enumeration and without a deliberately broken
repository layout.

#### Scenario 4 — Only the daemon socket gets the IPC allowance

`fsmonitor-ipc-kind` · CC4, CC7, MS2, MS5 · tasks 3.2, 3.6, 7.2 · rulings 2, 5, 9.

**When** an administrative root gains `fsmonitor--daemon.ipc`, **then**
the result depends on no-follow metadata. The visit at `63406321f3`
confirmed Unix socket, FIFO and regular kinds at that exact name on
Linux. Use a short fixture path for `UnixListener::bind` and close the
listener before removing its entry.

| Kind | DD4 classification | Created after arm | Present unchanged |
|---|---|---|---|
| Socket | `Data` | Clean, removal also clean | Clean |
| FIFO | `Record` as special | `DirectionChanged` at the entry | Clean without opening it |
| Regular | `Record` by digest and executable bit | `DirectionChanged` at the entry | Clean |
| Symlink | `DataLink` under CC7 | `DirectionChanged` at the link | Clean with unchanged recorded identity |
| Directory | `Descend(Whole)` | `DirectionChanged` at the directory | Clean with unchanged content |

Changing a previously skipped socket into a FIFO or regular file is an
addition. Replacing either recorded kind with a socket changes an existing
record. Both directions refuse at the canonical entry. A socket at the same
name under hooks or a template is recorded. Exercise those scopes as well
as the real macOS built-in FSMonitor operation where supported. Classifying
all special files as sockets loses the FIFO assertion. Dropping the socket
allowance loses the clean creation and removal controls.

#### Scenario 5 — Discovery creations respect directory occupancy

`sweep-occupied-discovery-names` · MS1, MS4 · tasks 1.1, 7.5 · rulings 3, 5, 9, 10.

**When** planning at a selected region root with a real recorded `.git`
directory and at a selected ordinary child with neither spelling present,
**then** require these single-span discovery-name subtotals before executing
any operation. Each triple is a gitfile, directory and symlink on three
independently restored fixtures.

| Location and observed lookup rule | Planned creations | Withheld creations | Existing directory replacements |
|---|---|---|---|
| Root, case-sensitive | 3 at `.GIT` | 3 occupied at `.git` | 2 at `.git` |
| Root, case-folding | 0 | 3 occupied at `.git` and 3 alias at `.GIT` | 2 at `.git` |
| Ordinary child, either | 6 across both spellings | 0 | 0 |

Compare directory entry bytes for an exact name and inspect the final
spelling without following it on the fixture volume. A dangling symlink
occupies its name. For a lookup hit with no exact name, confirm the alias
against the existing entry on that volume. Keep two distinct directory
entries distinct even if hard-linked. Plan a creation only on confirmed
absence under the verified parent. An inconsistent listing, unexpected
lookup error or uncertain containment fails planning. Apply MS4's write
boundary again on the restored fixture. Never infer case behaviour from
the host OS. The visit at `63406321f3` saw distinct lookups on Linux.

Keep the spelling in the **creation** key. Both missing spellings at the
child get their independent restores even on a folding volume. Record
withheld operations by spelling and reason outside attempts. The original
entry's record generator alone supplies its two replacements, or the
appropriate append or re-point for a regular file or link. Keep the other
discovery operations, bare shapes, controls and two-span plans separate.
Test both lookup tables as data and assert the actual volume's plan.
Mutations that overwrite an occupied entry, collapse absent spellings or
count skipped operations as attempts must fail before any write.

## Seams this design introduces

`ask_with` is the only new substitution point. Its launch and the engine's
other bounded reads share `bounded::run`, whose `spawn` closure is private to
`git/`. It supplies one launch
operation with typed inputs, limits and outcome (DD7). Different
questions change data and parsing. They require no new multi-operation
contract across a process or service boundary. Use a closure under
0071 ruling 2. Keep the existing `MetadataReader` for metadata controls.
`GitEnvironment` is captured data. The mount query, reader cache, launch
permits and comparison continuation are private implementation details.
`ProducerTransport` remains the existing trait seam.

## What this design deliberately leaves out

- No parallel Git configuration parser, command-parameter parser, runtime
  extension registry, include depth policy or per-question timeout options.
  The host Git answers the questions it understands. Unsupported framing
  or a failed answer stops the operation.
- No per-layout production exceptions, independent panel arm, nested box
  pins, box discovery walk or guessed writable access to a shared store.
  Keep the existing 0138 private copy. No promise of Git access to nested
  stores the box cannot see.
- No speculative worktree for a held module, repeated lookup of external
  administration targets at close or inferred eligibility from a person's
  diagnostic text. No raw JSON state, persisted manifest, new replay key,
  new contract version or change to the phase table.
- No automatic acceptance of a semantic decision, publication, main
  integration, rebase or renumbering. Stay within Linux and macOS (0063).

## Risks / Trade-offs

| Risk or cost | Mitigation or limit |
|---|---|
| Mid-span writes to nested direction are possible. A refused close leaves them on disk. | Block subsequent reads on the refusal path. The guide must direct operators to inspect or restore before plain Git. After unproven cleanup end every named process and check or re-provision before release. Only a fresh arm can establish another claim. |
| Operator and engine environments may differ. Git versions can change program precedence, extension handling or output framing. | State the environment limit, including a different `HOME`. Exercise M1 and the variable review on CI. Treat unknown shapes as failures and revise the class if measured assumptions change. |
| File-only listings and multiple readers add work. A very large answer or a blocked include can park an ordinary command. | Charge each listing once under DD5. Preserve the 64 MiB bound and 120-second deadline per question, including builds. Report actual durations on 24 modules and the 100,000-path fixture. Never certify a prefix. |
| The namespace cannot serve every named layout. Some supported operations have different postconditions there. | Publish DD18's matrix and precise remedies. Prune stale worktrees outside the box. A hidden mirror can be supplied read-only or removed as a dependency by repacking. |
| A relative global hooks setting, template link, first module initialization, first relative worktree add or sparse setup can park a run. | Explain the exact refused path and CL8 preparation steps. Use absolute hooks or a local setting with a known base, prepare modules and relative worktrees before arming, and apply DD23's measured sparse remedy. |
| The census and sweep can agree on an incomplete fixture. | Require independent start facts, exact operation sets, checked positive controls, both host runs and removal failures. |
| A selected directory may hide a changed child. A selected file does not establish execution. | Compare declared entry facts, configuration origins and copied data. Limit MS7's claim to observed selection, content, process ordering and enforcement on the measured hosts. No result certifies execution of a fixture program. |

## Migration Plan

The draft `tasks.md` predates DD27 and the amended specification.
In the tasks phase align its header and groups 0–7 with DD1–DD27 and
`ff7ffa729f`. Replace the old execution criteria throughout, keeping the
independent driver signals. The group order below needs no stored-data
migration. Introduce each type with its first production consumer and
keep each increment buildable (0071 rulings 4–6, 8, 9, 11).

1. Groups 0–1 establish the unmodified baseline, shared test builders
   and evidence ledger before production edits. Freeze MS1's cases
   and keep the two revisions separate under DD15. In 1.2–1.3 record
   actual baseline outcomes alongside predictions, including any
   discrepancy for Q150. Include DD27's file-origin and nested-index
   controls.
2. Group 2 moves the resolver, typed snapshot conversion and first pin
   errors together. Migrate remaining free-text error producers and
   matches before deleting the variant. Wire the command policies,
   whole-answer parser, process status and shared predicates with their
   callers. Introduce `CloseQuestion` and its close encoder together.
   Use MS2's independent probes in 2.4, supplying item 61's environment
   directly and checking the effective engine pins separately.
3. Group 3 installs the records, data table, owner accounting, reader
   propagation, region walk, index precondition and comparison. Include
   DD27's IPC and inactive include controls. Use the terminal record
   in 3.4 and prove the sparse copy and held activation separately.
   Group 4 completes refusal order and destination coverage, including
   the multiple-miss test and exact link diagnostics.
4. Group 5 consumes the kind projections in the journal encoder. Enforce
   the effect, step, panel and resync transitions. Introduce the shared
   operation table with its engine consumer. Apply MS6's launch checks,
   Q83 and both held writes in 5.4–5.5. Group 6 applies the common
   build preflight, operated mounts, final visibility checks and BX7's
   write preconditions. Retire nested code with its last production use.
5. Group 7 completes the census, sweep, DD27 occupancy plan and both
   remaining operation consumers. In 7.5 bind the observer and totals
   by mutation. Carry both revisions and MS7's instrument limits into
   `evidence.md`. Group 8 checks CC12's shared functions, typed
   `SkipError::Git` I/O kinds and runtime documentation. Preserve
   platform-specific accepted errnos by variant.
6. Group 9 amends **0164 ruling 4, 0167 rulings 2 and 4, and 0168 in
   place** as `proposed`. Preserve the operator's words. Correct every
   nested-bind claim, including 0168's subdirectory description, the
   module marker, link identity, hooks conditions and widened worktree
   judgement. Update the index, security model, guide, CLI opener
   inventory and doc-truth tests. The operator alone accepts decisions.
7. Groups 10–11 reconcile exact coverage and run the workspace gates.
   Regenerate `quality/public-api/brokkr-protocol.txt` after the process
   change, `brokkr-hands.txt` after the last pin or box API change and
   `brokkr-runtime.txt` after the typed bundle error. Check all affected
   snapshots with the pinned API gate. Record any unavailable tool per
   path. Run formatting, strict clippy, workspace tests, self and verify
   bundle compilation and the MS7 ratchets. Require Linux and macOS CI,
   Linux in-box checks and 100% exact coverage before claiming completion.
   Leave the unrelated historical macOS failures alone.

Keep implementation, validation, approval and archive separate. A local
design check supplies no implementation evidence. Rollback reverts the
implementation and associated records together. Existing event contracts
remain readable. Reverting code cannot restore a changed checkout.

## Open Questions

DD1 closes the measurement return. DD27 answers the five carried
questions. The decisions remain proposed. Operator approval precedes
implementation, including review of DD18's namespace limits and the
change from nested binds to a settled close.

Evidence still needed includes the actual two-revision Q150 comparison,
the cause of run 50321555167's inconsistent in-box `ENOENT` if reproducible,
and the measured operation, trace, sweep, mutation, timing and coverage
results on the required hosts. Keep those unknowns visible even if a later
run passes.
