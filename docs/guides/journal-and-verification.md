# The journal and verification

The journal is an append-only, hash-chained SQLite table. State is the
fold of it; nothing else is authoritative.

The commands below are one driven run's evidence, in the order a reader
meets it. Each fenced block holds one command; every line after its
prompt is what the built binary prints for it on the stream the block
shows. A command that reads the workspace adopts the map in
`.brokkr/realms.json` and says so on stderr; where a block shows stderr,
that note is part of it.

```
$ brokkr journal anchor --run latest
note: the map /home/you/my-app/.brokkr/realms.json found in this workspace is adopted (journal unchanged); --realms names it explicitly
anchored prefix-selectors-for-the-read-su-… at …
```

`journal anchor` records the journal head in `refs/forge/<run>`; `--check`
re-reads the journal and that ref, and reports the tamper evidence:

```
$ brokkr journal anchor --run latest --check
{
  "anchor": "forge.journal-anchor/v3",
  "base": "…",
  "chain_length": 2,
  "journal_head_hash": "…",
  "patch": {},
  "ref": "refs/forge/prefix-selectors-for-the-read-su-…",
  "repo_head": "…",
  "seq": 51,
  "tip": "…",
  "verdict": "anchored"
}
```

`journal export` writes the canonical NDJSON and its pinned manifest beside it.
With `--redact` it also writes a marked publishable derivative,
`<run>.redacted.ndjson`: paths and usernames become stable placeholders,
hashes verify only on the verbatim pair, and the derivative's manifest
says so.

```
$ brokkr journal export --run latest --out ./out --redact
note: the map /home/you/my-app/.brokkr/realms.json found in this workspace is adopted (journal unchanged); --realms names it explicitly
exported ./out/prefix-selectors-for-the-read-su-….ndjson
exported ./out/prefix-selectors-for-the-read-su-….redacted.ndjson (redacted)
```

```
$ brokkr journal export --run latest --out ./out
note: the map /home/you/my-app/.brokkr/realms.json found in this workspace is adopted (journal unchanged); --realms names it explicitly
exported ./out/prefix-selectors-for-the-read-su-….ndjson
```

Each file is named after the run's full id, as `journal export` printed it. In
the commands below, `<run>` stands for that id: write your run's id in
its place.

`journal verify` reads the file `journal export` wrote and verifies the chain, the
envelopes and the fold, offline. `runs replay` rebuilds the run twice and
compares:

```
$ brokkr journal verify ./out/<run>.ndjson
{
  "chain": "verified",
…
}
```

```
$ brokkr runs replay --run latest
{
  "chain": "verified",
  "events": 51,
  "replay": "deterministic",
…
}
```

`journal import` adopts that export into another journal, `--db` naming the
destination; the store makes its directory:

```
$ brokkr journal import --from ./out/<run>.ndjson --db ./canonical/forge.db
{
  "adopted": "byte-identical",
  "chain": "verified",
  "events": 51,
  "imported_at": "…",
  "imported_from": "./out/prefix-selectors-for-the-read-su-….ndjson",
  "journal_head_hash": "…",
  "run_id": "prefix-selectors-for-the-read-su-…"
}
```

The anchor commit's tree carries `<run>.ndjson`; publishing it as
`refs/heads/brokkr-runs/<run>` gives pull-request CI a canonical export
to verify offline and a `repo_head` to compare with the proposed head.

`journal import` is the verb paired with `journal export`: **journals never merge, but
one run can relocate.** Nothing lands until the whole chain re-verifies
and the events fold — one broken link refuses the entire import, never a
good prefix of it — and a run_id that already exists in the destination
is refused outright. There is no rename and no overwrite: the run_id is
hashed into every envelope of its chain, so a collision is structurally
not a rename-and-retry, and it is the operator's to rule on. A second
import of the same export refuses the same way, because adoption is once
and not idempotent. A `--redact`ed derivative is refused by name, under
no flag: redaction rewrites payload bytes and leaves the recorded hashes
behind, so importing one could only ever adopt unverifiable content. And
the run_id itself must be one this journal would have minted — ASCII
letters, digits, `-` and `_`: event hashes are unkeyed, so a verified
chain proves its bytes were not altered and never that whoever sealed
them was entitled to the name, and the name goes on to be a path
component the next `journal export` writes.

The adopted events keep their exact bytes, hashes, seqs and `recorded_at`,
so `brokkr runs`, `brokkr tui` and `brokkr runs inspect` render the run
indistinguishably from one driven there natively. Where it arrived from
and when is store bookkeeping *beside* the chain — two columns on the
`runs` table, invisible to `fold` — so `state = fold(events)` holds
identically for a native run and an adopted one
([decision 0027](../decisions/0027-import.md)).

A journal cites git SHAs — the head it reviewed, the head it shipped —
and squash-merge, branch delete and `git gc` would collect them. Every
run plants **keep-refs** at conclusion: `refs/forge/keep/<run>/<sha>`,
one per cited object, so the exhibits outlive the branch that carried
them ([decision 0028](../decisions/0028-keep-refs.md)). `journal keep-refs list`
shows which runs hold which exhibits:

```
$ brokkr journal keep-refs list
{
  "keep": {
    "prefix-selectors-for-the-read-su-…": [
      "…"
    ]
  }
}
```

`journal keep-refs plant` is idempotent, for runs that predate the mechanism:

```
$ brokkr journal keep-refs plant --run latest
note: the map /home/you/my-app/.brokkr/realms.json found in this workspace is adopted (journal unchanged); --realms names it explicitly
kept 1 exhibit(s) for prefix-selectors-for-the-read-su-… in refs/forge/keep/prefix-selectors-for-the-read-su-…/
```

`journal keep-refs delete` removes them — the operator's call alone:

```
$ brokkr journal keep-refs delete --run latest
note: the map /home/you/my-app/.brokkr/realms.json found in this workspace is adopted (journal unchanged); --realms names it explicitly
released 1 exhibit(s) for prefix-selectors-for-the-read-su-…
```

A gate is chartered to read and report ([decision 0041](../decisions/0041-one-office-per-seat.md)).
A run parks as **`GATE-MOVED-HEAD`** if HEAD moves across the gate's span.
If the same HEAD reads at both ends, a change to tracked content (staged
or unstaged) or an unreadable tree reading parks as **`GATE-CHANGED-TREE`**.
That park's evidence lists up to 50 changed paths and the count omitted,
or names the unreadable ends, or names the checkout entry or direction
entry that changed since its span was pinned (`{"entry_changed":
"<path>"}` for a replaced `.git`, `{"direction_changed": "<path>"}` for a
changed or created direction file inside `.git` such as `commondir`,
`config.worktree`, `hooks/*`, `info/*` or `worktrees/**`, for a nested
`.git` entry in the worktree, or for an index gitlink, `{"nearer_git":
"<path>"}` for a `.git` entry planted between the operated directory and
the pinned toplevel, and `{"direction_manifest_too_large": "<path>"}` for
a manifest over its entry or byte cap). Any span, not only a gate's, carries
this check: a work seat that replaces `.git`, changes a direction file, or
adds or re-points a nested `.git` entry or gitlink parks with this same
`GATE-CHANGED-TREE` marker, and the refused path is named so the operator
can delete the file before running Git. Only span arm and close walk the
manifest, so a manifest over its cap never blocks ordinary readers; a
manifest over its cap at arm keeps the typed evidence. A ship's dirty check
counts a refused or unreadable tree reading as dirty.
The direction check follows a nested `.git` that is a symlink, a gitfile or
a directory, its resolved git directory and any `commondir` it names, walking
each resolved directory as an administrative directory, and walks a
symlinked directory entry's target with its in-place scope. It also records
every route the arm resolves — an entry's, a gitfile's, a `commondir`'s, an
alternates entry's, a `core.worktree` value's, every configuration file's
and every hooks or template directory's — by spelling and component, and
names the link at close when only a link was re-pointed. Ordinary LFS
objects under `lfs/objects/` and `lfs/tmp/`, `info/refs`, `gc.pid` and
`gc.log` are allow-listed, with `lfs/extra` and any other new file under
`lfs/` still refused; a changed gitlink object id for an unchanged nested
`.git` entry is allowed, while a new or removed nested gitlink still
refuses. A directory in the worktree that can be searched but not listed
(mode 0111) refuses at arm and at close, because Git can still reach a
repository inside it: restore its read permission. The entry and total-byte
caps apply to each git directory (the
top-level, each module, each linked-worktree administration dir and each
nested repository's git dir). A changed or created direction entry under a
nested repository, an ignored or external link, or a held module's include
or new hook refuses at that canonical path. A FIFO index or ignore file
stops at the close data question with its typed deadline; the failed
question is preserved in the settlement journal and park, and replay makes
no new Git call. Any other engine Git read has the same deadline: a gate's
`HEAD` or tracked tree that Git gives no answer for parks with
`close_unanswered` and the cause, and at arm with `arm_refused` and an
`unanswered` cause. A verification candidate, a ship's facts and a delta
gate read's worktree are refused with that cause too, never as dirty or
moved. Look for a FIFO or another special file among the files Git reads for
that repository. A refused checkout is better inspected and restored by the
operator before running plain Git, and after any cleanup that cannot be
proven complete the run is released under decision 0066's rule rather than
resumed as clean. The namespace box refuses at build with
`GitArmRefusal::WorktreeConfigEnabled`, `PrimaryCommonDir`,
`ConfigUnanswered`, `StoreNotShown`, `AlternateNotShown`, or the sealed
reach's symlinked-leaf refusal, each naming its canonical host path; it
mounts only the operated repository's own direction objects, and puts no
tmpfs on an absent or symlinked `hooks`. These are build refusals for the
namespace boundary; the container boundary, unboxed close and both
settlement paths keep the typed arm and close evidence separate (CC10).
The instrument limits are those of MS7: a unix `strace` census is
Linux-only and sees only successful process starts it can resolve, sweep
mutations are in disposable fixtures rather than the operator's tree, and a
boxed result is evidence about that host and Git version only.

The typed pin refusals are `GitPinError::EntryChanged`,
`GitPinError::DirectionChanged`, `GitPinError::NearerGit`,
`GitPinError::DirectionManifestTooLarge`,
`GitPinError::DirectionEntryTooLarge` and
`GitPinError::DirectionManifestBytesTooLarge`, alongside the typed arm
refusals below. When a value names a variable rather than a file, the
refusal names the variable (for example an inherited `GIT_DIR`, or a
command-scope `GIT_CONFIG_KEY_n`) and no path; every file refusal names the
canonical file. A new disallowed administration parent is named first when
new (`modules` or `worktrees`), before its child, and beside a live sibling
the child path is named. The index precondition is checked before either
data question: an absent or regular index permits the pair, while any other
chain kind stops with `NonRegularIndex` at the canonical entry; a failed
index or ignore question is a typed close refusal rather than an empty
answer. A Git failure is distinguished from an unsupported raw form: a
failed question refuses with refusal 10 before the raw value is judged, and
only a raw form Git cannot use reaches refusal 8. A relative command-scope
include has no base and refuses with refusal 8, while a file reached by an
absolute or `~/` command include keeps its own base; an explicit empty
`core.hooksPath` refuses with refusal 8 even when Git's hooks question
answers the default, while a Git-failed hooks question reaches refusal 10
first.

### Refused direction shapes

One row per numbered refusal (`ArmRefusalKind::ALL`), plus decision 0164's
and the box's own build refusals:

| # | Shape | Remedy or follow-up |
|---|---|---|
| 1 | A nested `.git` entry names no usable git directory with `HEAD`. | Restore or remove the entry; a valid nested repository must have its `HEAD`. |
| 2 | A directory entry can be opened as `.git` under another name (case/Unicode alias). | Rename the entry so it is not a `.git` alias. |
| 3 | A bare repository shape stands at the operated directory or nearer than any `.git` entry. | Operate a worktree of the repository (`git worktree`), never the bare directory or a subdirectory of it (Q105). |
| 4 | A nested repository names another worktree. | Remove the nested `.git` entry or point it at its own repository worktree. |
| 5 | A worktree lies inside the checkout, or a linked worktree's main worktree is unnamed or placed by `core.worktree`. | Place the main worktree where Git records it, or remove the stray worktree link. |
| 6 | A symlink names a directory outside the walk's scope. | Remove or re-point the link inside the checkout; ignored/external targets are outside the class. |
| 7 | The inherited environment names direction (`GIT_DIR`, `GIT_COMMON_DIR`, `GIT_WORK_TREE`, `GIT_OBJECT_DIRECTORY`, `GIT_ALTERNATE_OBJECT_DIRECTORIES`, `GIT_CEILING_DIRECTORIES`). | Unset the variable; a newline value refuses as this shape too (Q89). |
| 8 | An unsupported route form: a non-absolute/`~/` include or hooks path, `~user/`, `%(prefix)/`, an empty hooks path, a relative command include, a relative hooks path read by a repository with no region, a relative template include or `core.worktree`, a template symlink or root `commondir`/alternates/`modules`/`worktrees` entry, or an active relative include in an included template file. | Spell the value absolute or under `~/`, without the prefix; set a relative hooks path in the operated repository's own configuration or spell it absolute; initialize a held module before the run or remove its key; unset a template's `core.worktree`; replace a template symlink by a copy of what it names or link the template directory itself, and remove `commondir`, alternates, `modules` or `worktrees` entries in the template (Q110, Q114). A refusal-8 residual whose diagnostic names a path Git could not expand uses the same remedy (Q108). |
| 9 | A destination Git reports is missing from the manifest record. | No operator remedy: this is a resolver defect to report. |
| 10 | A Git question or bounded input failed or was unanswered: an unreadable route, a non-regular index or configuration input, an over-budget convergence, an invalid index, or a failed `rev-parse`/`config`/`count-objects` answer. | Fix the named path or Git failure; for a path Git could not expand, spell it plain; for an invalid index restore the repository's index; a convergence budget overflow is refused with refusal 11. |
| 11 | An entry or byte budget overflowed. | Reduce the administration or shared-config entries named by the refusal. |

Decision 0164's shapes keep their own names: a primary `commondir`, a
symlinked pinned leaf (`info/`, `worktrees/<name>/commondir`,
`git-new-workdir` or classic `repo`'s `config`), an operated `objects` or
`refs` symlink whose store no mount shows, a hidden existing alternate
object directory, and `extensions.worktreeConfig` enabled on any recorded
repository. The namespace box parks refusal 3/4/5/7/8/10/11 shapes only at
arm or close (it runs no route walk at build); its build refusals are the
0164 ones plus the store/link/alternate and symlinked-leaf checks. For
`extensions.worktreeConfig`, disable sparse checkout then unset the key in
the repository (initialize a held module first, or remove its git
directory), with no `git submodule update` needed after; an alternate is
served read-only by a declared bind or removed with
`git repack -a -d` and the alternates file removed; a hidden store link is
served by a declared bind or a layout the box can mount.

**Operational costs and limits.** Every route component is recorded, so
re-pointing any link on a hooks or template route refuses (Q104); a dotted
tilde in a literal `HOME` is preserved, so an operator under another `HOME`
should expect that `HOME`'s global files to be in the class (Q68, Q73).
A branch switch can activate a conditional hooks directory and a seat-created
file there refuses at the close (Q61); a template's entries refuse until
fixed (Q114); an empty hooks path and the `:(optional)` prefix refuse
(Q61). Any file Git reads through a symlink has its base where the link
stands, not its target (Q65). The class records hooks and template
directories wherever their routes resolve; a configured template directory
or a large global configuration costs a walk of its entries (Q58). An
alternate outside every mount refuses the namespace box (Q66); a
symlinked `info/` or `worktrees/<name>/commondir` refuses it at build
(Q82). A Git older than 2.42 records the documented `var` fallback, and
`git var GIT_CONFIG_SYSTEM` is absent there; the 120-second Git question
deadline bounds every question, with a short deadline accepted through the
test seam. An indeterminate attempt is never resumed as clean: it parks and
replays to the same park. In the namespace box a stale worktree's
administration directory stays on the host because its pinned leaves are
read-only, so a boxed `git gc` cannot prune it; prune it with
`git worktree prune` outside the box (Q75). Q54/Q56/Q57/Q63 keep their
arm-time refusals named in the table above.

A moved HEAD takes
precedence. The head check is
per gate step, not per effect — the head is observed when a gate step
starts, or when a gate seat that has no steps of its own starts, and it
is compared at that same step's end. So an author that lawfully commits
before or after a gate in one sequence is never charged to the gate, and
only the step that moved the tree parks. The park's `evidence` carries
both raw observations, `head_at_start` and `head_at_end`, and the effect
ends `indeterminate`: what a gate did after it wrote is exactly what the
engine will not guess at.

`brokkr stats costs --run <id>` reports per-seat attempts, turns and USD — the
LaneTally join surface, computed from journal checkpoints with stable
seat ids.

## Seat record v5: the launch, its root, and the two engine stamps

`contracts/seat-record.v5.schema.json` is `v4`'s vocabulary plus three
optional checkpoint properties and five refusal tokens (proposed
decision [0056](../decisions/0056-same-instance-session-resumption.md)
ruling 7):

- **`site_ref`** and **`instance_ref`** — the engine's two structural
  stamps, 64 lowercase hex each. The first says *which* invocation site
  wrote the row: outer seat, selected case, body kind and the full
  member/step path, so a label reused under a different parent is a
  different site. The second says *whose* it was: the agent, provider,
  model, effort and chain index, the driver identity and pinned command
  template, the adapter declaration, the engine, the pinned bundle, the
  class, the boundary and the hands declaration. Both are stamped by the
  engine on exactly the terms `boundary` already is — a record that
  names a `model` carries them, a record that names none carries
  neither, and a value a driver wrote is replaced. Neither carries a
  resolved credential, a provider-home path or a private argv.
- **`root_session`** — the provider-confirmed root a launch stood on: its
  `kind` (`codex-thread`, `claude-session` or `dsh-session`), its
  complete `id`, the `harness_version` OBSERVED when it opened, an
  optional `wrapper_digest`, and whether it is `persistent`. Distinct
  from decision 0032's `transcript`, which is a retained locator: a
  storage directory is not a provider handle.
- Five refusal tokens beside v4's five: `unsupported-resume`,
  `unverified-harness`, `restrictions-unavailable`, `instance-changed`
  and `nonpersistent-session`. `launch` keeps its two words, and
  `sandbox` keeps codex's three classes — a permission mode from
  another provider is not admitted there.

**The dispatch, and what it does not do.** The store selects v5 for the
0.10 engine line and later, v4 for the 0.9 line, v3 for the 0.8 line and
v1 for older or unparseable engines — identically at append, export,
import verification and offline verification, because a record is
validated against the version its run's engine wrote and there is no
per-record version marker. That boundary covers rows the shipped 0.10.0
engine ALREADY wrote, including a codex launch row carrying
`launch: resumed` with no root. So v5's two new conditions are scoped on
`site_ref`, the one within-row fact only an engine enacting 0056 writes:
a *stamped* row that says it resumed carries its root, and a *stamped*
row names a refused offer only beside the cold launch that refusal
produced. An unstamped row keeps its v4 meaning exactly, and no valid
v1–v4 row is rewritten, back-filled or newly refused — the tagged 0.9.0
and 0.9.1 journals that carry no `boundary` included. The unconditional
form of both conditions binds where the records are produced, in the
adapter's launch lifecycle, because one validator judges third-party
driver checkpoints as well as this tree's.

Published and embedded v1–v4 bytes do not move; v5 lands beside them as
a new numbered file, which is the only way a frozen contract ever
changes.

## The boundary on the record, and the word *unboxed*

Every seat record that names a `model` carries `boundary` beside it
(`seat-record.v4` and, from the 0.10 line, `seat-record.v5`; decision
[0046](../decisions/0046-the-boundary-is-named.md) ruling 3): one of
`namespace`, `seatbelt`, `container`, `harness` or `open` — the realm's
word for what stood between that seat's hands and the machine — or
decision 0031's sentinel `not applicable` for a site that declares no
hands. The engine stamps it, never the driver: it is the only party
that knows which boundary it built, and a value a driver wrote is
replaced. `effect/started` carries the same fact for the whole attempt
as an additive extension field, `boundary`
(`effect-boundary.v1.schema.json`): a list with one entry per
invocation site — `member`, the site's tag as checkpoints and
provenance already use it; `boundary`, the word; `gate`, whether the
site is gate class — present only when at least one site of the attempt
declares hands, and never read by `fold`, so a run over a bundle that
declares no hands journals byte-identical payloads.

The data carries the plain word; the screen carries the adjective. A
run in which any gate-class site stood under `harness` or `open` is
rendered **unboxed** wherever the run is summarised: the run header
prints the word and the adjective together (`harness · unboxed`), the
seats table of `brokkr runs inspect` and the `brokkr runs seats` verb show a
`boundary` column beside `model`, the TUI, the web console and
`stats costs`/`runs compare` show the boundary beside the model, and the delivery
gate's check summary on the pull request (decision 0038) appends
` · unboxed`. What *unboxed* states is exactly what the record can
prove: nothing of Brokkr's stood there. It makes no claim about the
network — on Linux the engine attempts a narrowing around an unboxed
exec dispatch and reports nothing about whether it held — and no claim
that the harness's own sandbox held, which is the harness's fact. A journal written before the word existed renders an
explicit absence, `no boundary recorded`, on every model row and
` · boundary not recorded` in the check summary, never a default: an
old run is not retroactively declared boxed.

Four verification layers back all of this, each mechanical: the 97-case
differential corpus pins the evaluator; the machine-proof suite drives
the real binary through every failure mode (30+ scenarios, Linux and macOS,
coverage-gated CI); self-forge runs deliver changes under the full
constitution; and the verify agents adversarially review every landed
slice — their verdicts are journaled runs like any other.

Release admission additionally requires canonical formatting, warning-free
Clippy across all targets and features, a RustSec dependency audit, literal
nonzero 100% source-line/branch/function coverage, frozen/additive contract
compilation, producer-bridge conformance, and a checksum-verified platform
matrix. Release archives and `SHA256SUMS` carry GitHub Sigstore build-provenance
attestations; verify an asset with
`gh attestation verify <asset> -R feedback-loop-ai/brokkr`.

## A damaged journal

A journal's own bytes can say it is damaged: SQLite reads a page as
corrupt or the file as no database, the `meta` table records no schema,
or a stored envelope is not JSON. Either open, and a read of a run, its
events or the fleet listing, refuses where it meets the damage, in one
sentence, the same on every surface. It names the file and, for
an envelope, the run and the row's seq:

`` error: the journal '<path>' is damaged (<cause>); nothing was read from it; restore it from a backup with `brokkr journal restore` and see the guide's "A damaged journal" (#1000) ``

Brokkr reports damage and never repairs it (decision 0001). A run whose
rows still read and whose chain verifies is still inspected and
exported, because its chain is the proof. A fleet listing quarantines a
run whose envelope is damaged, with the same sentence, and lists the
runs beside it; a many-hearth listing refuses a damaged hearth and lists
the others.

The way back is a backup. `brokkr journal backup --to <dir>` takes one
consistent snapshot with its inventory. `brokkr journal restore --from <dir>
--to <journal>` places it at a new path, which must not exist, only once
the inventory, the snapshot's digest, SQLite's integrity, every chain
and the counts pass. Take backups before you need them.

SQLite's own `.recover` can salvage a copy of a damaged file, but
passing SQLite's `integrity_check` does not make it whole: one recovered
copy in #1000 lost two of its twenty runs and held an envelope that is
not JSON. Before you point Brokkr at a salvaged copy, verify the whole
file read-only with `brokkr journal verify --db <journal>`:

```sh
brokkr journal verify --db /tmp/salvaged.db
```

It runs SQLite's `PRAGMA integrity_check`, refuses unowned events, checks
every stored envelope (refusing a non-JSON envelope by journal, run and
seq rather than as a bare JSON error), verifies every run's hash chain
and SQL row identity, and checks the projections — without modifying or
repairing the file.

## Recovery bundles, retention and offline restore drills

Decision 0100 covers the journal snapshot alone (`brokkr.journal-backup.v2`).
Decision 0141 layers a versioned recovery bundle
(`brokkr.recovery-bundle.v1`), configurable retention pruning, and a repeatable
offline restore drill on top of that snapshot:

```sh
# Take a full recovery bundle (journal snapshot, pinned manifests, retained
# artifacts within retention scope, and referenced Git objects/anchors):
brokkr journal backup --bundle --to /tmp/brokkr-backup --artifacts-root .forge --repo .

# Dry-run retention over a backups directory before removing old backups:
brokkr journal prune --dir /tmp/brokkr-backups --keep-last 5 --max-age-days 30 --dry-run

# Run a repeatable offline restore drill (measures duration, size, recovery point):
brokkr journal restore-drill --from /tmp/brokkr-backup

# Restore a recovery bundle into brand-new locations (never overwrites live paths):
brokkr journal restore --from /tmp/brokkr-backup --to /tmp/restored.db --manifests-to /tmp/restored-manifests --artifacts-to /tmp/restored-ws/.forge --repo-to /tmp/restored-repo.git
```

Each recovery bundle stages decision 0100's `VACUUM INTO` snapshot while writers
may remain active, derives every pinned manifest, retained artifact citation,
and cited Git object from that exact snapshot without mutating the live journal
or source Git repository, fsyncs every payload file, and publishes `bundle.json`
last through a noclobber hard link. An interrupted, truncated, or altered backup
fails restore with specific diagnostics and leaves every destination absent.

**Exclusions and unavailable references.** `bundle.json` always excludes
`credentials`, `raw-harness-transcripts`, and `unrelated-working-trees` (neither
`.git/config`, host secret stores, raw harness transcripts, nor working-tree
files are read or copied). Any cited artifact or Git object that is missing or
larger than `--max-artifact-bytes` is recorded explicitly under
`unavailable_references`; a corrupt source artifact whose bytes disagree with
its SHA-256 fails the backup closed.

**Safe restore and indeterminate recovery.** Restore refuses any occupied
destination (including SQLite `-journal`, `-wal`, and `-shm` sidecars), starts
no agent, leaves runs that were in flight at the snapshot boundary subject to
indeterminate recovery, and preserves `brokkr journal import` collision and
integrity rules.

**Retention pruning.** `brokkr journal prune` evaluates `--keep-last`,
`--max-age-days`, and `--max-total-bytes` newest-first across valid
`brokkr.recovery-bundle.v1` and `brokkr.journal-backup.v1`/`v2` backup
directories. `--dry-run` deletes nothing and reports the full `kept`, `remove`,
and `skipped` inventory with exact byte counts. Unmanaged files, unrelated
directories, symlinks, and incomplete backups are always skipped rather than
removed.

**Integrity verification vs. authenticated provenance.**
Checksums, SQLite `PRAGMA integrity_check`, hash-chained events, pinned
manifests, retained artifact digests, and bundled Git objects prove *internal
consistency* (no accidental corruption, truncation, or interrupted write). By
default, unsigned recovery bundles remain integrity-only
(`authenticity_status = "integrity-only (unsigned)"`,
`verification.kind = "integrity-only"`,
`verification.authenticated_provenance = false`).

To authenticate provenance completely offline against an adversary who can
rewrite backup storage, sign recovery bundles with a detached Ed25519 signature
sidecar (`bundle.json.sig`, schema `brokkr.recovery-bundle-signature.v1`) and
verify them against a single public key or multi-key PEM keyring:

```sh
# Take a signed recovery bundle (`--sign-key` implies `--bundle` and requires mode 0600):
brokkr journal backup --to /tmp/brokkr-backup --sign-key /path/to/backup-signing.pem

# Verify a recovery bundle offline without restoring to any destination:
brokkr journal verify-backup --from /tmp/brokkr-backup --verify-key /path/to/backup-keyring.pem

# Run an authenticated offline restore drill (reports `verified (ed25519 key <key_id>)`):
brokkr journal restore-drill --from /tmp/brokkr-backup --verify-key /path/to/backup-keyring.pem

# Restore only after offline signature and member verification both pass:
brokkr journal restore --from /tmp/brokkr-backup --to /tmp/restored.db --verify-key /path/to/backup-keyring.pem
```

`--sign-key` accepts an unencrypted Ed25519 PKCS#8 v1/v2 PEM or DER key (such
as `openssl genpkey -algorithm ED25519`) or a raw 32-byte seed, refuses
symlinks, non-regular files, and any group/world permissions
(`mode & 0o077 != 0`), wraps key-file read buffers, decoded PEM/seed buffers,
and candidate artifact read buffers in `zeroize::Zeroizing` for drop-time
zeroization (without claiming zeroization of `ring::Ed25519KeyPair` internals or
`Vec`/`String` reallocation copies), refuses to collect any retained artifact
that shares the signing key's `(dev, ino)` identity or whose SHA-256 matches the
`--sign-key` file bytes, decoded PKCS#8 DER bytes, or decoded 32-byte seed
(exact-file and decoded-seed copies; it does not scan arbitrary surrounding
documents for embedded key substrings), and never copies key bytes into the
bundle, journal, stdout, or stderr. `--verify-key` accepts a raw 32-byte public
key, raw 44-byte SPKI DER, or a PEM file with one or more `PUBLIC KEY` blocks
for key rotation, rejecting non-canonical (`y >= 2^255 - 19`), off-curve, and
all 8 small-order Ed25519 torsion points at load time. Unsigned bundles remain
100% byte-identical and fail closed when `--verify-key` is supplied.

## Storage backends, split copies and PostgreSQL

Decision 0128 puts the store behind three synchronous ports: the run
event log, the projections rebuilt from it, and the queue's
coordination. Alongside the monolithic SQLite journal (`forge.db`),
Brokkr provides a local split layout (`fs:<dir>`, with
`<dir>/runs/<run-id>/manifest.json`, an append-only
`<dir>/runs/<run-id>/events.ndjson` per run, a rebuildable
`<dir>/index.db` and `<dir>/queue.db`) and a PostgreSQL backend in
`brokkr-store-pg`. For remote access to a journal over HTTPS, see the
[remote journal guide](remote-journal.md).

`brokkr journal migrate` copies runs without altering the source, using
`--from`, `--to`, `--db` and `--realms` (it does not accept `--store`
and ignores `BROKKR_STORE_URL`). Three source/destination pairs are
supported:

| Source (`--from`) | Destination (`--to`) |
|---|---|
| `sqlite:<path>`, or omitted (uses `--db`, `--realms`, or workspace `forge.db`) | absent or empty `<dir>` or `fs:<dir>` |
| `sqlite:<path>`, or omitted | `postgres://<user>@<host>/<db>` (or `postgresql://`) with empty Brokkr tables |
| `fs:<dir>` | `postgres://<user>@<host>/<db>` (or `postgresql://`) with empty Brokkr tables |

A non-empty local split destination directory is refused with
`migration destination '<dir>' is not empty` (`TargetNotEmpty`; symlinks
and non-directories are also refused). A PostgreSQL destination that
already has rows in any of Brokkr's eight tables (`brokkr_runs`,
`brokkr_events`, `brokkr_projected_runs`, `brokkr_projected_events`,
`brokkr_queue_entries`, `brokkr_queue_waits`,
`brokkr_provider_cooldowns`, `brokkr_worktrees`) is refused with `migration destination
PostgreSQL database '<target>' is not empty` (`PgTargetNotEmpty`);
populated unrelated tables in the same database are not checked. Migrating `fs:<dir>` to `<dir>` or `fs:<dir>` is
refused (`migrating from fs:<dir> requires a postgres:// destination`),
and neither `--from postgres://` nor `--to sqlite:` is supported. PostgreSQL
migrations run schema setup, emptiness checks, run import, projection
rebuild, cool-down sync and parity verification inside one serialized
`READ COMMITTED` transaction (decision 0130). `brokkr journal reindex`
rebuilds projections from the event log (`<dir>/index.db` or via
`--store` / `BROKKR_STORE_URL` for `fs:<dir>` and PostgreSQL; `sqlite:`
is refused). `brokkr-store-pg` opens plain TCP without TLS (supporting
`SCRAM-SHA-256`, cleartext password and `trust`) and enforces decision 0137:
`postgres://` and `postgresql://` targets are restricted to local and private
addresses (loopback `127.0.0.0/8` and `::1`, RFC 1918 `10/8`, `172.16/12`,
`192.168/16`, RFC 6598 `100.64/10`, RFC 4193 `fc00::/7`, and link-local
`169.254/16` and `fe80::/10` with RFC 6874 `%25<zone>` identifiers;
IPv4-mapped IPv6 `::ffff:0:0/96` is unwrapped against the IPv4 allowlist).
Non-private IPv4 or IPv6 literals, non-canonical IPv4 literals, trailing-dot hosts, `sslmode`
query parameters, and any hostname resolving (even partially) to a non-private
address are refused fail-closed before dialing. TLS-requiring or remote/public
servers need a local TLS tunnel or proxy, or serve the store over authenticated
HTTPS with `brokkr serve` (decision 0156; [remote journal guide](remote-journal.md)).

On PostgreSQL `brokkr runs` reads one kept row per run and not its events
(decision 0089 addendum): a run's writer keeps its row, `brokkr
serve` keeps the rows of the journal it serves, and `brokkr journal reindex`
keeps the row of every run without one. Run it once on a journal an older
binary wrote; until then those runs are read from their events, which is
slow and lists the same.

For reads (`brokkr runs`, `runs list`, `runs inspect`, `doctor`;
[#1455](https://github.com/feedback-loop-ai/brokkr/issues/1455) Slice 1,
decision 0131) and `brokkr queue add`, `list`, `cooldowns` and `repin`
(decision 0131 R5, decision 0148), `--store` (`sqlite:<path>`,
`fs:<dir>`, `postgres://<user>@<host>/<db>`, or `https://…`, loopback `http://…`) or `BROKKR_STORE_URL` (with
`PGPASSWORD` when omitted from a URL) selects the backend. On
PostgreSQL, `brokkr queue merged` also connects and records the merge
witness on that store (with the same entry-state refusals as SQLite) so
`--after <id>:merged` waits release there too
([#1695](https://github.com/feedback-loop-ai/brokkr/issues/1695)). Two
queue details to know before using `--store`:

- `queue list --store sqlite:<path>` (or
  `BROKKR_STORE_URL=sqlite:<path>`) still runs admission judging against
  that SQLite journal; only `fs:<dir>` and `postgres://` listings are
  unjudged, printing a note on `stderr`.
- `queue add --store fs:<dir>` (or `postgres://`) accepts `--reason` and
  succeeds without journaling the reason, printing a `stderr` notice that
  the reason is not journaled on that store backend alongside
  `queued entry <id>`.

**Note — journal-only queue commands accept `--store` and fail closed on
a backend ([#1531](https://github.com/feedback-loop-ai/brokkr/issues/1531)):**
`brokkr queue judge`, `move`, `hold`, `release` and `drop` accept
`--store <TARGET>` (conflicting with `--db`, with the same precedence
over `BROKKR_STORE_URL` as `queue list`) and act on the SQLite journal
only (decision 0131 R5); `brokkr queue merged` also acts on the SQLite
journal when given `sqlite:` or no target, records merges on
`postgres://`, and remains SQLite-journal-only on `fs:<dir>`. Passing
`--store sqlite:<path>` — or setting `BROKKR_STORE_URL=sqlite:<path>`
when `--store`, `--db` and `--realms` are omitted — acts on that SQLite
journal. Passing a backend target that a command does not support
(`fs:<dir>`, `postgres://<user>@<host>/<db>` or `https://…` for `judge`, `move`,
`hold`, `release` and `drop`; `fs:<dir>` or `https://…` for `merged`) — or leaving
`BROKKR_STORE_URL` set to one when no `--store`, `--db` or `--realms` is
passed — fails closed as `JournalOnly` before any journal or backend is
opened, naming the backend (with any PostgreSQL password redacted) and
whether `--store` or `BROKKR_STORE_URL` named it. Because a `--store` flag passed to `queue list` or `queue add` applies
to that single invocation alone, a later `move`, `hold`, `release`,
`repin`, `drop`, `merged` or `judge` given no target (`--store`, `--db`,
`--realms`, or `BROKKR_STORE_URL`) cannot know that an earlier listing
named a backend and acts on the workspace's SQLite journal whenever its
own checks admit that entry id. To make that visible, backend
`queue list` states on `stderr` that its listed entry ids are not
accepted by the SQLite-journal-only commands, and every entry-changing
or judging command (`judge`, `move`, `hold`, `release`, `repin`, `drop`
and `merged`) names the resolved store or journal (`sqlite:<path>`,
`fs:<dir>`, redacted `postgres://…`, or `https://…`) in its `stderr`
output. Pass the same `--store` (or keep `BROKKR_STORE_URL` set) so a
backend target routes to that backend or is refused instead of acting on
the workspace's journal.

`brokkr queue dispatch` (both standing and `--once`) accepts `--store
<TARGET>` (mutually exclusive with `--db`, overriding
`BROKKR_STORE_URL`) and routes `fs:<dir>`, `postgres://` and `https://` targets
through the storage ports (decision 0148, Slice 2B of
[#1455](https://github.com/feedback-loop-ai/brokkr/issues/1455)), as do
`brokkr run`, `resume`, `runs conclude` and `runs operator`.
`brokkr queue dispatch set-bound`, `brokkr queue dispatch status`,
`brokkr queue sweep`, the remaining journal verbs and `stats` take no
`--store`, ignore `BROKKR_STORE_URL`, and open the resolved SQLite
journal (`--db` / `--realms`, defaulting to `forge.db`) (decision
0131 R5). Migration is optional. The
[command reference](../reference/cli.md#brokkr-journal-migrate) lists
each command's flags.

## Digest-bound, single-use operator approvals

When a recipe declares an opt-in `"approvals"` gate on a working phase (such
as `ship`), the engine checks the run's approval ledger before starting any
seat attempt for that phase (decision
[0147](../decisions/0147-digest-bound-single-use-operator-approvals.md)).
Each approval binds the exact `run_id`, `action`, `candidate_commit`,
`candidate_tree`, `bundle_digest`, `policy_digest`, and `risk_tier`, counts
distinct `approver_id`s toward `required_approvals`, expires at
`now >= expires_at`, and is consumed exactly once in the append-only journal
as an additive `operator/commanded` annotation (`command: "approval"`).

If no valid quorum exists for the live clean candidate, the engine parks
before running the phase and records the expected digests in `run/parked`.
Record an approval (optionally asserting exact digests so a moved candidate
is refused before writing) or reject/revoke one locally:

```sh
brokkr runs operator approve --run latest --reason "verified candidate approved" --commit 0123456789abcdef0123456789abcdef01234567
brokkr runs operator reject --run latest --reason "needs another pass"
brokkr runs inspect --run latest
```

Any change to the candidate commit, tree, bundle, or policy automatically
invalidates earlier grants (`invalidated` in `brokkr runs inspect` and
`RunView.approvals`). Every attempt of a gated phase consumes its approval
quorum (including an attempt that fails before completing work), so retrying a
gated phase requires a fresh approval; consuming an approval a second time
fails closed. Local `--approver` / `$USER` identifiers provide audit
attribution and unauthenticated local distinctness (case-folded ASCII with
leading/trailing whitespace refused); cryptographic signer verification via an
external verification layer (such as Handfest) is a follow-up layer.
