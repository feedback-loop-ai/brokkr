# Run pages during an update (#1805)

The CLI tests use the in-process PostgreSQL server directly and through
`brokkr serve`. The mock releases its database lock for a writer on the
second named detail query. No sleep controls the interleaving.

## Commands

```sh
cargo test --locked -p brokkr-cli --test it -- store_runs_snapshot::hide_settled_never_returns_a_completed_run --exact
cargo test --locked -p brokkr-cli --test it -- store_runs_snapshot:: --nocapture --test-threads=1
```

The captured runs used these commands with `--all-features` immediately
after `--locked`. The commands above use the default build for the
repository's test filter check.

With the tests in place and the reader from `a45595b5cd`, the second
command reported `0 passed; 8 failed`. Restoring the fix gave
`8 passed; 0 failed`.

## Completion during a filtered read

`hide_settled_never_returns_a_completed_run` and
`http_completion_while_listing` produced equal JSON. The captures below
use compact JSON with keys sorted. Both readers started with this page.

```json
{"behind":0,"count":1,"next":null,"runs":[{"acknowledgement":null,"created_at":"2026-11-28T10:00:00Z","detail":null,"ending":null,"ending_cited":null,"feature":"run-live","hire":null,"last_recorded_at":"2026-11-28T10:00:00Z","late_tail":null,"phase":null,"quarantine":null,"residuals":[],"run_id":"run-live","seq":1,"status":"running","status_known":true,"status_word":"running","title":"run-live","verdict":{"detail":null,"reason":null,"residual":null,"rule":null,"standing":"running","text":""},"waits":{"waits":[]},"wants":null}],"view_version":34}
```

The original reader printed this page during completion despite
`--hide-settled`.

```json
{"behind":0,"count":1,"next":null,"runs":[{"acknowledgement":null,"created_at":"2026-11-28T10:00:00Z","detail":null,"ending":"shipped","ending_cited":null,"feature":"run-live","hire":null,"last_recorded_at":"2026-11-28T10:02:00Z","late_tail":null,"phase":null,"quarantine":null,"residuals":[],"run_id":"run-live","seq":2,"status":"completed","status_known":true,"status_word":"shipped","title":"run-live","verdict":{"detail":null,"reason":null,"residual":null,"rule":null,"standing":"shipped","text":"—"},"waits":{"waits":[]},"wants":null}],"view_version":34}
```

The fixed reader printed the following page during completion. Both
versions printed this same page afterwards.

```json
{"behind":0,"count":0,"next":null,"runs":[],"view_version":34}
```

## Two pages and removal

`tied_rows_move_and_disappear_during_paging` and
`http_ties_cursor_and_refill` produced equal pages with `--limit 2`.
The table extracts the returned IDs, sequences and complete cursor.
The writer advanced `b` during the first page read, then paused through
the repeat and the request with `--after`.

| Read | Rows in order (ID @ sequence) | `next` |
| --- | --- | --- |
| Initial tie | c @ 1, b @ 1 | `needs-you:1795860000000:b` |
| During update | b @ 2, c @ 1 | `needs-you:1795860000000:c` |
| Repeat | b @ 2, c @ 1 | `needs-you:1795860000000:c` |
| After cursor | a @ 1 | `null` |
| During removal of b | c @ 1, a @ 1 | `null` |

## Unpaged reads during an update

The two tests below run the real CLI first over PostgreSQL and then over
HTTP. To isolate HTTP on failure, I also ran the tests with only the HTTP
call in `both_readers`. The command follows the same feature selection as
the captures above.

```sh
cargo test --locked -p brokkr-cli --test it -- store_runs_snapshot::unpaged_ --nocapture --test-threads=1
```

With the two unpaged bypasses from `60f2c78b9a`, both runs reported
`0 passed; 2 failed`. Restoring the checks gave `2 passed; 0 failed`
and the full snapshot suite gave `10 passed; 0 failed`.

- `unpaged_missing_rows_cannot_mix_heads` completes a and then b between
  their stream reads. Both readers used to print c and a at sequence 1.
  Both now print only c at sequence 1, just as on the repeat read.
- `unpaged_fallback_reselects_when_a_stream_vanishes` removes a before
  its manifest read on a store without `brokkr_kept_runs`. Both readers
  used to report `run 'a' not found`. Both now return c and b at sequence 1.

## Polling a single run during dispatch

The following command uses the same feature selection as the captures
above. It reported `13 passed; 0 failed`, including the HTTP dispatch
test that previously exhausted the three attempts.

```sh
cargo test --locked -p brokkr-cli --test it -- store_runs_snapshot:: store_ports_cli::http::explicit_secrets_file_works_for_queue_dispatch_and_runs_readouts --nocapture --test-threads=1
```

- `unpaged_fallback_lists_a_continuously_advancing_run` advances b before
  every stream read. With the reader from `62b90f1c7e`, it failed with
  `the journal changed during all 3 attempts to read a page`. Both readers
  now list b at sequence 2 in review.
- `unpaged_single_stream_rechecks_membership` makes a visible before b
  finishes. Disabling the ID comparison returned
  `{"count":0,"runs":[],"view_version":34}`. With the comparison restored,
  both readers list a at sequence 1.
