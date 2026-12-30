# 0199 — Run readers and single-run exchange share the selected store

Status: proposed
Date: 2026-12-29
Built: built
Amends: 0156

## Context

A run driven through a port can be absent from the local journal or share
an id with a different local run. Copying the run into SQLite to
inspect it would create state during a read and leave watch following a
copy. The event log, kept rows and cooldowns already supply the run views.
A transcript body lives on a session host outside that log.

## Rulings

1. Use one target selection for the console, watch, run readers, costs,
   ledger and single-run exchange. Explicit store and database conflict.
   Naming a map suppresses the environment default and requires validation
   even with an explicit store. Only SQLite uses local journal discovery.
   Enforcement binding is `TargetArgs`, `StoreTarget::explicit_from_env`
   and `shared_store_selection_honors_explicit_flags_and_never_creates_a_fallback`.
2. Read ports without opening a writer. Keep watch on the resolved id.
   Use the listing's kept rows at current heads for the console window
   and for creation stamps, reading the stream when a stamp is missing or
   might be cut. Preserve decision 0128's tie order. Enforcement binding
   is `PortReader` and `shared_store_pages_and_latest_only_open_selected_streams`.
3. A port supplies participant identity but cannot supply the local
   journal beside which transcript masking looks for secrets. Refuse
   transcript access by backend name before consulting local files, in
   both the command and console. Enforcement binding is
   `shared_store_watch_pins_its_run_and_refuses_local_transcript_access`.
4. Export verified streams and their manifests. Gate file names with
   `brokkr_store::admit_run_id`. Adopt a single export through
   `Journal::import_run`, sharing SQLite's redaction checks and receipt
   and the port's verified import, collision and projection rules.
   Enforcement binding is `shared_store_round_trip_and_readouts`.

## Consequences

The console displays two fleet pages. It scans one window of candidate
ids plus one lookahead per refresh, folding at most two pages of streams
when summaries are missing. A partial scan continues on the next poll.

## Addendum 2026-12-29 — Single-run adoption and live reads

The sidecar is an open manifest with a strictly boolean redaction marker.
Adoption records the returned arrival beside the chain in the same commit
as the events (0027 rulings 5 and 8). SQLite uses its arrival columns,
the split log stages `arrival.json`, and PostgreSQL uses the additive
`brokkr_arrivals` table. HTTP exposes `adopt-run-stream` at admin scope
and `arrival` at read scope. An old server refuses the new operation.
The existing stream import remains available for transfers without an
adoption receipt. Enforcement bindings are
`single_export_persists_arrival_over_http_and_on_sqlite_and_split_logs`
and `single_export_persists_arrival_across_postgres_connections`.

Watch and export use crossing-checked discovery. Import checks a named
map before credentials or input files. HTTP latest uses the served
journal's list order on ties. The console quarantines individual read
failures and lets a checkpoint change its own row without restarting
the page. Enforcement bindings include
`shared_store_quarantines_only_the_damaged_selection` and
`shared_store_window_bounds_stream_reads_during_checkpoints`.

## Addendum 2026-12-29 — Bounded fleet reads and adoption checks

The bounded form of the HTTP read operation `list-run-ids` returns the
next candidate ids in byte order and the remaining count. The console
requires a server that accepts this form. PostgreSQL and SQLite bound
the result in SQL. A file log walks directory entries and retains only
the requested batch of names.
The console asks for compact summaries of those ids at their heads. It
derives waits before placing rows or cutting cursors (0103 ruling 2a).
Across batches it retains only the best window and lookahead, rechecking
their heads each poll. A filter or cursor change starts a fresh scan.
A stream without a current summary must verify against the requested id
before folding. Damage travels as a typed refusal over HTTP and quarantines
that run. The bindings are
`shared_store_window_bounds_stream_reads_during_checkpoints`,
`shared_store_window_places_waits_before_cutting_cursors` and
`shared_store_http_listing_survives_one_damaged_stream`.

PostgreSQL and HTTP break creation-time ties by the journal's list order.
The HTTP adoption handler refuses a missing or different attested
manifest before handing the stream to storage (0027 ruling 7).
PostgreSQL reads the arrival as JSON with its original escapes.
The bindings are `http_latest_preserves_list_order_with_and_without_kept_rows`,
`adoption_refuses_a_manifest_outside_the_attestation` and
`single_export_persists_arrival_across_postgres_connections`.

## Addendum 2026-12-29 — Refreshing the retained window

A fold limit defers changed heads for retry. The console still checks
unchanged winners and removes vanished keys. Only a contiguous batch
advances the scan. Background scans keep the last completed older count
while rechecking the window. A foreign kept identity requires a verified
fold. The bindings are
`shared_store_window_rechecks_winners_past_the_fold_budget`,
`shared_store_window_loses_only_the_vanished_run` and
`shared_store_window_refolds_a_foreign_kept_identity`.

Malformed envelopes retain their run and sequence over HTTP. Damaged
tie metadata leaves the candidate without a list order, as in a full
listing. Every direct adoption checks the same attestation as HTTP.
The bindings are `every_typed_refusal_is_read_back_as_itself`,
`shared_store_tied_order_quarantines_only_run_damage`,
`adoption_refuses_a_manifest_outside_the_attestation` and
`single_export_persists_arrival_across_postgres_connections`.

## Addendum 2026-12-29 — Fleet summaries and direct adoption

The console requests `FleetOf` with the candidate ids. Each answer carries
the page row, the indexed head and any head event needed to place a wait.
The console checks the id and folded head before using a summary. It
refolds a mismatch. A completed scan restarts even with pending retries.
Unvisited keys need no writer intervention. The bindings are
`shared_store_window_bounds_stream_reads_during_checkpoints`,
`shared_store_scan_restarts_past_a_window_of_damage` and
`stale_json_at_current_index_columns_is_refolded`.

HTTP preserves JSON decoding errors so that a malformed manifest
quarantines one run. A missing event file in a published filesystem run
is damage. The console distinguishes damage from disappearance, including
a disappearance while opening a run. The bindings are
`shared_store_http_quarantines_an_unindexed_malformed_manifest`,
`shared_store_missing_events_quarantines_then_vanishes_without_a_fleet_tick`
and `shared_store_vanishes_between_head_and_open`.

Direct and HTTP adoption take a validated `AdoptionManifest`. The sealed
start must attest the manifest and supply a nonblank feature in its
payload or manifest (0027 ruling 7). The binding is
`adoption_requires_a_sealed_feature_directly_and_over_http`.

## Addendum 2026-12-29 — Fleet rechecks

`HeadsOf` rechecks retained rows by sequence and hash, including runs
without a kept projection. PostgreSQL returns only those keys and the
run id. Opening a run still verifies its stream. A retry shares the
window and lookahead budget and requires no writer action.

PostgreSQL withholds stale page rows. It checks canonical text for a
possible wait when JSONB is absent and reads at most 16,384 characters
of a candidate wait envelope. An incomplete envelope requires a verified
fold. The console checks the wait's run id, sequence and hash against
the indexed head before placing the row. The bindings are
`shared_store_window_skips_whole_features_on_every_poll`,
`shared_store_fleet_omits_large_nul_checkpoints`,
`shared_store_window_refolds_a_foreign_kept_identity` and
`shared_store_scan_restarts_past_a_window_of_damage`.

## Addendum 2026-12-29 — Fleet page boundaries

A retained refusal keeps its place while it waits for a verified fold.
Opening the selection precedes pagination so a vanished run contributes
to neither cursor. PostgreSQL keeps whole timestamps in the whole
projection and caps the fleet join at 64 KiB per page row. An oversized
legacy row takes the missing-summary path. A wait on the start event
counts like any other applied wait. The bindings are
`shared_store_scan_restarts_past_a_window_of_damage`,
`shared_store_vanishes_between_head_and_open`,
`fleet_bounds_stamps_even_for_older_kept_rows` and
`shared_store_fleet_places_a_wait_on_the_start_like_the_stream`.
