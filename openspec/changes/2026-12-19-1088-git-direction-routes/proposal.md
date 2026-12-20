# Change: Git's routes to a repository's direction, closed as a class (#1088)

Status: proposed. The commission is intent, not a specification (operator ruling, 2026-12-18); this record decides what to build.
Change: `2026-12-19-1088-git-direction-routes`.
Issue: refs [#1088](https://github.com/feedback-loop-ai/brokkr/issues/1088). Base `d089a694b3`, the head of round `1088b19`.
Decision: [0166](../../../docs/decisions/0166-nested-git-indirections.md), amended in place and kept `proposed` (D16). No new number is taken: main's `0166` is another decision, and landing renumbers this branch's, not this round.

## Visits

- **Runs `1088b21` and `1088b22` (2026-12-19).** The chief architect drafted the change and answered five clarify visits: 44 questions (Q1 to Q44), 48 decisions (S1 to S48) and 40 measurements, about 3,700 lines at `5c739554f3`. That text stays in the history (`git show 5c739554f3:openspec/changes/2026-12-19-1088-git-direction-routes/proposal.md`). The sixth visit stopped at the clarify limit with one question open, Q45, which the operator's ruling 1 of 2026-12-19 answers.
- **Run `commission-1088b23-1088-git-s-ro-6d9c3857` (2026-12-19), the spec round of commission `1088b23`, at `0e71e4148c`.** The chief architect revised the change under the operator's two rulings of 2026-12-19.
  - **What it answers:**
    - the open question, by ruling 1 (Q45 below);
    - the whole change against ruling 2, "refuse by default", which the commission applies to the whole specification.
  - **What it read:**
    - the commission and its framing, `.forge/tasks/git-direction-routes-1088b23.md`;
    - `README.md`, and decisions 0004, 0005, 0071 and 0164 to 0166;
    - the change at `5c739554f3`;
    - the round-19 code at that commit: the pins, the direction manifest and its walker, the nested walk and its snapshot walker, the box's Git binds, and the engine's span arm, close and dispatch (`engine/heads.rs`, `engine/worktree.rs`, `engine/dispatch.rs`, `engine/sequence.rs`).
  - **What it found besides.** At `d089a694b3`, a span whose arm refuses still launches its seat, and parks only at the close (`arm_span_checkout`, `check_gate_span`). A refused layout would then give the seat one span the class does not watch. D3 closes that.
  - **What it measured:** Git 2.53.0, items 41 to 43.
  - **What it changed:**
    - the decisions are restated as D1 to D18, and S1 to S48 map to them (Supersession);
    - every question has a disposition (Clarifications);
    - every delta is rewritten to the smaller class.
- **The same run's first clarify visit, and its revision at `5a4a995af7`.** The visit read the change at `0e71e4148c` and returned eight findings, Q46 to Q53: one Medium, six Lows and one Info.
  - **What that revision answers:** each of the eight, under Clarifications. D2, D3, D5, D6, D9, D10 and D14 are amended in place, each amendment naming its question, and every answer is encoded as scenarios marked `(clarify Qn)`.
  - **What it measured:** Git 2.53.0, item 44.
  - **What it read:** the arm's path from `resolve_pinned` to `arm_span_checkout`, the pins' discovery, and the box's mounts at `d089a694b3` (Measured, by reading).
- **The same run's second clarify visit, and its revision at `30ba6ebe78`.** The visit read the change at `5a4a995af7` and returned three findings, Q54 to Q56: one Medium and two Lows.
  - **What that revision answers:** each of the three, under Clarifications. D2, D7 and D11 are amended in place, each amendment naming its question, and every answer is encoded as scenarios marked `(clarify Qn)`.
  - **What it found besides:**
    - Ruling 1's layout has a form Git does not name: a `--separate-git-dir` clone's main worktree in an ignored directory of the operated linked worktree (measured item 45). Refusal 5 now refuses it (D11).
    - The close-check scenario of a seat's submodule initialization named `.git/modules/lib`. Step 1 reaches the changed `.git/config` first (measured item 47).
    - The box scenario had a seat initialize a submodule in the box, whose read-only `config` keeps Git from doing so.

    Both scenarios are restated (D7).
  - **What it measured:** Git 2.53.0, items 45 to 47.
  - **What it read:** at `d089a694b3`, the private store's `config` bind (`git_private`) and the box's path for layouts that are not linked worktrees; and decision 0138 ruling 5's queued trees (Measured, by reading).
- **The same run's third clarify visit, and its revision at `48c7ca2671`.** The visit read the change at `30ba6ebe78` and returned four findings, Q57 to Q60: two Mediums and two Lows.
  - **What that revision answers:** each of the four, under Clarifications. D4, D5, D6, D8, D9, D11, D14 and D15 are amended in place, each amendment naming its question, and every answer is encoded as scenarios marked `(clarify Qn)`.
  - **What it found besides:**
    - Git takes `core.worktree` from a repository's own `config` alone, not from a file that `config` includes, the global scope or the command scope (measured item 48). So refusal 5 reads that one file. Amended for Q115: where that `config` enables `extensions.worktreeConfig`, Git reads `config.worktree` too (item 84), and the arm refuses such a repository.
    - Git resolves a relative `init.templateDir` against each new repository's own directory (measured item 49). Such a value names no one directory, so refusal 8 refuses it.
    - The configuration that names a route was checked against the 979 variables Git 2.53.0 documents. `init.templateDir` is the only one the class had missed (D5, by reading).
  - **What it measured:** Git 2.53.0, items 48 and 49.
  - **What it read:** at `d089a694b3`, `GitPins::resolve`, which already refuses an operated repository whose own `core.worktree` moves its toplevel (Measured, by reading).
- **The same run's fourth clarify visit, and its revision at `1f1ec099c6`.** The visit read the change at `48c7ca2671` and returned two findings, Q61 and Q62: one Medium and one Info.
  - **What that revision answers:** both, under Clarifications. D2, D5, D6, D14 and D15 are amended in place, each amendment naming its question, and every answer is encoded as scenarios marked `(clarify Qn)`.
  - **What it found besides:**
    - A `core.hooksPath` set in a file that an inactive conditional include names was no part of Git's answer at arm. Git took it once HEAD met the condition, and HEAD is data a seat writes (measured item 51). So the arm records the directory every `core.hooksPath` value names, found as the includes are, whatever the include's condition (D5).
    - Item 49 read an absent `:(optional)` template directory as naming nothing. Git instead read the value whole as a relative path where it created the repository (measured item 50), and item 49 is corrected.
    - An empty `core.hooksPath` made Git look for each hook at the filesystem's root (measured item 50), so refusal 8 refuses it.
    - git-config(1) documents the prefix for every variable that takes a pathname, `include.path` among them, as making the variable count as unset while the path is absent. Of the route keys, Git 2.53.0 behaved so for `core.hooksPath` alone (Measured, by reading, and item 50).
  - **What it measured:** Git 2.53.0, items 50 and 51.
  - **What it read:** git-config(1) of Git 2.53.0; and at `d089a694b3`, the direction manifest, which resolves no configuration key (Measured, by reading).
- **The same run's fifth clarify visit.** The visit read the change at `1f1ec099c6` and returned five findings, Q63 to Q67: one Medium, three Lows and one Info. The run had reached its clarify limit, and under the operator's ruling of 2026-12-19 the findings were carried on, not parked.
- **Run `commission-1088b24-1088-git-s-ro-63882241` (2026-12-19), the spec round of commission `1088b24`, and its revision at `0cb5395670`.** The commission carries Q63 to Q67 verbatim, and asks the spec round to answer them where it is cheap.
  - **What that revision answers:** all five, under Clarifications, so none is carried into design. D2, D5, D6, D8, D9, D10, D14 and D15, and item 4 of what lies outside the class, are amended in place, each amendment naming its question. Every answer is encoded as scenarios marked `(clarify Qn)`.
  - **What it found besides:** the visit found the base of a relative include reached through a symlink. Git takes the same kind of base for every file that names the next step. A relative gitfile, `commondir` and alternates entry, each reached through a symlink, resolved from where the link stands too, not from its target (measured item 55). So D8 states one base for all four (Q65), not a rule for includes alone.
  - **What it measured:** Git 2.53.0, items 52 to 56.
  - **What it read:**
    - Git 2.53.0's manual pages, and the `GIT_` names its programs hold, for D15's check of the environment (Measured, by reading);
    - at `d089a694b3`, the engine's scrubbed Git environment (`keep_inherited_env`), the box's declared binds (`sealed::mount_binds`) and its private-common mounts (`git_private`).
- **The same run's sixth clarify visit, and its design visit, at `d6bf8e811f`.** The visit read the change at `0cb5395670` and cleared it, with three Lows and four Infos, Q68 to Q74. Under the operator's ruling of 2026-12-19 they were carried into design, not parked.
  - **What the design visit answers:** each of the seven (`design.md`, DD17), under Clarifications. Every answer is encoded as scenarios marked `(clarify Qn)`.
  - **What it found besides.** The box's read-only `config` of every module git directory makes boxed `git submodule update` fail (measured item 58), though the measurement requires that command to close clean in the box. The nested pins guard no reach the close does not hold, so the box now pins the operated repository alone (D9, amended in design, DD12), and decision 0165 ruling 2 is amended for it.
  - **What it amended in place:** D3, D5, D6, D7, D8, D9, D10, D13, D14 and D16, the route table, the refusals table, What Changes, Impact, Not changed, the round-19 dispositions, and Supersession rows S9 and S39. Each amendment names its question or its DD.
  - **What it measured:** Git 2.53.0, items 57 to 61, among them the order in which Git reads the command scope and the engine's `-c` pins (item 57), which the council's robustness position asked to have measured.
  - **What it read:** the council's two positions (`.forge/design/positions/`), and at `d089a694b3` the walker, the pins, the box's Git binds, the engine's span arm and park, and the carry panel span.
- **The run's analyze visit, and its revision at `b802b45f7f`.** The visit read the change at `1b3bdbf599`, the proposal, the four deltas, the design and the tasks, and returned 29 findings with the result drift in specify: three Highs, sixteen Mediums, nine Lows and one Info, Q75 to Q103.
  - **What that revision answers:** each of the 29, under Clarifications, revised in dependency order: the proposal and the deltas, then `design.md` (DD19) and `tasks.md`. D3, D5 to D11, D14 and D16 are amended in place, each amendment naming its question, as are the route, layout and refusal tables, the round-19 dispositions, Impact and Not changed. Every answer that settles behaviour is encoded as scenarios marked `(analyze Qn)`.
  - **What it found besides.** The scenario of a refused sequence step used a FIFO `.gitignore`, which the first step's close meets before the second step arms (Q93).
  - **What it measured:** Git 2.53.0, items 62 to 68.
  - **What it read:** at `d089a694b3`, the box's build-time checks of decision 0164 and the commands that build a box; `process::Launched` and `drain_bounded`; the sequence step's settlement and the journal's relation table; `TreeEvidence`; `brokkr-hands`'s `test-support` feature; `quality/ratchet.sh`; and decision 0164 ruling 4's box bullet (Measured, by reading).
- **The run's seventh clarify visit, and its revision at `36edbbbc49`.** The visit read the change at `b802b45f7f`, the proposal, the four deltas, the design and the tasks, and returned six findings with the result ambiguous: one Medium, four Lows and one Info, Q104 to Q109.
  - **What that revision answers:** each of the six, under Clarifications, revised in dependency order: the proposal and the deltas, then `design.md` (DD20) and `tasks.md`. D1, D3, D5, D6, D8 and D14, and the route and refusal tables, are amended in place, each amendment naming its question. Every answer that settles behaviour is encoded as scenarios marked `(clarify Qn)`.
  - **What it found besides.** A default `hooks` that is a symlink takes its route the same way. Re-pointing only a tracked symlink on its target's path moved the hooks Git ran, with the `.git/hooks` link unchanged (measured item 69). So Q104's answer records the route of every hooks directory, the default one included, not only of those configuration names.
  - **What it measured:** Git 2.53.0, items 69 to 73.
  - **What it read:** at `d089a694b3`, `resolve_pinned`, and the walk up to the first `.git` entry in `GitPins::resolve` (`expected_checkout`), which tests no bare-repository shape (Q105).
- **The run's eighth clarify visit, and its revision at `278e38d286`.** The visit read the change at `36edbbbc49`, the proposal, the four deltas, the design and the tasks, and returned four findings with the result ambiguous: one Medium, one Low and two Infos, Q110 to Q113.
  - **What that revision answers:** each of the four, under Clarifications, revised in dependency order: the proposal and the deltas, then `design.md` (DD21) and `tasks.md`. D1, D2, D5, D6, D8, D9, D14 and D15, item 2 of what lies outside the class, the route, layout and refusal tables, Impact and Supersession row S35 are amended in place, each amendment naming its question. Every answer that settles behaviour is encoded as scenarios marked `(clarify Qn)`.
  - **What it found besides.**
    - The visit's first remedy, a relative hooks path recorded beneath a held module's gitlink path, would not hold. A seat's `git mv` of a deinit'ed gitlink, data alone, moved the worktree the operator's `git submodule update --init` then gave the module, and the hook a seat put there ran (measured item 74).
    - A shared relative `core.hooksPath` reaches every repository Git creates too. Once the operator's Git allowed the file transport, its `git submodule update --init` of a gitlink a seat added as data cloned a repository the seat made, and ran the hook it fetched (item 76).
    - A template's own configuration is read by every repository Git creates, as a held module's is once Git activates it (item 77).

    So Q110's answer lists both kinds of configuration by one rule, and refuses every relative hooks path that a repository with no region reads, not only a held module's.
  - **What it measured:** Git 2.53.0, items 74 to 78.
  - **What it read:** at `d089a694b3`, the box's hooks mount (`workspace.rs:370`), which already lands on the common directory's `hooks` (Q111). And the record at `5c739554f3`, whose reason for asking a held repository nothing, that Git takes direction from one only once an entry in a walked directory names it, missed the operator's own activation (Q110).
- **The run's ninth clarify visit, and its revision at `7d3e55c2b0`.** The visit read the change at `278e38d286`, the proposal, the four deltas, the design and the tasks, and returned one finding with the result ambiguous: a Medium, Q114.
  - **What that revision answers:** it, under Clarifications, revised in dependency order: the proposal and the deltas, then `design.md` (DD22) and `tasks.md`. What Changes, D2, D5, D8 and D14, the route and refusal tables, Impact and Q85's row are amended in place, each amendment naming Q114. Every answer that settles behaviour is encoded as scenarios marked `(clarify Q114)`. The Visits record now names the design visit's revision and the eighth visit's by their commits, `d6bf8e811f` and `278e38d286`, as Q62's fix named the earlier ones.
  - **What it found besides.**
    - Git carries a template's `modules/` and `worktrees/` into every repository it creates. A template's `modules/lib` became the module git directory the operator's `git submodule update --init` used, and the superproject's next `git status` ran the `core.fsmonitor` its `config` set (measured item 82).
    - A template's `config` that is a symlink stays one in every new repository, and `git init` wrote its `core` keys through the link into the target (item 79).

    So Q114's answer refuses those entries beside the visit's three: every symlink in a template, and a `commondir`, an `objects/info/alternates`, and a `modules` or `worktrees` entry at its root.
  - **What it measured:** Git 2.53.0, items 79 to 83.
  - **What it read:** nothing beyond Q61's reading of `d089a694b3`: its direction manifest resolves no configuration key, so it records no template directory at all.
- **The run's tenth clarify visit, and its second design visit, at `8b7051f157`.** The visit read the change at `7d3e55c2b0`, the proposal, the four deltas, the design and the tasks, and returned three findings with the result ambiguous: one Medium and two Lows, Q115 to Q117. The run had reached its clarify limit, and under the operator's ruling of 2026-12-19 they were carried into design, not parked.
  - **What that revision answers:** each of the three, under Clarifications, in dependency order: the proposal and the deltas, then `design.md` (DD23) and `tasks.md`. What Changes, D5 to D9, D11 and D14 to D16, items 47 and 48, the layout and refusal tables, Q110's row, Not changed and Impact are amended in place, each amendment naming its question or DD23. Every answer that settles behaviour is encoded as scenarios marked `(clarify Qn)`.
  - **What it reconciles:** the council's second positions, `.forge/design/positions/robustness.md` and `simplicity.md`, both written at `7d3e55c2b0`, claim by claim (design DD23).
  - **What it found besides.**
    - Git takes `extensions.worktreeConfig` from a repository's own `config` alone. Set in a file that `config` includes, in the global scope or in the command scope, it made Git read no `config.worktree` (measured item 84). So the refusal judges that one file.
    - Without an intervening update (Q132), after `git sparse-checkout disable` and the extension unset in a submodule, `git submodule update` leaves the module's `config` as it was, inode included, since no file Git reads for the module then sets `core.worktree` (item 85). The update both positions added to the remedy, to restore the key, is not needed.
    - A repository `git clone --sparse` makes enables the extension itself, and reads the `config.worktree` a template gave it, though the template set no extension (item 86). So a template's `config.worktree` stays listed whether or not its `config` sets the extension, and the simplicity position's cut of that listing is refused (design DD23).
    - At `d089a694b3`, the engine's own reads already refuse a populated submodule whose configuration enables the extension, after the seat has run: their preflight runs decision 0164's predicate in every populated submodule (Measured, by reading). The arm now refuses it before any seat runs.
  - **What it measured:** Git 2.53.0, items 84 to 86, among them the remedy both positions left unmeasured.
  - **What it read:** decision 0164 ruling 4 and the four callers of its predicate, `worktree_config_enabled` (`hands/git.rs`); the preflight of every populated submodule in the engine's tree and gate reads (`engine/worktree.rs`, `engine/gate_read.rs`, `snapshot.rs`); and git-config(1)'s `extensions.*` and FILES sections (Measured, by reading).
- **Commission `1088b25`, 2026-12-20.** Adopted the change at `a0d1fc2e63` after the second analyze visit. Its 23 findings are Q118–Q140 below, in report order. D1, D3, D5–D9 and D14 give the decisions. The four deltas, DD24 and the existing breakdown follow them. The implementation baseline remains `d089a694b3`.
  - Rechecked items 64, 79, 84 and 85 and the last worktree prune with Git 2.53.0 on Linux (items 87–90). Traced span entry, verify dispatch, the guard and both mount paths. These observations measure Git and the current call order. They do not measure an implementation, a live box, macOS or coverage.
- **Commission `1088b25`, first clarify return at `6a4d328653`.** Adopted the existing change. Q141–Q149 answer the three Medium and six Low findings in report order. They refine D4–D8 and D14, the four deltas, DD25 and their implementation checks. Items 91–93 use isolated Linux fixtures with Git 2.53.0. Git LFS was unavailable. Its host tree and filtered output still require CI evidence.

## Why

Brokkr's delta reads (#1088 slice 1) hold only if the engine's own Git reads are honest. So no seat may change what Git takes direction from for the operated repository or any repository nested in it. That holds for the engine's Git and for the operator's next plain Git command. Rounds 18 and 19 were specified one layout at a time, and each review found the next route. The spec rounds that followed grew to 48 decisions by supporting each rare layout with more rules. On 2026-12-19 the operator ruled to support the commission's ordinary layouts, and to refuse anything else that routes Git's direction through seat-writable paths, typed and naming the path. This change states the class once in that form. Its general rules hold the routes of every shape they can record, with the commission's layouts as the tested floor, and every shape whose routes they cannot hold is refused before a seat runs.

## What Changes

- **The class is stated once** (`git-direction-class`).
  - **Direction** is what Git takes from the filesystem for a repository: its git, common and worktree directories, its configuration files, its hooks directory and its object directories. For a repository Git creates, it is also the template directory Git copies into the new git directory (Q58). Git copies that content as written, a symlink by its link, so an entry takes a git directory's meaning only in each copy, from where the copy stands. A template that holds a symlink, or a `commondir`, `objects/info/alternates`, `modules` or `worktrees` entry at its root, names each new repository's next step there, and refuses the arm (refusal 8, Q114).
  - **A route** is every object Git traverses or reads to reach direction: the `.git` entry, every path component, and every file that names the next step. A relative value in such a file resolves from a base that the path Git read the file by fixes, where a symlink on it stands and never where its target lies (Q65).
  - **Configuration** is every scope Git reads under the engine's environment, present or absent, wherever it lies. The routes a configuration file names, its hooks directories among them, are found by Git's listing of that file's keys, whatever the condition of the include that names it (Q61). Only a regular file is listed, and any other location names no keys (Q64). Configuration includes what Git reads for a repository only once it activates or creates one: a held module's own and a template's (Q110). A relative `core.hooksPath` that such a repository reads, one in the shared configuration among them, names no one directory, and refuses the arm (refusal 8). Git reads a repository's per-worktree configuration only where that repository's own `config` enables `extensions.worktreeConfig` (measured item 84). Under decision 0164 as amended, every arm checks each recorded repository’s own file independently. Every box build repeats the operated file check (Q115, Q118–Q120). In a layout that arms Git takes `core.worktree` from the repository’s own `config` alone.
  - **The engine's environment** gives Git direction only through the configuration it names, which is recorded. An environment that sets one of the six variables that name where Git takes a repository's direction besides configuration refuses the arm instead (refusal 7, Q63).
- **The class is closed in two ways, never by a list of files.**
  - **Recorded and refused:** each span's arm records every route and everything it reaches. At the span's close, before any engine read, a change refuses, typed, naming the canonical path.
  - **Refused by default:** a shape is held by the general rules above, and the class adds no rule for any one shape. A shape that gives Git a route those rules cannot hold refuses the arm, typed, naming its location under D3. The refusal table includes decision 0164. Every other shape is supported by the general rules. The commission's ordinary layouts are the floor the measurement tests, each under the boundaries named below, and a plain nested clone is tested beside them (D2). The checkout is the operated toplevel and every git or common directory in scope.
- **A refused arm runs no seat** (new; D3). The run parks before the seat launches, so no seat ever works over a layout the class refuses.
- **The walk follows no symlink** (D4).
  - It enters, in each repository's region, every directory that is tracked, holds a tracked path, or is not ignored by that repository.
  - A symlink there that names a directory inside the checkout which the walk does not enter refuses.
  - A directory of the arm's scope that stands at the close outside the scope refuses.
- **What ruling 2 removes.** Rules that supported rare layouts become refusals:
  - an operator's linked worktree inside the checkout, and ruling 1's main worktree there;
  - `.git` in another case or under HFS+ folding;
  - embedded bare repositories;
  - nested repositories whose worktree lies elsewhere, or that Git cannot use or list;
  - tolerated Git failures;
  - symlinks the walk followed into build trees and git directories.

  S34, S44, S45 and S48 go with them. S7, S25, S28, S35, S38, S39 and S43, and S27's HFS+ ruling, shrink.
- **The close check** (`git-direction-close-check`):
  - it records routes by their components and their resolution, and every object by the identity of its type;
  - it walks every git directory in scope, wherever it lies, and skips data by name, a symlink included;
  - it compares before it asks Git anything;
  - every Git question has a deadline of 120 seconds and a typed outcome, its answer is read whole, and any failure refuses (Q87 to Q90);
  - it keeps budgets, typed refusal locations and one resolver.
- **The box** (`git-direction-box`) pins the operated repository's own direction objects, and no nested repository's: the close check holds those at both boundaries (D9, amended in design, DD12). It binds no symlink, mounts only on what exists, mounts nothing the tree adds, and runs no route walk. It judges none of refusals 1 to 11 at build, and checks decision 0164 before selecting either store (Q80, Q120). It keeps its refusal of a symlinked `config`. It refuses an operated repository whose `objects` or `refs` is a symlink naming a store no mount shows, or whose alternates name an object directory no mount shows (D10, Q66).
- **Measurement** (`git-direction-measurement`):
  - a `strace` census on Linux and a mutation sweep on Linux and macOS;
  - ordinary work in every layout, and round 19 baselines for changed outcomes with removal controls for preserved successes (Q128);
  - the limits of each instrument, and exact coverage of 100%.
- **Records.** Decision 0166 is amended in place, status `proposed`. Decision 0164 ruling 4 and decision 0165 rulings 2 and 4 are amended in place where they say otherwise. The guide and the security model follow.

## Capabilities

### New Capabilities

- `git-direction-class`:
  - the class and its routes, and the configuration it covers under the engine's environment;
  - when it holds, and the premise that no seat process runs at the close;
  - the supported layouts by boundary, and refusal by default;
  - the repositories in scope, their regions, and the directories the walk enters;
  - the precedence of a tracked class member, what lies outside the class, and where the class is recorded.
- `git-direction-close-check`:
  - the arm's record, the arm's refusals, and the rule that a refused arm runs no seat;
  - the close's comparison and its order;
  - Git's questions: compare first, a deadline, typed outcomes;
  - the arm's check against Git;
  - data by name, ordinary work, budgets, typed refusal locations and one resolver.
- `git-direction-box`:
  - what the namespace box pins, where it mounts, and what it refuses and leaves alone;
  - that it mounts nothing of a nested repository and checks decision 0164 independently before either build path;
  - its in-box evidence, and the refusal of a symlinked `config` it keeps.
- `git-direction-measurement`:
  - the corpus, Git's behaviours, the census and the sweep;
  - ordinary work, and the tests that fail on round 19's code;
  - binding, what ran where, each instrument's limits, and exact coverage.

### Modified Capabilities

- None. No spec under `openspec/specs/` covers Git's direction.

## The operator's rulings

Verbatim. They bind the spec, the build and the review.

- 2026-12-15: "lock down .git: close the class at the boundary, not one file at a time".
- 2026-12-18, the threat model: "A seat without a boundary is already the operator: for it, .git direction findings are defence in depth (Medium at most), and a security hold needs a boxed (namespace/container) reach."
- 2026-12-18: "try to get it through end-to-end".
- 2026-12-18, on commissions: "you should NEVER write specs, the comission is a discussion, intent, that should go through a spec round!!!"
- 2026-12-19, ruling 1, on the open question: "Refuse that layout": "Typed refusal to arm when Git names a worktree inside the operated worktree that it doesn't enter, so the class closes by refusing the layout."
- 2026-12-19, ruling 2: "Yes, refuse by default": "Turns 'close the class' into: support the named ordinary layouts, refuse anything else that routes Git's direction through seat-writable paths. Stops the one-corner-at-a-time growth." The commission applies it to the whole specification.
- Standing rule: refusals keep the canonical path.

## The class, decided once

One rule closes every supported route: the close check records it and refuses any change, at both boundaries. The namespace box pins the operated repository's own direction objects where the seat could write them, and claims nothing more (D1, D9, design DD12). A shape whose routes these rules cannot hold is refused before a seat runs (D2, D3). By route element:

| Route element | Recorded at arm, compared at close | Namespace box, where the seat could write it |
|---|---|---|
| `.git` directory of a repository in scope | identity; walked as a git directory | the operated repository's: read-write self bind beneath read-only direction leaves; any other: not pinned, so the close holds it (DD12) |
| `.git` gitfile | bytes; its target's route, a relative one from the directory holding the entry (Q65) | the operated repository's: read-only self bind; any other: not pinned (DD12) |
| `.git` symlink; any other symlink on a route | its link; what it names is the route's next component, recorded in its own right | not pinned: mount(2) follows a symlink, so the close holds it |
| directory on a route; `core.worktree`'s target | identity: device and inode | self-bound where it is a pinned object's parent; otherwise the close holds it |
| a `core.worktree` value in a repository's own `config` | its route from the git directory: every component and its resolution (Q84) | not pinned; the operated repository's `config` read-only |
| content of a git or common directory | walked; data skipped by name, a symlink included; a regular file by digest and executable bit, never its inode | the operated repository's `config`, `config.worktree`, `commondir`, `gitdir`, `info/` and `worktrees/*/{commondir,config.worktree,gitdir}` read-only (a leaf that is a symlink keeps today's refusal, U8k); the rest stays writable for Git's lock-and-rename; any other repository's: not pinned (DD12) |
| default hooks directory | its route from `<common directory>/hooks`, which Git takes in a linked worktree too (Q111), and which a symlinked `hooks` continues through its link: every component and its resolution (Q104); walked whole, or absent | the operated repository's, where a real directory: an empty tmpfs; absent or a symlink: no mount; another repository's: not pinned (DD12) |
| `commondir` | bytes; its target's route, a relative one from the git directory (Q65) | the operated repository's: read-only; any other: not pinned |
| a linked worktree administration directory's `gitdir` | bytes compared at close. Resolve the target at arm only for refusal 5 and prune eligibility, relative to the administration directory (Q68, Q135). Validate a new entry separately under D7 | the operated repository's: read-only |
| a configuration file, a held module's or a template's own `config` and `config.worktree` among them (Q110), or a file an include key names, whatever its condition | digest, or absent, or its type, unreadable among them (Q69); only a regular file is listed for its keys (Q64); a relative include from the directory of the path Git opened the including file by (Q65); each pair of a file and its base listed once, by canonical path (Q70), with every reader inherited transitively (Q126) | the operated repository's `config` and `config.worktree` read-only; any other not pinned |
| every directory a `core.hooksPath` of a recorded configuration file names, whatever its include's condition (Q61), a relative one only where every repository that reads it has a region (refusal 8 otherwise, Q110); a template directory an `init.templateDir` of the shared configuration names (Q58) | its route from the path the value spells: every component and its resolution (Q104); walked whole where the route resolves, or absent. A template's walk follows no symlink in it, and the arm refuses one that holds a symlink, or a `commondir`, `objects/info/alternates`, `modules` or `worktrees` entry at its root (refusal 8, Q114) | not pinned |
| the global locations, and the system location `GIT_CONFIG_SYSTEM` names | digest, or absent, or its type, unreadable among them (Q64, Q69, Q74) | not pinned; outside the worktree and every declared `rw` bind it is not writable in the box |
| a variable of the engine's environment naming where Git takes direction besides configuration: `GIT_DIR`, `GIT_WORK_TREE`, `GIT_COMMON_DIR`, `GIT_OBJECT_DIRECTORY`, `GIT_ALTERNATE_OBJECT_DIRECTORIES`, `GIT_TEMPLATE_DIR` (Q63) | refused at arm, whatever its value (refusal 7) | — |
| `objects/info/alternates`, behind a symlinked `objects` too (Q55) | digest, or absent; each named directory's route and identity, a relative one from its object directory (Q65), and its own `info/alternates` | not pinned; the operated repository's, naming an object directory no mount shows, refuses the build (Q66) |
| a directory the walk enters | entered at arm and close by its region's own answers; one that stands at the close outside the scope refuses | not pinned |
| a symlink in a directory the walk enters, other than a `.git` entry | it must name a directory the walk enters, a path outside the checkout, or no directory; otherwise it refuses | not pinned |
| an entry a seat creates | refused as an addition, unless it is data or ordinary work | not preventable; the close holds it |
| a shape whose route the general rules cannot hold: refusals 1 to 11 | refused at arm, and no seat runs | not judged at build; one a call makes is refused at the span's close (DD12). Decision 0164's refusals are judged at build too (Q80) |

## The supported layouts, by boundary

These are the commission's ordinary layouts, the floor the measurement tests (D2). Each arms, works and closes clean under the boundaries marked, through the pins, through `Engine::drive`, and in the box where it builds (`git-direction-measurement`). A shape the list does not name, and no refusal names, is supported by the same general rules and by no rule of its own. The corpus tests a plain nested clone, and the other such shapes D2 names, beside these.

| Layout | Unboxed | Container boundary | Namespace box |
|---|---|---|---|
| a plain repository | yes | yes | yes |
| submodules: many, nested, with slashed names, uninitialized, deinit'ed | yes | yes | yes |
| git-lfs | yes | yes | yes |
| linked worktrees outside the checkout; the operated repository as one; a linked worktree's submodule | yes | yes | yes, with or without a private common store (decision 0138) |
| git-new-workdir | yes | yes | refused at build, naming the symlinked `config`, as since before round 17 (D10) |
| Android `repo`: the classic form, whose `.git` directory symlinks `objects`, `refs` and the rest, and the current form, whose `.git` is a symlink into `.repo/projects/` | yes | yes | refused at build, naming the symlinked `config` of the classic form, or, in the current form, the operated repository's `objects` symlink to a store no mount shows (D10) |
| a shared hooks directory: `core.hooksPath` absolute, or relative in the repository's own configuration (Q110), or `.git/hooks` a symlink in or out of the worktree | yes | yes | yes; a symlinked `.git/hooks` gets no mount |
| `git gc`, its prune of a stale worktree's administration directory included | yes | yes | yes, but the prune leaves that directory, whose leaves the box pins (Q75) |

Five limits stand beside the table:

- the namespace box refuses at build an operated repository whose pinned leaf is a symlink, as it refuses git-new-workdir's `config` (U8k). The corpus builds two such layouts beyond the floor, a symlinked `info/` and a symlinked `worktrees/<name>/commondir` (Q82);
- a linked worktree whose main worktree Git's main entry does not name refuses the arm. Its common directory is either not named `.git` and not bare (Q54), or its `config` sets `core.worktree` (Q57). This is refusal 5 (D11);
- a seat's initialization of a submodule the operator left uninitialized refuses at the close (D7);
- a relative `core.hooksPath` that a repository with no region reads refuses the arm: one in the shared configuration, or in a held module's or a template's configuration. This is refusal 8 (D5, Q110);
- a submodule, nested repository or held module whose own `config` enables `extensions.worktreeConfig`, as `git sparse-checkout` and `scalar clone` leave one, refuses the arm, as must the operated one on every boundary (Q119). This is decision 0164's refusal (D5, Q115, Q116).

The guide names each with its remedy.

## What the arm refuses

These, with decision 0164's, are exactly the shapes the class refuses (D2). Every refusal names the typed location in the third column. Paths are canonical. Refusal 7 and command-scope refusal 8 name the variable itself (D3, Q124). The arm refuses before any seat of the span runs (D3), and stops at its first refusal, in the one order D8 states (Q81). The box's build judges none of refusals 1 to 11, and keeps decision 0164's (D9, Q80). A shape a seat makes during a span refuses at that span's close as a change or an addition, and again at the next arm.

| # | Shape | Names | The guide's remedy |
|---|---|---|---|
| 1 | a nested `.git` entry for which Brokkr's resolution finds no directory holding `HEAD`: an empty directory, an empty or unparseable gitfile, a gitfile or symlink naming no such directory, a symlink loop, a special file | the entry | repair or remove it |
| 2 | an entry Git's discovery may open as `.git` under another name: another ASCII case, or code points HFS+ ignores | the entry | rename or remove it |
| 3 | the bare-repository shape in a directory the walk enters that holds no `.git` entry; or at the operated directory, or at an ancestor of it nearer than any `.git` entry, where Git's discovery takes it (Q105) | the directory | move it out of the checkout, or keep it in a form Git does not open, such as an archive. Where the operated directory is a bare repository or lies in one: operate a worktree of it instead, such as one `git worktree add` makes |
| 4 | a nested repository whose worktree, by Git's answer at arm, is not the directory holding its entry (Q59) | the entry | unset its `core.worktree`, or move it |
| 5 | a worktree Git names inside the checkout, other than the operated toplevel, a stale one's path included (ruling 1). An entry `git worktree list` gives that is itself a git or common directory names no worktree. An operated linked worktree whose main worktree nothing names also refuses: Git's main entry is then the common directory itself, not marked `bare` (Q54, D11). So does one whose common directory's `config` sets `core.worktree`, which places a main worktree Git's entry does not name (Q57) | the worktree; for a main worktree nothing names, the common directory; for `core.worktree`, that `config` | `git worktree move` it out of the checkout, or `git worktree prune` a stale one. For a main worktree nothing names: move the git directory into it as its `.git` and run `git worktree repair`, or operate the main worktree. For `core.worktree`: unset it in that `config`, or operate the main worktree |
| 6 | a symlink in a directory the walk enters, other than a `.git` entry, that names a directory inside the checkout which the walk does not enter, whether Git ignores the symlink or not | the symlink | remove it, or point it outside the checkout |
| 7 | in the process environment Brokkr runs under, judged before the arm reduces it (Q72): a location variable that is relative, holds a `.` or `..` component, or holds a newline (Q89); or, set to any value, one of the six variables that name where Git takes a repository's direction besides configuration: `GIT_DIR`, `GIT_WORK_TREE`, `GIT_COMMON_DIR`, `GIT_OBJECT_DIRECTORY`, `GIT_ALTERNATE_OBJECT_DIRECTORIES` and `GIT_TEMPLATE_DIR` (Q63) | the variable, with its value for display only (Q124) | make a location absolute, with no `.`, `..` or newline; unset a direction variable in the environment Brokkr runs under, and name a template directory by `init.templateDir` instead. In a linked worktree Git sets `GIT_DIR` for a `!` alias and a hook, so start Brokkr directly there, or unset `GIT_DIR` in that alias or hook (Q73) |
| 8 | an include path in any form but absolute, relative, or under `~/` with `HOME` set, such as `~user/` or `%(prefix)/`; a `core.hooksPath` in any form but absolute, relative and not empty, or under `~/` with `HOME` set, such as an empty value, `~user/` or `%(prefix)/` (Q61); an explicit nonempty shared `init.templateDir` in any form but absolute or under `~/` with `HOME` set, a relative one included (Q58, Q76, Q146); a `core.hooksPath`, or such an `init.templateDir`, that carries the `:(optional)` prefix (Q61); a relative `core.hooksPath` that a repository with no region reads, one in the shared configuration, in a held module's or a template's configuration, or in a file one of them includes (Q110); in a template's configuration, a relative include, or a `core.worktree` of any value (Q110); in a template directory, beneath its route's resolution, a symlink at any depth, or at its root a `commondir`, an `objects/info/alternates`, or an entry named `modules` or `worktrees`, whatever its type (Q114). A form Git cannot expand, `~user/` for a user that does not exist or `~/` with `HOME` unset, meets refusal 10 first wherever Git reads it: as an include, it fails every command in that repository, and as a `core.hooksPath`, the arm's hooks question (Q108) | the file that sets it, the command scope's variable that carries it, or the template's entry | spell it absolute or under `~/`, without the prefix, or unset it; an include path and a `core.hooksPath` may also be relative, a hooks path only where every repository that reads it has a region, as in the operated repository's own configuration. A held module's relative hooks path goes once the operator initializes the module before the run, or removes the key or the module's git directory, and a template's `core.worktree` is unset (Q110). A template's entry goes once a symlink is replaced by a copy of what it names, or the template directory itself is linked, and a `commondir`, alternates, `modules` or `worktrees` entry is removed (Q114). The same remedy serves a refusal 10 whose diagnostic names a path Git could not expand |
| 9 | a destination Git reports that the manifest does not record: an answer about a repository's own git, common or worktree directory, hooks directory, configuration files or alternates, or a global location `git var` names, never a worktree `git worktree list` names (D6) | the destination | none: a resolver defect, to be reported |
| 10 | a Git question whose outcome is not answered: failed, deadline reached, not started or unsettled, as where the Git program cannot start in a repository; an answer the arm cannot read whole into its typed report (Q87, Q88, Q90); or a nonregular index found before either data question (Q125) | the repository and the question, or that index | repair what Git cannot read, or make Git runnable |
| 11 | a budget exceeded | the path | keep the flood out of the git directory |
| — | decision 0164's: a primary `commondir`; `extensions.worktreeConfig` enabled in any recorded repository’s own `config`, an enabled result in the operated repository’s supplementary listing with includes, or an entry Git lists at the scope `worktree` for a repository with a region (Q115, Q116, Q118); a `.git` entry the pin cannot resolve | the entry, the primary `commondir`, the repository’s `config` for either file check, or the origin of the worktree row | For an included enable in the operated repository, unset that value in the include. For the extension in a submodule, nested repository or held module: in its worktree, `git sparse-checkout disable`, then `git config --unset extensions.worktreeConfig`, a held module initialized first with `git submodule update --init <path>`, or its git directory removed (item 85) |

## Measured

The prior visits used Git 2.53.0 on Linux outside a live seat namespace, in scratch repositories under a per-call `/tmp` with an isolated `HOME`. The implementation must assert these measurements again on CI hosts under `git-direction-measurement`. Items keep their numbers from `5c739554f3`. Items 27 and 31 went with the rules they supported (S34, S41). Items 41 to 51 are new with run `1088b23`, items 52 to 56 with `1088b24`’s spec round, items 57 to 61 with its design visit, items 62 to 68 with the revision that answers its analyze visit, items 69 to 73 with the revision that answers its seventh clarify visit, items 74 to 78 with the revision that answers its eighth, items 79 to 83 with the revision that answers its ninth, and items 84 to 86 with the second design visit. Items 87–90 are local Git checks from the specify seat of `1088b25` in isolated scratch directories, without launching a nested box. All were measured with no command scope in the environment.

1. **`commondir` is followed once.** With `A/commondir` naming `B` and `B/commondir` naming `C`, `git --git-dir=A rev-parse --git-common-dir` answered `B`.
2. **Hooks run on the inspection path.** A `post-index-change` hook ran on `git status` and `git diff` when they refreshed the index, and not on `git log`.
3. **A worktree file can be configuration.** With `include.path = ../tools/git.config` in `.git/config`, `git config --show-origin` answered `file:.git/../tools/git.config`, and that file's `core.fsmonitor` ran on `git status`.
4. **A condition follows HEAD.** An `includeIf.onbranch:feat/**.path` include's `core.fsmonitor` did not run on `main`, and ran once HEAD named `feat/x`.
5. **A relative hooks path resolves against the toplevel.** With `core.hooksPath = .githooks`, a hook there ran from the toplevel and from a subdirectory, and `git rev-parse --git-path hooks` answered `.githooks` and `../.githooks`.
6. **An embedded bare repository captures discovery.** Take a seat-creatable `src` holding a bare repository with `core.bare = false`, `core.worktree = ..` and a `core.fsmonitor`. From `src` and beneath it, `git rev-parse --absolute-git-dir` answered `src`, and `git status` ran the fsmonitor. `safe.bareRepository=explicit` refused it.
7. **A trace shows the spelled route and the absent probes.** `strace -f` of `git status` in the round-19 adversarial layout showed `newfstatat("../mods/lib/HEAD")` and `access("lib/../mods/lib/objects")`. It also showed probes of absent `commondir`, `hooks/post-index-change`, `info/attributes`, `info/grafts`, `objects/info/alternates` and `shallow` in both git directories.
8. **Git reports alternates.** `git count-objects -v` printed an `alternate:` line for each.
9. **Git names its global locations.** `git var GIT_CONFIG_GLOBAL` answered `$HOME/.config/git/config` and `$HOME/.gitconfig`. It answered `$XDG_CONFIG_HOME/git/config` first where that was set, and the one file `GIT_CONFIG_GLOBAL` named where that was set. With `HOME` unset it answered nothing and exited 1.
10. **Git probes absent configuration.** `git status` probed `/etc/gitconfig`, `$HOME/.config/git/config` and `$HOME/.gitconfig` with `access()`, each `ENOENT`. A `core.fsmonitor` in a `~/.gitconfig` created afterwards ran on `git status`.
11. **Git blocks on a FIFO.** Under a 3-second `timeout`, `git ls-files --stage` was killed with a FIFO index or a FIFO include target. The ignored listing was killed with a FIFO `.gitignore`, even under `core.excludesFile=/dev/null`.
12. **`.gitmodules` can neither run a program nor name a directory outside `modules/`.** `git submodule update --init` refused `update = !touch …` and ignored a submodule named `../../evil`.
13. **Deepening rewrites `shallow`.** A plain `git fetch` and `git gc` left it unchanged; `git fetch --deepen 1` rewrote it.
14. **Discovery through a symlink starts at its target.** In `A/lnk`, a symlink to `../B/sub`, `git rev-parse --absolute-git-dir` answered `B/.git`. Through `helpers`, a symlink to `.git/objects/evil/inner` holding a repository, it answered that repository.
15. **Data can shrink the walk.** After `git rm -r --cached src` and `src/` in `.gitignore`, the ignored listing named `src/`, and `git status` in `src` ran a planted repository's fsmonitor. A tracked `sub` replaced by a symlink to `.git/objects/evil` did the same.
16. **A file inside a directory can take it out of the walk.** With `out/.gitignore` holding `*`, the ignored listing named `out/`.
17. **An equal rewrite changes a file's inode, not its bytes.** `git config` set a value a file already held, directly or through git-new-workdir's `config` symlink. The file was left with a new inode and the same SHA-256.
18. **A split index writes its shared part.** Under `core.splitIndex=true`, `git add` and `git commit` wrote `.git/sharedindex.<40 hex>`.
19. **The close's two questions are fast.** Warm, on this checkout, the index question took 0.006 seconds and the ignored listing 0.024. On 100,000 tracked paths beside an ignored tree of 100,000 files, they took 0.044 and 0.19.
20. **The command scope names configuration files.** An `include.path` was carried by `GIT_CONFIG_COUNT`'s pairs or by `GIT_CONFIG_PARAMETERS`. Git reported it with origin `command line:`, and the included file's keys with `file:<path>`, and its `core.fsmonitor` ran on `git status`. Git refused a relative path there.
21. **Discovery walks up from a symlink's target.** Through `helpers`, a symlink to `.git/objects/ab/cd`, Git answered a repository at `.git/objects/ab/.git`. Where `.git/objects/ab` itself held the bare shape, it answered that directory.
22. **The ignored listing and empty directories.** With `--no-empty-directory` the listing omitted an empty ignored `build/`; without it, it named `build/`. It also named a directory left holding only ignored entries, though `git check-ignore` matched no pattern for it.
23. **Ignored symlinks.** A pattern `lnk` listed a symlink `lnk` as an ignored file; a pattern `lnk2/` did not match a symlink `lnk2`.
24. **A submodule's own ignore rules.** The superproject's listings named nothing beneath an initialized submodule; the submodule's own ignored listing named its `build/`.
25. **A sibling's relative hooks path.** With `core.hooksPath = .githooks` shared, `--git-path hooks` answered `.githooks` in the operated worktree and in a sibling linked worktree.
26. **Repositories with no worktree to ask from.** Git could not start in a deleted linked worktree, and `git -c gc.worktreePruneExpire=now gc` removed its administration directory. After `git submodule deinit -f lib`, Git found no repository in `lib` under the ceiling, and `.git/modules/lib` remained.
28. **Per-repository questions are fast.** In 24 initialized submodules of 50 tracked files, the 48 data questions took 0.11 seconds together, warm.
29. **A linked worktree a seat adds inside the checkout takes direction of its own.** After `git worktree add wt2`, a hook a seat wrote into `wt2/.githooks` ran on `git status` there. After `git worktree add build/wt` beneath an ignored `build/`, the operated status showed only `!! build/`, and `git worktree list` named `build/wt`.
30. **A deletion and a re-creation across spans.** `src` was untracked, ignored and removed, then made again with a planted repository. The ignored listing named `src/`, and `git status` there ran the marker. A new `src/gen/` ignored by a new `src/.gitignore` did the same in one span.
32. **`GIT_CONFIG_SYSTEM` moves the system location anywhere.** It named an absent file in the worktree. `git var GIT_CONFIG_SYSTEM` named that file, `git status` probed it, and a `core.fsmonitor` in a file created there ran.
33. **Git stops at a gitfile it cannot read.** A nested `.git` file holding `garbage`, or empty, answered `fatal: invalid gitfile format`, exit 128, and Git did not go on up. One naming a missing directory answered `not a git repository`.
34. **A nested repository Git cannot list.** With an unknown `extensions.*` key, or a truncated `index`, every question there answered `fatal`, exit 128.
35. **A nested repository can claim another directory as its worktree.** `vendor/y/.git` named a git directory whose `core.worktree` names the operated toplevel. `--show-toplevel` in `vendor/y` answered the toplevel, and its `core.fsmonitor` ran there.
36. **An operator's linked worktree inside an ignored directory takes direction of its own.** With `.worktrees/` ignored, `git worktree list` named `.worktrees/feature`, and a hook in its `.githooks` ran on `git status` there. Its gitfile, re-pointed to a repository planted beneath `.git/objects`, directed it while the operated status stayed `!! .worktrees/`.
37. **A stale worktree's path, brought back.** `git worktree list` marked a deleted in-tree worktree `prunable`. A gitfile written back at its path took the mark away, and a hook there ran.
38. **How Git reads the location variables.**
    - A relative `GIT_CONFIG_GLOBAL` was probed in the starting directory and again in the toplevel, and Git expanded no `~` there.
    - An empty `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM` named no location, and an empty `HOME` gave `/.config/git/config` and `/.gitconfig`.
    - After a symlink, Git read a `..` in `GIT_CONFIG_GLOBAL` as the kernel resolves it, while `git var` named it lexically. It read `GIT_CONFIG_SYSTEM` lexically.
39. **Git reads `GIT_CONFIG_NOSYSTEM` as a boolean.** `0`, `false` and an empty value read the system location; `1`, `yes`, `2` and `0x1` skipped it; `maybe` failed every command.
40. **An entry Git does not open bounds no region.** On a case-sensitive volume, Git did not open `X/.GIT`. So a planted repository in `X/build/evil` directed `git status` there, although `X/.GIT`'s own `info/exclude` ignored `build/`.
41. **Ruling 1's layout.** A repository `main` with a linked worktree `feature` was moved into `feature/inner/` and repaired with `git worktree repair`. `feature/.gitignore` names `inner/`.
    - From `feature`, `git worktree list --porcelain` named `feature/inner` first. It did so through discovery and through the engine's pinned invocation (`--git-dir`, `--work-tree`, `GIT_COMMON_DIR`) alike, and `git status --ignored` showed only `!! inner/`.
    - With `core.hooksPath = .githooks` in the shared configuration, a `post-index-change` hook in `feature/inner/.githooks` ran on `git status` in `inner`.
    - A linked worktree added at `feature/.wt/gone` and then deleted was listed with `prunable gitdir file points to non-existent location`.
42. **Git passes a nested `.git` entry that names no directory.** From a subdirectory holding an empty `.git` directory, a dangling `.git` symlink, or a FIFO `.git`, `git rev-parse --show-toplevel` answered the enclosing repository. From one holding a gitfile naming a missing directory, Git answered `not a git repository`.
43. **Git lists an inactive conditional include.** On `main`, `.git/config` held `includeIf.onbranch:feat/**.path` and `include.path`. `git config --list --show-origin --show-scope -z` listed both keys with origin `file:.git/config`.
44. **`git var` answers that a variable has no value, and an unset `HOME` names no global location** (Q48).
    - Under an empty `GIT_CONFIG_GLOBAL`, and with none of `HOME`, `XDG_CONFIG_HOME` and `GIT_CONFIG_GLOBAL` set, `git var GIT_CONFIG_GLOBAL` exited 1 with nothing on either stream. For a variable Git does not know, it exited 129 with a usage line.
    - With no `HOME`, `git status` probed `/etc/gitconfig` and `.git/config`, and no global location.
    - With `XDG_CONFIG_HOME` set and `HOME` unset, `git var` named `$XDG_CONFIG_HOME/git/config` alone, `git status` probed it, and a `core.fsmonitor` in a file created there ran.
    - With `HOME` set and `XDG_CONFIG_HOME` empty, `git var` named `$HOME/.config/git/config` and `$HOME/.gitconfig`, as with `XDG_CONFIG_HOME` unset.
45. **Git's main entry is the common directory itself wherever that is not named `.git`** (Q54).
    - **The entries.** `git worktree list --porcelain` gave as its main entry:
      - `.repo/projects/p.git` in `repo`'s current form, through discovery and through both pinned invocations;
      - `store.git` from the main worktree and from a linked worktree of a `git clone --separate-git-dir=store.git`;
      - `c.git`, marked `bare`, from a bare repository's linked worktree;
      - `.git/modules/lib` from a submodule's own worktree.

      From a plain repository's linked worktree and from a git-new-workdir checkout, where the common directory is named `.git`, it gave the directory holding it. A bare repository at `x/.git` gave `x`, marked `bare`.
    - **No worktree there.** The `--separate-git-dir` clone set no `core.worktree`. `git status` run by its own path in `store.git`, `.repo/projects/p.git` or `x` answered `fatal: this operation must be run in a work tree`. In `.git/modules/lib` it took the worktree that `core.worktree` names, `lib`.
    - **Ruling 1's layout with its git directory apart.** A `--separate-git-dir` clone's main worktree `m` was moved into `feature/inner/`, which its linked worktree `feature` ignores. `git worktree list` in `feature` named `store.git` and `feature`, and `git status --ignored` showed `!! inner/`. With `core.hooksPath = .githooks` in `store.git/config`, a `post-index-change` hook in `feature/inner/m/.githooks` ran on `git status` there.
46. **Git reads alternates through a symlinked `objects`** (Q55). A clone was made with `--reference` to a mirror, and a git-new-workdir checkout of it symlinked `objects`.
    - In that checkout, `git count-objects -v` reported the mirror's object directory as an alternate, through the symlink.
    - An object directory appended through `wd/.git/objects/info/alternates` made an object stored only there readable, and `count-objects` reported it.
47. **A seat's submodule initialization writes the superproject's configuration** (Q56).
    - **The initialization.** The operator left the submodule `lib` of a clone uninitialized. `git submodule update --init` then added to `.git/config` a `submodule "lib"` section with `active = true` and the `url`. It made `.git/modules/lib`, with 14 template hooks and `core.worktree = ../../../lib`, and wrote `lib/.git`.
    - **Direction taken from it.** A `core.fsmonitor` then set in `.git/modules/lib/config` ran on `git status` in the superproject, writing its marker in `lib`.
    - **Over initialized submodules.** `git submodule update`, and `git submodule update --init --recursive`, left `.git/config` and `lib/.git` as they were, inode included. They rewrote `.git/modules/lib/config` with the bytes it had, under a new inode. After `git submodule init` alone, `git submodule update` wrote nothing to `.git/config`. A submodule whose sparse checkout moved `core.worktree` into `config.worktree` differs: the first update writes it back with new bytes (item 85, Q117).
48. **A common directory's `core.worktree` places a main worktree `git worktree list` does not name** (Q57).
    - **The layout.** A repository `srv/x` kept its `.git` directory, and its linked worktree `feature` was operated, with `feature/.gitignore` naming `inner/`. `srv/x/.git/config` set `core.worktree` to `feature/inner`, and `core.hooksPath = .githooks`.
    - **What Git named.** From `feature`, `git worktree list --porcelain` named `srv/x` and `feature`, through discovery and through the engine's pinned invocation alike. `git rev-parse --show-toplevel` answered `feature` there. `git config --list --show-origin --show-scope` reported `core.worktree`, scope `local`, from `srv/x/.git/config`.
    - **What Git took.** From `srv/x`, `--show-toplevel` answered `feature/inner`. `git status` there ran a `post-index-change` hook in `feature/inner/.githooks`, while `git status --ignored` in `feature` showed only `!! inner/`.
    - **Where Git reads the key.** In a repository with its own `.git` directory, `core.worktree` moved the toplevel only when its own `config` set it. Set in a file that `config` includes, in the global scope, or in the command scope by `-c` or `GIT_CONFIG_COUNT`, it left the toplevel where it was. This was measured without `extensions.worktreeConfig`. Under it, Git takes the key from `config.worktree` too (item 84), which the arm refuses in every repository it records (Q115).
49. **A configured template directory seeds every repository Git creates** (Q58).
    - **The layout.** An isolated `HOME`'s `.gitconfig` set `init.templateDir` to the absolute `tpl/` in a clone's worktree. `tpl/` held a `config` setting `core.fsmonitor`, and an executable `hooks/post-checkout`. The clone's submodule `lib` was uninitialized.
    - **Direction taken from it.** `git submodule update --init` copied both into `.git/modules/lib` and ran the hook during the update. The superproject's next `git status` ran the fsmonitor, writing its marker in `lib`. `git clone` copied a global template too.
    - **The scopes.** A value set by `git -c`, or in the file `GIT_CONFIG_SYSTEM` named, was honoured. A value set only in a repository's own `config` was honoured neither by `git submodule update --init` there, nor by `git init` or `git clone` run in that repository, nor by `git init` run again over it.
    - **The forms.** A relative value was resolved against each new repository's own directory: `git init newA` read `newA/<value>`, and `git init` in an existing directory read `<value>` there. An empty value copied nothing, the installation's templates included. A value prefixed `:(optional)` was read when its directory existed. When it did not, Git read the value whole as a relative path (item 50). That corrects this item's earlier reading, that it named nothing (Q61).
    - **No template elsewhere.** `git worktree add` copied no template into the administration directory it made.
50. **Git reads a `:(optional)` prefix on `core.hooksPath` and `init.templateDir` as a condition on a path's existence** (Q61).
    - **`core.hooksPath`.** With `core.hooksPath = :(optional).myhooks` and no `.myhooks`, `git rev-parse --git-path hooks` answered `.git/hooks`, and a `post-index-change` hook there ran on `git status`. Once `.myhooks` was made, Git answered `.myhooks`, or `../.myhooks` from a subdirectory, and the hook made there ran instead.
      - Git judged the path from the toplevel: from a subdirectory holding a `.myhooks` of its own, it answered the default.
      - A dangling symlink at the path counted as absent.
      - `:(optional)~/hk`, and the prefix in the command scope, were read the same way.
      - With the global `core.hooksPath` naming a directory that existed, a local `:(optional)` value naming an absent path made Git answer `.git/hooks`.
    - **What Git lists.** `git config --list --show-origin` gave the raw value with its origin, `command line:` for the command scope. `git config --type=path --get core.hooksPath` printed nothing and exited 1 while the path was absent.
    - **`init.templateDir`.** With `init.templateDir = :(optional)<abs>/tpl`, Git copied `<abs>/tpl` where it existed. Where it did not, Git warned `templates not found in :(optional)<abs>/tpl`, and read the value whole as a path relative to where it created the repository.
      - `git init n1` copied a hook from `n1/:(optional)<abs>/tpl/hooks`, and `git clone` copied one from that path beneath the directory it started in.
      - In a superproject whose worktree held `:(optional)<abs>/tpl/hooks/post-checkout` and `:(optional)<abs>/tpl/config`, `git submodule update --init` copied both into `.git/modules/lib` and ran the hook. The superproject's next `git status` ran the `core.fsmonitor` that `config` set.
    - **Read literally.** `include.path = :(optional)inc.cfg` in `.git/config` included `.git/:(optional)inc.cfg`, and so did `includeIf.onbranch:*.path` with that value. With `core.worktree = :(optional)<abs>`, `git rev-parse --show-toplevel` failed with `cannot chdir to ':(optional)<abs>'`, by discovery and by `--git-dir`.
    - **An empty `core.hooksPath`.** Git looked for each hook at the filesystem's root: `git rev-parse --git-path hooks/post-commit` answered `/post-commit`.
    - **A program's path.** With `core.fsmonitor = :(optional)tools/fsmon`, Git ran nothing while `tools/fsmon` was absent, and ran it once it existed.
51. **A hooks path in an inactive conditional include** (Q61). `.git/config` held `includeIf.onbranch:feat/**.path = ../tools/feat.cfg`, and `tools/feat.cfg` set `core.hooksPath = .feathooks`.
    - On `main`, `git rev-parse --git-path hooks` answered `.git/hooks`. `git config --list --show-origin` gave the `includeIf` key and no `core.hooksPath`, while `git config --file tools/feat.cfg --list` gave it.
    - After `git switch -c feat/x`, Git answered `.feathooks`, and a `post-index-change` hook written there ran on `git status`.
52. **`GIT_TEMPLATE_DIR` names a template directory no listing shows** (Q63).
    - **The layout.** A clone's submodule `lib` was uninitialized, and its worktree held `tpl/`, with a `config` setting `core.fsmonitor` and an executable `hooks/post-checkout`. No scope set `init.templateDir`.
    - **Direction taken from it.** Under `GIT_TEMPLATE_DIR` naming `tpl`, `git submodule update --init` copied both into `.git/modules/lib` and ran the hook. The superproject's next `git status` ran the fsmonitor, writing its marker in `lib`.
    - **What Git lists.** Neither `git config --list --show-origin` nor `git var -l` named the variable or its directory.
    - **Its precedence and forms.** With a global `init.templateDir` naming an empty directory, `git init` copied the variable's hook and `config`. An empty variable copied nothing, setting aside a global `init.templateDir` naming `tpl`. A relative one was read beneath each new repository: `git init x2` copied `x2/tpl`.
53. **Git takes the other variables that name direction** (Q63). In a repository `op`, the operator's plain Git took:
    - from `GIT_DIR` naming another repository's git directory, that directory, and `git status` in `op` ran that repository's `core.fsmonitor`;
    - from `GIT_WORK_TREE`, its toplevel; from `GIT_COMMON_DIR`, its common directory and the `config` there;
    - from `GIT_OBJECT_DIRECTORY`, its object directory; from `GIT_ALTERNATE_OBJECT_DIRECTORIES`, an alternate that `git count-objects -v` reported.

    `GIT_CONFIG` changed what `git config` read, and `git status` did not run the `core.fsmonitor` its file set. Git set `GIT_EXEC_PATH` for an alias's command and for a hook, and `GIT_INDEX_FILE` for a commit's hook. In a linked worktree it also set `GIT_DIR` for both (item 61, Q73).
54. **A configuration location of each type** (Q64).
    - **`git config --file <path> --list`** exited 0 for a regular file, through a symlink too, and for `/dev/null`, with nothing for the latter. It exited 128 for an absent path, a dangling symlink, a directory, a socket and an unreadable file, and blocked on a FIFO until a 3-second `timeout` killed it.
    - **Git's own reading.** As the global location, or as the target of an include that applies, an absent path or a dangling symlink was skipped, and `/dev/null` read as empty. A directory or a socket failed every command with exit 128, and a FIFO blocked it. An unreadable global file was skipped, and an unreadable included one failed.
    - **An inactive include.** `includeIf.onbranch:feat/**.path` naming a directory, a socket or a FIFO left `git status` on `main` at exit 0.
55. **Git takes a relative value's base from the path it read the file by, not from a symlink's target** (Q65).
    - **Includes.** In a git-new-workdir shape, whose `wd/.git/config` was a symlink to `orig/.git/config` holding `include.path = ../tools/x.cfg`, Git in `wd` read `wd/tools/x.cfg`. With `~/.gitconfig` a symlink to `dotfiles/gitconfig` holding `include.path = extra.cfg`, Git read `$HOME/extra.cfg`. With `.git/config` including `../conf/main.cfg`, a symlink to `../vendor/main.cfg` holding `includeIf.onbranch:feat/**.path = feat.cfg`, Git read `conf/feat.cfg` once HEAD named `feat/x` and ran its `core.fsmonitor`. It never read `vendor/feat.cfg`.
    - **A gitfile.** With `lib/.git` a symlink to `d1/d2/gf` holding `gitdir: ../real`, `git rev-parse --absolute-git-dir` in `lib` answered `real`, not `d1/real`.
    - **`commondir`.** With a linked worktree's `commondir` a symlink to `aux/a/b/cd` holding `../..`, Git answered the repository's `.git` as the common directory.
    - **Alternates.** With `objects/info/alternates` a symlink to `aux/p/q/alt` holding a relative entry, Git resolved it from the object directory: `git count-objects -v` reported the mirror reached from there, and Git's error for an absent entry named `<git dir>/objects/<entry>`.
56. **A store whose alternates' mirror is hidden** (Q66). A `git clone --reference` of a mirror held no objects of its own. With the mirror moved away, as a box that does not mount it would leave it, `git status` in the clone failed with `fatal: bad object HEAD` and `git commit` with `fatal: could not parse HEAD`, each exit 128. After `git repack -a -d` and the removal of `objects/info/alternates`, both succeeded with the mirror away, and `git fsck` reported nothing.

57. **Git reads the command scope before its own `-c`** (design DD8). `git config --show-origin --show-scope --get-all x.y`, with `x.y` set by `GIT_CONFIG_COUNT`'s pair, by `GIT_CONFIG_PARAMETERS` and by `-c`, printed `count`, `params` and `dashc`, each `command line:`, in that order. A `core.fsmonitor` that either variable set, or that a file either variable included set, ran on `git status`, and did not run on `git -c core.fsmonitor=false status`.
58. **`git submodule update` rewrites each module's `config`, and fails where it cannot** (design DD12). Over an initialized submodule, `git submodule update` rewrote `.git/modules/lib/config` under a new inode. With `config.lock` already present, or with `.git/modules/lib` not writable, it failed with `fatal: could not set 'core.worktree' to '../../../lib'`, exit 128, and so did `git submodule update --init --recursive`. By reading, the box at `d089a694b3` binds that `config` read-only (`bind_git_dir_leaves`, reached through `bind_modules`), and rename(2) onto a mountpoint fails, the reading D7 rests on for `.git/config`.
59. **Relative worktree paths** (Q68). With `-c worktree.useRelativePaths=true`, with `--relative-paths`, or by `git worktree repair --relative-paths` over an absolute worktree, the first relative worktree rewrote `.git/config`, raising `core.repositoryformatversion` from 0 to 1 and adding `extensions.relativeWorktrees = true`. A second relative add, and an absolute add once the extension was set, left `.git/config` unchanged. The administration directory's `gitdir` held `../../../../o/.git`, which names the worktree's gitfile from the administration directory, and that gitfile held `gitdir: ../r/.git/worktrees/o`.
60. **Unreadable configuration, and an include loop** (Q69, Q70).
    - With `~/.gitconfig` at mode 000 and setting `core.fsmonitor`, `git status` and `git config --list --show-origin` exited 0 and ran nothing, and `git var GIT_CONFIG_GLOBAL` still named both global locations. `lstat` answered a regular file, and opening it failed with `EACCES`.
    - With `~/.config/git` at mode 000 holding a `config` that set `core.fsmonitor`, `git status` exited 0 with a warning that it could not access `~/.config/git/ignore`, and ran nothing, and `lstat` of the file failed with `EACCES`. After `chmod 755` of the directory, `git status` ran the fsmonitor.
    - With `.git/a.cfg` including `d/../a.cfg`, an inactive `includeIf.onbranch:` include of `a.cfg` left `git status` at exit 0. Once `include.path = a.cfg` was set, every command failed with `exceeded maximum include depth (10)`, exit 128.
61. **Git hands `GIT_DIR` to an alias and a hook in a linked worktree** (Q73). In a main worktree, a `!` alias's command received none of `GIT_DIR`, `GIT_WORK_TREE` and `GIT_COMMON_DIR`, and a commit's `post-commit` hook received `GIT_EXEC_PATH` and `GIT_INDEX_FILE`. In a linked worktree, both also received `GIT_DIR`, and neither `GIT_WORK_TREE` nor `GIT_COMMON_DIR`.
62. **A module's `core.worktree` route runs through a symlink** (Q84). In a superproject with the submodule `lib`, a tracked symlink `w` named `.`, and `.git/modules/lib/config` set `core.worktree = ../../../w/lib` and `core.hooksPath = .hk`.
    - `git rev-parse --show-toplevel` in `lib` answered `lib`, and `git commit` there ran `lib/.hk/post-commit`.
    - After `w` alone was re-pointed to `alt`, with the module's `config` and `lib/.git` unchanged, Git in `lib` answered `alt/lib`, and `git commit` there ran `alt/lib/.hk/post-commit`.
63. **A relative `core.worktree` resolves from the git directory as the kernel reaches it** (Q84). With `.git/modules` a symlink to `../store/x/modules`, the module's own `core.worktree = ../../../lib` led from the module's git directory, where it lies, to `store/lib`. Every command in `lib` failed with `fatal: cannot chdir to '../../../lib'`.
64. **How Git frames each answer** (Q89). In a repository beneath a directory whose name held a newline:
    - `git rev-parse -z --absolute-git-dir --git-common-dir --show-toplevel` printed a line `-z`, then each answer ended by a newline, so the newline in the path could not be told from a separator. `--absolute-git-dir` asked alone printed the path and one newline, the inner newline kept. `--git-common-dir` and `--git-path hooks` answered relative paths unless asked with `--path-format=absolute`.
    - `git version -z` and `git count-objects -v -z` failed with `unknown switch 'z'`, and `git var -z` printed its usage.
    - `git var GIT_CONFIG_GLOBAL` printed each location on a line of its own. Under a `HOME` holding a newline, it printed that newline raw.
    - `git config --list --show-origin --show-scope -z` printed scope, NUL, origin, NUL, then the entry. `--show-scope` alone prefixes just scope and NUL. `git config --file <f> --list -z` prints the entry alone. Each entry is `key NUL` for a bare key or `key LF value NUL` for an explicit value, including zero bytes for an empty value (Q123, item 87).
    - `git worktree list --porcelain -z` ended each attribute with NUL and each worktree with an empty one. `git ls-files --stage -z` and the ignored listing with `-z` ended each path with NUL, the newline kept.
65. **Git quotes an alternate it prints, and reads a quoted one** (Q89). `git count-objects -v` printed an alternate whose path held `"` and `é` as `alternate: "…mir\"\303\251/.git/objects"`. Git read the same C-quoted line from `objects/info/alternates`. `git clone --reference` of a mirror whose path held a newline wrote that path raw, and Git then read the line as two alternates and failed on both.
66. **Git lists a command-scope key in its own form, and in order** (Q91). `GIT_CONFIG_KEY_0=core.hooksPath` was listed as `core.hookspath`, and `includeIf.onbranch:Feat/**.Path` as `includeif.onbranch:Feat/**.path`: the section and the name lower-cased, the subsection as written. `Core.HooksPath` in `GIT_CONFIG_PARAMETERS` was listed as `core.hookspath`. With a pair, `GIT_CONFIG_PARAMETERS` and `-c` all set, the three `command line:` entries came in that order (item 57).
67. **`git gc` exits 0 when it cannot prune a stale worktree** (Q75). A stale worktree's administration directory was made undeletable, mode 555 standing in for the box's mountpoints. `git -c gc.worktreePruneExpire=now gc` and `git worktree prune --expire now` each printed `error: failed to delete '.git/worktrees/gone'` and exited 0, and the directory stayed. Once it was writable, `git worktree prune` removed it.
68. **The reported route, armable, moved by its symlink alone** (Q98). In the worktree, `mods` was a symlink to a directory outside the checkout holding the module git directory, with `core.worktree` unset there, and `lib/.git` held `gitdir: ../mods/lib`. `git status` in the superproject exited 0. `mods` alone was then re-pointed to a copy whose `config` set `core.fsmonitor`, with `lib/.git` unchanged, and the superproject's next `git status` wrote `lib/M`.
69. **A symlink on a hooks or template route moves it** (Q104).
    - With `core.hooksPath = .hk/hooks` and a tracked symlink `.hk` naming `tools`, `git commit` ran `tools/hooks/post-commit`. After `.hk` alone was re-pointed to `evil`, with the value unchanged, `git commit` ran `evil/hooks/post-commit`. `git rev-parse --git-path hooks` answered `.hk/hooks` both times. With `--path-format=absolute` it answered `tools/hooks`, then `evil/hooks`: the resolution alone.
    - With a global `init.templateDir` naming `<worktree>/tl/tpl` and a worktree symlink `tl` naming `good`, `git init` copied `good/tpl`. After `tl` alone was re-pointed to `evil`, with the value unchanged, `git init` copied `evil/tpl`'s hook and its `config`, and `git status` in the new repository ran the `core.fsmonitor` that `config` set.
    - With `.git/hooks` a symlink to `../.hk2/hooks` and a tracked symlink `.hk2` naming `tools2`, `git commit` ran `tools2/hooks/post-commit`. After `.hk2` alone was re-pointed to `evil2`, with the `.git/hooks` link unchanged, it ran `evil2/hooks/post-commit`.
70. **Git's discovery takes a bare repository nearer than any `.git` entry** (Q105).
    - From a bare repository `b.git`, and from its subdirectory `b.git/x/y`, with no `.git` entry in any ancestor, `git rev-parse --absolute-git-dir` answered `b.git`, and `--show-toplevel` exited 128. A `reference-transaction` hook in `b.git/hooks` ran on `git update-ref` from `b.git/x/y`. Under `safe.bareRepository=explicit`, Git refused the repository.
    - With `r/.git` a repository and `r/x` a bare repository, Git answered `r/x` from `r/x/y`. With `b.git` bare and `b.git/w/.git` a repository, it answered `b.git/w/.git` from `b.git/w`.
    - A directory `s` holding only `HEAD` and a `commondir` naming a bare repository was taken as a git directory from `s/z`, with that repository as its common directory.
71. **A `~` inside an absolute location is a character** (Q106). Under `HOME=<d>/u~old`, `git var GIT_CONFIG_GLOBAL` named `<d>/u~old/.config/git/config` and `<d>/u~old/.gitconfig`, and `git status` ran the `core.fsmonitor` that `<d>/u~old/.gitconfig` set.
72. **A directory without search permission can be inspected, not searched** (Q107). With `~/.config/git` at mode 000, `lstat` of it answered a directory of mode 0, and `lstat` of `~/.config/git/config` failed with `EACCES`.
73. **Git fails where it reads a path it cannot expand** (Q108).
    - `include.path = ~nosuchuser9/x.cfg` in `.git/config` made `git status` and `git rev-parse --absolute-git-dir` exit 128 with `could not expand include path`. So did `git config --file .git/config --list -z` run in the repository, while the same listing run outside any repository exited 0. `include.path = ~/x.cfg` under an unset `HOME` failed the same way, and so did `include.path = ~nosuchuser9/x.cfg` in the global configuration, in any repository.
    - The same values in an `includeIf.onbranch:feat/**.path` left `git status` and `git config --list --show-origin` at exit 0 on `main`. So did `core.hooksPath = ~nosuchuser9/h` in a file only such an include names, and the listing of that file gave the raw value.
    - `include.path = %(prefix)/<absent>` and `~<an existing user>/<absent>` left `git status` at exit 0, and Git listed the raw value.
    - `core.hooksPath = ~nosuchuser9/h` made `git rev-parse --git-path hooks`, `git status` and `git commit` exit 128 with `failed to expand user dir`, and so did `~/h` under an unset `HOME`. `git rev-parse --absolute-git-dir` and `--show-toplevel`, both configuration listings, `git count-objects -v` and `git worktree list` exited 0 there. `%(prefix)/<h>` answered `/usr/<h>`, and `~<an existing user>/<h>` a path in that user's home, each at exit 0.
    - A global `init.templateDir = ~nosuchuser9/t` left `git status`, `git rev-parse` and `git config --list` at exit 0, and only `git init` failed, exit 128.
74. **A held module's worktree is the path data gives when Git activates the module** (Q110).
    - **Deinit.** After `git submodule deinit -f lib`, `lib` was empty and `.git/modules/lib` remained, its `config` no longer setting `core.worktree`.
    - **Moved by data.** A seat's `git mv lib lib2` then moved the gitlink in the index and the path in `.gitmodules`, and changed nothing in `.git/modules/lib`.
    - **Activated there.** Under a global `core.hooksPath = .githooks`, with a hook a seat wrote at `lib2/.githooks/post-checkout`, the operator's `git submodule update --init` registered the module for `lib2`. It wrote `core.worktree = ../../../lib2` in the module's `config` and `gitdir: ../.git/modules/lib` in `lib2/.git`, checked out into the non-empty `lib2`, and ran that hook.
    - **Its own hooks path.** With the module's own `core.hooksPath = .mh`, and a hook in both `lib/.mh` and `lib2/.mh`, the same activation ran `lib2/.mh/post-checkout` alone.
75. **Git reads a held module's own configuration once it activates the module** (Q110). A deinit'ed module's `config` set `include.path = ../../../tools/x.cfg` and an absolute `core.hooksPath`.
    - `git config --file .git/modules/lib/config --list -z`, run in the superproject, exited 0 with those raw keys among the module's own.
    - The superproject's `git status` ran nothing of the module's while it was held, before and after a seat set `core.fsmonitor` in the tracked `tools/x.cfg` and wrote a hook into the absolute hooks directory.
    - The operator's `git submodule update --init` then ran that hook and that fsmonitor, and the superproject's next `git status` ran the fsmonitor again. From `lib`, `git config --show-origin` gave `file:<superproject>/.git/modules/lib/../../../tools/x.cfg`, so the include's base was the module's git directory.
76. **A shared relative hooks path directs a repository Git creates** (Q110). In a superproject that ignores `build/`, a seat made a repository at `build/evil` whose commit held an executable `.githooks/post-checkout`. It wrote a `.gitmodules` entry for `x` with that URL, and added the gitlink `x` with `git update-index --add --cacheinfo`. Under a global `core.hooksPath = .githooks`:
    - with Git's default `protocol.file.allow`, the operator's `git submodule update --init` failed with `fatal: transport 'file' not allowed`;
    - once the operator's global configuration set `protocol.file.allow = always`, as the corpus's does to build its submodules, the same command cloned the seat's repository into `x` and ran the hook it fetched. From `x`, `git rev-parse --git-path hooks` answered `.githooks`.
77. **A template's own configuration becomes each new repository's** (Q110). A global `init.templateDir` named an absolute `tpl`.
    - **An absolute include.** With `tpl/config` setting `include.path` to the absolute path of a tracked file in a superproject's worktree, `git submodule update --init` of an uninitialized gitlink copied the include into `.git/modules/lib/config`. Once a seat had set `core.fsmonitor` in that file, the superproject's next `git status` ran it.
    - **Relative values.** `include.path = ../rel.cfg` in `tpl/config` was read by the repository `git init n2` made as `n2/rel.cfg`, from its new git directory, and the `core.fsmonitor` there ran on `git status` in `n2`. `core.hooksPath = .th` answered `.th` in the repository `git init n3` made.
    - **`core.worktree`.** A `core.worktree` in `tpl/config` was copied into the repositories `git init` and `git clone` made, and `git rev-parse --show-toplevel` in each answered the directory it named.
    - **`config.worktree`.** `git init` copied `tpl/config.worktree` too. With `tpl/config` setting `extensions.worktreeConfig = true`, the new repository took its `core.hooksPath` from `.git/config.worktree`, at `core.repositoryformatversion = 0`.
78. **A linked worktree's default hooks are its common directory's** (Q111). In `feature`, a linked worktree of `main`:
    - `git rev-parse --absolute-git-dir` answered `main/.git/worktrees/feature`, which held no `hooks`, and `git rev-parse --path-format=absolute --git-path hooks` answered `main/.git/hooks`.
    - With `main/.git/hooks` an absolute symlink to `feature/.hk3/hooks`, and `.hk3` a tracked symlink naming `tools3`, `git commit` in `feature` ran `tools3/hooks/post-commit`. After `.hk3` alone was re-pointed to `evil3`, with the `main/.git/hooks` link unchanged, it ran `evil3/hooks/post-commit`, and `--git-path hooks` in `main` answered `feature/evil3/hooks`.
79. **Git copies a template's symlink as written, and resolves it from each new git directory** (Q114). A global `init.templateDir` named an absolute `srv/tpl`.
    - **A relative `hooks`.** With `srv/tpl/hooks` a symlink to `../hk`, `git init n1` made `n1/.git/hooks` a symlink to `../hk`, and `git commit` in `n1` ran `n1/hk/post-commit`. With the link `../../../hk`, a superproject's `git submodule update --init` of an uninitialized gitlink `lib` with no `.git/modules/lib` (precondition corrected in Q122, item 89) made `.git/modules/lib/hooks` the same link, which led to the superproject's worktree `hk`, and the command ran the `post-checkout` written there.
    - **At depth.** With `hooks/post-commit` a symlink to `../../bin/pc`, the new repository's hook was the same link, and `git commit` there ran `bin/pc` in its own worktree.
    - **Absolute.** An absolute `hooks` symlink was copied as written, and `git commit` ran the hook in its target. A `config` that was an absolute symlink stayed one in the new repository, and `git init` wrote its `core` keys, `repositoryformatversion`, `filemode`, `bare` and `logallrefupdates`, through the link into the target.
80. **A template's `commondir` becomes each new repository's common directory** (Q114).
    - **Absolute, into an ignored directory.** It named `sp/build/c.git`, where `sp/.gitignore` names `build/` and a seat had made a bare repository with a `post-commit` hook and a `core.fsmonitor`. `git init n1` took it as its common directory, and `git commit` in `n1` ran both.
    - **On the operator's activation.** The superproject's `git submodule update --init` creating a fresh `.git/modules/lib` for `lib` (Q122) then failed, exit 1, its retry hitting `BUG: refs/files-backend.c:3179`. It left `.git/modules/lib` with that `commondir` and `lib/.git` naming it, and the superproject's next `git status` ran the seat's `core.fsmonitor`.
    - **Naming nothing.** Where the named directory did not exist, `git init` failed, exit 1 or 128 by where the path stopped, and left a git directory with no `HEAD`, which no Git command took as a repository.
    - **Relative.** `../../c2.git` named `c2.git` from `n2` and `d/c2.git` from `d/n3`.
81. **A template's alternates are copied** (Q114). With `objects/info/alternates` in the template naming a mirror's object directory, `git count-objects -v` in the repository `git init` made reported that alternate.
82. **A template's `modules/` and `worktrees/` are copied** (Q114).
    - A template held `modules/lib`, a git directory whose `config` set `core.fsmonitor`. `git clone` of a superproject copied it into `.git/modules/lib`. `git submodule update --init` used it, writing `core.worktree = ../../../lib` and keeping the fsmonitor, and the superproject's next `git status` ran it.
    - A template held `worktrees/x`, with a `gitdir`, a `commondir` of `../..` and a `HEAD`. `git worktree list --porcelain` in the repository `git init` made named `x`'s worktree, marked `prunable`.
83. **What Git neither copies nor reads from a template** (Q114).
    - **Dot-names.** Git copied no entry whose name began with `.`, at the root or in `hooks/`: a directory, a file and a symlink.
    - **A special file.** A FIFO made `git init` print `error: ignoring template <path>/fifo`, copy nothing for it, and exit 0.
    - **A root `gitdir`.** With a `gitdir` file at the template's root, `strace` of `git status`, `git rev-parse --git-dir`, `git worktree list`, `git commit`, `git gc` and `git worktree prune` in the new repository showed no access to the `gitdir` at its git directory's root, while `git status` alone opened its `HEAD` six times.
    - **A `HEAD`.** A template `HEAD` holding `ref: refs/heads/trunk`, the idiom that predates `init.defaultBranch`, was kept by `git init`, which exited 0.
84. **Git reads per-worktree configuration only where a repository's own `config` enables it** (Q115). Each repository's `.git/config.worktree` set a `core.fsmonitor`.
    - **Where Git takes the extension.** With `extensions.worktreeConfig` set in `.git/config`, at `core.repositoryformatversion` 0 or 1, or as a bare key, `git status` ran the fsmonitor, and `git config --list --show-scope` gave its entry the scope `worktree`. It did so under `-c extensions.worktreeConfig=false` too. Set only in a file `.git/config` includes, by `include.path` or by an `includeIf.onbranch:` include whose condition held, in the global configuration, by `-c`, by a `GIT_CONFIG_COUNT` pair or by `GIT_CONFIG_PARAMETERS`, it ran nothing, and no entry had that scope.
    - **`core.worktree`.** With the extension set, a `core.worktree` in `config.worktree` naming another directory made `git rev-parse --show-toplevel` answer that directory. With the extension set to `false`, Git answered the repository's own.
    - **A linked worktree.** In a nested repository's linked worktree, `git config --worktree` wrote `<common directory>/worktrees/<id>/config.worktree`, and Git took its `core.hooksPath` at the scope `worktree`.
    - **The scopes Git lists.** A repository's listing gave each entry one of five scopes: `system`, `global`, `local`, `worktree` and `command`. An included file took its includer's scope. `git config --file <f> --list --show-scope` gave `command`.
85. **A sparse checkout in a submodule, its deinit, and its undoing** (Q115 to Q117). A superproject held the initialized submodule `lib`.
    - **The sparse checkout.** `git sparse-checkout set d1` in `lib` removed `core.worktree` from `.git/modules/lib/config` and set `extensions.worktreeConfig = true` there. It wrote `core.worktree = ../../../lib`, `core.sparseCheckout` and `core.sparseCheckoutCone` to the module's `config.worktree`.
    - **The updates.** The next `git submodule update` wrote `core.worktree = ../../../lib` back into `config`, new bytes. A second, and `--init --recursive`, rewrote it with the bytes it had.
    - **Deinit.** `git submodule deinit -f lib` warned `Could not unset core.worktree setting in submodule 'lib'`, and left the extension in `config` and `core.worktree` in `config.worktree`.
    - **Undoing it on a separate fixture with no intervening update** (Q132). `git sparse-checkout disable` in `lib` checked every path out and left the extension set. `git config --unset extensions.worktreeConfig` there removed it. After that, `git submodule update` and `git submodule update --init --recursive` left the module's `config` as it was, inode included, and the superproject's `git status` was clean. With the extension unset and the sparse checkout not disabled, `lib`'s index kept its skip-worktree entry.
    - **A held module.** Over the deinit'ed module, `git submodule update --init lib` activated it sparse and wrote `core.worktree` into `config`. The same two commands in `lib` then checked every path out, and the next update rewrote `config` with the bytes it had.
86. **A repository Git creates can enable the extension itself** (design DD23). A global `init.templateDir` named a template holding only a `config.worktree` that set a `core.fsmonitor`. `git clone --sparse` made a repository with `extensions.worktreeConfig = true` and a `config.worktree` holding the template's key beside its own sparse keys, and `git status` there ran the fsmonitor. `git init` copied the file and ran nothing, until `git sparse-checkout init` enabled the extension.
87. **Two configuration readings** (Q118, Q123). In an isolated HOME with system configuration disabled on Linux, Git 2.53.0 listed an own `extensions.worktreeConfig = true` followed by an included `false` as two local entries in that order. With no `config.worktree` it gave no worktree entry. The common `config` alone (`--file … --no-includes`) gave true. After adding a harmless `sample.key` to `config.worktree`, the scoped listing contained that worktree row. With the included false unchanged, a bare enable also yielded that row. An explicit empty or false value did not. In all three item 64 framings, bare, empty and multiline entries ended in `key\0`, `key\n\0` and `key\none\ntwo\0` respectively.
88. **Last prune** (Q121). With a removed external worktree `gone`, `git -c gc.worktreePruneExpire=now gc` removed the sole child and its `worktrees/` parent. With a live sibling it removed only `gone`. In a third repository it removed an already empty parent.
89. **Template copy** (Q122). With the same local source and template, a fresh nonrecursive clone had no module store. Its `submodule update --init lib` created the store with both the template marker and the hooks symlink. After `submodule deinit -f lib` in the initialized fixture the store remained, and reactivation copied neither. This check measured copying, using an inert marker. The earlier hook observation in item 79 requires the fresh case.
90. **Two histories for item 85** (Q132). In two initialized modules after `sparse-checkout set d1`, only one superproject ran `submodule update` before the two remedy commands. Only that module's `config` then contained `core.worktree`. Both later updates, plain and `--init --recursive`, replaced the inode there and preserved it in the other module. All four preserved bytes and left status clean.
91. **Where Git can start** (Q142). In an isolated worktree, `git -C <path> rev-parse --absolute-git-dir` and `git -C <path> status --porcelain` both exited 0 through a symlink to `src/` and directly in an empty directory. The directory link gave the same git directory as `src`. Both commands exited 128 with empty stdout through a link to a regular file and at the former path of the removed empty directory. Only the latter had previously supplied an answer.
92. **Which templates Git copies** (Q146). With system configuration disabled, no template environment override and one isolated global file, `git config --file … --no-includes --list -z` emitted `init.templatedir\0` for a bare key and `init.templatedir\n\0` for an explicit empty value. The scoped records had the same suffix after `global\0file:<path>\0`. Fresh `git init` copied the same 14 samples including `hooks/pre-commit.sample` for the bare key as for an unset key. Explicit empty copied none. Status succeeded in all three.
93. **First administration entries** (Q147). With absolute worktree paths, `git worktree add wt2` and `git worktree add build/wt` under an ignored `build/` each made `.git/worktrees` and the child named by the last component when the parent was absent. With a live sibling only the new child appeared alongside it. In nonrecursive local clones, after registration by `git submodule init`, `git submodule update lib` made `.git/modules/lib` and `lib/.git`, creating `modules` only in the fixture without a sibling. All six commands left the superproject’s config bytes unchanged.

By reading, not run:

- **The box already refuses a symlinked `config`.** The sealed reach opens `config` with `openat2(RESOLVE_NO_SYMLINKS)` and holds it to one regular file (`sealed.rs`, `sealed/opened.rs`). It did so when the crates split on 2026-12-01 (`170db98ecf`).
- **A refused arm launches the seat at `d089a694b3`.** `arm_span_checkout` turns an arm refusal into `SpanPin::Refused`. `start_dispatch` goes on to journal the start and launch the seat, and `check_gate_span` reports the refusal only at the close (D3).
- **Round 19's walk skips what the operated repository ignores.** `observe_worktree_git` passes `nested_git_paths` every directory the superproject's ignored listing names, and takes no nested repository's answers.
- **Brokkr's own lanes lie outside every checkout.** `validate_worktree_root_with` refuses a managed worktree root inside a Git worktree (decision 0138 ruling 2).
- **Bubblewrap follows a symlink at a tmpfs destination, and makes a missing one.** Its `ensure_dir` stats through a link and makes a missing destination. So the box's unconditional `--tmpfs <git>/hooks` lands on a link's target, or makes `hooks` on the host (D9).
- **The close runs Git before it compares at `d089a694b3`.** `DirectionManifest::reobserve` runs both `ls-files` questions before `verify` compares an entry.
- **At `d089a694b3`, only a resolution `NotFound` arms a span in a repository unchecked** (D3, Q49).
  - `resolve_pinned` maps a `GitPinError::Io` of kind `NotFound` from `GitPins::resolve` to `ArmCheckoutError::Spawn`, and `arm_span_checkout` arms that span unchecked.
  - That error comes from a path that vanishes between two of the resolution's reads, in `canonical_dir` or `GitEntryIdentity::observe`; no spawn makes it.
  - A Git program that cannot start makes `discovery_output` answer nothing, so the pins resolve no repository. With a `.git` entry present, the arm then refuses without a typed reason, and the engine launches the seat all the same.
- **At `d089a694b3`, the box builds over `repo`'s current form, and Git in it cannot reach the store** (D10, Q47). The box mounts the common directory outside the worktree read-write at its own path (`common_outside`), and besides only the system directories, the worktree and its own views. So the `objects` symlink there names nothing in the box.
- **The attempt's tree ends before the close.**
  - `finish` (`brokkr-protocol`) ends the attempt's tree before it builds the report, and the close runs after the report.
  - One container call's group kill does not reach a `setsid` process, and the attempt's end does.
  - Every box opens with `--unshare-pid` and `--die-with-parent`.
- **The walker records a symlink target's inode at `d089a694b3`** (`TargetEntry::Regular`). So an equal rewrite through a symlinked `config` parked.
- **Git's built-in FSMonitor writes `fsmonitor--daemon.ipc` and `fsmonitor--daemon/` in the git directory.** This rests on reading Git's source; this host's Git does not build the daemon.
- **A boxed `git submodule init` cannot write the operated repository's `config`** (D7, Q56).
  - The box binds that `config` read-only. In a private-common lane it binds the host's `config` read-only over the private store's (`git_private`).
  - Git writes `config` by lock and rename (measured item 17), and rename(2) onto a mountpoint fails.
  - `git submodule update --init` registers each submodule's `url` before it clones any, so the command fails and makes nothing.
- **The box serves a git directory outside the worktree that is no linked worktree's** (Q54). Its path for primary checkouts also serves submodules and `--separate-git-dir` checkouts, mounting such a directory at its own path (`workspace.rs`, `fn git`).
- **A queued run's tree is a linked worktree of the realm's repository** (D11, Q54). Decision 0138 ruling 5 makes it with `git worktree add`.
- **At `d089a694b3`, an operated repository's own `core.worktree` already refuses** (Q57). `GitPins::resolve` compares Git's `--show-toplevel` with the directory holding the `.git` entry it found. It refuses another answer as `Git discovery escaped its checkout boundary`. In a linked worktree, Git ignores the common directory's `core.worktree` (measured item 48), so that comparison cannot see it there.
- **Five configuration variables name a path Git takes direction from** (D5, Q58).
  - **The list.** `git help --config` lists the 979 variables Git 2.53.0 documents. By their documentation, five name a path from which Git takes a repository's direction: `core.worktree`, `core.hooksPath`, `include.path`, `includeIf.<condition>.path`, and `init.templateDir` for the repositories Git creates.
  - **The rest.** Every other variable whose value names a path names one of these:
    - data Git reads (item 2), such as `core.excludesFile`, `core.attributesFile`, `mailmap.file`, `commit.template`, `diff.orderFile`, `blame.ignoreRevsFile`, and the `gpg.ssh.*File`, `http.*` and `sendemail.*` files;
    - a program it runs (item 1), such as the `<tool>.path` variables;
    - a file or socket it writes, such as `format.outputDirectory`, `fsmonitor.socketDir`, `gitcvs.logFile` and the `trace2.*Target` variables;
    - ownership trust, `safe.directory`, which only the shared configuration sets.
- **Git documents the `:(optional)` prefix for every variable that takes a pathname** (Q61). git-config(1) of Git 2.53.0 says that, so prefixed, "the configuration variable is treated as if it does not exist, if the named path does not exist". It also says that `include.path` "takes a pathname as its value". Of the route keys, Git behaved so for `core.hooksPath` alone (measured item 50).
- **The environment variables that name direction** (Q63). Git 2.53.0's manual pages hold 148 `GIT_` names and its programs 215, 234 together, the test suite's `GIT_TEST_` names among them. By their documentation, and items 52 and 53:
  - six name where Git takes a repository's direction besides configuration: `GIT_DIR`, `GIT_WORK_TREE`, `GIT_COMMON_DIR`, `GIT_OBJECT_DIRECTORY`, `GIT_ALTERNATE_OBJECT_DIRECTORIES` and `GIT_TEMPLATE_DIR`;
  - `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM`, `GIT_CONFIG_NOSYSTEM` and the command scope's variables name configuration, which D5 records, and `GIT_CONFIG` names a file only `git config` reads;
  - every other one names data, such as `GIT_INDEX_FILE`, `GIT_SHALLOW_FILE`, `GIT_GRAFT_FILE`, `GIT_NAMESPACE` and the TLS files; a program, such as `GIT_SSH_COMMAND`, `GIT_ASKPASS`, `GIT_EDITOR`, `GIT_PAGER` and `GIT_PROXY_COMMAND`; the installation, `GIT_EXEC_PATH` and `GIT_TEXTDOMAINDIR`; a file Git writes, the `GIT_TRACE` and `GIT_REDIRECT_` families; a limit on discovery that reaches no repository the walk's regions do not hold, `GIT_CEILING_DIRECTORIES` and `GIT_DISCOVERY_ACROSS_FILESYSTEM`; or a behaviour, or a value Git sets for what it starts. A few, such as `GIT_COMMONDIR` and `GIT_ATTR_GLOBAL`, are names in a message or of `git var`'s, and Git reads them from no environment.
- **The engine's Git drops the direction variables at `d089a694b3`** (Q63). `keep_inherited_env` keeps every variable not named `GIT_`, and of the `GIT_` variables only `GIT_CONFIG_NOSYSTEM`, `GIT_CONFIG_SYSTEM` and `GIT_CONFIG_GLOBAL`, for the host's global scope. So the engine's own reads take no direction from them, and nothing records what they name for the operator's next plain Git.
- **The box's declared binds and a private store's mounts** (Q66). A declared bind is mounted read-only, read-write or as an overlay (`sealed::mount_binds`). A private-common box mounts the host's `objects` read-only in place, and the private store's alternates name it (`git_private`).
- **At `d089a694b3`, the direction manifest resolves no configuration key** (Q61). It walks each git directory, its `config` and `hooks/` included, and records each file by its digest. It follows no include and no `core.hooksPath`, so a hooks directory that configuration names elsewhere is unrecorded there.
- **The box keeps decision 0164's checks at build, and is built outside any span** (Q80). On the non-private path at `d089a694b3`, `refuse_unsafe_git_at_arm` (`workspace.rs`) refuses a primary `commondir` by reading files, and `extensions.worktreeConfig` by `git config --file <common>/config --includes --null --list` (`config_file_enables_worktree_config`), with no deadline. A box is built for `brokkr exec` and the doctor's probe as well as for a seat's call (`hands.rs`, `execute`), and the first two run under no arm.
- **The launch keeps no signal, and the bounded drain keeps a prefix** (Q87, Q90). `Launched::end` returns the leader's exit code, `None` for a signal. `drain_bounded` keeps 262,144 bytes and reads an error as the end. The analyze visit measured `git ls-files --stage -z --full-name -- :/` on this repository at 574,541 bytes, with 2,567 of its 5,329 entries whole within that bound.
- **A refused sequence step meets an effect already started** (Q93). Dispatch journals the attempt's start before a sequence's steps run (`dispatch.rs`). A step's close-time refusal settles the effect `EffectIndeterminate` through `append_gate_defect`, its reason marked `GATE-CHANGED-TREE`, which the fold reads as a park (`fold/run.rs`). The journal's relation refuses `RunParked` while an effect is in flight, and admits it once an effect is requested and before it starts (`fold/relation.rs`).
- **The evidence is written, never read** (Q94). `TreeEvidence` derives `Serialize` alone, and no reader parses its keys.
- **The test-only feature** (Q95). `brokkr-hands` has a `test-support` feature that no shipped build enables, and `brokkr-drivers` enables it as a dev-dependency. The public-API snapshot is taken without it: `stage_seat_store_in`, which it gates, is absent from `quality/public-api/brokkr-hands.txt`.
- **Decision 0164 ruling 4 binds every module's `config`** (Q79). Its box bullet lists `modules/*/config` among the paths bound read-only from their sealed handles.
- **Brokkr's own Git creates repositories outside the checkout, and they copy a configured template too** (Q58). At `d089a694b3`, `brokkr backup` makes a staging repository with `git init --bare` (`build_verified_git_bundle`), and a recipe source is fetched with `git clone` (`recipes.rs`). Each copies whatever template its process environment configures. Where the engine's environment names that template, the class records it, and a seat's change to it refuses at the close (D5).
- **At `d089a694b3`, an operated bare repository arms unchecked** (Q105). `GitPins::resolve` walks up from the canonical operated directory to the first directory holding a `.git` entry (`expected_checkout`), and tests no bare-repository shape on the way. Where it finds no entry, `resolve_pinned` resolves no repository, and the span arms unchecked. Where a bare shape stands between the operated directory and a `.git` ancestor, Git's `--git-dir` answer differs from the entry's, and the pins refuse with free text, after which the engine launches the seat all the same (D3).
- **At `d089a694b3`, the engine's reads refuse the extension in a populated submodule, after the seat has run** (Q115). The tree reading's preflight (`preflight_pinned_tree`, `engine/worktree.rs`) and the gate reads' (`observe_submodules`, `engine/gate_read.rs`) visit every populated submodule, recursively, and run the content-filter preflight there (`refuse_active_content_filters`, `snapshot.rs`). It refuses with `WorktreeConfigEnabled` where `worktree_config_enabled` holds over that submodule's `git config --show-scope --null --list`. The span's arm runs no such check, so the seat runs first.
- **Decision 0164's predicate has four callers** (Q115). `worktree_config_enabled(list, with_scope)` (`hands/git.rs`) is called by the read-only guard's arm, the content-filter preflight, the private store's promotion check, and, through `config_file_enables_worktree_config`, the box's build. Each passes a listing of the operated repository or of a populated submodule. The direction manifest calls it nowhere. Its `with_scope` boolean names the listing's shape.
- **Git 2.53.0 documents nine extensions** (D15). git-config(1) lists `compatObjectFormat`, `noop`, `noop-v1`, `objectFormat`, `partialClone`, `preciousObjects`, `refStorage`, `relativeWorktrees` and `worktreeConfig`. Only `worktreeConfig` makes Git read another configuration file. `relativeWorktrees` fixes the base of an administration directory's relative `gitdir` (Q68). The rest choose a hash, a promisor remote, the ref store's format or a pruning policy, or change nothing. `git help --config` lists them only as `extensions.*`. Its FILES section names the five scopes item 84 measured.
- **Entry points at `a0d1fc2e63`** (Q119, Q120, Q130). `begin_effect_span` and `begin_step_span` pin before the optional container snapshot (`engine/heads.rs`). `resolve_pinned` calls `arm_direction` without the guard (`engine/worktree.rs`). In `namespace/workspace.rs` the private return precedes `refuse_unsafe_git_at_arm`, yet `git_private` mounts the host common `config` at the private store. In `engine/dispatch.rs` a successful verify snapshot and resync leads to a second `arm_observation` after `start_admitted`.
- **Close evidence and fixtures** (Q143, Q148, Q149). At `d089a694b3`, `hands/git/tests.rs` builds both LFS subdirectories before arming and checks the 520-file flood by path prefix. `DirectionManifest::verify` reobserves before comparing. `engine/heads.rs` maps the three budget errors to `direction_manifest_too_large`. The existing `TreeEvidence` in `engine/heads/tree.rs` has no index inspection case. `append_gate_defect` packs evidence in the indeterminate reason, and the park carries the structured copy.
- **Scalar makes a sparse checkout** (Q115). scalar(1) says `scalar clone` initializes a sparse checkout by default, unless it is given `--full-clone`.

Not measured here: any namespace box, a box's `EBUSY` on a stale administration directory's pinned leaves (item 67 stood in mode 555), a boxed `git submodule update`, a template directory in the box, a box over the alternates layout, its declared bind included, exact coverage, macOS, an HFS+ volume, a Git older than 2.42, Git's built-in FSMonitor, the Git versions on CI's runners, git-lfs, which this host lacks, Android `repo` itself, a held module activated in the box, a `.gitmodules` URL over a network transport, since item 76 used the file transport, a template's content in the box, a template copied by any command but `git init`, `git clone` and `git submodule update --init`, and Git's reading of a root `gitdir` beyond the six commands item 83 traced, a sparse checkout in the box, a repository Scalar made, and per-worktree configuration under any Git but 2.53.0. Both `repo` forms are built by hand in the corpus.

## Round 19's findings and their dispositions

| Finding | Rated | Disposition |
|---|---|---|
| adversarial 1: nested-gitfile-symlink-hop-unbound-and-unwalked | High, hold | Closed two ways. The operator layout, `mods -> .git/modules` on a gitfile's route, refuses at arm, naming `mods` (refusal 6), and no seat runs (D3). A route a seat makes or re-points during a span is recorded component by component, and its change refused at close (D1). Tested through the pins, `Engine::drive` and the box, in its gitfile and `commondir` forms. Its baseline re-points only the symlink, in the armable form whose `mods` names a directory outside the checkout, where `d089a694b3` closes clean (measured item 68, Q98). |
| adversarial 2, correctness 1: symlinked-volatile-dir-walked-as-plain | Medium | Data is judged by name, a symlink included (D7). git-new-workdir and `repo` commits with at least 600 loose objects and a pack over 1 MiB close clean. |
| adversarial 3, correctness 3: nested-git-symlink-ro-bind-binds-the-target | Medium | The box binds no symlink and claims no such pin (D9). It binds no nested repository at all (design DD12), so the ineffective bind and the overclaiming test name go with the code. In the box, the re-point succeeds and the close refuses. |
| correctness 2: private-common-box-refuses-linked-worktree-submodule | Medium | The box binds and refuses nothing of a nested repository (D9, amended in design, DD12), so the lane's box builds. In-box test. |
| correctness 4: no-fsmonitor-assertion-cannot-fail | Low | The marker is checked where Git runs the program, `lib/M`, over the armable variants of the two layouts, and a positive control shows it live (Q83). |
| correctness 5: rules written twice | Low | One resolver, one small-file reader, one I/O error constructor (D17). |
| correctness 6: typed-error-still-flattened | Low | Each walk error is mapped by its variant, with no wildcard (D17). |
| correctness 7: carried items | Low | Fixed. Each region's repository answers for its own region, so the walk no longer descends into a submodule's ignored trees (D4, D17). |
| correctness 8: small items | Info | Fixed (D17). |
| adversarial 4: errno tests match text | Info | Matched by a typed kind (D17). |
| adversarial 5: broken intra-doc link | Info | Fixed (D17). |
| macOS: `/var` against `/private/var` | — | Refusals name canonical paths, and the test expects one (D8). |
| in-box `ENOENT` at `15f516cb3e` | — | In-box tests assert their preconditions, and the evidence records the runner (D18). |
| exact coverage: 390 items | — | Each is covered, or its code removed. |

## Clarifications

Five clarify visits returned Q1 to Q44, each answered by the chief architect. The sixth left one question open, numbered Q45 here, which the operator's ruling 1 answers. Run `1088b23`'s first clarify visit returned Q46 to Q53 against the change at `0e71e4148c`, its second returned Q54 to Q56 against `5a4a995af7`, its third returned Q57 to Q60 against `30ba6ebe78`, its fourth returned Q61 and Q62 against `48c7ca2671`, and its fifth returned Q63 to Q67 against `1f1ec099c6`, which commission `1088b24` carried to this run. This run's sixth visit cleared `0cb5395670` with Q68 to Q74 open, which the operator's ruling of 2026-12-19 carried into design, and the design visit answers each (`design.md`, DD17). The run's analyze visit returned Q75 to Q103 against `1b3bdbf599`, and the revision that follows it answers each, here and in `design.md` (DD19). Its seventh clarify visit returned Q104 to Q109 against `b802b45f7f`, and the revision at `36edbbbc49` answers each, here and in `design.md` (DD20). Its eighth returned Q110 to Q113 against `36edbbbc49`, and the revision at `278e38d286` answers each, here and in `design.md` (DD21). Its ninth returned Q114 against `278e38d286`, and the revision at `7d3e55c2b0` answers it, here and in `design.md` (DD22). Its tenth returned Q115 to Q117 against `7d3e55c2b0`, which the operator's ruling of 2026-12-19 carried into design, and the design visit's revision answers each, here and in `design.md` (DD23). The second analyze visit returned Q118–Q140 against `a0d1fc2e63`. Commission `1088b25` returned Q141–Q149 from clarify against `6a4d328653`. Behavioural answers have scenarios in the deltas. DD24, DD25 and the named tasks cover implementation order and gate evidence. Ruling 2 changes some answers and supersedes others. Where it does, the new answer is a refusal with a scenario of its own.

| Q | Finding | Rated | Disposition |
|---|---|---|---|
| Q1 | absent-global-config-locations-unrecorded | Medium | Kept: every global location is recorded, present or absent. The installation's own system location with no file is item 4. |
| Q2 | close-observation-runs-git-that-can-block | Medium | Kept: compare first, hold the index, a 120-second deadline. |
| Q3 | tracked-direction-objects-cost-undecided | Medium | Kept: the class comes first, and the box leaves configuration-named worktree content writable. |
| Q4 | symlinked-default-hooks-box-rule-missing | Medium | Kept: no mount on or through a symlink. |
| Q5 | sibling-worktree-discovery-scope-unruled | Medium | Kept: item 5. |
| Q6 | census-class-precedence-unstated | Low | Kept. |
| Q7 | sweep-bounds-and-probe-content-unstated | Low | Kept. |
| Q8 | arm-git-query-failure-modes-unruled | Low | Changed by ruling 2: a failed route question refuses the arm. The global question is asked by Git's version, not excused by its failure. |
| Q9 | symlinked-gitdir-subdirectory-walk-unstated | Low | Kept: a non-data symlink's target is walked with the scope its name has in place. |
| Q10 | s9-pin-rule-conflicts-with-box-table | Low | Kept. |
| Q11 | budget-for-records-outside-git-dirs-unassigned | Low | Kept. |
| Q12 | gitmodules-exclusion-reason-inaccurate | Low | Kept: item 2. |
| Q13 | shallow-and-grafts-ruling-missing | Low | Kept. |
| Q14 | hfs-ignorable-dotgit-equivalence-unruled | Low | Changed by ruling 2: a name Git may open as `.git` under another spelling refuses, on every host (refusal 2). |
| Q15 | absent-path-canonical-form-unstated | Low | Kept. |
| Q16 | refusal-order-across-routes-unstated | Low | Simplified: fixed steps, canonical-path order within each, a route's components before its resolution. |
| Q17 | global-config-environment-owner-unstated | Low | Kept. |
| Q18 | box-mountpoints-left-on-host-unruled | Low | Kept. |
| Q19 | walked-set-steerable-by-seat-data | Medium | Kept in the smaller walk. A directory of the arm's scope standing outside it at close refuses. No symlink is followed, and one into the unwalked checkout refuses. |
| Q20 | seat-process-outliving-span-unruled | Medium | Kept. |
| Q21 | census-classes-leave-git-dir-content-unclassified | Low | Kept. |
| Q22 | refusal-order-incomplete-and-conflicting | Low | Simplified with Q16. |
| Q23 | file-identity-undefined | Low | Kept. |
| Q24 | deadline-value-unstated | Low | Kept: 120 seconds. |
| Q25 | per-repository-budget-worktree-item-undefined | Low | Kept. |
| Q26 | ordinary-git-state-missing-from-data-list | Low | Kept. |
| Q27 | decisions-0164-0165-amendment-unstated | Low | Kept. |
| Q28 | walk-scope-set-depends-on-traversal-order | Medium | Superseded by ruling 2. The walk follows no symlink, so its scope cannot depend on its order. A symlink into the unwalked checkout refuses, so discovery's way up from a target needs no test. |
| Q29 | arm-git-check-for-repositories-without-a-reachable-toplevel | Medium | Kept: held repositories are recorded by Brokkr's resolution, and `git gc`'s prune is ordinary work, including removal of an eligible parent (Q121). Changed by ruling 2: a `.git` entry naming no directory refuses (refusal 1). |
| Q30 | engine-environment-git-config-variables-inconsistent | Low | Kept. |
| Q31 | census-class-2-scenario-cannot-fail-as-stated | Low | Kept. |
| Q32 | indeterminate-span-claim-restoration-unstated | Low | Kept. |
| Q33 | walk-over-refusal-costs-unnamed | Low | Kept: each region's repository answers, and the ignored listing names empty ignored directories. Changed by ruling 2: a symlink into an ignored build tree refuses instead of being followed. |
| Q34 | sweep-creates-in-item-5-directories | Low | Kept: the sweep creates no marker the class leaves out, except behind a symlink the same mutation makes. |
| Q35 | new-in-tree-linked-worktree-direction-unruled | Medium | Kept: refused at close. Its box half, a refusal at a later call's build, is superseded by design DD12: the box judges no arm refusal, and the close refuses the worktree. |
| Q36 | scope-path-deleted-then-recreated-ignored-across-spans | Medium | Kept: item 5, with its reason. |
| Q37 | close-order-places-config-scopes-ambiguously | Low | Simplified with Q16: shared configuration after every repository, by canonical path. |
| Q38 | relocated-system-config-location-unruled | Low | Kept. |
| Q39 | arm-tolerated-git-failures-set-undefined | Low | Changed by ruling 2: the typed outcomes stay, and every failure refuses (refusal 10). |
| Q40 | nested-worktree-owner-undefined-under-core-worktree | Low | Superseded by ruling 2: refusal 4. |
| Q41 | in-tree-ignored-linked-worktree-unheld | Medium | Superseded by rulings 1 and 2: refusal 5, a stale worktree's path included. |
| Q42 | relative-config-location-variables-unruled | Low | Kept: refusal 7. |
| Q43 | nosystem-value-read-as-presence | Low | Kept. |
| Q44 | region-boundary-for-entries-git-does-not-open | Low | Superseded by ruling 2. With refusals 1, 2 and 10, every region's entry is one Git opens. |
| Q45 | the sixth visit's open question: a main worktree nested in an ignored directory of the operated linked worktree, where a seat could plant a hook the operator's `git status` runs | Medium | Ruling 1: refusal 5, and no seat runs (D3). |
| Q46 | refuse-by-default-predicate-is-a-deny-list | Medium | Answered: the predicate is stated (D2). A shape refuses the arm exactly when it gives Git a route the general rules cannot hold: refusals 1 to 11, with decision 0164's. Every other shape is supported by those rules alone, and the commission's layouts are the floor the measurement tests. "Every other shape SHALL refuse" is reworded, the unlisted shapes the rules hold are named, and a plain nested clone joins the corpus and its ordinary work. An allow-list of layouts is refused in D2, with its reason. |
| Q47 | box-objects-refs-refusal-contradicts-leave-alone | Low | Answered: the store refusal holds for the operated repository's git and common directories alone, whose store the seat's own Git needs (D10). Every other repository is left to the close check (D9; design DD12 removed its pins). The box's "only" sentence lists the refusal, the class dates only the `config` refusal before round 17, and the route outside every mount is shown with a `--separate-git-dir` clone. |
| Q48 | git-var-exit-1-empty-global-unruled | Low | Answered: `git var`'s exit 1 with nothing on standard output answers that the variable has no value, so the arm reads it as no global location (D6). An unset `HOME` gives no `$HOME` location, restoring the ruling the cut dropped, so an arm under it records none and parks on nothing (D5). Measured, item 44. |
| Q49 | unchecked-arm-vs-not-started-refusal | Low | Answered: no Git question's outcome arms a span unchecked (D3). A span arms unchecked only where the operated directory lies in no repository, decided without Git. Not started refuses with refusal 10, whatever stopped the spawn, `EAGAIN` included. The resolution `NotFound` that `d089a694b3` mapped to an unchecked arm refuses, typed. |
| Q50 | refusal-9-scope-over-worktree-list | Low | Answered: refusal 9's destinations are the answers about a repository's own direction, and the global locations `git var` names (D6). `git worktree list` serves refusal 5 alone. A worktree it names outside the checkout is item 5's and unrecorded, as the main worktree and the siblings are, and each linked worktree's administration directory is recorded with the common directory. |
| Q51 | census-old-code-scenario-uses-refused-layout | Low | Answered: the census runs supported layouts only (D14). Its binding is a compiling mutation that drops a route's symlinks: it fails in the include layout whose route runs through the tracked symlink `conf`, naming `conf`. The reported route is refusal 6's own test. |
| Q52 | refusal-9-test-has-no-trigger | Low | Answered: the arm observes, then one function with no I/O decides refusal 9 from the record's destinations and Git's typed report (D6). Its test calls that function with a report naming a destination the record lacks. No seam is threaded through the resolver or `Engine::drive`, whose park is one path for every arm refusal. The function does not exist at `d089a694b3`, so it binds by mutation (D14). |
| Q53 | clarify-visit-provenance-misnumbered | Info | Fixed: five visits were answered, and the sixth left Q45 open (Visits, and above). |
| Q54 | refusal-5-reads-a-git-dir-as-a-main-worktree | Medium | Answered: an entry `git worktree list` gives that is itself a git or common directory in scope names no worktree (D11). Git derives its main entry from the common directory alone, so wherever that directory is not named `.git`, the entry is the directory itself. `repo`'s current form, a `--separate-git-dir` clone, a bare repository's linked worktree and an operated submodule therefore arm. Where the operated repository is not a linked worktree, its toplevel is its main worktree. Where it is one, and Git's entry is the common directory itself and not marked `bare`, nothing names the main worktree. That is ruling 1's layout with its git directory apart (measured item 45), and refusal 5 refuses it, naming the common directory. The corpus adds the four layouts and that refusal. |
| Q55 | alternates-behind-a-symlinked-objects-unruled | Low | Answered: a symlinked `objects` keeps what `objects` keeps in place (D7). Its target's `info/alternates` is recorded through the link, present or absent, and the rest of the target stays data. So refusal 9 finds the alternate Git reports, and a seat's appended alternate refuses at close (measured item 46). The symlinked-store layouts carry alternates, and the sweep appends through the link. |
| Q56 | seat-initialized-submodule-cost-unnamed | Low | Answered: a cost, with its reason and remedy (D7). A seat's `git submodule update --init` writes the superproject's recorded `config` and makes direction of its own, which the operator's next `git status` takes (measured item 47). The close refuses, naming `.git/config`, and in the box the read-only `config` fails the command. The remedy is the operator's `git submodule update --init` before the run, after which a seat's `--init` closes clean. The close-check scenario that named `.git/modules/lib` and the box scenario that initialized a submodule in the box are restated, and the corpus adds both cases. |
| Q57 | common-config-core-worktree-hides-main-worktree | Medium | Answered: an operated linked worktree whose common directory's own `config` sets `core.worktree` refuses the arm outright, by refusal 5, naming that `config` (D11). Where the common directory is named `.git`, Git's main entry is the directory holding it, and `git worktree list` ignores `core.worktree`. Git run in the main repository takes the worktree that `config` names instead, wherever that lies (measured item 48). The arm finds the key by its configuration question's listing. Git takes the key from that file alone, so no other file is read for it. Placing the worktree and judging it inside or outside the checkout would be the rule for one more shape that D11(d) declines, so the arm refuses whatever the value names. A non-linked operated repository's own `core.worktree` already refuses in `GitPins::resolve`. The corpus adds the layout as ruling 1's third form, tested through the pins and `Engine::drive`. |
| Q58 | init-templatedir-route-unclassed | Medium | Answered: a template directory is a route, walked whole, present or absent, wherever it lies (D5). Git copies it into the git directory of every repository it creates, its `config` and hooks included, so a seat that writes one directs the next repository the operator's Git creates, Q56's remedy among them (measured item 49). The arm records every directory an `init.templateDir` of the shared configuration names, which are the only scopes Git reads it from when it creates a repository. A relative or otherwise unanchored value refuses (refusal 8). The installation's own templates stay item 4. The route-naming keys were checked against all 979 variables Git 2.53.0 documents (by reading), and D15 names that check. The census creates a repository outside the checkout, and so does the sweep's oracle, so the template route is measured. The corpus adds the layout and the relative form. Refusing every configured template is refused in D5 with its reason, and so are refusing one only inside the checkout and leaving it to item 4. |
| Q59 | box-refusal-4-has-no-configuration-source | Low | Superseded by DD12 and Q118. Only the arm judges refusal 4, using Git’s answer. The build performs the operated file checks in D9. The close rejects an added nested entry or changed configuration from an earlier call. |
| Q60 | close-scope-order-contradicts-data-question-gate | Low | Answered: a scope directory that now stands as a symlink is compared before Git runs. That is step 4 of the close's order, without Git. A directory that no longer qualifies needs Git's answers, and is step 5 (D8). A removed directory refuses nothing, as before. So a seat that also leaves a FIFO `.gitignore` is refused for the directory, and no Git runs, while one that removed the directory meets the deadline. D6 and the close's gate name exactly what is compared first. Scenarios cover both. |
| Q61 | optional-pathname-prefix-unruled | Medium | Answered: a `core.hooksPath` value, or an `init.templateDir` of the shared configuration, that carries the `:(optional)` prefix refuses the arm by refusal 8. It names the file that sets it, or the command scope's variable that carries it (D5). Git reads the prefix on those two keys as a condition on the path's existence, and what it takes while the path is absent differs by key. For `core.hooksPath` it takes the default hooks directory. For `init.templateDir` it reads the value whole as a relative path where it creates the repository, which a seat can plant in the worktree (measured item 50). Recording the path the prefix guards is refused in D5 with its reason. The arm reads each value raw, by Git's own listing of each recorded configuration file's keys, the listing that finds the includes (D6). That listing also finds a `core.hooksPath` in a file an inactive conditional include names, which Git takes once HEAD meets the condition (measured item 51). So the arm records the directory every `core.hooksPath` value names, present or absent, whatever its include's condition. It refuses an empty value, `~user/` and `%(prefix)/` there, as in an include path. An include path and `core.worktree` read the prefix as part of a literal path, so the general rules hold them as written, and a scenario pins the include's reading. The corpus adds the prefix on `core.hooksPath` in a repository's own `config` and in the command scope, and on `init.templateDir` in the global configuration. It also adds an empty `core.hooksPath` and the conditional hooks path. The census asks Git's route questions again after its commands, so it measures the hooks path `git switch` brings into effect. The sweep excludes the refused forms and mutates the literal include like any other recorded file (D14, Q134). The old manifest resolves no configuration key. Apply Q128’s baseline rule to each outcome. |
| Q62 | visits-record-names-two-revisions-this | Info | Fixed: the Visits record names each earlier revision by its commit, `30ba6ebe78` for the second visit and `48c7ca2671` for the third. Only the revision answering the fourth visit is called this one. |
| Q63 | git-template-dir-environment-variable-unclassed | Medium | Answered: refusal 7 also refuses an engine environment that sets, to any value, one of the six variables Git documents as naming where it takes a repository's direction besides configuration: `GIT_DIR`, `GIT_WORK_TREE`, `GIT_COMMON_DIR`, `GIT_OBJECT_DIRECTORY`, `GIT_ALTERNATE_OBJECT_DIRECTORIES` and `GIT_TEMPLATE_DIR` (D5). It names the variable and its value, before any Git question. `GIT_TEMPLATE_DIR` copies its `config` and hooks into every repository Git creates, ahead of any `init.templateDir`, and no listing Git gives shows it (measured item 52). The other five replace discovery's answer for every repository the operator's Git runs in (item 53). Recording `GIT_TEMPLATE_DIR`'s directory is refused in D5 with its reason: the other five cannot be held by a record, one refusal holds all six, and its remedy, an `init.templateDir`, is recorded. `GIT_INDEX_FILE` names data and stays item 4's, with `GIT_EXEC_PATH`, so Brokkr run from a hook arms. D15's check now covers the 234 `GIT_` names Git 2.53.0's manual pages document or its programs hold (by reading). Item 4 is restated: it names the six refused, and the installation the environment finds, which a boxed seat writes only where the operator installed Git where it writes. The corpus adds refusal 7's six forms, tested through the pins, and `GIT_TEMPLATE_DIR`'s through `Engine::drive`. On `d089a694b3` that span arms, and the operator's next `git submodule update --init` runs a hook the seat wrote. |
| Q64 | config-question-over-absent-recorded-file | Low | Answered: the configuration question is asked only of a recorded configuration file that is a regular file, by its canonical path (D6). Every other recorded location names no keys, and the arm asks nothing of it. An absent one, its own path or a dangling symlink's target, is skipped by Git. Git fails or blocks on a directory, a socket or a FIFO wherever it reads one, so where Git reads one at arm, the route questions refuse with refusal 10, and an inactive include of one arms. A character device, such as `GIT_CONFIG_GLOBAL=/dev/null`, Git reads as its bytes, `/dev/null`'s as empty (measured item 54). Each is recorded by its type, so a seat that puts anything else there is refused at close. Scenarios cover each type. |
| Q65 | relative-include-base-through-symlinked-file | Low | Answered for every file that names the next step, not for includes alone (D8). A relative value resolves from a base that the path Git read the file by fixes, then as the kernel resolves it. An include's base is the directory of the path Git opened the including file by, a gitfile's the directory holding the `.git` entry, a `commondir`'s the git directory, and an alternates entry's its object directory. Each lies where a symlink on that path stands, never where its target lies. Measured on Git 2.53.0 for all four, including the visit's three include layouts (item 55). A file Git reads by two such paths is resolved from each, and each pair of a file and its base once, so an include loop ends. The corpus adds the visit's two layouts, and a symlinked gitfile, `commondir` and alternates file whose two readings differ. Each binds by the mutation that resolves from the symlink target's place. |
| Q66 | box-operated-alternates-outside-mounts-unruled | Low | Answered: the box refuses at build, typed, where an alternates file of the operated repository's store names, recursively, an existing object directory no mount shows, naming that directory (D10). It is D10's reason: the seat's own Git cannot read the objects it borrows, and fails (measured item 56). An alternate is only read, so a declared read-only bind of the directory serves it, and so does `git repack -a -d` with the alternates file removed (item 56). The guide names both. The corpus's alternates layout keeps its mirror outside the checkout. Its boxed ordinary work declares a read-only bind of the mirror's object directory, and the same box without that bind refuses at build. |
| Q67 | proposal-box-refusal-summary-all-but-4 | Info | Fixed then: What Changes named refusals 1, 2, 3, 5 and 6, as D9, the route table and the box delta did. Superseded by design DD12, and restated for Q80: the box judges none of refusals 1 to 11 at build, and keeps decision 0164's (Q109). |
| Q68 | relative-worktree-paths-unruled | Low | Answered in design (DD17): a linked worktree administration directory's relative `gitdir` resolves from the administration directory, where a symlink stands (D8). The first relative worktree's rewrite of `.git/config`, `extensions.relativeWorktrees` (measured item 59), is a cost the close refuses, naming `.git/config`, not an allowance. Allowing it would judge content (D7). The guide's remedy: one relative add, or `git worktree repair --relative-paths`, before the run. The corpus adds the layout. |
| Q69 | config-location-unreadable-unruled | Low | Answered in design (DD9): a configuration location whose `lstat` or `open` fails with `EACCES` is recorded as unreadable at its canonical form, and asked nothing. Any other kind at the close refuses, so a location made readable is a change (measured item 60). Git skips it as a global location and fails on it as an include that applies, which the route questions meet as refusal 10 (D6). Scenarios cover both. |
| Q70 | include-loop-dedup-base-unstated | Low | Answered in design (DD9): each pair of a file and its base is keyed on the file's canonical path and the base directory as the kernel resolves it, so a loop ends. Each pair's listing counts one entry against its budget. Git's depth of 10 is not adopted: an inactive loop is no failure in Git (measured item 60), so a cap would refuse what Git runs. Scenario added. |
| Q71 | dev-null-system-location-corpus-gap | Info | Fixed: `GIT_CONFIG_SYSTEM=/dev/null` joins the corpus and its ordinary work. |
| Q72 | refusal-7-trigger-set-excludes-the-six | Info | Fixed: refusal 7 is judged on the process environment Brokkr runs under, before the arm reduces it to the engine's environment (D5; design DD8). |
| Q73 | git-exports-git-dir-in-linked-worktree | Info | Answered (D5): in a linked worktree, Git sets `GIT_DIR` for a `!` alias and a hook (measured item 61), so Brokkr started from either there refuses by refusal 7. The guide names the cost and its remedy: start Brokkr directly, or unset `GIT_DIR` in that alias or hook. |
| Q74 | route-table-global-row-omits-type | Info | Fixed: the route table's row for the global and system locations records them "by digest, or absent, or its type". |
| Q75 | boxed-stale-worktree-prune | Medium | Answered: in the namespace box, Git cannot prune a stale worktree's administration directory. The box pins its leaves read-only and self-binds their parents, so the removal fails on a mountpoint. Measured with a directory Git could not delete, `git gc` and `git worktree prune` printed `error: failed to delete` and exited 0, and the directory stayed (item 67). The close is clean: the leaves are unchanged, and whatever Git removed before it met one is data. The pins stay, since they are decision 0164's and hold every sibling's `gitdir`. The guide names the cost: prune outside the box (D7, D9). The in-box test asserts the host postcondition, not the exit alone: the directory kept, its `gitdir` and `commondir` unchanged in bytes and inode, and the close clean. The unboxed tests assert the directory gone and check its parent separately (Q121). |
| Q76 | empty-shared-template-value | Low | Answered: an empty `init.templateDir` in the shared configuration names no template directory and arms, as D5 says. Git copies nothing under it (measured item 49). Refusal 8's template form read "any form but absolute or under `~/`", which took the empty value in. It now refuses a value that is not empty, in any other form. A scenario and a corpus layout pin it: the expectation `Arms`, and no template directory in the arm's record. |
| Q77 | unreadable-location-mutation | Medium | Answered: the test asserts the arm's record directly, `Unreadable` at each location's canonical form. A seat's removal of the location also refuses at close: the file by `rm`, the directory by `chmod` and then `rm -r`. Under the mutation that records an unreadable location as absent, the record assertion fails, and the removal closes clean. A location made readable refuses under both, so it shows the refusal but is not the binding (D14). |
| Q78 | include-loop-mutation-budget | Low | Answered: the test asserts what the arm did, not a timeout. It counts the configuration-file questions through the `ask_with` seam, and asserts that `.git/a.cfg` is listed once for the base `.git` and that the arm arms. In this single-owner fixture each new pair in the spelled-text mutant reserves one entry, so refusal 11 fires as soon as the owner’s 512 slots are full (Q141). That fails both assertions, before any spelled path nears `PATH_MAX`. The timeout only guards against a hang (D14). |
| Q79 | nested-config-decision-amendment | Low | Answered: D16 amends decision 0164 ruling 4's box bullet in two places. Its `hooks` gets a tmpfs only on a real directory, and `modules/*/config` leaves its list of read-only binds, on measured item 58's reason, as decision 0165 ruling 2's amendment states it. |
| Q80 | box-owner-of-worktree-config-refusal | High | Answered: the box keeps decision 0164's refusals at build, in every box, a span's or not (D9).<br>- **The checks.** A primary `commondir` is read without Git. Read the host common `config` independently and then with includes before store selection (Q118, Q120).<br>- **What design DD12 removed.** Only this class's build-time work: the nested walk, its Git questions, and refusals 1, 2, 3, 5 and 6 judged again.<br>- **Why no arm's evidence stands in.** The box is also built where no arm runs, for `brokkr exec` and the doctor's probe (by reading).<br>- **The deadline.** Both file listings (Q118) run through the class's question launch under the 120-second deadline. A FIFO an include names cannot hold the build, and any outcome but answered refuses the build, typed.<br>- **What is restated.** CC2's "none of these", the box delta's "asks Git nothing", the "runs no Git" of D6 and CC5, and DD12. A box scenario and an in-box test pin the refusal. |
| Q81 | arm-refusal-precedence | Low | Answered: one order, stated once in the close-check delta, which design DD10 implements (D8). Refusal 7 comes first, judged on the inherited environment before any file is read or any Git runs. Then come decision 0164's refusals, then 10 and 11 as observation meets them, then 1, 2, 3, 6, 4, 5 and 8 by canonical path, and 9 last. CC2's "checked first" now reads "checked right after refusal 7". A combined scenario, a primary `commondir` with `GIT_DIR` set, refuses with refusal 7, naming `GIT_DIR`. |
| Q82 | symlinked-leaf-corpus-expectation | Medium | Answered: the fixtures stay where their route kind lives, and each layout states its expected outcome under each boundary. Under the namespace box, a layout whose operated repository holds a pinned leaf that is a symlink expects U8k's refusal at build, naming that leaf, as git-new-workdir does. Two such layouts are the symlinked `info/` and the symlinked `commondir`, which is a `worktrees/<name>/commondir` of the operated repository. Their routes are tested through the pins and `Engine::drive`. The measurement's list of boxed layouts that refuse to build now names every layout whose expectation is a box refusal (D10). |
| Q83 | fsmonitor-removal-control-unreachable | Medium | Answered: the two engine tests move to the armable variants of their layouts, with the git directory and the mirror in a directory Git ignores. The visible ones become refusal-3 tests at arm, where no seat runs. Each checks `lib/M` and shows the marker is live by a positive control: after the engine's assertions, the test runs the operator's plain `git status` in the superproject, with no pin, and asserts that `lib/M` now exists. Each test binds by the mutation that removes the close's comparison, under which its `direction_changed` assertion fails. Removing the `core.fsmonitor=false` pin alone changes nothing the test sees, since the close refuses before any engine read, so that pin is not claimed as a binding. |
| Q84 | module-worktree-route-components | High | Answered: a `core.worktree` value names the next step, from the git directory, as the kernel reaches it (D8).<br>- **Measured.** Re-pointing only the symlink `w` on a module's `../../../w/lib` moved the module's worktree, and a hook there ran on `git commit`, while the module's `config` and `lib/.git` were unchanged (item 62). Under a symlinked `modules/` at another depth, the value reached another directory and Git failed (item 63).<br>- **The record.** For each repository with a region whose own `config` sets `core.worktree`, the arm records that value's route from the git directory: every component and its resolution. The configuration question's listing of that `config` finds the value.<br>- **The design.** DD2's `NextStepFile` gains `Worktree`, and DD9 records it.<br>- **The tests.** One re-points only `w`: the close refuses, naming `w`, and on `d089a694b3` it closes clean. A boxed variant runs on Linux CI. The binding mutation drops `core.worktree` routes. |
| Q85 | admin-root-classification | Medium | Answered in design DD4: `Scope` keeps `Admin`, the root of every git or common directory, module git directory and linked-worktree administration directory, where data names are skipped. `Whole` is a hooks directory, a template directory, and every other subdirectory of walked content, where no name is data. `Store` is a real `objects`, of which only `info/alternates` is recorded. The table test asserts `classify(Admin, "index", File)` as data, and `classify(Whole, "index", File)` as a record. Amended for Q114: a template directory and every directory in it take `Template`, where no name is data either, and a symlink is recorded by its link alone and never followed, so the template case reads `classify(Template, "index", File)`. |
| Q86 | data-question-invocation | Medium | Answered in design DD7: the arm's route questions and the engine's questions are two enums with two invocation policies, and the argv builder takes each policy's own environment type.<br>- **The route questions** run as the operator's plain Git: discovery from the entry's directory with `GIT_CEILING_DIRECTORIES`, under `ObservedEnv`, with decision 0164's program pins except `core.hooksPath`.<br>- **The two data questions** run through the engine's pinned invocation: `--git-dir`, `--work-tree` and `GIT_COMMON_DIR`, under `EngineReadEnv` and every pin, `core.hooksPath=/dev/null` included.<br><br>A table test asserts each question's argv and environment. The close-check delta and D6 say so. |
| Q87 | question-outcome-evidence | Medium | Answered in design DD7: `Launched::end` returns the leader's `ExitStatus`, and the harness probe, its one other consumer, takes the code from it. A question's outcome keeps the exit code or the signal that ended it. A tree whose end cannot be proven is the outcome unsettled, carrying `Unsettled`. The close-check delta's closed set gains it, and every outcome but answered refuses (D6). |
| Q88 | malformed-answer-refusal | Medium | Answered: an answer that exits 0 but does not parse into the arm's typed report refuses with refusal 10 (D6). Design DD10's refusal-10 cause is a closed enum: failed, deadline, not started, unsettled, read failed, over its bound, or malformed. A malformed cause carries a closed `AnswerShape`: an unknown origin, an unparsable version, an incomplete record or a line of no known form. In a test through `ask_with`, an exit-0 answer with a `blob:` origin refuses with refusal 10. |
| Q89 | git-answer-framing | Medium | Answered: each question's framing is measured (items 64 and 65), stated in D6 and in design DD7.<br>- **`git rev-parse`.** Each directory answer is a process of its own, read as its standard output less one final newline, as decision 0164 ruling 3 rules, so a newline in a path is kept.<br>- **`-z`.** The configuration listings, `git worktree list` and the two `ls-files` questions use it.<br>- **No `-z`.** `git count-objects -v` and `git version` take none, and an alternate is decoded from Git's C quoting.<br>- **`git var`.** It prints one location a line, and a location variable holding a newline would make that ambiguous. So refusal 7 refuses such a variable, at no cost to an ordinary environment. |
| Q90 | bounded-git-answer-truncation | High | Answered: every answer is read whole, or the arm refuses (D6, refusal 10).<br>- **The rule.** A read error, an incomplete last record, or an answer over 64 MiB refuses. None is read as a shorter answer.<br>- **The size.** The analyze visit measured 574,541 bytes for this repository's 5,329 index entries, about 108 bytes an entry, so 100,000 paths take about 11 MiB.<br>- **The reader.** Design DD7 reads standard output through a reader of its own, never `drain_bounded`, which keeps 262,144 bytes and reads an error as the end. That stays the box command's display bound. Standard error is drained to its end and keeps its first line.<br>- **The tests.** Through `ask_with`, a read error and an answer over a short bound each refuse. The large layout asserts that all 100,000 records were read. |
| Q91 | command-key-origin-case | Low | Answered: Git lists a command-scope key with its section and name lower-cased and its subsection as written, and lists the pairs, then `GIT_CONFIG_PARAMETERS`, then `-c` (measured items 57 and 66).<br>- **The attribution.** The first `GIT_CONFIG_COUNT` entries of origin `command line:` are the pairs, in order, each checked against its `GIT_CONFIG_KEY_<n>` in Git's form. A pair whose key does not match is an answer the arm cannot read (refusal 10). The entries after them are `GIT_CONFIG_PARAMETERS`'s, since the arm's pins hold no route key (D6).<br>- **The tests.** `GIT_CONFIG_KEY_0=core.hooksPath` with the prefix names `GIT_CONFIG_KEY_0` while `GIT_CONFIG_PARAMETERS` is unset, and a mixed-case `GIT_CONFIG_PARAMETERS` names that variable. |
| Q92 | arm-refusal-kind-coverage | Low | Answered in design DD10: `ArmRefusalKind` has eleven kinds, `Budget` among them. `GitPinError::refusal_kind` matches every variant exhaustively: the three budget variants map to `Budget`, and decision 0164’s map to their unnumbered `Decision0164Kind` (DD23, Q137). So the guide's table and the corpus's layout check both cover refusal 11, and only refusal 9 goes without a layout. |
| Q93 | sequence-step-refusal-transition | Medium | Answered (D3).<br>- **Before the start.** Where a span arms before the attempt's start is journaled, as dispatch arms an effect's span, the run parks at once. The journal's relation admits that park before an effect starts.<br>- **After the start.** A sequence step arms after its effect started, and the relation refuses `RunParked` while an effect is in flight. So a refused step settles the sequence effect `EffectIndeterminate` through the path a step's close refusal takes today (`append_gate_defect`), with the `GATE-CHANGED-TREE` marker and the refusal's evidence. That settlement folds to the park.<br>- **The scenario's trigger.** Its FIFO `.gitignore` could not reach a second step's arm, since the first step's close meets it first. The test instead supplies a Git program that fails the arm's route questions once the first step has run. It replays the journal to the park, and asserts that no driver of the second step launched. |
| Q94 | arm-refusal-evidence-shape | Medium | Amended by Q124 and Q125. D3 and DD11 use one typed location and one closed cause for a numbered refusal, decision 0164 or resolution I/O. Only a question that was attempted has a question outcome. |
| Q95 | shared-corpus-visibility | Low | Answered in design DD15: the corpus lives in `brokkr-hands` under `#[cfg(any(test, feature = "test-support"))]`, the crate's existing test-only feature. No shipped build enables it, and the public-API snapshot does not take it. `brokkr-runtime` enables it through a dev-dependency edge, as `brokkr-drivers` already does. So the pins' tests, the namespace tests and the `Engine::drive` tests share one `Layout`, one set of builders and one `expect`. |
| Q96 | omitted-guard-control | Low | Answered: a guard left out because exact coverage would count it unreachable carries a comment at the omission. The comment names the removal-control test of the invariant that makes the guard unreachable, and that test binds by the mutation that breaks the invariant (decision 0071 ruling 9). The measurement delta and design DD16 say so. Task 10.2 checks both: every such comment names a test the suite lists, and each such test's mutation is recorded. |
| Q97 | green-build-refusal-dependency | Low | Answered in design (Migration Plan): each type lands in the increment of its first production consumer, and tests alone are no consumer (decision 0071 ruling 6). `refusal.rs` lands with `route.rs`, holding the variants that increment's code produces. Each later increment adds the variants it produces: refusal 7 with `env.rs` and the engine's capture of the inherited environment, refusal 10 with `ask.rs`, and the rest with the walk, the budgets and the check against Git. Tasks 2.1 and 2.3 retire `Refused` after moving its last producers in group 2. The projection lands with evidence in 5.2 (Q137, Q139). |
| Q98 | round19-gitfile-baseline | Medium | Answered: the close-check scenario is split, since the reported miss re-points only the symlink on the route, and that needs an armable layout.<br>- **The operator's layout.** Its `mods` names `.git/modules`, which refusal 6 now refuses at arm.<br>- **The armable form.** Here `mods` in the worktree names a directory outside the checkout that holds the module git directory. Re-pointing only `mods`, with `lib/.git` unchanged, moved Git's direction (measured item 68). The close refuses, naming `mods`, and on `d089a694b3` it closes clean.<br>- **No baseline.** The case that also rewrites `lib/.git` refuses, naming `lib/.git`, on both codes.<br><br>Task 1.2 probes the re-point alone, and the in-box test does too. |
| Q99 | system-device-removal-control | Medium | Answered: the `/dev/null` tests assert the arm's record directly, a character device at the canonical `/dev/null`, for the system scope and for the global one. Under the mutation that records no character device, both assertions fail, and for the global scope refusal 9 refuses as well. `GIT_CONFIG_SYSTEM` gets no `git var` question, since the record assertion binds (D14). |
| Q100 | worktree-list-scope | Medium | Answered: `git worktree list` is asked of the operated repository alone, and the two checks of a main worktree no entry names apply only where the operated repository is a linked worktree (D11). The `gitdir` check applies to every administration directory in scope. So each of these arms, and is tested beside refusal 5's three forms: a plain nested clone, a submodule whose module `config` sets `core.worktree`, and a submodule operated from its own worktree. |
| Q101 | boxed-intermediate-route-evidence | Medium | Answered: the in-box tests on Linux CI cover each intermediate component, and each change succeeds in the box while the close refuses, naming that component. The components are:<br>- `mods` on the gitfile's route, re-pointed, in item 68's layout;<br>- `x/y` replaced by a symlink, in its gitfile form and in its `commondir` form;<br>- `w` on a module's `core.worktree` route, re-pointed (Q84). |
| Q102 | ordinary-work-box-coverage | Medium | Answered: one operation table in the corpus states which operation applies to which layout under each boundary. The pins, `Engine::drive` and the box each iterate it (decision 0071 ruling 5).<br>- **The in-box test** enumerates every layout whose box builds and every operation that applies there. Among them are the LFS-filtered add, the shallow deepen, the recursive update over initialized submodules and the commit in a plain nested clone. It asserts each command's exit, its host postcondition and a clean close.<br>- **Unboxed only.** `git worktree add` outside the checkout, since the box shows nothing there. |
| Q103 | ratchet-invocations | Info | Fixed: task 11.4 names the invocations, and what stays pending.<br>- **Run locally:** `bash quality/ratchet.sh files`; `bash quality/ratchet.sh clones`, where jscpd is installed; `bash quality/ratchet.sh baselines d089a694b3`; `cargo test -p brokkr-cli --test it -- suppressions ratchets`; and clippy, which holds function length, nesting and arguments (`clippy.toml`).<br>- **Pending CI:** `quality/ratchet.sh crap`, which needs the exact-coverage LCOV and holds cyclomatic complexity; and `quality/ratchet.sh api`, unless the pinned nightly and `cargo-public-api` are present. |
| Q104 | hooks-and-template-route-components-unbound | Medium | Answered: every hooks directory and template directory is recorded with its route, every component and its resolution, as a configuration file is, and walked whole where the route resolves (D1, D5).<br>- **Measured** (item 69). Re-pointing only a tracked symlink `.hk` on `core.hooksPath = .hk/hooks` made the next `git commit` run the new target's hook, with the value unchanged, and Git's absolute answer gave only the resolution, so refusal 9 cannot see the link. Re-pointing only a worktree symlink `tl` on a global `init.templateDir` made `git init` copy the new target's hook and `config`, whose `core.fsmonitor` ran. Re-pointing only a tracked symlink on a symlinked `.git/hooks`'s target path moved the default hooks the same way.<br>- **Where each route starts.** At the path Git spells: an absolute value as written, a `~/` one beneath `HOME`, a relative `core.hooksPath` beneath the canonical toplevel of each repository that reads it, and a default hooks directory at `<git directory>/hooks`, so a symlinked `hooks` continues the route through its link. Amended for Q111: a default hooks route starts at `<common directory>/hooks`, which Git takes in a linked worktree too.<br>- **The close** resolves each route again from that path and compares it whole before it walks the resolution, never walking the arm's canonical path again. A re-point is named by its link, in step 1 for a hooks directory and in step 2 for a template directory (D8).<br>- **The tests.** Scenarios re-point only `.hk`, only `.hk2` and only `tl`, through the pins and in the box, and each closes refused, naming the link. On `d089a694b3`, which resolves no configuration key, the `.hk` and `tl` closes are clean while the operator's `git commit` runs the new hook, or `git init` copies the new template. The corpus adds the three layouts, so the census and the sweep run over them, and the census's routes take in the path Git spells to the template it copies. The binding mutation records a hooks or template directory by its resolution alone and walks the arm's canonical path at close; under it each test fails, and the census fails naming `.hk` and `tl`.<br>- **The routes the visit also named.** The directories an alternates file names already keep their routes and identities (the close-check delta's data requirement), resolved by the one resolver (design DD9). An administration directory's `gitdir` does not take a recorded route: the worktree it names lies outside the checkout, item 5's (Q50), and gives the operated repository no direction (D1). Its bytes are recorded with the common directory, refusal 5 judges where it resolves at every arm, and the prune allowance is judged on its resolution at arm (D7). |
| Q105 | unchecked-arm-ignores-bare-repository-discovery | Low | Answered: refusal 3 also holds at the operated directory, and at every ancestor of it nearer than any `.git` entry (D3, D8).<br>- **Measured** (item 70). With no `.git` entry above it, Git took a bare repository as the git directory from the repository and from a subdirectory of it, and ran its `reference-transaction` hook on `git update-ref`. A bare shape nearer than a `.git` ancestor won over it, a `.git` entry nearer than a bare ancestor won over that, and `HEAD` with a `commondir` alone was enough.<br>- **By reading.** At `d089a694b3`, the walk up to the first `.git` entry tests no bare shape, so such a span armed unchecked, and a namespace-boxed seat could write the bare repository's `hooks/` and `config`.<br>- **The rule.** The arm walks up from the operated directory as Git's discovery does, testing each directory for a `.git` entry and then for refusal 3's shape, without Git. The first shape it meets refuses with refusal 3, naming that directory, in step 2 of the arm's order. The span arms unchecked only where it meets neither, so design DD11's `NoRepository` cannot be made over a bare repository. A bare shape beyond the nearest `.git` entry lies outside the checkout, item 5's.<br>- **Refused: name the layout outside the class** (D3(d)).<br>- **The tests.** An operated bare repository, and a subdirectory of one, refuse through the pins and `Engine::drive`, where no seat launches; on `d089a694b3` the span arms unchecked and the seat runs. A bare shape between an operated subdirectory and its `.git` ancestor refuses, naming it, and one beyond the `.git` entry arms. The guide gives the remedy: operate a worktree of it. |
| Q106 | refusal-7-tilde-form-in-design-only | Low | Answered: the deltas stand, and design DD8 and task 2.2 drop the `~`. Git expands no `~` in a location variable (measured item 38), so an absolute `HOME=<d>/u~old` names its own `.gitconfig`, which Git read (item 71). A leading `~` makes no absolute path, which refusal 7 already refuses as relative. A scenario pins both: the absolute value holding `~` arms and records `<d>/u~old/.gitconfig`, and `GIT_CONFIG_GLOBAL=~/g.cfg` refuses. The test binds by the mutation that refuses any `~` (D5). |
| Q107 | canonical-form-beneath-unsearchable-directory | Low | Answered: the close-check delta and D8 gain the fourth form design DD2 gave `CanonicalPath::of`, and the unreadable route step.<br>- **The form.** A path Brokkr cannot look up, because a directory on it lacks search permission, is named by that directory: its deepest searchable ancestor joined with its next component. As an absent path names what a seat must create, this names what a seat must change. Measured, `lstat` of a mode-000 `~/.config/git` answered a directory, and `lstat` beneath it failed with `EACCES` (item 72).<br>- **The route.** The resolver ends such a route with an unreadable step at that directory, and the record there is unreadable. Only a configuration location may be recorded so. Any other route that meets one refuses, typed, as design DD3 keeps it for a git directory's content.<br>- **Q69's scenario, exactly.** The record holds `Unreadable` at `/h/.gitconfig`, the mode-000 file's own path, and at `/h/.config/git`, the canonical form of `/h/.config/git/config`. A seat's `rm` of the file, or its `chmod`, refuses naming `/h/.gitconfig`. Its `chmod` of the directory, alone or with `rm -r`, refuses naming `/h/.config/git`. |
| Q108 | arm-order-step-4-and-refusal-8-met-as-10 | Low | Answered (D8).<br>- **Step 4's key.** Kind first, in the order 1, 2, 3, 6, 4, 5 and 8, then canonical path within one kind. Refusal 8's command-scope variables follow its files, in the order Git lists them, and refusal 7's variables in step 1 are taken by name. A scenario pins it: a bare shape at `a` beside a `.GIT` at `z` refuses with refusal 2, naming `z/.GIT`, and two bare shapes refuse naming the first by canonical path.<br>- **Forms Git cannot expand.** Where Git reads an include path or a `core.hooksPath` of `~user/` for a user that does not exist, or of `~/` with `HOME` unset, Git exits 128 (measured item 73): for an include, at every command in that repository, the arm's listing of one file there included; for a `core.hooksPath`, at the arm's hooks question, as at `git status` and `git commit`. So the arm meets refusal 10 first, naming the repository and the question, with Git's line as display text. Refusal 8 names those forms where Git does not read them, as in an include whose condition does not hold at arm. It names `%(prefix)/`, an existing user's `~user/` and a refused `init.templateDir` wherever they stand: Git expands the first two, and reads no template at arm. Refusal 8's row and the guide say so, and the guide gives refusal 8's remedy for such a refusal 10.<br>- **The corpus's forms.** Refusal 8's tests use `%(prefix)/` on an include that applies and on a `core.hooksPath`, and `~<a user that does not exist>/` in an inactive include. Refusal 10's tests use that user's form on an include that applies and on a `core.hooksPath`, and `~/` on an include under an unset `HOME`. |
| Q109 | q67-disposition-superseded-unmarked | Info | Fixed: Q67's row now says it was superseded by design DD12 and restated for Q80, as Q59's says. |
| Q110 | held-repository-configuration-routes-unrecorded | Medium | Answered: configuration Git reads for a repository only once it activates or creates one is configuration of the class. It is listed, and what it names is recorded by the general rules, and a relative hooks path that such a repository reads refuses (D5, D6).<br>- **Measured.** A deinit'ed module's own include into the worktree, and its absolute hooks directory, ran on the operator's `git submodule update --init`, and the include's fsmonitor ran again on the next `git status` (item 75). Under a global relative `core.hooksPath`, the hook a seat put beneath the gitlink path ran too. After a seat's `git mv` of the gitlink, data alone, the hook beneath the path it moved to ran instead (item 74). A template's own configuration directed every repository Git made from it (item 77).<br>- **Why Q29's reason failed.** It asked a held module git directory nothing, since Git takes direction from one only once an entry in a walked directory names it, and such an entry refuses. That holds for a seat's entry. It missed the operator's own activation, which the guide gives as Q56's remedy.<br>- **What is listed.** A held module git directory's own `config` and `config.worktree`, and a template directory's, each where it is a regular file. The configuration question lists each as it lists every recorded configuration file, from the operated repository's entry directory, where it needs no repository of the file's own (item 75). What their keys name is recorded by the general rules: an include of a held module's file from its git directory, where Git opens it, recursively and whatever its condition, and an absolute or `~/` include or `core.hooksPath` as written. So the visit's (b) refuses at close, naming `tools/x.cfg` or the hook.<br>- **What refuses (refusal 8).** A relative `core.hooksPath` that a repository with no region reads: one in the shared configuration, which every repository Git creates or activates reads, or in a held module's or a template's configuration, or in a file one of them includes. Git resolves it beneath a worktree it places only at activation or creation, and data chooses that worktree: the index and `.gitmodules` place a held module's (item 74), and the URL `.gitmodules` names fills a new module's (item 76). So it names no one directory, the reason a relative `init.templateDir` refuses. The visit's (a) refuses at arm, naming the global file. A relative include in a template's configuration, which Git reads from each new git directory, refuses too, and so does a template's `core.worktree`, which Git makes the toplevel of every repository it creates (item 77).<br>- **Not routes.** A held module's `core.worktree`, which deinit unsets and activation rewrites for the path data gives (item 74), where its `config` enables no `extensions.worktreeConfig`, which the arm refuses (amended for Q116); and an `init.templateDir` in either kind of file, which Git reads from the shared scopes alone (item 49).<br>- **Refused** (D5): the visit's first remedy, a relative hooks path recorded beneath the gitlink path, which data moves (item 74); refusing every held module or template whose configuration names a route, which the general rules hold; and naming it outside the class, since the guide's own remedy activates it.<br>- **The tests.** The corpus adds (a); (b); a held module's own relative hooks path; and a template's absolute include, relative include and `core.worktree`. The baseline probes add, as a seat's mutation under a shared relative hooks path, a gitlink added as data. (b) refuses at close through the pins, `Engine::drive` and the box, and on `d089a694b3` closes clean while the operator's `git submodule update --init` runs the hook and the fsmonitor. (a) refuses at arm through the pins and `Engine::drive`, where no seat launches. On `d089a694b3` it arms, and that command runs the hook a seat placed. The sweep's oracle runs that command last, so a held module's direction is measured (D14). |
| Q111 | linked-worktree-default-hooks-route-start | Low | Answered: a repository's default hooks directory is `<common directory>/hooks`, as `git rev-parse --git-path hooks` answers, and its route starts there (D1, D5). Measured, Git took the common directory's `hooks` in a linked worktree, whose own git directory held none, and re-pointing only a tracked `.hk3` on that link's target path moved the hooks `git commit` ran (item 78). A repository that is no linked worktree has its git directory as its common directory, so nothing else changes. The walk of a common directory takes `hooks` as that route's first component, and never walks it again at the arm's canonical path (Q104). The box's empty tmpfs already lands on the common directory's `hooks` (`workspace.rs:370`). A scenario and a corpus layout re-point `.hk3` through the pins and in the box. The close refuses, naming `.hk3`, and the evidence records what `d089a694b3` does. |
| Q112 | hk2-box-test-listed-inconsistently | Info | Fixed: `.hk2` is re-pointed in the box wherever the record lists the in-box re-points, beside `.hk`, `tl` and Q111's `.hk3`: the box scenario, MS6's in-box paragraph, design DD15 and task 6.4. A symlinked `.git/hooks` gets no mount, so the seat can re-point `.hk2` there, and the close refuses, naming it. |
| Q113 | tasks-group-0-1-checks-stale | Info | Fixed: task 0.1 names the spec commits through this revision, this one by its subject, since a commit cannot name its own hash. Task 1.4's check names `hands/git.rs` and `crates/brokkr-runtime/Cargo.toml` beside the corpus modules. |
| Q114 | template-content-route-files-unruled | Medium | Answered: Git copies a template's content into each new git directory as written, and refusal 8 refuses every entry of it that names the next step from where its copy stands: a symlink at any depth, and at its root a `commondir`, an `objects/info/alternates`, or an entry named `modules` or `worktrees`, whatever its type (D5). The template is walked whole, following no symlink in it: each is recorded by its link alone.<br>- **Measured.** Git copied a template's symlink as written, at its root and in `hooks/`, and resolved it from each new git directory. A relative `hooks` link made the operator's `git submodule update --init` with no existing module store (Q122) run a `post-checkout` a seat wrote in the superproject's worktree (item 79). An absolute `commondir` naming a repository a seat made in an ignored directory became the common directory of a repository `git init` made, whose `git commit` ran that repository's hook and `core.fsmonitor`. The operator's `git submodule update --init` failed there, but left the module with that common directory, and the superproject's next `git status` ran the fsmonitor. A relative `commondir` named another directory from each new repository (item 80). A template's alternates were copied and reported (item 81). A template's `modules/lib` became the module git directory `git submodule update --init` used, whose `core.fsmonitor` the superproject's next `git status` ran, and a template's `worktrees/x` gave a new repository a linked worktree `git worktree list` named (item 82).<br>- **Why the general rules cannot hold them.** The arm walks a template where it lies, and Git's copy gives each entry a git directory's meaning only where the copy stands. A relative value has no one base there, Q110's reason for a template's relative include. An absolute one would need the template read as a git directory besides: its `objects` link as a store with alternates of its own, `modules` and `worktrees` as repositories in scope with their own configuration listed, and a `config` link as configuration Git writes through (item 79). That is a second walk for a shape no commission names, which ruling 2 declines.<br>- **What arms.** A template of directories, regular files and special files. Its own `config` and `config.worktree` are listed (Q110), and its `hooks`, `HEAD`, `info/` and `description` are held by digest. That is what pre-commit's `init-templatedir`, git-secrets' installation, Git's own templates and the `HEAD` idiom that predates `init.defaultBranch` write (item 83). A `gitdir` at its root refuses nothing: no command item 83 traced read one there. A symlink on the template directory's route, such as `tl`, stays a route component (Q104).<br>- **Refused** (D5): the visit's second remedy, recording an absolute target as a route and refusing only a relative one, for the reason above; refusing only a relative symlink, since an absolute `objects`, `modules` or `config` link takes a git directory's meaning in each copy too; a refusal only where Git copies the symlink, one more rule for a dot-named link; and naming the entries outside the class, against D5(f)'s reason.<br>- **The cost.** An operator whose template holds such an entry parks every run until it is gone: a symlink replaced by a copy of what it names, or the template directory itself linked, whose route the class records, and a `commondir`, alternates, `modules` or `worktrees` entry removed. The rule takes an entry's kind, not Git's copy rule, so a dot-named symlink, which Git does not copy (item 83), refuses too.<br>- **The tests.** The corpus adds templates holding a relative `hooks` link into the superproject's worktree, a symlinked hook file, an `objects` link to a store over the entry budget, an absolute `commondir` into an ignored directory, alternates, `modules/lib` and `worktrees/x`. Each refuses with refusal 8 through the pins, naming the entry, and the first through `Engine::drive`, where no seat launches. On `d089a694b3` that span arms, and the operator's `git submodule update --init` runs the hook a seat wrote where the link leads. The `objects` link refuses with refusal 8 before any budget. A template of directories and regular files, holding a `HEAD`, an `info/exclude` and a root `gitdir`, arms. The tests bind by the mutation that decides no template entry, under which each refused layout arms, and by the one that follows a template's symlink, under which the `objects` layout meets refusal 11 instead. The sweep creates the names of Git's repository layout in every template directory too. |
| Q115 | core-worktree-in-config-worktree-unrouted | Medium | Answered in design (DD23): decision 0164 ruling 4's refusal of `extensions.worktreeConfig` covers every repository the arm records, not the operated one alone: each nested repository with a region, and each held module git directory (D5). So in every layout that arms Git takes `core.worktree` from a repository's own `config` alone, and the places that said so now say why.<br>- **Measured.** As the visit found, `git sparse-checkout set` in a submodule enabled the extension in the module's `config` and moved its `core.worktree` into `config.worktree`, where Git took it ahead of `config`, and re-pointing only a tracked symlink `w` on that value's route moved the module's toplevel and the hooks `git commit` ran, with `lib/.git`, `config` and `config.worktree` unchanged. Git takes the extension from a repository's own `config` alone, at format 0 or 1 and as a bare key. Set in a file that `config` includes, in the global scope or in the command scope, it made Git read no `config.worktree`. A nested repository's linked worktree reads `worktrees/<id>/config.worktree` under it (item 84).<br>- **The rule.** The arm judges each such repository's own `config` by that file's own listing, reading the value with Git's boolean as decision 0164 does, and refuses with decision 0164's `WorktreeConfigEnabled`, naming that `config`. It also refuses wherever Git's listing for a repository with a region gives an entry the scope `worktree`, naming the file Git read at that scope, so Git's own report holds the file judgement to what Git reads on the operator's layout. Each scope Git lists is one of the five it prints, `system`, `global`, `local`, `worktree` and `command`, and any other is an answer the arm cannot read (refusal 10). The operated repository requires an unconditional check in step 2 of the arm’s order (Q118–Q119), and every other repository is judged in step 4, after refusal 8 (D8).<br>- **Refused** (D5): the visit's first remedy, a `core.worktree` route from whichever of `config` and `config.worktree` Git reads, which models which file Git reads, which value wins, and when, for a layout no commission names; refusing only a `config.worktree` that sets `core.worktree`, though Git reads that file's every other key too; and judging every recorded configuration file, which refuses an extension Git ignores (item 84). Design DD23 rules on the council's further claims.<br>- **The tests.** A submodule after `git sparse-checkout set`, and a plain nested clone whose own `config` enables the extension, each refuse at arm through the pins and `Engine::drive`, naming that `config`, and no seat launches. On `d089a694b3` each arms and the seat runs. Through the closure seam, a listing with a `worktree` entry refuses, naming its file, and one with a scope Git does not print refuses with refusal 10. They bind by the mutation that judges the operated repository alone, under which the layouts arm, and by the one that drops the scope check. A behaviour assertion holds items 84 and 85 on every CI host. The visit's `w` variant is not added: on `d089a694b3` it is Q84's baseline, since that code records no `core.worktree` route at all, and after this change it refuses at arm as the plain layout does. |
| Q116 | held-module-config-worktree-survives-deinit | Low | Answered by Q115's rule: a held module git directory whose own `config` enables `extensions.worktreeConfig` refuses the arm, naming that `config` (D5).<br>- **Measured.** After `git sparse-checkout set` in `lib`, `git submodule deinit -f lib` warned that it could not unset `core.worktree`, and left the extension in the module's `config` and `core.worktree` in its `config.worktree` (item 85). The visit showed that value winning when the operator's `git submodule update --init` activated the module after a seat's `git mv`.<br>- **D5's reason, restated.** A held module's `core.worktree` names nothing where its `config` enables no extension: deinit unsets the key in `config`, activation writes it anew for the path data gives (item 74), and Git reads no `config.worktree` for the module then. The arm refuses every other held module.<br>- **Refused:** the visit's first remedy, a route for that value from the module's git directory, for Q115's reason.<br>- **The remedy** the guide names: initialize the module with `git submodule update --init <path>`, then undo its sparse checkout as Q117 states, or remove its git directory where no commission needs it (item 85).<br>- **The test.** The sparse submodule, deinit'ed, refuses at arm naming `.git/modules/lib/config`, and binds by the mutation that leaves held modules out of the judgement. |
| Q117 | sparse-submodule-update-rewrites-module-config | Low | Answered by Q115's rule: a submodule whose own `config` enables the extension, as `git sparse-checkout` leaves it, refuses at arm, so no seat's `git submodule update` meets the rewrite. The four statements of "the bytes it had" (item 47, D7's remedy, the close-check and measurement deltas) now say they hold where the module's `config` sets `core.worktree`.<br>- **Measured.** As the visit found, the first update after `git sparse-checkout set` wrote `core.worktree` back into the module's `config`, new bytes, and later ones rewrote it with the bytes it had. In a separate fixture with no prior update (Q132), after `git sparse-checkout disable` and `git config --unset extensions.worktreeConfig` in the submodule, `git submodule update` and `git submodule update --init --recursive` left that `config` as it was, inode included: no file Git read for the module then set `core.worktree` (item 85).<br>- **The remedy** the guide names: in the submodule, `git sparse-checkout disable`, then `git config --unset extensions.worktreeConfig`. No `git submodule update` is needed after them, though both council positions assumed one.<br>- **Refused:** the visit's first remedy, naming the first update's rewrite as a park cost and an update before the run as its remedy, since the layout refuses at arm and an update leaves the extension set.<br>- **The test.** Ordinary work over both histories of the remedied submodule arms, and a seat's `git submodule update` and `--init --recursive` close clean through the pins. |
| Q118 | worktree-config-include-masks-own-enable | High | D5, D9. Read the common file independently before the supplementary check. Item 87 disproves the claim that a combined listing could only over-refuse. |
| Q119 | operated-step-two-guard-not-unconditional | High | D8, DD10. Every operated pin checks decision 0164 in step 2. A namespace work effect has no read-only guard to rely on. |
| Q120 | private-common-build-skips-decision-0164 | High | D9, DD12. Check the sealed host common before dispatching to either store. A private build reads that same config and can run without an arm. |
| Q121 | gc-last-worktree-container-removal | Medium | D7. Accept disappearance of the real parent only when every entry qualifies at arm. Item 88 distinguishes the live sibling. |
| Q122 | template-copy-requires-new-module-store | Medium | D14. Assert an absent store for template copying and a retained one for Q110 activation. Item 89 shows why these fixtures cannot be interchanged. |
| Q123 | config-null-bare-key-framing | Medium | D6. Type bare and explicit values separately after the exact scope and origin fields. Empty and bare give opposite decisions (item 87). |
| Q124 | refusal-variable-without-canonical-path | Medium | D3. Name the variable for 7 and command-scope 8. No filesystem object exists to canonicalize. |
| Q125 | index-precondition-missing-typed-cause | Medium | D6. Inspection yields a distinct nonregular-index cause. There is no process outcome to report. |
| Q126 | reader-merge-across-includes | Medium | D5. Union reader sets transitively, even on a previously visited pair. Losing a shared reader loses its template. |
| Q127 | sweep-omits-present-directories | Medium | D14. Generate both replacements for presence-only directories too. Their contents and kind still matter. |
| Q128 | baseline-requires-preserved-success-to-fail | Medium | D14. A preserved success binds by mutation. Assert the new literal location separately. |
| Q129 | ordinary-engine-operation-matrix | Medium | D14. Every applicable unboxed operation runs through the engine from the common table. A subset could miss an engine-only regression. |
| Q130 | verify-snapshot-rearm-coverage | Medium | D3. Resync spends the first authorization. The effect is in flight when the second arm fails. |
| Q131 | held-hooks-engine-box-coverage | Medium | D14. Exercise each independent write on all three paths. An include check cannot prove the hook check. |
| Q132 | sparse-undo-inode-depends-on-prior-update | Low | D7. Cover both histories. Equal bytes and mode survive both inode outcomes (item 90). |
| Q133 | sweep-data-controls-versus-exclusions | Low | D14. Two deliberate data controls are counted separately from direction changes and excluded probes. |
| Q134 | optional-prefix-sweep-scope | Low | D14. Skip refused forms only. The literal include is a supported file. |
| Q135 | admin-gitdir-route-table-conflict | Low | D1. Compare the administration file itself. Its external target supplies arm facts and no second close rule. |
| Q136 | worktree-list-task-scope | Low | D6, task 4.2. One operated listing per complete arm suffices for refusal 5. |
| Q137 | refusal-kind-before-production-consumer | Low | DD24, task 5.2. Introduce the projection with its production evidence consumer to avoid an unused API (0071 ruling 6). |
| Q138 | store-classification-variant | Low | DD4, task 3.2. Descend with store scope. Only the alternates route needs recording inside the data store. |
| Q139 | removed-refusal-still-constructed | Info | DD24, task 2.1. Migrate the snapshot walker before removing its variant. The group build decides. |
| Q140 | public-api-snapshots-incomplete | Info | DD24, tasks 2.5, 6.5, 8.2 and 11.4. Check protocol, hands, runtime and every affected crate after its last public change. Pending tools leave a pending gate. |
| Q141 | merged-include-budget-owner | Medium | D8, CC9. Shared configuration pays once for a shared pair. Arrival order cannot decide which limit parks the run. |
| Q142 | sweep-unavailable-git-answers | Medium | D14, MS4. Compare plain Git from actual starting directories. A lost answer must never certify a clean close. Item 91 distinguishes links by target kind. |
| Q143 | lfs-first-add-parent | Medium | D7, CC7 and MS5. Permit creation of the real data container on the first add. The current test creates it before arm, so it cannot prove this operation. |
| Q144 | sweep-recorded-ancestor-boundary | Low | D14, MS4. Keep host ancestors in the manifest and outside the writable fixture. Account for each excluded path. |
| Q145 | sweep-two-span-directory-eligibility | Low | D4, MS4. Only a removal that affects walk scope alone can reach span two. A hooks route already requires refusal in span one. |
| Q146 | bare-template-dir-decision | Low | D5, CC2. A bare key selects no configured path. Item 92 shows the installation default still applies, unlike Q76’s explicit empty value. |
| Q147 | first-admin-container-diagnostic | Low | D8, CC4 and BX2. Apply canonical order to every disallowed addition, including the first parent. Item 93 shows when the parent already exists. |
| Q148 | close-budget-precedence | Low | D8, CC9. Compare the armed records first. An incomplete scan of additions reports its limit before any ordinary addition. |
| Q149 | post-arm-index-evidence | Low | D6, CC10. The same inspection can fail before or after a launch. The journal must distinguish these stages without inventing a Git outcome. |

## Outside the class, and why

Each item is restated as a requirement in `git-direction-class`, and named in decision 0166 (D15).

1. **What a configured command line or a hook runs or reads in turn,** such as `tools/fsmon` or the `.husky/pre-commit` husky's hook runs. The command line and the hook are in the class. What a shell command executes is no path Git resolves, and an operator who configures one has delegated it to the work product, as `make` does.
2. **Data Git reads from the worktree, and attribute and ignore rules of every scope:** `.gitignore`, `.gitattributes`, `.mailmap`, `.gitmodules`, and the global and system attributes and excludes. They select among programs the configuration names and name none themselves. `.gitmodules` names URLs, paths and names. A URL fetches data, a path is walked content, and a name selects a directory beneath a recorded `modules/`. A path also places a held module's worktree when Git activates it (measured item 74), and a URL fills a new module's. Neither names direction, since every relative hooks path that a repository with no region reads refuses (refusal 8, Q110). Git ignores a name that would leave `modules/`, and refuses an `update = !command` from `.gitmodules` (measured item 12).
3. **What a seat writes into the object and ref stores, and `shallow`.** Committing writes both stores, and deepening rewrites `shallow`. The class fixes which stores Git uses, not their content. The engine's reads pin `core.useReplaceRefs=false`, and `info/grafts` stays recorded. Object integrity is a follow-up for the delta reads (D15).
4. **The operator's environment:**
   - its variables, and the command scope's values. Of Git's own variables, the six that name where Git takes a repository's direction besides configuration refuse the arm instead (refusal 7, Q63). Every other one names configuration the class records, or no direction (D15);
   - the Git installation the environment runs, wherever `PATH` and `GIT_EXEC_PATH` find it: its programs, and its own templates, which no configuration names (Q58);
   - the installation's own system location where no file is there, and configuration Git reads only under another environment.

   Under the namespace box a seat writes none of these, unless the operator installed the Git the engine runs where the box shows the seat writable. That hands the seat Git itself, which is no route of Git's direction. Under the container boundary a seat that can write the installation can replace Git itself, which decision 0142 leaves to the outer container. Every file Git reads under the engine's environment, and every location it names there, is in the class wherever it lies, or refuses the arm.
5. **Discovery started from a directory the walk does not enter,** other than one the arm refuses:
   - a directory Git ignores in its region, that holds no tracked path and was not in the span's scope at arm, one made again after an earlier span removed it included;
   - a directory beneath a `.git` entry, reached by its own path;
   - any directory outside the checkout, however it is reached: a sibling linked worktree, and a symlink's target outside, among them.

   The reasons:
   - **Ignored directories.** The operator's plain Git, run from the toplevel, neither lists nor enters an ignored directory, and what lies there is build or seat output. Walking build trees at every arm and close is not affordable, and builds make repositories there in ordinary work. A directory of the scope cannot stand at its span's close outside the scope unrefused. A symlink from a walked directory into the unwalked checkout refuses.
   - **Removed and made again.** One span can already make a new ignored directory beside the operator's files and plant a repository in it (measured item 30). So a removal in one span and a re-creation, ignored, in the next reaches nothing more. Holding removed paths across spans would need engine state no journal holds, and the deletion of tracked paths shows in the span's delta.
   - **Inside a `.git` entry.** No operator command starts inside a `.git` directory by its own path, and a symlink into one refuses.
   - **Outside the checkout.** Under the namespace box a seat writes there only through a declared `rw` bind. Under the container boundary a seat that can write there can already rewrite the container user's shell startup files and the programs on its `PATH`. A sibling worktree that a Brokkr run operates is armed and closed by that run, and the common directory is walked whole, so every sibling's administration directory stays recorded.
   - **A worktree no record names.** Refusal 5 places every worktree of the operated repository that Git's records name. It refuses an operated linked worktree whose main worktree none names, or whose main worktree `core.worktree` places (D11, Q57). A directory whose `.git` entry names a repository in scope, and that no record names, is a repository there like any other.
6. **Which file a configuration condition selects.** Every file any condition names is in the class, whatever it answers, and so is every hooks directory such a file names (Q61). So a seat that steers a condition chooses among recorded routes. The `:(optional)` prefix, a condition on a path's existence, is refused on the route keys where Git reads it as one (refusal 8).
7. **A private-common lane's own store (decision 0138).** Only the box's Git reads it, and promotion reads only its objects and refs, with fsck.

## Not changed

- **The engine's pinned Git invocation and its hardening (decision 0164 ruling 4):**
  - `--git-dir`, `--work-tree` and `GIT_COMMON_DIR`;
  - the scrubbed environment and the `-c` pins;
  - the refusals of the operated repository's `extensions.worktreeConfig` and primary `commondir`, at arm and at the box's build. The checks now cover all arms and both build paths, with independent file readings under the class’s deadline (Q80, Q118–Q120). The arm also refuses the extension in every other repository it records, which no box judges (Q115).
- **Decision 0138's lanes, and the container boundary (decision 0142).** Private-common lanes, promotion and what the private store copies stay as they are. The container boundary builds no mount namespace, and its read-only seats keep the full-tree snapshot.
- **The box's pins of the operated repository's own leaves** (decision 0164), and its refusal of a leaf that is a symlink (U8k). Its pins of nested repositories (decision 0165 ruling 2) are removed (D9, design DD12), and so are the read-only binds of every `modules/*/config` that decision 0164 ruling 4 lists (Q79).
- **The cap values:** 512 entries and 8 MiB per budget, 1 MiB per file. Budgets are named per record (D8), and no value changes.
- **The allowed in-progress state** (`rebase-merge/git-rebase-todo`, `sequencer/todo`), with decision 0165's reason.
- **Delta-read semantics** beyond what honest reads require.
- **Frozen surfaces:** `contracts/`, `policy/phase-machine.json`, `reference/` and `fixtures/`. A direction refusal reaches the journal as an opaque `TreeEvidence` string, and the park of a refused arm carries the same string.
- **Review and gates:** the review severity table, and every gate, ratchet and coverage threshold.
- **A reftable repository's `reftable/`** stays recorded, so a ref update there refuses. Treating it as data is a follow-up.
- **A repository-local `filter.lfs.*`** keeps decision 0139's content-filter refusal on engine reads. The git-lfs layout configures its filter globally, as `git lfs install` does.
- **Pre-existing macOS failures** the commission lists as fixed on main after this lane's base.
- **Attempt settlement** (decision 0006's addendum, #403), its accepted residuals included. The class relies on it (D12).
- **Windows** (decision 0063).

## Impact

The design (`design.md`) names the modules and types.

- **`crates/brokkr-hands/src/hands/git` and `git/direction`:**
  - one resolver of routes, which takes each relative value's base from the path Git read its file by (D8, Q65), and one canonical-path function (D8, D17);
  - the manifest's records, budgets and ordered comparison;
  - the arm's refusals as typed `GitPinError` variants (D2);
  - the walk by region, which follows no symlink and keeps the scope (D4);
  - the arm's questions to Git under the engine's environment, and the two data questions per repository with a region, each under the 120-second deadline with a typed outcome (D6);
  - decision 0164's refusal of `extensions.worktreeConfig` decided for every repository the arm records, from each one's own `config` and from the scope Git lists for each entry, by the predicate decision 0164's four callers share, retyped over parsed entries with both operated file checks independent of `container_ro` (Q115, Q118–Q120, design DD23);
  - the configuration records: includes, hooks directories and template directories found by Git's own listing of each regular configuration file (D6, Q64), a held module's and a template's own among those files (Q110), a template's content walked following no symlink in it and refused where an entry names the next step from each copy (Q114), the global and system locations, and the refusals of the location and direction variables (Q63) and of route values in forms the class does not resolve, the `:(optional)` prefix among them (D5);
  - the data list and the ordinary-work allowances (D7).

  `observe.rs` is 532 code lines and `pins.rs` about 700. A new responsibility gets its own module, with its own type and invariants, never a sliced `impl` (decision 0135).
- **`crates/brokkr-hands/src/hands/namespace/workspace.rs` and `workspace/git_binds.rs`:**
  - the box's pins reduced to the operated repository's own, with every nested-repository mount, the build's walk and its Git questions removed (D9, design DD12);
  - the hooks rule;
  - the operated store's two refusals, its `objects` or `refs` and its alternates (D10, Q66), decided by one query over the box's own mount table;
  - `GitArmRefusal::NestedGitOutsideWorktree` removed (D9);
  - decision 0164's refusals kept at build, with `GitArmRefusal::ConfigUnanswered` for a listing of the common directory's `config` that is not answered, in place of today's free-text error (Q80).

  New in-box tests go in a module of their own, because `workspace/tests.rs` is at 1,748 of 2,000 test code lines.
- **`crates/brokkr-hands/src/hands/snapshot.rs` and `snapshot/git.rs`:** the nested walk's typed error mapping and one gitfile parser.
- **The deadline launch:** each Git question leads a process group of its own, which the deadline kills and reaps. In the engine it is registered with the attempt tracker, as the harness probe's launch is (`process::Launched`; design DD7).
  - The box runs only the two bounded decision 0164 file checks through it, stopping at the first refusal (D9).
  - `Launched::end` returns the leader's exit status, so a signal is kept, and the harness probe takes the code from it (Q87).
  - Every answer is read whole by a reader of its own, never `drain_bounded` (Q90).
- **`crates/brokkr-runtime/src/engine`:**
  - `dispatch.rs` and `sequence.rs`: a refused arm parks before the seat launches (D3);
  - `heads.rs`, `heads/tree.rs`, `worktree.rs` and `gate_head_tests.rs`: the refusal's evidence, with no wildcard; one gitlink parser shared with the hands; the broken intra-doc link fixed; markers at `lib/M`;
  - `worktree.rs` and `heads.rs`: only a directory in no repository arms unchecked, and the arm's mapping of a resolution `NotFound` to `ArmCheckoutError::Spawn` goes (D3);
  - the files on the coverage list.
- **`crates/brokkr-hands/Cargo.toml` and `crates/brokkr-runtime/Cargo.toml`:** the corpus lives under `brokkr-hands`'s `test-support` feature, which `brokkr-runtime` enables through a dev-dependency edge (Q95).
- **New test modules, split by responsibility:** the corpus builders, the census, the sweep, the refusals, the reported routes and the ordinary layouts. `git/tests.rs` is at 1,925 of 2,000 test code lines and does not grow past its ceiling.
- **`crates/brokkr-cli`:** the opener inventory and doc truth stay true, and the errno tests match a typed kind.
- **`quality/public-api/brokkr-hands.txt`:** regenerated with CI's pinned `cargo-public-api` wherever a public item changes, or recorded as pending.
- **Docs:**
  - decision 0166, amended in place; decision 0164 ruling 4 and decision 0165 rulings 2 and 4, amended in place; its index row;
  - the direction paragraph and box notes of `docs/guides/journal-and-verification.md`, with the refused shapes, their remedies, and the costs and limits;
  - the box claims in `docs/security-model.md`.
- **CI:** the sweep may need a job of its own to fit its 15-minute bound. `strace` is installed on the Linux engine machines by `setup-bubblewrap`, and git-lfs is on the hosted images.

## Decisions

S1 to S48 of `5c739554f3` map to these in the Supersession table that follows them.

### D1 — The class is Git's resolution, recorded by route and refused on change

**The problem with lists.** Rounds 17 to 19 named files and layouts. Each list was correct for its layouts, silent on the next one, and the next review found it.

**The decision.** The class is stated as what Git resolves, not as files:

- **direction**, and **routes:** the `.git` entry, every path component, and every file that names the next step;
- **the repositories in scope.**

Every rule then applies to a route no one has reported. Each route is recorded twice over. Its **components** are each directory by identity and each symlink by its link, so a refusal names the link a seat moved, which is what the operator removes. Its **resolution** is the object it reaches, by identity, so any re-pointing is caught however many links it crosses.

Every git directory in scope is walked under its own budget wherever it lies, beneath a subtree the walk skips as data too. That is where round 19's adversarial member put the seat's copy.

**Which routes are recorded so (amended for Q104).** Every route the arm resolves: a `.git` entry's, a gitfile's, a `commondir`'s, a configuration file's, an alternates entry's, a `core.worktree` value's, and every hooks directory's and template directory's, a default `hooks` reached through a symlink included. A default hooks directory's route starts at `<common directory>/hooks`, which Git takes in a linked worktree too (amended for Q111; measured item 78).

- **Why hooks and template directories too.** Re-pointing only a symlink on such a directory's path moved the hooks Git ran, or the template it copied, while every configured value and every link before it was unchanged (measured item 69). Recorded by its resolution alone and walked again at the arm's canonical path, such a directory would close clean.
- **Administration files** (Q135). Compare each recorded administration `gitdir` by its bytes. At arm, resolve its target to decide refusal 5 and freeze the facts needed for a later prune. Its external worktree is outside the checkout under item 5 (Q50). Only a newly added entry needs the back-pointer check at close (D7).

Each object is recorded by the identity of its type:

- a directory by device and inode;
- a regular file by its digest and executable bit, never its inode;
- a symlink by its link alone, with what it names recorded in its own right;
- a special file by its type, and an absent path as absent.

**Refused:**

- **(a) Extending round 19's list with the newly reported shapes.** That is the one-file-at-a-time closing the operator ruled out on 2026-12-15.
- **(b) Recording the resolution alone.** It would refuse the reported layout naming `lib/.git`, whose bytes are unchanged, and send the operator to the wrong file.
- **(c) A file's inode.** Git and the tools around it rewrite by lock and rename (measured item 17), so an equal rewrite would park.

### D2 — Refuse by default

**The rulings.** On 2026-12-19 the operator ruled to support the commission's ordinary layouts and refuse anything else that routes Git's direction through seat-writable paths. The commission applies that to the whole specification.

**The decision (amended for Q46).** The class is closed by one predicate, not by a list of layouts.

- **Held:** a shape whose every route the general rules hold, recorded at arm and compared at close (D1, D4 to D8), is supported by those rules alone. The class adds no rule for any one shape.
- **Refused:** a shape that gives Git a route those rules cannot hold refuses the arm, typed, naming its canonical path or the offending variable (D3). Those shapes are exactly refusals 1 to 11, with decision 0164's. Refusal 9 holds the record to Git's own report at every arm, so a route kind no rule names cannot arm unrecorded where Git reports its destination.
- **The floor:** the commission's ordinary layouts, under the boundaries the table above marks, are what the measurement must show supported.
- **Beyond the floor**, the general rules hold, among other shapes:
  - a plain nested clone;
  - configuration includes, a hooks directory a conditional include names (Q61), a configured template directory of directories and regular files (Q58; amended for Q114), and alternates;
  - a symlinked `modules/` or `info/`;
  - a git directory beneath `.git/objects/` that a nested gitfile names;
  - a nested `.git` symlink, or a nested `commondir`, naming a git directory in a directory Git ignores;
  - amended for Q54: a repository whose git directory lies apart from its worktree, as `git clone --separate-git-dir` makes it, operated from that worktree; a bare repository's linked worktree; and a submodule operated from its own worktree;
  - amended for Q64 and Q65: a configuration file, gitfile, `commondir` or alternates file reached through a symlink, whose relative values take their base from where the link stands; and a global or system location that is `/dev/null`;
  - amended for Q110: a held module whose own configuration includes a file or names an absolute hooks directory, and a template whose configuration does.

  The corpus tests each of them.
- **The checkout** is the operated toplevel and every git or common directory in scope. A boxed seat writes the checkout under every boundary.
- **The namespace box** refuses besides, under that boundary alone, what it cannot serve (D9, D10).

**What each refusal replaces:**

- **1:** the tolerance of a `.git` entry naming nothing Git can use (S35, S43), and S48's region that answered for nothing;
- **2:** S27's and S48's rules for `.git` in another case or under HFS+ folding;
- **3:** S7's embedded bare repositories, their pins and their failures under `safe.bareRepository`;
- **4:** S44's regions under a `core.worktree` that names another directory;
- **5:** S45's entering of in-tree linked worktrees and its record of a stale one's path, and ruling 1's open question. Amended for Q54, it also covers an operated linked worktree's main worktree that nothing names, which no earlier rule held. Amended for Q57, it covers one that the common directory's `core.worktree` places;
- **6:** S28's and S34's symlink following, their scope by tree and their test of discovery's way up, and S38's walk into build trees behind visible symlinks;
- **7:** S46 kept. Amended for Q63, it also refuses the six variables of the engine's environment that name direction besides configuration, which no earlier rule held;
- **10:** S43's tolerance of Git's failures.

**Why this closes the class.**

- Every route of a shape that arms is recorded, and a change to it refuses at the close.
- Refusal 9 checks the record against Git's report at every arm, and the census and the sweep measure it over the corpus (D14).
- A shape whose route the rules cannot hold is refused, and never operated (D3). A seat that makes one is refused at the close as a change or an addition.

So no route stands unrecorded while a seat runs.

**Refused:**

- **(a) Keep supporting each rare layout with its own rules.** Ruling 2.
- **(b) Refuse such a layout only at the close, after the seat ran.** D3.
- **(c) An allow-list of the commission's layouts, refusing every other shape (Q46).** The clarify visit offered it.
  - **What it would cost.** A refusal, a test and a remedy for each shape the general rules already hold, and a park for every run whose checkout holds a plain nested clone, or whose configuration uses an include or alternates. Those parks would close no route the class leaves open.
  - **How the commission reads ruling 2.** It allows the spec to refuse a layout "where the current spec supports a rare layout at the cost of more rules", and a shape the general rules hold costs none.
  - **For the operator.** If the operator reads ruling 2 as an allow-list of layouts, this decision is where the change differs, and it is recorded `proposed` for that ruling.

**Cost.** An operator whose checkout holds a refused shape parks every run until the shape is moved, removed or ignored. The guide names each with its remedy. Embedded bare fixture repositories, linked worktrees inside the checkout, and visible symlinks into build trees are among them.

### D3 — A refused arm runs no seat

**What was open.** At `d089a694b3` the engine launches a span's seat whatever its arm answered, and reports a refused arm only at the close (Measured, by reading). Under refusal by default, that would give a seat one span over a layout the class does not watch. The operator, reading a refusal that names the layout, might then run Git there.

**The decision.**

- **The rule.** The engine launches no seat over a refused arm.
- **An effect's span** ends before its attempt launches. Where it arms before the attempt's start is journaled, as dispatch arms it, the run parks at once, which the journal admits before an effect starts.
- **After start** (Q93, Q130), the journal refuses a park with an effect in flight. A refused sequence step or verify re-arm settles that effect once with `EffectIndeterminate` through `append_gate_defect`, marked `GATE-CHANGED-TREE` with the refusal evidence. Replay folds to the park. No refused body launches.
- **Verify with a snapshot.** Resync can change the checkout. The first arm authorizes no body after `snapshot_and_resync`. On successful resync a new effect arm must succeed before the delta-head check and body. A failed snapshot keeps its existing setup-failure path.
- **A panel's carried reading** takes the active span's arm and arms nothing of its own, so no panel member launches over a refused arm either. At `d089a694b3` it armed a second pin, whose refusal only marked the reading refused (design DD11).
- **Evidence** (Q94, Q124, Q125). An arm refusal carries one location and one cause. Filesystem locations use D8's canonical form. Refusal 7 precedes all file access and names its environment variable. Refusal 8 names the variable for a command-scope value (Q91), otherwise the canonical file or entry. Keep the offending value for display where required, outside the structured evidence. A made-up checkout path would direct the operator to repair the wrong thing. CC10 pins the exact journal forms.
- **Scope.** This holds for every arm refusal of this class, decision 0164's included.
- **The unchecked arm (amended for Q49 and Q105).** A span arms unchecked only where the operated directory lies in no repository: it does not exist, or neither it nor any ancestor holds a `.git` entry or has refusal 3's bare-repository shape.
  - **How it is decided.** Without Git, before any Git question. The arm walks up from the operated directory as Git's discovery does, testing each directory for a `.git` entry and then for the bare shape (measured item 70).
  - **A bare shape first.** The first bare shape it meets nearer than any `.git` entry refuses with refusal 3, naming that directory. A bare shape beyond the nearest `.git` entry lies outside the checkout, and is item 5's.
  - **At `d089a694b3`.** `resolve_pinned` tested `.git` entries alone, so an operated bare repository armed unchecked, though a namespace-boxed seat writes its `hooks/` and `config` there (Measured, by reading).
- **Nothing else arms unchecked.**
  - Not started refuses with refusal 10, whatever stopped the spawn: a missing program, `EAGAIN`, `EACCES` or any other error.
  - An I/O error while the arm resolves the checkout refuses, typed, `NotFound` included. At `d089a694b3`, that `NotFound` became `ArmCheckoutError::Spawn` and an unchecked arm (Measured, by reading), and that mapping goes.

  So the carve-out cannot widen into a seat that runs unwatched.

**Refused:**

- **(a) Keep the close-time park.** A seat could change direction in the refused region unseen.
- **(b) Arm what can be armed and run.** That is support for the refused layout, which ruling 2 declines.
- **(c) Keep "Git cannot be spawned" as an unchecked arm (Q49).** At `d089a694b3` the only such arm came from a filesystem race, not a spawn, and a Git program that cannot start already armed refused there. An unchecked arm in a repository would let a seat run over an arm that recorded nothing.
- **(d) Name an operated bare repository outside the class (Q105).** The clarify visit offered it. A namespace-boxed seat writes the operated directory, so the class would claim nothing where a boxed seat reaches the direction the operator's next plain Git takes there. Ruling 2 refuses such a shape instead, and no commission names it.

**Cost.** A run whose checkout holds a refused shape parks before its first seat. The operator's resume arms again. An operator who operates a bare repository, or a directory in one, parks every run until a worktree of it is operated instead (Q105).

### D4 — The walk enters each region by its own answers, follows no symlink, and holds its scope

**Regions.** The operated repository's region is its toplevel. A nested repository's region is the directory holding its `.git` entry. Each runs down to the next nested entry, and each region's repository answers for it: its tracked paths and the paths Git ignores, asked through the engine's pinned invocation with its own directories.

**The walk.** In each region it enters every directory reached through no symlink and no `.git` entry that is tracked, holds a tracked path, or is not ignored. It never enters the operated repository's git or common directory, wherever they lie. In each directory it enters, it tests every entry:

- a `.git` entry is a nested repository;
- refusals 2, 3 and 6 apply.

It follows no symlink.

**The scope.** The directories the arm's walk entered are held. At close, a directory of that scope that stands as a symlink, or as a directory that no longer qualifies, refuses, naming it. The close finds a symlink without Git, before it asks Git anything. It finds a directory that no longer qualifies by its region's answers (amended for Q60, D8). Removing a directory leaves no start for discovery there. Its independent records still apply. Only a directory whose removal affects scope alone can proceed to a second span in the sweep (Q145).

**Why each region's own answers.** The superproject's listings name nothing beneath an initialized submodule (measured item 24), so its answers would walk every submodule's build tree. Refusals 1, 2, 4 and 10 make every region's entry one Git opens, with its worktree there, so a region's answers describe what Git does in it.

**Why no symlink is followed.** Each case is already settled:

- a symlink naming a walked directory adds nothing;
- one naming the unwalked checkout refuses (refusal 6);
- one naming a directory outside the checkout is item 5.

So the scope cannot depend on the walk's order (Q28), and discovery's way up from a symlink's target meets only walked directories (measured item 21).

**The ignored listing** is asked without `--no-empty-directory` (measured item 22).

**The bound.** Walk membership alone costs no record. CC9 still charges any independent direction record at that path (Q145). The walk enters each directory once, opens nothing that can block, and grows linearly with the tree.

**Refused:**

- **(a) Follow symlinks into the class (S28, S34).** It needs rules for layouts no commission lists.
- **(b) Walk ignored trees.** It costs a walk of every build tree at every arm and close, and refuses the repositories builds make there.
- **(c) The superproject's answers everywhere.** That parks builds in the many-submodules layout.

**Costs, named in the guide.** Each of these parks the run:

- a commission that ignores a directory of the scope, or replaces one by a symlink;
- a directory Git names ignored at close because only ignored entries remain in it, as after `git clean -d`;
- a repository a tool makes in a directory that only the operator's global excludes ignore, since the walk enters such a directory; listing it in the repository's own `.gitignore` removes the cost.

### D5 — Configuration from every scope under the engine's environment, present or absent

**What is recorded.**

- every configuration file Git reports reading for a repository with a region, under the engine's environment;
- every configuration file Git reads for a repository only once it activates or creates one, a held module's own and a template's, as stated below (amended for Q110);
- every file an include key names, whatever its condition answers, found by Git's own listing of each recorded file's keys, recursively, present or absent;
- every directory a `core.hooksPath` value in such a file names, whatever its include's condition, as stated below (Q61);
- the global locations git-config(1) documents for that environment, present or absent;
- the location `GIT_CONFIG_SYSTEM` names, present or absent, whatever `GIT_CONFIG_NOSYSTEM` holds;
- the installation's own system file where Git reports reading it.

**The engine's environment** is the Git the engine runs and its process environment: the location variables, the command scope, and every variable not named `GIT_`. Of the other `GIT_` variables, six refuse the arm, as stated below (Q63), and the rest name no direction (D15).

**Empty and unset values (amended for Q48)** name what Git names (Measured, items 38 and 44):

- an empty `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM` names no location for its scope;
- an empty `XDG_CONFIG_HOME` is unset;
- an empty `HOME` gives `/.config/git/config` and `/.gitconfig`;
- an unset `HOME` gives no `$HOME` location. With neither `XDG_CONFIG_HOME` nor `GIT_CONFIG_GLOBAL` set, the global scope then has none, and an arm records none and parks on nothing.

`5c739554f3` ruled the unset `HOME` so, and the cut to `0e71e4148c` dropped the ruling. It is restored.

**Template directories (amended for Q58).** Git copies a template directory into the git directory of every repository it creates, its `config` and hooks included. A seat that writes a configured one directs the next repository the operator's Git creates in scope. Q56's remedy, `git submodule update --init`, is such a creation (measured item 49).

- **What is recorded.** The arm records every directory named by an `init.templateDir` of the shared configuration. That is the system, global and command scopes, and every file they include, whatever its condition. Each such directory is walked whole, present or absent, wherever it lies, under a budget of its own, with its route from the absolute or `~/` path the value spells: every component and its resolution (amended for Q104). The walk records the directory's content where it lies: each directory, regular file and special file by the identity of its type, taking no name as data, and each symlink by its link alone, never followed (amended for Q114).
- **What names nothing.**
  - a bare shared key (Q146, item 92). Git used its installation default, excluded under item 4, in the isolated case. The setting file stays recorded. Every other explicit path still receives the usual checks.
  - an explicit empty value, under which Git copies nothing (Q76).
  - a repository's own `init.templateDir`, which Git did not read when it created a repository (measured item 49).
- **Refused at arm (refusal 8).** An explicit nonempty value in any form but absolute or under `~/` with `HOME` set refuses (Q76, Q146). Git resolves a relative one against each new repository's own directory, so it names no one directory (measured item 49).
- **Its content (amended for Q114).** Git copies a template's content into the new git directory as written: a directory and a regular file as they are, and a symlink by its link, resolved from the copy. It copies nothing whose name begins with `.`, and ignores a special file (measured items 79 to 83). So an entry takes a git directory's meaning only in each copy, from where the copy stands. The general rules hold a directory, a regular file and a special file there, the template's own `config` and `config.worktree` among them, which the configuration question lists (Q110). They cannot hold an entry that names the next step from each copy, and these refuse the arm (refusal 8), naming the entry:
  - a symlink, at any depth beneath the directory the route resolves to. A relative one resolves from each new git directory: a `hooks` link to `../../../hk` made the operator's `git submodule update --init` run a hook a seat wrote in the superproject's worktree (item 79). An absolute one takes, in each copy, a git directory's meaning the template's walk gives it nowhere: an `objects` link names a store with alternates of its own, a `modules` link repositories in scope, and a `config` link configuration that `git init` writes through (item 79);
  - at its root, a `commondir`, which names each new repository's common directory. An absolute one naming a repository a seat made in an ignored directory directed the repository `git init` made, and the module the operator's `git submodule update --init` left behind. A relative one names another directory from each new repository (item 80);
  - at its root, `objects/info/alternates`, which names each new repository's object directories (item 81);
  - at its root, an entry named `modules` or `worktrees`, whatever its type, which gives each new repository module git directories or administration directories of its own. A template's `modules/lib` became the module git directory `git submodule update --init` used, and its `core.fsmonitor` ran (item 82).

  A `gitdir` at the root names nothing: Git read none at a git directory's root in any command item 83 traced. A symlink on the template directory's route stays a route component (Q104), so a linked template directory, `tl`'s or a dotfile manager's, arms.
- **Refused (amended for Q114):**
  - **(i) Record each entry by the general rules, an absolute target as a route, and refuse only a relative one.** The visit offered it. The template's walk gives no entry a git directory's meaning, and each copy has one. Holding an absolute entry would need the template walked as a git directory besides: its `objects` link as a store with alternates of its own, `modules` and `worktrees` as repositories in scope with their own configuration listed, and its `config` link as configuration. That is a second walk for a shape no commission names, which ruling 2 declines.
  - **(ii) Refuse only a relative symlink.** An absolute `objects`, `modules` or `config` link takes a git directory's meaning in each copy too, for (i)'s reason.
  - **(iii) Refuse a symlink only where Git copies it.** Git copies no entry whose name begins with `.` (item 83). Modelling Git's copy rule would be one more rule, and taking the kind costs only a dot-named symlink in a template, which the guide names.
  - **(iv) Name the entries outside the class.** (f)'s reason holds: the engine's configuration names the template, and a boxed seat writes one inside the worktree, or writes where a relative entry leads, as item 79's did.
- **The installation's own templates,** which no configuration names, stay item 4.
- **The arm finds the key** by the same listing of keys that finds the includes, so no second parser exists.
- **Why five keys are the whole list.** Of the 979 variables Git 2.53.0 documents, these five name a path Git takes direction from: `core.worktree`, `core.hooksPath`, `include.path`, `includeIf.<condition>.path` and `init.templateDir`. Every other path-valued variable names data, a program, a file Git writes, or trust (Measured, by reading).

**Hooks directories (amended for Q61).** Git takes a `core.hooksPath` from a file an include names once the include's condition holds, and an `onbranch:` condition follows HEAD, which a seat writes as data. Measured, a hooks path in such a file was no part of Git's answer at arm, and Git took it once HEAD met the condition (item 51). Git's answer alone would leave it unrecorded.

- **What is recorded.** The arm records the directory every `core.hooksPath` value names, in every configuration file it records, a held module's and a template's own among them (amended for Q110), whatever the condition of the include that names the file. Each is walked whole, present or absent, wherever it lies, under the budget D8 gives a hooks directory, with its route from the path Git spells: every component and its resolution (amended for Q104). Each repository's default `hooks` is recorded with its common directory, as before. Its route is `<common directory>/hooks`, which Git takes in a linked worktree too (amended for Q111; measured item 78), so a symlinked `hooks` continues the route through its link (measured item 69).
- **How the arm finds them.** By the same listing of each recorded file's keys that finds the includes, so no second parser exists (D6). Git's own answer about the hooks directory stays a destination refusal 9 checks.
- **How a value resolves.** An absolute value names itself, and one under `~/` names a path under `HOME`. A relative one names the path it gives beneath the toplevel of each repository with a region that reads the file, as Git resolves it (measured items 5 and 25). Its route starts at that toplevel's canonical path joined with the value (Q104). A relative value that a repository with no region reads refuses instead (amended for Q110, below).
- **Refused at arm (refusal 8).** A value in any other form: an empty one, under which Git looks for each hook at the filesystem's root (measured item 50), and `~user/` or `%(prefix)/`, as in an include path. So is a relative value that a repository with no region reads (amended for Q110, below).

**Configuration Git reads only once it activates or creates a repository (amended for Q110).** Two kinds of configuration are read for a repository that has no region at arm:

- **A held module's own.** Git reads a held module git directory's `config`, and its `config.worktree` where that `config` sets `extensions.worktreeConfig`, which refuses the arm (Q116, below), once it activates the module, as the operator's `git submodule update --init` does. That command is Q56's remedy. Measured, it ran a hook in the absolute hooks directory a deinit'ed module's `config` named, and the `core.fsmonitor` of the worktree file it included, and the superproject's next `git status` ran that fsmonitor again (item 75).
- **A template's own.** Git copies a template directory's `config` and `config.worktree` into every repository it creates, as that repository's own, and reads the second where the first sets `extensions.worktreeConfig`. Measured, an absolute include in a template's `config` directed the module `git submodule update --init` made (item 77).

Both are configuration of the class:

- **What is recorded.** The arm lists each such file that is a regular file by the configuration question, as it lists every recorded configuration file (D6). It lists a `config.worktree` whether or not `extensions.worktreeConfig` is set, which records more than Git may read and models no extension rule. A repository Git creates may enable the extension itself, as `git clone --sparse` does, and then reads the `config.worktree` a template gave it (measured item 86; design DD23). It records what the keys name by the general rules: an include of a held module's file from its git directory, where Git opens it (item 75), recursively and whatever its condition; and an absolute or `~/` include or `core.hooksPath` as written.

**Multiple readers** (Q126). Each file and base pair inherits all readers along every include edge, including an inactive one. The pair is listed once. A newly learned reader also reaches already visited descendants until no reader set grows. Only the shared reader gives `init.templateDir` its meaning. Any reader without a region rules out a relative hooks path. Template-own restrictions follow the place of the file itself. A single last reader would make acceptance depend on discovery order.
- **Refused at arm (refusal 8).** A value whose base is a repository Git places only when it creates or activates it names no one path, as a relative `init.templateDir` names none:
  - a relative `core.hooksPath` that a repository with no region reads: one in the shared configuration, which every repository Git creates or activates reads, or in a held module's or a template's configuration, or in a file one of them includes. Git resolves it beneath that repository's worktree, and data chooses the worktree. The index and `.gitmodules`, which a seat writes, place a held module's: after a seat's `git mv lib lib2`, the operator's `git submodule update --init` activated the module at `lib2` and ran the hook a seat put there (item 74). The URL `.gitmodules` names fills a new module's: once the operator's Git allowed the file transport, it cloned a repository a seat made and ran the hook it fetched (item 76);
  - a relative include in a template's configuration, which Git reads from each new git directory (item 77);
  - a `core.worktree` in a template's configuration, whatever its value, which Git makes the toplevel of every repository `git init` or `git clone` creates (item 77).
- **What names nothing.** A held module's `core.worktree`, which `git submodule deinit` unsets in its `config` and Git writes anew, for the path data gives, when it activates the module (item 74). Git reads the module's `config.worktree` only where that `config` enables `extensions.worktreeConfig`, as a sparse checkout leaves it, deinit included, and such a module refuses the arm (item 85, amended for Q116). An `init.templateDir` in either kind of file, which Git reads only from the shared scopes (item 49).
- **Refused:**
  - **(i) Record a relative hooks path beneath each held module's gitlink path (Q110).** The visit offered it. Data moves the gitlink before the operator activates the module, so the record would hold a path Git no longer uses (item 74).
  - **(ii) Refuse every held module or template whose configuration names a route.** The general rules hold an include and an absolute hooks directory there, as in every other configuration file, so the refusal would park a layout whose routes the record holds (D2(c)).
  - **(iii) Name a held module's configuration outside the class (Q110).** Its only reason would be that Git reads it after the span, and the operator's next plain Git is what the class holds. The guide's own remedy for Q56 activates it.
  - **(iv) Refuse a shared relative hooks path only where the checkout holds a held module or an uninitialized gitlink.** A seat adds a gitlink and its `.gitmodules` entry as data in any checkout (item 76).
- **For the operator.** If the operator reads the commission's "a shared hooks directory" as a relative `core.hooksPath` in the global configuration, this refusal is where the change differs. A relative one in the operated repository's own configuration, an absolute one anywhere, and a symlinked `.git/hooks` stay supported. It is recorded `proposed` for that reading.

**Per-worktree configuration (amended in design, DD23; Q115 to Q117).** Git reads a repository's `config.worktree`, or a linked worktree's `worktrees/<id>/config.worktree`, only where that repository's own `config` enables `extensions.worktreeConfig`. It takes the extension from that file alone, at format 0 or 1 and as a bare key, and a command-scope value of `false` does not undo it. Set in a file that `config` includes, in the global scope or in the command scope, it makes Git read no such file (measured item 84). Where it is enabled, Git takes `core.worktree` from `config.worktree` ahead of `config`, and `git sparse-checkout` moves the key there itself (item 85).

- **The rule.** Decision 0164 ruling 4 refuses the extension for the operated repository. The arm now refuses it in every repository it records: each nested repository with a region, and each held module git directory too.
  - **Own file first** (Q118). Read each own `config` alone with `--no-includes`. Apply decision 0164's boolean to the last occurrence in that file. An enabled result refuses with `WorktreeConfigEnabled` naming the canonical `config`, including when `config.worktree` does not exist. Item 87 rules out using the last value across files or relying on a worktree row alone.
  - **Git's report.** It also refuses wherever Git's listing for a repository with a region gives an entry the scope `worktree`, naming the file Git read at that scope. That holds the file judgement to what Git itself reads, at every arm, on the operator's own layout.
  - **Placement** (Q119). Every operated arm makes both judgements in step 2, after resolving its pin. Between the own file and scoped report keep the operated repository's conservative check of the common file with `--includes`. An enabled result there also refuses naming `config`. It can add a refusal and can never clear one. Reuse the own listing and scoped report in the later observation. No conditional read-only snapshot supplies this obligation. Step 4 judges each other repository by its own file and, for regions, scoped report, in canonical path order.
- **What it makes true.** In every layout that arms, no repository the arm records reads per-worktree configuration. So Git takes `core.worktree` from a repository's own `config` alone (item 48), and a held module's `core.worktree` names nothing (Q116). A seat that enables the extension during a span changes a recorded `config`, which the close refuses.
- **A template is no repository.** Its `config.worktree` stays listed whether or not its `config` sets the extension, since a repository Git creates may enable the extension itself, as `git clone --sparse` does (item 86). A template whose `config` enables it refuses nothing on that account: the routes its `config.worktree` names are recorded, or refused by refusal 8, as its `config`'s are (Q110).
- **Refused:**
  - **(i) Record a `core.worktree` route from whichever of `config` and `config.worktree` Git reads (Q115).** The visit offered it. It models which file Git reads, which value wins, and when, and a held module's value would become a route against item 74's reason. Ruling 2 declines a model for a layout no commission names.
  - **(ii) Refuse only a `config.worktree` that sets `core.worktree`.** Git reads that file's includes and hooks path too, so the general rules would need its role besides.
  - **(iii) Judge every recorded configuration file.** That refuses an extension Git ignores, in an included file, the global scope or the command scope (item 84).
  - **(iv) Name the first update's rewrite as a park cost, with an update before the run as its remedy (Q117).** The layout refuses at arm instead, and an update leaves the extension set.
- **Cost.** A submodule, nested repository or held module with a sparse checkout, as `git sparse-checkout` and `scalar clone` leave one (Measured, by reading), parks every run until it is undone. The guide's remedy, measured (item 85): in its worktree, `git sparse-checkout disable`, then `git config --unset extensions.worktreeConfig`. A held module is initialized first, with `git submodule update --init <path>`, or its git directory removed. After that, `git submodule update` preserves the module’s `config` bytes in both histories (Q132). The operated repository has the same refusal and remedy.

**The `:(optional)` prefix (amended for Q61).** git-config(1) documents it for every variable that takes a pathname: so prefixed, the variable counts as unset while the path after it is absent (By reading). Git 2.53.0 reads it as a condition on that path's existence on two of the five route keys, and as documented on one of them (measured item 50):

- **`core.hooksPath`.** While the path is absent, Git takes the default hooks directory, setting aside any value an earlier scope gave.
- **`init.templateDir`.** While the path is absent, Git reads the value whole as a path relative to where it creates the repository. Measured, a superproject's `git submodule update --init` copied a hook and a `config` from such a path in the worktree, where a seat can plant them, and ran both.
- **Refused at arm (refusal 8).** A `core.hooksPath` value, or an `init.templateDir` of the shared configuration, that carries the prefix refuses. It names the file that sets it, or the command scope's variable that carries it. The arm reads the raw value from the same listing (D6). A repository's own `init.templateDir` still names nothing, whatever it carries.
- **Read literally.** An include key and `core.worktree` read the prefix as part of a literal path. For `include.path = :(optional)inc.cfg`, Git included `.git/:(optional)inc.cfg`, though git-config(1) calls that value a pathname. So the general rules hold them as written, and such an include path is relative.
- **A program's path** keeps item 1's reason whatever its prefix. Measured, `core.fsmonitor = :(optional)tools/fsmon` ran `tools/fsmon` once it existed, and that program is the work product's, prefix or not.

**Variables that name direction (amended for Q63).** Six of Git's variables name where it takes a repository's direction besides configuration: `GIT_DIR`, `GIT_WORK_TREE`, `GIT_COMMON_DIR`, `GIT_OBJECT_DIRECTORY`, `GIT_ALTERNATE_OBJECT_DIRECTORIES` and `GIT_TEMPLATE_DIR`.

- **What they do.** The first five replace discovery's answer for every repository the operator's Git runs in, its configuration included (measured item 53). `GIT_TEMPLATE_DIR` names the template Git copies into every repository it creates, ahead of any `init.templateDir`, and no listing Git gives shows it (measured item 52). A seat that writes such a template in the worktree directs the next repository the operator's Git creates, Q56's remedy among them.
- **The rule.** An engine environment that sets any of the six, to any value, refuses the arm with refusal 7, naming the variable and its value, before any Git question. It is judged on the process environment Brokkr runs under, before the arm reduces it to the variables its questions keep (amended for Q72; design DD8). The engine's own Git already drops them at `d089a694b3` (Measured, by reading), so the refusal holds the operator's next plain Git, which takes them.
- **Not among them.** `GIT_INDEX_FILE` names data, and `GIT_EXEC_PATH` the installation (item 4). Git sets `GIT_EXEC_PATH` for what it starts, and `GIT_INDEX_FILE` for a commit's hooks (item 53), so Brokkr run from a hook still arms, unless Git set `GIT_DIR` there. Git does so in a linked worktree, for a `!` alias's command and for a hook (measured item 61). So Brokkr started from either there refuses by refusal 7, a cost the guide names with its remedy: start Brokkr directly, or unset `GIT_DIR` in that alias or hook (amended for Q73).
- **Refused:**
  - **(i) Record `GIT_TEMPLATE_DIR`'s directory as a template directory.** It would hold that one variable. The other five replace the discovery the class records, so no record holds them. One refusal holds all six, and its remedy for a template, an `init.templateDir`, is recorded.
  - **(ii) Leave them to item 4.** D5(f)'s reason holds: each names a directory, and a boxed seat writes one inside the worktree.
  - **(iii) Refuse only a relative or a non-empty value.** That reads each variable as Git does: an empty `GIT_TEMPLATE_DIR`, for one, sets aside `init.templateDir` (item 52). Ruling 2 declines that model for an environment no commission lists.

**Refused at arm:**

- a location variable that is relative, or holds a `.` or `..` component (refusal 7): Git reads such a value from different directories, or reads another file than `git var` reports (measured item 38). So does one holding a newline, which `git var` prints as a line break, so its answer could not be told from two locations (measured item 64, amended for Q89). A `~` is no such form: Git expands none in a location variable (measured item 38). So an absolute value holding one names its own path, which Git read (item 71), and a leading one is relative already (amended for Q106);
- a variable that names direction besides configuration, whatever its value (refusal 7, Q63);
- an include path in any form but absolute, relative, or under `~/` with `HOME` set (refusal 8). A relative one resolves against the directory of the path Git opened the including file by, a symlink's own directory (D8, amended for Q65).

**Why wherever it lies.** The container boundary builds no mount namespace (decision 0142). A seat there shares the container user's files, so a `core.fsmonitor` it wrote into that user's global configuration would direct the next plain Git.

**Why Git's listing finds the keys.** Where Git can answer, Brokkr asks rather than models Git (D6), so no second parser of Git's configuration syntax exists. Git lists an inactive conditional include with its origin (measured item 43).

**Refused:**

- **(a) Record only what a namespace-boxed seat can write.** Wrong for the container boundary.
- **(b) Read `GIT_CONFIG_NOSYSTEM` as Git does.** That is a port of Git's boolean and integer parser. Recording where Git skips only records more.
- **(c) Require Git 2.42.** It would refuse every run on Debian 12's 2.39.
- **(d) Refuse every configured `init.templateDir` (Q58).** Operators who follow pre-commit's `init-templatedir` or git-secrets' installation set one globally. Every run on such a host would park, though recording the directory holds it.
- **(e) Refuse a template directory inside the checkout, and leave one outside to item 5 (Q58).** A container-boundary seat writes the container user's files, as the reason for recording configuration wherever it lies says.
- **(f) Leave a configured template directory to item 4 (Q58).** Unlike the installation's own, it is a directory the engine's environment names, and a boxed seat writes one inside the worktree.
- **(g) Record the path the prefix guards, present or absent, beside the default hooks directory (Q61).** The clarify visit offered it. For `core.hooksPath` it would hold. For `init.templateDir` it would not: while the path is absent, Git reads the value whole as a relative path, which names no one directory, as a relative value does. So the prefix would need a rule for each key's condition, modelling behaviour git-config(1) documents otherwise, which ruling 2 declines. The refusal parks only an operator who writes the prefix on either key.
- **(h) Take the hooks directory from Git's answer alone, as before Q61.** Git answers for the conditions that hold at arm, so it misses a hooks path an inactive include names (item 51), and one the prefix guards.

**Cost.** The operator's own edit of a recorded configuration file, or of a configured template directory, during a span refuses. An environment holding a relative or dotted location, or one with a newline, refuses every arm until it is made absolute and plain. So does a relative `init.templateDir`, until it is spelled absolute or under `~/`. So does a `core.hooksPath`, or an `init.templateDir`, that carries the `:(optional)` prefix, until it is spelled without it, and so does an empty `core.hooksPath` (Q61). An edit during a span of a hooks directory a conditional include names refuses, as an edit of any hooks directory does. An engine environment that sets one of the six variables naming direction refuses every arm until it is unset, and a template directory is then named by `init.templateDir` (Q63). A relative `core.hooksPath` in the system, global or command scope refuses every arm until it is set in the operated repository's own configuration or spelled absolute (Q110). So does a held module's own relative one, until the operator initializes the module before the run, or removes the key or the module's git directory, and so does a template's relative include or `core.worktree`. A held module's configuration that Git cannot list refuses with refusal 10, and an edit during a span of a file a held module's or a template's configuration names refuses. A configured template directory that holds a symlink, or a `commondir`, `objects/info/alternates`, `modules` or `worktrees` entry at its root, refuses every arm until the entry is gone: a symlink replaced by a copy of what it names, or the template directory itself linked, and the other entries removed (Q114).

### D6 — Git's questions: the arm holds Git to its record, every question has a deadline and a typed outcome, and any failure refuses

**The arm's route questions.** The arm asks Git, for every repository with a region:

- its git, common and worktree directories;
- its hooks directory;
- its configuration files, with their origins and keys;
- its alternates.

It asks from the directory holding the repository's entry, with `GIT_CEILING_DIRECTORIES` naming that directory's parent. It asks under the engine's environment and with the ownership trust of the span's boundary. The program-running keys of decision 0164 ruling 4 are pinned off, except `core.hooksPath`, which is a question asked. It uses only commands that run no hook. Every destination Git reports must be recorded, or the arm refuses (refusal 9), so every run measures Brokkr's resolver against Git on the operator's own layout. It asks a held repository none of these questions. A held module git directory's own configuration files are listed by the configuration question, as every recorded configuration file is (amended for Q110). It asks `git var GIT_CONFIG_GLOBAL` once, where `git version` reports 2.42 or later, and otherwise its evidence says the question went unasked. Its exit 1 with nothing on standard output is Git's answer that the global scope has no location (Q48).

**The configuration question (amended for Q61 and Q64).** For each configuration file it records that is a regular file, the arm asks Git for that file's keys alone, with their raw values, as `git config --file <file> --list` gives them. It takes the command scope's keys from the repository's listing, by their origin `command line:`. A listing of the repository's configuration would omit the keys of a file whose include's condition does not hold at arm (measured item 51). The listing resolves no value, so the arm sees each value as written, the `:(optional)` prefix included (measured item 50), and resolves it by D5's forms. A held module's or a template's own configuration file is listed from the operated repository's entry directory, as the operated repository's own files are. The listing reads no include, and needs no repository of the file's own (measured item 75, amended for Q110).

**The scopes Git lists (amended in design, DD23; Q115).** The repository's listing gives each entry its scope. The arm reads each as one of the five Git prints, `system`, `global`, `local`, `worktree` and `command` (measured item 84), and any other is an answer it cannot read (refusal 10). An entry of the scope `worktree` refuses with decision 0164's `WorktreeConfigEnabled` (D5).

**Which variable carries a command-scope key (amended for Q91).** Git lists the pairs first, in order, then `GIT_CONFIG_PARAMETERS`'s entries, then the arm's own pins. It lists a key with its section and name lower-cased and its subsection as written (measured items 57 and 66). So the first `GIT_CONFIG_COUNT` entries of origin `command line:` are the pairs, each checked against its `GIT_CONFIG_KEY_<n>` in that form. A pair whose key does not match is an answer the arm cannot read. The entries after them are `GIT_CONFIG_PARAMETERS`'s, since the pins hold no route key. Refusal 8 names the variable found so.

**Which files it lists (amended for Q64).** Only a regular file has keys. The question is asked of each recorded configuration file that is a regular file at arm, by its canonical path, so Git reads no symlink the record does not hold. Every other recorded location names no keys, and the arm asks nothing of it. Git's own reading of each is why (measured item 54):

- **absent,** by its own path or behind a dangling symlink: Git skips it;
- **a directory, a socket or a FIFO:** Git fails or blocks wherever it reads one. So where Git reads one at arm, the arm's route questions refuse with refusal 10, and an inactive include of one arms;
- **a character device,** such as `GIT_CONFIG_GLOBAL=/dev/null` or `GIT_CONFIG_SYSTEM=/dev/null`: Git reads its bytes, and `/dev/null` reads as empty;
- **unreadable (amended for Q69):** a location whose `lstat` or `open` fails with `EACCES`, as a mode-000 `~/.gitconfig` or a `config` beneath a directory without search permission. Git skips it as a global location, and fails on it as an include that applies, which the route questions meet as refusal 10 (measured items 54 and 60). It is recorded as unreadable at its canonical form, and the arm asks nothing of it. That form is the file's own path for a mode-000 file, and the directory without search permission for a file beneath one (D8, amended for Q107). Any other kind there at the close refuses, so a location a seat makes readable is a change. A location whose `lstat` or `open` fails with any other error refuses, typed. Only configuration locations are recorded so: an unreadable file inside a git directory still refuses the arm, since an executable hook may be unreadable.

Each is recorded by its type, so a seat that puts anything else there is refused at close. Q61's wording, read literally, listed an absent file too, which Git answers with exit 128, so refusal 10 would have refused nearly every arm.

**The destinations (amended for Q50).** Refusal 9's destinations are exactly these answers:

- the answers about a repository's own direction: its git, common and worktree directories, its hooks directory, the configuration files it reports reading, and its alternates;
- the global locations `git var` names.

`git worktree list` is asked once per complete arm, only of the operated repository and only for refusal 5 (Q100, Q136). The worktrees it names are no destinations. An entry that is itself a git or common directory names no worktree (D11, amended for Q54). One inside the checkout refuses with refusal 5. One outside is item 5's, as an operated linked worktree's main worktree and its siblings are. Each linked worktree's administration directory is recorded with the walked common directory.

**Observe, then decide (amended for Q52).** The arm records the manifest, and parses Git's answers at the edge into a typed report (decision 0071 ruling 3). Then one function with no I/O decides refusal 9 from the record's destinations and that report (ruling 10). A committed test reaches refusal 9 by calling it with a report naming a destination the record lacks, so no seam is threaded through the resolver or the engine.

**The two data questions** are asked of each repository with a region, through the engine's pinned invocation, under its scrubbed environment and every pin of decision 0164 ruling 4, never as the route questions are asked (amended for Q86):

- its index's gitlinks and tracked paths;
- its ignored paths.

They are asked at arm. At close they are asked only once every recorded route has compared clean and no directory of the walk's scope stands as a symlink, which are D8's steps 1 to 4 (amended for Q60). Before either data question, inspection must find a regular index or absence. An observed nonregular index yields `NonRegularIndex` at its canonical path, refusal 10 at arm. Neither question launches and no process outcome is invented. An actual inspection error remains typed I/O (Q125). CC10 distinguishes the two observations. Before launch `arm_refused` carries the precondition. After the seat ran, `non_regular_index` carries the same canonical path on the close defect, which settles the effect indeterminate and parks it (Q149).

**The deadline.**

- **The value:** 120 seconds for every Git process at arm and at close, a constant. The box's build runs each decision 0164 file check through the same launch and under the same deadline (D9, amended for Q80). A test that needs a shorter one passes it through a closure seam, and one test pins it.
- **At the deadline:** the question's process group is killed and reaped. In the engine it is registered with the attempt tracker, as the harness probe is.
- **The bound:** one observation waits out at most one deadline. Measured questions take well under a second (measured items 19 and 28).

**Typed outcomes.** Every question ends in one outcome of a closed enum:

- answered;
- failed, with its exit code or the signal that ended it, and Git's first diagnostic line as display text;
- deadline reached;
- not started;
- unsettled: its tree could not be proven gone once it ended (amended for Q87).

A question answers by its exit status: zero, and for `git var` alone, 1 with nothing on standard output (Q48). Brokkr decides by the outcome, never by Git's text. Every outcome but answered refuses (refusal 10).

**Each answer is read whole (amended for Q88 to Q90).**

- **Framing,** as measured (items 64 and 65):
  - each `git rev-parse` directory answer is asked by a process of its own, and read as its standard output less one final newline, so a newline in a path is kept (decision 0164 ruling 3);
  - the configuration listings, `git worktree list --porcelain` and the two `ls-files` questions use `-z`;
  - configuration records use item 64’s exact prefixes. After any scope and origin fields split the NUL-terminated entry at its first LF only. A bare key enables the extension. An explicit empty value disables it. Preserve subsequent LFs in a value. Incomplete prefixes and unterminated entries refuse (Q123).
  - `git count-objects -v` and `git version` take no `-z`. An alternate is read from its line and decoded from Git's C quoting, and the version from its one line;
  - `git var` prints one location a line, which refusal 7 keeps unambiguous by refusing a location variable holding a newline (D5).
- **Whole.** A read error, an incomplete last record, or an answer over 64 MiB refuses with refusal 10, and none is read as a shorter answer. The analyze visit measured this repository's index question at 574,541 bytes for 5,329 entries, about 108 bytes an entry, so 100,000 paths take about 11 MiB.
- **Readable.** An answer that exits 0 but does not parse into the arm's typed report refuses with refusal 10: an unknown origin, an unparsable version, an incomplete record, or a line of no known form. The arm never acts on an answer it cannot read.

**Why every failure refuses.** S43 tolerated each failure on the reasoning that Git, failing there, takes no direction there. That reasoning had to be made failure by failure. Git stops at a gitfile it cannot read (measured item 33), but passes an empty `.git` directory, a dangling `.git` symlink or a FIFO and takes the enclosing repository's direction (measured item 42), and S48 then needed regions that answer for nothing. Refusing needs no such reading, and costs only layouts Git cannot use, which no commission lists.

**Why the boundary's trust.** Under the container boundary the pinned invocation names the worktree in `safe.directory`. Asking without it would fail on every container checkout with another owner, and refusal 10 would then park every such run. The operator's own Git refuses that owner and takes no direction there, so recording more is safe.

**Refused:**

- **(a) Tolerate failures (S43).**
- **(b) Ask Git about routes at close.** It would read files the seat wrote, and a FIFO could stall it.
- **(c) No deadline.** A FIFO `.gitignore` or index is data that no comparison covers (measured item 11).

**Cost.** A seat that puts a FIFO in data parks its run once the deadline passes. A Git older than 2.42 loses the global cross-check.

### D7 — Data by name, a symlink included, and ordinary work

**Data.** The walk skips as data exactly the names `git-direction-close-check` lists: objects, refs, logs, index, pseudorefs, in-progress state, `rr-cache/`, `shallow`, `sharedindex.*`, the built-in FSMonitor's state, `gc.pid`, `gc.log`, `info/refs`, LFS objects and `*.lock`.

- **A symlinked data name** is recorded by its link alone, and a directory target also by its identity. Its target is not walked. That closes round 19's adversarial finding 2 and correctness finding 1 without walking a git-new-workdir or `repo` object store.
- **A non-data symlink in a git directory** is recorded by its link. Its target is walked with the scope its name has in place.
- **First LFS add** (Q143). CC7 allows creation of a real `lfs/` containing real `objects/` or `tmp/` data directories. This permits the first filtered add in a fresh checkout. Keep recording the parent and inspecting its children. Only those two real data directories qualify there. An extra entry, a new link or a separate route still counts. Skipping the entire subtree would miss `lfs/extra`.
- **Not data:** `objects/info/alternates` and `info/grafts` stay recorded.
- **Alternates behind a symlinked `objects` (amended for Q55).** A symlinked `objects` keeps what `objects` keeps in place.
  - **The record.** Its target's `info/alternates` is recorded, present or absent, with its route through the link. It counts against the budget of the git directory holding the link. The rest of the target stays data.
  - **Why.** Git reads alternates through the link, and `git count-objects -v` reports them (measured item 46). Left unrecorded, they would park every arm of a git-new-workdir or `repo` checkout whose store has alternates, as `--reference` makes it, on refusal 9. And a seat's appended alternate would close clean.
  - **So the object directories in scope** are each git directory's `objects`, wherever a symlink leads, and every directory an alternates file in scope names, recursively.

**Ordinary work.** The close also allows:

- an equal rewrite;
- a changed gitlink object id at an unchanged nested entry;
- a new linked worktree's administration directory whose worktree lies outside the checkout and points back;
- removal of a stale linked administration directory under the arm facts in CC8, as by `git worktree prune` or `git gc`. Allow loss of the real `worktrees/` parent only if every arm-time entry was an eligible removed administration directory, including the empty parent case (Q121, item 88). A live, locked or unrelated entry prevents that allowance. Replacing the parent with a different kind still refuses. The box pins existing administration leaves, so Git may exit 0 with the stale directory and parent still present (item 67). The guide directs the operator to prune outside the box (Q75).

A new administration directory's relative `gitdir`, as Git writes it under relative worktree paths, resolves from the administration directory (D8, amended for Q68).

**Sparse checkout remedy** (Q132). Both updates preserve bytes and executable mode after the remedy. A pre-remedy update restores `core.worktree` and later updates replace the inode. Without that earlier update they leave the inode alone (item 90). D1 compares regular files by digest and executable bit in either case.

**Not ordinary work: the first relative worktree (amended for Q68).** Under `worktree.useRelativePaths` or `--relative-paths`, the first linked worktree Git adds rewrites `.git/config`, raising `core.repositoryformatversion` to 1 and setting `extensions.relativeWorktrees` (measured item 59). The close refuses, naming `.git/config`.
- **Why it is not allowed.** Allowing that one rewrite would judge configuration content, as allowing a seat's submodule initialization would (below).
- **The remedy,** named in the guide: before the run, the operator adds one relative worktree, or runs `git worktree repair --relative-paths` where linked worktrees exist. After that, neither a relative nor an absolute add rewrites `.git/config`, and a seat's add outside the checkout closes clean (item 59).

**Refused: refusing a split index and the built-in FSMonitor.** They are ordinary layouts (measured item 18, and Git's source for the FSMonitor's names), and refusing them would park every span in them.

**Not ordinary work: a seat's initialization of a submodule (amended for Q56).**

- **What it writes.** `git submodule update --init` of a gitlink the operator left uninitialized adds the submodule's `url` and `active` to the superproject's recorded `config`. It also makes a module git directory whose `config` and hooks the seat's process wrote. The operator's next `git status` in the superproject takes direction from that directory (measured item 47).
- **At the close,** the change to `.git/config` refuses, naming it, and the run parks. In the namespace box the command fails, since `git submodule init` cannot write the read-only `config` (Measured, by reading).
- **The remedy.** Before the run, the operator runs `git submodule update --init --recursive` for the submodules a commission needs. Over initialized submodules, `git submodule update`, with `--init` and `--recursive` too, rewrites only the module's `config`, with the bytes it had, and closes clean (measured item 47). That holds where the module's `config` sets `core.worktree`, and where no file Git reads for the module sets it the update leaves that `config` as it was (item 85). A submodule whose sparse checkout moved the key into `config.worktree` refuses at arm instead (D5, Q115), so no seat's first update meets its rewrite with new bytes (amended for Q117).
- **Refused: allow an initialization whose module directory holds only what Git writes.** The close would have to judge seat-written configuration and hooks harmless. That is a rule for one shape (D2), and a judge of content, where every other rule refuses by change.
- **Cost.** A commission or build step that initializes a submodule parks its run. The guide names it with its remedy.

### D8 — Order, canonical forms and budgets

**Order.** After decision 0164’s entry and nearer-repository checks, the close names the first change in fixed steps.

Without Git:

1. Each recorded repository, the operated one first and then by canonical path. For each: its entry, then every route component by canonical path, then every route resolution by canonical path, then its walked content.
2. The configuration the repositories share.
3. The additions found without Git, by canonical path after CC7 and CC8 allowances. A new disallowed parent precedes its child. For an in-tree worktree or a registered module’s first checkout this gives `worktrees` or `modules` when new, the child beside a sibling. An earlier config edit still wins (Q147, item 93).
4. Each directory of the walk's scope that now stands as a symlink (amended for Q60).

Then, after the Git questions:

5. Each directory of the walk's scope that no longer qualifies.
6. The refused shapes the walk finds.
7. The additions the walk finds.

Components come before resolutions, so a refusal names the link a seat moved and not the gitfile it left alone (D1).

**Limits at close** (Q148). Compare existing records in steps 1 and 2 before scanning additions. A budget failure while checking an existing object stops at that object. In step 3 account for additions in canonical order before deciding which addition to report. If the scan runs out of budget, stop at the crossing path with the typed limit. A partial set cannot justify an allowance. Thus the flood alone keeps the existing limit evidence, while an earlier changed config wins over the same flood. Neither runs Git.

**At arm (amended for Q81, Q105 and Q108).** The arm stops at its first refusal, in one order, which the close-check delta states and design DD10 implements:

1. refusal 7, judged on the inherited environment before any file is read and any Git runs, its variables taken by name;
2. refusal 3 at the operated directory, or at an ancestor of it nearer than any `.git` entry, found without Git as the arm looks for that entry (D3, Q105); then decision 0164’s pin checks and D5’s unconditional operated check (Q119). A required question that fails here stops immediately with refusal 10, since no judgement can be made without its answer.
3. 10 and 11, as the remaining observation meets them;
4. 1, 2, 3, 6, 4, 5 and 8, in that order of kinds, and within one kind by canonical path; refusal 8's command-scope variables follow its files and template entries, in the order Git lists them (Q108; amended for Q114); then decision 0164's `extensions.worktreeConfig` in every repository but the operated one, by the canonical path it names (amended for Q115);
5. 9, which needs the whole record.

**Why kind first in step 4 (Q108).** Q81 left two readings: kind first, or canonical path first with the kind breaking ties. Either is deterministic. Kind first is how the arm decides: each kind over the whole record, by one function per kind, as design DD10 does. So a bare shape at `a` beside a `.GIT` at `z` refuses with refusal 2, naming `z/.GIT`.

**A form Git cannot expand (Q108).** Where Git reads an include path or a `core.hooksPath` of `~user/` for a user that does not exist, or of `~/` with `HOME` unset, it fails (measured item 73). For an include, every command in that repository fails, the arm's listing of one file there included. For a `core.hooksPath`, the arm's hooks question fails, as `git status` and `git commit` do. So the arm meets refusal 10 in step 3, naming the repository and the question with Git's line as display text, and never reaches refusal 8 there. Refusal 8 names such a form where Git does not read it, as in an include whose condition does not hold at arm. It names `%(prefix)/`, an existing user's `~user/`, and a refused `init.templateDir` wherever they stand, since Git expands the first two, and reads no template at arm. The guide gives refusal 8's remedy for such a refusal 10.

**Why the scope is split (Q60).** A symlink in a scope directory's place needs no answer from Git, and discovery through it starts at its target (measured item 14). So the close names it before Git runs, as it names every change it can find without Git. A FIFO `.gitignore` the same seat left cannot turn that refusal into the 120-second deadline. Whether a directory still qualifies is Git's answer, so that check comes after the questions. Removal alone gives no scope refusal in either step. Losing a recorded hooks directory still refuses in step 1 (Q145).

**What it simplifies.** S23 ranked a repository's routes by kind, and S41 ordered the shared scopes as Git reads them. Ordering by canonical path within each step fixes the order as well, with fewer rules.

**Canonical forms.** A route resolves as the kernel resolves the path Git spells, never lexically. A refusal names one of these:

- an existing object's resolved path;
- a symlink's canonical parent joined with its name;
- for an absent path, its deepest existing ancestor joined with its first missing component, which is what a seat must create;
- for a path beneath a directory without search permission, that directory: its deepest searchable ancestor joined with its next component, which is what a seat must change (amended for Q107). Measured, `lstat` of a mode-000 directory answered a directory, and `lstat` beneath it failed with `EACCES` (item 72). The route ends there with an unreadable step, and the record there is unreadable. Only a configuration location may be recorded so (D6, Q69). Any other route that meets such a directory refuses, typed.

One function makes them all, and tests compare against it. So macOS's `/private/var` is named as it is.

**The base of a relative value (amended for Q65).** Git spells a relative value in a file that names the next step from a base that the path it read the file by fixes, and the kernel resolves the result (measured item 55):

- an include's base is the directory of the path Git opened the including file by;
- a gitfile's, the directory holding the `.git` entry;
- a `commondir`'s, the git directory;
- an alternates entry's, the object directory that holds `info/alternates`;
- a linked worktree administration directory's `gitdir`, the administration directory (amended for Q68; measured item 59);
- a `core.worktree` value's, the git directory, which Git enters before it applies the value, so a `..` in it leaves the directory the kernel reached (amended for Q84; measured items 62 and 63).

Each base lies on the path Git spelled. Git opens a held module's `config` from its git directory, and a template's from each new git directory, so a relative include in a template's configuration has no one base and refuses (refusal 8, amended for Q110). Git copies a template's content into each new git directory as written, so a relative symlink or `commondir` there has no one base either. D5 refuses every symlink and `commondir` in a template, whatever its form (amended for Q114). Where the file is reached through a symlink, the base is taken where the link stands, never where its target lies. So a git-new-workdir checkout's symlinked `config` includes from the checkout's own git directory, and a dotfile `~/.gitconfig` from `$HOME`. A file Git reads by two such paths is resolved from each. Each pair of a file and its base is resolved once, keyed on the file's canonical path and the base directory as the kernel resolves it, so an include loop ends. A pair keyed on spelled text would grow without end (amended for Q70). Reader propagation never relists a pair (Q126). Each pair’s listing costs one entry. Bounded discovery reserves space until the reader set fixes the owner (Q141). A flood refuses with refusal 11. An inactive loop succeeds in Git (measured item 60). The budget bounds discovery even beyond Git’s active include depth of 10.

**Refused: resolve from the canonical target's place.** It agrees with Git only where the file is no symlink. In the visit's layouts it would record a file Git never reads, and leave unrecorded the one Git reads, which a boxed seat writes in the worktree.

**Budgets.** Each budget is 512 entries and 8 MiB, with 1 MiB per file. There is one for each of these:

- each git directory;
- each hooks or template directory outside every git directory (Q58);
- each repository, for its records outside them;
- the shared configuration scopes together.

A held module’s own files belong to its git directory. A template’s own files stay with its content budget. The shared budget pays for template listings and external includes. The walk’s scope alone costs nothing.

**Converging includes** (Q141). One listing per canonical file and resolved base costs one entry and zero hashed bytes. Use the complete reader set. Shared or template readership gives `SharedConfig` precedence, then the first held `GitDir` by canonical path, then the first reading `Repository` by canonical path. This includes descendants reached before another reader arrived. Apply the same priority to common include records outside separately owned content, charging each file’s bytes once. Keep distinct routes and each owner’s own content. CC9 orders the charges independently of the order of comparison. Charging the first caller could turn the same checkout into a refusal after reordering the queue.

### D9 — The box claims what its mounts deliver: the operated repository's own direction objects (amended in design, DD12)

**What it pins.** Where the box shows the seat a writable host path, it pins the operated repository's own direction objects, as decisions 0164 and 0165 did:

- its `.git` entry: a directory self-bound read-write, a gitfile read-only, and a git or common directory the gitfile names inside the worktree self-bound;
- the read-only leaves `config`, `config.worktree`, `commondir`, `gitdir`, `info/` and `worktrees/*/{commondir,config.worktree,gitdir}`;
- its default hooks directory, `<common directory>/hooks`, by an empty tmpfs, where that is a real directory, as the box already mounts it (amended for Q111);
- their parent chains.

Each bind is made from a handle opened beneath the sealed reach (U8k).

**A stale worktree (amended for Q75).** Pinning `worktrees/*/…` pins a stale worktree's administration directory too. So in the box, `git gc` and `git worktree prune` cannot remove it, and still exit 0 (measured item 67; D7). The pins stay: they are decision 0164's, and they hold the `gitdir` of every sibling.

**What it leaves to the close check:**

- every nested repository: a submodule's module git directory, a nested clone, their gitfiles, `config` and hooks;
- a symlink, since mount(2) follows one;
- an absent path;
- a route directory that is no pinned object's parent;
- configuration-named worktree content, which tools regenerate (D13).

**Why no nested repository (design DD12).** Through round 19 the box also pinned each nested repository's git directory beneath read-only leaves (decision 0165 ruling 2, decision 0166).
- **It broke ordinary work.** `git submodule update` rewrites each initialized module's `config`, and fails, exit 128, where it cannot (measured item 58). So the read-only `config` made that command fail in the box, though `git-direction-measurement` requires it to close clean there.
- **It guarded no reach.** The close records every nested route and refuses any change at both boundaries before any engine read (D12), and the container boundary never had these pins.
- **It cost.** It caused three of round 19's four box findings, and asked Git at every boxed call.

So the box binds no nested repository, and decision 0165 ruling 2 is amended in place (D16).

**Where it mounts.** Only on what exists, with the type it expects, never on or through a symlink, and it creates nothing on the host. Every mount of this class is one of the operated repository's own, opened beneath the sealed reach, so no entry or symlink a seat makes in the tree steers one.

**What it refuses.** Beside decision 0164's refusals, which it keeps at build in every box (below), the box refuses only where U8k does, and where the operated repository's store is a symlink, or names by its alternates an object directory, that no mount shows (D10, amended for Q47 and Q66). It judges none of refusals 1 to 11 at build, and runs no arm walk or repository route queries.
- A shape a call makes during a span is refused at that span's close as a change or an addition, and the next arm refuses it again (D3).
- A later call's box over such a shape gives the seat only direction the seat itself wrote. No plain Git of the operator's or the engine's runs before the close (D12).
- Refusal 5's judgment of the operated repository's main worktree stays the arm's alone, from Git's answers (D11, Q54, Q57). No call moves the main worktree without moving the common directory or changing its `config`. The close compares both, and the box shows that `config` read-only.

**Decision 0164's refusals at build (amended for Q80).** The box keeps them, in a span's box and in any other.

- **One build check before either store** (Q118, Q120). After sealing and before store selection, check the primary `commondir` without Git. For a sealed repository check its git and common directories and read the host common `config` independently, then with includes as in D5. The private mount also uses that host file. A verdict on the staged copy would prove nothing about the file the box supplies. Only the arm judges other repositories.
- **Why no arm's record stands in.** The box is also built where no arm runs, for `brokkr exec` and the doctor's probe (Measured, by reading).
- **Bounded reads.** With a config file the build runs at most two Git processes, each under the 120-second deadline. Stop on either enabled result or unanswered listing. The additional own-file read preserves Q80's check on unreadable or blocking includes while preventing the masking in item 87. The build performs no scoped route census.
- **What design DD12 removed.** Only this class's build-time work: the nested walk, its Git questions, and refusals 1, 2, 3, 5 and 6 judged again.

**Refused:**

- **(a) Pin a symlink with the new mount API.** Bubblewrap's argv cannot express it, and the close holds the re-point.
- **(b) Refuse every route through a symlink the seat could write.** git-new-workdir and `repo` place theirs inside the git directory. Refusal 6 refuses only a worktree symlink into the unwalked checkout, which no ordinary layout has.
- **(c) Keep the nested pins and leave only a module's `config` writable (design DD12).** It keeps a walk and Git questions at every boxed call, and mounts the tree steers. It also keeps the in-box claims round 19 overclaimed, for pins the close does not need.
- **(d) Judge refusals 1, 2, 3, 5 and 6 again at every box build (Q59, superseded by design DD12).** It is a second home for the arm's refusals (decision 0071 ruling 5). It costs a walk, Git questions and a 120-second deadline per boxed call, and guards no reach the close does not hold.

### D10 — git-new-workdir and `repo` under the namespace box

**The framing's question.** The framing asks the spec to state this reading against the commission's "runs must not park" and ruling 2's "support the named ordinary layouts", so the review can judge it.

**The decision.**

- **Unboxed and container seats:** both layouts are supported.
- **The namespace box:** it keeps the refusal it makes at build where a direction leaf is a symlink (U8k), typed and naming the leaf. git-new-workdir's `config` is such a leaf, and so is `repo`'s classic `config`. So are an operated repository's symlinked `info/` and symlinked `worktrees/<name>/commondir`, which the corpus builds beyond the floor, and the corpus expects that refusal of them under the box (amended for Q82).
- **The operated store (amended for Q47).** The box also refuses at build, typed and naming the symlink, where the operated repository's git or common directory holds an `objects` or `refs` that is a symlink naming a store no mount shows, as `repo`'s current form does.
  - **Why.** The seat's own Git uses those directories, and could not reach its store. By reading, the box at `d089a694b3` builds over that form, and every Git command in it fails (Measured, by reading). A typed refusal is ruling 2's form for what the box does not serve.
  - **Its scope.** The operated repository's directories alone. Every other repository in scope is left to the close check (D9, design DD12), whatever its store names.
  - **How it is decided.** By one query over the mounts the box's own plan holds, once the plan is final, and by the one resolver (design DD12).
- **The operated store's alternates (amended for Q66).** The box also refuses at build, typed, where an alternates file of the operated repository's store names, recursively, an existing object directory no mount shows. It names that directory's canonical path.
  - **Why.** It is the same failure: the seat's own Git cannot read the objects it borrows, and `git status` and `git commit` fail (measured item 56).
  - **Its remedy differs.** An alternate is only read, never written, so a declared read-only bind of that directory serves it, with no trust question. So does `git repack -a -d` with `objects/info/alternates` removed, which frees the repository of the mirror (item 56). A private-common box mounts the host's `objects` read-only for the private store's alternates, so the check reaches through it to any further alternate.
  - **Its scope** is the operated store, as above. An absent directory is left to Git, which meets it as it does outside the box.
  - **Refused: build, and let Git fail.** The seat would meet `fatal: bad object HEAD` in a box that built (item 56). A typed refusal at the build, naming the directory, is ruling 2's form.
- **The follow-up.** Boxed support for checkouts that share another repository's store is the operator's to rule. The guide names the refusal and the follow-up.

**Why that reading meets the commission:**

- **No regression.** The `config` refusal predates rounds 17 to 19: the sealed reach held `config` to one regular file when the crates split on 2026-12-01 (`170db98ecf`). The store refusal is new, and names the path where a box built that could not run Git. These layouts broke in rounds 18 and 19 in the close check, which this change repairs for every boundary they ran under before.
- **Refusal by default.** The box's refusal is typed and names the path, which is the form ruling 2 asks of everything it does not support.
- **A trust question, not a class rule.** Supporting them boxed would mount another repository's object store and refs read-write into the box. That is decision 0138's shared-store question, not a rule of this class.

**For the operator.** If the operator reads "support" as boxed support, this decision is where the change falls short. It is recorded as `proposed` for that ruling.

### D11 — Linked worktrees: inside the checkout they refuse, outside they are item 5's

**The decision.**

- **Refused at arm (ruling 1, refusal 5).** A worktree Git names that lies inside the checkout, other than the operated toplevel, refuses the arm, naming it. "Git names" covers two sources: the worktrees `git worktree list` names for the operated repository, its main worktree included where its main entry names one (amended for Q54, below), and the worktree the `gitdir` of each linked-worktree administration directory in scope names. A stale one counts as well.
- **Added by a seat.** A linked worktree a seat adds inside the checkout, in an ignored directory too, refuses at close (Q35). A later call's box builds over it, and mounts nothing of it beyond the operated repository's own leaves (design DD12).
- **Outside the checkout.** A new administration directory whose worktree lies outside the checkout, and points back, is ordinary work. Its worktree, like every sibling's, is item 5's.

**Git's main entry (amended for Q54).** `git worktree list` derives its main entry from the common directory alone: its canonical path less a final `/.git` (measured item 45). Where the common directory is named otherwise, the entry is the common directory itself. That is so in `repo`'s current form, a `--separate-git-dir` clone, a bare repository and an operated submodule. Read literally, refusal 5 refused all four, `repo`'s current form among them, which the class supports unboxed and in containers.

- **No worktree.** An entry that is itself a git or common directory in scope names no worktree. Git run in it by its own path takes no worktree, or the one its `core.worktree` names, and the class walks it as a git directory.
- **The operated main worktree.** Where the operated repository is not a linked worktree, its toplevel is its main worktree, which refusal 5 excepts.
- **A main worktree nothing names.** The operated repository may instead be a linked worktree whose main entry is the common directory itself, not marked `bare`. Then nothing names the main worktree but its own `.git` entry, which may lie in a directory the walk does not enter.
  - Measured in ruling 1's layout with the git directory apart: Git named the common directory and the operated worktree. A hook in the main worktree, inside the operated worktree's ignored `inner/`, ran on `git status` there (item 45).
  - The arm cannot place that worktree, so refusal 5 refuses, naming the common directory, as ruling 2 refuses what the general rules cannot hold.
- **A main worktree `core.worktree` places (amended for Q57).** Where the common directory is named `.git`, Git's main entry is the directory holding it, whatever the common directory's `config` sets. Git run in the main repository, by discovery or by its own path, takes instead the worktree that `config`'s `core.worktree` names, wherever that lies.
  - **Measured** in ruling 1's layout with the main worktree placed that way. Git named `srv/x` and `feature`. A hook in `feature/inner/.githooks`, inside the operated worktree's ignored `inner/`, ran on `git status` in `srv/x` (item 48).
  - **The refusal.** Where the operated repository is a linked worktree whose common directory's own `config` sets `core.worktree`, refusal 5 refuses, naming that `config`, whatever the value names.
  - **How the arm finds it.** The arm's configuration question lists the key with that file as its origin. Git takes `core.worktree` from that file alone (item 48) wherever `extensions.worktreeConfig` is not enabled, and decision 0164 refuses the operated repository where it is (item 84, amended for Q115). So no other file is read for it.
  - **A repository that is not a linked worktree.** Where the operated repository's own `core.worktree` moves its toplevel, `GitPins::resolve` already refuses, since Git's toplevel differs from the directory holding the entry (Measured, by reading).
- **Judged at arm.** The main worktree is judged at arm alone. A seat moves it only by moving the common directory or by changing its `config`, and the close refuses either as a change (Q57).
- **Only for the operated repository (amended for Q100).** `git worktree list` is asked of the operated repository alone. The two checks of a main worktree no entry names, and of `core.worktree` in the common directory's `config`, apply only where the operated repository is a linked worktree. The `gitdir` of every administration directory in scope is read wherever it lies. So a plain nested clone, whose own main worktree Git would name in it, arms. So does a submodule whose module `config` sets `core.worktree`, and a submodule operated from its own worktree, and the corpus tests each.

**Refused:**

- **(a) Enter an operator-kept in-tree worktree as a region (S45).** That means rules for a layout no commission lists: its gitfile's path, its relative hooks directory, and a stale one's absent record.
- **(b) Refuse only the ignored case ruling 1 names.** A worktree in a walked directory would still need S45's rules. One refusal for every in-tree worktree is smaller.
- **(c) Leave a main worktree nothing names to item 5 (Q54).** It is ruling 1's layout with the git directory kept apart, and a boxed seat could plant the hook the operator's `git status` runs there. Ruling 1 spoke of what Git names because that was the layout before it. For the same reach, its refusal is the class's answer.
- **(d) Place the main worktree by `core.worktree` (Q54).** That names a submodule's worktree, and nothing for a `--separate-git-dir` clone. It would be a rule for one more shape, which ruling 2 declines.
  - **Amended for Q57.** Nor does the arm place it where the common directory is named `.git`. There, `git worktree list` ignores `core.worktree` (measured item 48), and judging its target inside or outside the checkout would be that rule again. The arm refuses instead.

**Cost.** An operator who keeps linked worktrees inside the checkout, under `.worktrees/` for instance, parks every run until they are moved out. Brokkr's own lanes never lie there (decision 0138 ruling 2).

**Cost of a main worktree nothing names (Q54).** A linked worktree of a `--separate-git-dir` clone, of `repo`'s current form or of a submodule's repository parks every run. So does a linked worktree whose common directory's `config` sets `core.worktree`, which no ordinary layout sets (Q57).

- **Queued runs.** So does every queued run of a realm whose repository is such a clone, or whose `config` sets `core.worktree`, since decision 0138 ruling 5 makes its tree with `git worktree add` (Measured, by reading).
- **What still arms.** The commission's linked worktrees are an ordinary clone's, which arm, and so are a bare repository's.
- **The remedy.** Move the git directory into the main worktree as its `.git` and run `git worktree repair`, or operate the main worktree. For `core.worktree`, unset it in that `config`, or operate the main worktree.

**For the operator (Q54).** If the operator reads ruling 1 as covering only what Git names, this refusal is where the change goes further. It is recorded as `proposed` for that ruling.

### D12 — No seat process runs at the close, and an unresolved cleanup restores no claim

**The premise.** The class's guarantee at a span's close rests on no process of the seat's attempt running then.

**Why it holds.** The close runs after the attempt's report. That report returns only once the attempt's whole process tree is proven gone, a `setsid` process included (decision 0006's addendum, #403). Under the namespace box a call's processes also end with its PID namespace.

**An end that cannot be proven** parks the run `indeterminate`, and the class claims nothing for that span:

- its close still refuses what it finds;
- the operator's release restores no claim, and the class claims again from the next arm;
- before releasing, the guide tells the operator to end the processes the cleanup names and to check the direction this class records, or to re-provision the worktree.

**Residuals.** The settlement residuals the operator accepted on 2026-09-28 are this class's too. Per-attempt cgroups (#472, decision 0080) close them by construction.

**Refused: a close-time check of the process table.** It would be a second, weaker copy of #403's settlement.

### D13 — A tracked class member is direction first

**The rule.** A change to a class member parks the run, tracked or not, even when the commission asked for it. A seat-written hook would otherwise run on the operator's next plain Git command before anyone reads it (measured item 2).

**In the box.** The box leaves configuration-named worktree content writable, so a tool's equal rewrite completes and closes clean, and a real change is refused at close. The operated repository's own git directory keeps its pins, and a nested repository's change is refused at close (D9).

**While a span is open,** the checkout is the seat's, and the guide tells the operator not to rely on plain Git in a checkout a span holds.

### D14 — The evidence is a census, a sweep, ordinary work and every refusal

- **The census (Linux CI, where `strace` is required).** It traces every path Git touches in every supported corpus layout, between an arm and a close that must be clean. Classes are defined by where a path lies, and the first that fits wins. A route the manifest does not record fails it, and so does a program in no class.
  - **It runs supported layouts only (amended for Q51).** A refused layout arms nothing for it to trace.
  - **Its binding** is a compiling mutation that records a route's resolution and drops the symlinks on it. Under it the census fails in the include layout whose route runs through the tracked symlink `conf`, naming `conf`.
  - **A repository it creates (amended for Q58).** It also runs `git init` outside the checkout. Every path Git reads beneath the template directory it copies is a route, unless that directory is the installation's own. A mutation that drops template directories from the manifest makes the census fail in the corpus's template layout.
  - **A destination a command brings into effect (amended for Q61).** After its last command, it asks Git's route questions again, and each destination they report is a route. The corpus's conditional include holds on the census's own branch, so the hooks directory its file names is measured. A mutation that drops the hooks directories the listing finds makes the census fail there, naming that directory.
- **The sweep (Linux and macOS CI).** It exercises MS4’s paths and scope changes in every supported layout. It uses marker objects except for the two inert data controls. Git's own answers and the markers are its oracle: a change that moved Git's direction or ran a marker must refuse. Amended for Q58, its oracle also creates a repository outside the checkout and runs `git status` there, so a marker a template seeds runs. It fits within 15 minutes per host.
  - **Coverage of the sweep** (Q127, Q133, Q134). Replace each eligible recorded directory including those recorded by presence, both directly and by symlink. The `:(optional)` exclusion is confined to the refused hooks and shared template forms. Sweep the supported literal include as a file. Count the two explicit data controls, worktree `.gitattributes` and Git's `shallow`, separately. A same-named file in template content remains direction.
  - **Where it writes** (Q144). Restrict every mutation to the interior of the disposable fixture, including writes through links. Record exclusions by path and kind before any write. The production record still covers every ancestor.
  - **What it compares** (Q142, Q145). MS4 takes a plain Git baseline at each original start. A file link gives no new start. A new or lost start, a failed required query after mutation or a changed answer counts against a clean close. A missing required baseline fails the measurement. Count a marker or any number of differences once per mutation. Compare a two-span case only after the second close against the first arm. The first removal must affect scope alone. A separate single-span case covers the tracked hooks directory.
- **Ordinary work** (Q129). One boundary-aware table drives all applicable operations over every supported layout through the pins and unboxed `Engine::drive`, plus every buildable layout in the Linux box. Assert exact executed pairs, exit, host result and clean close.
  - **First use** (Q143). All three instruments check the staged LFS pointer and the host object after a real filtered add, both with and without a pre-existing LFS store.
- **Each refusal** has a test for its typed variant and location (D3). For an initial arm refusal, prove through `Engine::drive` that no seat launched. For a rearm refusal after start, prove the affected body did not launch and replay parks (Q130).
  - **Baseline evidence** (Q128). For each changed outcome, record the failure on `d089a694b3`. For a preserved success record the old success. In both cases remove the behaviour with a compiling mutation and record the failing test (0071 ruling 9). Use that mutation alone for an internal assertion unavailable at baseline.
  - **Refusal 9 (amended for Q52)** has no layout, since it refuses a defect of Brokkr's own resolver. It is tested through its deciding function (D6), and binds by mutation, since that function does not exist at `d089a694b3`.
  - **Refusal 10's not started (amended for Q49)** is tested with a Git program that cannot start, which the test supplies as it supplies the engine's environment.
  - **Refusal 8's `:(optional)` forms (amended for Q61)** are tested on `core.hooksPath` in a repository's own `config` and in the command scope, and on `init.templateDir` in the global configuration. On `d089a694b3`, whose manifest resolves no configuration key, the `core.hooksPath` form arms, and a seat's `.myhooks` closes clean while the operator's `git status` runs its hook.
- **Amended for Q63 to Q66:**
  - **refusal 7's direction form** is tested for each of the six variables through the pins, and for `GIT_TEMPLATE_DIR` through `Engine::drive`, where no seat launches. On `d089a694b3` that span arms, and a seat that writes the template's `hooks/post-checkout` closes clean while the operator's `git submodule update --init` runs it;
  - **the configuration question** is tested over a location of each type. Absent, a dangling symlink and an inactive include of a directory, a socket or a FIFO arm, and bind by the mutation that lists every recorded location, under which each refuses. `/dev/null`, as the global location and as the system one, arms. Each test asserts that the arm's record holds a character device at the canonical `/dev/null`, so the mutation that records no character device fails it, and for the global location refusal 9 refuses as well (amended for Q99). A directory, a socket and a FIFO that Git reads refuse with refusal 10;
  - **the base of a relative value** is tested in the visit's two include layouts, and with a symlinked gitfile, `commondir` and alternates file. Each binds by the mutation that resolves from the symlink target's place;
  - **the box's alternates refusal** is tested at the box's build, outside any namespace. The alternates layout's boxed ordinary work declares a read-only bind of its mirror, in the box on Linux CI.
- **Amended for Q68 to Q71 (design DD17):**
  - **the first relative worktree** is tested through the pins and `Engine::drive`. Its close refuses, naming `.git/config`. With the operator's relative worktree made before the run, a seat's add closes clean, its relative `gitdir` resolved from the administration directory, and binds by the mutation that resolves it from elsewhere;
  - **an unreadable location,** a mode-000 `~/.gitconfig` and an unsearchable `~/.config/git`, arms, and the test asserts that the arm's record holds `Unreadable` at each location's canonical form. A seat's removal of either location refuses at close, and so does making it readable. It binds by the mutation that records it as absent: the record assertion fails, and the removal closes clean (amended for Q77);
  - **an include loop** arms while inactive. The test counts the configuration-file questions through the `ask_with` seam, and asserts that `.git/a.cfg` is listed once for the base `.git`. It binds by the mutation that keys pairs on spelled text: the single-owner fixture then needs a new pair each round and meets refusal 11 when the 512 slots are exhausted (Q141), so both assertions fail. The test's timeout guards only against a hang (amended for Q78). Once active, the loop refuses with refusal 10;
  - **`GIT_CONFIG_SYSTEM=/dev/null`** joins the corpus beside `GIT_CONFIG_GLOBAL=/dev/null`.
- **Amended in design (DD8, DD12):**
  - the command scope's order (item 57) is asserted on every CI host;
  - so is the module `config` rewrite (item 58);
  - boxed `git submodule update` closes clean, in the box on Linux CI;
  - a boxed change to a nested repository succeeds, and the close refuses it.
- **Amended for the analyze visit (Q75 to Q103):**
  - **the reported route's baseline** re-points only the symlink on the route, `mods`, in its armable form, where `mods` names a directory outside the checkout. The close refuses, naming `mods`, and on `d089a694b3` it closes clean (measured item 68, Q98). The case that also rewrites `lib/.git` refuses naming it on both codes, so it is no baseline;
  - **a module's `core.worktree` route:** re-pointing only `w` refuses, naming `w`. On `d089a694b3` that close is clean while the operator's `git commit` in `lib` runs a hook the seat placed (measured item 62, Q84);
  - **in the box, on Linux CI,** the re-points of `mods` and `w`, and `x/y` replaced by a symlink in its gitfile and its `commondir` forms, each succeed, and the close refuses, naming the component (Q101);
  - **the in-box ordinary work** enumerates every layout whose box builds and every operation that applies there, and asserts each command's exit, its host postcondition and a clean close (Q102). Beside a stale worktree, the boxed postcondition is the administration directory kept and its leaves unchanged, and the unboxed one is that directory gone (Q75);
  - **the two engine tests whose marker is `lib/M`** run over the armable variants of their layouts, and a positive control shows the marker live: the test's own plain `git status`, with no pin, writes it (Q83);
  - **the box’s decision 0164 checks** run inside and outside spans. Test the independent check before both mount paths, plus a short deadline for each listing through the launch seam (Q80, Q118, Q120).
  - **a refused sequence step** is tested with a Git program that fails the arm's route questions once the first step has run (Q93);
  - **besides:** an empty shared `init.templateDir` arms with no template directory recorded (Q76); refusal 7's newline form (Q89); a command-scope key in another case names its own variable (Q91); `GIT_DIR` beside a primary `commondir` refuses with refusal 7 (Q81); a plain nested clone and a submodule arm under refusal 5's checks (Q100); an answer that exits 0 but does not parse, and one read short, refuse with refusal 10 (Q88, Q90);
  - **an omitted guard:** a guard left out because exact coverage would count it unreachable names, in its comment, the removal-control test of the invariant that makes it so, and that test binds (Q96).
- **Amended for the seventh clarify visit (Q104 to Q108):**
  - **a hooks or template directory's route.** Re-pointing only `.hk` on `core.hooksPath = .hk/hooks`, only `.hk2` on a symlinked `.git/hooks`'s target path, or only `tl` on a global `init.templateDir`, refuses at close, naming that link. Each is tested through the pins and in the box on Linux CI. On `d089a694b3`, which resolves no configuration key, the first and the third close clean while the operator's `git commit` runs the new hook, or `git init` copies the new template; the evidence records what that code does with the second. Under the mutation that records a hooks or template directory by its resolution alone and walks the arm's canonical path again at close, each test fails, and the census fails naming `.hk` and `tl` (Q104);
  - **an operated bare repository,** and a subdirectory of one, refuse with refusal 3 through the pins and `Engine::drive`, where no seat launches. On `d089a694b3` the span arms unchecked and the seat runs. A bare shape between an operated subdirectory and its `.git` ancestor refuses, naming it, and one beyond the `.git` entry arms (Q105);
  - **an absolute `HOME` holding `~`** arms and records the literal home location, and binds by the mutation that refuses any `~` (Q106);
  - **the unreadable locations' records** are asserted exactly: `Unreadable` at `/h/.gitconfig` and at `/h/.config/git`, the canonical form of `/h/.config/git/config` (Q107);
  - **step 4's order** is pinned by a bare shape at `a` beside a `.GIT` at `z`, which refuses with refusal 2, and by two bare shapes, which refuse naming the first by canonical path. Refusal 8's tests use `%(prefix)/` on an include that applies and on a `core.hooksPath`, and a user that does not exist only in an inactive include. That user's form on an include that applies or on a `core.hooksPath`, and `~/` on an include under an unset `HOME`, are refusal 10's tests (Q108).
- **Amended for the eighth clarify visit (Q110 to Q112):**
  - **a held module's own configuration.** In the deinit'ed submodule, the module's `config` includes `../../../tools/x.cfg` and names an absolute hooks directory. The arm records both, and each write independently succeeds and refuses at close naming the written file (Q131), through the pins, `Engine::drive` and the box. On `d089a694b3` that close is clean while the operator's `git submodule update --init` runs the hook and the fsmonitor (measured item 75). It binds by the mutation that lists configuration only for repositories with a region;
  - **a relative hooks path that a repository with no region reads** refuses at arm with refusal 8: a global one beside the deinit'ed submodule, naming the global file; the held module's own, naming its `config`; and a template's, naming the template's `config`. Through `Engine::drive` no seat launches. On `d089a694b3` the global form arms, and the operator's `git submodule update --init` runs the hook a seat placed beneath the gitlink path (item 74). It binds by the mutation that resolves every relative hooks path beneath the toplevels of the regions that read it;
  - **a template's own configuration.** An absolute include there is recorded, and a seat's change to the file refuses at close. On `d089a694b3` that close is clean while the module the operator's `git submodule update --init` makes reads the file (item 77). A relative include and a `core.worktree` there refuse at arm with refusal 8;
  - **the sweep's oracle** runs the operator's `git submodule update --init --recursive` last, and counts only its markers, so a held module's direction and a template's are measured;
  - **a linked worktree's default hooks route** through the tracked `.hk3`: re-pointing only `.hk3` refuses at close, naming it, through the pins and in the box. The evidence records what `d089a694b3` does (Q111);
  - **in the box,** `.hk2` is re-pointed beside `.hk`, `tl` and `.hk3` (Q112).
- **Amended for the ninth clarify visit (Q114):**
  - **a template's content** that names the next step refuses at arm with refusal 8, naming the entry: a relative `hooks` link over a fresh gitlink with no module store (Q122, item 89), a symlinked hook file, an `objects` link to a store over the entry budget, an absolute `commondir` into an ignored directory, alternates, `modules/lib` and `worktrees/x`. Each is tested through the pins, and the first through `Engine::drive`, where no seat launches. On `d089a694b3` that span arms, and the operator's `git submodule update --init` runs the hook a seat wrote where the link leads (measured item 79). The `objects` link refuses with refusal 8 before any budget, since the template's walk follows no symlink. A template of directories and regular files, holding a `HEAD`, an `info/exclude` and a root `gitdir`, arms. It binds by the mutation that decides no template entry, under which each refused layout arms, and by the one that follows a template's symlink, under which the `objects` layout meets refusal 11;
  - **the sweep** creates the names of Git's repository layout in every template directory, as in every git and common directory, and its oracle's `git init` and `git submodule update --init` into a fresh store copy them.
- **Amended in design for the tenth clarify visit (Q115 to Q117, DD23):**
  - **decision 0164's refusal in every repository the arm records.** A submodule after `git sparse-checkout set`, that submodule deinit'ed, and a plain nested clone whose own `config` enables `extensions.worktreeConfig` refuse at arm with `WorktreeConfigEnabled`, naming that `config`, through the pins and `Engine::drive`, where no seat launches. On `d089a694b3` each arms, and the seat runs. They bind by the mutation that judges the operated repository alone, and the deinit'ed form by the one that leaves held modules out. A nested clone whose include alone sets the extension arms, and binds the exact judgement against the mutation that judges every recorded file. Through the closure seam, a `worktree` scope in Git's listing refuses, naming its file, and binds by the mutation that drops the scope check; a scope Git does not print refuses with refusal 10;
  - **the remedy's ordinary work** in both item 90 histories closes clean and asserts the respective inode outcome (Q132);
  - **a template's `config.worktree`:** its absolute include is recorded while the template's `config` sets no extension, and a seat's change to that file refuses at close. It binds by the mutation that lists the file only under the extension. The sweep's oracle makes a `git clone --sparse` beside its `git init`, so the file is measured (item 86);
  - **the behaviour assertions** hold items 84 to 86 on every CI host.
- **The evidence names** what each instrument cannot show, what ran where, and the binding mutation of every new test.

### D15 — What lies outside the class

The seven items above are the whole of what the class leaves out, so a review that finds a route can name its item or show it has none.

- **The configuration that names a route (amended for Q58).** The class had missed `init.templateDir`, which no item covered. It is now in the class (D5). The five keys that name a route were checked against every variable Git 2.53.0 documents. Each other path-valued variable falls under item 1 or 2, or names a file or socket Git writes. The one exception is `safe.directory`, the ownership trust that only the shared configuration sets, and the class records it with that configuration. Amended for Q61: the `:(optional)` prefix git-config(1) documents for those variables changes none of their items. A data file, a program, or a file Git writes stays outside the class whatever its condition. On the two route keys where Git reads the prefix as a condition, it is refused (D5). Amended for Q110: the five keys are found in a held module's own configuration and a template's too, which Git reads only once it activates or creates a repository, and which the class lists as it lists every recorded configuration file (D5).
- **Object integrity** is named, not claimed. A seat that writes a checkout's object store can rewrite an existing object, and Git verifies no hash on an ordinary read. That is data, already recorded in the security model, and a follow-up for the delta reads.
- **`.gitmodules`** is item 2's, for the reason measured item 12 shows.
- **The environment that names a route (amended for Q63).** The class's environment had dropped `GIT_TEMPLATE_DIR`, which no item covered, and five more variables that name direction. The variables were checked against the 234 `GIT_` names Git 2.53.0's manual pages document or its programs hold (Measured, by reading). Six name where Git takes a repository's direction besides configuration, and refuse (D5, refusal 7). The configuration variables are recorded. Every other one names data, a program, the installation, a file Git writes, a limit on discovery that reaches no other repository, or a behaviour, or Git sets it for what it starts.
- **The files Git reads configuration from, and the extensions (amended in design, DD23; Q115).** git-config(1)'s FILES section names five scopes, and each has one owner in the class. The location variables own the system and global scopes, a repository's recorded own `config` the local scope, and the command-scope listing the command scope. Decision 0164's refusal owns the worktree scope, which is empty in every layout that arms. Of the 979 variables, three add a file Git reads configuration from: `include.path` and `includeIf.<condition>.path`, which are recorded, and `extensions.worktreeConfig`, which is refused. Of the nine extensions Git 2.53.0 documents, only `worktreeConfig` adds a file, `relativeWorktrees` fixes a base (Q68), and the other seven name no direction (Measured, by reading). The arm checks the scope axis on the operator's own layout at every arm: Git lists each entry at one of the five scopes, and any other is an answer the arm cannot read (D6).

### D16 — Records

- **Decision 0166** is amended in place and keeps its number and `proposed`. It states the class, the supported layouts, the refusals, the close check's rules and the box's claims. It supersedes its own ruling 2 where it claimed a pinned link, bound nested repositories in the box and refused every out-of-root indirection, and ruling 3 where it walked a symlinked data name's target.
- **Decisions 0164 and 0165** are amended in place where they say otherwise, each naming decision 0166 and keeping `proposed`:
  - 0164 ruling 4's box bullet: `hooks` gets a tmpfs only where it is a real directory, and `modules/*/config` leaves its list of read-only binds, on measured item 58's reason (amended for Q79);
  - 0164 ruling 4's refusal of `extensions.worktreeConfig` at arm: every repository the arm records, not the operated one alone, judged on its own `config` and on the scopes Git lists. The operated check is unconditional and the build checks its host config before either mount path (DD23–DD24, Q118–Q120);
  - 0165 ruling 2: the box binds no nested repository, whose direction the close check holds at both boundaries (design DD12, measured item 58);
  - 0165 ruling 4: a symlink records its link, and what it names is recorded in its own right.

  0164 ruling 4 keeps verbatim the operator's words of 2026-12-15 it opens with.
- **No new number** is taken this round.

### D17 — Round 19's Low and Info findings

**Fixed, ruling 5 (one home):**

- one resolver for every route, consumed by the pins, the manifest and the box;
- one canonical-path function, one small-file reader and one I/O error constructor;
- one gitlink parser across the hands and the runtime;
- one `Observer` construction and one submodule fixture builder;
- no one-line wrappers, and no aliased import with another function's name.

**Fixed, rulings 2 and 8:**

- `nested_git_paths` maps each `SnapshotError` variant to its own `GitPinError`, with no wildcard;
- the errno tests match a typed `ErrorKind`.

**Fixed, small items:** `verify_gitlinks` keeps only what it reads; the subdirectory box test loses its unused directory and `let _`; the guide's long line is wrapped; and the intra-doc link to `arm_pinned_checkout` is fixed.

**The walk's descent into a submodule's ignored trees** ends with D4.

### D18 — The in-box `ENOENT`

At `15f516cb3e` (run 50321555167), `a_box_cannot_rename_direction_parent_chains` measured `ENOENT` for paths its fixture had made, and at `d089a694b3` it passes. Nothing between the two commits explains it.

Every in-box test of this class checks the fixture inside the box before each probe. Verify existence and kind where present. For first creation check the expected absence and the nearest existing parent (Q143, Q147). On any other answer it prints the box's mount entries for that path. The evidence records the runner, and says whether the cause is explained.

## Supersession

Each decision of `5c739554f3`, and where it now stands.

| S | It decided | Now |
|---|---|---|
| S1 | the class is Git's resolution, not a list | D1 |
| S2 | the box pins where its table names an object; the close refuses elsewhere | D1, D9 |
| S3 | record a route's components and its resolution | D1 |
| S4 | walk every git directory in scope wherever it lies | D1 |
| S5 | the arm asks Git about routes; the close asks only for data, after comparing | D6 |
| S6 | configuration from every scope, wherever it lies | D5 |
| S7 | embedded bare repositories and `.git` in any case are in scope | D2: refusals 2 and 3 |
| S8 | data by name, a symlink included | D7 |
| S9 | the box treats what it shows writable | D9, narrowed by design DD12 to the operated repository |
| S10 | no bind for a symlink | D9 |
| S11 | census, sweep, ordinary work, reported routes | D14 |
| S12 | a symlinked `config` keeps the box's refusal | D10 |
| S13 | what lies outside the class | D15 |
| S14 | round 19's Low and Info findings | D17 |
| S15 | the in-box `ENOENT` | D18 |
| S16 | decision 0166 amended in place | D16 |
| S17 | object integrity named, not claimed | D15 |
| S18 | compare before Git; a deadline on every question | D6 |
| S19 | global locations, present or absent | D5 |
| S20 | a tracked member is direction first; the box leaves configuration-named content writable | D13, D9 |
| S21 | mount only on what exists, never through a symlink | D9 |
| S22 | where the walk stops | D4; item 5 (D15) |
| S23 | order, canonical forms, budgets | D8, its order simplified |
| S24 | the census's and the sweep's rules | D14 |
| S25 | the arm's environment, pins, discovery and failures | D6; failures now refuse |
| S26 | `shallow`, `info/grafts`, a non-data symlink walked in place | D7 |
| S27 | HFS+ names; `.gitmodules` | D2: refusal 2; D15 |
| S28 | the walk's scope; symlinks followed into it | D4: no symlink followed, refusal 6 |
| S29 | no seat process at the close | D12 |
| S30 | identity by type | D1 |
| S31 | the deadline is 120 seconds | D6 |
| S32 | a split index and the built-in FSMonitor are data | D7 |
| S33 | decisions 0164 and 0165 amended in place | D16 |
| S34 | the scope by tree; discovery's way up tested | superseded by D4 and refusal 6 |
| S35 | entered and held repositories; `git gc`'s prune | D4, D6, D7; a tolerated failure became refusals 1 and 10; a held module's own configuration is listed (D5, Q110) |
| S36 | the command scope | D5 |
| S37 | an unresolved cleanup restores no claim | D12 |
| S38 | each repository answers for its worktree; the walk's costs | D4; the symlink cost became refusal 6 |
| S39 | a seat-added in-tree worktree refuses; the box pins the tree as it stands | D11; the box's half superseded by design DD12 |
| S40 | a directory removed and made again is new | item 5 (D15) |
| S41 | the shared scopes' order | D8, simplified |
| S42 | the location `GIT_CONFIG_SYSTEM` names is recorded | D5 |
| S43 | typed outcomes; failures tolerated | D6; failures now refuse |
| S44 | regions under a `core.worktree` elsewhere | superseded by refusal 4 |
| S45 | an operator-kept in-tree worktree entered | superseded by refusal 5 (D11) |
| S46 | location variables absolute, with no `.` or `..` | D5: refusal 7 |
| S47 | the `GIT_CONFIG_SYSTEM` location whatever `GIT_CONFIG_NOSYSTEM` holds | D5 |
| S48 | a region only where Git opens its entry | superseded by refusals 1, 2 and 10 |
