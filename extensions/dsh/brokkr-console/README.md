# brokkr-console

Brokkr's operator console inside DSH. The guide is
[The DSH operator console](../../../docs/guides/dsh-console.md).

## The brokkr it runs

The console spawns the `brokkr` on the `PATH` DSH starts with, or the
binary `BROKKR_CONSOLE_BROKKR` names. It calls the nested command
spellings: `runs`, `runs inspect`, `runs transcript`, `runs muninn list`,
`runs operator retry`, `runs operator stop`, `runs conclude`,
`queue list`, `stats analytics`, `stats graph`, `system realms` and
`resume`, and pastes `brokkr runs inspect` in its hints. It needs
a 0.20.0 or later `brokkr` (it calls the nested spellings and reads view
version 34); pointing `BROKKR_CONSOLE_BROKKR` at a 0.18.0 or older `brokkr`
no longer works.
