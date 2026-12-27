# 0142 — The container boundary stands on the outer container: unprivileged execution with explicit attestation, full-tree read-only hashing, and fail-closed reach refusal

Status: accepted — operator ruled in chat 2026-12-06
Date: 2026-12-06

Built: built
Amends: 0046
Amended by: 0162, 0181

## Context

Decision 0046 named `container` as the third boxed boundary alongside
`namespace` (bubblewrap) and `seatbelt` (`sandbox-exec`) and envisioned
slice (iii) launching a nested container image via an engine such as Docker
or Podman. In practice, operators increasingly run Brokkr itself inside an
unprivileged OCI container (CI runners, Kubernetes pods, devcontainers,
rootless worker images) where nested user namespaces (`CLONE_NEWUSER` /
`bwrap`) and Docker-in-Docker daemons are deliberately unavailable or
prohibited.

Without a first-class unprivileged container execution profile, those
environments were forced to downgrade to `harness` or `open` — losing
boxed `exec` gates, scrubbed per-call environments, deterministic read-only
tree verification, and a clean boundary record — even though an outer
container already isolates the host OS, filesystem, and network.

At the same time, running without nested namespaces carries concrete
security obligations that cannot be papered over:

1. **No silent execution on bare metal.** Running `boundary: container` on
   an ordinary bare-metal host without an outer container would silently
   drop OS, mount, and network isolation.
2. **No silent dropping of `HandsSpec` or sealed reach.** Because Brokkr
   builds no nested mount or network namespace under `container`, it cannot
   build per-call `ro` bind mounts, `overlay` upper layers, file `mask`s,
   or mount-hidden secrets stores itself. Silently ignoring `hands.binds`,
   `hands.network: false`, or an accessible secrets store would fail open.
3. **Full-tree read-only enforcement.** Because the outer container mounts
   the worktree read-write so work seats can edit it, read-only seats
   (both `class: gate` seats and read-only `class: work` reviewers such as
   panel positions declaring `access: "read-only"`) must be guarded by a
   deterministic full-tree SHA-256 snapshot that hashes tracked, untracked,
   gitignored, and submodule files alike without blocking on special files
   such as FIFOs or sockets, and reports any mutation as `GATE-CHANGED-TREE`
   (`EffectIndeterminate`, never auto-retried `EffectFailed`).
4. **Scoped environment, scratch, and Git rules.** Every call runs under
   `env_clear()` with private per-call `HOME`/`TMPDIR`, an explicit closed
   allowlist for bounded egress-proxy and harness-home variables,
   process-group termination on timeout, in-workspace `.brokkr/work/`
   scratch pinned from the realm root (never the mutable worktree), and
   `-c safe.directory=<exact_worktree_path>` scoped strictly to `container`
   mode (never `*`, and never bypassing ownership checks in `namespace` mode).

## Rulings

1. **Outer-container trust model (amends 0046 rulings 1 and 2).** Under
   `boundary: container`, Brokkr runs boxed `workspace` tool calls and
   boxed `exec` commands directly inside the outer container without
   requiring nested `bwrap`, `docker`, or `podman`. The outer container
   owns OS-level filesystem, PID, and network isolation; Brokkr enforces
   per-call environment scrubbing, private `HOME`/`TMPDIR`, process-group
   termination on timeout, and deterministic full-tree read-only hashing.
   `boundary: container` is a built boundary (`BuiltBoundary::Container`)
   that may hold gates as 0046 ruling 4 provides.

   **Enforcement binding:** `crates/brokkr-hands/src/hands/container.rs`,
   `crates/brokkr-hands/src/hands/call.rs`,
   `crates/brokkr-runtime/src/engine.rs`,
   `crates/brokkr-cli/tests/container_boundary.rs`.

2. **Refusal on bare-metal / non-container hosts unless explicitly attested
   (amends 0046 ruling 2).** `boundary: container` refuses at run start,
   resume, rerun, and direct `brokkr hands serve`/`exec --boundary container`
   unless standard outer-container runtime markers are detected
   (`/.dockerenv`, `/run/.containerenv`, container cgroups in
   `/proc/1/cgroup`, or non-empty `container` / `KUBERNETES_SERVICE_HOST`
   environment markers) OR the operator explicitly attests outer-container
   isolation via `"attest_outer_container": true` in `container.json`
   (propagated as `--attest-host`). Detecting an outer container proves
   only that Brokkr is not running directly on bare metal; it does NOT by
   itself prove outbound network isolation (see ruling 3).

   **Enforcement binding:** `detect_outer_container`,
   `validate_container_hands` in `crates/brokkr-hands/src/hands/container.rs`,
   `refuse_unboxable_with` in `crates/brokkr-runtime/src/boundary.rs`, and
   `crates/brokkr-cli/src/hands/container.rs`.

3. **Fail-closed refusal of unisolated network, unisolated binds, and
   exposed secrets stores.** Under `boundary: container`, Brokkr builds no
   network or mount namespace and therefore refuses:
   - any seat declaring `hands.network: false` (including the default
     `"hands": "workspace"`) unless `"network_isolated": true` is
     explicitly declared in `container.json` (propagated as
     `--network-isolated`) attesting that the outer container isolates
     outbound network egress;
   - any seat declaring non-empty `hands.binds` (mounts, overlays, or
     masks) unless `"allow_unisolated_binds": true` is explicitly declared
     in `container.json` (propagated as `--allow-unisolated-binds`);
   - any non-empty or uninspectable secrets store named in `Sealed.store`
     unless `"allow_shared_store_reach": true` is explicitly declared in
     `container.json` (propagated as `--allow-shared-store`).
   Absent or 0-byte regular store files carry no secret bytes to expose.

   **Enforcement binding:** `Unboxable::ContainerNetwork` and
   `Unboxable::ContainerBinds` in `crates/brokkr-runtime/src/boundary.rs`,
   `validate_container_hands` in `crates/brokkr-hands/src/hands/container.rs`,
   `Engine::prepared` in `crates/brokkr-runtime/src/engine/boxed.rs`, and
   `crates/brokkr-cli/src/hands/container.rs`.

4. **Full-tree read-only SHA-256 enforcement for gates and read-only work
   reviewers, and refusal of mixed read-only/writable concurrent panels.**
   Under `boundary: container`, every `class: gate` site and every
   read-only `class: work` site (`access: "read-only"`, single, all-RO
   panel, or sequence step) takes a before- and after-snapshot by walking
   the workspace filesystem tree directly (never filtering via
   `git ls-files --exclude-standard`), hashing tracked, untracked,
   gitignored, `.git/info/exclude`, and initialized submodule / nested
   repository files, recording directory entries (catching empty `mkdir`)
   the checkout root directory mode, exclusion-ancestor directory modes
   (such as `.brokkr` when `.brokkr/work` is excluded), and full permission
   mode bits (`mode & 0o7777`), and capturing integrity-critical `.git`
   metadata in a separate typed key namespace (`SnapshotKey::Workspace`,
   `SnapshotKey::GitWorktree`, `SnapshotKey::GitCommon`,
   `SnapshotKey::GitBranchRef`, `SnapshotKey::GitLinkTarget`) with strictly
   injective display paths so tracked files literally named
   `.git-worktree/...`, `.git-common/...`, or `[git-common]/...` can never
   collide with Git entries. Primary checkouts (including a symlinked
   top-level `.git` pointing to an external Git directory or regular
   gitfile, recording the symlink target and any external gitfile's own
   checked bytes under `SnapshotKey::GitLinkTarget`) watch `HEAD`, `refs/`,
   `packed-refs`, `config`, `hooks/`, and `info/exclude`. Linked worktrees
   record the `commondir` pointer file bytes (preserving trailing spaces in
   `gitdir:` and `commondir` directory names while stripping only line
   endings) and scope the shared `commondir` snapshot to this worktree's
   own `HEAD`, `config.worktree`, and the single resolved branch ref chain
   `HEAD` follows under `SnapshotKey::GitBranchRef` — resolving per-worktree
   refs (`HEAD`, single-level pseudorefs, `refs/{bisect,worktree,rewritten}/*`)
   under `gitdir` and shared refs (`refs/heads/*`, etc.) exclusively under
   `commondir` (loose ref falling back to `packed-refs`, including past an
   empty loose-ref directory, while iteratively following chained symbolic
   refs up to a bounded depth and failing closed on cycles or overflow) —
   plus shared `config`, `hooks/`, and `info/exclude`, deliberately omitting
   common `HEAD` and unrelated sibling `refs/heads/*` or `refs/forge/*` so
   concurrent sibling worktrees committing on other branches or packing refs
   do not trigger false `GATE-CHANGED-TREE`. Workspace scratch initialization
   under `.brokkr/work` validates `.brokkr` and `.brokkr/work` step-by-step
   with `O_DIRECTORY | O_NOFOLLOW` (refusing symlinked or non-directory
   ancestors) and enforces `O_NOFOLLOW | O_NONBLOCK`, `is_file()`, and
   `nlink() == 1` on `.brokkr/work/.gitignore` so hard-linked tracked files
   are never truncated or overwritten.
   Only the caller-configured active engine scratch/state subtrees are
   excluded (so `.brokkr/work` is never excluded when `workspace_scratch`
   is `false`, and `.forge` / `.brokkr/state` as a whole are never blindly
   excluded). `symlink_metadata()` is inspected before opening, regular
   files (including `.git` and `commondir` pointers, `HEAD`, and
   `packed-refs`, never reopened after their checked read) open with
   `O_NONBLOCK | O_NOFOLLOW` followed by `file.metadata()?.file_type().is_file()`
   verification to close any FIFO-swap TOCTOU window, symlinks are hashed
   by target, and FIFOs, sockets, and devices record a typed metadata tag
   without blocking `File::open`. Concurrent panels that mix read-only
   and writable members in one shared checkout are refused fail-closed
   (`Unboxable::ContainerMixedPanel`) because outer-container snapshot
   verification cannot separate concurrent mutations from a read-only vs
   writable sibling. Any mutation or unreadable snapshot settles the
   effect as `EffectIndeterminate` with typed `GATE-CHANGED-TREE`
   evidence (`ParkReason::GateChangedTree`), never auto-retried
   `EffectFailed`.

   **Enforcement binding:** `crates/brokkr-hands/src/hands/snapshot.rs`,
   `crates/brokkr-runtime/src/container.rs`,
   `crates/brokkr-runtime/src/boundary.rs`,
   `crates/brokkr-runtime/src/engine/heads.rs`,
   `crates/brokkr-runtime/src/engine/dispatch.rs`,
   `crates/brokkr-runtime/src/engine/sequence.rs`.

5. **Pinned realm-root container profile, single `ServeOptions` derivation,
   and container-scoped Git `safe.directory`.** Optional host
   (`$XDG_CONFIG_HOME/brokkr/container.json` or `~/.config/brokkr/container.json`)
   and realm (`<workspace>/.brokkr/container.json`) profiles are loaded
   from the realm root `request.workspace` (never the mutable worktree)
   and ONLY when `boundary == container`, so malformed `container.json`
   never affects `namespace`, `harness`, or `open` runs. The resolved
   profile digest is pinned in `manifest.files["@container/profile"]` so
   resume refuses tampering. All boxed, brokered, `dsh`, and final-check
   surfaces derive `ServeOptions` through one shared helper
   (`ServeOptions::for_container`). `workspace_scratch: true` keeps
   prompt, work, session, and result scratch inside `.brokkr/work/` with a
   mandatory `*` `.gitignore` rule. Git `-c safe.directory=<exact_worktree>`
   (never `*`) is applied strictly under `container` mode and never
   bypasses ownership checks in `namespace` mode.

   **Enforcement binding:** `crates/brokkr-protocol/src/hands_data/container.rs`,
   `crates/brokkr-hands/src/hands/git.rs`,
   `crates/brokkr-drivers/src/adapters/mcp.rs`,
   `crates/brokkr-runtime/src/launch.rs`,
   `crates/brokkr-runtime/src/engine/boxed.rs`,
   `crates/brokkr-runtime/src/engine/isolation.rs`.

## Consequences

- Operators running Brokkr inside unprivileged CI, Kubernetes, or
  devcontainer environments can declare `"boundary": "container"` in
  `realms.json` without `CAP_SYS_ADMIN`, `CLONE_NEWUSER`, `bwrap`, or
  Docker-in-Docker.
- `driver.confine` remains refused (decision 0046 ruling 5); container
  configuration lives in the realm and `container.json`, never in bundles.
- No contract schema version is minted: the container profile digest rides
  the reserved `@container/profile` key inside `run-manifest.v14`'s
  existing `files` map.
- Full-tree hashing intentionally hashes gitignored files so read-only
  seats cannot smuggle untracked mutations behind `.gitignore` or
  `.git/info/exclude`; consequently, build-writing `class: gate` seats
  (e.g. Rust `verify` scripts running `cargo test`) under
  `boundary: container` should direct build output (such as
  `CARGO_TARGET_DIR`) to scratch or outside the worktree so lawful build
  artifacts do not mutate the hashed workspace tree.
- `seatbelt` remains unbuilt and refused at start pending slice (ii).
