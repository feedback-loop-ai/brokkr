<p align="center"><img src="assets/logo.svg" width="132" alt="Brokkr — sealed anvil mark, terminal rail node pulsing"></p>

# Brokkr

**Delivery-as-code for coding agents, compiled.**

Stop letting AI agents grade their own homework. Brokkr compiles your software delivery lifecycle, from accepted spec to production, into a checked state machine where agents and deterministic tools each own a step, and nothing verifies its own work.

- **Checked before a token is spent.** The compiler validates every step, pins the workflow, and checks that every outcome leads to a ruling or a safe stop, before any agent runs.
- **Your lifecycle outlives your model.** The [provider behind a step](docs/guides/provider-adapters.md) is one line: swap Claude, Codex, Antigravity, Qoder, dsh or a local model, or chain one behind another as a fallback. The compiler refuses a provider a step is not allowed to trust.
- **Queue it and walk away.** A run [starts automatically](docs/guides/dispatching.md) when your machine has the free RAM and cores it needs. Brokkr learns what each workflow needs from its own past runs.
- **Every run accounted for.** [Tokens, time and rework](docs/guides/read-surfaces.md) per step, per model and per run, and cost where the provider reports it, read back from a [journal you can replay and audit](docs/guides/journal-and-verification.md).
- **Up in minutes.** One binary, about a 15 MB download, no server. [`brokkr init`](docs/guides/quickstart.md) scaffolds a minimal workflow and proves it compiles. CI holds Brokkr's own install and first-run overhead to [one and five minutes](scripts/bootstrap-bench.sh).

[![ci](https://github.com/feedback-loop-ai/brokkr/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/feedback-loop-ai/brokkr/actions/workflows/ci.yml)
[![release](https://img.shields.io/github/v/release/feedback-loop-ai/brokkr?label=release&color=blue)](https://github.com/feedback-loop-ai/brokkr/releases/latest)
[![license: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)](#license)
[![clippy · -D warnings](https://img.shields.io/badge/clippy%20%C2%B7%20--D%20warnings-orange)](.github/workflows/ci.yml)
[![coverage · literal 100%](https://img.shields.io/badge/coverage%20%C2%B7%20literal%20100%25-brightgreen)](scripts/coverage-exact.sh)
[![deps · permissive-only](https://img.shields.io/badge/deps%20%C2%B7%20permissive--only-brightgreen)](deny.toml)
[![platforms](https://img.shields.io/badge/linux%20x86__64%2Faarch64%20%C2%B7%20macos%20x86__64%2Farm64-blue)](https://github.com/feedback-loop-ai/brokkr/releases/latest)
[![rust](https://img.shields.io/badge/rust-1.89%2B-orange)](Cargo.toml)

The [v0.17.0 “Mjölnir” release](docs/releases/v0.17.0.md) puts the
journal's storage behind three ports, adds `--store` backend selection
for reads, `queue add|list|cooldowns` (`sqlite:`, `fs:`, `postgres://`)
and `journal reindex` (`fs:`, `postgres://`), adds `journal migrate`
(`--from`/`--to`) to copy into `fs:` or PostgreSQL (while `run`,
`resume`, `queue dispatch` and `queue sweep` still open `forge.db`,
[#1455](https://github.com/feedback-loop-ai/brokkr/issues/1455)),
lowers the published Linux binaries' glibc floor to 2.28
([#1530](https://github.com/feedback-loop-ai/brokkr/issues/1530)),
splits `brokkr-protocol` into wire, hands and drivers crates (with per-harness modules in `brokkr-drivers`), holds
provider waits as waiting and lets operator `retry` lift them (queue
storage v8), binds judge and ship to what verification passed, adds a
host secrets store with dsh boxed-hands route-credential delivery
([#1461](https://github.com/feedback-loop-ai/brokkr/issues/1461)), adds
`brokkr stats graph`, and rejoins Antigravity CLI 1.5.20 work seats both
unboxed and boxed.
[v0.16.1](docs/releases/v0.16.1.md) added `brokkr orders` and
per-provider tool dialects under `forge.realms/v9`.

## Install

Pick one channel. Each row is the channel's published command; the availability labels and the checksum-first release path are explained in the [quickstart](docs/guides/quickstart.md#step-1--install).

| Channel | One command | Availability |
|---|---|---|
| Release tarball (Linux x86_64) | `curl -LO https://github.com/feedback-loop-ai/brokkr/releases/latest/download/brokkr-linux-x86_64.tar.gz && curl -LO https://github.com/feedback-loop-ai/brokkr/releases/latest/download/SHA256SUMS && sha256sum --ignore-missing -c SHA256SUMS && tar xzf brokkr-linux-x86_64.tar.gz` | working today |
| cargo-binstall | `cargo binstall brokkr-cli` | live — the workspace's crates are on crates.io from v0.9.1, published by the release workflow at each tag (seven until v0.16.1; `brokkr-store-pg`, `brokkr-hands` and `brokkr-drivers` make ten from v0.17.0) |
| Nix | `nix profile install github:feedback-loop-ai/brokkr` | live from v0.9.0 — the release renders the flake digests and opens their pull request; nix reads the default branch |
| apt (repository configured) | `sudo apt-get install brokkr` | live from v0.9.0 — a signed repository on GitHub Pages; the one-time keyring and source lines are in [packaging/README.md](packaging/README.md) |
| dnf (repository configured) | `sudo dnf install brokkr` | live from v0.9.0 — same site, same signature; the repo file is in [packaging/README.md](packaging/README.md) |
| Homebrew | `brew install feedback-loop-ai/tap/brokkr` | live from v0.9.0 — the tap is bumped by the release and merged by the operator |

On Windows, use WSL2: it is Linux, and every Linux row above serves it (decision [0063](docs/decisions/0063-windows-is-not-a-host.md)).

## 60-second bootstrap

Sixty seconds from a fresh machine to a lit run, then five minutes to a completed run. Both budgets are measured in CI on Ubuntu and macOS by [`scripts/bootstrap-bench.sh`](scripts/bootstrap-bench.sh), which prints what it mocks. You need:

- **Every host:** `git`, `bash`, a git repository you are willing to let an agent edit, and `claude` or `codex` on `PATH`. `init` scaffolds for the first of `claude`, `codex` or `dsh` it finds, or for the one `--cli` names; `--cli` may name several, the first hired from and the rest given their adapters. `dsh` alone is not enough: it cannot hold the review gate, because its adapter is untrusted and names no judges, so a dsh scaffold keeps the reviewer on `claude`.
- **Linux:** bubblewrap (`bwrap`) 0.11 or newer on `PATH`, with unprivileged user namespaces allowed, on Linux 5.11 or newer, whose `close_range` with `CLOSE_RANGE_CLOEXEC` the box needs; an older kernel fails every boxed launch with `hands could not spawn bwrap: Invalid argument (os error 22)` (or `Function not implemented (os error 38)` before 5.9). The scaffold's verify and ship gates run boxed under the default `namespace` boundary. A codex scaffold's model seats run their commands in that box too.
- **macOS:** nothing more. `init` declares the `harness` boundary, because `namespace` is Linux-only, so verify and ship run their pinned scripts unboxed.

```mermaid
flowchart LR
  subgraph a["≤ 60 s — measured"]
    direction LR
    install["1 · install<br/>the verified tarball above"] --> doctor["2 · brokkr doctor<br/>tools · drivers · models"]
  end
  subgraph b["≤ 5 min to the first effect — measured"]
    direction LR
    init["3 · brokkr init .<br/>a recipe for your stack"] --> run["4 · brokkr run<br/>implement → verify → review → ship"]
  end
  doctor --> init
  run --> inspect["5 · brokkr runs inspect<br/>the proof, from the journal"]
```

```console
brokkr doctor                       # ok / warn / MISSING per tool and driver; executes no agent
cd your-repo && brokkr init .       # writes one .brokkr/ folder: bundle.json, policy.json, realms.json, agents/, adapters/, scripts/, .gitignore (and dialects/ for a spec repo) — open it
git add .brokkr/ && git commit -m "starter bundle"   # ship closes out on a clean tree; .brokkr/state/ stays ignored
brokkr run --feature "add one visible improvement" && brokkr runs inspect --run latest
```

From a clone of this repository skip `init`: `brokkr run --recipe brokkr-fast --repo . --feature "…"` resolves the library's own Rust recipe under `./recipes`. `fast` and `node` are Brokkr's two portable recipes, which also install onto the shelf of any folder `brokkr init` made; the rest are Brokkr-only ([decision 0087](docs/decisions/0087-the-base-offices-are-the-ones-init-writes.md) ruling 5). Its [exit code](docs/reference/cli.md#exit-codes) says whether the run completed, parked for you or stopped; every verb and flag is in the [CLI reference](docs/reference/cli.md).

The inspection is derived from the journal; it shows the reviewer's verdict, the exact rule that accepted it and the phase graph. The sample is abridged: a real trail lists every event, and each finished seat carries its duration.

```text
run  add-one-visible-improvement-8bf6d692
     status completed · ending shipped · phase done · seq 31
ruling  SHIP-COMPLETE  ship → done · shipped

seats
  participant status    attempts turns cost activity
  implement   succeeded 1        —     —    complete
  verify      succeeded 1        —     —    pass
  review      succeeded 1        —     —    clean
  ship        succeeded 1        —     —    shipped

trail
  22 transition/decided REVIEW-CLEAN-NO-FIXES review → ship · clean
  29 transition/decided SHIP-COMPLETE ship → done · shipped
  31 run/completed      completed

graph
  implement ×1 → verify ×1 → review ×1 → ship ×1 → done ×1  ←current
```

The [full quickstart](docs/guides/quickstart.md) covers `init` per stack, parks, the read surfaces and the evidence commands.

## Read next

- [Guides](docs/guides/README.md) — the task map: first run, recipes, agents, adapters, secrets, journals and repository anatomy.
- [What works today](docs/status.md) — per harness: gates, hands, native powers, resume, telemetry, secrets and web search, with every known limitation linked to its issue.
- [Security model](docs/security-model.md) — what the box does and does not contain, how secrets flow, and how seat output is treated.
- [Decision record](docs/decisions/README.md) — the constitution: every semantic rule, its status and its enforcement binding.
- [Research registry](docs/research/README.md) — source-backed findings and comparisons, including GitHub peers for graphs, agents and charters.
- [Essays](docs/essays/README.md) — the paradigm argued against the repository's own history and evidence.
- [Lore](docs/lore/README.md) — why Brokkr works the bellows, and why story is commentary rather than specification.
- [Evidence shelf](docs/evidence/README.md) — redacted journal exports that let the project's claims be inspected.
- [Contributing](CONTRIBUTING.md) — the mandatory sixty-second path from a fork to a pull request backed by a completed Brokkr run.
- [Architecture](ARCHITECTURE.md) — the implemented crates, journal, effect discipline and verification layers.

## Acknowledgments

The standing-overseer concept reached this product by way of the lieutenant in Robert C. Martin's [SwarmForge](https://github.com/unclebob/swarm-forge), as [decision 0019 ruling 7](docs/decisions/0019-brokkr.md#decision) records. The idea is credited here and nothing else is taken: SwarmForge carries no license, which means all rights reserved, so no code, scripts, prompts or prose from it has entered — or may enter — this tree.

**Muninn** is an independent design with an inverted authority model, described in decision 0020 (amended for the crossings a map draws by decision 0059) and built as `brokkr runs muninn`: it reads the journal and the world's crossings, proposes to the operator, and rules nothing.

## License

Licensed under [Apache-2.0](LICENSE-APACHE) OR [MIT](LICENSE-MIT), at your option; [decision 0018](docs/decisions/0018-dual-license.md) records why.
