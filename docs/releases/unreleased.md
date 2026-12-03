# Unreleased

Changes merged since v0.17.0 that the next release's notes carry.

## Added

## Changed

- **The reserved secret names grow to the loader and start-up classes**
  (#1461, decision 0012 R1): a name is never bindable if it is `PATH`, `IFS`,
  `BASH_ENV`, `ENV` or `NODE_OPTIONS`, or starts with `LD_`, `DYLD_` or
  `BROKKR_`. An operator whose bundle or adapter already declares such a name,
  for example `LD_AUDIT` or `NODE_OPTIONS`, sees it refused at compile or load,
  and `brokkr system secrets set` refuses to store one. No shipped adapter or
  agent declares one.

## Fixed
