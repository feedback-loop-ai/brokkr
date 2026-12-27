# Serve a journal to remote workers

Run `brokkr serve` on the host that owns the journal. Remote workers use
`--store https://host:port/` on the commands that accept a storage target.
They need their own checkout, recipes, and worker configuration. The server
provides access to the journal and queue.

## Provision access

Mint a separate token for each client. The command writes the token to stdout
and the server's digest line to stderr. Keep the token file private and give
the journal host only the digest line.

```sh
umask 077
brokkr serve token --scope worker > worker.token 2>> journal.tokens
```

The token file used by the server contains one scope and one SHA-256 digest
per line. Give readers a `read` token for queries, dispatchers a `worker`
token to claim and drive runs, and operators an `admin` token to enqueue,
repin, import streams, or rebuild projections. Each scope includes the
permissions of the scopes below it.

On the client, provision the secret at the host level or in the workspace.
Supply the token on stdin.

```sh
cat worker.token | brokkr system secrets set --host BROKKR_STORE_TOKEN
```

An existing workspace secrets file takes precedence over the host file. To
store the token there, run the same command from that workspace and omit
`--host`. `brokkr doctor --store https://journal.example.net:8431/` reports
which target you selected and whether the secret resolves.

## Start the server

Use a PEM certificate chain valid for the server name and its PEM private key.
Listen on the desired interface and restrict network access to your clients.

```sh
brokkr serve --store fs:/var/lib/brokkr/journal \
  --listen 0.0.0.0:8431 --tokens /etc/brokkr/journal.tokens \
  --tls-cert /etc/brokkr/server-chain.pem --tls-key /etc/brokkr/server-key.pem
```

The backend can also be `sqlite:/path/to/forge.db` or
`postgres://user@db.example.net/brokkr`. Use a split filesystem or PostgreSQL
store for workers that start provider effects guarded by a route cooldown.
A co-located SQLite journal serves reads, queue operations, and appends
without that route fence.

The default listen address is `127.0.0.1:8431`. Cleartext HTTP is available
on loopback for local use. An address outside loopback requires both TLS
files. For a private certificate authority, set `BROKKR_STORE_CA` on each
client to the path of a PEM file containing the trust roots. Clients verify
the server name and use the built-in public roots by default.

The server holds the journal's dispatch lock. Stop a local dispatcher before
starting the server and run dispatch against the HTTPS URL while the server is
up. SIGINT or SIGTERM stops accepting connections, lets requests already
accepted finish, and releases the journal lock. Restart the server after
updating the digest file or the TLS files.

Over PostgreSQL the server also keeps one row per run for `brokkr runs`, on a
second database session: it folds every run without one when it starts, then
looks every 30 seconds for runs that moved. A listing asked for during the
first pass folds the runs still missing and so takes longer.

## Dispatch and read runs

An operator with an admin token adds jobs from the workspace. A worker with
its own token dispatches those jobs. Use a workspace layout that gives the
worker access to the checkout and recipe paths recorded on the entries.

```sh
brokkr queue add --bundle ./bundle --feature update-api --reason "scheduled work" \
  --store https://journal.example.net:8431/
brokkr queue dispatch --store https://journal.example.net:8431/
brokkr runs --store https://journal.example.net:8431/
brokkr runs inspect --run latest --store https://journal.example.net:8431/
```

Queue verbs that act on the SQLite journal only (`hold`, `release`, `move`,
`drop`, `merged`, and `judge`, decision 0131 R5) refuse `--store https://…`
(and loopback `http://…`) just as they refuse `fs:` and `postgres://`. Run
them directly against the SQLite journal; `queue add`, `list`, `cooldowns`,
`repin`, and `dispatch` work over HTTPS.

## Session rejoin on a retry

A seat rejoins the provider session its earlier attempt opened only when
the engine that continues the run is on the machine and account that
started it. The worker that starts a run states a fingerprint of its own
machine and account, and the journal keeps it beside the run: in
`runs.origin_host` on a `sqlite:` backend, in `brokkr_runs.origin_host` on
PostgreSQL. The server never records its own host for a worker's run. On a
retry the worker compares the recorded value with its own, and anything
but an equal value starts the seat cold:

- a run another worker host started;
- a run with no recorded origin: one imported or migrated into the
  journal, or one started before the journal kept the value;
- a run on an `fs:` backend, which keeps none;
- a run started through a server older than the worker. The run starts and
  runs, it only never rejoins.

A cold start costs provider cache and nothing else. The fingerprint is a
hash, so the journal holds an equality token and no hostname or home path.

A PostgreSQL backend moves to schema version 7 on the first writable open
by a brokkr that keeps the value. A brokkr built for version 6 then refuses
the store, so upgrade the server and every host that opens the database
directly together.
