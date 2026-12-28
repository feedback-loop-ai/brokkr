# 0040 — Decide on a Copy, Act on Behalf: What a Process Sandbox Can and Cannot Guarantee for Self-Evolving Agents

Source: https://arxiv.org/abs/2612.20339
Authors: Yusheng Zheng (University of California, Santa Cruz), Wenhui Zhang (Roblox), Cong Wang (Multikernel Technologies)
Read: 2026-12-28
Status: proposed
Intake: research sweep, run weekly-research-sweep-registry-d-accc4414, 2026-12-28

## Summary

Submitted 2026-12-13 (cs.OS, cs.AI, cs.CR). The setting is a
self-evolving agent: it writes and runs code over private data, saves
successful scripts as skills, and calls hosted services with a secret
key; one poisoned input can turn that workflow against its owner —
generated code may upload private data under an attacker's key, persist
a malicious skill, or race the sandbox charged with containing it.
Containment must hold even when the model is steered. SBX, part of the
open-source Sandlock project (Multikernel Technologies, Apache-2.0,
roughly 75,000 lines of Rust, version 0.9.1), is an unprivileged Linux
process sandbox combining Landlock, seccomp with staged writes, and
proxy-side credential injection. Its central problem is a TOCTOU race in
seccomp user notification: after a supervisor checks pointer arguments
and permits a syscall to continue, the kernel may reread
attacker-modified memory. SBX follows a mediation discipline — decide on
a supervisor-owned copy, execute network calls and file opens on the
worker's behalf (proxy connect; pidfd_getfd with
SECCOMP_IOCTL_NOTIF_ADDFD), and continue in place only where Landlock or
a sandbox-wide ptrace freeze protects the kernel's reread; exec is
frozen. The sandbox starts inside its own process group with
NO_NEW_PRIVS, installs a Landlock ruleset and a seccomp filter whose
block list includes ptrace, process_vm_writev, bpf, mount, the namespace
calls and io_uring — which would bypass per-call filtering altogether —
relaxable only by named groups, with io_uring in none. Staged writes put
worker output in a scratch overlay the controller alone commits or
aborts; credentials are injected proxy-side so the worker never sees
them. An authority model states the guarantees: privilege is
monotonically non-increasing within an envelope (Proposition 1, bounded
authority); a revocation gap names runtime withdrawal as unenforceable
without killing the worker, so runtime policy must be append-only within
the envelope; and faithful naming — a privilege that does not behave as
its name suggests — voids the model. Channels carry Rule-of-Two labels
(U untrusted content, S secret, X execution) and a flow combining two or
more is denied or downgraded. Measured against a check-then-continue
baseline that allowed 25,108 of 100,000 racing connections to reach
forbidden destinations and 2,237 of 9,000 racing execs to execute
forbidden arguments, SBX blocked every tested thread-based attack, and
starts in a median 1.62 ms against 191 ms for a Docker container. The
paper's position: process confinement is a floor, not a ceiling — an
agent that persists state or mints capabilities needs agent-level state
and effect control above it, with closed-loop properties (traceable,
constrainable, reversible, verifiable) as the test.

Read at the depth of the arXiv HTML full text; the fetch truncated in
the mediation-discipline section, and the evaluation numbers are read
from the abstract.

## Findings

| # | Finding | Classification | Citation |
|---|---|---|---|
| 1 | Decide on a copy the decider owns and act on the worker's behalf; never continue on memory the worker can rewrite after the check | alternative | decision 0043, decision 0003: Brokkr mediates at the tool-call level, not the syscall level — the hands server decides on typed requests parsed once at the edge and performs the tool itself, so no notification path rereads worker memory after a verdict |
| 2 | Stage worker writes in a scratch area only the controller commits or aborts | implemented | decision 0138, decision 0139, decision 0153: work lands in a git worktree (slices 1 and 2 built), verify reads the candidate from a content-addressed snapshot, and promotion moves the private repository alone — a seat's writes reach no shared surface uncommitted |
| 3 | Inject credentials at the egress point so the worker process never sees a secret | alternative | decision 0012, decision 0066: the broker serves a secret bound to the effect that named it and masks it in evidence, and the broker is the harness's child — while the egress-proxy leg that would inject at the network edge is proposed decision 0146, partial (#1609) |
| 4 | Label channels by trust — untrusted content, secret, execution — and deny or downgrade any flow that combines two or more | alternative | decision 0065, decision 0072: capabilities are realm grants on classes and scopes (reads, writes, egress) with nothing on unless listed, and full-access eligibility inside a seat box is derived from measured facts — classes govern access, but no per-flow label combination is checked, and the full-access tier is ruled unbuilt (#644) |
| 5 | Hold privilege monotonically non-increasing within an envelope, refuse a widening at admission, and treat post-grant revocation as unenforceable without killing the worker | implemented | decision 0065, decision 0004: a grant the realm or the trust tier does not carry is compile-refused before any seat runs, conditions fail closed, and a boxed launch is refused where the fence that holds it is missing (decision 0142) |
| 6 | Block the syscalls that bypass per-call mediation entirely — io_uring, ptrace, process_vm_writev, bpf, mount, the namespace calls — in every sandbox profile | not-planned | |
| 7 | An agent that persists its own skills or mints its own capabilities needs effect-level control above confinement; containment alone is a floor | declined | decision 0058, decision 0021: the premise is refused by design — no Brokkr seat persists a skill of its own, a harness or agent arrives as data the operator curates, and a model or harness is promoted only on the operator's ruling, so self-evolution is not a surface the product carries |

## Candidates

Finding 6 is an audit the operator can commission directly. The paper's
baseline number — 25,108 of 100,000 racing connections through a
check-then-continue filter — is what a mediation gap costs, and its
block list (io_uring above all, which bypasses seccomp filtering
altogether) is concrete. Brokkr boxes seats three ways: the hands
server's bubblewrap under an empty root (decision 0043), the seatbox
that boxes the harness's own hands (decision 0073), and the container
boundary (decision 0142). Whether a seated process can reach io_uring,
ptrace, bpf, mount or a namespace call from inside each of those is a
decidable question with a probe-shaped answer, in the manner of the
onboarding wire probes (decision 0075) and the seatbelt probe's
fail-closed pattern. A finding either way is worth a row in the
registry's next reconciliation.

Finding 5's faithful-naming condition deserves a second look on this
side: it says an authority model breaks when a privilege named
read-only can write, or a sandbox named per-process covers nothing.
Brokkr's boundary words are frozen by contract (decision 0046's
vocabulary) and its probe refuses a fail-open seatbelt rather than
running unboxed — the same discipline — but the Rule-of-Two flow check
(label combinations across one channel) has no Brokkr analog where a
realm's egress grant meets a seat that also reads untrusted text;
decision 0065's compile admission checks each grant alone.
