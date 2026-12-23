# Dispatching

`brokkr queue dispatch` starts the queue's entries as admission admits them,
and hands each run to a driver of its own (decision 0110). This guide
covers what it does on each tick, how to keep it running under a service
manager, and what each way it can end leaves behind, with how to recover
from it.

One dispatcher holds one journal. A second dispatcher on the same
journal is refused, and the refusal names the one that holds it.

The commands in this guide name a SQLite journal with `--db <journal>`.
On an `fs:<dir>`, `postgres://` or `https://` store, `queue dispatch`
(with `--once` or standing), `brokkr runs`, `brokkr resume` and `brokkr
queue list` take `--store <target>` (or `BROKKR_STORE_URL`) in its place;
`--store` and `--db` are mutually exclusive. `queue dispatch status`,
`queue dispatch set-bound` and `queue sweep` act on a SQLite journal
only. `brokkr serve` holds a journal's dispatch lock while it serves it:
stop a local dispatcher before starting the server, and dispatch against
the server's URL meanwhile ([remote journal](remote-journal.md)).

## A tick

`brokkr queue dispatch --db <journal>` stands until it is stopped. Every
`--every <seconds>` (60 by default, from 5 to 3600) it runs one pass:

1. **Reconcile** what an earlier dispatcher left half-started. A claim
   with no run goes back to its place. A run linked with no `spawn` row is
   handed to a driver now.
2. **Sweep** the seat trees that closed effects left behind.
3. **Read the bound**: the number of counted refusals after which an
   entry is held.
4. **Judge the queue**, as `brokkr queue judge` would.
5. **Start each admitted entry**, in the queue's order. Each realm keeps
   a queue of its own, priority first, higher before lower, then place,
   and the realms take turns: the realm claimed from longest ago goes
   first, so a high-priority batch in one realm never starves another.
   `brokkr queue move` orders an entry only among those of its own realm
   and its own priority. Each entry gets
   its claim, its run, its link, its `spawn` row and its driver before the
   next entry is claimed.

The pass then prints what it did, one line per fact, the same lines
`brokkr queue dispatch --once` prints. After those come one line for each
driver that has exited since the last tick, with its run, its pid and its
exit status. The next pass starts `--every` seconds after this one began.
A pass that took longer than that is followed by the next at once.

A driver is `brokkr queue dispatch drive`, run from the dispatcher's own binary
in a session of its own. Its output goes to `<journal>.runs/<run>.log`,
beside the journal. The pass's `started:` line names the run, the
driver's pid and this log. Brokkr never removes these logs.

`brokkr queue dispatch --once` runs a single pass and returns without waiting
on the drivers it started. `--every` cannot be given with `--once`.

What a pass meets is reported, and the next pass judges it again. That
covers an unreadable host file, an entry that does not read, a contended
write and a refused claim: nothing latches. The dispatcher never resumes,
adopts, stops or concludes a run.

An entry queued with `--after ENTRY:CONDITION` starts only once its wait
holds. `completed` waits for the awaited run to complete, and `ended` for
it to end at all. A named ending of decision 0064, such as `3:shipped`
or `3:delivered-elsewhere`, waits for the run to be over and to have
ended exactly so; `unclassified` is not one. While the run is live or
parked the entry waits. Once it is over and ended otherwise, the entry
is held as `ended_otherwise`, and the reason names the ending it found.
Each pass reads the ending afresh, so a `classify` that names the awaited
ending lets the entry start; otherwise drop it or queue it again.

`merged`, as `3:merged`, waits for the awaited entry's work to merge,
which Brokkr learns only from the operator: `brokkr queue merged 3
--reason TEXT` records it, journaled with the reason (name the pull
request and its merge commit). Brokkr reads no code host. The record meets the
wait whatever the run came to. Without one, the entry waits while the run
is live or parked, and once the run is over it is held as `unmerged` until
the merge is recorded. Only an entry that started a run can be recorded
merged, and the record moves no entry's place or standing.

## Stopping it

The first SIGINT or SIGTERM:

- wakes the dispatcher at once if it is waiting for its next tick;
- lets an entry already in flight get its `spawn` row and its driver;
- claims nothing after that. Each claim reads the stop last, once it
  has judged the entry again, just before it writes; a signal that lands
  after that read is honoured by the next claim.

The dispatcher then prints that tick's lines, and a `driver exited:` line
for each driver that exited since. It names each driver still running
with `left running:`, and exits 0 with a `stopped:` line.

A second signal while the first is being handled ends the process at
once, with exit 128 plus the signal's number: 130 for SIGINT and 143 for
SIGTERM. Treat that as a crash (see below).

The drivers are never signalled. Each one leads its own session, so a
signal sent to the dispatcher, or to its process group, does not reach
them. They run on and finish their runs after the dispatcher has gone.

## Under a systemd user unit

Brokkr installs no service file. A user unit like this one runs the
dispatcher for one journal:

```text
[Unit]
Description=Brokkr dispatcher for ~/work's journal

[Service]
WorkingDirectory=%h/work
Environment=PATH=%h/.local/bin:/usr/local/bin:/usr/bin:/bin
ExecStart=%h/.local/bin/brokkr queue dispatch --every 60 --db %h/work/.forge/forge.db
KillMode=process

[Install]
WantedBy=default.target
```

- **`KillMode=process` is required.** Drivers stay in the unit's cgroup.
  Under the default `KillMode=control-group`, stopping the unit would kill
  every driver with it. With `KillMode=process`, `systemctl --user stop`
  sends SIGTERM to the dispatcher alone.
- **`PATH`** is what each driver's seats will find. Name the directories
  that hold the provider CLIs your recipes seat.
- **No `Restart=`.** Each ending below is meant for you to read before
  the dispatcher starts again. Restarting it on its own would hide that.
- When the unit starts again while drivers from its last run are still
  going, systemd warns about left-over processes. That is expected.

Install it as `~/.config/systemd/user/brokkr-dispatch.service`, then:

```sh
systemctl --user daemon-reload
systemctl --user enable --now brokkr-dispatch.service
journalctl --user -u brokkr-dispatch.service -f
```

## Under a launchd agent

On macOS, a launch agent does the same job:

```text
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>local.brokkr.dispatch</string>
  <key>ProgramArguments</key>
  <array>
    <string>/usr/local/bin/brokkr</string>
    <string>queue</string><string>dispatch</string>
    <string>--every</string><string>60</string>
    <string>--db</string><string>/Users/you/work/.forge/forge.db</string>
  </array>
  <key>WorkingDirectory</key><string>/Users/you/work</string>
  <key>EnvironmentVariables</key>
  <dict><key>PATH</key><string>/usr/local/bin:/usr/bin:/bin</string></dict>
  <key>StandardOutPath</key><string>/Users/you/Library/Logs/brokkr-dispatch.log</string>
  <key>StandardErrorPath</key><string>/Users/you/Library/Logs/brokkr-dispatch.log</string>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><false/>
  <key>AbandonProcessGroup</key><true/>
</dict>
</plist>
```

- **`AbandonProcessGroup`** stops launchd from killing the job's process
  group when the dispatcher exits. The drivers lead their own sessions
  anyway, so they are outside that group. The key makes that explicit.
- **`KeepAlive` is false**, for the same reason the systemd unit sets no
  `Restart=`.

Save it as `~/Library/LaunchAgents/local.brokkr.dispatch.plist`, then:

```sh
launchctl bootstrap gui/$(id -u) ~/Library/LaunchAgents/local.brokkr.dispatch.plist
launchctl kill SIGTERM gui/$(id -u)/local.brokkr.dispatch
launchctl bootout gui/$(id -u)/local.brokkr.dispatch
```

`launchctl kill SIGTERM` stops the dispatcher and leaves the agent
loaded. `bootout` unloads it, and also stops it with SIGTERM.

## What an ending leaves, and how to recover

A stop ends with its `stopped:` line, and a crash ends with no line of
its own. A refusal before the first pass is the verb's error on standard
error, and exits non-zero: another dispatcher holds the journal, or the
journal or its queue storage cannot be opened. Every other ending prints
a line that begins `ended:`, and exits non-zero. Read that line, then act
on it as below.

| Ending | What it leaves | How to recover |
|---|---|---|
| **A crash of the dispatcher** (killed, a second signal) | Possibly one entry `launching`, or linked to a run with no `spawn` row. Drivers already started run on. A crash after an entry's `spawn` row and before its driver started leaves that run reading `running` with no driver. | Start the dispatcher again. Its first pass reconciles: a claim with no run goes back to its place uncounted, and a linked run is handed to a driver. A run that already has its `spawn` row is never spawned twice, so a run left `running` with no driver needs resuming by hand, as for a spawn failure below. |
| **The host went down** | All of the above, and every driver went down with it: each run the dispatcher had handed to a driver now reads `running` with no driver. No line names them. | Start the dispatcher again: its reconciliation settles the queue, but never spawns a run twice. Find the runs left behind with `brokkr runs --db <journal>`, the ones still running, and `brokkr queue list --json --db <journal>`, whose `run` names each started entry's run and whose `launch` holds what it was queued with. Resume each with `brokkr resume --run=<run> --db=<journal>`, from that launch's workspace and with the flags it names (see below). On an `fs:`, `postgres://` or `https://` store, give each of these commands `--store <target>` instead of `--db`. |
| **Fenced out** (`generation N was fenced out`) | Nothing written after the fence. A newer dispatcher holds the journal. | On a SQLite journal, run `brokkr queue dispatch status --db <journal>` to see who holds it. Start a dispatcher only if it says the journal is not held. |
| **A replaced binary** (`the brokkr at … is not the one this dispatcher started from`) | Nothing claimed after the check. An entry already linked waits. | Start the dispatcher again, from the new binary. Its reconciliation hands the waiting entry to a driver of the new version. |
| **Any other start refusal**, or a store error | The entry in flight stays `launching`. The line names the refusal. | Fix what the line names (the journal or the host), then start the dispatcher again. Reconciliation returns the entry to its place uncounted. |
| **Queue storage this binary does not write** | Nothing written. | Run a brokkr that writes the journal's queue storage version. |

Two outcomes do not end the dispatcher, but leave a run for you to deal
with:

- **A driver that died.** The tick's line reads `driver exited: run …,
  driver pid …, …; the run reads running with no driver; resume it with:
  brokkr queue dispatch drive --entry=<entry> --claim=<claim> --db=<journal>`.
  The run is never spawned again, and the dispatcher does not adopt it.
  Read the run's log beside the journal, then paste the command.
- **A spawn failure.** The line reads `spawn failed: run … reads running
  with no driver (…); resume it with: brokkr queue dispatch drive
  --entry=<entry> --claim=<claim> --db=<journal>`. The run's `spawn` row
  already stands, so reconciliation will not spawn it again. Paste the
  command once the cause (for example, no free descriptor) has cleared.

The command is the driver the dispatcher would have started, run in your
terminal. It rebuilds the run's request from its queue entry, with the
bundle, repository and secrets the entry was queued with, so it works
from any directory. A run whose seat was cut off mid-attempt may then
park for your ruling, since that attempt's effect cannot be established.

`brokkr resume` compiles its bundle the way `brokkr run` does, from the
directory it runs in. To resume a dispatched run with it, as after the
host went down, read the entry's `launch` in `brokkr queue list --json
--db <journal>` (`--store <target>` on `fs:`, `postgres://` or `https://`) and run
`resume` from its `workspace`, with the same journal or store flag. Add a flag for each
of its other fields that is set:

- `bundle` of `dir`: `--bundle <dir>`;
- `bundle` of `recipe`: `--recipe <name>`, and `--recipes-dir
  <recipes_dir>` unless `recipes_dir` is your personal shelf
  (`$XDG_CONFIG_HOME/brokkr/recipes`, else `$HOME/.config/brokkr/recipes`).
  `--recipe` reads that shelf already, after the project's, and naming
  it as `--recipes-dir` too puts the recipe on both shelves, which
  `resume` refuses;
- `repo`: `--repo <path>`;
- `secrets`: `--secrets-file <path>`.

Without a bundle flag, `resume` looks for the workspace's default bundle.

A driver that exits once its run has finished, with the run reading
`completed` or anything else that is not `running`, needs nothing from
you.

## The bound and the readout

Both commands act on a SQLite journal (`--db`) only; they take no
`--store`.

- `brokkr queue dispatch set-bound <n> --reason <text> --db <journal>` sets how
  many counted start refusals hold an entry. The value is a whole number of
  at least 1, and 3 unless set. It is journaled as your command, and the
  next pass reads it.
- `brokkr queue dispatch status --db <journal>` opens the journal read-only and
  writes nothing. It says one of these:
  - `held by generation N (pid P on this host since T)`;
  - `not held; last held by generation N …`;
  - `not held; no dispatcher has taken this journal`.
  It also names the bound in force, and each entry left `launching`, or
  linked with no `spawn` row.

`brokkr queue list` is where you read each entry's verdict. It, `brokkr
queue judge` and `brokkr queue move` cover the active realm's queue: the
realm `--realm` names, else the one the repository at `--repo`, or the
working directory, is in. When no realm resolves, `list` covers every
realm, warns on stderr and labels each row by realm. `judge` and `move`
refuse and name the unresolved path. Use `--all-realms` to cover every realm, or name the
entry's realm with `--realm` to move it. An entry queued with no realm
waits in a queue of its own, labelled `-`. The judge checks for drift
across the whole journal and reports every realm in which it recorded a
latch, even when the listing is scoped to one realm.

## Boxed seats in linked worktrees

Under `boundary: namespace`, a seat running in a linked `git worktree`
(and, once decision 0138's later slices build them, every worktree the
dispatcher creates) receives a private Git common directory rather than a writable mount of the
shared `.git` directory:

- **Branch `HEAD` and ref isolation.** Only this worktree's own checked-out
  branch ref, this run's `refs/forge/<run_id>` /
  `refs/forge/keep/<run_id>/*` anchors, and read copies of the default
  branch (the one the main checkout's `HEAD` names) and of that branch name
  under every remote are staged into the private store. A seat can name its
  base (`git log main..HEAD`, `git merge-base HEAD origin/main`); a change it
  makes to a default copy is never promoted. Sibling branches, sibling
  worktree metadata, other remote-tracking refs, tags, and `info/refs` are
  absent inside the box, and `<git_dir>/HEAD` is mounted
  read-only (so `git commit` works normally, while branch-switching or
  rebasing `HEAD` inside the box fails closed). Read-only gate seats may run
  on a detached `HEAD`; work seats require an owned branch.
- **Promotion and index behavior.** When a settled work attempt ends, new
  commits on the worktree's branch and any modified run anchors are fetched
  with `fetch.fsckObjects=true`. Before the ref transaction commits,
  worktree branch ownership is re-verified and the host index is pre-merged
  into a temporary index via `git read-tree -i -m`, preserving unrelated
  host-staged entries and aborting before moving any host ref if host-staged
  changes conflict with a committed path. All changed refs then move in one
  atomic `--no-deref` compare-and-swap transaction (using `create` for
  absent refs) and the prepared index atomically replaces the host index.
  Uncommitted `git add` staging lives only in the seat's private index and
  is discarded with the private store at attempt end. If promotion is
  refused (for example because the host moved the branch concurrently or a
  staging conflict occurred), the private store is kept on disk and its path
  is named in the attempt error so no commits are lost.
- **Stashes, tags, and other refs.** Writes to `refs/stash`, tags, or
  auxiliary branches stay inside the seat's private store and are discarded
  when the attempt ends; commit work to the worktree's checked-out branch
  so it promotes back to the shared repository.
