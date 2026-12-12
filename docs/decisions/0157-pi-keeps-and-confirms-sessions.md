# 0157 — pi keeps and confirms sessions

Status: accepted — operator ruled in chat 2026-12-12
Date: 2026-12-10
Built: built
Extends: 0151
Superseded in part by: 0161

The installed-version check and rejoin qualification share the isolated probe from decision 0149.

Decision 0161 supersedes the retained store placement in ruling 1.

## Context

The [pi 1.9.0 record](../evidence/adapters/pi-cli-1-9.md) shows that the
same ID can identify different sessions in different working directories.
It also shows that an exact session file path opens the original session
under its original working directory. Pi retains messages and tool results
in a version 3 JSONL tree, including records it writes when a tool is
interrupted.

## Rulings

1. **The engine chooses the store.** A cold visit uses a private session
   directory under run-local scratch and an assigned ID. Pi must name the
   ID on stdout and leave exactly one matching file with the same header.
   The cold creation warning is expected.
   **Enforcement binding:** the pi driver replay and store tests exercise
   the assigned ID, the explicit store flag and the exact filename match.
2. **The provider confirms a rejoin.** A matching, declared pi 1.9.0
   unboxed work seat opens the offered file by exact path. Pi must repeat
   its kept ID, creation timestamp and working directory. A visit from a
   different working directory declines the offer and starts cold. A refused
   rejoined stream retracts its retained root. A creation warning
   reported by the harness or a harness-side unknown session fails the
   seat. The isolated argv and completed
   assistant checks apply on every visit. An interrupted visit can be
   rejoined once the root has been confirmed and recorded.
   **Enforcement binding:** the adapter declares the measured standing and
   the driver refuses differing identities, new-session warnings and
   substituted models or thinking levels.
3. **Inspection reads the retained locator.** The declared kind
   `pi-session` carries a basename relative to its recorded home. The
   reader shows retained messages and tools in file order, marks branches,
   and displays unknown entries. The common local reader bounds the
   snapshot and opens the file under the recorded home without following
   a symbolic link at the locator.
   **Enforcement binding:** view replay tests cover the recorded
   sessions and the CLI test exercises an outside path and a symlink.

4. **An unqualified offer starts cold.** Pi and OpenCode use the shared
   qualification in decision 0161. Installed-version drift and an unreadable
   version decline with `unverified-harness` when decision 0149 admits the
   launch. A missing, unreadable or changed retained file or identity row
   declines with `instance-changed`, as for OpenCode's unavailable local store.
   The cold launch records the refusal even if its stream fails or the turn
   is refused. No root is confirmed from an unverified installed version.
   **Enforcement binding:** the pi replay suite exercises these declines,
   their cold launch rows and the isolated single version probe.

## Consequences

The existing seat-record fields carry the declared kind and address.
A project setting cannot override the explicit session directory.
The driver retains the store across visits. Rejoin qualification uses
the Linux pi 1.9.0 measurements in the adapter's unboxed work shape.

The public Rust API adds the pi-session constants and path validation in
`brokkr_core::seat` (`PI_TRANSCRIPT_KIND`, `is_pi_session_id` and
`pi_session_file_id`), `AdapterKind::kept_rejoin_standing` and
`TranscriptKind::PiSession` in `brokkr_protocol::adapter_data`, `brokkr_protocol::DeclaredTranscriptKind::PiSession`,
and `brokkr_view::transcript::TranscriptKind::PiSession`. Decision 0161
replaced the original private input key with the shared kept-session key.
