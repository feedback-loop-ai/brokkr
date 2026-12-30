<p align="center"><img src="assets/logo.svg" width="112" alt="Brokkr — sealed anvil mark, terminal rail node pulsing"></p>
<h1 align="center">Brokkr</h1>
<h3 align="center">Delivery-as-code for coding agents, compiled.</h3>
<p align="center">
  <a href="https://github.com/feedback-loop-ai/brokkr/actions/workflows/ci.yml"><img src="https://github.com/feedback-loop-ai/brokkr/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status on main"></a>
  <a href="https://github.com/feedback-loop-ai/brokkr/releases/latest"><img src="https://img.shields.io/github/v/release/feedback-loop-ai/brokkr?label=release&color=7c5cff" alt="Latest release"></a>
  <a href="scripts/coverage-exact.sh"><img src="https://img.shields.io/badge/coverage-100%25-2ea043" alt="Test coverage: 100%"></a>
  <a href="https://github.com/feedback-loop-ai/brokkr/releases/latest"><img src="https://img.shields.io/badge/runs%20on-Linux%20%C2%B7%20macOS-64748b" alt="Runs on Linux and macOS"></a>
  <a href="#license"><img src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-64748b" alt="License: MIT or Apache-2.0"></a>
</p>
<p align="center"><a href="#install">Install</a> · <a href="#quickstart">Quickstart</a> · <a href="docs/guides/README.md">Guides</a> · <a href="docs/status.md">What works today</a> · <a href="docs/releases/v0.22.1.md">New in v0.22.1</a></p>

Stop letting AI agents grade their own homework. Brokkr compiles your software delivery lifecycle, from accepted spec to production, into a checked state machine where agents and deterministic tools each own a step, and nothing verifies its own work.

- **Checked before a token is spent.** The compiler validates every step, pins the workflow, and checks that every outcome leads to a ruling or a safe stop, before any agent runs.
- **Your lifecycle outlives your model.** The [provider behind a step](docs/guides/provider-adapters.md) is one line: swap Claude, Codex, Antigravity, Qoder, dsh or a local model, or chain one behind another as a fallback. The compiler refuses a provider a step is not allowed to trust.
- **Queue it and walk away.** A run [starts automatically](docs/guides/dispatching.md) when your machine has the free RAM and cores it needs. Brokkr learns what each workflow needs from its own past runs.
- **Every run accounted for.** [Tokens, time and rework](docs/guides/read-surfaces.md) per step, per model and per run, and cost where the provider reports it, read back from a [journal you can replay and audit](docs/guides/journal-and-verification.md).
- **Up in minutes.** One binary, about a 15 MB download, no server. [`brokkr init`](docs/guides/quickstart.md) scaffolds a minimal workflow and proves it compiles. CI holds Brokkr's own install and first-run overhead to [one and five minutes](scripts/bootstrap-bench.sh).

## Install

```sh
brew install feedback-loop-ai/tap/brokkr
```

Homebrew covers macOS and Linux. Or use the package manager you already have:

| Channel | Command |
|---|---|
| apt | `sudo apt-get install brokkr` |
| dnf | `sudo dnf install brokkr` |
| Nix | `nix profile install github:feedback-loop-ai/brokkr` |
| Cargo | `cargo binstall brokkr-cli` |

<details>
<summary>No package manager? Download the release, check it, unpack it</summary>

```sh
curl -LO https://github.com/feedback-loop-ai/brokkr/releases/latest/download/brokkr-linux-x86_64.tar.gz \
  && curl -LO https://github.com/feedback-loop-ai/brokkr/releases/latest/download/SHA256SUMS \
  && sha256sum --ignore-missing -c SHA256SUMS \
  && tar xzf brokkr-linux-x86_64.tar.gz
```

The [latest release](https://github.com/feedback-loop-ai/brokkr/releases/latest) has an archive for each platform. Put `brokkr` on your `PATH`; the [quickstart](docs/guides/quickstart.md#step-1--install) also shows how to check the build's signed provenance.
</details>

<sub>Every channel serves the same attested release binary: Linux x86_64 and aarch64 (glibc 2.28 or newer), macOS Apple silicon and Intel. apt and dnf need a [one-time repository setup](packaging/README.md#using-the-channels). Homebrew, apt, dnf and Nix are live from v0.9.0, crates.io from v0.9.1. WSL2 is Linux, and every Linux channel serves it.</sub>

## Quickstart

You need `git`, `bash`, a repository you are willing to let an agent edit, and `claude` or `codex` on your `PATH` (`dsh` can join either, but cannot review alone). Linux also needs bubblewrap 0.11 or newer; macOS needs nothing more.

```sh
brokkr doctor                        # checks tools, drivers and models; runs no agent
cd your-repo && brokkr init .        # scaffolds one .brokkr/ folder for your stack
git add .brokkr/ && git commit -m "starter bundle"   # ship needs a clean tree
brokkr stats graph                   # draws the workflow you just compiled
brokkr run --feature "add one visible improvement"
brokkr runs inspect --run latest     # the proof, read back from the journal
```

`runs inspect` shows each step's model, turns and tokens, the rule behind every move, and the path the run took. The run's [exit code](docs/reference/cli.md#exit-codes) says whether it completed, parked for you or stopped. The [full quickstart](docs/guides/quickstart.md) covers `init` per stack, parks, the read surfaces and the evidence commands.

<details>
<summary>Requirements in full</summary>

- **Every host:** `git`, `bash`, a git repository you are willing to let an agent edit, and `claude` or `codex` on `PATH`. `init` scaffolds for the first of `claude`, `codex` or `dsh` it finds, or for the one `--cli` names; `--cli` may name several, the first hired from and the rest given their adapters. `dsh` alone is not enough: it cannot hold the review gate, because its adapter is untrusted and names no judges, so a dsh scaffold keeps the reviewer on `claude`.
- **Linux:** bubblewrap (`bwrap`) 0.11 or newer on `PATH`, with unprivileged user namespaces allowed, on Linux 5.11 or newer, whose `close_range` with `CLOSE_RANGE_CLOEXEC` the box needs; an older kernel fails every boxed launch with `hands could not spawn bwrap: Invalid argument (os error 22)` (or `Function not implemented (os error 38)` before 5.9). The scaffold's verify and ship gates run boxed under the default `namespace` boundary. A codex scaffold's model seats run their commands in that box too.
- **macOS:** nothing more. `init` declares the `harness` boundary, because `namespace` is Linux-only, so verify and ship run their pinned scripts unboxed.
</details>

<details>
<summary>Trying it inside a clone of this repository?</summary>

Skip `init`: `brokkr run --recipe brokkr-fast --repo . --feature "…"` resolves the library's own Rust recipe under `./recipes`. `fast` and `node` are Brokkr's two portable recipes, which also install onto the shelf of any folder `brokkr init` made; the rest are Brokkr-only.
</details>

## A month of real runs

<p align="center"><img src="assets/delivery-graph.svg" width="664" alt="Terminal print of brokkr stats graph over 30 days. 108 runs entered implement, 105 verify, 92 review, 13 ship and 12 done. Verify sent work back to implement 18 times and review 38 times. Review stopped 57 runs and implement 4."></p>

That is Brokkr's own drawing of the workflow that ships Brokkr itself, with a month of its real traffic: 108 runs from 3 November to 3 December 2026, read back from the journal. One agent writes, the test suite verifies, three other models review, and a script ships. The tests sent work back 18 times and the reviewers 38 times. The reviewers refused 57 runs outright, and 12 shipped. A refused run comes back as a new run, so these count rounds, not stories. All 2.8 billion tokens are accounted for.

<details>
<summary>The same month in numbers: the tables <code>brokkr stats graph --range 30d</code> prints under the drawing</summary>

```text
STATE      ENTERED  MEDIAN     P90          COST                              TOKENS  CACHE
implement      108     23m     51m  not reported  Σ 1579.27M tok ↑ 1566.25M ↓ 13.02M  96.4%
verify         105  1h 13m  1h 16m  not reported                                   —      —
review          92     24m     34m  not reported  Σ 1226.05M tok ↑ 1215.96M ↓ 10.09M  93.8%
stop            61      0m      0m  not reported                                   —      —
ship            13      0m      0m  not reported                                   —      —
done            12      0m      0m  not reported                                   —      —

RULE                             COUNT  FROM       TO         KIND
IMPL-OK                            153  implement  verify     forward
VERIFY-PASS                        121  verify     review     forward
VERIFY-FAIL                         18  verify     implement  back
REVIEW-SECURITY-HOLD                57  review     stop       terminal
REVIEW-REFORGE                      38  review     implement  back
REVIEW-REFORGE-EXHAUSTED-MEDIUM     10  review     park       self
REVIEW-RESIDUAL-OK                  10  review     ship       forward
SHIP-READY                          12  ship       ship       self
SHIP-COMPLETE                       12  ship       done       terminal
IMPL-BLOCKED                         4  implement  stop       terminal
IMPL-OK-DOCS-RETURN                  3  implement  review     forward
REVIEW-REFORGE-EXHAUSTED-DEBT        1  review     ship       forward
REVIEW-CLEAN                         2  review     ship       forward
ends   12 done · 61 stop by a rule · 15 stopped by you · 20 open
ledger 12 of 69 shipped (17%) · 19 excluded: 4 blocked, 3 delivered-elsewhere, 12 withdrawn · 0 unclassified
```
</details>

## Read next

| Use it | Trust it | Understand it |
|---|---|---|
| **[Guides](docs/guides/README.md)**<br>First run, recipes, agents, adapters, secrets and journals. | **[What works today](docs/status.md)**<br>Per harness, with every known limit linked to its issue. | **[Architecture](ARCHITECTURE.md)**<br>The crates, the journal and the verification layers. |
| **[CLI reference](docs/reference/cli.md)**<br>Every verb, every flag, every exit code. | **[Security model](docs/security-model.md)**<br>What the box contains, how secrets flow, how agent output is treated. | **[Decision record](docs/decisions/README.md)**<br>Every semantic rule, its status and what enforces it. |
| **[Release notes](docs/releases/v0.22.1.md)**<br>v0.22.1 (patch on [v0.22.0 “Huginn”](docs/releases/v0.22.0.md)): macOS release test and shard timeout fixes atop universal boxed session rejoin across all 10 LLM harnesses, shared remote store readers, live journal subscriptions, detached Ed25519 receipts, workspace egress proxy, microVM turn contract, Commission recipe and modular architecture. | **[Evidence shelf](docs/evidence/README.md)**<br>Redacted journal exports that let the claims be inspected. | **[Essays](docs/essays/README.md)**, **[research](docs/research/README.md)** and **[lore](docs/lore/README.md)**<br>The argument, the sources and the story. |

Want to change Brokkr itself? [Contributing](CONTRIBUTING.md) is the path from a fork to a pull request backed by a completed Brokkr run.

## License

Licensed under [Apache-2.0](LICENSE-APACHE) OR [MIT](LICENSE-MIT), at your option.
