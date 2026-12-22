#!/usr/bin/env bash
# The Linux direction measurements (tasks 7.4, 7.7): the candidate census
# and the paired round-19 census and boundary baseline, each round-19 run in
# a fresh archive of d089a694b3 with its own Cargo target directory. The
# staged drivers under tests/round19 are copied into the export; nothing
# else from the candidate tree enters it.
set -euo pipefail

round19=d089a694b3
root="$(git rev-parse --show-toplevel)"
scratch="${RUNNER_TEMP:-$root/.forge/scratch}/direction-ci"
rm -rf "$scratch"
mkdir -p "$scratch"

echo "==> candidate census"
cargo test --locked -p brokkr-hands --lib -- hands::git::tests::census --nocapture | tee "$scratch/candidate-census.log"
! grep -q 'test result: FAILED' "$scratch/candidate-census.log"

export_r19() {
  local name="$1"
  local dir="$scratch/$name"
  mkdir -p "$dir"
  git archive "$round19" | tar -x -C "$dir"
  printf '%s\n' "$dir"
}

echo "==> round-19 census ($round19)"
census_dir="$(export_r19 r19-census)"
mkdir -p "$census_dir/crates/brokkr-hands/src/hands/git/tests"
cp "$root/tests/round19/r19_census.rs" \
  "$census_dir/crates/brokkr-hands/src/hands/git/tests/r19_census.rs"
printf '\n#[cfg(test)]\nmod r19_census;\n' >> \
  "$census_dir/crates/brokkr-hands/src/hands/git/tests.rs"
(
  cd "$census_dir"
  CARGO_TARGET_DIR="$scratch/target-r19-census" cargo test --locked \
    -p brokkr-hands --lib -- r19_census --nocapture
) | tee "$scratch/r19-census.log"
! grep -q 'test result: FAILED' "$scratch/r19-census.log"
ok_count="$(grep -cE '^test hands::git::tests::r19_census::r19_census_.* \.\.\. ok$' "$scratch/r19-census.log" || true)"
[ "$ok_count" -eq 2 ] || {
  echo "expected both r19_census tests to run, saw $ok_count" >&2
  exit 1
}
for miss in '/R/conf' '/R/shared/conf/x.cfg' '/R/future'; do
  grep -q "R19-CLASS1-MISS .*${miss}\$" "$scratch/r19-census.log" || {
    echo "the round-19 census did not record the required class-1 miss at $miss" >&2
    exit 1
  }
done
grep -q 'R19-CENSUS-CASE conf_include observed=2 misses=2' "$scratch/r19-census.log"
grep -q 'R19-CENSUS-CASE active_hooks branch=refs/heads/census misses=1' "$scratch/r19-census.log"

echo "==> round-19 namespace boundary baseline ($round19)"
namespace_dir="$(export_r19 r19-namespace)"
mkdir -p "$namespace_dir/crates/brokkr-hands/src/hands/git/tests"
cp "$root/tests/round19/r19_namespace_baseline.rs" \
  "$namespace_dir/crates/brokkr-hands/src/hands/git/tests/r19_namespace_baseline.rs"
printf '\n#[cfg(test)]\nmod r19_namespace_baseline;\n' >> \
  "$namespace_dir/crates/brokkr-hands/src/hands/git/tests.rs"
mkdir -p "$namespace_dir/crates/brokkr-runtime/src/engine/tests"
cp "$root/tests/round19/r19_container_baseline_settlement.rs" \
  "$namespace_dir/crates/brokkr-runtime/src/engine/tests/r19_container_baseline_settlement.rs"
printf '\nmod r19_container_baseline_settlement;\n' >> \
  "$namespace_dir/crates/brokkr-runtime/src/engine/tests.rs"
(
  cd "$namespace_dir"
  CARGO_TARGET_DIR="$scratch/target-r19-namespace" cargo test --locked \
    -p brokkr-hands --lib -- r19_namespace_baseline --nocapture
) | tee "$scratch/r19-namespace-hand.log"
! grep -q 'test result: FAILED' "$scratch/r19-namespace-hand.log"
for id in \
  nested_link private_common_module namespace_settlement \
  component_mods component_gitfile_xy component_commondir_xy component_worktree_w \
  component_hk component_hk2 component_hk3 component_tl \
  held_lib_include held_lib_hook held_vendor_include held_vendor_hook \
  held_linked_vendor_include held_linked_vendor_hook; do
  count="$(grep -cE "^R19-CASE id=${id}( |\$)" "$scratch/r19-namespace-hand.log" || true)"
  [ "$count" -eq 1 ] || {
    echo "expected one observation for $id, saw $count" >&2
    exit 1
  }
done
grep -qE '^R19-CASE id=private_common_module module=updated store=advanced host_store=unchanged ' \
  "$scratch/r19-namespace-hand.log"
grep -qxF 'R19-CASE id=namespace_settlement started=true sentinel=false' \
  "$scratch/r19-namespace-hand.log"
# The container control drives a real hands seat, which the engine runs
# through the round-19 `brokkr` beside its test executable.
(
  cd "$namespace_dir"
  CARGO_TARGET_DIR="$scratch/target-r19-namespace" cargo build --locked -p brokkr-cli
  CARGO_TARGET_DIR="$scratch/target-r19-namespace" cargo test --locked \
    -p brokkr-runtime --lib -- r19_container_baseline_settlement --nocapture
) | tee "$scratch/r19-namespace-runtime.log"
! grep -q 'test result: FAILED' "$scratch/r19-namespace-runtime.log"
grep -qxF 'R19-CASE id=container_baseline_settlement started=true child_alive=false sentinel=false outcome=completed' \
  "$scratch/r19-namespace-runtime.log"

echo "==> shard plan runs the hands and runtime libraries"
bash scripts/test-shards.sh plan test > "$scratch/shards-plan.txt"
! grep -q 'refusal' "$scratch/shards-plan.txt"
echo "direction-ci: candidate census, paired round-19 census and boundary baseline passed"
