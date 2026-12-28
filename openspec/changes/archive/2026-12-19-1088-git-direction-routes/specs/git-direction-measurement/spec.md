## Purpose

Require reproducible evidence for Git's actual routing behaviour, ordinary operations, typed refusals and the limits of each host's measurements.

## ADDED Requirements

### Requirement: One corpus holds the ordinary layouts, the refused shapes, the reported routes and every route kind

The measurement SHALL build its layouts with one set of shared test builders (decision 0071 ruling 9). Every layout SHALL run its Git under an engine environment the test supplies, with its own `HOME` and its own command scope or none, never the developer's or the runner's.

**Independent fixtures (DD15).** Build each span and its plain Git
control separately from the same parameterized case. Each has a canonical
disposable root `F` outside any enclosing repository. Place all writable
inputs under that root, including the home and external stores. Paths
such as `/h` and `/srv/tpl` in examples stand for fixture locations.
Verify corresponding initial entries, configuration, working directories
and store state. Assert absolute paths within each copy. Across copies
substitute only the fixture root in declared paths. Keep spellings,
aliases, raw origins and order distinct.

For all direction examples, controls, writes and both revision probes,
use case-specific harmless `fixture.observation` values, valid data for
prescribed formats and non-executable regular content (mode 0644).
Account for the creating process’s mask when checking exact copy modes.
For example, a Git child with umask 0022 copies regular template data
at mode 0644. Keep explicit permission fixtures such as unreadable files.
Compare an executable-bit change alone using filesystem records without
a Git consumer. Never install a fixture command, hook program or external
filesystem monitor through Git direction. Installed Git helpers, MS5’s
real LFS filter and built-in FSMonitor, driver signals and CL3 process
settlement tests keep their separate roles.

Before arm the builder SHALL declare the expected roots, starts and
observations independently of the production resolver. Key each fact by
case including parameters, boundary, phase, absolute start spelling and
question or relative entry. Include operation and occurrence for repeated
calls. Derive new-start obligations from the planned change. Compare
exact keys, counts and order within each revision. Keep revision and
instrument distinct. Missing, extra, duplicate or substituted observations
fail even if an earlier phase or another copy gave the expected value.

Record the clean control before mutation. After the measured span settles,
repeat the same inert change on an independent control. Isolate all
control writes from the span. Never run follow-up Git on a refused
checkout. For an arm or build refusal exercise plain Git separately with
no invented span body or close.

The corpus SHALL include at least the following cases.

- **The commission's ordinary layouts:**
  - a plain repository;
  - 24 initialized submodules, one with a slashed name, one nested inside another, one gitlink left uninitialized, and one submodule deinit'ed;
  - git-lfs with the filter in the fixture’s global config, once with `.git/lfs` absent and once with a pre-existing store containing a different payload (clarify Q143),
  - a linked worktree outside the checkout, the operated repository as a linked worktree, and a linked worktree's initialized submodule, each boxed with and without a private common store (decision 0138);
  - git-new-workdir, and Android `repo` in its classic and its current form, built by hand, each over a store whose `info/alternates` names a mirror's object directory (clarify Q55);
  - a shared hooks directory four ways: a symlinked `.git/hooks` naming an absolute directory outside the worktree, one naming a tracked directory inside it, an absolute `core.hooksPath` outside the worktree, and a relative one inside it, set in the operated repository's own `config` (clarify Q110);
  - a shallow clone.
- **The routes round 19 reported,** as the operator's layouts:
  - the gitfile route through an in-worktree symlink, and a `commondir` routed through one, which refusal 6 now refuses;
  - the gitfile route's armable form: `mods` in the worktree naming a directory outside the checkout that holds the module git directory, with no `core.worktree` there, where a re-point of `mods` alone moves Git's direction (analyze Q98);
  - a symlinked nested `.git` naming a git directory the walk enters, and a nested `commondir` into an in-worktree bare mirror the walk enters, which refusal 3 now refuses;
  - the same two with the git directory and the mirror in a directory Git ignores, which the general rules hold (clarify Q46).
- **Shapes outside the commission's list that the general rules hold** (clarify Q46): a plain nested clone, its `.git` a directory, in an untracked directory Git does not ignore; the two ignored-directory routes above; the route-kind layouts below that the list does not name, such as alternates, a symlinked `modules/` and a git directory beneath `.git/objects/`; and, wherever the common directory is not named `.git`, a `--separate-git-dir` clone operated from its main worktree, a bare repository's linked worktree, and a submodule operated from its own worktree (clarify Q54).
- **One layout for each route kind:**
  - an include into the worktree whose path runs through a tracked symlink `conf` naming the walked directory `shared/conf` (clarify Q51), an `include.path` that begins `:(optional)`, which Git reads literally, and an `includeIf.onbranch:` include whose target includes another file and sets `core.hooksPath` to a directory absent at arm, under a condition the census's `git switch -c census` meets (clarify Q61);
  - `core.worktree` of a module git directory, its route running through a tracked symlink `w` that names the toplevel (analyze Q84);
  - alternates: the operated repository is a `git clone --reference` of a mirror that lies outside the checkout. Its boxed ordinary work declares a read-only bind of the mirror's object directory, and the same box without that bind refuses at build (clarify Q66);
  - a git directory beneath `.git/objects/` that a nested gitfile names;
  - an engine environment with no global configuration file, one whose global configuration includes a file and names an absolute hooks directory, one whose global configuration is a dotfile symlink holding a relative include (clarify Q65), one whose command scope includes a file, one whose `GIT_CONFIG_SYSTEM` names an absent file, under `GIT_CONFIG_NOSYSTEM=0`, one whose global configuration sets `init.templateDir` to an absolute directory in the worktree holding a `config` with the fixture key and a mode-0644 `hooks/post-checkout` (clarify Q58), and one whose `GIT_CONFIG_GLOBAL` is `/dev/null` (clarify Q64), one whose `GIT_CONFIG_SYSTEM` is `/dev/null` (clarify Q71), one whose `~/.gitconfig` is a regular file at mode 000 beside a `~/.config/git` without search permission (clarify Q69), and one with a bare global `init.templateDir` and one with an explicit empty value (analyze Q76, clarify Q146), and one whose absolute `HOME` holds a `~` (clarify Q106);
  - an operated repository with no `.git/hooks`, and a module git directory made with `--template=`;
  - a tracked `core.hooksPath` directory containing a real subdirectory with no independent route, and one a tool regenerates;
  - a hooks or template route through a symlink: `core.hooksPath = .hk/hooks` through a tracked symlink `.hk` naming the walked directory `tools`, a `.git/hooks` symlink to `../.hk2/hooks` through a tracked symlink `.hk2`, and a global `init.templateDir` of `<worktree>/tl/tpl` through a worktree symlink `tl` naming the walked directory `good` (clarify Q104); and an operated linked worktree whose common directory's `hooks` is a symlink to `<worktree>/.hk3/hooks` through a tracked symlink `.hk3` naming the walked directory `tools3` (clarify Q111);
  - configuration Git reads only once it activates or creates a repository (clarify Q110): the deinit'ed submodule whose module `config` includes `../../../tools/x.cfg` and names an absolute hooks directory, and a global `init.templateDir` whose `config` includes the absolute path of a tracked file, and one whose `config.worktree` does so while its `config` sets no extension (design DD23);
  - a held module and an inactive include in shared configuration reaching the same file and base, whose included descendant names an absolute template directory (analyze Q126),
  - two sparse submodules restored before the run with `git sparse-checkout disable` and `git config --unset extensions.worktreeConfig`. Only one superproject runs `git submodule update` between sparse setup and that remedy (clarify Q117, analyze Q132).
  - a global `init.templateDir` naming a template of directories and regular files alone, holding a `HEAD`, an `info/exclude`, `hooks/pre-commit` and a `gitdir` at its root (clarify Q114);
  - a symlinked `modules/`, naming a directory at the same depth so that a module's relative `core.worktree` still reaches its worktree, and a symlinked `info/` (analyze Q82, Q84);
  - a worktree holding a tracked directory, an untracked directory Git does not ignore, a tracked symlink to a walked directory, a symlink outside the checkout, a submodule whose own `.gitignore` ignores its build directory, an empty directory a pattern ignores, and a directory only an excludes file outside the repository ignores;
  - a repository with `core.splitIndex = true`, and, where the host's Git has the built-in FSMonitor, one with `core.fsmonitor = true`;
  - a stale external worktree, once as the sole administration entry and once beside a live sibling (analyze Q121);
  - a linked worktree outside the checkout added with relative paths, under `worktree.useRelativePaths`, before and after its repository's first relative add (clarify Q68);
  - a relative value in a file reached through a symlink: `conf/main.cfg`, a symlink to `vendor/main.cfg` holding a relative `includeIf.onbranch:` include; a git-new-workdir checkout whose shared `config` holds a relative include; and a symlinked gitfile, `commondir` and alternates file, each holding a relative value that names another directory when read from its target's directory (clarify Q65);
  - configuration locations of other types that arm: an absent include target, a dangling `~/.gitconfig` symlink, and a directory, a socket and a FIFO that an inactive include names (clarify Q64); and an include loop through `d/../a.cfg` that an inactive include names (clarify Q70).
- **One layout for each refused shape of `git-direction-close-check`:** refusals 1 to 8, with refusal 3 in its operated form too, an operated bare repository, a subdirectory of one, and a bare shape between an operated subdirectory and its `.git` ancestor (clarify Q105), refusal 7 in each of its six direction-variable forms, `GIT_TEMPLATE_DIR`'s naming a template in the worktree (clarify Q63), and in its newline form (analyze Q89), refusal 8 in its include form, with `%(prefix)/` on an include that applies and `~<a user that does not exist>/` in an inactive include (clarify Q108), in its `core.hooksPath` form with `%(prefix)/` (clarify Q108), in the command scope with its key spelled in another case (analyze Q91), in its relative `init.templateDir` form (clarify Q58), in its inactive empty `core.hooksPath` form (clarify Q151), in its forms of a relative `core.hooksPath` that a repository with no region reads, in the global configuration beside the deinit'ed submodule, in that module's own `config` and in a template's `config`, in a template's relative include and its `core.worktree` (clarify Q110), in a template's content: a relative `hooks` link into the superproject's worktree, a symlinked hook file, an `objects` link to a store over the entry budget, an absolute `commondir` into an ignored directory, an `objects/info/alternates`, a `modules/lib` and a `worktrees/x` (clarify Q114), and in its `:(optional)` form on `core.hooksPath` in a repository's own `config` and in the command scope, and on `init.templateDir` in the global configuration (clarify Q61), refusal 10's nested repository Git cannot list, its directory, socket and FIFO where Git reads configuration (clarify Q64), and its paths Git cannot expand where it reads them: that user's form on an include that applies and on a `core.hooksPath`, and `~/` on an include under an unset `HOME` (clarify Q108), refusal 11's module git directory over its entry budget, and ruling 1's main worktree in an ignored directory of the operated linked worktree. Ruling 1's layout is built in its `--separate-git-dir` form too: the linked worktree of such a clone, whose main worktree lies in an ignored directory of it, which refusal 5 refuses as a main worktree nothing names (clarify Q54). It is built in its `core.worktree` form too: a linked worktree of a repository that keeps its `.git` directory and whose `config` sets `core.worktree` to an ignored directory of the linked worktree. Refusal 5 refuses it, naming that `config` (clarify Q57). One layout holds two refused shapes at once, refusal 3's at `a` beside refusal 2's `.GIT` at `z`, for step 4's order (clarify Q108). Decision 0164's `extensions.worktreeConfig` has a layout in each kind of repository the arm judges besides the operated one: a submodule after `git sparse-checkout set d1`, that submodule deinit'ed, and a plain nested clone whose own `config` enables it. One more layout sets it only in a file the nested clone's `config` includes, and arms (clarify Q115, Q116). Refusal 9 has no layout: it refuses a defect of Brokkr's own resolver, and its test is the deciding function's (clarify Q52).
- **Additional fixtures** (analyze Q118–Q125). The operated repository sets the extension true before including a false setting and has no per-worktree file. Include the linked variant for private builds. Exercise a FIFO index and an empty `GIT_DIR` separately. Template copying requires an uninitialized gitlink with no module store. Held activation requires the retained store.
- **Clarify fixtures** (Q141–Q149). Use the converging reader layout with CC9’s two budget boundaries. The overflowing form is a refused fixture and does not enter the sweep. Use a disposable fixture with ordinary `src` and tracked `.githooks`, and a second with a real `HOME` and a global file, for the sweep checks below. Vary the administration fixtures by presence of a live sibling. Keep registration separate from cloning. Build the 520-file flood and the FIFO index as post-arm changes in separate clean layouts.
- **Second clarify fixtures** (Q150–Q158). Use CC4’s external layout under a disposable `F` outside any enclosing repository. Also build CL5’s deinitialized `vendor/lib` with both forms of `config` and the held hook cases with and without a pre-existing hook. These layouts arm. Use a valid global file with one unrelated key for CC4’s ordering cases. The FIFO ignore file and invalid regular index in CC5 are separate post-arm changes. For CC2 use explicit empty hooks values and relative command includes, effective and inactive, with both command encodings. Expect 10 for each effective failure and 8 for each inactive form. For MS3 include a plain layout with tracked `src/one`, no second route into `src` and no hook or configured program.

**Each layout's expectation (analyze Q82, Q102).** Each layout SHALL state its expected outcome under each boundary: it arms, the arm refuses it, or the namespace box refuses it at build. Under the namespace box, every layout whose operated repository holds a pinned leaf that is a symlink SHALL expect U8k's refusal at build, naming that leaf: git-new-workdir, `repo`'s classic form, the symlinked-`info/` layout and the symlinked-`commondir` layout, whose `commondir` is a `worktrees/<name>/commondir` of the operated repository. `repo`'s current form SHALL expect the store refusal, and the alternates layout without its declared bind the alternates refusal (`git-direction-box`). One operation table SHALL state which ordinary operation applies to which layout under each boundary, and every instrument SHALL take both from the corpus (decision 0071 ruling 5).

#### Scenario: Every supported layout is one Git reads

- **WHEN** the corpus is built
- **THEN** `git status` succeeds at each supported layout's toplevel, so no layout Git cannot read is taken as evidence
- **AND** an arm refusal supplies no clean observation to MS3 or MS4. A namespace build refusal retains the supported unboxed case in both instruments

### Requirement: The Git behaviour the class rests on is asserted against the host's Git

On each CI host the tests SHALL record the host and Git version and
assert the routing, parsing, copying, activation and ordinary operation
facts below. Include M1–M8, items 87–99 and the applicable DD27 controls.
Give each potentially blocking probe its own deadline. Keep historical
reports of program execution attributed to the proposal’s measurements
and the round 19 reviewers. Supply inert observations for those routes.
Git must never execute a fixture program.

Use plain Git at the declared start under the fixture environment without
engine overrides. Parse each answer once with CC6’s readers. Match the
observation kinds exhaustively in collection and comparison (0071 rulings 2, 3, 5 and 9).

| Observation | Evidence |
|---|---|
| Selection | Keep each absolute answer and separately verify the intended destination for git, common, worktree and hooks directories, configuration locations and alternates. For direction comparisons take only locations from worktree lists and alternate rows from object counts. Keep CC6’s operated-only and version-dependent scopes. |
| Configuration | Compare ordered scope, raw origin, key and typed value for route keys and `fixture.observation`. Resolve each file origin from this start as a separate check. Preserve duplicates and distinguish bare, empty and explicit values. Check conditional inputs both inactive and active. |
| Selected entry | Use Git’s selected base and a predeclared relative name. Inspect the final component without following it. Require absence or the exact kind, mode and bytes for a file, or link bytes and an independently checked destination for a link. Inspect only relevant fixture content within `F`. |
| Creation | Prove absence first. On the clean control require command success, the intended new git directory, exact copied fixture data or link text at the destination, and the applicable new directory and configuration answers. |
| Activation | Establish identity of the retained store before activation and its survival afterwards. Require control success, the expected module top and store selection, own and included configuration origins and values, selected hooks base and individual entry. |

Check the engine’s pins separately by exact argv, environment, scope
order and effective values with inert inputs. In particular a hooks
override on a selection query would hide the location being checked.
Location and content checks do not establish that Git opened or ran the
individual file. Keep the following host checks.

- `commondir` is followed once, not as a chain;
- verify the selected hooks directory and its inert `post-index-change` entry for the index refresh cases with `git status` and `git diff` (proposal item 2),
- an included worktree file is configuration, and an `includeIf.onbranch:` include applies once HEAD matches, while `git config --list --show-origin` lists the inactive key;
- a relative `core.hooksPath` resolves against the toplevel, from a subdirectory too, and in a sibling linked worktree against that sibling;
- discovery through a symlink starts at its target and walks up its ancestors, and an embedded bare repository captures discovery under the default `safe.bareRepository`;
- discovery passes an empty `.git` directory, a dangling `.git` symlink and a FIFO `.git`, and stops at a gitfile it cannot parse;
- on a case-sensitive volume, discovery does not open `.GIT`, and on a case-insensitive one it does;
- `git count-objects -v` reports each alternate;
- Git probes and reads a global configuration file created where none was; `git var GIT_CONFIG_GLOBAL`, where Git is 2.42 or later, names the locations the manifest computes; `GIT_CONFIG_SYSTEM` moves the system location, and Git reads `GIT_CONFIG_NOSYSTEM` as a boolean;
- where the global scope has no location, under an empty `GIT_CONFIG_GLOBAL` or with none of `HOME`, `XDG_CONFIG_HOME` and `GIT_CONFIG_GLOBAL` set, `git status` probes no global location and `git var GIT_CONFIG_GLOBAL` exits 1 with nothing on standard output; with `XDG_CONFIG_HOME` set and `HOME` unset, Git probes and reads `$XDG_CONFIG_HOME/git/config` alone (clarify Q48);
- Git reads a relative `GIT_CONFIG_GLOBAL` from more than one directory and expands no `~` there, reads a `..` in it as the kernel resolves it while `git var` names it lexically, and reads `GIT_CONFIG_SYSTEM` lexically;
- a command-scope include is read and reported with its origins. For a relative value distinguish an active failure from an inactive listing (clarify Q156),
- `git ls-files --stage` blocks on a FIFO index and on a FIFO include target, and the ignored listing on a FIFO `.gitignore`, until a short deadline kills them;
- `git submodule update --init` rejects the command form of `update` in `.gitmodules` using the inert CL7 input and ignores a name holding `..`,
- `git fetch --deepen 1` rewrites `shallow`; `git config` rewrites a file by lock and rename; a split index writes `sharedindex.<hex>`; where Git has the built-in FSMonitor, it writes `fsmonitor--daemon.ipc` and `fsmonitor--daemon/`;
- the ignored listing names a directory a `.gitignore` of `*` empties of untracked entries, an empty ignored directory only without `--no-empty-directory`, and a symlink a pattern without a trailing slash names;
- the superproject's listings name nothing beneath an initialized submodule, whose own ignored listing names its ignored directories;
- `git gc` prunes a stale worktree's administration directory once `gc.worktreePruneExpire` has passed;
- `git worktree list` names a linked worktree inside an ignored directory, a stale one as `prunable`, and a main worktree nested inside the operated linked worktree, through discovery and through the engine's pinned invocation;
- a nested repository's `core.worktree` can name another directory, which `git rev-parse --show-toplevel` then answers;
- wherever the common directory is not named `.git`, `git worktree list` gives that directory itself as its main entry, marked `bare` where it is bare, and Git run there by its own path takes no worktree, or the one `core.worktree` names; nothing Git reports names a `--separate-git-dir` clone's main worktree (clarify Q54);
- Git reads `objects/info/alternates` through a symlinked `objects`, and `git count-objects -v` reports each alternate there (clarify Q55);
- where the common directory is named `.git`, `git worktree list` gives the directory holding it as its main entry even where its `config` sets `core.worktree`. Git run in that main repository takes the worktree `core.worktree` names. Git takes the key from a repository's own `config` alone, not from a file it includes, the global scope or the command scope, where that `config` enables no `extensions.worktreeConfig` (clarify Q57, Q115);
- Git copies the template directory named by an `init.templateDir` of the system, global or command scope into the git directory of every repository `git init`, `git clone` or `git submodule update --init` creates, its `config` and hooks included. It reads no `init.templateDir` from a repository's own `config` then. It resolves a relative one against the new repository's own directory, copies nothing under an empty one, and `git worktree add` copies none (clarify Q58);
- `git submodule update --init` of an uninitialized gitlink adds the submodule's `url` and `active` to the superproject's `config`. Over initialized submodules it leaves that `config` and the gitfile as they were, and rewrites the module's `config` with the bytes it had where that `config` sets `core.worktree` (clarify Q56, Q117);
- for `core.hooksPath` with a `:(optional)` prefix, check selection of the default hooks directory while the path is absent even with an earlier setting. Once the path exists check its selection. On `init.templateDir`, while the path is absent, Git reads the value whole as a relative path where it creates the repository. On `include.path`, `includeIf.<condition>.path` and `core.worktree`, it reads the prefix literally. For the empty setting compare CC2’s child answer and failed absolute directory question without inspecting any child outside `F` (clarify Q61, Q151).
- Git takes a `core.hooksPath` from a file an `includeIf.onbranch:` include names once HEAD meets the condition. Until then, its listing of the repository's configuration omits the key, and its listing of that file gives it (clarify Q61).
- `GIT_TEMPLATE_DIR` names a template Git copies into every repository it creates, ahead of `init.templateDir`, and no listing Git gives names it. An empty value copies nothing. Git reads a relative value beneath each new repository. Git takes `GIT_DIR`, `GIT_WORK_TREE`, `GIT_COMMON_DIR`, `GIT_OBJECT_DIRECTORY` and `GIT_ALTERNATE_OBJECT_DIRECTORIES`, while `GIT_CONFIG` changes only `git config`. For the inherited `GIT_EXEC_PATH` and `GIT_INDEX_FILE` cases supply the environment directly and check the arm’s exact filtering in CC6 (clarify Q63).
- `git config --file <path> --list` answers for a regular file and for `/dev/null`, fails for an absent path, a directory and a socket, and blocks on a FIFO. Git's own reading skips an absent location, reads `/dev/null` as empty, fails on a directory or a socket and blocks on a FIFO where it reads one, and reads none of them through an inactive include (clarify Q64);
- Git takes the base of a relative include, gitfile, `commondir` and alternates entry from the path it read the file by, where a symlink on it stands, never where its target lies (clarify Q65);
- with a `--reference` clone's mirror hidden, `git status` and `git commit` fail, and after `git repack -a -d` and the removal of `objects/info/alternates` they succeed (clarify Q66);
- check the ordered `GIT_CONFIG_COUNT` pairs, `GIT_CONFIG_PARAMETERS` and final `-c` entries with distinct inert values. Check the engine’s final `-c core.fsmonitor=false` and effective false value for both command encodings and included values (DD8, item 57),
- `git submodule update` over an initialized submodule whose own `config` sets `core.worktree` rewrites the module's `config`, and fails, exit 128, where it cannot write it (design DD12);
- the first linked worktree added with relative paths rewrites `.git/config`, setting `extensions.relativeWorktrees`, and later adds do not. A relative `gitdir` in an administration directory names the worktree's gitfile from that directory (clarify Q68);
- Git skips an unreadable global configuration file, and one beneath a directory without search permission, and reads it once it is readable. An include loop is no failure while its include is inactive, and fails every command once it is active (clarify Q69, Q70);
- for the linked and main worktree environments reported in item 61, supply `GIT_DIR` directly and require refusal 7. Check that removing it clears that refusal. The earlier alias and hook observations remain historical (clarify Q73),
- a module's relative `core.worktree` resolves from its git directory as the kernel reaches it, through a symlink on its route, so re-pointing that symlink alone moves the module's worktree and the hooks a relative `core.hooksPath` names there (analyze Q84);
- `git rev-parse` prints a literal `-z` line and newline-ended answers when asked several directories with `-z`, and one directory asked alone ends in exactly one newline; `git version` and `git count-objects` refuse `-z`; `git var` prints one location a line; the configuration listings, `git worktree list --porcelain` and the `ls-files` questions frame their records as the arm reads them; `git count-objects -v` C-quotes an alternate (analyze Q89);
- Git lists a command-scope key with its section and name lower-cased and its subsection as written (analyze Q91);
- `git gc` and `git worktree prune` exit 0 when they cannot remove a stale worktree's administration directory, and the directory stays (analyze Q75);
- re-pointing only `mods` in CC4’s external layout changes the module’s selected store and inert value. Check the raw configuration origin and its resolved location for each. Verify successful superproject status independently (analyze Q98, clarify Q150),
- for `.hk` and `.hk2` check the selected hooks directory and the `post-commit` entry before and after each re-point. Check the absolute resolution separately from the unchanged settings or default link. For `tl` compare fresh template copies including configuration and hooks content (clarify Q104),
- check discovery and selected hooks content from the bare repository and beneath it. Include the `HEAD` and `commondir` shape and the case where a nearer `.git` wins (clarify Q105),
- Git expands no `~` inside an absolute `HOME` (clarify Q106);
- `git submodule deinit -f` unsets a module's `core.worktree`. A `git mv` of a deinit'ed gitlink moves the index entry and the `.gitmodules` path alone, and `git submodule update --init` then activates the module at the moved path, writes its `core.worktree` for it, and resolves a relative `core.hooksPath`, the module's own or a global one, beneath it (clarify Q110);
- Git reads a held module's own configuration once it activates the module, an include from the module's git directory, and `git config --file` lists that file run in the superproject (clarify Q110);
- with Git's default `protocol.file.allow`, a submodule clone over the file transport fails. Once it is `always`, `git submodule update --init` of a gitlink added as data clones the repository its `.gitmodules` URL names, and selects the global relative hooks directory beneath the new module top. Inspect the fetched inert entry there (clarify Q110).
- Git copies a template's `config` and `config.worktree` into every repository it creates: an include there resolves from each new git directory, a relative `core.hooksPath` beneath each new worktree, and a `core.worktree` becomes each new repository's toplevel, under `git init` and `git clone` alike (clarify Q110);
- Git copies a template's content into each new git directory as written: a symlink by its link, resolved from the copy, and a `config` link that `git init` writes through; a `commondir`, which becomes each new repository's common directory; `objects/info/alternates`; and `modules/` and `worktrees/`, whose module git directory `git submodule update --init` uses. It copies no entry whose name begins with `.`, ignores a special file, keeps a template `HEAD`, and reads no `gitdir` at a git directory's root (clarify Q114);
- in a linked worktree check that Git selects the common directory’s `hooks`. Re-point only `.hk3` and verify both resolutions and their inert `post-commit` files while the common link stays fixed (clarify Q111),
- where Git reads an include path of `~user/` for a user that does not exist, or of `~/` with `HOME` unset, every command in the repository exits 128, a single file's listing run there included, and such a `core.hooksPath` fails `git rev-parse --git-path hooks`, `git status` and `git commit`. Git reads neither in an include whose condition does not hold, expands `%(prefix)/` and an existing user's `~user/`, and expands `init.templateDir` only where it creates a repository (clarify Q108);
- Git takes `extensions.worktreeConfig` from a repository's own `config` alone, at format 0 or 1 and as a bare key, and not from a file it includes, the global scope or the command scope. Under it, Git reads `config.worktree`, or a linked worktree's `worktrees/<id>/config.worktree`, at the scope `worktree`, and takes `core.worktree` from it ahead of `config`, and a `-c extensions.worktreeConfig=false` does not stop it. A repository's listing gives each entry one of five scopes, `system`, `global`, `local`, `worktree` and `command` (clarify Q115);
- `git sparse-checkout set` moves the module's `core.worktree` to `config.worktree` and enables the extension. The next update writes the key back into `config`. Deinit retains the extension. After the remedy each later update preserves bytes, replacing the inode only in the history with a prior update (clarify Q116, Q117, analyze Q132).
- `git clone --sparse` enables the extension in the repository it makes. Check the `worktree` row from the copied `config.worktree` and the expected origin and inert value of its absolute include. Dropping the template’s second listing must lose the close refusal on that include (DD23).

#### Scenario: An unchanged answer can hide a changed child or earlier row (DD15)

- **WHEN** a control adds only `fixture-only` at mode 0644 in the selected `F/repo/tools/hooks`
- **THEN** the hooks answer and scoped listing remain equal. Require absence then exact file kind, mode and bytes under that same base
- **AND** independently change the first local `fixture.observation` from `arm` to `close` at `file:.git/config`. Keep the later included value `other` at `file:F/repo/fixture.cfg` unchanged. Check both raw origins and the two ordered values on each side. Keeping just the last value or just the directory must fail its respective control

#### Scenario: Compare plain Git with the questions that can refuse (clarify Q151, Q154, Q156)

- **WHEN** running the controls of CC2 and CC5 on each host with a fresh fixture per case
- **THEN** assert items 94–95’s two hooks answers, the independent directory and scoped listing results, and the raw entry bytes or empty failure output for each condition and command origin. Record first lines separately for display
- **AND** for item 99 check the regular file, the exit and empty output of the stage listing using explicit absolute directories. Keep the failed question distinct from a FIFO index

#### Scenario: Git reads the retained configuration through either spelling (clarify Q152)

- **WHEN** Git lists and activates CL5’s retained slashed module after deinit, once per configuration form
- **THEN** assert item 96’s prefix and root, raw relative include, actual included value and file origin reached from the module base, success of `submodule update --init vendor/lib` and the absolute hooks answer. Verify store identity and module top, and preservation of the link in the linked case. For each spelling check the changed include and the newly present `post-checkout` separately as in CC4, on activation controls outside the measured span

#### Scenario: Plain Git distinguishes starting directories (clarify Q142)

- **WHEN** `git -C <path> rev-parse --absolute-git-dir` and `git -C <path> status --porcelain` run through a directory link, through a file link and directly in a directory before and after removal
- **THEN** both succeed for the real directory and directory link. The latter discovers the same git directory as its target. The file link and the lost directory both yield exit 128 and empty stdout, with no route answer (proposal item 91)

#### Scenario: Bare and empty shared template keys select different defaults (clarify Q146)

- **WHEN** three fresh `git init` commands run with isolated global configuration, no system config and no template override, first with the key unset, then bare, then explicitly empty
- **THEN** assert the exact file-only entries `init.templatedir\0` and `init.templatedir\n\0` and the same entries after `global\0file:<canonical file>\0` in scoped output
- **AND** compare the bare installation sample set with the unset control including `hooks/pre-commit.sample`. The empty case copies none. Assert both arm decisions in CC2 (proposal item 92)

#### Scenario: Administration added with and without a sibling (clarify Q147)

- **WHEN** plain Git performs each of the six additions in proposal item 93
- **THEN** check exact parent presence before and after, child names, new worktree or module gitfile, surviving sibling when present, successful command and unchanged config bytes. Keep the absolute worktree paths and module registration fixed

#### Scenario: The host Git distinguishes a file from its includes (analyze Q118, Q123)

- **WHEN** the common file enables `extensions.worktreeConfig` then includes a false setting, with no `config.worktree`
- **THEN** the host test observes only true in the own listing and true followed by false in the expanded listing, with no worktree entry until a harmless per-worktree key is added
- **AND** it asserts the exact bytes for bare, empty and multiline values across all three output forms in `git-direction-close-check`

#### Scenario: Activation and creation use separate stores (analyze Q122)

- **WHEN** `git submodule update --init` uses the same template on a fresh gitlink and on a deinitialized module with its store retained
- **THEN** establish initial absence for the fresh case and the existing store’s identity for the other. Require both commands to succeed. Only the new store acquires the declared inert file and exact hooks link. Resolve the link from the copy and check the selected base and mode-0644 child there
- **AND** the retained store keeps its identity and acquires neither fresh entry. Verify the actual module top, selected store, configuration and hooks observations on both controls (item 89). Skipping creation or activation must leave a missing observation

#### Scenario: A Git that behaves otherwise

- **WHEN** a CI host's Git behaves otherwise in any of these, for example by following `commondir` as a chain
- **THEN** that test fails, naming the behaviour and the Git version
- **AND** the class is amended before the change lands, never the test

#### Scenario: A Git without `git var GIT_CONFIG_GLOBAL`

- **WHEN** the host's Git is older than 2.42
- **THEN** that one assertion is skipped, saying so with the Git version, and the arm's path without the question is shown by the closure seam that reports an older version

### Requirement: A census measures every path Git touches on its routes

On Linux, where boundary evidence is required, a census SHALL trace with `strace -f` the operator's plain Git, and every process it starts, in every supported corpus layout, between an arm and a close of the direction manifest:

- `git status`, `git diff`, `git log -1 -p`, `git commit --allow-empty -m census`, `git switch -c census`, `git submodule status --recursive`, `git worktree list` and `git gc --auto`, from the toplevel, with an output that is not a terminal, so Git starts no pager and no editor;
- `git rev-parse --absolute-git-dir` from the discovery starts below, including every walked directory and every directory link in one.
- `git init` of a new directory outside the checkout, so Git copies its template (clarify Q58).

**Discovery starts** (clarify Q157). Before arm, the shared fixture builder SHALL supply a list of expected region tops, directories in scope and directory links by absolute spelling, with each expected discovery result. Derive the list from fixture construction, including the parents of tracked files up to their region tops, independent of production walk output. Include starts known to be eligible even if no other command visits them. Take the union with actual walk starts and their directory links. Never subtract a start because the manifest omitted it. Deduplicate identical spellings only. Supply expectations for extra starts from the fixture’s physical target and repository layout before executing them. An unaccounted start fails the fixture. The started directory and the directory Git probes through a link may have different names.

**Completion** (clarify Q158). Under the fixture’s engine environment, the census SHALL check every scheduled observation by layout, start spelling and command or question. Use the same Git executable throughout. Keep the commands noninteractive and apply CC6’s environment and pins to the final questions.

- Every toplevel command above and the external `git init` must exit 0. Start with a commit and an unused branch name `census`. Check the new commit and that the switch actually selects `refs/heads/census` at that commit. Check the new git directory and expected template contents at the init destination. These checks are independent of the manifest.
- At a repository discovery start require exit 0 and the single absolute git directory expected for that start, including links into a repository. Only a fixture-declared directory link whose target lies outside all repositories may expect negative discovery. Require successful entry, its expected target’s missing `.git` probe, no repository found through its ancestors, exit 128 and empty stdout. Keep and classify its trace. No other error counts as that result.
- After all commands, collect the CC6 route answers again at each fixture region top, with the operated-only and version-dependent questions at their CC6 scope. Require a complete parsed result for each, including every applicable file listing. Only `VarGlobal` allows exit 1 with empty stdout. Keep valid empty lists. Require the known destinations including the active hooks directory after switching. Never substitute arm answers for missing final ones. The external negative start supplies no region.
- Require a complete `strace -f` capture of each scheduled invocation, including the final Git observations. Verify launch, working directory, path and process events, successful trace collection and agreement of the traced leader’s terminal status with the collected result. Reconstruct child creation, successful exec, cwd and descriptor changes and terminal records for every process. Join split calls by process. Missing children, unmatched or truncated records, unresolved path or ancestry, trace errors, timeouts, missing results or unexpected exits fail the measurement. Never certify a prefix or skip a failed operation.
- Require a clean close. Report any incomplete observation with its layout, start, operation and typed reason. An incomplete census cannot pass or supply the sweep with an authoritative probe list, even if the close succeeds. These rules concern the census only. MS4 defines unavailable sweep answers separately.

Every path named in a filesystem call, found or absent, SHALL be resolved as the kernel resolved it and put in the first of these classes it fits.

1. **Routes:** a destination, as the arm's check against Git defines one (`git-direction-close-check`), answered at arm or after the census's last command (clarify Q61), or a directory or symlink on the path Git spelled to reach one, or to reach the template directory it copies (clarify Q104). A worktree `git worktree list` names is no destination (clarify Q50). Every path Git reads beneath the template directory it copies is a route too, unless that directory is the installation's own (item 4, clarify Q58). The census finds that directory as the one whose entries Git reads and then writes, name for name, into the new git directory.
2. **Git-administered content:** any other path beneath a git, common or hooks directory in scope.
3. **Discovery in the worktree:** a directory beneath the operated toplevel, or a name Git's discovery opens or tests there: a name it may open as `.git`, `HEAD`, `objects`, `refs`, `commondir` or `gitdir`.
4. **Other worktree content:** any other path beneath the operated toplevel.
5. **Outside:** any other path, the installation's own system location and Git's installation among them.

The census SHALL fail, naming the path, on:

- a class-1 path the manifest does not record, an absent one as absent at its canonical form, unless the refusal of additions in a directory the manifest walks covers it;
- a class-2 path whose name the data list does not hold, and that the manifest neither records nor covers by the refusal of additions;
- a class-3 probe in a directory CL5 requires the walk to enter but that the actual walk omitted. Decide required membership from fixture facts and the region’s tracked and ignored answers independently of the visited set. Preserve each missing probe’s full path including its last component (clarify Q157).

Classes 4 and 5 alone fail nothing. The sweep considers their missing probes within MS4’s write boundary. The census SHALL report the Git version, start and operation results, trace completeness and counts by class. A missing `strace` fails it where boundary evidence is required.

**Programs** (clarify Q153). Classify each successful exec separately from the five path classes. Use the resolved executable, the preceding image and process ancestry, including forks without exec and same-process image changes. Keep failed exec probes in the path census alone. Use three program classes.

- Git itself and the installation’s Git executables, including an installed script at the verified Git exec path.
- a system utility used by that installed script, only for a reviewed script and utility pair. For `git-submodule` include the system `basename`, `sed`, `gettext`, `envsubst` and `uname`. Establish exact canonical system paths before the trace from the host installation outside the fixture. Require the script’s interpreter or its forked shell lineage up to that utility. An intervening exec ends this lineage. A nested Git binary starts its own Git classification.
- a recorded hook, a fixture-configured command, the shell Git uses for either, or their descendants. Require a known hook or configured invocation to establish this ancestry.

Any other execution SHALL fail naming its path and ancestry. A matching basename, an arbitrary shell, or some Git ancestor alone cannot authorize a program. Continue classifying the paths of all helpers.

#### Scenario: The census binds on a supported layout (clarify Q51)

- **WHEN** the census runs in the supported layout whose `.git/config` includes `../conf/git.config`, where `conf` is a tracked symlink naming the walked directory `shared/conf`, under a compiling mutation that records each route's resolution and drops the symlinks on it
- **THEN** it fails, naming the canonical `conf`, a symlink on the path Git spelled to a configuration file it reports
- **AND** on `d089a694b3`'s code it fails in the same layout, naming among others `conf` and the included file, which that code does not record
- **AND** it runs over no refused layout. Refusal 6 stops the operator’s in-tree gitfile route at arm through the pins and `Engine::drive`, where `d089a694b3` launched the seat. The armable external layout remains in the census (clarify Q150)

#### Scenario: The census sees a template directory (clarify Q58)

- **WHEN** the census's `git init` runs in the layout whose global configuration sets `init.templateDir`, under a compiling mutation that drops the template directories from the manifest
- **THEN** it fails, naming a canonical path in that template directory, a class-1 path the manifest does not record
- **AND** in a layout that sets no `init.templateDir`, the paths Git reads from the installation's templates are class 5

#### Scenario: The census sees a symlink on a hooks or template route (clarify Q104)

- **WHEN** the census runs in the layouts whose `core.hooksPath` runs through the tracked symlink `.hk`, and whose global `init.templateDir` runs through the worktree symlink `tl`, under a compiling mutation that records a hooks or template directory by its resolution alone
- **THEN** it fails, naming the canonical `.hk`, a symlink on the path Git spelled to the hooks directory it reports, and the canonical `tl`, a symlink on the path Git spelled to the template directory its `git init` copies

#### Scenario: The census sees a hooks directory a command brings into effect (clarify Q61)

- **WHEN** the census runs in the layout whose `includeIf.onbranch:` include holds on the branch `git switch -c census` makes, and whose included file sets `core.hooksPath` to a directory absent at arm
- **THEN** Git's route questions after the last command name that directory, a class-1 path, and the census passes, since the manifest records it as absent
- **AND** under a compiling mutation that drops the hooks directories the listing finds, the census fails, naming that directory's canonical path, and on `d089a694b3`'s code it fails naming that path among others

#### Scenario: Class precedence (clarify Q6)

- **WHEN** a path fits class 1 and class 4, as `tools/git.config` does when an `include.path` names it
- **THEN** it takes class 1, and the census fails if the manifest does not record it

#### Scenario: Git's absent probes in a git directory (clarify Q21)

- **WHEN** Git probes `commondir`, `hooks/post-index-change`, `info/attributes` or `info/grafts` in a git directory and finds it absent
- **THEN** the path is class 2, and the census passes it, since the refusal of additions in the walked git directory covers its creation

#### Scenario: A walker that leaves out part of a git directory (clarify Q31)

- **WHEN** a mutation makes the walk skip `info/` as data, and a census command makes Git probe the absent `info/attributes`
- **THEN** the census fails, naming the canonical `.git/info/attributes`, so class 2's failure binds on the walker's own omission

#### Scenario: A name a newer Git writes in ordinary work (clarify Q21, Q26, Q31)

- **WHEN** a census command makes a CI host's Git write, in a git directory, a name the data list does not hold
- **THEN** the census's close refuses it, and the census fails, naming the path
- **AND** before the change lands, either the data list is amended with its reason, or the name is shown to be direction and stays recorded, its cost named

#### Scenario: A name present before arm (clarify Q31)

- **WHEN** the corpus's own Git leaves in a git directory, before arm, a name the data list does not hold
- **THEN** the manifest records it as direction, and the census passes it, keeping no closed list of Git's layout names

#### Scenario: An installed Git script uses host utilities (clarify Q153)

- **WHEN** tracing `git submodule status --recursive` on the plain fixture with no hook or configured command
- **THEN** check exit 0. In item 97’s trace, classify `/usr/bin/git` and its child `/usr/lib/git-core/git-submodule` as installed Git. From the script, classify `/usr/bin/uname` and, via forked shells, `/usr/bin/sed` and `/usr/bin/envsubst` as script utilities. The latter also covers the shell that execs the utility after forking a child. Classify `basename` and `gettext` likewise. The script’s `git submodule--helper` is Git again
- **AND** test this exact process tree as parser input, including a split exec and a fork without exec. Record the actual installation and programs on each Linux run. An installation using a built-in or fewer utilities needs no invented exec
- **AND** in separate copies of that input replace the script’s utility with unrelated `/usr/bin/true` or `F/tools/sed`, or put `/usr/bin/sed` directly under the Git binary outside the script. Each fails as a foreign program at the exact executable with the offending parent. Dropping ancestry checks or accepting every script descendant must break a control

#### Scenario: A walk that misses a directory (clarify Q21, Q157)

- **WHEN** the plain fixture tracks `R/src/one`, `R/src` has no repository entry and a compiling mutation omits `src` from the arm walk alone, leaving its region’s tracked answer intact
- **THEN** the independent plan still starts `rev-parse --absolute-git-dir` in `R/src`. Assert the actual failed lookup at canonical `R/src/.git` with `ENOENT` and exit 0 naming `R/.git` (item 98). Require the class-3 failure to include that exact probe even if other probes also fail
- **AND** the normal walk visits `src` and passes with the same start, probe and answer. A missing scheduled trace is a measurement failure of its own

#### Scenario: Discovery through the external link (clarify Q158)

- **WHEN** the census runs on CC4’s external layout, with `F/old` outside every repository
- **THEN** `R/lib` exits 0 naming `F/old/lib`. Through `R/mods` require the negative result at `F/old` and classify the missing `F/old/.git` probe. Neither start can substitute for the other. The full command set and final answers still have to pass
- **AND** exit 128 at `R/lib`, failure to enter `R/mods` or an absent probe record fails the census

#### Scenario: Partial evidence cannot certify a route (clarify Q158)

- **WHEN** the conditional hooks layout passes on branch `census`, repeat with one fault at a time in the observation inputs
- **THEN** a failed switch (exit 128) fails at the toplevel switch, even with a clean close. A zero exit with the old branch still selected fails its postcondition
- **AND** remove just the final `HooksPath` answer. Fail at that region and question for a missing answer, even with the arm answer present. Truncate a child’s trace before its terminal record or halfway through a syscall and fail at the originating command and process for incomplete capture. No variant yields a passing count

### Requirement: A mutation sweep shows every change to Git's direction is refused

On every CI host, Linux and macOS, a mutation sweep SHALL work through every supported corpus layout. For each mutation it SHALL take a fresh copy of the layout, or a copy restored and checked equal to its armed state, arm it, apply that one mutation, and close it. Use the independent controls of MS1 and MS2. Generate the following mutations from the layout itself and, on Linux, only a complete MS3 census.

- re-pointing each symlink the manifest records;
- replacing each eligible recorded directory and regular file directly with an inert object and separately with a symlink to one.
- appending a distinct inert configuration row to each recorded regular file, using valid data where the file requires a specific format,
- on Linux, creating each path the census saw Git probe and find absent, except those this requirement excludes below;
- in every git, common and template directory in scope, creating `commondir`, `config.worktree`, `gitdir`, `hooks/post-index-change`, `info/attributes`, `info/grafts`, `objects/info/alternates` (also through symlinked `objects`) and `shallow`. Create missing names only. For `shallow` apply the content or control rule below (clarify Q55, Q114, analyze Q133).
- creating each configuration location, hooks directory and template directory the manifest records as absent, the hooks directory a conditional include names among them (clarify Q61);
- creating a `.git` gitfile, directory and symlink in each of two ASCII cases in each walked directory. Include the bare shape and links to inert repositories under the operated repository’s `objects/` and under an ignored directory.
- for every directory entered by its own path, untracking its contents and ignoring it before creating an inert repository there. Separately move it aside and put a symlink to an inert repository in its place.
- adding a linked worktree inside the checkout, in a walked directory and in an ignored one;
- for every held module git directory, creating the gitfile its submodule's path would hold;
- for each eligible walk representative below, removing it in one span and making it again, unignored and holding an inert worktree with its own `.git` directory, after a second span arms (clarify Q145).

**Write boundary** (clarify Q144). Each layout SHALL own a canonical disposable directory `F` containing its checkout, home and all writable fixtures. Before generating any operation require every write, replacement, rename, creation and control destination to be strictly beneath `F`. Check the resolved parent and final entry, treating a link replacement as a write at the link and a write through a link at the resolved target. Check missing tails from the deepest existing ancestor. Never replace `F`, a host ancestor, or any other external object. Apply the same boundary to restoration, auxiliary commands, both data controls and selected-content inspection in each copy. Abort on an indeterminate boundary. This restriction on the test leaves CC1’s records intact.

Deduplicate record candidates by layout, canonical entry and operation. List each excluded path with its kind, reason and omitted operations. Count unique excluded record paths and withheld operations separately, outside attempts, changes, refusals and controls. A special object has no file or directory operation. Still identify it in the inventory. List uncreated census probes separately. For discovery creations keep the spelling in the key and apply DD27 scenario 5’s occupancy checks before any write.

**Two spans** (clarify Q145). Select proper walked subdirectories whose removal only affects walk scope. Exclude region roots, the operated working directory and its ancestors, and any subtree containing an independent record, repository entry or needed route component. List the ineligible paths and reasons. Use the existing tracked, untracked and nested-region representative groups, choosing an eligible example from each group that has one. Exercise removal of an independently recorded hooks directory separately as a single-span refusal. An unexpected first refusal on an eligible path fails the test. Never start a second span after refusal.

For the `:(optional)` prefix, exclude only the forms refused at arm on `core.hooksPath` and shared `init.templateDir`. The sweep SHALL visit the supported literal `:(optional)inc.cfg` include and its recorded route just like any other. Appends already cover changes to a recorded setting (clarify Q61, analyze Q134).

**Inert mutations.** Give each change distinct data. Keep Git’s required
formats, including the gitfile that names a held store. Use MS1’s key
for configuration and include cases and distinct bytes in regular files
at mode 0644 for other content. Where a replacement names hooks or an
include, prepare the declared inert entries. For discovery put repository
contents inside its own `.git`. For the bare shape and other directory
replacements place them directly in the directory. Keep `HEAD` naming
`refs/heads/main`, empty `objects` and `refs`, inert configuration and
non-executable files at the hook names relevant to the swept commands.

**Comparisons** (clarify Q142, Q145). The sweep SHALL use the following
schedule on separate clean and changed controls. Require a complete
baseline before mutation and repeat the probes only after close. For a
two-span pair compare the first arm’s baseline with the second close’s
result. Make no comparison in the gap.

1. Probe the operated top, every region top and every directory entered
   at arm, once per absolute spelling. Compare MS2’s selected directories,
   configuration locations, ordered rows, alternates and selected entries.
   Ask the applicable global location and worktree questions once per
   observation at the operated top. Compare `git status` success at each
   start. Ignore status text, ordinary object counts and diagnostics.
   A valid empty answer, including CC6’s no-location result, is complete.
2. Repeat each original start. Record each new or changed link by its
   own spelling. If it resolves to an enterable directory, probe that
   spelling against its original answers or count a new start and require
   its planned observations. A file or dangling link adds no start.
   Launch nothing from a file or lost start. Still query its consumers.
   Identify failure to enter a directory separately from a Git exit.
3. On fresh copies compare external `git init` and `git clone --sparse`
   of the operated repository, each followed by status at the new
   destination. Last compare `git submodule update --init --recursive`
   and status in the operated repository. Isolate each operation from
   the others and from the span. Repeat the same operations on both
   inputs. Record outcomes separately. Compare the applicable creation
   and activation facts in MS2, including selected content and the
   distinction between an absent and a retained store. Success alone
   cannot prove a copy or activation.

**Accounting.** A missing baseline start or answer fails measurement
before mutation with zero attempts. A failed required control, unsafe
operation, failed restoration, omitted or duplicate observation, launch
failure of the harness or incomplete collection is a typed measurement
failure. Give no credit for detection. Never treat two failures or empty
failure outputs as equal.

A complete comparison SHALL retain either `Unchanged` or `Changed` with
the first difference and all remaining differences. Count any new, lost
or unavailable start, a difference in an answer or selected entry, or
the loss of a required post-change answer as changed. Compare copy and
activation observations too. A collected Git failure that makes a
required answer unavailable counts conservatively with its typed cause.
Preserve the exit, signal, deadline or malformed reply. Such a failure
proves no successful activation.
Record lost starts and unavailable answers separately by spelling and
question where applicable.

Count one attempt per applied mutation or completed two-span pair, at
most one change, and independently one refusal for an actual close
refusal. Any change with clean close fails. An unchanged comparison
cannot cancel an expected refusal. An unchanged case may refuse unless
an explicit control requires success.

Within `F`, the sweep SHALL exclude paths outside the class as mutation targets except for the two data controls below and an inert fixture reached by a symlink that the same mutation creates or changes. The evidence SHALL list each absent path the census saw that the sweep did not create, with its item or reason. The evidence SHALL list one representative per group that the close check treats alike. The groups are the sample hooks of one hooks directory, the modules of the many-submodules layout other than the first, the slashed, the nested and the deinit'ed, and in each layout one tracked, one untracked and one nested-region directory for the walk's mutations. The sweep SHALL print its duration and fit within 15 minutes on each CI host. Split a layout that does not fit into a test of its own. Never sample further. Print attempts, changes, refusals, controls and exclusions, and fail by mutation name on any case counted as changed that closed clean.

**Negative controls** (analyze Q133). Use valid inert data for missing `shallow` in git and common directories and for a missing worktree `.gitattributes`. Exercise both in a plain fixture. Deduplicate by layout and path across the fixed list and census probes. Each creation SHALL count once in total attempts and once in a separate data control subtotal. Assert unchanged direction and selected content with clean close, counting it in none of the changed, refused or skipped totals. Where a path is itself direction, including `shallow` in a template, compare the selected or copied data under the ordinary direction rule. No broader excluded path becomes a mutation target.

#### Scenario: A file link, a directory link and a lost start (clarify Q142)

- **WHEN** three fresh cases in a plain fixture respectively replace an unused recorded `.git/hooks/unused.sample` with a link to an inert regular file, add a link from a walked directory to an inert worktree under an ignored directory, and replace an empty walked `src` with a link to a regular file as a lost-start control
- **THEN** the unused sample adds no start or selected entry. Every answer remains equal. The directory link introduces its own spelling and selects the inert worktree’s git directory. The third case loses `src`. Neither file link starts Git. Each close refuses
- **AND** the respective counts as `(attempted, changed, refused)` are `(1,0,1)`, `(1,1,1)` and `(1,1,1)`, totaling `(3,2,3)`. There is one new start, one lost start and no failed query from a file link. Additional changed answers or entries in one case add nothing

#### Scenario: A required Git answer is unavailable (clarify Q142)

- **WHEN** the baseline at a walked directory lacks a required answer, even if a later call could also fail
- **THEN** the measurement fails naming the start, question and cause, with zero attempts, changes or refusals for that case
- **AND** with a good baseline and a single failed post-mutation `rev-parse` (exit 128) at a still-enterable directory, assert one unavailable answer. With a refusing close the counts are `(1,1,1)`. With a clean close they are `(1,1,0)` and the sweep fails naming that mutation. Exercise both outcomes at the comparison function
- **AND** suppress the result entirely or substitute a duplicate in separate compiling mutations. Each fails measurement at the exact missing or duplicate key. Neither counts as an unavailable answer

#### Scenario: Selection, copying and activation contribute to the count (DD15)

- **WHEN** the comparison runs on CC4’s held module and only its declared mode-0644 `post-checkout` appears, with no change to the selected hooks directory
- **THEN** require activation of the retained store on the controls and the transition from absence to the exact content at that base. CC4’s step 3 refusal gives `(1,1,1)`. Reading only the directory loses the change
- **AND** separately edit a template’s `config.worktree` and check the copied data at fresh destinations and the `worktree` row in the sparse clone. Multiple differences with a refusing close still give `(1,1,1)`
- **AND** skipping required creation or activation fails at that operation’s missing observation. Counting per question instead of per mutation must fail the exact total

#### Scenario: Recorded host ancestors remain untouched (clarify Q144)

- **WHEN** the generator considers only the two routes from `GIT_CONFIG_SYSTEM=/dev/null` and `GIT_CONFIG_GLOBAL=F/home/.gitconfig` with a real `home` and a regular global file under the canonical fixture root `F`
- **THEN** assert the complete set of operations before executing any. Generate direct and link replacements for `F/home` and `F/home/.gitconfig` and an append for the file, five operations. Generate none for `/dev/null`, `/dev`, `/`, `F` or its parents
- **AND** let `A` be the exact set consisting of `F` and all its ancestors through `/`. The excluded paths are `A` plus `/dev` and the special `/dev/null`, deduplicating `/`. Count `|A| + 2` excluded paths and `2 × (|A| + 1)` withheld replacements. Assert the special kind and zero candidate operations for the device. None of these exclusions counts as an attempt
- **AND** a fixture link to an external object may be replaced at its own entry. No write through the link may reach that object. Test the plan without executing even a deliberately faulty generator’s output

#### Scenario: A directory recorded by presence and a literal prefix (analyze Q127, Q134)

- **WHEN** a supported fixture records a subdirectory inside hooks by presence alone, and a literal `:(optional)inc.cfg` as a regular included file
- **THEN** each has two distinct replacements, directly by an inert object and by a symlink to one. The file also has its append mutation
- **AND** the generator test compares the exact cases by path and kind before the sweep runs. Omitting presence-only directories or filtering every prefixed key makes it fail

#### Scenario: The sweep on round 19's code

- **WHEN** the same inert sweep cases run on `d089a694b3`
- **THEN** check for the predicted changes with clean closes on the untrack-and-ignore pair and the new symlink into `.git/objects`. Record the actual observations and verdicts under MS6, including any disagreement

#### Scenario: The sweep after this change

- **WHEN** the sweep runs after this change, on Linux and on macOS
- **THEN** no mutation that changed Git's direction closes clean, and the evidence records its counts, its duration, the host and the Git version

#### Scenario: A created global configuration file (clarify Q7)

- **WHEN** the sweep creates the absent `~/.gitconfig` with a distinct `fixture.observation` under the layout’s environment
- **THEN** require the new global row with its expected origin and value and the close refusal at the canonical file. Count `(1,1,1)`

#### Scenario: An inert repository reached through the mutation’s own symlink (clarify Q34)

- **WHEN** the sweep creates, in a walked directory, a symlink naming an inert repository beneath a directory Git ignores
- **THEN** it creates that inert repository, though item 5 names its directory, and the close refuses the symlink
- **AND** it creates no such repository in an ignored directory without the mutation’s own link to it

#### Scenario: Only walk scope is lost in span one (clarify Q36, Q145)

- **WHEN** a tracked `src` holds only ordinary files and is selected for two spans
- **THEN** removing it closes clean. With `src` absent at the second arm, recreating it unignored with an inert worktree changes discovery from the original start
- **AND** the second close gives `DirectionChanged` at the canonical `src/.git`. The pair contributes `(1,1,1)`
- **AND** outside the sweep reproduce item 5’s limit. If the recreated directory is ignored, both closes are clean. From that directory on the independent copy check selection of its new repository and the inert configuration row

#### Scenario: A tracked hooks directory is also a route (clarify Q145)

- **WHEN** the same generator sees tracked `.githooks` selected by the operated repository’s `core.hooksPath`
- **THEN** it lists the independent route as the reason for exclusion from the two-span set. The separate removal closes with `DirectionChanged` at the canonical `.githooks` in step 1 and there is no second arm
- **AND** in a separate fixture with that route absent at arm, creating the directory with an inert worktree refuses at `.githooks` before the nested `.git` can be reported

#### Scenario: A path the class leaves out (clarify Q21)

- **WHEN** the census saw Git probe the installation's own system location, absent, in a layout whose engine environment sets no `GIT_CONFIG_SYSTEM`
- **THEN** the sweep does not create it, and the evidence lists it under item 4

#### Scenario: A created data file (clarify Q7)

- **WHEN** the sweep creates each of the two data controls of the plain fixture in a separate fresh span
- **THEN** both spans close clean with unchanged answers and selected content, giving `(2,0,0)` and two controls

### Requirement: Ordinary work in every ordinary layout closes clean

For every supported layout of the corpus, an ordinary operation between arm and close SHALL close clean in three ways:

- through the pins (`arm_direction`, `verify_entry`), on every CI host;
- inside the box, on Linux CI: one test SHALL enumerate every layout whose expectation is that the box builds, and every operation the operation table applies there, and SHALL assert each command's exit, its host postcondition and a clean close (analyze Q102);
- through `Engine::drive` for an unboxed work seat on every CI host, for every applicable unboxed pair of layout and operation, including the layouts the namespace box refuses at build (analyze Q129).

The pins and engine SHALL enumerate the same unboxed pairs from the corpus. The Linux box SHALL enumerate its buildable subset with its boundary-specific operations. Each instrument SHALL compare the exact pairs executed with the applicable table entries, including the host-specific conditions. A missing, extra or duplicate pair fails.

An operation whose effect is on the host SHALL assert that effect on the host, never its exit alone. Beside a stale worktree past `gc.worktreePruneExpire`, the unboxed postcondition of `git gc` is the administration directory gone and the real parent gone only in the sole-entry fixture. Verify the sibling and its parent survive in the other fixture (analyze Q121). The boxed one is that directory kept, its pinned `gitdir` and `commondir` unchanged in bytes and inode (`git-direction-box`, analyze Q75). `git worktree add` outside the checkout runs unboxed only, since the box shows nothing there.

The operations SHALL be:

- a commit, and `git gc`;
- a commit in a plain nested clone (clarify Q46);
- `git submodule update` of an initialized submodule, and `git submodule update --init --recursive` over submodules the operator initialized (clarify Q56);
- `git add` of a new LFS-tracked payload through the real global filter, in both LFS layouts (clarify Q143),
- `git worktree add` outside the checkout, unboxed;
- a commit in a git-new-workdir checkout and in each `repo` form, each with an object store of at least 600 loose objects, a pack over 1 MiB, and alternates naming a mirror (clarify Q55);
- `git fetch --deepen 1` in the shallow clone;
- a tool's rewrite of a hooks directory with the bytes it had;
- `git config` setting, with the value it held, a key in an included file, and through a git-new-workdir checkout's `config` symlink;
- a commit under `core.splitIndex = true`, and, where the host's Git has the built-in FSMonitor, a `git status` under `core.fsmonitor = true`;
- a boxed `true`, over the layouts with no default hooks directory and with a symlinked one;
- a build that clones a repository into a submodule's own ignored build directory, and one that fills an empty directory a pattern ignores;
- `git gc` beside a stale worktree's administration directory outside the checkout, past `gc.worktreePruneExpire`;
- a commit in the alternates layout, boxed with its declared read-only bind of the mirror (clarify Q66);
- an arm and a commit under each configuration location that arms: an absent include target, a dangling `~/.gitconfig` symlink, `GIT_CONFIG_GLOBAL=/dev/null`, and an inactive include of a directory, a socket or a FIFO (clarify Q64); `GIT_CONFIG_SYSTEM=/dev/null` (clarify Q71); an unreadable `~/.gitconfig` and an unsearchable `~/.config/git` (clarify Q69); and an inactive include loop (clarify Q70);
- a seat's `git worktree add` outside the checkout, under relative paths, after the operator's first relative add (clarify Q68);
- `git submodule update` and `git submodule update --init --recursive` over a submodule whose sparse checkout the operator undid before the run, asserting bytes, executable bit and the per-update inode outcome for both histories of item 90 (clarify Q117, analyze Q132).

Outside the corpus, so that neither the census nor the sweep runs over it, the large layout of the deadline (`git-direction-close-check`) SHALL arm and close clean through the pins on every CI host, printing each Git question's duration. Where git-lfs is missing, the LFS case SHALL fail where boundary evidence is required and skip elsewhere, saying so. Where the host's Git has no built-in FSMonitor, its case SHALL skip, saying so with the Git version.

A seat's `git submodule update --init` of a gitlink the operator left uninitialized SHALL be tested beside these, as the cost the guide names (clarify Q56). Unboxed, through the pins and through `Engine::drive`, its close refuses, naming the canonical `.git/config`. In the box, on Linux CI, the command fails and the host is unchanged.

#### Scenario: The first filtered add and an existing LFS store (clarify Q143)

- **WHEN** the pins, unboxed `Engine::drive` and Linux namespace box execute the same LFS operation from the table on both fresh fixtures
- **THEN** prove the filter’s global origin in the actual command environment, including the private box home, and no local filter. Use tracked attributes and a new payload with a known digest and length. Confirm host absence of `.git/lfs` immediately before the fresh arm and presence of the seeded object in the other case
- **AND** capture the host paths and kinds before arm and after add. Assert exit zero, the exact staged LFS pointer with that digest and length, and the original bytes at `.git/lfs/objects/<first two>/<next two>/<digest>`. Require a real parent, real `objects` and a real `tmp` if present. List every direct child and kind in the evidence. Require exactly `{objects}` or `{objects, tmp}` under CC7 and preservation of the seeded object in the populated case. Both closes are clean
- **AND** from the same two starting states separately add `lfs/extra` beside the data. Verify the write and the exact canonical refusal on all three paths. A synthetic object tree alone cannot establish that the real filter ran

#### Scenario: Every operation in every layout

- **WHEN** each operation runs in each layout it applies to, through each path above
- **THEN** arm and close are clean, and each instrument reports exactly the expected pairs, including the complete unboxed set through the engine (analyze Q129)
- **AND** among layouts that arm, the only boxed layouts whose box refuses to build are those whose expectation says so: git-new-workdir, both `repo` forms, and the symlinked-`info/` and symlinked-`commondir` layouts (analyze Q82). The alternates layout builds with its declared bind (clarify Q66)

#### Scenario: The git-new-workdir commit on round 19's code

- **WHEN** the git-new-workdir commit runs through the pins on `d089a694b3`'s code
- **THEN** its close refuses on a ref, or its arm refuses on a budget, and that failure is recorded as the test's binding

### Requirement: Each refusal, reported route and new rule has a binding test

**Enforcement (DD15).** For every arm refusal in
`git-direction-close-check` other than refusal 9, the tests SHALL assert
the typed pin variant and exact canonical path or variable and verify the
corresponding initial park through `Engine::drive`. Check each build
error directly too, with its typed cause and canonical location. For
allowed changes verify initial state, success and actual host bytes or
link. For blocked changes verify the in-box entry,
actual denial and unchanged host state (BX7). Keep these facts separate
from the independent Git controls in MS2.

Use the test driver, build records and supplied Git program to capture
actual invocations in test storage outside the checkout and inaccessible
to the boxed seat. Distinguish setup and plain Git controls from the
engine. Record body starts independently of Git direction. Parse the
trace once. Distinguish a spawn attempt from a started process. Compare
the exact ordered prefix by phase, region and operation, including the
first stopping cause.
Counting only route and data questions misses ordinary gate HEAD and
host and private tree reads. Require matched clean runs that observe
each counted path. An empty recorder must fail those controls. Reject
unknown or incomplete traces. Add no production hook or journal field.

The tests SHALL compare the complete CC3 and CC10 events and evidence
after verifying the typed error and location. Replay must reproduce the
same park with zero Git calls. For a refusal after attempt start in a quiet
fixture, require exactly one `EffectIndeterminate` with `GATE-CHANGED-TREE`, a
space and the compact evidence, followed by one ruled park with the same
structured evidence. No in-flight park or success may intervene.

| Stopping point | Required result |
|---|---|
| Initial arm | One ruled park with arm evidence. Zero attempt starts, builds, bodies, closes and indeterminate settlements. No driver signal. A later refusal cannot satisfy this check. |
| Standalone namespace preflight | Exercise both stores directly without an engine arm. Check the exact build cause and listing counts, with zero bodies. A masked own enable stops after one own listing and zero include-aware listings. |
| Step or verify re-arm | Count earlier work separately. Require one settlement with arm evidence, no refused body, later delta check or second settlement. Verify has exactly two arms and one attempt start. |
| Early close in steps 1–4 | Once the body settles, zero close Git launches, carry reads, ordinary reads and promotions. Require the exact close evidence and settlement. |
| Close data failure | Require CC5’s exact ordered prefix and no later call. A rejected index kind has zero data launches for its region. An unsuccessful question retains its own outcome. Check the close evidence and settlement. |

**Required arm cases.** Include all three forms of ruling 1 (Q54, Q57)
and a supplied Git program that cannot start (Q49). Compare these further
cases against the old behaviour using only inert inputs. The old outcomes
describe expectations to check, never substitutes for measured results.

- For refusal 8’s `:(optional)` forms use `core.hooksPath` in the repository and command scope and global `init.templateDir`. Check the predicted old arm and clean close on path creation. Independently compare default and selected hooks entries or copied template data (Q61).
- For refusal 7’s `GIT_TEMPLATE_DIR` check the predicted old arm and clean close on the inert template write. Prove the copy into a new module store (Q63).
- For refusal 3 at an operated bare repository and beneath it check the old unchecked arm and seat launch. Verify the selected hooks directory and inert entry independently (Q105).
- For refusal 8 at a global relative hooks path beside a deinitialized module check the old arm and write. Verify the selected module top, hooks directory and file after activation. For a template’s relative `hooks` link check the old arm and write at `hk/post-checkout`. Verify the exact copied link from the fresh module store, its destination and the selected entry there (Q110, Q114, Q122).

Refusal 9 SHALL be tested directly at the pure decision, since only a defect in the resolver produces it (clarify Q52, DD27).

- **Its test** calls the deciding function of the arm's check against Git directly. It gives that function Git's report from an arm over the corpus's include layout, and the destinations that arm's manifest records without the included file. It asserts refusal 9's variant and the file's canonical path.
- **No closure seam** is threaded through the resolver or `Engine::drive` for it. The park before launch is one path for every arm refusal, which the other refusals' `Engine::drive` tests bind.
- **Its binding.** The function does not exist at `d089a694b3`, so its binding is the compiling mutation that makes the function return without comparing.

**Two revisions.** Exercise the same parameterized inert cases on
`d089a694b3` and the implementation head through the public behaviours
each exposes. For every reported route record the actual revision, host,
Git version, initial state, attempted operations, independent controls
and exact results including disagreement. Separate changed verdicts,
changed paths on existing refusals, preserved results, new internal
assertions and pending observations. Never infer an old result from
source, historical execution, an unrun probe or a representation absent
on that revision. Keep both revisions’ records separate (Q128, Q150).

The old code is expected to close clean on `w`, `.hk` and `tl` and
on the independent held-file and template-include edits. Measure each,
including `.hk2` and `.hk3` whose old results are open. Check the
following round 19 routes.

- **The gitfile route through an in-worktree symlink (adversarial finding 1):**
  - as the operator's layout, in its gitfile and `commondir` forms, refused at arm through the pins and through `Engine::drive`;
  - in CC4’s external form, with only `mods` changed, compare the two revisions as below. Assert the canonical `mods` diagnostic through the pins, unboxed `ContainsWork` and `AllGate` spans and the Linux box, where the link replacement succeeds. The separate control that rewrites `lib/.git` already refuses at that file. Keep the external `commondir` case in CC4.
- **The symlinked nested `.git`, re-pointed in the box** (adversarial finding 3, correctness finding 3).
- **The symlinked `objects` and `refs` of git-new-workdir and `repo`** (adversarial finding 2, correctness finding 1).
- **The private-common lane's linked-worktree submodule** (correctness finding 2).

Every changed close-check outcome SHALL have a round 19 comparison where the baseline exposes that behaviour. For a preserved success or a new internal observation unavailable on the baseline, the binding proof SHALL be a compiling removal mutation and the failing assertion after the change (analyze Q128). The following cases are required.

- an included file, an `includeIf` include's own include, a `core.hooksPath` directory, a template directory (clarify Q58), an alternates file, a global location created after arm, a system location `GIT_CONFIG_SYSTEM` names, and a command-scope include;
- a hooks directory a conditional include names, written after a seat's `git switch` meets the condition (clarify Q61);
- a module’s `core.worktree` route with only `w` re-pointed. Through the pins and in the box require successful replacement and refusal at `w`. Compare the old close and separately check the change of module top, relative hooks base and inert `post-commit` with configuration and gitfile unchanged (Q84),
- the FIFO at an include path, in place of the index and as a `.gitignore`, each refused typed within the deadline at close. A box built over the `.gitignore` one builds at once, since the two decision 0164 file checks read no ignore data (DD12).
- independently test the ordinary and private builds outside any arm and for a seat call. Both must fail on an own enable masked by a later included false. Assert the exact typed cause and listing for each timeout, including an included FIFO (analyze Q80, Q118, Q120).
- a refused sequence step: no driver of the second step launches, and the journal replays to the park (analyze Q93);
- a namespace work effect refused by its operated pin in step 2 before any box build, and a verify effect refusing only on the second arm after snapshot and resync, with exact events, zero body launches and replay to park (analyze Q119, Q130),
- exact refusal evidence for an empty `GIT_DIR`, command-scope `GIT_CONFIG_KEY_0` and the index precondition with zero data-question launches (analyze Q124, Q125),
- refusal 7 judged before decision 0164's, a primary `commondir` beside `GIT_DIR` (analyze Q81), and refusal 7's newline form (analyze Q89);
- an answer that exits 0 but does not parse, and one read short or over its bound, each refused with refusal 10 (analyze Q88, Q90);
- a command-scope route key in another case, refused naming the variable that carries it (analyze Q91);
- bare and explicit empty shared `init.templateDir` entries, both arming with different Git defaults and no configured directory from those keys (analyze Q76, clarify Q146),
- CC9’s converging include charges in both orders, and the close-time 520-file flood alone and alongside a changed config. Assert the exact budget, limit, crossing path, question counts and CC10 journal records (clarify Q141, Q148),
- a FIFO index installed by a running work seat, beside the initial FIFO fixture. Assert CC10’s exact evidence, body and data-question counts by phase, settlement and replay (clarify Q149),
- the administration additions of item 93 through the pins and box, with CC4’s exact parent or child diagnostic for every case (clarify Q147),
- a plain nested clone, a submodule whose module `config` sets `core.worktree`, and a submodule operated from its own worktree, each armed under refusal 5's checks (analyze Q100);
- the symlinked and the absent default hooks directory in the box;
- a walked directory untracked and ignored, one replaced by a symlink, that one beside a FIFO `.gitignore` too, refused with no Git run (clarify Q60), and a new symlink into `.git/objects`;
- an I/O error, `NotFound` included, while the arm resolves the checkout, refused typed where `d089a694b3`'s engine armed the span unchecked (clarify Q49);
- an equal rewrite of a symlinked configuration's target, and a commit under a split index;
- a repository a build makes in a submodule's own ignored build tree, and `git gc`'s prune of a stale worktree's administration directory;
- a linked worktree a seat adds inside the checkout, in a walked directory and in an ignored one, boxed and unboxed;
- in the box, a nested repository whose worktree lies elsewhere, made by an earlier call: the later box builds and the close refuses (clarify Q59);
- a relative include in a file reached through a symlink, in the conditional-include and git-new-workdir layouts (clarify Q65);
- at the box's build, an operated store whose alternates name an object directory no mount shows (clarify Q66);
- in the box, boxed `git submodule update` over an initialized submodule, which closes clean, and a boxed change to a module's `config`, which succeeds and is refused at close (design DD12);
- the first relative worktree, refused at close naming `.git/config`, and a later one, which closes clean (clarify Q68);
- an unreadable configuration location made readable, refused at close (clarify Q69), and an include loop, which arms while inactive and refuses with refusal 10 once active (clarify Q70);
- `.hk`, `.hk2` and `tl` re-pointed separately through the pins and in the box. Each replacement succeeds and close refuses at the link. Compare all three old closes. Verify the selected bases and children on both hooks controls and exact copied content on fresh `git init` controls (Q104),
- the records of an unreadable `~/.gitconfig` and of a location beneath an unsearchable `~/.config/git`, asserted at exactly `/h/.gitconfig` and `/h/.config/git` (clarify Q107);
- a bare shape between an operated subdirectory and its `.git` ancestor, refused with refusal 3, and one beyond the `.git` entry, which arms (clarify Q105);
- an absolute `HOME` containing `~`, which already arms on round 19. Assert the exact new literal global location and show the preserved success fails under a mutation refusing any tilde (clarify Q106, analyze Q128),
- a held module’s included file and its absolute hooks directory, changed independently through the pins, unboxed `Engine::drive` and the Linux box. Compare the old closes. Verify the retained store and the applicable changed configuration row or selected child on separate activation controls (Q110),
- refusal 8 for relative `core.hooksPath` in global configuration beside the held module, in its own `config` and in a template. Include the moved gitlink and a gitlink added as data. Verify each hooks base and inert file from the actual module top, including fetched content on creation (Q110),
- a template’s changed absolute include refused at close, and its relative include and `core.worktree` refused at arm. Verify origin, inert value and destination in the new repository on the creation control (Q110),
- for each held write check the exact host bytes and canonical refusal through all three instruments, `tools/x.cfg` in step 1 and a new `post-checkout` in step 3. Include both CL5 configuration spellings for `vendor/lib` and repeat CC4’s competing shared edit with the child absent and present (Q131, Q152, Q155),
- a template's content: a symlink, a `commondir`, an `objects/info/alternates`, and a `modules` or `worktrees` entry, each refused at arm naming the entry; a symlinked `objects` refused with refusal 8 before any budget; and a template of directories and regular files, which arms (clarify Q114);
- the linked worktree’s default hooks route with only `.hk3` re-pointed through the pins and in the box. Check the old result, the successful write and new refusal at `.hk3`, plus the selected base and child independently (Q111),
- step 4's order, a bare shape at `a` beside a `.GIT` at `z` refused with refusal 2, and refusal 8's and refusal 10's forms of a path Git cannot expand (clarify Q108);
- decision 0164's `extensions.worktreeConfig` in every repository the arm records: a submodule after a sparse checkout, that submodule deinit'ed, and a plain nested clone, each refused at arm through the pins and `Engine::drive`, where on `d089a694b3` each arms and the seat runs; an extension that only a file the nested clone's `config` includes sets, which arms; and, through the closure seam, a `worktree` scope and a scope Git does not print in Git's listing (clarify Q115, Q116);
- a template's `config.worktree` whose absolute include a seat changes, refused at close, while the template's `config` sets no extension (design DD23).

The tests of a relative value in a symlinked gitfile, `commondir` and alternates file (clarify Q65), and of the configuration question over each type of location (clarify Q64), bind by the mutations the proposal's D14 names. The evidence records whether each also fails on `d089a694b3`'s code.

In the box, on Linux CI, each intermediate component a seat can change SHALL be changed, and each change SHALL succeed while the span's close refuses, naming that component (analyze Q101): `mods` re-pointed in the armable form above; `x/y` replaced by a symlink on a gitfile's route (`git-direction-box`); `w` re-pointed on a module's `core.worktree` route; and `.hk`, `.hk2`, `.hk3` and `tl` re-pointed on a hooks directory's and a template directory's route (clarify Q104, Q111, Q112). Each binds by the mutation that drops route components from the record, and the evidence records whether each also fails on `d089a694b3`'s code. A `commondir` has no such case in the box: only a symlinked `worktrees/<name>/commondir` routes through the worktree, and the box refuses that leaf at build, as its layout's expectation states (decision 0168 ruling 3). The boxed test SHALL assert that refusal, and the pins' test SHALL assert, without a box, that the close refuses a changed component of that route, naming it.

The premise that no seat process runs at the close SHALL have tests, which hold on round 19's code too and bind by mutation:

- through `Engine::drive`, a seat's `setsid` process waits for the driver to exit and then changes a recorded route, and when `drive` returns the process is gone and the route unchanged. A mutation that leaves an attempt's recorded descendants running makes the test fail.
- in the box, on Linux CI, a call's `setsid` process changes a recorded route a second after the call exits, and the host is unchanged. A mutation that drops `--unshare-pid` makes the test fail, recorded as pending until a CI run of it exists.

Every potentially blocking probe, including arm, build, close and control commands on either revision, SHALL have its own timeout.

#### Scenario: Compare the two gitfile fixtures by verdict and path (clarify Q150)

- **WHEN** the same builder exercises CC4’s external layout on `d089a694b3` and on the implementation head, with one route to `F/old/lib` and unchanged `R/lib/.git`, `R = F/repo`
- **THEN** record each revision, actual canonical paths, exact `arm_direction` and `verify_entry` results before and after the link change. Both arms and unchanged closes must be `Ok(())`. Use a fresh span for the change. The old code is expected by inspection to return `Err(GitPinError::DirectionChanged { path: F/old/lib })`. Require `Err(GitPinError::DirectionChanged { path: R/mods })` on the new code. An assertion of refusal alone would pass on both
- **AND** verify both stores, unchanged gitfile and exact changed link on the host. On independent controls at `R/lib` require the corresponding store selections and ordered configuration rows before and after the edit. Record actual results even on disagreement. Leave unrun results pending. Item 68 measured plain Git alone. Drop the intermediate link from the record while retaining endpoint checks in a compiling mutation. The exact `R/mods` assertion must fail
- **AND** separately compare the operator’s `mods -> .git/modules` fixture. Round 19’s review reports a successful arm and clean close there. Recheck it through the old pins with inert data. On the new code assert refusal 6 at canonical `R/mods` and no close or body. Check the in-tree `commondir` form for the same refusal
- **AND** compare CC4’s separate rewrite of `lib/.git` at both revisions. Require the refusal at that file, keeping this preserved result distinct from either link-only comparison

#### Scenario: Bind both stages of the configuration and data checks (clarify Q151, Q152, Q154–Q156)

- **WHEN** the pins and engine exercise CC2’s effective and inactive pairs and CC5’s two post-arm failures
- **THEN** compare the complete CC2 and CC10 results, launch counts and replay. A premature raw-value verdict, an invented command base or a generic end-unreadable projection must each fail its assertion
- **AND** verify CL5’s roots, CC9’s owners and the exact listings in both held forms. Requiring a regular no-follow `config` again must lose the linked case. Separately test CC4’s two combined writes and their opposite first paths. Classifying all new children as existing records must fail the creation case

#### Scenario: An inert nested configuration edit stops all later reads (round 19 correctness finding 4, Q83)

- **WHEN** `nested_symlinked_git_dir_change_refuses_for_work_and_gate_seats` and `nested_commondir_change_refuses_for_work_and_gate_seats` each run with the nested git directory or common mirror under an ignored directory
- **THEN** through the pins require a successful arm, the exact `fixture.observation` edit on disk and `GitPinError::DirectionChanged` at the canonical nested or common `config`
- **AND** through unboxed `Engine::drive` run both `ContainsWork` and `AllGate` for each. Check one body, the same host edit, `{"direction_changed":"<canonical edited file>"}` and the early-close trace, settlement and replay above. The visible variants give refusal 3 before launch
- **AND** at the module top on the independent control require the expected git, common and worktree directories and the changed row from that exact file, with its scope, origin and value. Replace both superproject file-absence assertions. The round 19 reviewer’s `lib/M` observation is historical
- **AND** removing the comparison must lose the exact refusal. Dropping the earlier configuration origin or the successful control’s gate HEAD call must fail the corresponding observation. Verify the engine’s `core.fsmonitor=false` pin separately under MS2. This early stop cannot exercise a later read

#### Scenario: Changed behaviour and preserved successes on round 19 (analyze Q128)

- **WHEN** baseline probes exercise the same outside-box cases on `d089a694b3` and the implementation head
- **THEN** report each regression or preserved result with the actual verdict and any exact refusal location on each revision. Every new test records the compiling mutation, failing assertion and restored pass, or the CI result still pending
- **AND** an in-box test, which the seat cannot run, records the compiling mutation that removes its behaviour, and its failure under that mutation is recorded as pending until a CI run of it exists

### Requirement: Every new test binds, and the evidence says what ran where and what each instrument cannot show

The change SHALL record, for every new test, a compiling mutation of the behaviour the test proves, the failing assertion, the test name and the restored pass (decision 0071 ruling 9). Include the observers themselves. Drop a required answer, substitute a duplicate, omit creation or activation and count per question in separate compiling mutations. Require the precise missing or duplicate observation or wrong total. Report what ran where.

- **Locally:** Linux with Git 2.53.0 and no namespace box, so no in-box test, no exact coverage and no macOS run.
- **In CI,** each with its run id once it exists and the Git version it printed: the in-box tests and the census on Linux, the sweep on Linux and macOS, and exact coverage.

Limit claims to the hosts, versions, fixtures, conditions and commands
actually observed. Distinguish Git’s selection and selected content,
copy and activation from Brokkr’s write outcomes, typed enforcement,
launch order and replay. No observation certifies execution of a fixture
program. Keep historical reports, predictions, measurements on each
revision and pending results separate. A refused checkout remains on
disk. Inspect or restore it before plain Git. After unproven cleanup
follow CL3 before release. Only a fresh arm can establish another claim.

The evidence SHALL state each instrument’s limits.

- **The census** covers the scheduled commands and captured events in supported layouts on Linux CI’s Git versions and case-sensitive volumes. Record observed installed scripts and utilities, predeclared negative starts and completion status (Q153, Q157–Q158). Its clean close tests over-refusal only for those commands. It creates a repository with `git init` alone (Q58). Activating a held module would change the superproject’s recorded `config`, so MS4 tests activation separately (Q110). Only conditions reached by those commands are observed, including the `census` branch switch (Q61). Outside git directories the census sees only destinations Git reports or spells. It can miss links reached while following another link. Direct tests cover `.hk2` and `.hk3` (Q104, Q111).
- **The sweep** measures only the corpus and the declared starts, questions, entries and creation or activation operations. On macOS fixture names stand in for the Linux probe list. There is no macOS syscall trace. List protected host ancestors, omitted operations, ineligible two-span representatives, lost starts and unavailable answers. The change count includes collected losses of required answers. A failed measurement establishes no protection (Q142, Q144, Q145).
- **The in-box tests** establish only the Linux CI observations with BX7’s preconditions. Keep the namespace build limits in CL4 and BX8 explicit. A refused build supplies no successful boxed operation.
- **volumes:** macOS CI's default volume shows case; no host has an HFS+ volume, so refusal 2's HFS+ half rests on reading Git's `is_hfs_dotgit`;
- **older Git:** no CI host runs a Git older than 2.42, so that path is shown through a closure seam;
- **`repo`:** both forms are built by hand, not by the `repo` tool;
- **the premise:** the settlement residuals the operator accepted on 2026-09-28 are races no test makes happen on demand.

Exact coverage SHALL be 100%. Each of the 390 items the commission lists at `d089a694b3` SHALL be covered, or its code removed. A guard left out because the gate would count it unreachable SHALL have a comment at the omission that names the removal-control test of the invariant that makes it unreachable, and that test SHALL bind by the mutation that breaks the invariant (decision 0071 ruling 9, analyze Q96). The macOS failures the commission lists as predating this lane SHALL be left as they are. These SHALL be green before the change is reported:

- format and clippy;
- the workspace tests;
- the self and verify bundles;
- the quality ratchets, by their own subcommands (analyze Q103): `quality/ratchet.sh files`, `clones` where jscpd is installed, and `baselines d089a694b3`; the suppressions and ratchets tests of `brokkr-cli`; clippy, which holds function length, nesting and arguments. `quality/ratchet.sh crap`, which needs exact coverage's LCOV, and `quality/ratchet.sh api`, which needs CI's pinned nightly and `cargo-public-api`, are recorded as pending where the seat cannot run them, and the public-API snapshot is regenerated where a public item changes.

#### Scenario: The report

- **WHEN** the implementer reports the change
- **THEN** the record lists each new test with its mutation and its failure, and every CI check with its run id, or as pending until its result exists
- **AND** for each public surface changed, including protocol `Launched::end`, the hands types and runtime `SkipError::Git`, the record names the snapshot regenerated after its final edit or the pending regeneration and API check. The API ratchet decides (analyze Q140)
- **AND** it names each instrument's limits, as above

#### Scenario: Exact coverage in CI

- **WHEN** exact coverage runs in CI on the change's head
- **THEN** it reports 100%, and none of the listed items remains uncovered
