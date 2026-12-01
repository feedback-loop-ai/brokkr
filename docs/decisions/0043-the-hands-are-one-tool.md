# 0043 — The model's hands are one tool, and the tool runs in an empty root (a Linux boundary)

Status: accepted (operator ruled in chat, 2026-09-03)
Date: 2026-09-03

Built: built
Amended by: 0041, 0063
Superseded in part by: 0045

## Context

Decision 0016 rules that a restriction a provider cannot express is a
compile failure: the agent would run with more power than it declares.
On 2026-09-03 that rule refused the operator's own ruling for the review
gates — `fable@high → opus@xhigh → sol@xhigh` — at the third link,
because Codex restricts by sandbox class, not by tool name, and every
review agent declares a tool allow-list:

```
seat 'review:correctness': agent 'review-correctness' cannot be served by provider 'codex' on
model 'sol': the provider declares tool_permissions unsupported … the agent's restriction to
["cargo","git","python3",…] cannot be expressed and the agent would run with MORE power than it declares.
```

The rule was right and the restriction was the wrong shape. A tool
allow-list bounds what the model may *run*; what the operator wants
bounded is what running anything can *touch*. Those are different
statements, and the second is stronger: a model that can run any command
inside a box holding only the worktree has less power than a model that
can run seven named commands against the whole host.

The same day the operator asked what the verifier and shipper seats do,
and the honest answer was: run two commands and write one file. Both are
gate class, so decision 0021 requires the trusted tier of them, and the
`exec` adapter is untrusted — not because anyone measured a script and
found it unreliable, but because ruling 7 starts every newcomer there.
The tier measures trust to *judge*, a stochastic axis. A pinned script has
no stochastic axis. What it has is a blast radius, and that is the same
thing the review gates needed bounded.

One design answers both, and it is not new: the boundary goes around the
model's tool calls, not around the harness. The harness keeps its
credential and its network to the provider outside the box, as trusted
control-plane code. What the model asks to run goes through one tool,
and every call executes inside a bubblewrap namespace built from an
empty root. Nothing of the host is bound but the worktree and the
read-only toolchain; there is a private home and a private tmp per call;
pid, ipc, uts and (by default) net are unshared; every capability is
dropped; the environment is cleared. A tool name list has nothing left to
protect.

Alternatives weighed:

- **Put the whole harness in a container.** Rejected: the harness needs
  the provider credential and the network, so the box would hold the
  key beside the model's commands, and a command could read it.
- **Let codex express the list as its `workspace-write` sandbox class.**
  Rejected as a one-provider patch: dsh cannot express a list either,
  and the coarsening would live in an adapter rather than in a boundary.
- **Drop the tool grants from the review agents.** Rejected: it widens
  every provider's grant to remove one provider's refusal.
- **Rule `exec` trusted.** Rejected: it would be a tier granted without
  the evidence ruling 3 asks for, to a driver that can run anything the
  operator can. The box is the thing that makes a script safe to seat,
  not a tier.

## Rulings

1. **Brokkr serves one workspace tool.** `brokkr hands serve` speaks MCP
   over stdio and offers exactly one tool, `workspace`, taking a command
   and a timeout. Each call runs `bash -lc <command>` inside a namespace
   built from an empty root: the worktree bound read-write at its own
   path; the host toolchain (`/usr/bin`, `/usr/lib`, `/bin`, `/lib` and
   their siblings) read-only where present; a generated identity and a
   files-only resolver; a private `HOME` and `/tmp` per call; pid, ipc,
   uts and cgroup unshared; every capability dropped; the environment
   cleared to exactly: `PATH`, `HOME`, `USER`, `LOGNAME`, `TMPDIR`, the
   locale (`LANG`, `LC_ALL`), `CI`, the two harness updater and
   telemetry switches, and the git entries ruling 6 names. Network is
   unshared unless the spec grants it. Output is bounded while it is
   drained, so a runaway command cannot grow the server's memory; time
   is bounded by the call. The boundary is never simulated: no `bwrap`,
   no tool. It is Linux's: bubblewrap has no port, and this decision
   claims nothing for another operating system.

   **Enforcement binding:** `brokkr-protocol::hands`; unit tests over the
   namespace argv and the JSON-RPC loop, and an integration test on Linux
   that reads inside the box, fails to read outside it, writes the
   worktree, and is cut off by the timeout.

2. **A site declares `hands` instead of a tool list.** An agent or an
   inline seat, panel member or sequence step may declare
   `"hands": "workspace"` or `{"kind": "workspace", "network": bool,
   "binds": [{path, mode, mask}]}`. Binds add host paths to the box in
   one of three modes: `ro`; `rw`, for nothing a hostile command could
   turn into a program the operator runs; and `overlay`, the host path as
   a read-only lower layer with every write kept in an upper layer that
   lives for the seat and never touches the host. A toolchain cache is
   bound `overlay`, with its credentials file masked behind `/dev/null`:
   cargo extracts and builds as it likes, and `~/.cargo/bin` on the host
   is what it was. Overlays need bubblewrap 0.10 or newer; a spec that
   binds one is refused on an older bwrap, at run start and at the box,
   never degraded to a writable bind. When a site has hands, its tool
   allow-list is not
   consulted: the box expresses the restriction. Each adapter says how it
   replaces the harness's own tools with the one boxed tool — Claude
   Code disables its built-in tools and loads only this MCP server; Codex
   sets its own sandbox read-only and adds the server — or declares
   `hands` `unsupported` with the measured reason, exactly as
   `tool_permissions` may. The site vocabulary stays closed; `hands`
   joins it.

   **Enforcement binding:** `hands` in the agent and adapter loaders,
   `compose` in the resolver, and the site parsers; a seat that names
   an agent cannot amend the agent's hands; a site with hands and secret
   bindings is refused, because the box clears the environment.

3. **A boxed `exec` command may hold a gate.** A deterministic command
   has no stochastic axis for a trust tier to measure; its blast radius
   is the box. An `exec` site declaring `hands` passes the gate-tier
   check; the engine runs the whole dispatch through `brokkr hands exec`,
   which builds the same namespace with this binary bound read-only and
   passes the driver's stdio straight through. An unboxed `exec` gate
   stays refused as 0021 reads.

   **Enforcement binding:** the gate refusal in `enforce_model_policy`;
   `hands_command` in the engine; `brokkr hands exec`.

4. **The box is part of the bundle's identity.** The run manifest gains
   `hands`, a map from site to box spec, published as
   `run-manifest.v6` beside v5 and absent when no site declares hands,
   so a bundle that boxes nothing keeps its exact identity. A bind added
   to a reviewer's box moves the digest of every bundle that hires it.

   **Enforcement binding:** `contracts/run-manifest.v6.schema.json`,
   `manifest_for`, the frozen-contracts test.

5. **The review gates hire as the operator ruled.** `reviewer`,
   `review-correctness`, `review-security`, `review-security-speckit`
   and `review-spec-compliance` chain `fable@high → opus@xhigh →
   sol@xhigh`, keep their tool grants for the record, and declare hands
   with `~/.cargo` bound `overlay`, its credentials masked, and
   `~/.rustup` read-only. The bundles that hire them move, and both
   digest pins say why. These agents are therefore Linux-only; `fast`
   and the recipes on its table keep their inline reviewer and stay
   portable.

   **Enforcement binding:** the five agent files; `bundles/self`,
   `recipes/panel-review`, `recipes/sdd` and `recipes/sdd-paranoid`
   compile with sol as the third link; the witness and compose pins.

6. **Git works in the box, and the box cannot plant a hook.** Before a
   box is built, the host reads the worktree's git directory and the
   seat's identity. A `git worktree`'s directory lives outside the
   worktree and is bound so git works at all; either way its `hooks`
   are hidden behind an empty tmpfs and its `config` is read-only, so
   nothing a boxed command writes can become a program the host runs
   on its next git invocation. The seat's identity reaches git through
   the environment, and `commit.gpgsign` is forced off the same way:
   seat commits are unsigned, as CONTRIBUTING already reads, and the
   signing wrapper and its key are never in the box.

   **Enforcement binding:** `git_facts` and the git block of `box_argv`
   in `brokkr-protocol::hands`; a test that boxes a `git worktree`,
   commits from inside it unsigned under the host's identity, finds the
   hooks directory empty, and fails to write the config.

7. **A run that boxes hands refuses to start without bubblewrap.**
   Compile is pure and consults no machine, so the refusal comes at
   `run`, `resume` and `rerun`, before a journal is opened or a seat
   spawned, naming the seats that declare hands. `brokkr doctor` says
   the same thing one step earlier.

   **Enforcement binding:** `refuse_unboxable` in `brokkr-cli`, called
   by the three verbs; a test that refuses a boxed bundle on an empty
   PATH and passes a plain one.

## Consequences

- What is *not* bounded by the box is egress: a boxed reviewer on codex
  still sends the worktree's contents to the provider, and what may be
  serialized toward a destination remains decision 0036's axis.
- Codex's native shell is not governed by the box. Its adapter fragment
  sets that shell `--sandbox read-only` and adds the boxed tool beside
  it, but codex offers no switch that removes the native shell, so on
  the sol link the model keeps a read-only view of the whole host,
  credential files included, while its writes go through the box. The
  claim "cannot see host files" holds for Claude Code and for exec; for
  codex it holds for writes only, until codex grows the switch.
- Ubuntu 24.04 LTS packages bubblewrap 0.9, which has no overlays. A
  machine on it runs boxed seats without overlay binds and refuses the
  review agents as shipped until a 0.10+ bwrap is installed; CI builds
  0.11 from its release tarball for exactly this reason.
- This is a Linux boundary and the document says so in its title.
  macOS and Windows compile a boxed bundle fine and refuse it at run
  start (ruling 7). A macOS box could follow as a second kind on that
  system's own sandbox; Windows has nothing comparable and gets none.
- The first run of this decision hard-stopped on its own review: the
  review found the `~/.cargo` read-write bind to be a persistence path
  out of the box, and git unusable in a worktree. Rulings 2 and 6 as
  written are that review's remedy.
- The dsh adapter declares hands unsupported, honestly: its tool surface
  is replaced only through a profile plugin, and that plugin is the next
  slice. Until then dsh seats keep the tool-list path. The lanetally
  wrapper is unsupported until its pass-through is measured.
- A boxed seat cannot receive a secret binding; the two are refused
  together. A future ruling may thread a binding into the box as an
  environment entry named in the spec; this one does not.
- The verifier and shipper become boxed `exec` scripts in a following
  slice: the verifier as the checks it already lists, the shipper's
  ledger as a `brokkr` verb rendered from the journal. This decision
  makes both seatable; it does not yet seat them.
- `brokkr doctor` reports whether `bwrap` is present, since a bundle with
  hands cannot run without it.

## Note — 2026-09-21, operator ruled on issue #307: the restriction is this box, not a command list

Issue #307 seats Astra as the engine smith (`implementer-engine`: `astra`
then `fable`, both `high`, the operator's 2026-09-20 chain ruling). Its
first commission said the hands box would enforce the office's
`["cargo", "git"]` allow-list. Triage showed that it does not: with hands
declared the resolver never consults `tools.allow`, a `HandsSpec` carries
only `network` and `binds`, and the hands tool runs the shell command it
is given. That claim is **withdrawn**.

The operator's 2026-09-21 ruling, recorded on the issue, answers both
triage escalations and changes nothing above:

- The restriction the engine smith owes is this decision's existing
  workspace confinement — ruling 2's box: the empty root, the writable
  workdir, the declared binds and the declared network. It is a
  filesystem and network boundary and not a command allow-list. The
  per-tool `["cargo", "git"]` list is not retained as a requirement, and
  no per-tool enforcement contract — shell-command semantics, a
  transport, native-tool bypass prevention — is authorized or designed.
- A work seat on a provider whose `tool_permissions` is unsupported is
  served through declared hands: under a boxed boundary (decision 0046)
  it needs the agent's `hands` and the provider's `hands.workspace`. A
  tool-listed seat with no hands keeps its existing refusal, word for
  word.
- `hands.harness.work` remains decision 0046's separate, unboxed path
  under the `harness` boundary, judged on every link of the chain by the
  rule that already exists. The two paths are not combined in one launch,
  and no composition change is made.

This note applies accepted semantics; it rules nothing new and this
decision's status is unchanged. The consequences above stand as written,
codex's read-only view of the host and provider egress included. What the
slice establishes is that the ruling is expressible — compile admission
and the composed launch, tested — not that it is proved: the first live
astra smith, cargo and git through the box on codex with a real commit
and verify passing, is the controller's measurement after it lands.

## Addendum — 2026-10-03, proposed: a single-shot exec box writes its overlays to RAM (#504)

Status: proposed; only the operator accepts this addendum.

Ruling 2 keeps an overlay bind's writes "in an upper layer that lives for
the seat and never touches the host", and both box kinds kept it in the
seat's session directory under the temporary directory. For an exec box
(ruling 3) that put the upper layer on whatever disk `TMPDIR` names: ext4
in the test suite, in coverage runs and on CI runners. The box's
pid-namespace init outlives bubblewrap's outer process, and its exit
unmounts the overlay, whose last reference syncs the upper layer's whole
filesystem. On a loaded host that sync outlasted the engine's settle
bound, and the init was read as a descendant still running after the
kill: a false `indeterminate` park of a verify or ship site whose script
succeeded (#504). The engine's settlement does not change.

1. `brokkr hands exec`'s box binds each `overlay` path with bubblewrap's
   `--tmp-overlay`: the upper layer is a tmpfs inside the box's own mount
   namespace, invisible to the host and gone when the box ends, so the
   unmount writes nothing back. The exec session keeps only the call's
   scratch. A hands server's box (`hands serve`, one box per tool call)
   keeps its upper layer in the session, because a call reads what the
   last one wrote.
2. The tmpfs carries no size of its own, so the kernel's default holds:
   half the host's RAM. A box that writes past it fails with `ENOSPC`
   inside the box; nothing falls back to disk. `--tmp-overlay` shipped in
   the same bubblewrap release as `--overlay`, so no bwrap has one without
   the other. That release is 0.11.0, not the 0.10 ruling 2 names:
   Debian's changelog lists the overlay options in a snapshot after
   0.10.0, first released in 0.11.0. The version refusal is raised to
   match: a spec with an overlay bind is refused before the box starts
   on a bwrap reporting less than 0.11, naming the version it reported,
   where a stock 0.10.0 used to pass admission and then fail at option
   parsing. A pre-release snapshot that has the options but reports
   0.10.0 is refused too, which is the closed side.
3. What the RAM holds was measured on Linux 6.17 with bubblewrap 0.11.0,
   the upper layers on a tmpfs: 256 KiB for a boxed `cargo test
   --workspace` of this repository from an empty target (cargo's
   `.global-cache` copied up; the build goes to the worktree's `target`,
   which is a read-write bind and not an overlay); 256 KiB per box in the
   #504 stress harness, two boxes at once; and 123 MiB and 110 MiB for
   two offline `go build ./...` of LaneTally modules with `~/go/pkg/mod`
   and `~/.cache/go-build` bound overlay and the build cache warm. Go's
   cost is copies of cache entries it already held, which it touches to
   mark used, and a cold cache costs what the build writes.
4. Twenty iterations of the stress harness (40 boxed runs beside two busy
   loops per core and four syncing writers, the sessions on ext4) parked
   7 runs before, 6 of them this class. Twice after, they parked 1 and 0,
   the one of a separate class ("its driver was not reaped after the
   kill"). Upper layers on `$XDG_RUNTIME_DIR`, a tmpfs capped at a tenth
   of RAM, parked 0 as well; that mechanism was not taken because it
   needs the directory to exist and be a tmpfs on every host, and a box
   filling it would starve the user's own session services.
5. The box is Linux's, so nothing changes on macOS.

## Addendum — 2026-11-28, ruled on #1091: seat scratch under the protected per-user run-states root

Status: accepted — operator ruled in chat 2026-11-30, "1477 - accepted" (https://github.com/feedback-loop-ai/brokkr/pull/1477)

This addendum amends ruling 1 for run-state scratch placement and its Linux
pre-spawn boundary checks. It cites decision 0046 ruling 4: the defended
writers under T1 are other UIDs and boxed seats. An unboxed
dispatch or a same-UID process outside a box already holds the engine's own
authority and stands outside the box boundary (decision 0046 ruling 4).
T2 (macOS Seatbelt) remains deferred to its own slice; the mount-table and
sysfs checks below apply on Linux.

### Where things live

- **Hands and scratch** for a run state stand under the engine's protected
  per-user root, `HOME/.local/state/brokkr/run-states/<key>/`, reached by
  the protected walk from `/` and kept private (`0700`) to the engine's
  user.
- **Journal, results, artifacts and store** stay at the run state's anchor
  in the worktree.
- **Legacy trees** at the old layout positions are never counted as live or
  removed by the engine: they are listed, following no symlink, for
  operator cleanup.

### Restrictions

Before any Linux box spawns, the single pre-spawn path enforces the
following checks and refuses fail-closed when `/proc/self/mountinfo` or
`/sys/block` cannot be read or parsed:

1. **Writable views of the root and its chain (H2).** No box's writable
   view (each generated view and each read-write bind, plus every mount at
   or below it) may hold or show the protected root, anything inside it,
   any directory on its chain up to `/`, or `HOME`. Each directory from `/`
   through `run-states` is placed by its own observed mount, and writable
   sources are judged by filesystem device and path within the filesystem.
2. **Interior mounts (H1).** No box is built while any mount point in the
   mount table lies strictly inside `run-states`, compared by path
   component (`run-states` itself being a mount point is not interior).
3. **Written overlay layers (H2a/H4a).** No box is built while any overlay
   record in the mount table has unparseable written-layer options or a
   written layer (`upperdir` or `workdir`) that overlaps `run-states`
   lexically, cannot be placed in the table, or places where
   `Places::shows` holds. On the evidence side, each judged overlay's
   observed written layers are placed by their observed mount ID (`statx`)
   and refused on disagreement with the walk or when unproved.
4. **Loop-backed mount rule (H3/H5).** Any mount beneath a writable source
   backed by a loop device — directly, as a partition, as a Btrfs member,
   or through `dm` or `md` — refuses as stacked (`Unprotected::Stacked`),
   and any mount whose backing cannot be observed or named refuses
   fail-closed. The worktree's and `run-states`'s own mounts keep their
   exact-ID exemption under H3/H5 (they remain subject to H7; plain Btrfs
   on NVMe and ext4 on dm-crypt over NVMe are admitted).
5. **H6, the kernel walk.** A path's mount is resolved by walking parent
   IDs from the namespace's single root record at `/` (whose parent ID
   names no record in the table) downward through each path prefix,
   following stacked children at the same mount point so the top of a
   stack decides, bounded by the table's length. Missing or multiple
   roots, ambiguous `(parent, point)` siblings, looping parent chains and
   relative paths refuse as `Unmapped`. One `project` helper maps
   `(record, path)` to `(dev, within)` for both the walk and `placed_id`.
6. **F1, hidden-prefix candidates for layer and backing strings.** An
   overlay's `upperdir`/`workdir` and a loop's `backing_file` were
   resolved when the overlay was mounted or the file opened; a later mount
   covering the resolving mount leaves the hidden record in mountinfo
   while H6's walk names the cover. For these two inputs only
   (`judge_overlay_layer` and `judge_loop_backing`), a box is refused when
   H6's walk OR any record whose mount point is a component prefix of the
   path (hidden or not), projected through the one `project` helper,
   places the path where `Places::shows` holds. For these two inputs only,
   this fail-closed rule replaces ar22's `top_unrelated` (stacked unrelated
   cover) and `unshadowed` (deeper unrelated child beneath a `run-states`
   prefix) layer verdicts with refusal, while H6's walk serves every other
   caller unchanged.
7. **H7, the host-wide loop scan.** Before spawning, the engine reads
   `/sys/block/*/loop/backing_file` on Linux behind the edge seam. An
   unreadable `/sys/block` listing or unreadable `backing_file` (other
   than `NotFound` when an entry vanishes between listing and read)
   refuses (`Bound::LoopUnread`). Each bound loop's backing path — other
   than one ending in ` (deleted)` — must be a strict absolute path and
   refuses (`Bound::LoopBacking`) whenever H6's walk or F1's prefix
   candidates place it where `Places::shows` holds. Snap-style backings
   under `/var/lib/snapd/snaps` on an unshadowed root and hosts with no
   loop devices are admitted.

### Residual

Under the operator's stop rule (2026-11-28, on #1091 c-7243662290, ruling
option 1 of c-7239351771):

> "if ar22 holds again on a root-made instance, the unit lands with that
> residual instead of running a thirteenth round."

The following cases are accepted as recorded residual and not remediated
here:

- **The ` (deleted)` spelling.** A live file named
  `<run-states>/k/x.img (deleted)`, or an unlinked name whose inode keeps
  a hard link inside `run-states`, is admitted because H7 checks the
  ` (deleted)` suffix before placement. *Precondition:* write access in
  `run-states` plus loop set-up; under T1, a same-UID actor outside a box
  already holds the engine's authority (decision 0046 ruling 4).
- **A symlink-spelled overlay layer on an overlay outside the judged
  sources.** For example, `/srv/link` pointing into `run-states` and used
  as `upperdir=/srv/link/k/up` on an unreached overlay projects lexically
  outside `run-states` and is not observed by the evidence edge.
  *Precondition:* root mounts the overlay; correctness established no
  writable route from the box to it.
- **A loop opened through a lazily unmounted bind (`umount -l`).** `d_path`
  renders a path relative to the detached mount root (for example
  `/k/log.img`), which places on the namespace root. *Precondition:* root
  binds, sets up the loop, and lazily unmounts the bind.
- **An overlay whose resolving bind was moved (`mount --move`) or plainly
  unmounted after the overlay mounted.** Linux overlayfs takes a private
  clone of the upper mount (`clone_private_mount`) and drops its path
  reference to the bind, so the bind can be moved or plainly unmounted
  while the overlay stays live. Its record then leaves mountinfo or moves
  to an unrelated mount point, leaving the stale `upperdir`/`workdir`
  string indistinguishable from an honest overlay whose upper lives on
  the root filesystem. *Precondition:* root binds `run-states`, mounts
  the overlay through that bind, and then moves or unmounts the bind
  (and, for a box-reached overlay, creates the stale directory path on
  the underlying filesystem).
- **Pre-spawn snapshot and overlay-rename input (R, ruled before ar22).** A
  mount changed or an overlay layer renamed after pre-spawn validation is
  outside the pre-spawn snapshot. *Precondition:* root (for mount changes)
  or a concurrent privileged/same-UID writer renaming outside the box
  after validation.
- **Other file-backed block drivers (`nbd`, `ublk`, ruled before ar22).**
  H5 and H7 inspect loop devices and standard block-stack topology, not
  `nbd`, `ublk` or other file-backed block drivers. *Precondition:* root
  configures a non-loop file-backed block device over a file inside
  `run-states`.
- **Mounts in namespaces this host's mount table does not show (ruled
  before ar22).** Pre-spawn checks read `/proc/self/mountinfo` in the
  engine's mount namespace. *Precondition:* root arranges a mount in
  another mount namespace absent from this host's mount table.

Reported non-blocking follow-ups (tracked for a follow-up story, not
remediated here): a self-parent root record (`1 1 … / /`) refusing
fail-closed as `Unmapped` (this host's root names an absent parent); the
conditional two-root refusal when a table has no overlays and no loops;
and the LOWs (the `backing_file` `fs::read` outside the opener inventory
matcher's token list, unrecorded individual removal controls on earlier
fixtures, doubly optional results in `child_at`/`split_layer`, and surplus
visibility on `place_at`).

### Rounds

The commissions and rulings for the `#1091` rounds are recorded in
`.forge/fires/commissions/1091ar*.md`.
This unit was merged onto `main` at `f28a19171`.

## Addendum — 2026-12-01, proposed: the temporary directory's walk passes macOS's system links (#1504)

Status: proposed; the operator rules on it at the pull request.

Before the engine reaps or lists dead sessions' trees in its temporary
directory, it reaches the directory above it from `/` following no link
(#1091). On macOS `/var`, `/tmp` and `/etc` are links in `/`, and a user's
temporary directory is spelled through `/var`, so it was never admitted
and nothing in it was reaped. The defended writers are those of the #1091
addendum: other UIDs and boxed seats (decision 0046 ruling 4).

### The rule

On macOS only, that walk passes a link when all of these hold: it stands
directly in `/`; uid 0 owns it; uid 0 owns `/`, and neither group nor
others may write `/`; and its target, read without following it, is
exactly `private/` followed by the link's own name. The walk goes on at
`/private/<name>`, entering `private` and then `<name>` following no link,
and judges everything below as before. Every other link, at any depth, of
any owner, with any other target, refuses as before. A temporary directory
whose own name is such a link (a `TMPDIR` of `/tmp` itself) is refused as
before: the rule is for the walk to it. Only the temporary directory's
admission takes this walk (the reap at a run's start, the sweep's pass and
its dry run, and agy's reap of its engine HOME directories). No other walk
changes, and nothing changes on Linux.

### Why a defended writer cannot use it

An entry of `/` is made, renamed or removed only by whoever may write `/`.
The rule passes a link only where uid 0 owns `/` and neither group nor
others may write it, and only a link uid 0 owns. So another user can
neither make such a link nor replace one, and neither can a boxed seat,
which holds no more than the engine's uid, where that uid is not 0. A link
either makes below `/` does not stand directly in `/`, whatever its target
reads. This trusts root, as the #1091 addendum's residuals do: a link of
this shape that root puts in `/`, and what root puts under `/private`, are
root's arrangement.

### The limit on macOS

On macOS a tool that takes its temporary directory from the system and not
from `TMPDIR`, `mktemp` without a template among them, writes outside the
seat's `TMPDIR`, and what it writes there is not removed with the attempt.
A template that names `$TMPDIR` lands in it.
