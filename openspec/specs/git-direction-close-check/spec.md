# git-direction-close-check Specification

## Purpose
Require a complete record before a seat runs and a comparison before subsequent Git reads. Define the refusal evidence and the changes ordinary Git work may make.

## Requirements

### Requirement: The arm records every route and everything it reaches

At each span's arm, the direction manifest SHALL record the following, for every repository in scope and for the configuration the engine's environment names (`git-direction-class`):

- **Every route component, and every object a symlink names,** each by the identity of its type:
  - a directory, including `/` on an absolute route, by its device and inode (clarify Q144),
  - a regular file, by its bytes' digest and its executable bit, never by its inode, since Git and the tools around it rewrite files by lock and rename;
  - a symlink, by its link bytes alone, with what it names recorded in its own right: on a route, as the route's next component; elsewhere, as the object at its target's canonical path;
  - a special file, by its type;
  - a path that does not exist, as absent, at its canonical form;
  - a path that cannot be looked up because a directory on it lacks search permission, as unreadable, at its canonical form, which is that directory. Only a configuration location SHALL be recorded so, and any other route that meets such a directory SHALL refuse, typed (clarify Q69, Q107).
- **The resolution of every route:** the canonical path and identity of the object it reaches.
- **Every git and common directory in scope,** walked under its own budget wherever it lies, beneath a subtree the walk skips as data too:
  - a directory in that content, by its presence, with each entry beneath it in its own right;
  - a symlink whose name is not on the data list, by its link, with its target walked in the scope that name has in place: `modules` and `worktrees` as those containers, `info` as `info/`, any other name whole. A common directory's `hooks` is the first component of the default hooks directory's route, compared as that route and walked where it resolves, never again at the arm's canonical path (clarify Q104, Q111).
- **Every hooks directory and template directory in scope** (`git-direction-class`), with its route, every component and its resolution, as a configuration file's (clarify Q104): walked whole where the route resolves, or recorded absent. Its route SHALL start at the path Git spells for it: an absolute value as written, a `~/` one beneath `HOME`, a relative `core.hooksPath` beneath the canonical toplevel of each repository that reads it, and a default hooks directory at `<common directory>/hooks`, which Git takes in a linked worktree too (clarify Q111), so a symlinked `hooks` continues the route through its link. A hooks directory a `core.hooksPath` value names SHALL be recorded whatever the condition of the include that names its file (clarify Q61). A template directory SHALL be walked whole, with no name taken as data, and SHALL follow no symlink in it: each is recorded by its link alone, and refusal 8 refuses it (clarify Q58, Q114). Git copies a template's content into each new git directory as written, so an entry there takes a git directory's meaning only in each copy.
- **Every configuration file and location of `git-direction-class`,** present or absent, with its route, each by the identity of its type. The include keys and `core.hooksPath` keys of each recorded configuration file that is a regular file, a held module's and a template's own among them, the `init.templateDir` keys of the shared configuration, and the `core.worktree` keys of a template's configuration (clarify Q110), SHALL be found by Git's own listing of that file's keys, with their raw values, so no second parser of Git's configuration syntax exists (clarify Q61, Q64). Every other recorded location names no keys. Each file, hooks directory or template directory they name SHALL be recorded in turn.
- **Every `core.worktree` route:** for each repository with a region whose own `config` sets `core.worktree`, found by the configuration question's listing of that file, the value's route from the git directory, every component and its resolution (analyze Q84). Git takes the key from that `config` alone wherever the repository's `config` enables no `extensions.worktreeConfig`, and the arm refuses every repository it records whose `config` enables it (clarify Q115). A held module's `core.worktree` is no route: `git submodule deinit` unsets it in the module's `config`, and Git writes it anew, for the path the index and `.gitmodules` give, when it activates the module (clarify Q110). Git reads the module's `config.worktree` only where that `config` enables the extension, which refuses the arm (clarify Q116).
- **The walk's scope:** the directories the arm's walk entered, kept for the close and counted as no record.

A route SHALL resolve as the kernel resolves the path Git spells: component by component, following each symlink where it stands, and `..` against the directory actually reached, never lexically. Git takes a relative value's base from the path it read the file by, where a symlink on it stands and never where its target lies (`git-direction-class`, clarify Q65). At close every route SHALL be resolved again from the path Git spells and compared whole, components and resolution, before the content at its end is walked, so no directory is walked again at a canonical path the route no longer reaches (clarify Q104). Only a span's arm SHALL record the manifest, and only its close SHALL check it (decision 0165).

#### Scenario: The route of a submodule's gitfile

- **WHEN** a span arms over a checkout whose `lib/.git` holds `gitdir: ../.git/modules/lib`
- **THEN** the manifest records `lib/.git` by its bytes, the route's directories `.git` and `.git/modules` by identity, and its resolution `.git/modules/lib` with that directory's identity
- **AND** it walks `.git/modules/lib` as a git directory under its own budget

#### Scenario: A git directory beneath a skipped subtree

- **WHEN** a nested gitfile names a git directory that lies beneath `.git/objects/`, or beneath another subtree the walk skips as data
- **THEN** that directory is walked as a git directory under its own budget, and its `config` and hooks are recorded

#### Scenario: A route names a path that does not exist

- **WHEN** a configuration file includes a path that does not exist, or a `core.hooksPath` names one
- **THEN** the manifest records that path as absent, so a seat that creates it changes a recorded object
- **AND** the arm asks Git for no keys of that path (clarify Q64)

#### Scenario: A dotfile-managed global configuration

- **WHEN** the engine's `$HOME/.gitconfig` is a symlink to `$HOME/dotfiles/gitconfig`
- **THEN** the manifest records the link, and the target by its digest in its own right
- **AND** a change to the target refuses at close naming the target's canonical path, and a re-point refuses naming the link
- **AND** where the target sets `include.path = extra.cfg`, the manifest records `$HOME/extra.cfg`, from the link's directory, and not `$HOME/dotfiles/extra.cfg`, as measured on Git 2.53.0 (clarify Q65)

#### Scenario: A git-new-workdir checkout's shared configuration with a relative include (clarify Q65)

- **WHEN** a git-new-workdir checkout `wd` arms, its `.git/config` a symlink to `orig/.git/config`, which sets `include.path = ../tools/x.cfg`
- **THEN** the manifest records `wd/tools/x.cfg`, the file Git reads in `wd`, and not `orig/tools/x.cfg`
- **AND** a seat's change to `wd/tools/x.cfg` is refused at close, naming it, and under a mutation that resolves the include from the symlink target's place, that close is clean, so the test fails
- **AND** measured on Git 2.53.0, `git config --show-origin` in `wd` gave `file:.git/../tools/x.cfg` with `wd/tools/x.cfg`'s value

#### Scenario: A relative value in a symlinked gitfile, `commondir` or alternates file (clarify Q65)

- **WHEN** `lib/.git` is a symlink to `d1/d2/gf`, which holds `gitdir: ../real`; or a linked worktree's `commondir` is a symlink to `aux/a/b/cd`, which holds `../..`; or `objects/info/alternates` is a symlink to `aux/p/q/alt`, which holds a relative entry
- **THEN** the manifest resolves the gitfile's target from `lib`, the `commondir` from the administration directory, and the entry from the object directory, and records `real`, the repository's `.git` and the mirror's object directory, each with its route, and the arm refuses nothing on their account
- **AND** under a mutation that resolves from each symlink target's place, the arm records directories Git never reads, refusal 9 refuses, and the test fails
- **AND** measured on Git 2.53.0, Git answered `real` in `lib` and the repository's `.git` as the common directory, and `git count-objects -v` reported the mirror reached from the object directory

#### Scenario: A global location created after arm (clarify Q1, Q22)

- **WHEN** the engine's environment sets `HOME` to `/h`, and at arm `/h/.config/git` exists while neither `/h/.gitconfig` nor `/h/.config/git/config` does
- **AND**, after arm, a container-boundary seat creates `/h/.gitconfig` with a distinct `fixture.observation`
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `/h/.gitconfig`
- **AND** where `/h/.config` did not exist at arm, a seat that creates `/h/.config/git/config` is refused, naming the canonical `/h/.config`, the first component it had to create

#### Scenario: A system location created after arm (clarify Q38, Q43)

- **WHEN** the engine's environment sets `GIT_CONFIG_SYSTEM` to `<worktree>/tools/system.gitconfig`, absent at arm while `tools` exists, under any `GIT_CONFIG_NOSYSTEM` or none
- **AND**, after arm, a namespace-boxed seat creates that file with a distinct `fixture.observation`
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `<worktree>/tools/system.gitconfig`
- **AND** where the environment sets no `GIT_CONFIG_SYSTEM`, the installation's own location with no file is not recorded, and nothing is refused on its account

#### Scenario: A conditional include's own include

- **WHEN** `.git/config` sets `includeIf.onbranch:feat/**.path = ../tools/feat.cfg` while HEAD names `main`, and `tools/feat.cfg` sets `include.path = deeper.cfg`
- **THEN** the manifest records `tools/feat.cfg` and `tools/deeper.cfg`, each present or absent, found by Git's listing of each file's keys
- **AND** a seat that changes `tools/deeper.cfg` and then switches HEAD to `feat/x` is refused at close, naming the canonical `tools/deeper.cfg`

#### Scenario: A command-scope include (clarify Q30)

- **WHEN** the engine's environment sets `GIT_CONFIG_COUNT=1`, `GIT_CONFIG_KEY_0=include.path`, and `GIT_CONFIG_VALUE_0` to the canonical path of `tools/git.config` in the worktree, or carries that include in `GIT_CONFIG_PARAMETERS`
- **THEN** the arm records that file, and the close refuses a seat's change to it, naming it
- **AND** on the MS2 control check the include key with origin `command line:` and the inert value with origin `file:<path>`. An active relative command include still fails (clarify Q156)

#### Scenario: A symlinked `info` in a git-new-workdir checkout (clarify Q9)

- **WHEN** a checkout's `.git/info` is a symlink to the original repository's `.git/info`
- **THEN** the manifest records the link, and walks its target as `info/` under the checkout's git-directory budget, skipping `info/refs`
- **AND** a seat that writes the target's `exclude` after arm is refused at close, naming the target's canonical path

#### Scenario: `..` after a symlink (clarify Q15)

- **WHEN** a gitfile holds `gitdir: ../x/y/../../.git/modules/lib`, where `x/y` is a directory at arm
- **AND**, after arm, a seat replaces `x/y` with a symlink to a directory elsewhere, so that the `..` after it leads somewhere else
- **THEN** the close refuses, naming the canonical `x/y`, the first component found changed

### Requirement: The arm refuses exactly the shapes whose routes the general rules cannot hold

The arm SHALL refuse, typed (decision 0071 ruling 8), naming the canonical path or variable given (analyze Q124), when it finds any of these:

1. a nested `.git` entry for which Brokkr's resolution finds no directory holding `HEAD`: an empty directory, an empty or unparseable gitfile, a gitfile or symlink naming no such directory, a symlink loop, or a special file — the entry;
2. an entry that Git's discovery may open as `.git` under another name, in another ASCII case or with code points HFS+ ignores as Git's `is_hfs_dotgit` judges, on every host — the entry;
3. the bare-repository shape in a directory the walk enters that holds no `.git` entry: entries named `HEAD` and either both `objects` and `refs`, or `commondir`, whatever their types or content — the directory; or that shape at the operated directory, or at an ancestor of it nearer than any `.git` entry, where Git's discovery takes it (clarify Q105) — that directory;
4. a nested repository whose worktree, by Git's answer from the directory holding its entry, is not that directory — the entry;
5. a worktree Git names, other than the operated toplevel, that lies inside the checkout, whether it exists or not (ruling 1) — the worktree; or the main worktree of an operated linked worktree that Git's main entry does not name, as the paragraph after this list states — the common directory, or the common directory's `config` where it sets `core.worktree`;
6. a symlink in a directory the walk enters, other than a `.git` entry, that names a directory inside the checkout which the walk does not enter, whether Git ignores the symlink or not — the symlink;
7. a variable of the process environment Brokkr runs under, judged before the arm reduces it to the engine's environment (clarify Q72), that the class does not resolve — the variable, with its value for operator display:
   - a location variable that is relative, holds a `.` or `..` component, or holds a newline (analyze Q89);
   - set to any value, one of the six that name where Git takes a repository's direction besides configuration: `GIT_DIR`, `GIT_WORK_TREE`, `GIT_COMMON_DIR`, `GIT_OBJECT_DIRECTORY`, `GIT_ALTERNATE_OBJECT_DIRECTORIES` and `GIT_TEMPLATE_DIR` (clarify Q63);
8. a route value the class does not resolve: in configuration, a value in a form it does not resolve — the file that sets it, or the command scope's variable that carries it; or, in a template directory's content, an entry that names the next step from each new git directory — that entry (clarify Q114):
   - an include path in any form but absolute, relative, or under `~/` with `HOME` set, such as `~user/` or `%(prefix)/`. A relative one resolves from the directory of the path Git opened the including file by (clarify Q65). One that begins `:(optional)` is relative, since Git reads the prefix as part of the path (clarify Q61);
   - a relative include with origin `command line:`, even when its condition is inactive. There is no including file. Never resolve it against the current directory. This restriction applies to the command entry itself. Includes inside a file it names still use that file’s base (clarify Q156).
   - a `core.hooksPath` in any form but absolute, relative and not empty, or under `~/` with `HOME` set, such as an empty value, `~user/` or `%(prefix)/` (clarify Q61);
   - an explicit nonempty shared `init.templateDir` in any form but absolute or under `~/` with `HOME` set, a relative one included (clarify Q58). A bare key and an explicit empty value both arm without a configured route from that occurrence. They retain their distinct meanings under Git (analyze Q76, clarify Q146)
   - a `core.hooksPath`, or an `init.templateDir` of the shared configuration, that carries the `:(optional)` prefix, which Git reads as a condition on the existence of the path after it (clarify Q61);
   - a relative `core.hooksPath` that a repository with no region reads: one in the shared configuration, which every repository Git creates or activates reads, or in a held module's or a template's configuration, or in a file one of them includes. Git resolves it beneath a worktree it places only when it activates or creates that repository, and data chooses that worktree (`git-direction-class`, clarify Q110);
   - in a template's configuration, a relative include, which Git reads from each new git directory, and a `core.worktree` of any value, which Git makes the toplevel of every repository it creates (clarify Q110);
   - in a template directory's content, beneath the directory its route resolves to: a symlink at any depth, which Git copies as written and resolves from each new git directory; and at its root a `commondir`, an `objects/info/alternates`, or an entry named `modules` or `worktrees`, whatever its type, which name each new repository's common directory, its object directories, and its module git directories or administration directories (clarify Q114). The walk follows no symlink there, so such a link refuses before any budget its target would reach. A `gitdir` at the root names nothing, and refuses nothing;
   - where Git itself reads an include path or a `core.hooksPath` it cannot expand, `~user/` for a user that does not exist or `~/` with `HOME` unset, Git fails first, so the arm meets refusal 10 (clarify Q108): for an include, every command in that repository fails, and for a `core.hooksPath`, the arm's hooks question. Refusal 8 names such a form where Git does not read it, as in an include whose condition does not hold at arm. It names `%(prefix)/`, an existing user's `~user/` and a refused `init.templateDir` wherever they stand, since Git expands the first two and reads no template at arm;
9. a destination Git reports, as the arm's check against Git defines one, that the manifest does not record — the destination;
10. a Git question whose outcome is not answered, a Git program that cannot start in a repository included; an answer the arm cannot read whole into its typed report (analyze Q88, Q90); or a nonregular index found by inspection before the two data questions (analyze Q125) — the repository and the question, or that index;
11. a budget exceeded — the path.

**The worktrees Git names (refusal 5, clarify Q54)** are the entries `git worktree list` gives for the operated repository, which alone it is asked of (analyze Q100), and the worktree each linked-worktree administration directory in scope names in its `gitdir`. An entry that is itself a git or common directory in scope SHALL name no worktree. Git derives its main entry from the common directory alone, its canonical path less a final `/.git`. So where the common directory is named otherwise, as in `repo`'s current form, a `--separate-git-dir` clone, a bare repository or an operated submodule, the entry is the common directory itself. Git run there by its own path takes no worktree, or the one its `core.worktree` names, and the class walks it as a git directory. Then:

- where the operated repository is not a linked worktree, its toplevel is its main worktree;
- where it is a linked worktree, and Git's main entry is the common directory itself and not marked `bare`, nothing names the main worktree but its own `.git` entry, which may lie in a directory the walk does not enter. The arm SHALL refuse with refusal 5, naming the common directory's canonical path.
- where it is a linked worktree whose common directory's own `config` sets `core.worktree`, Git's main entry still names the directory holding a common directory named `.git`. Git run in the main repository instead takes the worktree `core.worktree` names, wherever that lies (clarify Q57). The arm SHALL refuse with refusal 5, naming that `config`'s canonical path, whatever the value names. It SHALL find the key by its configuration question, whose listing gives that file as the key's origin, and SHALL read no other file for it: Git takes `core.worktree` from that file alone wherever `extensions.worktreeConfig` is not enabled, and decision 0164 refuses the operated repository where it is (clarify Q115).

The main worktree SHALL be judged at arm alone. A seat moves it only by moving the common directory or by changing its `config`, and the close refuses either as a change. The two checks above of a main worktree SHALL apply only where the operated repository is a linked worktree, so a nested repository's own main worktree, and a module whose `config` sets `core.worktree`, refuse nothing on their account (analyze Q100).

Decision 0164's refusals keep their own variants: a primary `commondir`, `extensions.worktreeConfig`, and a `.git` entry the pin cannot resolve. These, with 1 to 11, SHALL be exactly the shapes the class refuses (`git-direction-class`). Every other shape SHALL arm, held by the general rules, and a route those rules miss is refused by refusal 9 where Git reports its destination.

**Per-worktree configuration (decision 0164 ruling 4, widened; clarify Q115, Q116).** Git reads a repository's `config.worktree`, or a linked worktree's `worktrees/<id>/config.worktree`, only where that repository's own `config` enables `extensions.worktreeConfig`, and there it takes `core.worktree` from that file ahead of `config` (measured on Git 2.53.0). The arm SHALL refuse with decision 0164's `WorktreeConfigEnabled` in every repository it records, not in the operated repository alone:

- **the file judgement** (analyze Q118, Q123). Read the last occurrence in the repository's own `config` in its common directory, without includes. Bare and unknown boolean values count as enabled. An explicit empty value is disabled. A positive result SHALL refuse naming that canonical `config` even when the per-worktree file is absent. Included, global and command values cannot cancel this result.
- **Git's report:** where Git's listing for a repository with a region gives any entry the scope `worktree`, whatever the file judgement found — naming the file Git read at that scope.

Every arm of an operated repository SHALL make this check in step 2, regardless of boundary, seat role or read-only guard (analyze Q119). After the own file and before the scope check, the operated repository also retains decision 0164's conservative refusal for an enabled final value in the common `config` listed with includes. This separate check names the common `config`. It applies only to the operated repository. Step 4 judges the remaining regions and held modules. Held modules have no scoped report. Templates are content and both template files remain listed (`git-direction-class`).

The arm SHALL stop at its first refusal, in this one order (analyze Q81; clarify Q105, Q108):

1. refusal 7, judged on the inherited environment before any file is read and any Git runs, several variables taken by name;
2. refusal 3 at the operated directory, or at an ancestor of it nearer than any `.git` entry, found without Git as the arm looks for that entry (clarify Q105); then decision 0164’s pin checks, starting Git discovery with `GitDir` under the route environment, and the mandatory operated check above. An unanswered question needed here stops the arm immediately with refusal 10 (clarify Q156).
3. refusals 10 and 11, as the remaining observation meets them. This includes `HooksPath`, which asks for the absolute hooks directory even when a raw setting is empty (clarify Q151).
4. refusals 1, 2, 3, 6, 4, 5 and 8, in that order of kinds, and within one kind by canonical path, refusal 8's command-scope variables following its files and template entries, in the order Git lists them (clarify Q108, Q114); then decision 0164's `WorktreeConfigEnabled` for every repository but the operated one, by the canonical path it names (clarify Q115);
5. refusal 9, which needs the whole record.

The namespace box's build SHALL judge none of refusals 1 to 11 and SHALL run no route walk (`git-direction-box`, design DD12), so the arm and the close are their one home. It keeps decision 0164's refusals at build, in every box (analyze Q80). A shape a seat makes during a span SHALL refuse at the close as a change or an addition, and at the next arm by this requirement.

#### Scenario: Two refusals at once (analyze Q81)

- **WHEN** the operated repository's `.git` carries a primary `commondir`, and the process environment Brokkr runs under sets `GIT_DIR`
- **THEN** the arm refuses with refusal 7, naming `GIT_DIR` and its value, before it reads the `commondir` or asks Git anything
- **AND** without `GIT_DIR`, the same arm refuses with decision 0164's `PrimaryCommonDir`, naming the canonical `commondir`

#### Scenario: An include masks an operated enable in the combined listing (analyze Q118, Q119)

- **WHEN** the common `config` sets `extensions.worktreeConfig = true` and then includes a file setting it false, `config.worktree` is absent and the scoped listing has no worktree entry
- **THEN** the pin refuses in step 2 with `WorktreeConfigEnabled` naming the canonical common `config`, before nested observation or any step 4 refusal
- **AND** a namespace work effect through `Engine::drive` with no container read-only guard parks with that decision 0164 evidence before attempt start, box construction or body launch
- **AND** the same holds for a bare enable, and adding a harmless entry to `config.worktree` gives a worktree row in a separate plain Git listing while the refusal still names `config`
- **AND** replacing the own enable with an empty value and leaving the included false permits the otherwise valid layout to arm

#### Scenario: Two refusals of step 4 (clarify Q108)

- **WHEN** a walked directory `a` has the bare-repository shape, and a walked directory `z` holds an entry named `.GIT`
- **THEN** the arm refuses with refusal 2, naming the canonical `z/.GIT`, though `a` comes first by canonical path, since refusal 2's kind comes first in step 4
- **AND** without `z/.GIT`, where a walked directory `b` has the bare-repository shape too, the arm refuses with refusal 3, naming the canonical `a`, the first of that kind by canonical path

#### Scenario: Bare and empty shared template settings (clarify Q146)

- **WHEN** the global file’s own listing contains `init.templatedir\0` in one fixture and `init.templatedir\n\0` in another
- **THEN** the former is a bare key, the latter an explicit empty value. Neither gives refusal 8. Both arms record the configuration file and no template route for that entry
- **AND** plain `git init` uses the installation default for the first and copies no templates for the second. Changing either setting file during a span still refuses at its canonical path

#### Scenario: A path Git cannot expand where it reads it (clarify Q108)

- **WHEN** `.git/config` sets `include.path = ~nosuchuser9/x.cfg` or `core.hooksPath = ~nosuchuser9/h`, for a user that does not exist, or sets `include.path = ~/x.cfg` while the engine's environment leaves `HOME` unset
- **THEN** the arm refuses with refusal 10, naming the repository and the question that failed, its evidence keeping Git's first line as display text, and no seat runs
- **AND** where an `includeIf.onbranch:feat/**.path` sets the same include value while HEAD names `main`, the arm refuses with refusal 8, naming the canonical `.git/config`
- **AND** where `.git/config` sets `include.path` or `core.hooksPath` under `%(prefix)/`, the arm refuses with refusal 8, naming the canonical `.git/config`
- **AND** measured on Git 2.53.0, the include values made every command in the repository exit 128, `git config --file .git/config --list` run there among them, and the hooks value made `git rev-parse --git-path hooks`, `git status` and `git commit` exit 128. The inactive include and the `%(prefix)/` forms left `git status` at exit 0

#### Scenario: Refusal 5 asks no nested repository (analyze Q100)

- **WHEN** the checkout holds a plain nested clone `vendor/x`, an initialized submodule `lib` whose module `config` sets `core.worktree = ../../../lib`, or is itself a submodule operated from its own worktree
- **THEN** the arm refuses none of them on refusal 5's account, and asks `git worktree list` of the operated repository alone
- **AND** `vendor/x`, which Git would name as its own main worktree when asked there, is a region like any other

#### Scenario: A location variable holding a newline (analyze Q89)

- **WHEN** the process environment Brokkr runs under sets `HOME` to an absolute path holding a newline
- **THEN** the arm refuses with refusal 7, naming `HOME` and its value, before it asks Git anything
- **AND** measured on Git 2.53.0, `git var GIT_CONFIG_GLOBAL` under such a `HOME` printed the newline raw inside each location it printed one a line

#### Scenario: A shared relative hooks path beside a deinit'ed submodule (clarify Q110)

- **WHEN** the engine's global configuration sets `core.hooksPath = .githooks`, and the checkout holds the deinit'ed submodule `lib`
- **THEN** the arm refuses with refusal 8, naming the canonical global configuration file, and through `Engine::drive` no seat launches
- **AND** with the module's own `config` setting `core.hooksPath = .mh` and no global value, the arm refuses with refusal 8, naming the canonical `.git/modules/lib/config`
- **AND** compare the `d089a694b3` arm and close for a mode-0644 `lib/.githooks/post-checkout` write under the global setting. Record the actual result against the expected successful arm and clean close
- **AND** on separate activation controls require the same retained store, module top `lib`, the selected `lib/.githooks` or `lib/.mh` respectively and the exact inert `post-checkout` there (MS2)
- **AND** under the mutation that resolves every relative hooks path beneath the toplevels of the regions that read it, the arm arms, and the test fails

#### Scenario: A template's relative include or `core.worktree` (clarify Q110)

- **WHEN** the engine's global configuration sets `init.templateDir` to an absolute directory whose `config` sets `include.path = ../rel.cfg`, or sets `core.worktree`
- **THEN** the arm refuses with refusal 8, naming the canonical template `config`, and no seat runs
- **AND** where that `config` sets `include.path` to an absolute path instead, the arm records that path and arms

#### Scenario: A template entry that names the next step (clarify Q114)

- **WHEN** the engine's global configuration sets `init.templateDir` to an absolute `/srv/tpl` whose `hooks` is a symlink to `../../../hk`, over a superproject holding an uninitialized gitlink `lib` with no `.git/modules/lib` (analyze Q122)
- **THEN** the arm refuses with refusal 8, naming the canonical `/srv/tpl/hooks`, and through `Engine::drive` no seat launches
- **AND** on `d089a694b3` check the expected successful arm and clean close for the inert `hk/post-checkout` write in the superproject. Verify the actual host bytes
- **AND** on a separate control require successful `git submodule update --init` and creation of `.git/modules/lib`. Check the exact copied fixture data and link text `../../../hk`. Resolve it from the copy to the superproject’s `hk`, check Git’s hooks selection and inspect the mode-0644 `post-checkout` there
- **AND** a second control deinitializes an initialized module. Prove the same store survives reactivation, neither the fresh file nor the link is copied, and the module selects its retained configuration and hooks (MS2)
- **AND** where `/srv/tpl/objects` is instead a symlink to a store of more than 512 loose objects, the arm refuses with refusal 8, naming `/srv/tpl/objects`, and walks none of the store
- **AND** where the template holds instead a symlinked `hooks/post-commit`, a `commondir`, an `objects/info/alternates`, or a `modules` or `worktrees` directory, the arm refuses with refusal 8, naming that entry's canonical path
- **AND** under the mutation that decides no template entry, each of these arms, and the test fails; under the mutation that follows a symlink in a template, the store layout refuses with refusal 11 instead, and the test fails

#### Scenario: A submodule after a sparse checkout (clarify Q115)

- **WHEN** a span arms over a superproject whose initialized submodule `lib` had `git sparse-checkout set d1` run in it, so `.git/modules/lib/config` enables `extensions.worktreeConfig` and its `config.worktree` sets `core.worktree = ../../../lib`
- **THEN** the arm refuses with decision 0164's `WorktreeConfigEnabled`, naming the canonical `.git/modules/lib/config`, and through `Engine::drive` no seat launches
- **AND** a plain nested clone `vendor/x` whose own `.git/config` enables the extension refuses the same way, naming the canonical `vendor/x/.git/config`
- **AND** on `d089a694b3`'s code each arms, and the seat runs
- **AND** under the mutation that judges the operated repository alone, each arms, and the test fails
- **AND** on the independent control check that sparse checkout moved `core.worktree` to `config.worktree` and enabled the extension in `config`. With `core.worktree = ../../../w/lib` there, re-point only `w`. Compare both module tops, hooks bases and inert entries, with `lib/.git`, `config` and `config.worktree` unchanged (items 84–85)

#### Scenario: A held module after a sparse checkout and a deinit (clarify Q116)

- **WHEN** the submodule `lib` of the scenario above is then deinit'ed with `git submodule deinit -f lib`
- **THEN** the arm refuses with decision 0164's `WorktreeConfigEnabled`, naming the canonical `.git/modules/lib/config`, and no seat runs
- **AND** under the mutation that leaves held modules out of the judgement, it arms, and the test fails
- **AND** measured on Git 2.53.0, deinit warned that it could not unset `core.worktree`, and left the extension in the module's `config` and `core.worktree` in its `config.worktree`. After a seat's `git mv lib lib2`, the operator's `git submodule update --init` wrote `core.worktree = ../../../lib2` into `config`, and Git still took `lib` as the module's toplevel, the value `config.worktree` named

#### Scenario: The extension where Git does not take it (clarify Q115)

- **WHEN** a plain nested clone holds a `config.worktree` with a distinct `fixture.observation`, and its `.git/config` enables no `extensions.worktreeConfig` but includes a file that sets it, or the engine's global configuration or command scope sets it
- **THEN** the arm refuses nothing on that account, and arms
- **AND** where the operated repository's own `.git/config` includes such a file, decision 0164's check, which reads included files, refuses with `WorktreeConfigEnabled` in step 2, independently of the own-file judgement (analyze Q118)
- **AND** under the mutation that judges every recorded configuration file, the nested layouts refuse, and the test fails
- **AND** on the control check that the scoped listing lacks that per-worktree row in each case. With the enable in the repository’s own file, verify the row’s `worktree` scope, origin and value (item 84)

#### Scenario: A per-worktree scope in Git's listing (clarify Q115)

- **WHEN** the arm's configuration listing for a repository with a region, as a test's canned answer gives it through the closure seam, holds an entry of the scope `worktree`, while that repository's own `config` enables no extension
- **THEN** the arm refuses with decision 0164's `WorktreeConfigEnabled`, naming the canonical path of the file that entry's origin gives
- **AND** where a canned answer gives an entry a scope Git does not print, the arm refuses with refusal 10, naming the repository and the question
- **AND** under the mutation that drops the scope check, the first arms, and the test fails
- **AND** measured on Git 2.53.0, Git listed each entry at one of five scopes, `system`, `global`, `local`, `worktree` and `command`, and an included file at its includer's

#### Scenario: A command-scope key in another case (analyze Q91)

- **WHEN** the engine's environment sets `GIT_CONFIG_COUNT=1`, `GIT_CONFIG_KEY_0=core.hooksPath` and `GIT_CONFIG_VALUE_0=:(optional)h`, with no `GIT_CONFIG_PARAMETERS`
- **THEN** the arm refuses with refusal 8, naming `GIT_CONFIG_KEY_0`
- **AND** where `GIT_CONFIG_PARAMETERS` carries `'Core.HooksPath'=':(optional)p'` and no pair is set, it names `GIT_CONFIG_PARAMETERS`
- **AND** measured on Git 2.53.0, Git listed both keys as `core.hookspath` with origin `command line:`, the section and name lower-cased and a subsection as written, and listed a pair, `GIT_CONFIG_PARAMETERS` and `-c` in that order

#### Scenario: An operator's linked worktree in an ignored directory (clarify Q41)

- **WHEN** the operator's linked worktree `.worktrees/feature` exists at arm, and `.gitignore` names `.worktrees/`
- **THEN** the arm refuses with refusal 5, naming the canonical `.worktrees/feature`
- **AND** on the control check the operated status shows only `!! .worktrees/` for that path and `git worktree list` names the worktree. Check its selected relative `.githooks` and the declared inert entry from that worktree (item 36)

#### Scenario: A stale linked worktree inside the checkout (clarify Q41)

- **WHEN** `.git/worktrees/gone` remains, and its `gitdir` names `.worktrees/gone/.git`, which does not exist
- **THEN** the arm refuses with refusal 5, naming the canonical `.worktrees/gone`, as absent paths are named
- **AND** on the control verify `git worktree list --porcelain` lists it as `prunable` until its gitfile is restored. Check the worktree and hooks locations and declared child after restoration (item 37)

#### Scenario: Git's main entry names the common directory (clarify Q54)

- **WHEN** the operated repository is `repo`'s current form `p`, whose `.git` names `.repo/projects/p.git`; or the main worktree, or a linked worktree, of a `git clone --separate-git-dir=store.git`; or a linked worktree of the bare repository `c.git`; or a submodule `lib` operated from its own worktree
- **THEN** `git worktree list` gives as its main entry `.repo/projects/p.git`, `store.git`, `c.git` or `.git/modules/lib`, the operated repository's common directory, and refusal 5 takes no worktree from it
- **AND** the arm refuses none of them on refusal 5's account, but the `--separate-git-dir` clone's linked worktree, which refuses as the next scenario states
- **AND** measured on Git 2.53.0, each entry was the common directory's canonical path, through discovery and the engine's pinned invocation alike, and `c.git`'s was marked `bare`
- **AND** measured on Git 2.53.0, `git status` run by its own path in `store.git` or `.repo/projects/p.git` answered `fatal: this operation must be run in a work tree`, and in `.git/modules/lib` it took the worktree `core.worktree` names, `lib`

#### Scenario: A main worktree nothing names (clarify Q54)

- **WHEN** the operated repository is the linked worktree `feature` of a `git clone --separate-git-dir=store.git`, and the clone's main worktree lies at `feature/inner/m`, inside the ignored `inner/`, or anywhere else
- **THEN** the arm refuses with refusal 5, naming the canonical `store.git`, and no seat of the span runs
- **AND** measured on Git 2.53.0, `git worktree list` in `feature` named `store.git` and `feature`, and `git status --ignored` showed only `!! inner/`
- **AND** with `core.hooksPath = .githooks` in `store.git/config`, require the control started at `feature/inner/m` to select `feature/inner/m/.githooks`. Check the inert `post-index-change` there (item 45)

#### Scenario: A main worktree `core.worktree` places (clarify Q57)

- **WHEN** the operated repository is the linked worktree `feature` of `srv/x`, whose `.git` is a directory, `srv/x/.git/config` sets `core.worktree` to `feature/inner`, and `feature/.gitignore` names `inner/`
- **THEN** the arm refuses with refusal 5, naming the canonical `srv/x/.git/config`, and no seat of the span runs
- **AND** it refuses so wherever `core.worktree` points, outside the checkout too, while the same layout without the key arms
- **AND** measured on Git 2.53.0, `git worktree list --porcelain` in `feature` named `srv/x` and `feature`, through discovery and the engine's pinned invocation alike, and `git config --list --show-origin --show-scope` there reported `core.worktree` from `srv/x/.git/config`
- **AND** the control reports `feature` from `feature` and `feature/inner` from `srv/x` as toplevels. With `core.hooksPath = .githooks` check the selection from `srv/x` and the inert `feature/inner/.githooks/post-index-change`. The status in `feature` shows only `!! inner/` (item 48)
- **AND** measured on Git 2.53.0, a `core.worktree` set in a file that a repository's `config` includes, in the global scope, or in the command scope left that repository's toplevel where it was

#### Scenario: A `.git` entry in another case (clarify Q14, Q44)

- **WHEN** a walked directory holds an entry named `.GIT`, or `.g` U+200C `it`
- **THEN** the arm refuses with refusal 2, naming it, on a case-sensitive volume and on macOS's default one alike
- **AND** measured on Git 2.53.0 on a case-sensitive volume, Git did not open `X/.GIT`, so a repository planted in `X/build/evil` directed `git status` there although `X/.GIT`'s own rules ignored `build/`

#### Scenario: An embedded bare repository

- **WHEN** a walked directory `src` holds a `HEAD` and `objects` and `refs` directories
- **THEN** the arm refuses with refusal 3, naming the canonical `src`
- **AND** with `core.bare = false` and `core.worktree = ..` in `src/config`, check the control started in `src` reports `src` as its git directory and lists the inert value from that configuration (item 6)

#### Scenario: A nested repository whose worktree is elsewhere (clarify Q40)

- **WHEN** `vendor/y/.git` is a gitfile naming a git directory whose `core.worktree` names the operated toplevel
- **THEN** the arm refuses with refusal 4, naming the canonical `vendor/y/.git`, by Git's answer to its worktree question there (clarify Q59)
- **AND** on the control check `git rev-parse --show-toplevel` in `vendor/y` answers the operated toplevel and the scoped listing shows the inert value from `y`’s configuration (item 35)

#### Scenario: A nested `.git` entry naming no directory (clarify Q29, Q39)

- **WHEN** a walked directory `vendor/bad` holds a `.git` that is an empty or `garbage` gitfile, an empty directory, a dangling symlink, or a FIFO
- **THEN** the arm refuses with refusal 1, naming the canonical `vendor/bad/.git`
- **AND** measured on Git 2.53.0, Git answered `invalid gitfile format` for the gitfile and stopped there, and passed the empty directory, the dangling symlink and the FIFO, answering the enclosing repository

#### Scenario: A visible symlink into an ignored build tree (clarify Q33)

- **WHEN** an untracked symlink `latest` that Git does not ignore names the ignored `build/`
- **THEN** the arm refuses with refusal 6, naming the canonical `latest`, and the guide's remedy is to remove it, or point it outside the checkout
- **AND** measured on Git 2.53.0, discovery through a symlink starts at its target, so `git status` in `latest` would take direction from whatever lies in `build/`

#### Scenario: A new symlink into a git directory's data (clarify Q19, Q28)

- **WHEN**, after arm, a seat creates in a walked directory a symlink `helpers` naming `.git/objects/ab/cd`, and a repository at `.git/objects/ab/.git`
- **THEN** the close refuses, naming the canonical `helpers`, a symlink refusal 6 names
- **AND** measured on Git 2.53.0, `git rev-parse --absolute-git-dir` in `helpers` answered `.git/objects/ab/.git`, found on discovery's way up from the target

#### Scenario: A nested repository Git cannot list (clarify Q39)

- **WHEN** a nested repository `vendor/ext` sets `core.repositoryformatversion = 1` and an unknown `extensions.*` key
- **THEN** the arm refuses with refusal 10, naming the repository and the question that failed, its evidence keeping Git's first diagnostic line as display text
- **AND** measured on Git 2.53.0, every question there answered `fatal: unknown repository extension found`, exit 128

#### Scenario: A relative location (clarify Q42)

- **WHEN** the engine's environment sets `GIT_CONFIG_GLOBAL=rel.cfg`, `HOME=rel`, `XDG_CONFIG_HOME=rel` or `GIT_CONFIG_GLOBAL=~/g.cfg`
- **THEN** the arm refuses with refusal 7, naming the variable and its value, before it asks Git anything
- **AND** measured on Git 2.53.0, `git status` run from a subdirectory probed `rel.cfg` there and again in the toplevel, and Git expanded no `~`

#### Scenario: An absolute location holding `~` (clarify Q106)

- **WHEN** the engine's environment sets `HOME` to the absolute `<d>/u~old`, and neither `XDG_CONFIG_HOME` nor `GIT_CONFIG_GLOBAL`
- **THEN** the arm refuses nothing on that account, and records `<d>/u~old/.config/git/config` and `<d>/u~old/.gitconfig`, present or absent
- **AND** `GIT_CONFIG_GLOBAL=~/g.cfg`, whose `~` leads, still refuses with refusal 7, as a relative value
- **AND** on the control check `git var GIT_CONFIG_GLOBAL` where available and the global row from the literal `<d>/u~old/.gitconfig` (item 71)

#### Scenario: A location with a `..` component (clarify Q42)

- **WHEN** the engine's environment sets `GIT_CONFIG_GLOBAL` to `<d>/a/../g.cfg`, or `GIT_CONFIG_SYSTEM` to `<d>/a/../s.cfg`, where `<d>/a` is a symlink to `<d>/other/deep`
- **THEN** the arm refuses with refusal 7
- **AND** measured on Git 2.53.0, `git status` read `<d>/other/g.cfg` while `git var GIT_CONFIG_GLOBAL` named `<d>/g.cfg`, and read `<d>/s.cfg` for the system value, lexically

#### Scenario: A template directory the environment names (clarify Q63)

- **WHEN** `GIT_TEMPLATE_DIR` names the absolute `tpl` in a superproject’s worktree, holding a `config` with `fixture.observation` and a mode-0644 `hooks/post-checkout`, and `lib` is uninitialized with no module store
- **THEN** the arm refuses with refusal 7, naming `GIT_TEMPLATE_DIR` and its value, before it asks Git anything, and no seat of the span runs
- **AND** it refuses so for an empty or a relative value, and beside a global `init.templateDir` naming another directory
- **AND** check the expected successful arm and clean close on `d089a694b3` for an inert edit to `tpl/hooks/post-checkout`. Verify its exact host bytes
- **AND** on a fresh control check successful initialization, the copied data in `.git/modules/lib`, the selected configuration origin and value, hooks base and child. Verify precedence over global `init.templateDir` and the variable’s absence from `git config --list --show-origin` and `git var -l` (item 52)

#### Scenario: The other variables that name direction (clarify Q63)

- **WHEN** the engine's environment sets `GIT_DIR`, `GIT_WORK_TREE`, `GIT_COMMON_DIR`, `GIT_OBJECT_DIRECTORY` or `GIT_ALTERNATE_OBJECT_DIRECTORIES`, to any value
- **THEN** the arm refuses with refusal 7, naming the variable and its value, before it asks Git anything
- **AND** on separate controls verify Git’s git directory, toplevel, common directory and configuration, object directory or alternate as applicable. Under `GIT_DIR` require the inert row from that repository’s configuration (item 53)

#### Scenario: A relative template directory (clarify Q58)

- **WHEN** the engine's global configuration sets `init.templateDir = tpl`
- **THEN** the arm refuses with refusal 8, naming the canonical global configuration file
- **AND** an absolute value, or one under `~/` with `HOME` set, arms, and its directory is recorded, present or absent
- **AND** measured on Git 2.53.0, `git init newA` read `newA/tpl`, the new repository's own directory, so a relative value names no one directory

#### Scenario: A hooks path the `:(optional)` prefix guards (clarify Q61)

- **WHEN** `.git/config` sets `core.hooksPath = :(optional).myhooks` and `.myhooks` does not exist, or the engine's command scope carries `core.hooksPath` with the prefix
- **THEN** the arm refuses with refusal 8, naming the canonical `.git/config`, or the command scope's variable, and no seat of the span runs
- **AND** it refuses so where `.myhooks` exists too
- **AND** on `d089a694b3` check the expected successful arm and clean close for creation of a mode-0644 `.myhooks/post-index-change`
- **AND** on the control compare the raw value and origin, the change in hooks selection from `.git/hooks` to `.myhooks` on creation, and the exact `post-index-change` entry under each base (item 50)

#### Scenario: A template directory the `:(optional)` prefix guards (clarify Q61)

- **WHEN** the engine's global configuration sets `init.templateDir = :(optional)/srv/tpl`, whether or not `/srv/tpl` exists
- **THEN** the arm refuses with refusal 8, naming the canonical global configuration file
- **AND** a repository's own `init.templateDir` with the prefix names nothing, and refuses nothing
- **AND** while the path is absent, check the literal relative interpretation of the whole value. Require successful creation on a fresh module control, the copied inert `hooks/post-checkout` and configuration data from that path in the worktree, and their selection from `.git/modules/lib` (item 50)

#### Scenario: An include path that begins `:(optional)` (clarify Q61)

- **WHEN** `.git/config` sets `include.path = :(optional)inc.cfg`, or `includeIf.onbranch:*.path` to that value
- **THEN** the arm refuses nothing on its account, and records `.git/:(optional)inc.cfg`, present or absent, as Git reads it, and not `.git/inc.cfg`
- **AND** a seat that creates `.git/:(optional)inc.cfg` is refused at close, naming it
- **AND** measured on Git 2.53.0, Git included `.git/:(optional)inc.cfg` in both forms

#### Scenario: An effective empty hooks path (clarify Q61, Q151)

- **WHEN** on `main` in `/repo` the only `core.hooksPath` is explicitly empty in `.git/config`
- **THEN** the plain Git control `rev-parse --git-path hooks/post-commit` answers `/post-commit` at exit 0. The arm’s `rev-parse --path-format=absolute --git-path hooks` exits 128 with empty stdout (item 94). Step 2 succeeds and step 3 stops at that question
- **AND** the pin returns `GitPinError::Arm` with `ArmRefusal::Question` at canonical `/repo`, `Route(HooksPath)` and `Failed(Code(128))`. The initial engine park carries `{"arm_refused":"/repo","cause":{"refusal":10,"question":"hooks-path","outcome":{"failed":{"code":128}},"diagnostic":"fatal: The empty string is not a valid path"}}` under item 94’s Git and locale. Step 4 never runs

#### Scenario: An empty hooks path in an inactive file (clarify Q151)

- **WHEN** instead `.git/config` includes `../tools/empty.cfg` only on branch `inactive-clarify-example` and that file holds the empty setting while on `main`
- **THEN** the same two queries both exit 0, answering `.git/hooks/post-commit` and `/repo/.git/hooks` respectively. The scoped listing omits the setting. The separate file listing contains `core.hookspath\n\0`
- **AND** in step 4 the pin returns `GitPinError::Arm` with `ArmRefusal::UnsupportedRoute` and `EmptyHooksPath` at canonical `/repo/tools/empty.cfg` (refusal 8). The initial engine park carries `{"arm_refused":"/repo/tools/empty.cfg","cause":{"refusal":8}}`

#### Scenario: Relative command includes without a file base (clarify Q156)

- **WHEN** on `main` in `/repo` the only command pair has `GIT_CONFIG_COUNT=1`, `GIT_CONFIG_KEY_0=includeIf.onbranch:inactive-clarify-example.path` and `GIT_CONFIG_VALUE_0=settings.cfg`
- **THEN** `GitDir` and `HooksPath` succeed with `/repo/.git` and `/repo/.git/hooks`. Assert the exact scoped entry `command\0command line:\0includeif.onbranch:inactive-clarify-example.path\nsettings.cfg\0`. Record no route from that value. Step 4 returns `GitPinError::Arm` with `ArmRefusal::UnsupportedRoute` and `RelativeCommandInclude` at count pair 0 (refusal 8). The initial park carries `{"arm_refused":{"variable":"GIT_CONFIG_KEY_0"},"cause":{"refusal":8}}`
- **AND** repeat with just `GIT_CONFIG_PARAMETERS` carrying `'includeIf.onbranch:inactive-clarify-example.path'='settings.cfg'`. The listing agrees and the pin and park name `GIT_CONFIG_PARAMETERS` in place of `GIT_CONFIG_KEY_0`
- **AND** replacing the key by unconditional `include.path` in either encoding gives exit 128 and empty stdout for all three independent Git controls, with no origin row (item 95). The arm stops in step 2 on its first `GitDir` query. The pin returns `GitPinError::Arm` with `ArmRefusal::Question` at `/repo`, `Route(GitDir)` and `Failed(Code(128))`. The initial park carries `{"arm_refused":"/repo","cause":{"refusal":10,"question":"git-dir","outcome":{"failed":{"code":128}},"diagnostic":"error: relative config includes must come from files"}}` under item 95’s Git and locale. No later question runs

#### Scenario: Initial parks for the configuration cases (clarify Q151, Q156)

- **WHEN** `Engine::drive` attempts each preceding hooks and command include fixture at its initial arm
- **THEN** assert exactly one ruled `RunParked` with the corresponding complete evidence and the same park on replay. There is no attempt start, seat launch, marker or `EffectIndeterminate`
- **AND** substitute actual canonical fixture paths for `/repo`. Use the independent Git control’s first stderr line for diagnostic display on the host. Assert typed causes before checking serialization. Neither Git’s wording nor a hook-file answer decides a refusal

#### Scenario: Empty location variables (clarify Q42)

- **WHEN** the engine's environment sets `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM` or `HOME` empty
- **THEN** the arm records no location for the scope an empty `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM` locates, and `/.config/git/config` and `/.gitconfig`, present or absent, for an empty `HOME`, and refuses nothing on that account
- **AND** under an empty `GIT_CONFIG_GLOBAL`, the arm's `git var GIT_CONFIG_GLOBAL` answers no value, which agrees with the record's no location (clarify Q48)

#### Scenario: `git var` answers that the global scope has no location (clarify Q48)

- **WHEN** the engine's environment sets `GIT_CONFIG_GLOBAL` empty, or sets none of `HOME`, `XDG_CONFIG_HOME` and `GIT_CONFIG_GLOBAL`, and the host's Git is 2.42 or later
- **THEN** `git var GIT_CONFIG_GLOBAL` exits 1 with nothing on standard output, and the arm takes that as Git's answer of no location, not as a failure
- **AND** the arm records no global location, compares none, and refuses nothing on that account, so a span under an unset `HOME` arms
- **AND** measured on Git 2.53.0, `git var GIT_CONFIG_GLOBAL` exited 1 with nothing on either stream in both environments, and exited 129 with a usage line for a variable Git does not know

### Requirement: An arm that refuses runs no seat

When a span's arm refuses, typed, the engine SHALL launch no seat process for that span, and the run SHALL park:

- if an effect's initial arm refuses before attempt start, the run SHALL park at once without starting the attempt.
- a sequence step's span SHALL end the step before its driver launches. Its effect has already started, and the journal refuses a park while an effect is in flight. So the refusal SHALL settle that effect `EffectIndeterminate`, its reason marked `GATE-CHANGED-TREE` and carrying the refusal's evidence, as a step's refusal at close settles it, and that settlement SHALL fold to the park (analyze Q93). Any other span that arms after its effect's start SHALL take the same path.

The park SHALL carry the typed evidence and the same location as the refusal, including a variable when that is all the refusal names (analyze Q124). This holds for decision 0164 too. When verify commits a snapshot and resynchronizes the checkout, the engine SHALL require a fresh effect arm before checking the new delta head or launching the body. The earlier arm can no longer authorize that work (analyze Q130).

A span SHALL arm unchecked only where the operated directory lies in no repository: it does not exist, or neither it nor any ancestor holds a `.git` entry or has refusal 3's bare-repository shape (clarify Q105). The arm SHALL decide that without Git and before any Git question, walking up from the operated directory as Git's discovery does: at each directory, a `.git` entry first, then the bare shape. The first bare shape it meets nearer than any `.git` entry SHALL refuse with refusal 3, naming that directory, where `d089a694b3`'s `resolve_pinned`, testing `.git` entries alone, armed the span unchecked. A bare shape beyond the nearest `.git` entry lies outside the checkout. A span that arms unchecked SHALL run as before. Every other arm SHALL record or refuse:

- Every Git question of the arm is asked in a repository. Its outcome not started SHALL refuse with refusal 10, naming the repository and the question, whatever stopped the spawn: a missing program (`ENOENT`), `EAGAIN`, `EACCES` or any other error.
- An I/O error while the arm resolves the checkout, `NotFound` included, SHALL refuse, typed, naming its path. At `d089a694b3`, `resolve_pinned` mapped such a `NotFound` to `ArmCheckoutError::Spawn`, and `arm_span_checkout` armed that span unchecked. That mapping SHALL go.

No other outcome SHALL arm a span unchecked, so the carve-out cannot widen into a seat that runs unwatched.

#### Scenario: A refused layout through `Engine::drive` (clarify Q45; ruling 1)

- **WHEN** `Engine::drive` runs a work effect over the operated linked worktree whose main worktree lies in its ignored `inner/`
- **THEN** the run parks before the seat launches, its evidence naming the canonical `inner`, and the marker the seat's command would write does not exist
- **AND** on `d089a694b3`'s code the same run launches the seat, which writes the marker

#### Scenario: A budget refusal at arm

- **WHEN** a module git directory holds more than 512 recorded entries when an effect's span arms
- **THEN** the run parks with `DirectionManifestTooLarge`, naming a path in that module, and no seat launches
- **AND** on `d089a694b3`'s code the seat ran, and the refusal came at the close

#### Scenario: A sequence step whose arm refuses (analyze Q93)

- **WHEN** a sequence's first step closes clean, and its second step's arm refuses, as where the Git program the test supplies fails the arm's route questions once the first step has run
- **THEN** no driver of the second step launches, and the sequence effect settles `EffectIndeterminate`, its reason marked `GATE-CHANGED-TREE` with the refusal's typed evidence
- **AND** the run parks, and a replay of the journal folds to that park
- **AND** a FIFO `.gitignore` that the first step's seat leaves does not reach the second step's arm: the first step's close meets it, and refuses with the typed deadline reason

#### Scenario: Verify refuses the resynchronized checkout (analyze Q130)

- **WHEN** verify's first arm succeeds, the attempt starts, snapshot and resync succeed, and only the second arm fails a route question
- **THEN** the engine launches no verify body, performs no subsequent delta-head check and settles the started effect exactly once with `EffectIndeterminate` marked `GATE-CHANGED-TREE` and the second refusal's evidence
- **AND** replay parks on that settlement without an in-flight `RunParked` event
- **AND** when both arms succeed the body runs once under the resynchronized pin and closes against that state

#### Scenario: A span outside any repository

- **WHEN** the operated directory lies in no Git repository
- **THEN** the span arms unchecked, and the seat runs as before

#### Scenario: An operated directory in a bare repository (clarify Q105)

- **WHEN** the operated directory is a bare repository `b.git`, or its subdirectory `b.git/x/y`, and no ancestor holds a `.git` entry
- **THEN** the arm refuses with refusal 3, naming the canonical `b.git`, before any Git question, and through `Engine::drive` the run parks before the seat launches
- **AND** where the operated subdirectory `r/x/y` lies beneath a bare-shaped `r/x` and the repository `r/.git`, the arm refuses with refusal 3, naming the canonical `r/x`, while the operated repository `b.git/w`, whose own `.git` stands nearer than the bare `b.git`, arms as any repository does
- **AND** on `d089a694b3` check the expected unchecked arm, actual seat launch and exact inert write at `b.git/hooks/reference-transaction`
- **AND** on controls from `b.git` and `b.git/x/y` require `b.git` as git directory, its hooks base and the mode-0644 entry there. From `r/x/y` check `r/x` and from `b.git/w` check `b.git/w/.git`. Verify discovery also takes a directory of `HEAD` and `commondir` alone (item 70)

#### Scenario: Git that cannot start in a repository (clarify Q49)

- **WHEN** the operated directory is a repository, and the arm's first Git question cannot start because the Git program the test supplies does not exist
- **THEN** the arm refuses with refusal 10, its outcome not started, naming the repository and the question, and through `Engine::drive` the run parks before the seat launches
- **AND** on `d089a694b3`'s code, by reading, that arm resolved no repository behind an existing `.git` entry and armed refused without a typed reason, and the engine launched the seat all the same

#### Scenario: A checkout that vanishes while the arm resolves it (clarify Q49)

- **WHEN** the operated repository's git directory is removed between the arm's two reads of it, so the second meets `NotFound`
- **THEN** the arm refuses, typed, naming the git directory's canonical path, and no seat launches
- **AND** on `d089a694b3`'s code that span armed unchecked

### Requirement: The close resolves every route again and refuses any change, naming the canonical path

At the span's close, the manifest SHALL be observed again by the same resolution before the close asks Git anything. That observation SHALL read no file through a symlink it does not record, and SHALL open no file that can block. Subject to the budget order below, the close SHALL refuse with `GitPinError::DirectionChanged` when any of these holds:

- a recorded object was added, removed, retyped, re-pointed or changed;
- a route resolves to another object;
- a repository came into scope;
- a directory of the walk's scope changed as `git-direction-class` refuses;
- a shape the arm refuses stands in a directory the walk enters, a new or re-pointed symlink among them.

Decision 0164's own refusals, `EntryChanged` and `NearerGit`, keep their variants and are checked first. What the data and ordinary-work requirements allow SHALL NOT refuse.

The close SHALL name the first change it finds, in this fixed order. Without Git:

1. Each repository the arm recorded: the operated one first, then the others by the canonical path of their entry, or of their git directory where they have none. Within each, compare:
   - its entry;
   - then every route component it records, by canonical path;
   - then every route resolution, by canonical path;
   - then the content walked in its git, common and hooks directories, by canonical path.

   An object two places record is compared where this order first reaches it.
2. The configuration the repositories share, by canonical path: the system, global and command-scope records, the template directories they name, and their routes.
3. Every addition found without Git, by canonical path. Complete the bounded scan below, apply the data and ordinary-work allowances and name the first remaining addition, including a newly created parent before any child (clarify Q147).
4. Every directory of the walk's scope that now stands as a symlink, by canonical path (clarify Q60).

**Changed route** (clarify Q150). Compare each route from its starting point. Only its first changed component competes in the canonical ordering. A tail that the route no longer reaches supplies no missing keys of its own. Objects also reached independently still have their own comparisons.

**Observation limits** (clarify Q148). Compare the armed records in steps 1 and 2 before charging additions. A changed record ends the comparison at its key. A limit reached while observing that key stops there with the corresponding budget error. Step 3 charges additions in canonical order under CC9 before reporting any disallowed addition. Crossing a cap ends the scan immediately with that typed error. No incomplete set is compared, no later step runs and no Git question launches. The same order applies through the pins, the engine and the box.

Then inspect each region’s index and ask `IndexStage` followed by `Ignored`, in step 1’s repository order. Stop at the first unanswered question (clarify Q154). With Git's answers:

5. Every directory of the walk's scope that stands as a directory and no longer qualifies, by canonical path.
6. Every shape the arm refuses that stands in a directory the walk enters, a new or re-pointed symlink among them, by canonical path.
7. Every repository that came into scope in a directory the walk enters, and every gitlink added or removed at a nested entry, by canonical path.

For these scenarios use MS1’s inert inputs. Verify a successful edit
on the host separately from the control’s plain Git selection and
selected content. Where steps 1–4 stop the close, require MS6’s early
stop and settlement evidence. Run no follow-up Git on a refused checkout.

#### Scenario: The first administration container is itself an addition (clarify Q147)

- **WHEN** the first linked worktree inside the checkout or the first checkout of a registered module creates both an administration container and its child, with unchanged superproject config
- **THEN** step 3 gives `DirectionChanged` at the canonical `.git/worktrees` or `.git/modules`. With an existing parent and live sibling it names the new child, as specified under ordinary work
- **AND** an eligible first external worktree and its real parent are both allowed. An unregistered module’s earlier config change still wins in step 1

#### Scenario: The external gitfile route changes at its link (round 19, analyze Q98, clarify Q150)

- **WHEN** `R = F/repo`, `R/lib/.git` holds `gitdir: ../mods/lib` and `R/mods` names `F/old` outside the checkout. The module at `F/old/lib` has no `core.worktree`, common indirection or other route to it. Prepare `F/new/lib` with the same layout. Give the two stores distinct `fixture.observation` values in their own configurations
- **AND** only `R/mods` changes to name `F/new`. Both stores remain in place and the gitfile stays identical
- **THEN** on the implementation head require `GitPins::arm_direction` to return `Ok(())` before the link moves and `verify_entry` to return `Err(GitPinError::DirectionChanged { path: R/mods })` at close. Step 1 names the first changed link itself. A tail no longer reached because that link moved is no independent change, even if its old canonical name sorts earlier
- **AND** unboxed `ContainsWork` and `AllGate` spans and the Linux boxed span each confirm the successful link change and `{"direction_changed":"<canonical R/mods>"}`. Require MS6’s exact early stop and replay
- **AND** on the control from `R/lib` check the selected git and common directories change from `F/old/lib` to `F/new/lib` and the listing gives the corresponding origin and value each time. Verify both stores and the unchanged gitfile independently (item 68 measured plain Git only)
- **AND** MS6 compares the old refusal predicted at `F/old/lib` with this one at `R/mods`. The in-tree `mods -> .git/modules` fixture instead gives refusal 6 at arm

#### Scenario: A hooks directory's route, its symlink re-pointed (clarify Q104)

- **WHEN** a span arms over a repository whose `.git/config` sets `core.hooksPath = .hk/hooks`, where the tracked symlink `.hk` names the walked directory `tools`
- **AND**, after arm, a seat re-points only `.hk`, to a walked directory `evil` that holds `hooks/post-commit`, leaving `.git/config` as it was
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `.hk`, a component of the hooks directory's route, in step 1
- **AND** it refuses so through `GitPins::verify_entry`, and in the box, where the re-point succeeds
- **AND** the same holds where `.git/hooks` is a symlink to `../.hk2/hooks` and a seat re-points only the tracked symlink `.hk2`, naming the canonical `.hk2`
- **AND** compare both old closes under MS6, including the predicted clean `.hk` close on `d089a694b3`
- **AND** on the controls check the old and new selected hooks bases and the exact mode-0644 `post-commit` at each. Confirm unchanged settings and, for `.hk2`, unchanged `.git/hooks` link bytes. Git’s absolute answer gives only the resolution (item 69)

#### Scenario: A template directory's route, its symlink re-pointed (clarify Q104)

- **WHEN** a span arms under an engine environment whose global configuration sets `init.templateDir` to the absolute `<worktree>/tl/tpl`, where the symlink `tl` in a walked directory names the walked directory `good`
- **AND** after arm a seat re-points only `tl` to a walked directory `evil` whose `tpl` holds a mode-0644 `hooks/post-checkout` and a `config` with a distinct `fixture.observation`
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `tl`, a component of the template directory's route, in step 2
- **AND** it refuses so through `GitPins::verify_entry`, and in the box, where the re-point succeeds
- **AND** record the actual `d089a694b3` close against the predicted clean close
- **AND** compare successful `git init` controls at fresh destinations before and after the link change. Require the respective template data, including the new configuration row and the exact hooks entry copied from `evil/tpl` (item 69)

#### Scenario: A held module’s included file and new hook (clarify Q110, analyze Q131, clarify Q155)

- **WHEN** a deinitialized module’s retained `.git/modules/lib/config` includes tracked `../../../tools/x.cfg` and names an existing writable absolute hooks directory `H` inside the worktree. No separate route names the initially missing `H/post-checkout`
- **AND** in separate fresh runs a seat changes `fixture.observation` in the include or creates the mode-0644 `H/post-checkout`
- **THEN** the include gives `DirectionChanged` at canonical `tools/x.cfg` in step 1. The hook gives `DirectionChanged` at canonical `H/post-checkout` in step 3. The directory itself has the same identity
- **AND** through the pins, an unboxed work seat under `Engine::drive` and the Linux box, check the successful write, host bytes and exact refusal for each. Repeat for CL5’s slashed module with both configuration spellings
- **AND** after settlement repeat each change on an independent activation control. Require the retained store, module top and own configuration origin. Verify the changed row from `tools/x.cfg` or the transition from absence to the declared bytes under the same selected `H` (item 75). Omitting the held reader must lose the exact refusal

#### Scenario: Shared configuration competes with a held hook (clarify Q155)

- **WHEN** in the preceding layout a span also edits the existing global configuration `S` recorded only in step 2
- **THEN** creating `H/post-checkout` alongside that edit gives `DirectionChanged` at canonical `S` before the addition scan
- **AND** in a fresh copy with a regular `H/post-checkout` already present at arm, editing it alongside the same shared edit gives `DirectionChanged` at canonical `H/post-checkout` before `S`. Assert both writes, exact first paths and zero close Git calls in both cases. Changing a recorded absence on a separate route still follows its own key

#### Scenario: A linked worktree's default hooks route, its symlink re-pointed (clarify Q111)

- **WHEN** a span arms over the linked worktree `feature`, whose common directory's `hooks` is an absolute symlink to `feature/.hk3/hooks`, where the tracked symlink `.hk3` names the walked directory `tools3`
- **AND**, after arm, a seat re-points only `.hk3`, to a walked directory `evil3` that holds `hooks/post-commit`
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `.hk3`, a component of the default hooks directory's route, in step 1
- **AND** it refuses so through `GitPins::verify_entry`, and in the box, where the re-point succeeds
- **AND** compare the actual `d089a694b3` result under MS6
- **AND** from `feature` on the control compare the common directory’s unchanged `hooks` link, the selected bases before and after the change and their individual entries. Check the exact inert `evil3/hooks/post-commit` after the change (item 78)

#### Scenario: The reported route made whole during a span

- **WHEN** a span arms over a checkout whose `lib/.git` holds `gitdir: ../.git/modules/lib`
- **AND**, after arm, a seat copies `.git/modules/lib` to `.git/objects/evil/lib` with the intended `core.worktree` and a distinct `fixture.observation`, creates `mods` naming `.git/objects/evil`, and rewrites `lib/.git` to `gitdir: ../mods/lib`
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `lib/.git`, the first change in step 1
- **AND** it refuses so through `GitPins::verify_entry`, and through `Engine::drive` for an unboxed `ContainsWork` seat and an unboxed `AllGate` seat, whose evidence carries `{"direction_changed": "<canonical lib/.git>"}`
- **AND** verify the host edit, one body and MS6’s early stop with zero close Git launches. On the separate control at `lib` require the copied store, intended worktree and changed configuration row with its origin
- **AND** `d089a694b3`'s code also refused this, by `lib/.git`'s digest, so it is no baseline of the reported miss

#### Scenario: A route directory re-pointed

- **WHEN**, after arm, a seat replaces `.git/modules` with a symlink to `.git/objects/evil`, which holds a copied module git directory with an inert value in `config`
- **THEN** the close refuses, naming the canonical `.git/modules`, which the operated repository's walked content reaches first

#### Scenario: A `commondir` routed through a symlink outside the checkout

- **WHEN** a module git directory's `commondir` names its common directory through a symlink in a directory outside the checkout, and after arm a seat with a container boundary re-points that symlink to a copied common directory with a distinct `fixture.observation` in `config`
- **THEN** the close refuses with `DirectionChanged`, naming the canonical symlink, a route component
- **AND** on the control from the module top check the change in common directory and the inert row’s origin and value from each store

#### Scenario: A route directory replaced by a symlink to an equal copy

- **WHEN**, after arm, a seat renames a directory on a route aside and puts in its place a symlink to an equal copy
- **THEN** the close refuses, naming the directory's canonical path, though every byte the route reaches is equal

#### Scenario: A repository comes into scope

- **WHEN**, after arm, a seat creates in a walked directory a `.git` directory, gitfile or symlink, under any name Git's discovery may open as `.git`, or the bare-repository shape
- **THEN** the close refuses, naming the new entry's canonical path

#### Scenario: A file that configuration names is changed

- **WHEN**, after arm, a seat writes the file an `include.path` names, or adds or changes an entry in the `core.hooksPath` directory
- **THEN** the close refuses, naming that file

#### Scenario: A component before a resolution, a change before an addition (clarify Q16, Q22)

- **WHEN**, after arm, a seat re-points a symlink on a route recorded at arm, and also creates a new repository `src/new/.git`
- **THEN** the close names the canonical symlink: a route's components come before its resolution, and every change before any addition

#### Scenario: A directory that leaves the walk (clarify Q19)

- **WHEN**, after arm, a seat adds a walked, untracked directory `scratch/` to `.gitignore`, and creates a repository in it
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `scratch`, though its own walk no longer enters `scratch`

#### Scenario: A change found without Git comes before any Git question (clarify Q22)

- **WHEN**, after arm, a seat writes a new file into `.git/info/`, and leaves a FIFO `.gitignore` in a walked directory
- **THEN** the close refuses, naming the new file, and runs no Git

#### Scenario: A scope directory replaced by a symlink, beside a FIFO `.gitignore` (clarify Q60)

- **WHEN**, after arm, a seat moves a tracked `sub/` aside, puts in its place a symlink to `.git/objects/evil`, which holds a repository, and leaves a FIFO named `.gitignore` in a walked directory
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `sub`, in step 4, and runs no Git
- **AND** where the seat removed `sub` instead, the removal refuses nothing, the close asks its questions, and it refuses with the typed deadline reason once the ignored listing reaches the deadline

#### Scenario: A repository's own configuration before the shared configuration (clarify Q37)

- **WHEN**, after arm, a seat changes both `.git/config` and the global `$HOME/.gitconfig` of the engine's environment
- **THEN** the close names the canonical `.git/config`, in step 1, before step 2's shared configuration

### Requirement: The close asks Git only after the comparison, and every Git question has a deadline

Besides the arm's check against Git, the arm and the close SHALL ask Git two questions of each repository with a region (`git-direction-class`), and no others. They SHALL be asked through the engine's pinned invocation (decision 0164), with that repository's git, common and worktree directories:

- its index's gitlinks and tracked paths;
- the paths Git ignores in its worktree, an empty ignored directory included.

Both SHALL run under the engine's scrubbed environment with every pin of decision 0164 ruling 4, `core.hooksPath=/dev/null` included, and never as the arm's route questions run (analyze Q86).

These are data that ordinary work changes, so the close SHALL ask them afresh, and only once steps 1 to 4 of the close's order found no change (clarify Q60). By then every recorded route, and the walked content of every git, common, hooks and template directory, has compared clean, and no directory of the walk's scope stands as a symlink. It SHALL ask nothing of a repository the arm did not record. Before either question of a repository, at arm and at close, its index SHALL be held to a regular file or absent; inspection of any other kind SHALL give `NonRegularIndex`, naming that canonical index, before either data question launches (analyze Q125). At arm this is refusal 10. An inspection I/O error keeps its own cause.

Every Git process the arm or the close runs SHALL have a deadline of 120 seconds, the same everywhere. The namespace box's build runs only decision 0164’s independent and include-aware common-file listings, each under the same deadline (`git-direction-box`, analyze Q80, Q118).

- **The value** SHALL be a constant, not an operator's setting. A test that needs a shorter one SHALL pass it through a closure seam (decision 0071 ruling 2), and another test SHALL pin the constant.
- **At the deadline,** Git and every process it started SHALL be killed and reaped. The observation SHALL refuse, typed, naming the repository's canonical toplevel and the question, and the first question to reach the deadline SHALL end the observation.
- **The outcome.** Every Git question of this class SHALL end in one outcome of a closed set, matched exhaustively:
  - answered;
  - failed, with its exit status or the signal that ended it, and Git's first diagnostic line kept as display text;
  - deadline reached;
  - not started;
  - unsettled: its tree could not be proven gone once it ended (analyze Q87).
- **The answer.** A question SHALL answer by its exit status, never by Git's text: zero; and for `git var` alone, 1 with nothing on standard output, which is Git's answer that the variable it was asked has no value. Any other status, or a signal, SHALL be failed.
- **The decision.** Brokkr SHALL decide by the outcome and never by Git's text, which Git translates and changes between versions. Every outcome but answered SHALL refuse, typed, naming the repository and the question.
- **A whole answer (analyze Q88, Q90).** Brokkr SHALL read each answer whole. A read error, an incomplete last record, or an answer over 64 MiB SHALL refuse, and no answer SHALL be read as a shorter one. An answer that exits 0 but does not parse into the typed report SHALL refuse: an unknown origin, an unparsable version, an incomplete record, or a line of no known form. Measured, this repository's index question answered 574,541 bytes for 5,329 entries, so 100,000 paths take about 11 MiB.

**At close** (clarify Q154). For an unanswered data question, the pin SHALL return `GitPinError::CloseQuestion` carrying the region’s canonical toplevel, `IndexStage` or `Ignored`, the typed failure and any first diagnostic line for display. This includes launch, process, deadline, settlement, read, bound and parse failures. Stop before any later question, region or engine read. Keep pre-launch index inspection distinct (CC10).

#### Scenario: A FIFO at an include path (clarify Q2)

- **WHEN**, after arm, a seat replaces the file an `include.path` in `.git/config` names with a FIFO
- **THEN** the close refuses with `DirectionChanged`, naming that path, and runs no Git
- **AND** measured on Git 2.53.0, `git ls-files --stage` blocks on such a FIFO until a 3-second timeout kills it

#### Scenario: A FIFO in place of the index (clarify Q2)

- **WHEN**, after arm, a seat replaces `.git/index` with a FIFO
- **THEN** the close refuses with `NonRegularIndex` naming the canonical `.git/index`, and runs no Git
- **AND** a FIFO already present at arm gives refusal 10 with that same typed precondition. Neither data question runs. The test counts zero launches of each and pins the journal evidence below (analyze Q125)

#### Scenario: A FIFO `.gitignore` (clarify Q2)

- **WHEN** a seat creates a FIFO named `.gitignore` at the operated toplevel after arm
- **THEN** in the operated region `IndexStage` succeeds, then `Ignored` reaches the short test deadline. Kill and reap the tree. Assert `CloseQuestion` with the canonical operated toplevel, `Ignored` and `Deadline`, and CC10’s settlement
- **AND** measured on Git 2.53.0, the ignored listing blocks on such a file even with `core.excludesFile=/dev/null`

#### Scenario: A failed listing after successful index inspection (clarify Q154)

- **WHEN** a seat leaves the three bytes `bad` in the operated repository’s previously valid regular index
- **THEN** inspection accepts its kind. The pinned stage listing exits 128 with empty stdout (item 99). Assert `CloseQuestion` with the canonical operated toplevel, `IndexStage` and `Failed(Code(128))`. The close never launches `Ignored`. CC10 preserves the failure
- **AND** repeat with the invalid file in an initialized module only. Both operated questions succeed. The next `IndexStage` failure names the module’s canonical toplevel. No subsequent question runs

#### Scenario: A FIFO left before a span arms (clarify Q2)

- **WHEN** a FIFO `.gitignore` is at the operated toplevel when a span arms
- **THEN** the arm refuses with the typed deadline reason, and no seat of the span runs

#### Scenario: A large ordinary layout stays within the deadline (clarify Q24)

- **WHEN** a checkout whose index holds 100,000 paths in 10,000 directories, beside an ignored build tree of 100,000 files, arms and closes
- **THEN** every Git question finishes within the deadline, and the test prints each question's duration
- **AND** measured on this host with Git 2.53.0 and a warm cache, the two questions took 0.044 and 0.19 seconds

#### Scenario: Each submodule answers for its own region (clarify Q33)

- **WHEN** a checkout with 24 initialized submodules arms and closes
- **THEN** the arm and the close ask the two questions of the operated repository and then of each submodule, and the test prints their durations
- **AND** measured on this host with Git 2.53.0, warm, the 48 questions took 0.11 seconds together

#### Scenario: Why the close asks Git afresh (clarify Q2)

- **WHEN**, after arm, a seat places a repository in an ignored `target/sub` and stages it with `git add -f target/sub`
- **THEN** the close's own listing sees the new gitlink, enters `target`, and refuses, naming the canonical `target/sub/.git`
- **AND** a build that clones a repository into an ignored `build/_deps/x-src` during the span closes clean

### Requirement: The arm checks its record against Git's own report

At arm, the manifest SHALL ask the host's Git, for every repository with a region:

- its git directory, common directory and worktree;
- its hooks directory;
- its configuration files, with their scopes, origins and keys;
- its alternates.

Once per arm, where `git version` reports 2.42 or later, it SHALL also ask `git var GIT_CONFIG_GLOBAL` for the global locations. Its answer of no value SHALL mean that the global scope has no location (clarify Q48). On an older Git it SHALL record the locations git-config(1) documents, and its evidence SHALL say the question went unasked.

It SHALL ask as the operator's plain Git would run there:

- from the directory holding the repository's `.git` entry, with `GIT_CEILING_DIRECTORIES` naming that directory's parent, so discovery stops at that entry;
- under the engine's environment, keeping of the variables whose names begin `GIT_` exactly the location variables and the command scope;
- with the ownership trust of the span's boundary;
- with the program-running keys of decision 0164 ruling 4 pinned off, except `core.hooksPath`, which is a question asked;
- only through commands that run no hook: `git rev-parse`, `git config`, `git var`, `git version`, `git count-objects` and `git worktree list`.

Git reads the arm's `-c` pins after the command scope's variables, so a program key the command scope sets does not run at arm (measured on Git 2.53.0; design DD8). The pins SHALL hold no route key, so every `command line:` route key the listing gives is the command scope's.

Each answer SHALL be read in the framing Git gives it (analyze Q89, measured on Git 2.53.0):

- each `git rev-parse` directory answer by a process of its own, read as its standard output less one final newline, so a newline in a path is kept (decision 0164 ruling 3);
- the configuration listings, `git worktree list --porcelain` and the two `ls-files` questions with `-z`;
- `git count-objects -v` and `git version`, which take no `-z`, by line, an alternate decoded from Git's C quoting;
- `git var`, by line, which refusal 7's newline form keeps unambiguous.

Each entry's scope SHALL be one of the five Git prints: `system`, `global`, `local`, `worktree` and `command` (measured on Git 2.53.0). Any other is an answer the arm cannot read, refusal 10. An entry of the scope `worktree` refuses with decision 0164's `WorktreeConfigEnabled`, as the requirement on refusals states (clarify Q115).

**Configuration framing** (analyze Q123). Each entry SHALL consist of a nonempty key terminated by NUL for a bare key, or a key, LF, value and NUL for an explicit value. Only the first LF is structural. A scoped answer prefixes each entry with scope and NUL. A scoped answer with origins also places origin and NUL between scope and entry. File-only listings have neither prefix. Missing fields or terminators SHALL refuse as malformed.

Its configuration question SHALL list the keys of each recorded configuration file that is a regular file by that file alone, with their raw values, and the command scope's keys by their origin `command line:` (clarify Q61). A listing of the repository's configuration would omit the keys of a file whose include's condition does not hold at arm. A listing of resolved values would hide a value the `:(optional)` prefix guards, since Git gives none while the path after it is absent.

It SHALL name the variable that carries each command-scope key (analyze Q91). Git lists the pairs first, in order, then `GIT_CONFIG_PARAMETERS`'s entries, then the arm's pins, each key with its section and name lower-cased and its subsection as written. So the first `GIT_CONFIG_COUNT` such entries are the pairs, each checked against its `GIT_CONFIG_KEY_<n>` in that form, and a mismatch is an answer the arm cannot read. The rest are `GIT_CONFIG_PARAMETERS`'s.

It SHALL list such a file by its canonical path, and SHALL ask nothing of any other recorded location, which names no keys (clarify Q64):

- an absent one, by its own path or behind a dangling symlink, which Git skips;
- a directory, a socket or a FIFO, on which Git's own reading fails or blocks. Where Git reads one at arm, the route questions refuse with refusal 10. An inactive include of one is recorded by its type, and arms;
- a character device, such as `GIT_CONFIG_GLOBAL=/dev/null` or `GIT_CONFIG_SYSTEM=/dev/null`, whose bytes Git reads, `/dev/null`'s as empty;
- an unreadable location, whose `lstat` or `open` fails with `EACCES`, as a mode-000 `~/.gitconfig` or a `config` beneath a directory without search permission. Git skips it as a global location. It fails on it as an include that applies, where the route questions refuse with refusal 10. It SHALL be recorded as unreadable at its canonical form. A location whose `lstat` or `open` fails with any other error SHALL refuse, typed (clarify Q69).

Each is recorded by its type, so a seat that puts anything else there is refused at close.

The destinations SHALL be exactly these answers:

- of each repository's route questions, about that repository's own direction: its git, common and worktree directories, its hooks directory, each configuration file it reports reading, by its `file:` origin, and each alternate;
- of `git var GIT_CONFIG_GLOBAL`, each global location it names.

`git worktree list` SHALL be asked once on a complete arm, of the operated repository alone and only for refusal 5 (clarify Q50, analyze Q100). The worktrees it names are no destinations, and none is recorded for being named:

- one inside the checkout, other than the operated toplevel, refuses with refusal 5;
- an entry that is itself a git or common directory in scope names no worktree, and an operated linked worktree whose main entry is so, not marked `bare`, refuses with refusal 5 (clarify Q54);
- whatever the list names, an operated linked worktree whose common directory's `config` sets `core.worktree` refuses with refusal 5, found by the arm's configuration question (clarify Q57);
- one outside the checkout is item 5's, among them an operated linked worktree's main worktree and every sibling;
- a linked worktree's administration directory under the common directory's `worktrees/` is recorded with the walked common directory, whatever its worktree. Its `gitdir` bytes are compared at close. Resolve its external target at arm for refusal 5 and prune eligibility only. Check a newly added administration directory separately under the ordinary-work rule (analyze Q135).

Every destination SHALL be one the manifest records, wherever it lies, or the arm refuses with refusal 9. The manifest MAY record more than Git reports, and SHALL NOT record less. The arm SHALL ask a held repository none of these questions: it records one by its own resolution, and a path that resolves inside a worktree outside the checkout is item 5's. A held module git directory's own configuration files, and a template directory's, SHALL be listed by the configuration question, from the operated repository's entry directory, as that repository's own files are. That listing reads no include, and needs no repository of the file's own (clarify Q110, measured on Git 2.53.0). The close SHALL ask Git for no route.

The arm SHALL observe first and decide after (decision 0071 ruling 10). It records the manifest and parses Git's answers at the edge into a typed report (ruling 3). Then one function that does no I/O decides refusal 9 from the destinations the manifest records and that report (clarify Q52).

#### Scenario: A bare key and an empty value in each listing (analyze Q123)

- **WHEN** Git emits `extensions.worktreeconfig\0` or `extensions.worktreeconfig\n\0` in file-only, scope-only or scope-and-origin output
- **THEN** each reader preserves a bare key in the first case and an explicit empty value in the second, with their respective enabled and disabled decisions
- **AND** `k.name\none\ntwo\0` preserves `one\ntwo` as one value, and a truncated prefix or unterminated final record gives refusal 10 at arm

#### Scenario: Worktree listings with many regions (analyze Q136)

- **WHEN** a complete arm observes the operated repository, a nested clone and several submodules
- **THEN** it asks `git worktree list --porcelain -z` once at the operated repository and zero times elsewhere, and close asks it zero times

#### Scenario: A resolver that misses a route (clarify Q52)

- **WHEN** the deciding function is given Git's report from an arm over the corpus's include layout, and the destinations that arm's manifest records without the included file
- **THEN** it refuses with refusal 9, naming the included file's canonical path
- **AND** a compiling mutation that makes the function return without comparing makes that test fail
- **AND** an arm that meets refusal 9 parks the run before the seat launches, by the one path every arm refusal takes, which the other refusals' `Engine::drive` tests bind

#### Scenario: Worktrees `git worktree list` names outside the checkout (clarify Q50)

- **WHEN** the operated repository is the linked worktree `/w/feature`, whose main worktree is `/repo`, and a sibling linked worktree is `/w/other`
- **THEN** the arm refuses neither with refusal 9 nor with refusal 5, and records neither `/repo` nor `/w/other` as a worktree
- **AND** the administration directories of `feature` and `other` are recorded with the walked common directory `/repo/.git`, so a seat's change to `other`'s `gitdir` is refused at close, naming it

#### Scenario: Configuration in the operator's home

- **WHEN** the global configuration the engine's environment presents names a hooks directory in that home, and a container-boundary seat, which shares the container user's files, writes a hook there
- **THEN** the arm recorded that directory, and the close refuses, naming the hook
- **AND** an operator who edits their own global configuration during a span sees the same refusal, naming the file

#### Scenario: A Git older than 2.42 (clarify Q8)

- **WHEN** `git version` reports a Git older than 2.42
- **THEN** the arm asks no `git var GIT_CONFIG_GLOBAL`, records the global locations git-config(1) documents for the engine's environment, says so in its evidence, and refuses nothing on that account

#### Scenario: Configuration Git rejects (clarify Q8)

- **WHEN** a nested repository's `config` is malformed when a span arms
- **THEN** Git's route question there fails, and the arm refuses with refusal 10, naming that repository and the question
- **AND** an operator who needs such a repository in the checkout keeps it outside the walk, in a directory Git ignores

#### Scenario: Discovery bounded at the entry (clarify Q8)

- **WHEN** the arm asks its question of a nested repository whose `.git` names a directory Git cannot use
- **THEN** the question fails, and never answers with the enclosing repository's directories

#### Scenario: A sibling linked worktree with a relative hooks path (clarify Q29)

- **WHEN** the common directory's `config` sets `core.hooksPath = .githooks`, and a sibling linked worktree lies outside the checkout
- **THEN** the arm records `.githooks` in the operated worktree, and asks nothing of the sibling's administration directory, which is held and recorded with the common directory
- **AND** measured on Git 2.53.0, `git rev-parse --git-path hooks` answered `.githooks` in both worktrees

#### Scenario: The variables the arm keeps (clarify Q30, Q63)

- **WHEN** the engine's process environment sets `GIT_INDEX_FILE`, `GIT_EXEC_PATH`, `GIT_CONFIG_COUNT` with its pairs, and `GIT_CONFIG_PARAMETERS`, as a commit's hook inherits the first two from Git
- **THEN** the arm's questions run with the command scope's variables, and without `GIT_INDEX_FILE` and `GIT_EXEC_PATH`, and the arm refuses nothing on their account
- **AND** where it also sets `GIT_DIR` or `GIT_WORK_TREE`, the arm refuses with refusal 7 before it asks Git anything
- **AND** one test pins the exact set of `GIT_` variables the arm keeps, and the six it refuses

#### Scenario: Recorded configuration files that are absent (clarify Q64)

- **WHEN** neither global location exists, an `include.path` names an absent file, `GIT_CONFIG_SYSTEM` names another, or `~/.gitconfig` is a symlink to an absent `dotfiles/gitconfig`
- **THEN** the arm asks Git for none of their keys, records each as absent at its canonical form, and refuses nothing on their account
- **AND** measured on Git 2.53.0, `git config --file <absent> --list` exited 128, while Git's own reading skipped an absent location and a dangling symlink

#### Scenario: A global location that is `/dev/null` (clarify Q64)

- **WHEN** the engine's environment sets `GIT_CONFIG_GLOBAL=/dev/null`
- **THEN** the arm records that location as a character device, asks Git for none of its keys, and arms
- **AND** `git var GIT_CONFIG_GLOBAL` names `/dev/null`, which the record holds, so refusal 9 does not apply
- **AND** measured on Git 2.53.0, Git read `/dev/null` as empty, and `git config --file /dev/null --list` exited 0 with nothing
- **AND** the test asserts that the arm's record holds a character device at the canonical `/dev/null`, so the mutation that records no character device fails it, as refusal 9 then does too (analyze Q99)

#### Scenario: A system location that is `/dev/null` (analyze Q99)

- **WHEN** the engine's environment sets `GIT_CONFIG_SYSTEM=/dev/null`
- **THEN** the arm records that location as a character device, asks Git for none of its keys, and arms
- **AND** the test asserts that record directly, since no destination Git reports names it: under the mutation that records no character device, the assertion fails

#### Scenario: An answer the arm cannot read (analyze Q88)

- **WHEN** a route question exits 0, and its answer carries an origin the arm does not know, such as `blob:`, or `git version` prints a line with no version the arm can parse
- **THEN** the arm refuses with refusal 10, naming the repository, the question and the answer's shape, and no seat runs

#### Scenario: An answer read short (analyze Q90)

- **WHEN** reading a question's standard output fails, or the output ends inside a record, or it passes the answer bound
- **THEN** the arm refuses with refusal 10, naming the repository and the question, and reads no prefix as the answer
- **AND** the large layout's index question, at 100,000 paths, is read whole, and the test asserts that count

#### Scenario: A directory, a socket or a FIFO where Git reads configuration (clarify Q64)

- **WHEN** `GIT_CONFIG_GLOBAL`, or an `include.path` whose include applies, names a directory, a socket or a FIFO
- **THEN** the arm asks Git for none of its keys, its route question for the repository fails or reaches its deadline, and it refuses with refusal 10, and no seat runs
- **AND** measured on Git 2.53.0, every command there exited 128 for a directory or a socket, and blocked on a FIFO until a 3-second `timeout` killed it

#### Scenario: A directory, a socket or a FIFO an inactive include names (clarify Q64)

- **WHEN** `.git/config` sets `includeIf.onbranch:feat/**.path` to a directory, a socket or a FIFO while HEAD names `main`
- **THEN** the arm records it by its type, asks Git for none of its keys, and arms
- **AND** a seat that puts a regular file there is refused at close, naming it
- **AND** measured on Git 2.53.0, `git status` exited 0 on `main`

#### Scenario: An unreadable global location (clarify Q69, Q107)

- **WHEN** the engine's environment sets `HOME` to `/h`, `/h/.gitconfig` is a regular file at mode 000 with a distinct `fixture.observation`, and `/h/.config/git` is a directory at mode 000 holding a `config` with another value
- **THEN** the arm records `Unreadable` at `/h/.gitconfig`, the file's own canonical path, and at `/h/.config/git`, the canonical form of `/h/.config/git/config`: the directory without search permission (clarify Q107). It asks Git for neither's keys, and arms
- **AND** the test asserts the arm's record directly: `Unreadable` at exactly those two paths (analyze Q77)
- **AND** a seat that removes the file by `rm`, or makes it readable, is refused at close, naming `/h/.gitconfig`
- **AND** a seat that makes the directory searchable, alone or before removing it with `rm -r`, is refused at close, naming `/h/.config/git`
- **AND** under the mutation that records an unreadable location as absent, the record assertion fails and the file's removal closes clean, so the test fails
- **AND** on the control require status success and both reported global locations where supported. Neither inert row appears while unreadable. Restore access independently and require the corresponding file origin and value (item 60)

#### Scenario: An include loop (clarify Q70)

- **WHEN** `.git/config` sets `includeIf.onbranch:feat/**.path = a.cfg` while HEAD names `main`, and `.git/a.cfg` sets `include.path = d/../a.cfg`, where `.git/d` is a directory and only the operated repository supplies listing roots
- **THEN** the arm lists `.git/a.cfg` once for the base `.git`, since the pair of its canonical path and the base directory as the kernel resolves it repeats, and the arm arms
- **AND** the test counts the configuration-file questions through the `ask_with` seam, and asserts that one listing of `.git/a.cfg` (analyze Q78)
- **AND** under the mutation that keys the pair on spelled text, each round reserves one new entry, the arm refuses with refusal 11 when the single owner’s 512 slots are exhausted (clarify Q141), and both assertions fail; the test's timeout guards only against a hang
- **AND** where `include.path = a.cfg` is set too, Git's route questions fail, and the arm refuses with refusal 10
- **AND** measured on Git 2.53.0, `git status` exited 0 while the include was inactive. Once it was active, every command failed with `exceeded maximum include depth (10)`, exit 128

### Requirement: Data Git writes in ordinary work is skipped by its name, a symlink included

The walk SHALL skip the following data names relative to the root of a git or common directory. Only explicitly listed subpaths match below that root.

- **the directories** `objects/` (except its `info/alternates`), `refs/`, `logs/`, `rr-cache/`, `sequencer/`, `rebase-merge/`, `rebase-apply/`, `lfs/objects/`, `lfs/tmp/` and `fsmonitor--daemon/`;
- **the files** `packed-refs`, `index`, `HEAD`, `ORIG_HEAD`, `COMMIT_EDITMSG`, `AUTO_MERGE`, `FETCH_HEAD`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `SQUASH_MSG`, `shallow`, `gc.pid`, `gc.log`, `info/refs` and the socket `fsmonitor--daemon.ipc`;
- every file whose name begins `MERGE_`, `REBASE_`, `BISECT_` or `sharedindex.`;
- every `*.lock` file.

An entry with one of those names that is a symlink SHALL be recorded by its link, and, where its target is a directory, that directory by its identity in its own right. Its target SHALL NOT be walked, except that a symlinked `objects` keeps what `objects` keeps in place, its target's `info/alternates` (clarify Q55). A directory SHALL never match a file's name on the list, nor a file a directory's. `info/grafts` is not data: no ordinary Git command writes it.

**First use of LFS** (clarify Q143). The parent `lfs` remains recorded by presence. When absent at arm, its creation as a real directory with at least one real data directory named `objects` or `tmp` SHALL be allowed. Skip data beneath those real children as usual. Judge every other direct child as a separate addition, including a link or file using either data name. Creating only an empty parent, changing its kind, introducing a parent link or removing a recorded parent gets no allowance. An independent route at or below it always retains its check.

The object directories in scope SHALL be each git or common directory's `objects`, wherever a symlink there leads, and every directory an alternates file in scope names, recursively. Each one's `info/alternates` SHALL be recorded, present or absent, with its route, and with the route and identity of every directory it names. The rest of each is data. An alternates file behind a symlinked `objects` SHALL count against the budget of the git directory holding the link, as it would in place.

#### Scenario: A git-new-workdir checkout (round 19, adversarial finding 2 and correctness finding 1)

- **WHEN** a git-new-workdir checkout arms; its `.git` holds symlinks to the original repository's `config`, `refs`, `logs/refs`, `objects`, `info`, `hooks`, `packed-refs`, `remotes` and `rr-cache`
- **AND** the object store holds at least 600 loose objects and a pack over 1 MiB, and an ordinary `git add` and `git commit` run in it
- **THEN** the arm records `objects`, `refs` and `packed-refs` by their links, and the two directories' identities, without walking them
- **AND** no budget refuses, and the close is clean

#### Scenario: First and subsequent LFS adds (clarify Q143)

- **WHEN** a real global LFS filter stages a new payload, once starting without `.git/lfs` and once with a populated store
- **THEN** a fresh real `lfs` with a new object under real `objects` and optionally a real `tmp` closes clean, as does a new object in the existing store. The next arm records the parent
- **AND** in separate runs adding `lfs/extra` alongside this data refuses with `DirectionChanged` naming the canonical `.git/lfs/extra` in both layouts. An edit to an existing `extra` also refuses there
- **AND** creating only an empty `lfs` or introducing it as a link refuses at `.git/lfs`. Introducing `tmp` as a link beside real `objects` refuses at `.git/lfs/tmp`. A configured absent route at `lfs` that becomes present still refuses in step 1 or 2

#### Scenario: A real object directory (analyze Q138)

- **WHEN** an ordinary `objects/` directory contains loose objects, packs and `info/alternates`
- **THEN** among the store's contents the arm records only the alternates file and its route, including absence if missing. Object writes close clean and a changed alternates file refuses naming it

#### Scenario: An Android `repo` checkout

- **WHEN** a `repo` project checkout arms in the classic form, its `.git` symlinking `objects` through `.repo/projects/` to `.repo/project-objects/`, and `refs`, `logs`, `packed-refs`, `shallow`, `config`, `hooks` and `info` besides, or in the current form, its `.git` a symlink to `.repo/projects/<project>.git`
- **AND** it holds the same object store, and a commit runs in it
- **THEN** the close is clean

#### Scenario: A symlinked data name re-pointed

- **WHEN**, after arm, a seat re-points the `objects` symlink of such a checkout
- **THEN** the close refuses, naming the canonical `objects` symlink

#### Scenario: Ordinary state written in data (clarify Q13, Q26)

- **WHEN** rerere records a resolution in `rr-cache/`, `git fetch --deepen 1` rewrites `shallow`, `git pack-refs` rewrites the file a symlinked `packed-refs` names, or a commit under `core.splitIndex = true` writes `sharedindex.<hex>`
- **THEN** the close is clean

#### Scenario: Git's built-in FSMonitor (clarify Q26)

- **WHEN** a repository sets `core.fsmonitor = true`, and a seat's `git status` starts Git's built-in daemon on a host whose Git has one
- **THEN** the close is clean, though the git directory holds `fsmonitor--daemon.ipc` and `fsmonitor--daemon/cookies/`, and the daemon ends with the attempt's tree before the close
- **AND** these names rest on reading Git's source, and macOS CI measures them

#### Scenario: Grafts and alternates written (clarify Q13)

- **WHEN**, after arm, a seat writes `info/grafts`, or an `objects/info/alternates` naming a directory in the worktree
- **THEN** the close refuses, naming the canonical file

#### Scenario: Alternates behind a symlinked `objects` (clarify Q55)

- **WHEN** a git-new-workdir checkout arms over a clone made with `--reference` to a mirror, so that its `.git/objects` is a symlink to the clone's `objects`, whose `info/alternates` names the mirror's object directory
- **THEN** the arm records the link, its target's identity, its target's `info/alternates`, and the mirror's object directory by route and identity, and walks none of the store's objects
- **AND** refusal 9 finds the alternate Git reports recorded, and the arm refuses nothing on that account
- **AND** a seat that appends an object directory through `.git/objects/info/alternates`, or creates that file where none was, is refused at close, naming the canonical alternates file in the clone's `objects/info/`
- **AND** the same holds in both `repo` forms, whose `objects` leads to `.repo/project-objects/`
- **AND** measured on Git 2.53.0, `git count-objects -v` in the checkout reported the mirror's alternate through the symlink, and an alternate appended through `.git/objects/info/alternates` made an object stored only there readable

### Requirement: Ordinary Git work, and a new linked worktree outside the checkout, close clean

Beside data, the close SHALL allow only:

- a recorded regular file rewritten with the bytes and executable bit it had, whatever its inode, and a recorded symlink rewritten with the link it had;
- a changed gitlink object id, for a nested `.git` entry and git directory that are otherwise unchanged;
- a new linked-worktree administration directory under the operated repository's `worktrees/` that holds nothing but data, its `commondir` and its `gitdir`, whose `commondir` resolves to the operated repository's common directory, and whose `gitdir` names a gitfile that lies outside the checkout and resolves back to it, a relative `gitdir` resolving from the administration directory (clarify Q68); and `worktrees/` itself, where it is new and holds only such directories;
- the removal of a linked-worktree administration directory that `git worktree prune`, and so `git gc`, removes: one with no `locked` file, whose `gitdir` was absent or empty at arm, or named a path that did not exist at arm. The real `worktrees/` directory itself MAY disappear only when all its arm-time children are removed administration directories satisfying that same predicate. This includes an initially empty directory. Any other child blocks the parent allowance. The allowance never covers a replacement or excuses a separately recorded route (analyze Q121).

Every other added or removed repository, gitlink at a nested entry, or worktree administration directory SHALL refuse. A linked worktree a seat adds inside the checkout SHALL refuse, even where Git ignores the containing directory. Step 3 names the first disallowed addition under the rule above (clarify Q147).

A seat's initialization of a submodule SHALL refuse at close, where its boundary lets it run; in the namespace box it fails (`git-direction-box`, clarify Q56):

- **What it writes.** It adds the submodule's `url` and `active` to the superproject's recorded `config`. It also makes a module git directory whose `config` and hooks the seat's process wrote, from which the operator's next `git status` in the superproject takes direction.
- **Why it is not allowed.** Allowing it would need the close to judge that content harmless: a rule for one shape, which the class declines.
- **The guide** SHALL name this cost and its remedy: before the run, the operator runs `git submodule update --init --recursive` for every submodule a commission needs. After that, `git submodule update`, with `--init` and `--recursive` too, closes clean. A submodule whose own `config` enables `extensions.worktreeConfig` refuses at arm instead, and the guide SHALL name that remedy too: in the submodule, `git sparse-checkout disable`, then `git config --unset extensions.worktreeConfig` (clarify Q115, Q117).

#### Scenario: A worktree added outside the checkout

- **WHEN** an unboxed seat runs `git worktree add ../other`
- **THEN** the close is clean

#### Scenario: A worktree added inside the checkout (clarify Q35)

- **WHEN** a seat runs `git worktree add wt2` inside the worktree, or `git worktree add build/wt` where `.gitignore` names `build/`
- **THEN** for absolute worktree paths, with no `worktrees/` at arm, `DirectionChanged` names the canonical `.git/worktrees`. Beside an existing live external sibling it names `.git/worktrees/wt2` or `.git/worktrees/wt` respectively. Each refusal precedes any Git question (clarify Q147)
- **AND** on the control check selection of `wt2/.githooks` and its declared inert child under the relative setting. Check `git worktree list` names `build/wt` while the operated status shows only `!! build/` (item 29)

#### Scenario: A worktree added with relative paths (clarify Q68)

- **WHEN** the engine's global configuration sets `worktree.useRelativePaths = true`, and an unboxed seat runs `git worktree add ../o`, the repository's first relative worktree
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `.git/config`, which Git rewrote to set `extensions.relativeWorktrees`: a cost the guide names with its remedy
- **AND** where the operator added one relative worktree before the run, a seat's `git worktree add ../o2` closes clean. Its administration directory's `gitdir`, `../../../../o2/.git`, resolves from the administration directory to the gitfile that points back
- **AND** measured on Git 2.53.0, the first relative add raised `core.repositoryformatversion` to 1 and added `extensions.relativeWorktrees = true`. A second relative add, and an absolute one after it, left `.git/config` unchanged

#### Scenario: A submodule's commit moves

- **WHEN** a submodule's checked-out commit changes and the superproject commits the gitlink
- **THEN** the close is clean

#### Scenario: A registered module without a store (clarify Q147)

- **WHEN** the operator ran `git submodule init lib` before arm and the seat’s `git submodule update lib` creates `.git/modules/lib` and `lib/.git` without changing the registered config
- **THEN** the close refuses without Git in step 3. Through the pins and in the box it gives `DirectionChanged` at the canonical `.git/modules` when that parent is new, or `.git/modules/lib` beside an existing initialized sibling
- **AND** the tests verify both new entries and unchanged config bytes in each fixture

#### Scenario: A submodule the operator had not initialized (clarify Q56)

- **WHEN** an unboxed seat runs `git submodule update --init` for a gitlink `lib` the operator left uninitialized
- **THEN** the close refuses with `DirectionChanged`, naming the canonical `.git/config`, which step 1 reaches before additions under `.git/modules`, and the run parks: a cost the guide names, with its remedy
- **AND** measured on Git 2.53.0, the command added a `submodule "lib"` section with `active` and `url` to `.git/config`, made `.git/modules/lib` with Git's template hooks and `core.worktree`, and wrote `lib/.git`
- **AND** on a separate creation control verify the new module selects `.git/modules/lib` and lists the inert value from its `config` (item 47)
- **AND** in the namespace box the command fails, since `git submodule init` cannot write the read-only `config` (`git-direction-box`)

#### Scenario: Submodules the operator initialized (clarify Q56)

- **WHEN** the operator initialized every submodule before the run, and a seat's build step runs `git submodule update --init --recursive`
- **THEN** the close is clean
- **AND** measured on Git 2.53.0, the command left `.git/config` and `lib/.git` as they were, inode included, and rewrote `.git/modules/lib/config` with the bytes it had, under a new inode, where that `config` set `core.worktree`

#### Scenario: A sparse checkout the operator undid before the run (clarify Q117)

- **WHEN** the operator ran `git sparse-checkout disable` and then `git config --unset extensions.worktreeConfig` in the submodule `lib` before the run, and a seat runs `git submodule update`, then `git submodule update --init --recursive`
- **THEN** the arm succeeds and both updates close clean with the same config bytes and executable bit
- **AND** where the operator ran neither, the arm refuses before any seat runs (clarify Q115), so no seat's first update meets its rewrite of the module's `config` with new bytes
- **AND** on Git 2.53.0, with no update between `sparse-checkout set d1` and the remedy, `core.worktree` is absent in `.git/modules/lib/config` and each later update preserves its inode. With one update before the remedy the key remains and each later update replaces the inode (analyze Q132)

#### Scenario: `git gc` prunes a stale worktree (clarify Q29)

- **WHEN** the worktree of `.git/worktrees/gone` lay outside the checkout and did not exist at arm, and a seat's `git gc` prunes `gone`
- **THEN** the close is clean, and a seat that removes the administration directory of a worktree that exists is still refused, naming it
- **AND** in the namespace box the directory stays, since the box pins its leaves, and the close is clean too (`git-direction-box`, analyze Q75)

#### Scenario: The final stale worktree and its parent (analyze Q121, Q135)

- **WHEN** unboxed `git -c gc.worktreePruneExpire=now gc` prunes the sole stale entry `gone`
- **THEN** the host loses both `gone` and `worktrees/` and the close is clean. With a live sibling only `gone` disappears and the close is clean
- **AND** removal of the parent with a live, locked or unrelated entry at arm refuses naming the canonical parent. Replacing it by a symlink refuses too
- **AND** a still-present administration file with changed `gitdir` bytes refuses naming the file, while disappearance of an external sibling worktree alone leaves those bytes unchanged and closes clean

#### Scenario: An included file rewritten with the bytes it had (clarify Q23)

- **WHEN** `git config -f tools/git.config core.editor vi` rewrites an included file with the value it already held, or `git config user.name` does so through a git-new-workdir checkout's `config` symlink
- **THEN** the close is clean, though each file has a new inode
- **AND** a value that differs is refused, naming the canonical path of the file that changed

### Requirement: Every record counts against a named budget, and a budget refuses typed

Each of the following SHALL have its own budget of 512 recorded entries and 8 MiB hashed, with 1 MiB per file:

- each git directory in scope: the operated repository's git and common directories, each module git directory, each linked-worktree administration directory, and each nested repository's git directory;
- each hooks or template directory in scope that lies outside every git directory (clarify Q58);
- each repository in scope, for its records outside every git and hooks directory: its entry, its routes' components and resolutions, its hooks directories' routes among them (clarify Q104), the files its configuration names, and the routes of the directories its alternates name;
- the configuration the repositories share, together: the global and system locations, the files the command scope includes, the files any of them includes, and their routes, the routes of the template directories they name among them (clarify Q104).

A budget exceeded SHALL refuse the arm with refusal 11, as `DirectionManifestTooLarge`, `DirectionManifestBytesTooLarge` or `DirectionEntryTooLarge`, naming the path. A symlinked data name SHALL count one entry and no bytes, and the alternates file behind a symlinked `objects` counts as it would in place. Membership in walk scope alone SHALL count against no budget (clarify Q145). The walk SHALL enter each directory once, by its canonical path, and open nothing that can block, so its time and the scope the arm keeps grow linearly with the directories present. A seat that floods the worktree with directories slows its own close, and SHALL NOT make it pass.

**Ownership of include charges** (clarify Q141). A regular file’s listing costs one entry for each distinct pair of canonical file and kernel-resolved base, with no second byte charge. Use all readers after propagation, including readers through inactive includes. Charge `SharedConfig` if any reader is shared or a template, otherwise the first held module’s `GitDir` by canonical path, otherwise the first reading `Repository` by canonical path. A held module’s own files remain its git directory’s content. A template’s own files keep their content budget, even when `SharedConfig` pays for their listings. Apply the same priority to deduplicated include files and route components outside separately owned content. Distinct routes remain recorded. Each canonical regular file costs one record entry and its bytes once. Neither reader arrival nor the comparison key chooses the payer.

Count records before listing charges, then charge listings in canonical (file, base) order per owner. The first charge beyond a limit names its canonical path. Bound pending discovery by the combined capacities of the possible owners, with the per-file cap enforced before reading. Final checks still apply separately to every owner. A pending listing cannot consume another reader’s final allocation or trigger refusal against a provisional owner.

**At close** (clarify Q148). Reapply the same caps per owner, retaining the armed listing charges without relisting. Charge each surviving record once at its current size and charge each addition once. Respect the comparison order in CC4. An overflow keeps `DirectionManifestTooLarge`, `DirectionManifestBytesTooLarge` or `DirectionEntryTooLarge` with the offending path and limit. CC10 preserves the existing close evidence.

#### Scenario: Owners in the held slashed module (clarify Q152)

- **WHEN** CL5’s two `vendor/lib` fixtures arm with `G = R/.git`, module root `M` and no competing reader
- **THEN** `GitDir(G)` pays for `G/modules` and `G/modules/vendor`. `GitDir(M)` pays for the module root, its content, the configuration link if present, its regular target, the included `R/tools/x.cfg` and both listing pairs. Charge each regular file’s bytes once. Neither a prefix nor the linked file’s parent becomes a module
- **AND** the hooks route outside the git directories belongs to `Repository(M)` and the content under `H` to `HooksOrTemplate(H)`. Deduplicate shared components. No listing is charged for `config.worktree` when absent. Check the same owners and no additional listings on a clean close

#### Scenario: Convergent includes with one entry left (clarify Q141)

- **WHEN** the held and inactive global includes of Q126 converge on `z/a.cfg`, which includes `z/b.cfg` selecting a template, both files lie outside separately budgeted content, and these are the final two listing keys in the shared budget
- **AND** the fixture accounts for 508 shared entries excluding those two file records and listings but including every other charge, and 511 entries in the held module. All byte counts are below their limits. The directory `z` already contributes its one component record
- **THEN** visiting either root first, including propagating the shared reader after visiting `b.cfg`, lists each pair once. Shared pays two file entries, the sum of the two file lengths and two listing entries. Totals are 512 shared and 511 held. Both arms succeed and record the template
- **AND** with one extra earlier shared entry, both orders still list each pair once. The `a.cfg` listing fills slot 512 and `b.cfg` crosses the limit. Both arms give refusal 11, `DirectionManifestTooLarge { limit: 512, path: <canonical z/b.cfg> }`. Neither charges the module for either file or listing

#### Scenario: A post-arm flood and an earlier config change (clarify Q148)

- **WHEN** a single repository arms with 510 charges in its git directory including any listings charged there, an existing `info` and no `info/flood`, and a seat creates the real `info/flood` and 520 small files `entry-000` through `entry-519` in reverse order
- **THEN** step 3 charges the directory as 511 and `entry-000` as 512. The pins give `DirectionManifestTooLarge { limit: 512, path: <canonical .git/info/flood/entry-001> }` before reporting an addition
- **AND** with the same flood and a same-length change to the operated `.git/config` in a fresh span, step 1 gives `DirectionChanged` at that canonical config. Neither close runs Git. The engine carries the exact evidence below

#### Scenario: Many submodules

- **WHEN** a checkout with 24 initialized submodules, one with a slashed name, arms, commits and closes
- **THEN** the arm and the close are clean

#### Scenario: A flood of includes (clarify Q11)

- **WHEN** a configuration file of the global scope includes more than 512 files
- **THEN** the arm refuses with `DirectionManifestTooLarge`, naming a path among them, and a repository whose own configuration does so refuses against its own budget

#### Scenario: A flood of directories (clarify Q25)

- **WHEN**, after arm, a seat creates 2,048 empty directories, four entry budgets' worth, in a walked directory
- **THEN** the close walks them, records none of them, and is clean

#### Scenario: A sparse file

- **WHEN** a recorded file is a 1 TiB sparse file
- **THEN** the arm refuses with `DirectionEntryTooLarge`, on the file's size and before a byte is read

### Requirement: Every refusal is typed and names its canonical path or offending variable

Every refusal at arm, at close or at the box's build SHALL be typed (decision 0071 rulings 3 and 8). Its evidence SHALL carry the same location. Refusal 7 and command-scope refusal 8 name the variable itself, with no path or value in the structured evidence. A file-origin refusal 8 still names its file. Every filesystem location SHALL use the one canonical path function. Tests SHALL match variants and exact locations. Compute the canonical path by the following rules.

- for an existing object, its path with every symlink resolved and every `..` resolved against the directory actually reached;
- for a symlink, its parent's canonical path joined with its own name, so the refusal names the link and not its target;
- for an absent path, the canonical path of the deepest ancestor that exists on its resolution, joined with the first component that does not, which is what a seat must create;
- for a path beneath a directory without search permission, that directory: the canonical path of the deepest ancestor the resolution can search, joined with the next component, which is what a seat must change. The route ends there with an unreadable step (clarify Q107).

A refusal that names a question SHALL name it from a closed set.

#### Scenario: A macOS temporary directory

- **WHEN** `refuse_primary_commondir` refuses a directory under macOS's `/var/folders`, a symlink to `/private/var/folders`
- **THEN** the refusal names `/private/var/folders/…/commondir`, and `pins_public_entry_points_cover_bare_expected_dirs_and_commondir_refusals` expects that canonical path

#### Scenario: Evidence and refusal agree

- **WHEN** a close refuses on a nested route, or an arm refuses a shape
- **THEN** the evidence's path or variable equals the location in the refusal

#### Scenario: No file names the refused value (analyze Q124)

- **WHEN** `GIT_DIR` is set to the empty string
- **THEN** before filesystem access the engine parks with `{"arm_refused":{"variable":"GIT_DIR"},"cause":{"refusal":7}}`
- **AND** for the separate refusal 8 case with `GIT_CONFIG_KEY_0=core.hooksPath` and `GIT_CONFIG_VALUE_0=:(optional)h` the evidence is `{"arm_refused":{"variable":"GIT_CONFIG_KEY_0"},"cause":{"refusal":8}}`
- **AND** the same refusal carried by `GIT_CONFIG_PARAMETERS` names that variable with the same cause

#### Scenario: The index precondition has no process outcome (analyze Q125)

- **WHEN** inspection observes a FIFO at the canonical `/repo/.git/index` during arm
- **THEN** the evidence is `{"arm_refused":"/repo/.git/index","cause":{"refusal":10,"precondition":"non-regular-index"}}`, with no question, errno, diagnostic or exit status

#### Scenario: The seat leaves a FIFO index (clarify Q149)

- **WHEN** the index was regular at arm and an unboxed work seat replaces it with a FIFO at the canonical `/repo/.git/index` during its effect
- **THEN** the pin returns `GitPinError::NonRegularIndex` at that path. The close launches neither data question. It reports the inspection without a process outcome
- **AND** in a quiet `Engine::drive` fixture with one body launch, one `EffectIndeterminate` carries exactly `GATE-CHANGED-TREE {"non_regular_index":"/repo/.git/index"}` as its reason. The subsequent `RunParked` has reason `GATE-CHANGED-TREE`, ruled cause and evidence `{"non_regular_index":"/repo/.git/index"}`. There is no effect success. Replay yields the same park
- **AND** with the FIFO already present at the initial arm, one ruled `RunParked` carries the preceding `arm_refused` evidence. Replay gives the same park. There is no attempt start, body launch, data question or `EffectIndeterminate`. Neither case includes a question, errno, diagnostic or exit status

#### Scenario: A close question survives settlement and replay (clarify Q154)

- **WHEN** a quiet work effect under `Engine::drive` arms successfully at canonical `/repo` and its one body leaves CC5’s FIFO `.gitignore` in the operated root or the invalid regular index in a separate run
- **THEN** the FIFO case has exactly one close launch of each data question, in order, and a reaped tree. The complete evidence is `{"close_question":"/repo","cause":{"question":"ignored","outcome":"deadline"}}`
- **AND** the index case has one close launch of `IndexStage` and zero of `Ignored`. Under item 99’s Git and locale the evidence is `{"close_question":"/repo","cause":{"question":"index-stage","outcome":{"failed":{"code":128}},"diagnostic":"fatal: /repo/.git/index: index file smaller than expected"}}`. Substitute the fixture paths and the independently observed first line as in CC2
- **AND** in each run, one `EffectIndeterminate` has reason `GATE-CHANGED-TREE`, one space and that compact JSON. The subsequent ruled `RunParked` carries reason `GATE-CHANGED-TREE` and the identical structured evidence. Assert no success, generic unreadable evidence or numbered arm refusal. Replay parks on the same evidence without another Git call
- **AND** the same FIFO already present at initial arm gives `{"arm_refused":"/repo","cause":{"refusal":10,"question":"ignored","outcome":"deadline"}}` with no start, launch of a body or settlement. An inspection failure before either data question retains Q149’s evidence

#### Scenario: Evidence for a close that cannot finish scanning additions (clarify Q148)

- **WHEN** the two 520-file cases above run under `Engine::drive` with a quiet work seat and canonical toplevel `/repo`
- **THEN** the flood alone gives `{"direction_manifest_too_large":"/repo/.git/info/flood/entry-001"}` and the combined case gives `{"direction_changed":"/repo/.git/config"}`
- **AND** for each, exactly one `EffectIndeterminate` has reason `GATE-CHANGED-TREE`, one space and that compact JSON. The ruled `RunParked` carries that marker and the identical structured evidence. Neither case emits `arm_refused` or an effect success. Replay parks on the same defect

#### Scenario: A location beneath a directory without search permission (clarify Q107)

- **WHEN** a recorded configuration location is `/h/.config/git/config`, and `/h/.config/git` is a directory at mode 000
- **THEN** its canonical form is `/h/.config/git`, made by the one function, and its route ends with an unreadable step there
- **AND** a route of any other kind that meets such a directory refuses at arm, typed, naming it
- **AND** measured on Linux, `lstat` of `/h/.config/git` answered a directory of mode 0, and `lstat` of `/h/.config/git/config` failed with `EACCES`

#### Scenario: An absent path behind a missing directory (clarify Q15)

- **WHEN** an `include.path` names `tools/cfg/git.config`, `tools` exists and `tools/cfg` does not
- **THEN** the manifest records `<canonical tools>/cfg` as absent, and a seat that creates `tools/cfg/git.config` is refused, naming `<canonical tools>/cfg`

#### Scenario: An absent path behind a dangling symlink (clarify Q15, Q22)

- **WHEN** an `include.path` in the global configuration names `conf/git.config` beside it, `conf` is a symlink to `/opt/conf`, and `/opt` exists but `/opt/conf` does not
- **THEN** the manifest records `conf` by its link, and `/opt/conf`, the route's next component, as absent
- **AND** a seat that creates `/opt/conf/git.config` is refused, naming `/opt/conf`

### Requirement: An unboxed seat's close check is defence in depth

A seat without a boundary SHALL receive the same arm and close checks, the same refusals, and the same park before launch, as a boxed seat. Under the operator's ruling of 2026-12-18 that seat is already the operator. A finding against its check is defence in depth, rated Medium at most, and only a boxed seat's reach is a security hold.

#### Scenario: The same refusal unboxed

- **WHEN** an unboxed seat makes any change the close refuses for a boxed seat
- **THEN** the same typed refusal parks its run, with the same evidence

### Requirement: Git's routes are resolved once

Brokkr SHALL resolve each of the following with one resolver:

- a `.git` entry and a gitfile;
- a `commondir`;
- a linked worktree's back-pointers;
- every configuration-named path, every alternates file and every `core.worktree` value (analyze Q84);
- every configuration location of the engine's environment.

The pins, the direction manifest, the arm's refusals and the namespace box SHALL all consume that resolver's typed result (decision 0071 ruling 5). One function SHALL make every canonical path a refusal names. Within a git directory, one reader SHALL read a small file, and one constructor SHALL make an I/O failure. One parser SHALL parse the index's gitlinks for the hands and the runtime. The nested walk SHALL map each error it meets by its variant, with no wildcard arm that decides the error (rulings 2 and 8).

#### Scenario: One home for each rule

- **WHEN** this change lands
- **THEN** each of these has one home:
  - the three parses of a gitfile's target, in `resolve_nested_git`, `observe_gitfile_target` and `is_back_pointing_worktree`;
  - the two `read_small_file` functions;
  - `entry_io` beside `observe_error`;
  - the gitlink parsers of `git/nested.rs` and `engine/worktree.rs`;
  - the block `bind_nested_entry` repeats for a git and a common directory, which goes with the box's nested mounts (design DD12).
- **AND** `bind_worktree_relative`, and the import that renames `self_bind_parent_chain_parts` to another function's name, are gone

#### Scenario: Typed walk errors

- **WHEN** the nested walk meets a `SnapshotError`
- **THEN** it maps each variant to its own `GitPinError`, and `nested_git_paths` has no `other =>` arm

## Provenance

- `2026-12-19-1088-git-direction-routes` — folded 2026-12-21
