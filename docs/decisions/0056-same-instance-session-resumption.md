# 0056 — A work site rejoins its own session, whatever its harness, and a launch says which it was

Status: proposed
Date: 2026-09-09

Built: partial (#226)
Amends: 0030
Amended by: 0075

## Context

Decision 0030 ruled that a retry or a re-entry of a seat rejoins its own
thread, with the sandbox class re-imposed because `codex exec resume`
drops it. It was written from a codex measurement and only the codex arm
was ever wired. Measured on the canonical journal on 2026-09-06:

| Harness | cold | resumed |
|---|---|---|
| codex | 47 | 19 |
| claude | reports no launch field at all | — |
| dsh | reports no launch field at all | — |

Both other CLIs advertise a resume interface. `claude --resume
<session-id>` is in the installed 2.1.266 help, beside `-c/--continue`,
`--session-id <uuid>` and `--fork-session`; the dsh launcher's own help
shows `--resume <session>` in a TUI-profile example. The engine's three
`run_driver` call sites pass `session_ref: None`, and
`AdapterKind::Codex => vec!["resume"]` is the only arm that knows the
verb.

What a cold re-spawn costs was measured on run
`decision-0046-enactment-slice-i--165601b4`. Its implement phase ran 340
turns to a peak of 685k input tokens and died mid-session on the
account's model limit (issue #219), leaving 25 files changed, +2138/-546,
uncommitted. The retry spawned a fresh session at turn 1 with ~10k input.
The edits survived; the reasoning did not. The new smith walked into 25
modified files it had no memory of writing, with `tasks.md` still reading
0 of 124 ticked, and had to re-derive from the diff what its predecessor
had done. That is the same discovery paid for twice, and it is a
correctness hazard before it is a cost one: a smith that misreads a
partial edit can undo it.

Two other rulings bound this one. Decision 0042 ruling 2 says the next
judge is **fresh and blind** and reads prior answers from the artifacts,
which is later and more specific than 0030's work-seat example — so
generalising 0030 to every model site does not generalise it to gates.
And decision 0053 shipped the pre-session refusal path, which holds the
launch row until a checkpoint proves work began; a launch fact that
overran that hold would put a refused attempt on decision 0016's
mid-session side.

Alternatives weighed, each rejected on evidence rather than taste:

- **Fix only the adapter switch — advertise `resume` from every arm and
  leave the engine alone.** Rejected: the three `None` call sites are
  panel members and sequence model steps, so the switch would leave every
  composite work site cold. It would also carry the single-seat gate's
  existing offer into councils, extending an inconsistency with 0042
  ruling 2 rather than closing it.
- **Extend the existing single-seat offer to every site, gates
  included.** Rejected by 0042 ruling 2, above. Current code is not
  authority to contradict a later ruling; the single gate's offer is
  removed rather than copied.
- **Keep the flat `<step>:<member>` display tag as the resume key.**
  Rejected: `Site = Option<String>` and `tag_member` flatten ancestry, so
  step `a:b`/member `c` and step `a`/member `b:c` are the same string.
  Two different sites sharing one key is a session handed to the wrong
  model. Ancestry is taken from the compiled body walk instead, and the
  flattened lookup gets a compile-time uniqueness check because
  `select_candidates`, `argv_for` and `bundle.hands` already key on it.
- **Compare the whole provenance array, as `resume_offer` does today.**
  Rejected: a sibling member's chain fallback moves that array and would
  deny an unrelated member's own session. Ownership is a per-site digest.
- **Search behind an incompatible newest owner for an older matching
  one.** Rejected: it resurrects a session the site has since moved past,
  and the search is unbounded in exactly the direction that fails open.
- **Treat an assigned session id as evidence that the session exists.**
  Rejected: the provider might never have created one. 0030 ruling 4's
  reasoning applies unchanged to an id the engine chose.
- **Trust a flag, an exit status of zero, surviving edits or a replayed
  transcript as proof that a rejoin happened.** Rejected: none of them
  distinguishes a rejoin from a fresh session that ran the same prompt.
  Only provider evidence naming the exact offered root does.
- **Enable a shape from its CLI help.** Rejected: 0030's own measurement
  found a thread opened `-s read-only` writing files on a bare resume.
  Equal flag lists do not prove enforcement.
- **Keep a NEW, never-supported shape enabled until something contradicts
  it.** Rejected for the same reason, one version later: a shape main does
  not perform has no shipping behavior to preserve, the original Codex
  measurement was 0.148.0, the earlier applicability was 0.153.4 and the
  2026-09-16 live proof exercised 0.154.0, and version drift disables such
  a shape until it is remeasured. It does not disable
  a rejoin main already performs: the operator's 2026-09-15 ruling,
  “keep decision 0030's rejoin live, do not regress codex,” preserves
  Codex's harness work seat across that historical drift.
- **Add the new facts to `seat-record.v4`.** Rejected by house rule: a
  contract change lands as a new numbered file beside the old one. v5 is
  additive, and its two new conditions are scoped so no valid v4 or
  unstamped 0.10.0 row is newly refused.
- **Put the progress-marker rule in each dialect's task template.**
  Rejected by 0042 ruling 6: the SDD charter already owns implement-time
  task completion, and the templates already own the paths and formats.
  One charter edit, inherited by both dialects.
- **Ship cold-only reporting and call #226 closed.** Rejected: the issue
  is that claude and dsh re-spawn cold. A `launch` field that only ever
  says `cold` reports the defect rather than fixing it.

## Rulings

1. **A work site's continuity is its own; every gate is fresh.** The
   engine offers the latest durably recorded session of *this* run,
   *this* site and *this* adapter instance to each work-class model
   invocation on retry, phase re-entry and operator retry after a park,
   at all four executing topologies: the single seat, each panel member,
   each sequence model step and each member of a sequence panel. A site
   is the run, the outer seat, the selected case, the body kind and the
   full member/step path, taken from the compiled walk and never from a
   display tag split on `:`. A label reused under a different parent is a
   different site.

   Every gate-class invocation starts without an offer — the single gate
   that the shipped code offers one today included — because decision
   0042 ruling 2 requires the next judge to be fresh and blind. A single
   seat or panel uses its selected compiled class, a sequence step its
   own, a panel member its enclosing panel's; an office name and the
   presence of a later gate step decide nothing. Deterministic exec and
   dialect validation steps stay outside the capability entirely: no
   offer, no negotiation, no model launch.

   **Enforcement binding:** `SiteKey` and the per-invocation site context
   in `crates/brokkr-runtime/src/engine.rs`, offered at all four
   topologies; the compile-time uniqueness check in
   `crates/brokkr-runtime/src/bundle.rs`;
   `crates/brokkr-runtime/src/engine/resume_tests.rs` asserts the actual
   wire offers and their absence for every work and gate topology.

   **2026-09-16 — the whole execution-site family moves as one, and the
   uniqueness check is global.** Every fact a site owns — its resume
   assessment, its pinned driver digests, its hands state, its agent
   resolution record and its inline driver evidence — lives in one
   `SiteFacts` value in one canonical table, so a dialect wrapper that
   relocates `verify` to `verify:checks` moves the whole value once and a
   sixth fact follows it rather than being left behind. The compile-time
   uniqueness check is not scoped to one selected body: it compares the
   full executing label across every phase, selector case and default,
   step, panel member and deterministic dialect leaf, including the
   labels the wrapper and the injected validator create, and refuses two
   distinct structural owners under one label. This note is appended and
   the ruling text above is preserved as written; the specification is
   SR1/SR2 of `site-session-resumption` and D10 of the change
   `2026-09-09-226-session-resumption`.

2. **The same run, site, instance and local origin, and the newest owner
   is the only one asked.** An offer requires the same selected
   agent, provider, model, effort and chain index, the same normalized
   driver identity and pinned command template, the same adapter
   declaration digest, engine identity and pinned bundle, the same class,
   boundary and hands declaration, and the local installation's existing
   origin check. The engine takes the *latest* session-bearing invocation
   of that site and then checks its ownership: an incompatible or
   ambiguous newest owner denies the offer, and the query never searches
   behind it for an older matching owner. A failure that recorded no
   session supplies no replacement. Ephemeral result paths, expanded MCP
   filenames and capability tokens are excluded from that identity —
   their declaration is pinned while each invocation reconstructs the
   value — and no resolved credential, provider-home content or private
   argv enters it.

   **Enforcement binding:** `InstanceKey` and the pure eligibility query
   in `engine.rs`, over this run's durable evidence, `Store::started_here`
   and the existing manifest fence; the identity-axis and
   newest-owner tests in `resume_tests.rs`.

3. **A handle is a provider-confirmed root, and intent is not
   existence.** Two identity origins are admitted: an identifier the
   provider generated when the root opened, or a fresh identifier the
   owning engine or adapter assigned through a *measured* provider
   creation interface. Either way, eligibility requires provider evidence
   that the root actually opened under the originating site's instance,
   durably recorded under ruling 7's vocabulary, and for an assigned id
   the confirmed root must match the assigned value exactly. An id in a
   start payload, an argv or a configuration echo is creation intent
   only; a kill before durable confirmation leaves no offer, and the next
   authorized cold creation chooses a fresh value. Assignment is held in
   memory for the invocation: this decision persists no pre-spawn
   creation-intent field. Once a root is latched, a different root is a
   mismatch and not a last-write-wins. A delegated child session never
   replaces the root, a transcript storage directory is not a handle
   without measured equivalence, and an identifier that cannot fit its
   bounded field losslessly is not used rather than truncated.

   **Enforcement binding:** `ConfirmedSession` and the root latch in
   `crates/brokkr-protocol/src/adapters.rs`; the v5 store fence; the
   assignment, mismatch and kill-window tests in
   `crates/brokkr-protocol/src/adapters/tests.rs` and `resume_tests.rs`.

   *Amended 2026-11-21 by decision 0075's addendum of that date:* from
   seat-record v8 the root's `kind` is open, a kind its harness's adapter
   declares and never `none`; nothing else of the root object changes.

4. **The offer is negotiated, correlated and used once.** The handle
   travels on the protocol's existing `resume` message, before the start
   it belongs to, and never in the prompt, the rendered context or a
   policy input. All four model adapters advertise `resume` as *offer
   receipt*; exec advertises none, and a third-party driver that does not
   advertise it is never handed one. Receipt is not a claim that any
   offered session can be resumed. The pending offer carries its effect
   and attempt: a matching start consumes it exactly once, and a
   duplicate offer, a malformed correlation, a wrong effect or attempt, a
   resume before negotiation or a malformed envelope poisons that
   exchange — no provider is launched and the exchange is never repaired
   into a cold execution. Cancellation, shutdown, EOF and a completed
   invocation discard pending state. The current attempt's prompt, result
   destination and scoped hands configuration accompany every rejoin, so
   an old conversation's remembered result path or grant cannot select
   this attempt's output or permissions.

   **Enforcement binding:** `PendingOffer` in `adapters.rs`'s `serve_io`
   and the unchanged `run_attempt_resuming` ordering in
   `crates/brokkr-protocol/src/process.rs`;
   `crates/brokkr-protocol/src/process/tests.rs`, `adapters/tests.rs` and
   `crates/brokkr-cli/tests/driver_conformance.rs`.

5. **A new shape is enabled by measurement of the installed harness; a
   shape main already ships is preserved across historical version drift.**
   Each adapter declares, per
   named execution shape, a status of `unmeasured`, `unsupported` or
   `supported`, an assessed identity that is either a measured version or
   an explicitly unknown one with a bounded reason, the applicable
   classes, boundaries and hands mode, its evidence references and its
   measured limitations. Only a measured identity can support
   enablement, and a `supported` entry names its interface, restriction,
   exact-root and current-accounting evidence — root evidence stating
   whether that root persists, and a wrapper qualified on its own wrapper
   rather than on what it wraps. An absent assessment or an unnamed shape
   loads as `unmeasured` and enables nothing; present malformed data is a
   loader refusal, never a silent downgrade to honest ignorance.

   The selected executable's version is probed once per invocation
   through its measured version interface and compared with the pinned
   assessment and with the originating root's recorded version; a
   missing, changed or unreadable identity disables resume with
   `unverified-harness`. Historical acceptance of an earlier version is
   **preservation**, not a fresh grant: under the operator's 2026-09-15
   ruling, “keep decision 0030's rejoin live, do not regress codex,” the
   Codex work seat main already rejoins stays live in BOTH coordinates it
   ships — the engine-composed `harness` argv and the author-written INLINE
   argv (`recipes/standby`, `recipes/wager-harness`, reported as
   `boundary: not applicable` with `hands: none`) — across the historical
   drift between its 0.148.0 measurement and the earlier 0.153.4
   applicability, now reconciled to the proof-exercised 0.154.0, with
   every observed/origin identity,
   boundary, hands, ownership and accounting check still binding. For the
   inline coordinate the compiler carries the named adapter's assessment
   into the engine exactly as an agent-resolved site's candidate does, so
   the gate judges it rather than reading absence as unmeasured; a custom
   no-hands driver no declaration names still carries none. The
   same history does not enable a new, never-supported shape: a rejoin
   main does not perform today stays disabled until its own
   installed-version measurement qualifies it. The 2026-09-16 live proof
   on codex-cli 0.154.0 closes the restriction, same-root, current-only
   accounting and pre-work rejection axes and reconciles the declaration
   to 0.154.0, and the 2026-09-17 interface record measures the three
   obligations that remained — effort configuration, the resume option
   surface and the stdin `-` prompt positional. Neither closes
   qualification: parser acceptance is not confinement, so an option the
   subcommand merely parses is not thereby safe to carry across a rejoin.
   `--ephemeral` and `--output-schema` are admitted by the allow-list and
   are listed by that record as never previously supported, and nothing
   supplied establishes how either behaves on a resume. Widening or
   withdrawing either entry decides an unresolved semantic and is the
   operator's word.

   DSH's session integration is selected as one exact route: the latest
   official core **0.1.5-rc.1** (`@deepseek-ai/dsh@0.1.5-rc.1` at
   `183f08e9c6dde7e36cd2318eaee70b0da08fb35e`, or the release answer N1
   resolves in its place) together with the repository-owned six-file
   adaptation of community plugin `dsh-plugin-cli-session` **0.2.0** at
   `0f487e74c81ed102c6899440d9f5d65e8e9eabda`, committed under
   `extensions/dsh/plugin-cli-session/` with its sibling
   `extensions/dsh/PROVENANCE.md`, installed and exercised only in
   worktree- or task-owned storage through the documented extension and
   `agents.resume` APIs. Decision 0009's extension boundary admits those six
   language-neutral files: Rust-only describes this repository's production
   crates, not the extension boundary, and Brokkr neither builds, loads nor
   executes them. An isolated live cold+warm qualification (2026-09-12)
   establishes composition, a result envelope, one continued root, nonce
   continuity and per-message usage with the global pin unchanged; the route
   is still **unmeasured** for admission because exact-root and
   independent-root confirmation, restriction precedence, a multi-message
   current-sequence accounting boundary and the declared composite digest are
   unproven, so the declaration stays disabled and sets no `wrapper_digest`
   until the qualification completes. The removed `agent.session.events`
   accessor was a measured incompatibility of the unadapted plugin on
   0.1.5-rc.1, fixed by the adaptation's one-expression substitution of
   `snapshotEvents(firstSeq)`; it is never a global DSH or extension
   limitation. The request-derived `session_id` echo and the post-`firstSeq`
   last-wins usage selection are interface evidence only: they neither
   confirm the root nor attribute a multi-call total. The installed
   0.1.2-rc.1 headless runner remains bounded history — its one-shot entry
   mints a fresh root and cannot forward the launcher's TUI example. This
   session-selection work stays separate from the hands/tools plugin the
   adapter defers, preserves the admitted headless profile, and admits no
   second runner. No different core or plugin revision inherits this
   evidence, and a measured incompatibility of this exact route is reported
   as the exact unmet requirement rather than a narrowed minimum or a
   permitted TUI, SDK or package-patch substitution.

   **2026-09-19 — the resolved core is 0.1.5-rc.2, and three of this
   ruling's four proof gaps are now measured.** The original text above
   stands as written; this note records what the rule it already contains
   selected, and what has since been proved. Answer N1's resolution ran
   once on 2026-09-19 against the live registry: the `latest` dist-tag
   named **0.1.5-rc.2**, so the clause "or the release answer N1 resolves
   in its place" is exercised and the selected core is
   `@deepseek-ai/dsh@0.1.5-rc.2`, registry integrity
   `sha512-8Xc8hCQHcIWRmTCVU/xZdp6/qMsWMeAd2ObChKDEsfhUPJFXx6H0lgeb1DxUMD86HZrrVN+1bCvn1ppjZ/fOxw==`,
   recomputed from the downloaded bytes and matched. 0.1.5-rc.1 and its
   2026-09-12 qualification remain true as dated history and remain the
   floor no `latest` may select beneath; they are no longer the selected
   route. `0.1.6-alpha.2` is named only by the `alpha` tag and is
   therefore recorded unselected, awaiting an operator ruling.

   Of the four facts this ruling names as unproven, three were measured on
   2026-09-19 in an isolated task-owned home, recorded in
   `.forge/tasks/dsh-pair-qualification-015rc2.json`. **Exact-root and
   independent-root confirmation**: the root was located on disk rather
   than taken from the request-derived echo, a resume grew that same log
   and created no sibling root or session, and continuity was proved by
   the cold turn's private nonce returning from the warm one.
   **Restriction precedence**: the plugin's complete command line carries
   no model, effort, sandbox, tool or persistence-root channel, so
   adapter-owned values cannot be overridden at all; where a channel does
   exist the current value wins — a resume under a current model patch
   selected it while still restoring history, removing the patch restored
   the profile's own model, an invalid current model reached the
   provider's own refusal, and a resumed `--workdir` was refused before
   launch without creating a root. **A multi-message current-sequence
   accounting boundary**: one continuous append-only log across six turns
   with tool and attempt events after `firstSeq`, in which every
   invocation's totals describe only its own message and no historical
   output, tool or token appears.

   **The fourth is not proved, and so this ruling's conclusion is
   unchanged.** The declared composite digest remains unproven, because
   task 8.8's function is its only producer and it has not landed. The
   route therefore stays **unmeasured** for admission, the declaration
   stays disabled, no `wrapper_digest` is set, and this decision stays
   **proposed**. Nothing here enables DSH; that remains task 11.3 and the
   operator's word.

   **Enforcement binding:** the typed `resume` assessment and its loader
   in `crates/brokkr-runtime/src/agents.rs`, pinned by the existing
   adapter content digest; the per-invocation version check in
   `adapters.rs`; `crates/brokkr-runtime/src/agents/tests.rs`;
   `adapters/{codex,claude,dsh,lanetally}.json` and their packaged
   copies; `docs/guides/provider-adapters.md`.

6. **The current restrictions are re-imposed, never inherited.** Every
   rejoin carries this invocation's own class, model and effort, its
   generated hands fragment, its result door and its scoped resources,
   composed in the engine with their provenance intact and compared
   against the actually expanded fragment in the adapter. The hands
   fragment is decision 0043's single tool; a rejoin re-imposes it and
   never inherits the previous grant. User
   passthrough that merely *resembles* a generated MCP setting is not
   authorized by the resemblance. A measured allow-list with exact arity,
   duplicate and precedence checks decides what may travel: competing
   selectors, forks, background, cloud or worktree launch, extra
   positional handles and unknown restriction or profile overrides are
   not forwarded, and the same selector protection applies to the cold
   and gate paths so an ambient `--continue` is never forwarded after an
   offer is declined. A resume-only incompatibility may select a known
   safe cold spelling; a cold-inadmissible setting refuses before
   provider work rather than dropping a restriction. This is 0030 ruling
   2 generalised: a class that cannot be re-expressed is a cold spawn
   with the reason journaled, never a quiet escalation.

   **2026-09-14 — one authorized `--patch`: the bound route overlay.**
   The allow-list above admits one profile overlay, and only one, on
   DSH: the route overlay, an operator-ruled file of the compiled bundle
   whose rows state only the provider route of the pinned model
   (decision 0044 ruling 5 and its erratum of 2026-09-04; the shipped
   instance is `recipes/research-dsh/drivers/research-web.yml`). It is
   not a competing selector, because it selects nothing the seat did not
   already pin, and it is admitted by four rules together, never by path
   or resemblance: the engine binds the seat's single `--patch` value, at
   every model-site start and independent of the resume gate, to a
   `files` member of the compiled bundle's own layer and carries the
   value and that member's digest in the private start context; the
   adapter reads the file once and requires digest equality before any
   shape check; the file is read by a closed, data-only grammar that
   recognizes every line at every depth or refuses, with a closed field
   set and value grammars for `apiKeyEnv` (an environment-variable name)
   and `baseURL` (a lowercase-`https` endpoint that admits no credential
   position), which is decision 0012 enforced on the one file Brokkr
   forwards; and the validated rows fold into the per-seat overlay ahead
   of the persistence, model and settings rows Brokkr writes, so the
   launcher receives one `--patch` and Brokkr's rows apply last, on the
   cold, the resume and the closed-gate path alike, re-imposed from the
   current bundle on every rejoin. Every other `--patch` refuses before
   provider work, neither forwarded nor dropped. The fetch grant stays
   the composed profile's own; the composite, the launch row and the
   journal carry no route byte. This note is appended and the ruling
   text above is preserved as written; the specification is AS3 of
   `adapter-resume-safety` (change `2026-09-09-226-session-resumption`,
   answers Q, R and S).

   **Enforcement binding:** the restriction plan composed in `engine.rs`
   and compared in each planner in `adapters.rs`; the planner tests in
   `adapters/tests.rs` built from the captured grammars; the
   route-overlay binding carried by the private start context in
   `crates/brokkr-runtime/src/engine/resume.rs` and the bounded
   route-overlay reader beside the DSH planner in `adapters.rs`, with the
   route-overlay cases in `adapters/tests.rs`.

   **2026-09-16 — absence is not a confinement fact.** The engine writes
   both confinement markers affirmatively at every model dispatch: a
   resolved no-hands site publishes `boundary: not applicable` and
   `hands: none`, a hands site publishes the current boundary word and
   `boxed` only where Brokkr builds the box (otherwise `none`), and a
   registered-but-unresolved or unregistered site publishes no
   affirmative marker. `resume_gate` requires both markers as recognized
   strings before an otherwise supported assessment is enabled; a missing,
   null, non-string or unknown marker declines `restrictions-unavailable`,
   while an absent or unsupported assessment and missing accounting keep
   `unsupported-resume`. A refused or unknown confinement therefore never
   resumes a work-site assessment. This note is appended and the ruling
   text above is preserved as written; the specification is AS1/AS2 of
   `adapter-resume-safety`.

   **2026-11-12 — the route overlay may be declared on the adapter's
   route.** The operator amended the 2026-09-14 note's first rule ("go
   with recommended", #1052): the engine binds the seat's single
   `--patch` value to "a `files` member of the compiled bundle's own
   layer, or the route overlay its adapter's route declares by path and
   SHA-256 in the adapter's own data". A DSH adapter's `routes` entry may
   declare `{egress, overlay: {file, sha256}}`, the file relative to the
   adapter file's own directory. The loader checks the path, the bound and
   the digest, and refuses a declaration on any driver but DSH. Every seat
   on that route composes one `--patch`, and the engine binds it by the
   declared path and digest, carried in the private start context as the
   layer binding is. Rules 2 to 4 are unchanged: the adapter still
   requires digest equality before any shape check, the closed grammar
   still reads the file, and Brokkr's rows still apply last. A library
   outside the run's working directory binds nothing, and the start
   refuses `PatchUnbound`. This note is appended and the 2026-09-14 text
   is preserved as written.

7. **One confirmed launch per executing model site, in v5's vocabulary,
   dispatched from 0.10.0.** `launch: resumed` is published only after
   provider evidence confirms the exact offered root before first work;
   `launch: cold` only when the adapter actually took the fresh-session
   path. A resume flag, a preassigned id, a known old handle, surviving
   edits, replayed transcript rows and an exit status of zero prove
   nothing on their own, and a confirmed fresh creation stays cold even
   when the engine chose its id. A bounded refusal reason is emitted
   exactly when an offer was declined and the launch is cold; no refusal
   is invented where no offer was made.

   Those facts ride `contracts/seat-record.v5.schema.json`, additive on
   v4 — decision 0034's seat record is a contract, and this is a new
   numbered version beside the frozen ones: `site_ref`, `instance_ref` and the closed `root_session` object,
   with five refusal tokens beside v4's five. The store selects v5 for
   the 0.10 engine line and later, v4 for the 0.9 line, v3 for the 0.8
   line and v1 for older or unparseable engines, identically at append,
   export, import verification and offline verification — the amendment
   this decision makes to the `boundary-record` capability's standing
   dispatch requirement. Published and embedded v1–v4 bytes do not move,
   boundary stamping is unchanged, and no added constraint refuses a
   valid historical row: v5's two new conditions are scoped on the
   `site_ref` stamp, the one within-row fact only an engine enacting this
   decision writes, while the unconditional form binds this change's
   producers in the launch lifecycle. Decision 0053's first-work hold
   stands: root and launch candidates are held until `run_seat`'s
   existing boundary, a classified pre-session refusal keeps no
   `Accepted` and no checkpoints, and a kill inside that window loses
   those rows and therefore offers nothing.

   **Enforcement binding:** `contracts/seat-record.v5.schema.json` and
   its embedded copy; `SeatRecordVersion::V5` and `of_engine` in
   `crates/brokkr-store/src/seat_record.rs`, used at all four fences
   through `crates/brokkr-store/src/lib.rs`; the launch lifecycle and
   held-row order in `adapters.rs`;
   `crates/brokkr-runtime/tests/frozen_contracts.rs`.

8. **One proven pre-work replacement, inside the bounds that already
   exist.** Decision 0006's bounded attempt is the frame: one replacement,
   one deadline. A local decline permits one independently safe cold
   launch. A provider-rejected resume permits one cold replacement, reported cold
   with `harness-refused`, and only on measured machine session-rejection
   evidence establishing that no session opened, no turn or tool action
   ran and no result was delivered. A generic nonzero exit, stderr prose,
   missing telemetry, a dropped connection or elapsed time establishes
   nothing, and the whole invocation outcome is read first: an
   error-shaped notice followed by work or clean delivery is not a
   rejection, and its delivered work is retained. The rejected child's
   held launch, root, locator, model/effort and accounting candidates are
   cleared before the replacement, and there is no recursion. One outer
   driver process, one process-tree watchdog and the original deadline
   span both launches and the version check: the replacement gets only
   the remaining budget, no new attempt id, no new chain slot and no new
   timer. Cancellation or deadline termination prevents a later
   replacement from starting, and a watchdog kill keeps `deadline_killed`
   rather than becoming a failure to start because acceptance was held
   (decision 0053 ruling 5).

   **Enforcement binding:** the resume outcome states and the single
   replacement in `adapters.rs`; the shim sequences in `adapters/tests.rs`
   and the deadline/cancellation tests in `process/tests.rs`.

9. **Accounting is current-only, and legacy compatibility is narrow.**
   Each enabled planner establishes a measured restored-history /
   current-work boundary — the provider's own turn or event cursor where
   it has one — before its usage and tool folds run, and a shape whose
   boundary cannot be established is not enabled. Only this invocation's
   new turns, tools, targets and reported usage are counted; replayed
   tools and targets are filtered too. Rotation, truncation, a missing
   cursor or uncertain attribution omits the affected measurement, or
   refuses the resume when no boundary can be established at all: a
   lifetime total without an established baseline stays absent rather
   than being guessed, subtracted or replaced by zero. The inclusive
   input and cache-read subsets, cache writes, completion deduplication,
   served model and effort conventions and LaneTally's capture identity
   are unchanged, and a rejected resume's unconfirmed usage stays out of
   the cold replacement's accounting. Historical transcript text is never
   read to reconstruct a prompt or a line of reasoning; transcript kinds,
   locators, homes, size caps, retention and path checks are preserved,
   and issue #222's readers are untouched. An unambiguous local
   single-work-site codex row may still offer its thread through the
   established kind and flat-id mapping, subject to every instance,
   manifest and origin check and to ruling 5's version qualification;
   legacy composites and claude or dsh locator-only evidence start cold
   once to establish an explicit root. A new row without a confirmed root
   cannot fall back to legacy fields to evade confirmation.

   **Enforcement binding:** the per-planner current-work boundary and the
   folds in `adapters.rs`; the legacy lookup in `engine.rs`; the replay,
   unknown-baseline and legacy tests in `adapters/tests.rs` and
   `resume_tests.rs`.

10. **Progress is persisted before the next group, not saved for the
    commit.** Resume is the fix when the harness allows it; when it does
    not, a seat that dies mid-phase must still leave a record of where
    the work stood. The SDD smith's charter — one edit, in
    `agents/charters/implementer-sdd.md`, inherited by both dialects —
    requires a group to be recorded in progress before its first edit
    with its focused acceptance checks named, and each task's tick and
    concise evidence to be persisted once its implementation and those
    checks pass, before the next group. Partial implementation and failed
    or pending checks stay unchecked with a next action, and group
    completion, workspace validation, commit and external delivery remain
    four separate facts. On retry or re-entry, warm or cold, the smith
    reads the change's current artifacts and the current worktree before
    continuing, reconciles ticks against surviving edits and cited
    verification, preserves work that still satisfies its task, returns
    an invalidated task to pending with its reason, and never erases
    partial uncommitted edits merely because it does not remember
    authoring them. Current evidence outranks memory, and no seat reads
    another session's private transcript. Decision 0041 binds the same
    boundary from the office side: judges never fix the work they judge,
    so no judge gains permission to edit the task artifact. The charter names the task
    artifact generically; the dialects keep their own paths, formats and
    phase maps, and judges gain no permission to edit them.

    Progress and delivery are two separate facts, and the artifact
    records the first while the change is still active. Every tracked
    repository-local obligation is finished and its tick persisted before
    the normal archive operation, which is the final tracked artifact
    effect; the delivery commit follows it as an untracked phase action.
    One pre-archive provenance assertion — the check that every capability
    names the archived change that wrote it — cannot pass while the change
    is still active, so the readiness gate defers exactly that named
    assertion with unique-match and single-filter evidence, and the full
    unfiltered workspace suite runs read-only on the archived bytes after
    the archive effect and before the delivery commit; readiness records
    that archived validation as pending until its result exists, never as a
    completed full-suite gate.
    Exact-head evidence whose subject is the immutable delivery commit or
    a later integrated head — the host exact-coverage gate, remote CI on
    the final head, integration, publication, PR, merge and issue closure
    — is controller evidence recorded outside the checked task state and
    outside this artifact, because checking it would mutate the head it
    judges. Its absence gates the corresponding delivery or closure
    claim; it never leaves an archived task unticked or licenses a
    post-commit edit of this artifact.

    **Enforcement binding:** `agents/charters/implementer-sdd.md`; the
    charter identity in `crates/brokkr-runtime/tests/library_data.rs` and
    the rendered-prompt expectations in
    `crates/brokkr-runtime/tests/sdd_shape.rs` and
    `crates/brokkr-runtime/tests/roster.rs`; the deterministic recovery
    exercise and the judge-read-only test beside them; and the
    finalization order in `design.md` D9/D11, whose post-task archive,
    provenance and commit steps are deliberately not checkboxes.

## Consequences

- The engine's three `session_ref: None` call sites become four
  topologies that each derive their own offer, and the single seat's
  offer stops depending on a gate check it never made.
- A retry of a work seat under a measured, enabled shape rejoins its own
  reasoning instead of re-deriving it from the diff. Under an unmeasured
  or unsupported shape it spawns cold **and says so**, with the reason in
  the record — which is the part of #226 that no measurement can be
  waiting on.
- Every model adapter reports `launch`, so the operator can see whether a
  retry was warm. A run whose journal shows only `cold` is now evidence
  about the adapters rather than silence.
- **Codex's shipping harness work rejoin is preserved, not newly
  enabled.** The operator's 2026-09-15 ruling — “keep decision 0030's
  rejoin live, do not regress codex” — holds main's `work-site` rejoin
  live across the drift between 0030's 0.148.0 measurement and the earlier
  0.153.4 applicability; the 2026-09-16 live proof on the exercised
  codex-cli 0.154.0 reconciles both declared identity fields to 0.154.0.
  Its declaration says `supported`, scopes the
  measurement to the harness boundary and the inline `not applicable`
  coordinate, with no boxed-hands marker, and
  cites that dated live proof for the restriction, same-root,
  accounting and pre-work rejection axes; observed
  identity, boundary, hands and accounting mismatches still refuse. The
  compiler carries each inline built-in model driver's assessment into the
  engine so the inline coordinate is judged, not read as unmeasured. The
  0.154.0 interface obligations — effort configuration, the resume option
  surface and the stdin `-` positional — are measured by
  `.forge/tasks/controller-codex-interface-2026-09-17.json`. Task 11.1
  remains owed nonetheless: an option the subcommand parses is not thereby
  qualified to travel on a resume, and `--ephemeral` and `--output-schema`
  are admitted by the allow-list while no supplied observation establishes
  the persistence, restriction, root or accounting behaviour of either. The Claude
  `boxed-workspace`, DSH `headless-work` and LaneTally `wrapper-work-site`
  rejoins stay `unmeasured` because main does not perform them; the
  ruling enables none of the three.
- Seat records written by the 0.10 line and later are judged under v5.
  Nothing already written is rewritten, back-filled or newly refused, and
  older binaries cannot verify v5's fields — the ordinary price of a new
  contract version, paid the way every version before it paid it.
- **Two limits this decision refuses to hide.** The local origin
  fingerprint (`Store::started_here`) tells the engine that a run was
  created on this machine and account; it cannot authenticate a provider
  account or detect a credential home swapped underneath it. The engine
  fails closed on a detectable owner rejection and does not inspect
  credentials to invent a stronger guarantee. And ruling 10 is a charter
  instruction, not an engine guarantee: the tests prove that both
  dialects' smiths are told, and that an interrupted exercise recovers
  from what is on disk. Whether a live model obeys is judgment's to
  check, and the guides say so.
- **The selected DSH route and its bound.** Ruling 5 selects the latest
  official core 0.1.5-rc.1 (`@deepseek-ai/dsh@0.1.5-rc.1` at
  `183f08e9c6dde7e36cd2318eaee70b0da08fb35e`, or the release answer N1
  resolves in its place) with the repository-owned six-file adaptation of
  `dsh-plugin-cli-session` 0.2.0 at
  `0f487e74c81ed102c6899440d9f5d65e8e9eabda` under
  `extensions/dsh/plugin-cli-session/`, as the one extension route from
  the headless caller to an owned root that a later measurement may
  declare supported, and keeps its declaration
  disabled until that exact route's exact-root rejoin, restriction
  precedence, current-sequence accounting and declared composite digest are
  measured. An isolated live cold+warm qualification (2026-09-12) proved
  composition, a result envelope, one continued root, nonce continuity and
  per-message usage, but enables nothing. The installed 0.1.2-rc.1 one-shot
  result is bounded history for that entry only and is never restated as a
  global DSH limitation; the unadapted plugin's loss of
  `agent.session.events` on 0.1.5-rc.1 was a measured pair incompatibility,
  not a global one. Whether a harness other than these four is ever
  admitted, and on what evidence, stays the question ruling 5 already
  answers for any adapter.
- **2026-09-10 — the operator reversed the 0.1.0-rc.6 pin.** The ruling
  that selected the plugin's own supported core generation 0.1.0-rc.6 is
  reversed: the forward-pinned latest core with the repository-owned
  adaptation at `0f487e74` is the selected route, and the superseded
  `.forge/tasks/dsh-pair-qualification-010rc6.json` record and its
  0.1.0-rc.6 measurement are dated history only. This note is appended;
  the earlier ruling and consequence text it supersedes is preserved as
  history rather than rewritten.
- **2026-09-14 — the bound route overlay.** Ruling 6's "unknown
  restriction or profile overrides are not forwarded" gains its one
  exception, appended above as a dated note: DSH's route overlay, bound
  to the compiled bundle by manifest digest, read by a closed grammar and
  folded ahead of Brokkr's own rows. It grants nothing — the fetch
  capability is the profile's — and it changes no composite line; the
  shipped `recipes/research-dsh` lane keeps its Model Studio route under
  the closed gate today and under an enabled shape later. The earlier
  ruling text is preserved rather than rewritten.
- **2026-11-12 — the declared route overlay.** The 2026-09-14 note's
  first rule gains its second binding, appended above as a dated note:
  the route overlay a DSH adapter's route declares by path and SHA-256 in
  the adapter's own data (#1052). The earlier note's text is preserved
  rather than rewritten.
- **2026-12-06 — per-model route overlays on one measured route (#1588).**
  The operator ruled that a measured route may carry several models, each
  once qualified, with its own one-model overlay file. A DSH adapter's
  object route entry therefore takes `egress` and either the single
  route-wide `overlay` (unchanged) or a non-empty per-model `overlays`
  object keyed by plain model id (the concrete pin after the route's
  leading segment), each entry checked by the same path, byte-bound and
  SHA-256 rules. A seat hiring a model on an `overlays` route composes and
  binds that model's entry; hiring a model with no entry refuses at
  composition rather than starting without a `--patch` or borrowing
  another model's entry. One overlay file still names one model, and the
  driver's closed reader and measured routes do not change. This note is
  appended; earlier notes are preserved rather than rewritten.

## Proposed Addendum — 2026-12-05: Claude Multi-Standing Work Resumption (`#226`)

Plain Claude Code (`brokkr driver claude`) supports two distinct work-seat
execution shapes rather than a single hardcoded boxed shape, held in one
authoritative table (`CLAUDE_REJOIN_STANDINGS` in
`brokkr_protocol::adapter_data`):

- **`boxed-workspace`** (`hands: "boxed"`): pairs `("namespace", "boxed")`,
  `("seatbelt", "boxed")`, and `("container", "boxed")`.
- **`work-site`** (`hands: "none"`): pairs `("not applicable", "none")`.

**Standing-to-hands binding (fail-closed, mirroring decision 0075 rule R6):**

1. An absent or empty `resume_context.assessment` declines with
   `unsupported-resume`.
2. A non-empty assessment whose `(boundary, hands)` standing is missing or not
   listed in `CLAUDE_REJOIN_STANDINGS` declines cold before any version probe
   with `restrictions-unavailable`.
3. A listed standing asks `resume_gate` and sealed MCP isolation
   (`isolated.resumes_sealed`) about its paired shape alone; neither shape can
   borrow the other's assessment or MCP resume row.
4. `boxed-workspace` rejoins only when the launch actually runs sealed boxed
   hands for that exact boxing boundary (`spec.is_some()` and
   `stands == Some(boundary)` with `boundary.boxes()`) and
   `isolated.resumes_sealed("claude", "boxed-workspace")` is true. `work-site`
   rejoins only when the launch runs unboxed with sealed serving inputs
   carrying strict empty MCP isolation (`--strict-mcp-config`) and a measured
   `"work-site"` MCP resume row (`isolated.resumes_sealed("claude", "work-site")`).
   An unsealed hand-invoked driver input (missing `serving_inputs`) or any
   standing/hands/isolation mismatch declines cold with
   `restrictions-unavailable` and never emits `--resume`.
5. `ClaudeFlavor::Lanetally` stays on `wrapper-work-site` unchanged.

**Host qualification gate:** Both `boxed-workspace` and `work-site` remain
`status: "unmeasured"` in `adapters/claude.json` and the `brokkr init`
scaffold. Although the 2026-12-04 TestSuiteBench cleanroom runs (2 tasks,
Claude Code 2.1.280) demonstrated live warm `--resume` root continuity and
turn/latency/USD savings (and surfaced
cumulative `modelUsage`/`total_cost_usd` reporting in `#1557`), flipping either
shape to `supported` requires live 4-axis host qualification measurement on the
installed `claude` CLI capturing: (1) exact root continuity with no sibling
root, (2) restriction/flag re-imposition and MCP isolation against a planted
ambient sentinel, (3) store, outside-worktree, and `/proc` confinement for
`boxed-workspace`, and (4) reconciled incremental accounting across cold and
warm turns. Once captured, enabling either shape is a pure adapter-data and
evidence update with no Rust code changes.
- **2026-12-08 — proposed addendum: multi-standing Codex resume (`boxed-workspace`), strict engine-origin hands provenance, and fail-closed cumulative `turn.completed.usage` delta accounting (`Status: proposed`, awaiting operator acceptance).**
  Controller qualification of `codex-cli 0.166.0` (with `0.174.0`
  recorded beside it, `docs/evidence/adapters/codex-resume-0-166.md`)
  established three facts on Linux (bubblewrap `0.11.1`): (1) unlike
  `0.154.0`, `codex exec resume --json` emits session-cumulative
  `total_token_usage` in `turn.completed.usage` across invocations;
  (2) boxed Codex resume (`boxed-workspace`, `boundary: "namespace"`,
  `hands: "boxed"`) passes all four confinement and accounting axes live;
  and (3) `-c web_search="disabled"` holds on resume. This proposed
  addendum records three corresponding rules without marking operator
  acceptance:
  1. **One standing table (`CodexRejoinStanding` / `CODEX_REJOIN_STANDINGS`).**
     `brokkr_protocol::adapter_data` owns the closed standing table
     binding `("harness", "none")` and `("not applicable", "none")` to
     `work-site` and `("namespace", "boxed")` to `boxed-workspace`.
     `brokkr-runtime` offers a Codex work seat its `codex-thread` root
     only at a listed standing whose paired shape is `supported` and
     covers the site, and `InstanceKey` keeps cross-standing roots
     disjoint; `brokkr-drivers` declines absent/empty assessments with
     `unsupported-resume` and missing or unlisted standings with
     `restrictions-unavailable` before any version probe.
  2. **Engine-origin hands provenance on `boxed-workspace`.**
     `codex_resume_blocker` is NOT relaxed to admit arbitrary `-c`
     options. A `BoxedNamespace` rejoin proceeds only when the launch
     carries sealed serving inputs, sealed `namespace` boxed hands,
     strictly the `"read-only"` sandbox class, and a verified contiguous
     `Origin::Hands` segment inside the engine's `launch_arguments`
     managed tail carrying strictly `--sandbox read-only` plus the three
     `mcp_servers.brokkr.{command,args,default_tools_approval_mode}`
     `-c` pairs. Every non-hands token still passes through the
     unchanged `codex_resume_blocker` (so any seat-authored `-c`, even
     spelling `mcp_servers.brokkr.*`, still declines as
     `incompatible-argv`), and `check_final` / `serving_command` rebuilds
     the exact same boxed `exec resume` command token for token.
  3. **Fail-closed pre-resume rollout baseline delta (`CodexUsageBaseline`).**
     Before spawning `codex exec resume`, the Codex driver snapshots the
     unique rollout's last `event_msg` `token_count`
     `payload.info.total_token_usage` via a bounded, non-symlink-following
     walk under `CODEX_HOME/sessions`. On each resumed `turn.completed`,
     every counter is decoded as a strict JSON `u64` and subtracted with
     `checked_sub`; any missing, duplicate, symlinked, oversize,
     malformed, or regressing counter (including an omitted optional
     counter whose prior baseline is non-zero) marks the baseline
     `Unusable` and emits zero token usage fields while preserving
     `num_turns`, `model`, and `effort`. Each accepted resumed turn
     advances the baseline so multi-turn resumed invocations stay
     strictly incremental, and a rejected rejoin's cold replacement
     resets the baseline to `Cold`.

## Addendum — 2026-12-08, native `dsh 0.2.2-rc.5` `--json --session-id` resume (`headless-boxed` and `headless-work`)

Addendum status: proposed

Live 4-axis qualification of `@deepseek-ai/dsh` `0.2.2-rc.5` (pinned `latest`,
alongside prior host `0.2.2-rc.1`) on Linux (`bubblewrap 0.11.1`,
`docs/evidence/adapters/dsh-resume-0-2-2.md`) established that the `0.1.5-rc.1`
`extensions/dsh/plugin-cli-session/` route (`--output-format stream-json
--new/--session`) is obsolete and broken on `0.2.2-rc.5` (unpatched `dsh` exits
1 with `unknown option '--output-format'`; applying `cordis.patch.yml` hits a
module-resolution failure in `@deepseek-ai/dsh-app-boot`), while `0.2.2-rc.5`
ships native headless session resume via `--json`, `--session-id <id>`, and
`--approval-policy never` over `session.v4.jsonl`.

This proposed addendum records the native `0.2.2-rc.5` DSH resume shape
without modifying earlier rulings or removing legacy history:

- **Typed multi-standing DSH table (`DshRejoinStanding` /
  `DSH_REJOIN_STANDINGS` in `brokkr_protocol::adapter_data`).** A DSH rejoin
  binds fail-closed to exactly one listed `(boundary, hands)` standing:
  `HeadlessBoxedNamespace` (`("namespace", "boxed")` -> `"headless-boxed"`,
  requiring sealed boxed hands on `namespace`, `--dump-config` 102-row
  composition gating with `tool-agent-team` and `tool-executor-ptc` disabled,
  post-run `startup_gate`, and `headless-boxed` MCP isolation admission on both
  cold and warm launches) or `HeadlessWork` (`("not applicable", "none")` ->
  `"headless-work"`, requiring unboxed `Selection::Runner`, a fresh empty
  `DshIsolation::Engine` home, and `headless-work` MCP isolation admission).
  Absent or empty `resume_context.assessment` declines `unsupported-resume`;
  missing, unlisted, or contradictory `(boundary, hands)` declines
  `restrictions-unavailable` before any resume version probe (zero probes on
  unboxed seats; a boxed seat falling back to a cold boxed launch still runs
  the single `dsh_hands` release probe needed to select `Release::pinned_rows`).
- **Two non-overlapping stream modes (`DshStreamMode`) and permission-mode
  preservation.** `LegacyPlugin` is selected when `identity.wrapper_digest` is
  declared (preserving the `0.1.5-rc.1` `--output-format stream-json`,
  composite-digest, `init` event, and `session.v3.jsonl` path unchanged).
  `NativeJson(standing)` is selected only when `identity.wrapper_digest` is
  absent, the launch is on Linux with `DshIsolation::Engine`, and the seat
  explicitly pins the measured model. Both standings admit the built-in
  `deepseek-official/deepseek-flash` route. `headless-work` also admits
  `dashscope/qwen4-max` with the byte-identical
  [measured overlay](../../crates/brokkr-drivers/src/adapters/route_overlay/dashscope.yml).
  Non-Linux hosts and unlisted routes decline cold with
  `resume_refusal: "restrictions-unavailable"`. An absent or different model
  pin on an admitted route or an unverified overlay declines with
  `unverified-harness`. The observed
  `dsh --version` matches `applies_to`, and on rejoin both
  typed `originating_boundary` (matching the standing, preventing cross-standing
  rejoin) and `originating_harness_version`
  match with `originating_wrapper_digest` absent. `NativeJson` never injects
  `--permission-mode workspace-write`, preserving inherited
  `DSH_PERMISSION_MODE` consistently with `dsh_git_runner_scope` (decision 0054
  ruling 2). `NativeJson` confirms root identity strictly from
  `{"type":"session","sessionId":"<id>"}` (passing the shared
  `plain_dsh_session_id` grammar), censuses `session.v4.jsonl` before spawn
  (before boxed `--dump-config` and again after that probe). Admission to a
  warm native launch requires exactly one depth-zero root, naming the offered
  session. An additional depth-zero root at admission declines the offer to
  the cold route. The pre-spawn retained file must match the admitted
  canonical path, device, inode and `first_seq`. Live observations can wait
  for an unfinished append or for the native session event to arrive after
  sequence activity. A live sequence below the baseline refuses immediately.
  Once confirmed, a contradictory session event ends the rejoin as a
  mismatch, retracts the warm root and leaves the confirmed ID in the
  metadata. A refusal before confirmation stays refused on later session
  events. The final census also retracts the warm root as a mismatch if
  it finds a sibling depth-zero root or store drift. A normal exit still
  requires complete rows. When the driver stops
  a confirmed probe at its first answer, the final recheck can use complete
  rows preceding one unfinished append. A complete object with no `seq`
  contributes neither to the warm sequence boundary nor to the warm fold.
  A cold native visit binds its fold to the session named on stdout and
  requires exactly that depth-zero root at exit. Contradictory session
  events make it a mismatch. An unsuccessful exit without a readable root
  follows the ordinary exit handling and records no persistent root.
- **Cross-visit fresh empty `DSH_HOME` ownership validation.** Every
  `DshIsolation::Engine` visit stages a brand-new empty `engine-home-<rand>`
  (zero profile or ambient MCP carryover). On a `NativeJson` warm rejoin, the
  driver validates the offered `persistence_home` fail-closed under the current
  host's `ENGINE_HOMES` directory (no trailing slash, no dot components, real non-symlink
  directory, direct child matching `engine-home-*`, owned by current `euid`,
  `mode & 0o022 == 0`), resolves `persistence_locator` strictly inside it
  (rejecting intra-home symlink segments and comparing canonical path plus
  `(dev, ino)` across both admission selections), pins
  `session-persistence-jsonl.config.root` to that retained canonical root in
  `--patch`, records the retained `persistence_home` on Visit 2+ checkpoints
  for multi-visit continuity, and cleans up the warm visit's empty scratch
  `DSH_HOME` on drop without touching Visit 1's retained home.
- **Honest limitations.** Unboxed `headless-work` keeps `store_read:
  unsupported` (its `workspace-write` sandbox reads `0600`
  `.forge/secrets.env`). Post-build live `brokkr run` corroboration remains
  pending.

## Addendum — 2026-12-23, a resume shape may admit later releases of its major version (`#1240`)

Addendum status: proposed

Ruling 5 compares the installed CLI and the offered root's opening version with
the pinned assessment for equality. A CLI that updates itself therefore turns
every returned seat cold until somebody measures the new release, while a cold
launch on the same release goes ahead: decision 0149 lets a same-major version
launch. The operator ruled that a return may stand on the same promise.

The commission of `#1240` states the evidence, taken live on 2026-12-22 on
Linux with Brokkr 0.20.0 in the `namespace` box. A seat on Claude Code 2.1.356
(measured on 2.1.336) and one on Antigravity CLI 1.6.2 (measured on 1.5.20)
each resumed boxed, held `mcp__brokkr__workspace` alone from the server
`brokkr` alone, were denied their native tools, and reported exact accounting
deltas. No record of those turns is under `docs/evidence/` yet, so the shapes'
measured versions do not move.

This amends the version comparison of ruling 5 and nothing else of it:

1. **A shape opts in.** `identity.semver_compatible: true` beside `version` and
   `applies_to` declares the range. Absent or `false`, the comparison stays
   equality. The loader refuses any value that is not a boolean.
2. **The range.** A version is admitted if it equals `applies_to`, or if both
   are plain `major.minor.patch` releases of the same major version, that major
   is 1 or above, and the version is not older than `applies_to`. The rule is
   asked of the installed version and of the version the root was opened under,
   and both must pass.
3. **What stays exact.** Semver promises nothing for major `0` or for a
   prerelease, so a shape pinned to either (Codex `0.166.0`, DSH `0.2.2-rc.5`)
   is matched exactly even if it declares the range. An older release, another
   major version, a version with a prerelease or build suffix and one that does
   not parse are declined with `unverified-harness`. So is a root whose opening
   version the offer does not name, unless the installed CLI is the measured
   version.
4. **One rule.** `brokkr_protocol::adapter_data::ResumePin` holds it. The shared
   driver qualifier and the `agy` planner both ask it (decision 0071 ruling 5).
5. **The journal says so.** A rejoin on versions that were not both measured
   carries `step_name` on its `harness-started` row, for example
   `unmeasured harness 2.1.356 (measured 2.1.336, root 2.1.336)`. The field is
   in `seat-record/v10` already, bounded at 80 characters, so no contract
   changes. A rejoin on the measured version carries no note.
6. **Claude shows its restrictions before its first turn.** The driver re-passes
   the box's flags, and nothing promises that a later release still applies them
   beside `--resume`. On a boxed rejoin that stands on this addendum, every
   `system/init` must list the MCP server `brokkr` and no other, and no tool but
   the engine's and those the launch named in `--tools`. A turn that begins
   before such an init counts as drift too. On drift the driver stops the
   process, journals the root as not persistent and sends no result, so the run
   parks as it does for any stopped command (decision 0006, addendum of
   2026-10-11). The operator's retry finds no root to offer and starts cold. The
   driver spends no cold replacement within the attempt (ruling 8).
7. **Which shapes declare it.** Claude's `boxed-workspace` and the `agy`
   example's `stream-work-site-boxed`: the two the evidence covers. Both
   adapters' unboxed shapes stay exact. So do Qoder, Vibe, Pi and OpenCode,
   whose kept-root rejoins keep their own exact comparison whatever a shape
   declares.

**The known gap for `agy`.** Antigravity CLI 1.5.25 lets a tool call through
when the driver's `PreToolUse` hook crashes, where 1.5.13 stopped it
(`docs/evidence/adapters/agy-cli-1-5.md`, Fifteenth measurement). That was the
reason to hold the shape at 1.5.20. The operator's ruling lifts the hold; it
does not close the gap, which a cold boxed launch on the same release has as
well.
