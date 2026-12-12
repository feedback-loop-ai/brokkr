# 0144 — Broker surveys stream the bootstrap digest and optimize SHA-256 in dev builds

Status: accepted — operator ruled in chat 2026-12-12
Date: 2026-12-08

Built: built

## Context

In #1297, two sequential MCP surveys could exhaust the one 30-second startup
deadline under CI load. A debug measurement on Linux took 6.39 seconds to
hash a 195 MiB executable and 4.73 seconds to provision its server box. The
same attempt needs both observations for each slot.

## Decision

1. Optimize the existing `sha2` dependency at level 3 in the dev profile. Keep
   Cargo's default release profile.
2. Use the existing streaming SHA-256 helper in `broker survey` (decision 0071
   ruling 5). Hash every byte of the canonical executable for each survey.
   An executable that cannot be read still refuses with the identity cause.
3. Keep the shared startup deadline and the full system-set observation
   defined by decision 0065 (MB3 and SD4).
