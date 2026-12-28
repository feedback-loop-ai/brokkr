# 0168 — Follow every nested `.git` indirection at the boundary

Status: proposed
Built: built
Supersedes in part: 0099, 0167

## Context

Decision 0167 closed nested `.git` entries as plain directories or gitfiles,
but Git also follows a nested `.git` that is a symlink and a `commondir`
named by a nested git directory or linked-worktree administration directory.
A boxed seat could point a symlinked nested `.git` at an in-worktree git
directory or use an in-worktree bare repository as a nested `commondir`, then
write `core.fsmonitor` there while the operator's next plain Git command ran
it. A subdirectory box also discovered no nested entries because discovery
required `<box worktree>/.git`, and ordinary layouts — large LFS objects and
24 submodules — tripped the direction manifest's caps.

## Rulings

1. The operator's ruling of 2026-12-18 still binds: an unboxed seat is
   already the operator, so its `.git` direction findings are defence in
   depth (Medium at most); a boxed seat's reach is a security hold. The
   ruling of 2026-12-15 binds: close the class at the boundary.
2. **The class and its predicate.** Direction is every fact Git takes from
   the filesystem for a repository: its git, common and worktree
   directories, every configuration file it reads (system, global, local,
   worktree, command, included and held-module or template configuration),
   its hooks directory, its object directories and their alternates, and the
   template directory a repository Git creates copies. A path is in the class
   when Git reads it to decide one of those facts, or when a link in that
   read path carries it.
3. **The layouts by boundary.** The unboxed seat and the container boundary
   arm every ordinary and route layout in the corpus, including linked
   worktrees with initialized modules, a private-common store, shared hooks,
   external module stores, sparse repositories and alternates, and close
   clean within the allowances below. The namespace box builds the same
   layouts except those decision 0164 refuses at build, a symlinked pinned
   leaf (`git-new-workdir`, classic `repo`, a symlinked `info/` or
   `worktrees/<name>/commondir`), an operated repository whose `objects` or
   `refs` link or recursive alternate no mount shows, and the arms refused
   by the numbered shapes. In the namespace box only the operated
   repository's own direction objects are mounted: its `.git` entry, its
   git and common directories, the existing leaves beneath them
   (`config`, `config.worktree`, `commondir`, `gitdir`, `info/` and every
   `worktrees/*/{commondir,config.worktree,gitdir}`), and an empty tmpfs on
   the common directory's `hooks` only where that path is a real directory
   with no symlink on its path. No nested repository, symlinked entry,
   absent path or unoperated object is mounted, and no route or region walk
   runs at build.
4. **The refusals.** The numbered shapes are: 1 a nested `.git` entry naming
   no usable git directory with `HEAD`; 2 a `.git` alias under another name;
   3 a bare repository shape at or above the operated directory; 4 a nested
   repository naming another worktree; 5 a worktree inside the checkout or a
   linked worktree whose main worktree no record names or `core.worktree`
   places; 6 a symlink naming a directory outside the walk's scope; 7 one of
   the six inherited variables naming Git's direction; 8 an unsupported
   route form, including an empty hooks path, a relative hooks path read by
   a repository with no region, a relative template include or worktree, a
   template entry that names the next step, and a refusal-10 path whose
   diagnostic names a path Git could not expand; 9 a Git-reported
   destination the manifest does not record; 10 an unanswered question or an
   unreadable, non-regular or bounded input, including an invalid index and
   an over-budget convergence; and 11 a budget overflow. Beside them, a
   walked directory Git may search but Brokkr cannot list (mode 0111) refuses
   the arm with its typed I/O cause, since Git reaches a repository inside it
   by an index path alone. The close names such a directory as one that no
   longer qualifies or, where it is new, as a refused shape. A directory
   closed to search (mode 0000) is skipped, as Git cannot enter it. Decision
   0164's build and arm refusals stay distinct: a primary `commondir`, a
   symlinked pinned leaf, an operated `objects`/`refs` link no mount shows,
   an alternate directory no mount shows, and `extensions.worktreeConfig`
   judged on every repository the arm records and on the operated host
   common `config` at every build.
5. **What lies outside the class.** (1) What a configured command line or a
   hook runs or reads in turn; the line and hook are recorded, the program
   is the operator's delegation. (2) Data Git reads from the worktree and
   attribute or ignore rules of every scope (`.gitignore`, `.gitattributes`,
   `.mailmap`, `.gitmodules`, global and system attributes and excludes).
   (3) What a seat writes into the object and ref stores, and `shallow`;
   object integrity remains a delta-read follow-up. (4) The operator's
   environment: its values, Git's other variables, the installation's
   programs and its own unnamed templates, and the installation's own
   system location where no file stands there; the six variables naming a
   repository's direction refuse instead. (5) Discovery started from a
   directory the walk does not enter: an ignored directory holding no
   tracked path (including one removed and remade ignored across spans), a
   directory beneath a `.git` entry reached by its own path, and any
   directory outside the checkout, except a link from a walked directory
   into the unwalked checkout, which refuses. (6) Which file a configuration
   condition selects; every named file and hooks directory is recorded
   whatever its condition, and `:(optional)` on a route key refuses. (7) A
   private-common lane's own staged store, which only the box's Git and
   promotion read.
6. **The close's rules and order.** Arm records every route, record and
   repository reachable under the predicate, with per-git-directory entry and
   total-byte caps. Close compares the record in order: (1) the recorded
   repositories, operated first then by canonical path, each entry, route
   component, route resolution and walked content; (2) the configuration the
   repositories share, with one listing per `(file, base)` pair and readers
   propagated transitively; (3) additions found without Git (a new
   disallowed parent precedes its child, beside a live sibling the child, an
   earlier configuration edit winning); (4) a scope directory now a symlink;
   (5) a scope directory no longer qualifying; (6) refused shapes; (7) the
   walk's additions. The first difference is named; a changed link is named
   at the link and an existing file's edit at the file, an addition at its
   first new component. LFS work is the first use exempt from the ordinary
   data allowance for its parent (`lfs/objects/**` and `lfs/tmp/**`, with
   `lfs/extra` named at close); shared configuration charges converge before
   an owner's charge, and an observed change is reported before an overflow
   (Q141, Q143, Q148). A FIFO index or ignore file stops at its question with
   the typed deadline. Settlement preserves that failure in its journal and
   park, and replay makes no further Git call.
7. **The box's claims.** The namespace box claims the operated repository
   only: its `.git` entry is immovable, its existing direction leaves are
   read-only, and its default hooks directory is a throwaway tmpfs only when
   observed as a real directory (so a symlinked or absent `.git/hooks` gets
   none). Mount targets follow the operated worktree even from a
   subdirectory box, and outside common binds sit below entry pins while the
   private-common overlay order is preserved. A module git directory is
   discovered by its `HEAD` marker rather than `config`, so a linked module
   configuration (`config` symlink) is still recorded with its base. Every
   mount of this class is from a held handle opened beneath the sealed
   reach, or a tmpfs observed on a path with no symlink. Link identity is
   recorded as link bytes plus destination identity; a changed link is
   refused at the link. Decision 0164's per-worktree configuration judgement
   is widened to every repository the arm records and every build judges the
   host common `config` on its own listing and then its include-aware
   listing, independently of a staged copy.
8. **Supersession.** This decision supersedes ruling 2 of decision 0167 (a
   pinned link, nested binds and out-of-root refusals) and its ruling 3's
   reading that a symlinked data name's target is walked as direction of its
   own. The three readings of design DD18 remain `proposed` for the
   operator: support beyond the ordinary floor follows from holding every
   route under the general rules; namespace serving of a second mutable
   repository is out of scope; and an operated linked worktree whose main
   worktree no record names refuses at the common directory.
9. **What a question costs.** On Linux, a Git question that leaves nothing
   running reads the engine's own children in place of the host's process
   table, at its spawn and at its end. This supersedes decision 0099's ruling
   3 for these questions alone, and ruling 2 where only questions are live or
   the change is a question's own leader. The children can prove that nothing
   is left, because a leader that exits hands what it leaves to the engine.
   They never attribute: anything unaccounted for takes 0099's full reads.
   One instant remains, as 0099's read-to-fork does: an orphan of the
   engine's own that is born in the question leader's clock tick, was still
   under its parent when the children were read, and is adopted before the
   question ends is ended with it. Drivers, probes and macOS are unchanged.
10. **Every engine read is bounded.** A seat can leave a FIFO where Git opens
    a file, so an engine Git read without a deadline can hang the engine for
    good. Every Git read the engine, its box server and its drivers make of a
    repository a seat may have written has the deadline, answer bound and
    settlement of a direction question. A read that gets no answer refuses
    with its cause. It is never read as "no repository", "no head" or "clean",
    and the observation asks no further question. An `objects/info/alternates`
    that is not a regular file refuses before Git is asked.
11. **What a question leaves alone.** A process that asks Git questions may
    have children and stop signals of its own. On Linux a question's leader
    lowers a hard limit that nothing in its tree can raise without
    `CAP_SYS_RESOURCE`. A child above it is not the question's, and is neither
    ended nor reaped with it. This leaves ruling 9's one instant only to an
    engine that already runs under that limit. A question takes only the stop
    signals its process does not answer, and a box server answers its own: it
    ends its running question, removes its session's tree and exits.

## Consequences

The close check follows every indirection Git follows, the namespace box
mounts only operated objects and refuses only at build where no mount can
serve, and ordinary LFS, submodule and shared-store layouts work. Unboxed
findings remain defence in depth (Medium at most); the boxed reach is the
security boundary.

## Operator's acceptance of ruling 9 — 2026-12-23

The operator accepted ruling 9 in chat on 2026-12-23. The other rulings,
and with them this decision's status, stay proposed.
