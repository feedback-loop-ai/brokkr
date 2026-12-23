# 0161 — One keyed home for kept harness sessions

Status: accepted — operator ruled in chat 2026-12-12
Date: 2026-12-11
Built: built
Supersedes in part: 0157, 0159
Superseded in part by: 0165

Session qualification shares the isolated launch version probe governed by decision 0149.

Pi and opencode retain provider sessions for local transcript reading. A
driver descriptor names whether it uses the engine's keyed tree, and the
selected adapter's root-session declaration opts the site into retention.
The engine prepares a home only for an unboxed site with both declarations.
A cooldown probe has no retained home.

1. The first applied attempt start that declares a site owns its home for
   that run. Each site uses its structural site digest to address its own
   subdirectory inside that attempt's keyed scratch tree. The same address
   serves visits and retries. Panel members and sequence member sites each
   get their own address.
2. The start records those site digests in the optional
   kept_session_sites field. The engine records the owning seat tree
   before making a directory inside it. The protected walk checks every
   component without following symbolic links and keeps the tree outside
   the writable workspace. The driver receives the private input key
   kept_session_home after the walk succeeds. Pi and OpenCode require its
   exact spelling before opening the keyed anchor, then create or reopen
   stores below it without following symbolic links. Both drivers refuse an
   address mismatch as a target error and preserve the cause when the
   protected walk to the anchor or the site refuses.
3. Sweep holds the owning tree for the live run. After the run ends,
   decision 0104's usual seat-tree eligibility applies. The sweep reads
   the recorded site ownership and takes paths only from seat-tree rows.
4. This supersedes pi's run-local scratch placement in 0157 ruling 1,
   and opencode's per-attempt placement and transcript-based hold in
   0159 ruling 1. Their session identity and confirmation rules stand.

5. The adapter descriptor pairs each kept-session driver's measured
   standing with its resume shape. The engine requires the declared standing
   when placing a home or offering a kept root. Pi and OpenCode use one
   driver qualification rule for declared transcript and root kinds, sealed
   resume isolation, that standing, the kept home, the resume gate, and
   exact originating and observed versions. At the sealed standing with both
   kinds declared, a missing kept home is `instance-changed` because the
   kept instance cannot be reached. An unqualified offer starts cold. Both
   drivers use the same publication rule to record its refusal token. When
   the provider reports an unknown session, both drivers refuse the attempt
   and publish the same root retraction record, which clears the offer for
   the next visit. Both drivers apply `kept_rejoin::masks`, the shared seat
   projection check, to each row they would emit when publishing a kept
   address, a decline, or an unknown-session retraction. A masked
   unknown-session retraction leaves the offer in place until the site's
   bindings change. Decision 0149 still refuses an incompatible major
   version, and boxed launches refuse an offer before any store opens.

The protocol exposes the private input key and the descriptor's
kept-session placement fact. The view's reference-aware projection
checks opencode's export identity against the retained locator.

The drivers expose their canonical host configuration root to the runtime
launch conformance suite.
