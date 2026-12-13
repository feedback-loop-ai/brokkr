# 0162 — Bind gate delta carries to the read

Status: proposed
Built: built

## Context

Decision 0109 requires a covering read to close a prior finding and counts the
verified objects needed for a delta against one byte limit. Decision 0154
requires a recovered request to match the input digest and puts a dirty
worktree ahead of the byte limit. A return visit can have several findings on
the same blob, and its regenerated patch can differ from the patch observed at
request time.

## Rulings

1. Count each verified object once per plan, including both available versions
   of every changed path. The runtime verifies these blobs before it places
   findings and reuses the same cache and budget for ancestry and locators.
   A clean worktree still supplies changed paths and patch completeness when
   the ancestry walk reaches the limit. The planner applies the trigger order
   in decision 0154 ruling 2 before recording the byte limit, which forces a
   full read.
2. Include carried keys and translated locators in the typed input hashed at
   request time. Dispatch refuses a recovered input whose digest differs.
3. Before publishing a regenerated delta, check located carries against their
   original positions in the old-side hunks. The publisher refuses if the patch
   covers a carried line or translates it to a different position. It verifies
   each complete file section against the bytes it will publish. Git may
   interleave sections selected by a literal directory-prefix pathspec.

## Consequences

Finding count and hunk placement cannot alter the charge for the same changed
objects. An in-flight request whose digest predates the carry binding will
refuse on recovery if it contains carries.
