# `boundary: container` live trial, 2026-12-10

What a scaffolded run did when Brokkr ran inside an unprivileged container,
four days after `boundary: container` shipped (#1570, #1604). The findings
are recorded on #1570; this note keeps the setup and the decisive output
with the tree that fixes them.

## Setup

- `brokkr` 0.18.0 release binary (checked against `SHA256SUMS`),
  `claude` 2.1.341, `codex-cli` 0.174.0.
- `debian:12` with `ca-certificates` and `git`, run as `--user 1000:1000`
  under Docker 29.9's default seccomp and AppArmor profiles: `CapEff`
  zero, `Seccomp: 2`, `/.dockerenv` present.
- The checkout at `/workspace` was created by root (mode `a+rwX`), so git
  reports dubious ownership to uid 1000.
- An `--internal` Docker network: direct egress is blocked and the only way
  out is a squid proxy named by `HTTPS_PROXY` and its siblings, so the
  `network_isolated: true` attestation was true.
- `.brokkr/realms.json` at `forge.realms/v4` with `"boundary": "container"`;
  `.brokkr/container.json` forwarding the six proxy variables and
  `CLAUDE_CONFIG_DIR` and `CODEX_HOME`, with `workspace_scratch: true` and
  `network_isolated: true`.
- The starter bundle of `brokkr init --cli claude,codex`, its verify
  commands filled in for a two-script shell project. Feature: add a `-l`
  option to `wordcount.sh`, with a test.

## What happened

| Step | Result |
|---|---|
| `brokkr init` | refused: dubious ownership (A) |
| intake and implement on Claude, through the proxy | worked; the implementer's own `git` needed `-c safe.directory=/workspace` (A) |
| verify, the first gate of a fresh workspace | parked `GATE-CHANGED-TREE` (B); passed on retry |
| review on Codex | could not read the repository (D) |
| review on Claude | clean |
| ship | parked `GATE-CHANGED-TREE` on every run (C) |

### A. Git ownership outside the hands calls

`brokkr init` wrote its scaffold and then refused at compile:

```
error: scaffolded bundle failed to compile: bundle: /workspace/.brokkr/bundle.json: the layer's declaring document, asking git which trees the bundle at /workspace/.brokkr ignores failed (git rev-parse answered exit status: 128: fatal: detected dubious ownership in repository at '/workspace'
```

The Claude implementer, an unboxed seat, ran its own `git` and needed
`-c safe.directory=/workspace` on each call, which it said in its notes.
The scoped `safe.directory` reached the hands and exec calls only.

### B. The secrets store is made inside the first gate's snapshot window

```
GATE-CHANGED-TREE {"omitted":0,"paths":[".brokkr/state/secrets.env"]}
```

The verify script passed. The engine made the empty store (0 bytes, mode
0600) at the same instant as the gate's artifact directory and before its
result was written; nothing in the script touches it. A retry passed
because the file then existed.

### C. The scaffolded ship gate writes under the hashed tree

```
GATE-CHANGED-TREE {"omitted":0,"paths":[".brokkr/state/ledger",".brokkr/state/ledger/<run>.md"]}
```

The ship script exists to write that ledger with `brokkr stats ledger`.

### D. A Codex seat cannot run its shell

Codex alone in the same container, `codex exec --sandbox read-only`, on
every command, reads included:

```
bwrap: No permissions to create a new namespace, likely because the kernel does not allow non-privileged user namespaces.
```

Under Brokkr the Codex reviewer ran with `sandbox_policy: read-only` and
`approval_policy: on-request`. Its shell failed the same way, its request
to run outside the sandbox was rejected (`exec_command failed:
CreateProcess { message: "Rejected(\"approval request failed\")" }`), and
it wrote no result: "The sandbox failed before Git could read the
repository".

## What held

The proxy and harness-home allowlist reached both harnesses (every model
call went through the proxy), results and scratch stayed under
`.brokkr/work/`, and the full-tree hash caught each write it was shown.
