#!/usr/bin/env bash
# Called only for Cargo exit 101. A compile failure or an incomplete run
# cannot supply a failed target for the Rust harness to check.
set -euo pipefail
mode="$1"
shift
[ "$#" -gt 0 ] || exit 1
grep -q '^error: test failed, to rerun pass ' "$@" || exit 1
exec cargo run --quiet --locked -p brokkr-cli --example quarantine -- "$mode" "$@"
