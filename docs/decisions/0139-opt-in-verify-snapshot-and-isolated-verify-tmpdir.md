# 0139 — Opt-in deterministic verify snapshot and isolated verify TMPDIR hygiene

Status: accepted — operator ruled in chat 2026-12-06
Date: 2026-12-05

Built: built

## Context

Decision [0122](0122-what-is-judged-and-shipped-is-what-verification-passed.md)
holds `review` and `ship` to the immutable Git commit (`verified_candidate`)
verified over a clean worktree, parking any verification ruling over an
uncommitted or untracked file. Recipes whose authoring workflows edit files
without committing previously had to wrap verification in bespoke shell or
Python scripts to stage and commit changes while keeping scratch directories
(`.forge/`, `.brokkr/`, `.tmp/`, `.pytest-tmp/`) out of the commit. In
addition, unboxed verification steps without `hands` inherited the host
`TMPDIR`, allowing transient test files (such as pytest temporary directories
or sparse dummy fixtures) to land inside or leak around the deliverable
worktree.

## Rulings

1. **Opt-in verify-stage `snapshot`.** A `verify` seat may opt into
   `"snapshot": true` or `"snapshot": { "author_name", "author_email",
   "message", "ignore" }` (closed object, `deny_unknown_fields`). Declaring
   `snapshot` on any other phase is refused at bundle compile time. When
   opted into, after the attempt holds its admission lease and before the
   verification body runs, the engine verifies `rev-parse --show-toplevel`
   matches the canonical worktree root and runs every snapshot Git command
   cleared of ambient `GIT_INDEX_FILE` with scoped
   `-c safe.directory=<worktree>` (never a wildcard, and scoped strictly to
   opted-in snapshot runs — including engine `HeadReads` and `TreeReads` for
   gate spans and `ship` drift checks — so non-opted runs keep their ownership
   refusal behavior unchanged) alongside `-c core.hooksPath=/dev/null`,
   `-c core.fsmonitor=false`, `-c core.useBuiltinFSMonitor=false`, and
   `-c core.useReplaceRefs=false` (plus `--no-ext-diff --no-textconv` on diff
   invocations) so no repository hook, fsmonitor script, or replace ref
   executes in the host engine process.

   Before arming the pre-attempt gate observation span in `start_dispatch` (so
   `git diff` / `git status` never execute a `clean` filter on a same-size
   edited tracked file) and again under the attempt's admission lease before
   staging, `snapshot::preflight` queries `git config --show-scope --null --list`
   using raw byte keys — preserving distinct non-UTF-8 subsection names without
   lossy collision or locale-sensitive `--get-regexp` skips — and honors Git's
   last-value-wins precedence (an explicit empty value `""` disables a filter
   and is admitted). Any active non-empty `filter.<name>.clean` or
   `filter.<name>.process` in non-ambient scopes (`local`, `worktree`,
   `command`, etc.) is refused unconditionally with a typed error naming the
   filter key; active ambient `system`/`global` drivers (such as runner-wide
   `git-lfs` in `/etc/gitconfig` or `~/.gitconfig`) are checked against all
   tracked and non-ignored untracked paths (`git ls-files -z --cached --others
   --exclude-standard` piped to `git check-attr --stdin -z filter`) and refused
   whenever bound (with ambient drivers literally named `unspecified`, `unset`,
   or `set` refused unconditionally so they cannot alias `check-attr`
   sentinels). This never executes an untrusted content filter in the host
   engine process and never silently bypasses or corrupts legitimate filters
   such as `git-lfs`. Inside namespace-boxed seats, `.git/config` is mounted
   read-only (`crates/brokkr-hands/src/hands/namespace/workspace.rs`); a
   concurrent host-side config writer stands outside the seat's threat
   boundary. `preflight` likewise checks the worktree's `git_dir` for
   in-progress operation state (`MERGE_HEAD`, `CHERRY_PICK_HEAD`,
   `REVERT_HEAD`, `REBASE_HEAD`, `rebase-merge`, `rebase-apply`) and refuses
   with a typed error instead of flattening multi-parent or sequencer state
   into a single-parent commit.

   It captures `old_head` (or unborn `None`) before copying `.git/index`, then
   performs staging, excluded-path removal (`--literal-pathspecs`, using
   `rm --cached -f --ignore-unmatch` on unborn `HEAD`), and tree creation
   against a private mode-`0700` temporary `GIT_INDEX_FILE` outside the
   worktree (preserving the real index `mtime` for Git racy-git detection,
   recording the initial real index SHA-256 and existence, and removing the
   temp directory on drop). When no non-scratch changes exist, the snapshot
   refuses any pre-existing `.git/index.lock` with a typed lock error and
   re-reads `HEAD` to refuse concurrent `HEAD` movement (`HeadMoved`),
   otherwise acts as an idempotent no-op that never modifies `.git/index` if
   `HEAD` exists and fails closed if `HEAD` is unborn. When deliverable changes
   are staged, it acquires the real `.git/index.lock` (`create_new`, cleaned up
   on drop) before `commit-tree` and `update-ref`, re-checks all six
   in-progress Git state markers under the lock, verifies `.git/index` still
   matches its initial digest while re-reading its *current* Unix permissions
   from the live inode (aborting without advancing `HEAD` or clobbering
   concurrent staged edits if changed, and preserving any concurrent `chmod`
   narrowing rather than reusing stale pre-staging permissions), writes the
   updated index into `.git/index.lock` preserving those live permissions and
   `mtime`, builds the commit object with `git commit-tree` parented on the
   pre-stage `old_head` using the deterministic local author/committer identity
   (default `Brokkr Snapshot <brokkr-snapshot@local>`) and
   `commit.gpgsign=false`, atomically advances `HEAD` via
   `git update-ref HEAD <new> <old_head>` CAS (or `""` on unborn `HEAD`),
   renames `.git/index.lock` into place, and re-arms the gate's HEAD span on
   the resulting clean commit. Worktree status
   checks across `verify`, `review`, and `ship` consistently pass
   `--untracked-files=all` when exclusions are active. When `snapshot` is
   omitted or `false`, nothing runs and decision 0122's clean-tree refusal
   stands unchanged.

   **Enforcement binding:** `crates/brokkr-runtime/src/snapshot.rs`,
   `crates/brokkr-runtime/src/snapshot/config.rs`,
   `crates/brokkr-runtime/src/snapshot/temp_dir.rs`,
   `crates/brokkr-runtime/src/bundle/assemble.rs`,
   `crates/brokkr-runtime/src/engine/dispatch.rs`,
   `crates/brokkr-runtime/src/engine/decide.rs`,
   `crates/brokkr-runtime/src/engine/heads.rs`,
   `crates/brokkr-runtime/src/engine/heads/tree.rs`, and
   `crates/brokkr-runtime/src/engine/worktree.rs`, proved by unit tests in
   `crates/brokkr-runtime/src/snapshot/tests.rs` and
   `crates/brokkr-runtime/src/engine/worktree/tests.rs`, plus end-to-end
   integration tests in `crates/brokkr-runtime/src/engine/snapshot_tests.rs`
   and `crates/brokkr-runtime/tests/snapshot_env.rs`.

2. **Isolated verification `TMPDIR` hygiene.** Every unboxed `verify` step
   launched by the runtime (`spawn_site_isolated`) provisions a single fresh,
   owner-only (`0700`) temporary directory (`VerifyTempDir`) strictly outside
   the deliverable worktree — rejecting any ambient `TMPDIR` at or below the
   worktree, absolutizing relative `TMPDIR` roots against the engine's current
   working directory, preserving non-UTF-8 Unix `TMPDIR` paths losslessly, and
   re-checking `fs::canonicalize` containment immediately after directory
   creation (removing and rejecting any directory whose parent was swapped to
   a symlink inside the worktree) — overlays `TMPDIR`, `TMP`, and `TEMP` via
   `SpawnEnv::InheritOverlay` / `SpawnEnv::ExactlyOs` so unrelated non-UTF-8
   ambient environment variables reach the verify child verbatim, and removes
   the directory automatically on step exit. Namespace-boxed seats keep their
   private ephemeral tmpfs `/tmp` intact, and `brokkr-drivers` stages
   `{prompt_file}` outside `workdir` (`stage_prompt_outside`) — or, when
   `workdir` is omitted, outside any enclosing Git repository root (walking
   upward for `.git`), falling back to non-root `current_dir` without blocking
   non-git `/` and failing closed if `current_dir` cannot be resolved.

   **Enforcement binding:** `VerifyTempDir`, `prepare_verify_spawn`, and
   `spawn_site_isolated` in `crates/brokkr-runtime/src/snapshot/temp_dir.rs`,
   `SpawnEnv` in `crates/brokkr-protocol/src/process.rs`, and
   `stage_prompt_outside` / `stage_prompt_outside_with` /
   `stage_prompt_outside_in` in `crates/brokkr-drivers/src/adapters/prompt_stage.rs`,
   proved by `crates/brokkr-runtime/src/snapshot/tests.rs`,
   `crates/brokkr-runtime/src/engine/snapshot_tests.rs`,
   `crates/brokkr-runtime/tests/snapshot_env.rs`,
   `crates/brokkr-protocol/src/process/tests.rs`, and
   `crates/brokkr-drivers/src/drivers/exec/tests.rs`.

## Consequences

- Existing bundles that do not declare `"snapshot"` keep byte-identical
  manifests and identical dirty-tree refusal behavior.
- Non-committing workflows can opt into deterministic `verify` snapshotting
  declaratively without bespoke wrapper scripts, producing clean `HEAD`
  commits free of `.forge/`, `.brokkr/`, `.tmp/`, and `.pytest-tmp/` scratch
  artifacts without racing or clobbering concurrent `.git/index` edits,
  executing configured Git content filters, or flattening in-progress merge
  or sequencer state.
- Transient files written to `TMPDIR` during verification never pollute the
  verified git tree or exported archives and are cleaned up after each step.
