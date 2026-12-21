# git-direction-class Specification

## Purpose
Define which Git paths determine repository direction and which ordinary layouts every span must support across the available boundaries.

## Requirements

### Requirement: Git's routes to a repository's direction are one class

A repository's direction SHALL be what Git takes from the filesystem to decide, for that repository, which git directory, common directory and worktree it uses, which configuration files it reads, which hooks directory it runs hooks from, and which object directories it reads. For a repository Git creates, it SHALL also be the template directory whose content Git copies into the new git directory, its `config` and hooks included (clarify Q58). Git copies that content as written, a symlink by its link, so each entry takes a git directory's meaning only in each copy, from where the copy stands (clarify Q114). A route SHALL be every filesystem object Git traverses or reads to reach any of these:

- the `.git` entry where its discovery stops;
- every component of every path it resolves on the way: each directory by its identity, and each symlink by its link, with what the link names as the route's next component;
- every file whose bytes name the next step: a gitfile, a `commondir` file, an `objects/info/alternates` file, and a configuration file that sets `core.worktree`, `core.hooksPath`, `include.path`, `includeIf.<condition>.path` or `init.templateDir`.

A relative value in a file that names the next step SHALL resolve from a base that the path Git read the file by fixes, as the kernel resolves the result (clarify Q65):

- an include's base is the directory of the path Git opened the including file by;
- a gitfile's, the directory holding the `.git` entry;
- a `commondir`'s, the git directory;
- an alternates entry's, the object directory that holds `info/alternates`;
- an administration directory's `gitdir` resolves against that directory when assessing worktree location and prune eligibility at arm. Compare the file’s bytes at close. The external worktree route is outside the manifest (clarify Q68, analyze Q135).
- a `core.worktree` value's, the git directory, which Git enters before it applies the value (analyze Q84).

Where the file is reached through a symlink, the base SHALL be taken where the link stands, never where its target lies. A file Git reads by two such paths SHALL be resolved from each, and each pair of a file and its base once, keyed on the file's canonical path and the base directory as the kernel resolves it, so an include loop ends (clarify Q70).

The class SHALL be the routes of every repository in scope and everything they reach. It SHALL be closed in two ways, and never by a list of direction files:

- **Recorded and refused.** Each span's arm records every route and everything it reaches. At the span's close, before any engine read, any change refuses, typed, naming the canonical path (`git-direction-close-check`). Only the data Git writes in ordinary work is exempt, by name.
- **Refused by default.** The class holds a shape by these general rules alone, and adds no rule for any one shape. A shape that gives Git a route the general rules cannot hold refuses the arm, typed, naming the canonical path or the offending environment variable (analyze Q124), and no seat runs over it. Those shapes are exactly the refusals `git-direction-close-check` lists. Every other shape is supported by the general rules, and the commission's ordinary layouts are the floor the measurement tests. The checkout SHALL mean the operated repository's toplevel and every git or common directory in scope.

These examples use the independent inert controls of MS1–MS2. Plain Git
selects a location on a separate copy. Check configuration by ordered
scope, origin, key and value, and a named child by its own filesystem
record there. The proposal keeps the original Git 2.53.0 observations.

#### Scenario: A gitfile's route through an in-worktree symlink (round 19, adversarial finding 1)

- **WHEN** a submodule's `lib/.git` holds `gitdir: ../mods/lib`, and `mods` is a symlink in the worktree naming `.git/modules`
- **THEN** `mods`, by its link, and `.git/modules` are components of the submodule's route
- **AND** the arm refuses the layout, typed, naming the canonical `mods`: a symlink in a walked directory that names a directory inside a git directory, which no ordinary layout needs
- **AND** measured on Git 2.53.0, a plain `git status` in the superproject opens `lib/../mods/lib/HEAD`, so Git takes that route

#### Scenario: `commondir` is one step, not a chain

- **WHEN** a git directory's `commondir` names a second directory whose own `commondir` names a third
- **THEN** the route ends at the second, which is the common directory in the class, and the third is not on it
- **AND** measured on Git 2.53.0, `git rev-parse --git-common-dir` answers the second

#### Scenario: Configuration names routes

- **WHEN** the repository's own configuration sets `include.path = ../tools/git.config` and `core.hooksPath = .githooks`, a relative hooks path that only a repository with a region reads (clarify Q110)
- **THEN** `tools/git.config`, and the `.githooks` directory with every entry in it, are in the class
- **AND** each relative path resolves as Git resolves it: an include from the directory of the path Git opened the including file by, a hooks path from the worktree's toplevel
- **AND** from the toplevel and a subdirectory check the included `fixture.observation` and its file origin, the same selected hooks directory and the bytes and mode of its `post-index-change` (proposal items 2–5)

#### Scenario: A file a condition may include

- **WHEN** a configuration file sets `includeIf.onbranch:feat/**.path`, or `includeIf` with any other condition
- **THEN** the file it names is in the class whatever the condition answers, and so is every file that file includes in turn
- **AND** check the inactive include key and its origin. Only the matching branch adds the included file’s row with its distinct inert value (items 4, 43)

#### Scenario: A relative include in a file reached through a symlink (clarify Q65)

- **WHEN** `.git/config` includes `../conf/main.cfg`, a symlink to `../vendor/main.cfg` that sets `includeIf.onbranch:feat/**.path = feat.cfg`, while HEAD names `main`
- **THEN** `conf/feat.cfg` is in the class, present or absent, found from the directory of the path Git opened `main.cfg` by, and `vendor/feat.cfg` is on no route
- **AND** a seat that writes `conf/feat.cfg` and switches HEAD to `feat/x` is refused at close, naming the canonical `conf/feat.cfg`
- **AND** on the control after `git switch -c feat/x` require the value and origin from `conf/feat.cfg` and no row from `vendor/feat.cfg` (item 55)

#### Scenario: The worktree a configuration names

- **WHEN** a module git directory's configuration sets `core.worktree = ../../../lib`
- **THEN** that path, resolved against the git directory, is a route, and every directory on it is a component in the class

#### Scenario: A module's worktree route through a symlink (analyze Q84)

- **WHEN** a tracked symlink `w` names the toplevel, the module git directory of `lib` sets `core.worktree = ../../../w/lib` and `core.hooksPath = .hk`, and after arm a seat re-points only `w` to `alt`, which holds `lib/.hk/post-commit`
- **THEN** `w`, by its link, is a component of the module's worktree route, and the close refuses, naming the canonical `w`, though the module's `config` and `lib/.git` are unchanged
- **AND** from `lib` check the change of toplevel from `lib` to `alt/lib`, each selected `.hk` base and its own `post-commit` entry. Require the exact new bytes at `alt/lib/.hk/post-commit` (item 62)
- **AND** measured on Git 2.53.0, under a symlinked `.git/modules` naming a directory at another depth, the module's `core.worktree = ../../../lib` led from where its git directory lies, and every command in `lib` failed

#### Scenario: A template directory a configuration names (clarify Q58)

- **WHEN** the engine’s global configuration sets `init.templateDir` to the absolute `tpl` in a superproject’s worktree, holding a `config` with `fixture.observation` and a mode-0644 `hooks/post-checkout`
- **AND** the superproject’s submodule `lib` is uninitialized and its store is absent
- **THEN** `tpl` and every entry in it are in the class. Changing `tpl/config` or adding an inert file under `tpl/hooks` refuses at close, naming the changed file
- **AND** on the control require successful `git submodule update --init`, a new `.git/modules/lib`, the copied configuration data and its new origin, the selected hooks directory and the exact copied `post-checkout` (item 49)
- **AND** measured on Git 2.53.0, the same key set only in the superproject's `.git/config` was not honoured

### Requirement: Configuration is every scope Git reads under the engine's environment, present or absent

Configuration SHALL mean, under the engine's environment:

- every configuration file Git reads for a repository with a region: its local file; its worktree file, where its own `config` enables `extensions.worktreeConfig`, which refuses the arm in every repository the arm records (`git-direction-close-check`, decision 0164, clarify Q115); the system and global files; and every file the command scope includes;
- every configuration file Git reads for a repository only once it activates or creates one (clarify Q110): a held module git directory's own `config` and `config.worktree`, which Git reads once it activates the module, as the operator's `git submodule update --init` does, the second where the first sets `extensions.worktreeConfig`, which refuses the arm (clarify Q116); and a template directory's `config` and `config.worktree`, which Git copies into every repository it creates as that repository's own. Both files are listed wherever each is a regular file, which may record more than Git reads. A repository Git creates may enable the extension itself, as `git clone --sparse` does, and then reads the `config.worktree` its template gave it (measured on Git 2.53.0; design DD23);
- every file an include key in a recorded configuration file names, whatever its condition answers, recursively;
- every location of the global scope, whether or not a file is there: the file `GIT_CONFIG_GLOBAL` names, or else `$XDG_CONFIG_HOME/git/config` (or `$HOME/.config/git/config`) and `$HOME/.gitconfig`, as git-config(1) documents them;
- the location `GIT_CONFIG_SYSTEM` names, where the environment sets it to a non-empty value, whether or not a file is there and whatever `GIT_CONFIG_NOSYSTEM` holds.

The engine's environment SHALL be the Git the engine runs and its process environment:

- `HOME`, `XDG_CONFIG_HOME`, `GIT_CONFIG_GLOBAL`, `GIT_CONFIG_SYSTEM` and `GIT_CONFIG_NOSYSTEM`;
- the command scope it carries: `GIT_CONFIG_COUNT` with each `GIT_CONFIG_KEY_<n>` and `GIT_CONFIG_VALUE_<n>` below it, and `GIT_CONFIG_PARAMETERS`;
- every variable whose name does not begin `GIT_`.

No other variable whose name begins `GIT_` is part of it. Six such variables name where Git takes a repository's direction besides configuration: `GIT_DIR`, `GIT_WORK_TREE`, `GIT_COMMON_DIR`, `GIT_OBJECT_DIRECTORY`, `GIT_ALTERNATE_OBJECT_DIRECTORIES` and `GIT_TEMPLATE_DIR`. The operator's plain Git under any of them takes direction the class does not resolve, so the process environment Brokkr runs under SHALL refuse the arm where it sets one, to any value (`git-direction-close-check`, refusal 7, clarify Q63). That environment SHALL be judged before the arm reduces it to the engine's environment, which keeps none of the six (clarify Q72). Every other `GIT_` variable names configuration recorded here, or no direction (item 4).

Each of `HOME`, `XDG_CONFIG_HOME`, `GIT_CONFIG_GLOBAL` and `GIT_CONFIG_SYSTEM` that the environment sets to a non-empty value SHALL be an absolute path with no `.` or `..` component and no newline, or the arm refuses. `git var` prints each global location on a line of its own, so a newline in one could not be told from two locations (analyze Q89). An empty or unset value SHALL name what Git names:

- an empty `GIT_CONFIG_GLOBAL` or `GIT_CONFIG_SYSTEM` names no location for its scope;
- an empty `XDG_CONFIG_HOME` is read as unset;
- an empty `HOME` gives `/.config/git/config` and `/.gitconfig`;
- an unset `HOME` gives no `$HOME` location, so the global scope then has the file `GIT_CONFIG_GLOBAL` names where that is set, or else `$XDG_CONFIG_HOME/git/config` where `XDG_CONFIG_HOME` is set, and otherwise no location at all.

The environment's own values, and the installation's own system location where no file is there, are outside the class (item 4).

**Command includes** (clarify Q156). An include whose own origin is `command line:` SHALL name an absolute path or a path under `~/` with `HOME` set. A relative value has no including file. If Git lists it while inactive, refusal 8 names the variable. If Git rejects it during discovery, refusal 10 names that question. A file reached from the command scope provides its own base for further includes (CC2).

**Multiple readers** (analyze Q126). A listed file at a given base SHALL inherit the union of all its readers along every include chain, whatever the conditions and discovery order. This applies transitively to descendants already visited. A shared reader makes `init.templateDir` effective. A held module, template or shared reader makes a relative hooks path refuse. The restrictions on a template's own files apply to the files copied from the template. An absolute include reached from one still resolves relative includes at its own base.

A template directory SHALL be a directory named by an `init.templateDir` of the configuration the repositories share (clarify Q58). That configuration is the system, global and command scopes, and every file they include, whatever its condition. Git reads the key from those scopes alone when it creates a repository: a repository's own `init.templateDir` names nothing. A template directory whose value is absolute, or under `~/` with `HOME` set, SHALL be in the class, present or absent, wherever it lies, with its route from the path the value spells, every component and its resolution, and walked whole where the route resolves (clarify Q104). Re-pointing only a symlink on that path moves the template Git copies, while the value is unchanged (measured on Git 2.53.0). A bare key leaves the installation default available. An explicit empty value disables copying. Neither supplies a configured path (clarify Q146). An explicit nonempty value in any other form, a relative one among them, refuses the arm (`git-direction-close-check`, refusal 8). A template's own configuration files are configuration of every repository Git creates (clarify Q110). Git reads a relative include there from each new git directory, so such an include SHALL refuse the arm (refusal 8). So SHALL a `core.worktree` there, whatever its value, which Git makes the toplevel of every repository `git init` or `git clone` creates (measured on Git 2.53.0). A template's walk SHALL record its content where it lies, taking no name as data, and SHALL follow no symlink in it, recording each by its link alone (clarify Q114). Of that content, an entry that names the next step from each new git directory SHALL refuse the arm (refusal 8), naming the entry: a symlink at any depth beneath the directory the route resolves to, and at its root a `commondir`, an `objects/info/alternates`, or an entry named `modules` or `worktrees`, whatever its type. Git copies each as written, so a relative one resolves from each new git directory, and each, relative or absolute, names in each copy a common directory, object directories, a store, configuration or repositories in scope that the template's walk does not record (measured on Git 2.53.0). A directory, a regular file and a special file there are held by the general rules, and a `gitdir` at the root names nothing. A symlink on the template directory's route is a route component, as above. The installation's own templates, which no configuration names, are outside the class (item 4).

A hooks directory SHALL be the default hooks directory of each repository in scope, `<common directory>/hooks`, which Git takes in a linked worktree too (clarify Q111), and every directory a `core.hooksPath` value names in a recorded configuration file, whatever the condition of the include that names the file (clarify Q61). Git takes a `core.hooksPath` from a conditionally included file once its condition holds, and an `onbranch:` condition follows HEAD, which ordinary work changes. A value that is absolute, or under `~/` with `HOME` set, names that path. A relative one names the path it gives beneath the toplevel of each repository with a region that reads it, as Git resolves it. A relative one that a repository with no region reads SHALL refuse the arm instead (refusal 8, clarify Q110): one in the shared configuration, which every repository Git creates or activates reads, or in a held module's or a template's configuration, or in a file one of them includes. Git resolves it beneath a worktree it places only when it creates or activates that repository, and data chooses that worktree: the index and `.gitmodules` place a held module's, and the URL `.gitmodules` names fills a new module's (measured on Git 2.53.0). Each such directory SHALL be in the class, present or absent, wherever it lies, with its route, every component and its resolution, and walked whole where the route resolves (clarify Q104). The route starts at the path Git spells: an absolute value as written, a `~/` one beneath `HOME`, a relative one beneath the canonical toplevel of each repository that reads it, and a default hooks directory at `<common directory>/hooks`, so a symlinked `hooks` continues the route through its link. Re-pointing only a symlink on that path can move the selected hooks directory while every configured value stays fixed (item 69). A value in any other form, including an explicit empty one, SHALL refuse the arm. An unanswered hooks directory question gives refusal 10 before the raw value can give refusal 8 (CC2, clarify Q151).

Git reads a `:(optional)` prefix on `core.hooksPath` and `init.templateDir` as a condition on the existence of the path after it (clarify Q61). While that path is absent, Git takes the default hooks directory for the first. For the second, it reads the value whole as a path relative to where it creates a repository. A `core.hooksPath` value, or an `init.templateDir` of the shared configuration, that carries the prefix SHALL refuse the arm (refusal 8), and no rule SHALL hold its condition. An include key and `core.worktree` read the prefix as part of a literal path, and the class holds them as written.

#### Scenario: A bare shared template key (clarify Q146)

- **WHEN** the only template setting in the isolated global file is a bare `templateDir` under `[init]`
- **THEN** the setting file stays recorded and the span arms with no configured template directory from that key
- **AND** the installation templates used by `git init` are outside the class under item 4. A separate configured template route stays in the record even if a bare key also occurs

#### Scenario: An empty template value names none (analyze Q76)

- **WHEN** the engine's global configuration sets `init.templateDir` to an empty value
- **THEN** the arm records no template directory on its account, refuses nothing, and arms
- **AND** measured on Git 2.53.0, under an empty value Git copied nothing into a repository it created, the installation's templates included

#### Scenario: A global configuration location with no file (clarify Q1)

- **WHEN** the engine's environment sets `HOME` to `/h`, sets neither `XDG_CONFIG_HOME` nor `GIT_CONFIG_GLOBAL`, and neither `/h/.gitconfig` nor `/h/.config/git/config` exists
- **THEN** both locations are in the class, as absent
- **AND** confirm the two absent probes in the Linux census. On the control create `/h/.gitconfig` and check the new global row with that file’s origin and inert value (item 10)

#### Scenario: The global scope under an unset `HOME` (clarify Q48)

- **WHEN** the engine's environment sets none of `HOME`, `XDG_CONFIG_HOME` and `GIT_CONFIG_GLOBAL`
- **THEN** the global scope has no location, and the arm records none and refuses nothing on that account
- **AND** where `XDG_CONFIG_HOME` is set to `/x` and `HOME` is not, its one location is `/x/git/config`, present or absent
- **AND** check no global location in the first case. With XDG alone, check the single location and the new global row from `/x/git/config` after creation (item 44)

#### Scenario: A system location the environment moves (clarify Q38, Q43)

- **WHEN** the engine's environment sets `GIT_CONFIG_SYSTEM` to an absent file in the worktree, under any `GIT_CONFIG_NOSYSTEM` or none
- **THEN** that location is in the class, as absent, and a seat that creates a file there is refused at close, naming it
- **AND** check `git var GIT_CONFIG_SYSTEM` and the created file’s system row under `GIT_CONFIG_NOSYSTEM` of `0`, `false` or empty. Under `1` Git skips that row and the arm still holds the location (items 32, 39)

#### Scenario: A system location with no file (clarify Q1)

- **WHEN** the engine's environment sets no `GIT_CONFIG_SYSTEM`, no file is at the installation's own system location, and a container-boundary seat creates one there
- **THEN** no refusal of this class follows, under item 4: a seat that can write the installation's prefix can replace the Git the operator runs, and a namespace-boxed seat cannot write it

#### Scenario: Configuration under another environment (clarify Q17)

- **WHEN** the engine runs with `HOME=/srv/brokkr`, and the operator's own shell runs Git with `HOME=/home/op`
- **THEN** `/srv/brokkr/.gitconfig` and `/srv/brokkr/.config/git/config` are the global locations in the class, and `/home/op/.gitconfig` is outside it, under item 4
- **AND** the guide says so to an operator who runs Brokkr under a service user or another `HOME`

#### Scenario: A hooks directory a conditional include names (clarify Q61)

- **WHEN** `.git/config` sets `includeIf.onbranch:feat/**.path = ../tools/feat.cfg` while HEAD names `main`, and `tools/feat.cfg` sets `core.hooksPath = .feathooks`, which does not exist
- **THEN** `.feathooks` is in the class, as absent, though Git's answer at arm is `.git/hooks`
- **AND** a seat that runs `git switch -c feat/x` and writes `.feathooks/post-index-change` is refused at close, naming the canonical `.feathooks`
- **AND** on `main` only the file listing of `tools/feat.cfg` gives the hooks key. After the switch check its scoped origin, the change from `.git/hooks` to `.feathooks` and the new mode-0644 child there (item 51)

#### Scenario: A route key's `:(optional)` prefix (clarify Q61)

- **WHEN** a configuration file of the repository sets `core.hooksPath = :(optional).myhooks`, or the shared configuration sets `init.templateDir = :(optional)/srv/tpl`, whether or not the path after the prefix exists
- **THEN** the arm refuses with refusal 8, naming the canonical file that sets it, and no seat of the span runs
- **AND** a file that sets `include.path = :(optional)inc.cfg` arms, and the class holds `:(optional)inc.cfg` beside that file, as Git reads it
- **AND** on separate controls check the default `.git/hooks` while `.myhooks` is absent and `.myhooks` after creation. Inspect the declared entry at each selected base (item 50)
- **AND** for the absent absolute template path check the literal relative interpretation of the whole value. Verify `git submodule update --init` copies the inert hooks file and configuration from that path into a fresh store

#### Scenario: A held module's own configuration (clarify Q110)

- **WHEN** a submodule `lib` was deinit'ed, and `.git/modules/lib/config` sets `include.path = ../../../tools/x.cfg` and `core.hooksPath` to an absolute directory `/srv/lib-hooks`
- **THEN** `tools/x.cfg` and `/srv/lib-hooks` are in the class, present or absent, the include found from the module's git directory, where Git opens its `config`
- **AND** editing `fixture.observation` in `tools/x.cfg` or adding a mode-0644 `/srv/lib-hooks/post-checkout` in separate spans refuses at close, naming the exact file
- **AND** on separate controls prove that the store survives activation. Check the module’s own and included rows from the module top and the individual entry under the selected absolute hooks directory (item 75)

#### Scenario: An include reached from both a held module and a shared file (analyze Q126)

- **WHEN** a held module's config and an inactive include in global config name the same `a.cfg` at the same base, `a.cfg` includes `b.cfg`, and `b.cfg` names an absolute template directory
- **THEN** the arm records the template route and its contents whether the module or the shared file is visited first, with one listing per file and base
- **AND** changing a template file refuses at close in both orders. The shared budget pays for both listings exactly once under CC9 (clarify Q141)
- **AND** without the shared reader that template setting names no route, while a relative hooks path in `b.cfg` still refuses the held module with refusal 8

#### Scenario: A relative hooks path a repository with no region reads (clarify Q110)

- **WHEN** the engine's global configuration sets `core.hooksPath = .githooks`, or a held module's own `config` sets `core.hooksPath = .mh`
- **THEN** the arm refuses with refusal 8, naming the canonical file that sets it, and no seat of the span runs
- **AND** where the operated repository's own `.git/config` sets `core.hooksPath = .githooks` instead, the arm records `.githooks` beneath its toplevel, and arms
- **AND** on independent controls after deinit and `git mv lib lib2`, verify activation of the same store at `lib2`. Check the selected base and inert `post-checkout` in `lib2/.githooks` for the global value and `lib2/.mh` for the module’s own. Distinguish the old `lib/.mh` entry (item 74)
- **AND** under the global value, where the fixture permits local file transport, check creation for an added gitlink. Verify the new module top, hooks location and exact fetched file at that location (item 76)

#### Scenario: A template's own configuration (clarify Q110)

- **WHEN** the engine's global configuration sets `init.templateDir` to an absolute `/srv/tpl`, and `/srv/tpl/config` sets `include.path` to the absolute path of the tracked `tools/x.cfg`
- **THEN** `tools/x.cfg` is in the class, and a seat's change to it is refused at close, naming it
- **AND** where `/srv/tpl/config` sets a relative `include.path`, a relative `core.hooksPath` or any `core.worktree` instead, the arm refuses with refusal 8, naming the canonical `/srv/tpl/config`
- **AND** after creating the module check the copied absolute include and the row from `tools/x.cfg`. In separate controls check a relative include from each new git directory, the hooks base beneath each selected worktree and the toplevel set by `core.worktree` under `git init` and `git clone` (item 77)

#### Scenario: Per-worktree configuration in every recorded repository (clarify Q115, Q116, analyze Q118)

- **WHEN** the operated repository, another repository with a region or a held module has an own `config` enabling `extensions.worktreeConfig`, even if a later include sets it false
- **THEN** the arm refuses with decision 0164's refusal, naming that `config` (`git-direction-close-check`), so in every layout that arms Git takes `core.worktree` from a repository's own `config` alone
- **AND** measured on Git 2.53.0, Git read a repository's `config.worktree` only under the extension set in its own `config`, and took `core.worktree` from it ahead of `config`

#### Scenario: A template's per-worktree configuration (design DD23)

- **WHEN** the engine's global configuration sets `init.templateDir` to an absolute `/srv/tpl` whose `config.worktree` sets `include.path` to the absolute path of the tracked `tools/x.cfg`, and whose `config` sets no `extensions.worktreeConfig`
- **THEN** `tools/x.cfg` is in the class, and a seat's change to it is refused at close, naming it
- **AND** under the mutation that lists a template's `config.worktree` only where its `config` enables the extension, that close is clean, and the test fails
- **AND** verify a fresh `git clone --sparse` enables the extension. Require the `worktree` row from the copied `config.worktree` and the expected origin and inert value from `tools/x.cfg` (item 86)

#### Scenario: A template's content that names the next step (clarify Q114)

- **WHEN** the engine's global configuration sets `init.templateDir` to an absolute `/srv/tpl`, outside the checkout, whose `hooks` is a symlink to `../../../hk`, and the superproject has an uninitialized gitlink `lib` and no `.git/modules/lib` (analyze Q122)
- **THEN** the arm refuses with refusal 8, naming the canonical `/srv/tpl/hooks`, and no seat of the span runs
- **AND** it refuses so, naming the entry, where the template holds instead a symlinked `hooks/post-commit`, absolute or relative, a `commondir`, an `objects/info/alternates`, or a `modules` or `worktrees` directory
- **AND** a template of directories and regular files, holding a `HEAD`, an `info/exclude`, `hooks/pre-commit` and a `gitdir` at its root, arms, and so does one whose directory is reached through a symlink on its route
- **AND** verify the new `.git/modules/lib` on a successful creation control. Compare the exact copied link text, its destination `hk` in the superproject resolved from the copy, the selected hooks base and the inert `post-checkout` there (items 79, 89)
- **AND** for an absolute `commondir` naming a repository in ignored `build/`, check the common directory and configuration chosen after `git init`. Record the separate failed module update and the common directory of the store it left behind. A partial store proves no activation (item 80)
- **AND** check copied and reported alternates, selection of the copied `modules/lib` and its configuration origin, and the linked worktree listed for `worktrees/x` (items 81–82)

#### Scenario: A linked worktree's default hooks directory (clarify Q111)

- **WHEN** the operated repository is a linked worktree `feature` of `main`
- **THEN** its default hooks directory is `main/.git/hooks`, its common directory's, with its route from there, and `main/.git/worktrees/feature/hooks` is none
- **AND** measured on Git 2.53.0, `git rev-parse --path-format=absolute --git-path hooks` in `feature` answered `main/.git/hooks`, while `--absolute-git-dir` answered `main/.git/worktrees/feature`, which held no `hooks`

### Requirement: The class holds at every span's close, and rests on no seat process running then

The class SHALL hold at every span's close: the close check runs before any engine read and before the operator's next plain Git command after the span. While a span is open the checkout is the seat's. No mount pins a symlink's re-point, a nested repository or an entry a seat creates, so the box's pins narrow what a seat changes mid-span and are not the guarantee, and the guide SHALL say so (design DD12).

That guarantee SHALL rest on no process of the seat's attempt running at the close.

- **Why it holds.** The close of an effect's span runs when the engine journals the effect's settled outcome, and a sequence step's when the engine settles the step, each after the attempt's report. The report returns only once the attempt's whole process tree is proven gone (decision 0006's addendum, #403), a `setsid` process included. Under the namespace box every process of a call also ends with the box's PID namespace.
- **An end that cannot be proven.** It settles the effect `indeterminate`, and the run parks. The class claims nothing for that span. Its close still refuses any change it finds then, and the operator's release of the attempt restores no claim: the class claims again from the next span's arm.
- **What the guide says.** Before releasing such an attempt, the operator ends every process its cleanup names, and checks the direction this class records or re-provisions the worktree.
- **Residuals.** The settlement residuals the operator accepted on 2026-09-28 are this class's too. Per-attempt cgroup containment (#472, decision 0080) closes them by construction.

#### Scenario: A plain Git command while a span is open

- **WHEN** the operator runs `git status` in the checkout while a seat's span is open, after the seat rewrote a submodule's gitfile
- **THEN** the class claims nothing for that command
- **AND** the span's close refuses, naming the gitfile, before any engine read, and the guide names this limit

#### Scenario: A `setsid` process a container-boundary call leaves (clarify Q20)

- **WHEN** a container-boundary seat's call starts a `setsid` process that waits for the seat's driver to exit and then writes a hook into `.githooks`, which a relative `core.hooksPath` names
- **THEN** the call's process-group kill does not reach it, and the attempt's end does, before the report returns
- **AND** a test through `Engine::drive` finds the process gone and `.githooks` unchanged when `drive` returns

#### Scenario: A process a namespace-boxed call leaves (clarify Q20)

- **WHEN** a namespace-boxed call starts a `setsid` process that writes a hook into `.githooks` a second after the call's command exits, a directory the box leaves writable
- **THEN** the process ends with the box's PID namespace, and `.githooks` is unchanged on the host

#### Scenario: An attempt whose end cannot be proven (clarify Q20, Q32)

- **WHEN** the engine cannot prove an attempt's tree gone, as when the kernel refuses a kill on a descendant that still runs
- **THEN** the effect settles `indeterminate` with its unresolved cleanup, the run parks, and the span's close still refuses any change it finds then
- **AND** a change the descendant makes after that close is refused neither by that span nor by the next span's arm, which records the checkout as it finds it
- **AND** the guide tells the operator, before `brokkr runs operator release`, to end every process the cleanup names and to check the checkout's direction, or re-provision the worktree

### Requirement: The class supports what its general rules hold, tests the commission's ordinary layouts, and refuses every shape they cannot hold

The class SHALL support these layouts, the commission's ordinary layouts, as the floor its measurement tests. Each arms, works and closes clean under the boundaries named:

- **Under every boundary:**
  - a plain repository;
  - submodules: many, nested, with slashed names, uninitialized or deinit'ed. A seat's initialization of one refuses at close, so before the run the operator runs `git submodule update --init` for any submodule a commission needs (`git-direction-close-check`, clarify Q56). A submodule, or any nested repository, whose own `config` enables `extensions.worktreeConfig`, as `git sparse-checkout` and `scalar clone` leave one, refuses the arm, as an operated one does (decision 0164, clarify Q115);
  - git-lfs with a global filter, including its first add with no `lfs/` directory and a subsequent add to an existing store (clarify Q143),
  - linked worktrees whose worktrees lie outside the checkout, of a repository whose main worktree Git names or that is bare: the operated repository as one of them, and a linked worktree's submodule, with or without a private common store (decision 0138). A linked worktree of a repository whose main worktree nothing names, or whose common directory's `config` sets `core.worktree`, refuses the arm (`git-direction-close-check`, clarify Q54, Q57);
  - a shared hooks directory, by an absolute `core.hooksPath`, a relative one in the repository's own configuration, or a symlinked `.git/hooks`. A relative one that a repository with no region reads refuses the arm (`git-direction-close-check`, refusal 8, clarify Q110);
  - `git gc`. In the namespace box, a stale worktree's administration directory stays: the box pins its leaves, so Git cannot remove it, and `git gc` exits 0 and closes clean (`git-direction-box`, analyze Q75).
- **Unboxed and under the container boundary:** git-new-workdir, and Android `repo` in its classic form, whose `.git` directory symlinks `objects`, `refs` and the rest, and its current form, whose `.git` is a symlink into `.repo/projects/`. The namespace box refuses them at build, typed and naming the path (`git-direction-box`). It refuses git-new-workdir and `repo`'s classic form by the refusal of a symlinked `config` it has made since before round 17. It refuses `repo`'s current form by this change's refusal of an operated git directory whose `objects` or `refs` names a store no mount of the box shows.

A shape SHALL refuse the arm exactly when it gives Git a route the class's general rules cannot hold, that is, when the arm finds one of the refusals `git-direction-close-check` lists. The arm then refuses, typed, naming its canonical path or the offending variable, and no seat SHALL run over it. Every other shape SHALL be supported by the general rules alone: each route it gives Git is recorded at arm and compared at close. The namespace box's refusals of what it cannot serve stand beside these, under that boundary alone (`git-direction-box`). The class SHALL add no rule that holds one shape alone, and a shape those rules cannot hold is refused instead. Beyond the floor, the shapes the general rules hold include:

- a plain nested clone;
- configuration includes, a hooks directory a conditional include names (clarify Q61), a configured template directory of directories and regular files (clarify Q58, Q114), and alternates;
- a symlinked `modules/` or `info/`. The namespace box refuses an operated repository's symlinked `info/` at build, as it refuses every pinned leaf that is a symlink (`git-direction-box`, analyze Q82);
- a git directory beneath `.git/objects/` that a nested gitfile names;
- a nested `.git` symlink, or a nested `commondir`, naming a git directory in a directory Git ignores;
- a repository whose git directory lies apart from its worktree, as `git clone --separate-git-dir` makes it, operated from that worktree; a bare repository's linked worktree; and a submodule operated from its own worktree (clarify Q54);
- a configuration file, gitfile, `commondir` or alternates file reached through a symlink, its relative values taking their base from where the link stands (clarify Q65), and a global or system location that is `/dev/null` (clarify Q64);
- a held module whose own configuration includes a file or names an absolute hooks directory, and a template whose configuration does (clarify Q110).

The measurement's corpus tests each of these (`git-direction-measurement`). A shape a seat makes during a span SHALL refuse at that span's close, as a change or an addition, and at the next arm. The guide SHALL name each refused shape with its remedy.

#### Scenario: A main worktree nested in an ignored directory of the operated linked worktree (clarify Q45; ruling 1)

- **WHEN** the operated repository is a linked worktree `feature`, its main worktree lies at `feature/inner`, `feature/.gitignore` names `inner/`, and the common directory's `config` sets `core.hooksPath = .githooks`
- **THEN** the arm refuses, typed, naming the canonical `feature/inner`, a worktree Git names inside the checkout, and no seat of the span runs
- **AND** measured on Git 2.53.0, `git worktree list --porcelain` run in `feature` named `feature/inner`, through discovery and through the engine's pinned invocation alike, while `git status --ignored` showed only `!! inner/`
- **AND** on the control from `inner` check the selected `feature/inner/.githooks` and its mode-0644 `post-index-change` (item 41)

#### Scenario: Every ordinary layout arms clean

- **WHEN** a span arms over each supported layout of the measurement corpus
- **THEN** the arm records it and refuses nothing, and the layout's ordinary work closes clean (`git-direction-measurement`)

#### Scenario: A plain nested clone (clarify Q46)

- **WHEN** an untracked directory `vendor/x` that Git does not ignore holds a clone whose `.git` is a directory
- **THEN** the arm refuses nothing on its account: the walk enters `vendor/x` as a region of its own, by `x`'s own answers, and records `vendor/x/.git` as a git directory under its own budget
- **AND** a commit in `vendor/x` closes clean, while a seat's change to `vendor/x/.git/config`, or a hook it adds to `vendor/x/.git/hooks`, is refused at close, naming it
- **AND** in the namespace box, `vendor/x/.git` is not pinned, as no nested repository is, and a boxed change to its `config` succeeds and is refused at close (design DD12)

#### Scenario: A shape outside the commission's list that no refusal names (clarify Q46)

- **WHEN** a checkout holds a shape the commission does not list and no refusal names, such as a nested `lib/.git` symlink naming the git directory `build/libgit`, where `.gitignore` names `build/`
- **THEN** it arms, held by the general rules: `lib/.git` by its link, and `build/libgit` walked as a git directory under its own budget
- **AND** a seat's re-point of `lib/.git`, or its change to `build/libgit/config`, is refused at close, naming it
- **AND** no rule names that shape: a shape whose route the general rules could not hold would meet one of the arm's refusals, refusal 9 among them

#### Scenario: A refused shape a seat makes during a span

- **WHEN** a seat makes, during a span, a shape the arm refuses, such as a linked worktree inside the checkout or a `.GIT` directory in a walked directory
- **THEN** the span's close refuses it as an addition, naming its canonical path
- **AND** the next span's arm would refuse it, so no later seat runs over it

### Requirement: The repositories in scope, their regions, and the directories the walk enters

The repositories in scope SHALL be:

- the operated repository;
- every git directory beneath a git or common directory in scope: each module git directory under `modules/`, and each linked-worktree administration directory under `worktrees/`, through a symlinked `modules/` or `worktrees/` too;
- every nested repository whose `.git` entry the walk finds;
- by the same rules, every repository in scope from each of these.

**Recognizing a module root** (clarify Q152). Under each administrative `modules/` the walk SHALL descend by name components at any depth. Inspect `HEAD` without following it. A regular file or symlink there marks a module root, even if `config` is linked or absent. A missing marker or a directory named `HEAD` leaves a prefix. Other special entries stay recorded under CC1. Propagate inspection errors other than absence. Record prefixes under the enclosing git directory and continue the search through them. At a root, switch to administrative scope, applying the same rule beneath its own `modules/`. Use one root per canonical directory even if another route enters it. Keep each route. Only a reached worktree entry gives a nested region. This conservative test needs neither a gitlink nor an initialized worktree.

A repository in scope SHALL have a region where Git's discovery reaches it from a directory the walk enters. The operated repository's region is its toplevel, and a nested repository's is the directory holding its `.git` entry, each down to the next nested `.git` entry. Every other repository in scope is held, recorded by Brokkr's own resolution and asked none of the route or data questions: a module git directory after `git submodule deinit` or before `git submodule init`, and the administration directory of a linked worktree outside the checkout, a stale one's too. A held module git directory's own configuration files are listed by the configuration question, as every recorded configuration file is, since Git reads them once it activates the module (clarify Q110). An administration directory outside the checkout is read only by its own worktree, which is item 5's.

The walk SHALL enter, in each region, every directory reached from the region's top through no symlink and no `.git` entry that is tracked, holds a tracked path, or is not ignored, by the answers of the region's own repository. A region's repository SHALL answer through the engine's pinned invocation with its own directories, and its ignored listing SHALL name an empty ignored directory too. The walk SHALL follow no symlink, and SHALL enter neither a `.git` entry nor the operated repository's git or common directory, wherever they lie. In every directory it enters, it SHALL take a `.git` entry as a nested repository, and apply the refusals that `git-direction-close-check` lists, among them:

- an entry Git may open as `.git` under another name;
- the bare-repository shape;
- a symlink, other than a `.git` entry, that names a directory inside the checkout which the walk does not enter.

The walk's scope, the directories the arm's walk entered, SHALL be part of the class. At close, a directory of that scope that stands as a symlink, or as a directory that no longer qualifies, SHALL refuse, naming it. The close SHALL find the first without Git, before it asks Git anything, and the second by the region's answers (`git-direction-close-check`, clarify Q60). A directory removed leaves no place for discovery to start, and refuses nothing on that account. One made again in a later span is new to that span, whose arm records the checkout as it finds it. Membership in the walk alone costs no record. If the directory is also a route component or recorded content, that obligation still applies (clarify Q145).

#### Scenario: A held repository (clarify Q29)

- **WHEN** `.git/modules/lib` remains after `git submodule deinit -f lib`, and `.git/worktrees/gone` remains after its worktree, outside the checkout, was deleted
- **THEN** both are held: walked and recorded as git directories, each under its own budget, and asked none of the route or data questions, while `.git/modules/lib`'s own `config` is listed for its keys (clarify Q110)
- **AND** a seat's change to `.git/modules/lib/config` or to `.git/worktrees/gone/gitdir` is refused at close, naming it, and a seat that creates `lib/.git` naming `.git/modules/lib` is refused as a repository that came into scope

#### Scenario: A retained slashed module with a regular or linked configuration (clarify Q152)

- **WHEN** `vendor/lib` is the only module and `git submodule deinit -f -- vendor/lib` leaves `M = R/.git/modules/vendor/lib` with regular `HEAD`, no `config.worktree` and no `vendor/lib/.git` in checkout `R`
- **AND** `M/config` is regular in one fixture and a symlink to a regular `F/saved.cfg` outside `R` in the other. Each sets `include.path = ../../../../tools/x.cfg` and names an existing absolute hooks directory `H` in `R`. The included file contains one inert key
- **THEN** both arm. The git roots are exactly `R/.git` and `M`. Only `R` has a region. The sole held module is `M`. Neither `modules` nor `vendor` starts a budget or a listing. CC9 fixes the owners
- **AND** from `R` the held reader gets exactly one file-only listing for `(M/config, M)` or `(F/saved.cfg, M)` respectively and one for `(R/tools/x.cfg, R/tools)`. Record the absent worktree file without listing it. Ask no repository discovery, scoped or data question of `M`. Preserve the link and target separately
- **AND** an unchanged close succeeds. In fresh spans editing the include, editing the regular configuration bytes or adding a previously unrecorded `H/post-checkout` gives `DirectionChanged` at `R/tools/x.cfg`, the canonical regular file or `H/post-checkout` respectively. Re-pointing only the linked configuration to an equal copy gives `DirectionChanged` at `M/config`. No close relists configuration

#### Scenario: A module git directory through a symlinked `modules/` (clarify Q9)

- **WHEN** a git directory's `modules` is a symlink to a directory holding module git directories
- **THEN** each module git directory found there is a repository in scope, with its own budget

#### Scenario: A submodule's own ignored build tree (clarify Q33)

- **WHEN** an initialized submodule `lib` holds a `.gitignore` of `build/`, and during the span a build clones a repository into `lib/build/_deps/x-src`
- **THEN** the walk takes `lib`'s own answers in `lib`'s region, does not enter `lib/build`, and the close is clean
- **AND** measured on Git 2.53.0, the superproject's listings named nothing beneath `lib/`, and `lib`'s own ignored listing named `build/`

#### Scenario: An ignored build tree

- **WHEN** a directory Git ignores holds no tracked path, as this repository's own `target/` does, and was not in the arm's scope
- **THEN** the walk does not enter it, and a repository inside it is outside the class, under item 5

#### Scenario: A tracked path beneath an ignored directory

- **WHEN** a directory Git ignores holds a tracked path, such as a gitlink a seat staged with `git add -f`
- **THEN** the walk enters it, and every directory on the way to the tracked path

#### Scenario: Walk scope and a recorded hooks directory (clarify Q145)

- **WHEN** separate work spans remove an ordinary tracked `src` and a tracked `.githooks` named by the operated repository’s `core.hooksPath`, with no other changes
- **THEN** removal of `src` closes clean if nothing in its subtree is independently recorded
- **AND** removing `.githooks` loses a recorded component and refuses in step 1 at the canonical `.githooks`, even though no directory remains to walk

#### Scenario: A walked directory untracked and ignored (clarify Q19)

- **WHEN**, after arm, a seat untracks every path in a tracked `src/`, adds `src/` to `.gitignore`, and creates in `src` a repository with a distinct `fixture.observation` in its configuration
- **THEN** the close refuses, naming the canonical `src`, which qualified at arm and no longer does
- **AND** on the control check `src/` in the ignored listing and, from `src`, its own git directory and configuration row (item 15)

#### Scenario: A walked directory replaced by a symlink (clarify Q19)

- **WHEN**, after arm, a seat moves a tracked `sub/` aside and puts in its place a symlink to `.git/objects/evil`, which holds a repository
- **THEN** the close refuses, naming the canonical `sub`, a directory of the arm's scope that is now a symlink, before it asks Git anything (clarify Q60)
- **AND** through `sub` on the control check the absolute git directory `.git/objects/evil/.git` and the row from its configuration (item 15)

#### Scenario: A symlink to a directory the walk enters (clarify Q28)

- **WHEN** a tracked symlink `include` names the tracked directory `src/include`
- **THEN** the walk does not follow it, enters `src/include` by its own path, and refuses nothing on its account
- **AND** a seat that untracks and ignores `src/include`, with or without removing `include`, is refused at close, naming the canonical `src/include`

#### Scenario: A directory only ignored entries now fill (clarify Q33)

- **WHEN** an untracked directory `out/` holds `notes.txt` and `b.o` at arm, `*.o` is ignored, and a seat's `git clean -d -f` removes `notes.txt`
- **THEN** the close refuses, naming the canonical `out`, which Git now names ignored, and the run parks: a cost the guide names
- **AND** measured on Git 2.53.0, the ignored listing then named `out/`, and `git check-ignore out` matched no pattern

#### Scenario: An empty directory a pattern ignores (clarify Q33)

- **WHEN** an empty `build/` exists at arm, `.gitignore` holds `build/`, and a build fills it during the span
- **THEN** the arm's ignored listing named `build/`, the walk entered it neither at arm nor at close, and the close is clean

#### Scenario: A directory only the operator's global excludes ignore (clarify Q33)

- **WHEN** the repository's own ignore files do not name `.venv/`, the operator's global excludes file does, and a tool clones a repository into `.venv/src/pkg` during the span
- **THEN** the walk enters `.venv`, and the close refuses, naming the canonical `.venv/src/pkg/.git`
- **AND** the run parks: a cost the guide names, with its remedy of listing the directory in the repository's own `.gitignore`

#### Scenario: A directory a build creates and ignores (clarify Q19)

- **WHEN** a seat's build creates a directory that Git ignores at close, as pytest makes `.pytest_cache` with a `.gitignore` of `*`
- **THEN** the arm's walk did not enter it, and the close neither enters it nor refuses it

### Requirement: A class member is direction whether or not it is tracked

A class member SHALL be direction whether or not the worktree tracks it: a tracked file an `include.path` names, a tracked `core.hooksPath` directory and a submodule's tracked gitlink path all are. The class SHALL take precedence over a commission's work. A seat's change to a class member SHALL be refused at close, naming it, whatever the commission asked, and the run parks so the operator reads the change before any plain Git command takes direction from it. A rewrite that leaves a recorded object as recorded SHALL close clean. Configuration-named worktree content SHALL stay writable in the namespace box (`git-direction-box`).

#### Scenario: A commissioned edit of a tracked hook (clarify Q3)

- **WHEN** `core.hooksPath = .githooks` names a tracked directory, and a seat's commissioned work edits `.githooks/pre-commit`
- **THEN** the edit completes, boxed or unboxed, and the close refuses with `DirectionChanged`, naming the canonical `.githooks/pre-commit`
- **AND** for the edit, switch and equal rewrite, compare the selected hooks base and the affected mode-0644 entries separately on controls

#### Scenario: A switch across branches whose hooks differ (clarify Q3)

- **WHEN** a seat runs `git switch other`, and the tracked `.githooks/pre-commit` differs on `other`
- **THEN** the switch exits zero, boxed or unboxed, and the close refuses, naming the canonical `.githooks/pre-commit`

#### Scenario: A hooks directory a tool regenerates with equal bytes (clarify Q3)

- **WHEN** `core.hooksPath = .husky/_`, and a tool rewrites every file there with the bytes and modes they had, as husky's `prepare` script does on `npm install`
- **THEN** the rewrite exits zero, boxed or unboxed, and the close is clean

### Requirement: What lies outside the class is named, with its reason

The class SHALL leave out exactly the following, and decision 0166 SHALL name each with its reason:

1. **What a configured command line or a hook executes or reads in turn.** The command line and the hook are in the class. What a shell command runs is no path Git resolves, and an operator who configures one has delegated that work to the work product, as `make` does.
2. **Data Git reads from the worktree, and attribute and ignore rules of every scope:** `.gitignore`, `.gitattributes`, `.mailmap`, `.gitmodules`, and the global and system attributes and excludes files. They select among programs the configuration names, and name none themselves. `.gitmodules` names URLs, paths and names: a URL fetches objects, a path is walked content, and a name selects a directory beneath a recorded `modules/`. A path also places a held module's worktree when Git activates it, and a URL fills a new module's. Neither names direction, since every relative hooks path that a repository with no region reads refuses (`git-direction-close-check`, refusal 8, clarify Q110). Git ignores a name that would leave it, and refuses an `update = !command` taken from `.gitmodules`.
3. **What a seat writes into the object and ref stores Git uses, and `shallow`.** Committing writes both stores, and `git fetch --deepen` rewrites `shallow`. The class fixes which stores Git uses, not their content. The engine's reads pin `core.useReplaceRefs=false`, and `info/grafts` stays recorded, since no ordinary command writes it.
4. **The operator's environment:**
   - its variables, and the command scope's values. Of Git's own variables, the six that name where Git takes a repository's direction besides configuration refuse the arm instead (`git-direction-close-check`, refusal 7, clarify Q63). Every other one names configuration the class records, or no direction;
   - the Git installation the environment runs, wherever `PATH` and `GIT_EXEC_PATH` find it: its programs, and its own templates, which no configuration names (clarify Q58);
   - the installation's own system location where `GIT_CONFIG_SYSTEM` does not move it and no file is there;
   - configuration Git reads only under another environment.

   Under the namespace box a seat writes none of these, unless the operator installed the Git the engine runs where the box shows the seat writable. That hands the seat Git itself, which is no route of Git's direction. Under the container boundary, a seat that can write the installation can replace Git itself, which decision 0142 leaves to the outer container. Every file Git reads under the engine's environment, and every location that environment names, is in the class wherever it lies, or refuses the arm.
5. **Discovery started from a directory the walk does not enter,** other than one the arm refuses:
   - a directory Git ignores in its region that holds no tracked path and was not in the span's scope at arm, one made again after an earlier span removed it included;
   - a directory beneath a `.git` entry, reached by its own path;
   - any directory outside the checkout, however it is reached, a sibling linked worktree and a symlink's target there among them.

   The reasons:
   - The operator's plain Git, run from the toplevel, neither lists nor enters an ignored directory, and what lies there is build or seat output. Walking build trees at every arm and close is not affordable, and builds make repositories there in ordinary work. A directory of the scope cannot stand at its span's close outside the scope unrefused, and a symlink from a walked directory into the unwalked checkout refuses.
   - One span can already make a new ignored directory beside the operator's files and plant a repository there. So a removal in one span and a re-creation, ignored, in the next reaches nothing more, and holding removed paths across spans needs engine state no journal holds. The deletion of tracked paths shows in the span's delta.
   - No operator command starts inside a `.git` directory by its own path, and a symlink that leads into one refuses.
   - Under the namespace box, a seat writes outside the checkout only through a bind the operator declared read-write. Under the container boundary, a seat that can write there can rewrite the container user's shell startup files and the programs on its `PATH`. A sibling worktree a Brokkr run operates is armed and closed by that run, and the common directory is walked whole, so every sibling's administration directory stays recorded.
   - Refusal 5 places every worktree of the operated repository that Git's records name. It refuses an operated linked worktree whose main worktree none names, or whose main worktree `core.worktree` places (clarify Q54, Q57). A directory whose `.git` entry names a repository in scope, and that no record names, is a repository there like any other.
6. **Which file a configuration condition selects,** since every file any condition names is in the class, and so is every hooks directory such a file names (clarify Q61). A condition on a path's existence, the `:(optional)` prefix, is refused on the route keys where Git reads it as one.
7. **A private-common lane's own store (decision 0138).** Only the box's own Git reads it, and promotion reads only its objects and refs, with fsck.

#### Scenario: A configured command line

- **WHEN** the classification test considers a configured program path `tools/fsmon` as data, without installing a program or launching Git
- **THEN** the configuration file is in the class and `tools/fsmon` is not, so a seat that edits `tools/fsmon` changes the work product, which the gates read

#### Scenario: A remapped `.gitmodules` (clarify Q12)

- **WHEN** a seat changes `.gitmodules` to give a submodule another URL, a name holding `..`, or a command-form `update` value with the `!` prefix and no runnable command
- **THEN** no refusal of this class follows
- **AND** on separate controls require Git’s rejection of the command form and its disregard of the name holding `..` (item 12)
- **AND** a module git directory a later update would create lies beneath `<common>/modules/`, so creating one during a span is refused at close

#### Scenario: History data (clarify Q13)

- **WHEN** a seat runs `git fetch --deepen 1` in a shallow clone, rewriting `shallow`
- **THEN** no refusal of this class follows, and a seat that writes `info/grafts` is refused at close, naming it

#### Scenario: A sibling linked worktree (clarify Q5)

- **WHEN** a container-boundary seat rewrites the gitfile of a sibling linked worktree outside the checkout, or writes a hook into the sibling's `.githooks`, which a relative `core.hooksPath` in the common directory's `config` names there
- **THEN** no refusal of this class follows, under item 5, and a namespace-boxed seat cannot reach the sibling, which the box does not mount
- **AND** a seat that changes the sibling's administration directory under the common directory's `worktrees/` is refused at close, naming it

#### Scenario: A repository inside an ignored tree

- **WHEN** a seat creates a repository inside a directory that Git ignores, that holds no tracked path, and that was not in the arm's scope
- **THEN** no refusal of this class follows, and the guide names the limit: Git run inside an ignored directory takes direction from what a build or a seat left there

#### Scenario: A directory deleted in one span and made again, ignored, in the next (clarify Q36)

- **WHEN**, in one span, a seat untracks every path in a walked `src/` with no independent records at or below it, adds `src/` to `.gitignore`, and removes `src`, and in the next span makes `src` again holding a repository with a distinct `fixture.observation` in its configuration
- **THEN** the first span's close does not refuse on `src`'s account, since nothing stands there, and the second span's close does not refuse, under item 5
- **AND** on the control from the recreated `src` verify the new git directory and configuration origin. Repeat for a new `src/gen/` ignored by a new `src/.gitignore` in one span. Check the ignored listing in each case (item 30)
- **AND** a seat that does both steps in one span is refused at its close, naming the canonical `src`, a directory of the scope that stands outside it

#### Scenario: A symlink that leaves the checkout

- **WHEN** a walked directory holds a symlink to a directory outside the checkout
- **THEN** the walk does not follow it, and a repository behind it is outside the class, under item 5
- **AND** a seat that replaces a directory of the arm's scope by such a symlink is refused, naming that directory

### Requirement: The class is recorded where operators read it

Decision 0166 SHALL be amended in place, keeping its number and its `proposed` status. It SHALL state:

- the class;
- the predicate: a shape refuses the arm exactly when the general rules cannot hold its routes, and every other shape is supported by those rules;
- the supported layouts by boundary;
- the shapes the arm refuses;
- what lies outside the class;
- the close check’s rules, including first creation of the LFS data directories, the ownership of merged includes and the precedence of limits at close (clarify Q141, Q143, Q148),
- the box's claims.

It SHALL supersede its own ruling 2 where it claimed a pinned link and a refusal of every out-of-root indirection, and its ruling 3 where it walked a symlinked data name's target.

Decisions 0164 and 0165 SHALL be amended in place where they say otherwise. Each amendment says so and names decision 0166, both keep `proposed`, and decision 0164 ruling 4 keeps verbatim the operator's words of 2026-12-15 it opens with. The amendments:

- decision 0164 ruling 4's box bullet: the default `hooks` gets a tmpfs only where it is a directory and not a symlink, and `modules/*/config` leaves its list of read-only binds, since the box binds no nested repository (analyze Q79);
- decision 0164 ruling 4's refusal of `extensions.worktreeConfig`: the arm refuses it in every repository it records, judged on that repository's own `config` and on the scopes Git lists, with an unconditional operated check at arm and an independent check of the operated common file before either store is mounted (clarify Q115, analyze Q118–Q120);
- decision 0165 ruling 2: the box binds no nested repository, whose direction the close check holds at both boundaries (design DD12);
- decision 0165 ruling 4: a symlink entry records its link bytes, and what it names is recorded in its own right, a regular file by its digest and executable bit, never its inode.

The decision index row, the direction paragraph of `docs/guides/journal-and-verification.md` and the box's claims in `docs/security-model.md` SHALL say the same. The guide SHALL name each shape the arm refuses with its remedy, and these costs and limits:

- a seat's change to a class member is refused, the commission's work included;
- the class claims nothing for a plain Git command run in a checkout while a span holds it;
- the operator's own edit, during a span, of a recorded configuration file outside the checkout is refused;
- configuration read under another environment, a sibling worktree, and discovery from inside a directory Git ignores are outside the class;
- a commission that ignores a directory of the walk's scope, or replaces one by a symlink, parks;
- so does a directory Git names ignored at close because only ignored entries remain in it;
- a directory only the operator's global or configured excludes ignore is walked, so a repository a tool makes there parks;
- how to read the first disallowed administration path and distinguish a refused arm from an index inspection or budget failure at close (clarify Q147–Q149),
- a Git question that reaches its deadline of 120 seconds parks the run, and so does a Git program that cannot start in a repository;
- a Git older than 2.42 skips the arm's check of the global locations;
- the namespace box refuses git-new-workdir and `repo` checkouts at build, and any operated repository whose pinned leaf is a symlink, such as a symlinked `.git/info` (analyze Q82); boxed support is a follow-up;
- the namespace box pins the operated repository alone, so a boxed change to a nested repository's direction succeeds and is refused at the span's close (design DD12);
- in the namespace box, `git gc` cannot prune a stale worktree's administration directory, whose leaves the box pins, and exits 0; the remedy is `git worktree prune` outside the box (analyze Q75);
- a seat's initialization of a submodule the operator left uninitialized parks, and the remedy is to run `git submodule update --init --recursive` before the run for every submodule a commission needs (clarify Q56);
- a linked worktree of a repository whose main worktree nothing names parks every run, a realm's queued runs included, until the git directory moves into the main worktree or the main worktree is operated (clarify Q54);
- so does a linked worktree whose common directory's `config` sets `core.worktree`, until that key is unset or the main worktree is operated (clarify Q57);
- a configured template directory is recorded, so an edit of it during a span parks. A relative `init.templateDir` parks every run until it is spelled absolute or under `~/` (clarify Q58);
- a `core.hooksPath` or an `init.templateDir` that carries the `:(optional)` prefix, and an empty `core.hooksPath`, park every run until they are spelled without the prefix, or removed. A hooks directory a conditional include names is recorded whatever the condition, so an edit of it during a span parks (clarify Q61);
- an engine environment that sets `GIT_DIR`, `GIT_WORK_TREE`, `GIT_COMMON_DIR`, `GIT_OBJECT_DIRECTORY`, `GIT_ALTERNATE_OBJECT_DIRECTORIES` or `GIT_TEMPLATE_DIR` parks every run until it is unset, and a template directory is then named by `init.templateDir` (clarify Q63);
- the namespace box refuses an operated repository whose alternates name an object directory no mount shows, until a declared read-only bind shows it or `git repack -a -d` frees the repository of it (clarify Q66);
- the first linked worktree Git adds with relative paths rewrites `.git/config`, and the close refuses it. The remedy is one relative add, or `git worktree repair --relative-paths`, before the run (clarify Q68);
- Brokkr started from a `!` alias or a hook in a linked worktree, where Git sets `GIT_DIR`, refuses every arm by refusal 7. The remedy is to start it directly, or to unset `GIT_DIR` in that alias or hook (clarify Q73);
- an operated directory that is a bare repository, or lies in one nearer than any `.git` entry, refuses every arm by refusal 3. The remedy is to operate a worktree of it, such as one `git worktree add` makes (clarify Q105);
- an include path or a `core.hooksPath` Git cannot expand, `~user/` for a user that does not exist or `~/` with `HOME` unset, refuses by refusal 10 wherever Git reads it, since Git fails there first, and takes refusal 8's remedy (clarify Q108);
- a relative include in the command scope parks even when its condition is inactive. Use an absolute path or `~/` with `HOME` set. CC2 distinguishes failed discovery from a listed value, and an effective empty hooks setting from an inactive one (clarify Q151, Q156),
- a relative `core.hooksPath` in the system, global or command scope parks every run until it is set in the operated repository's own configuration or spelled absolute. So does a held module's own relative one, until the module is initialized before the run or the key or the module's git directory is removed, and a template's relative include or `core.worktree` (clarify Q110);
- a configured template directory that holds a symlink, or a `commondir`, `objects/info/alternates`, `modules` or `worktrees` entry at its root, parks every run, a dot-named symlink Git does not copy among them, until each symlink is replaced by a copy of what it names, or the template directory itself is linked, and each other entry is removed (clarify Q114);
- a submodule, nested clone or held module whose own `config` enables `extensions.worktreeConfig`, as `git sparse-checkout` and `scalar clone` leave one, parks every run, as an operated one does. The remedy, in its worktree, is `git sparse-checkout disable`, then `git config --unset extensions.worktreeConfig`, a held module first initialized with `git submodule update --init <path>` or its git directory removed. No `git submodule update` is needed after it (clarify Q115 to Q117);
- the class claims nothing for a span whose attempt's end could not be proven.

This round SHALL take no new decision number.

#### Scenario: The records after this change

- **WHEN** this change lands
- **THEN** decision 0166 names the supported layouts, the refused shapes, and that the box pins no symlink and no nested repository, while the close check holds a symlink's re-point, every nested repository and every entry a seat creates
- **AND** the journal guide names each refused shape with its remedy, and the git-new-workdir and `repo` box refusal with its follow-up
- **AND** the security model's paragraph on the writable git common directory names what the close check refuses, in place of the `extensions.worktreeConfig` route it calls known-open, which decision 0164 now refuses

#### Scenario: The amended neighbours (clarify Q27)

- **WHEN** this change lands
- **THEN** decision 0164 ruling 4 and decision 0165 rulings 2 and 4 each carry, in place, an amendment that names decision 0166 and states the rule above
- **AND** decision 0164 ruling 4's box bullet no longer lists `modules/*/config` among the paths the box binds read-only (analyze Q79)
- **AND** decision 0164 ruling 4 still opens with the operator's words of 2026-12-15, and both decisions keep `proposed`

## Provenance

- `2026-12-19-1088-git-direction-routes` — folded 2026-12-21
