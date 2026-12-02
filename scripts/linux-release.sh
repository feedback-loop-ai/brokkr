#!/usr/bin/env bash
# Build and verify Linux release binaries against the recorded glibc floor
# inside digest-pinned containers (issue #1530).
#
#   bash scripts/linux-release.sh build [--target <triple>]
#   bash scripts/linux-release.sh verify <binary>
#
# Both .github/workflows/release.yml and .github/workflows/ci.yml run this one
# script against packaging/linux-release-images.txt so CI's check and the
# tagged release cannot drift. Bash 3.2 compatible.
set -euo pipefail
export LC_ALL=C

fail() {
  printf 'linux-release refusal: %s\n' "$*" >&2
  exit 1
}

usage() {
  printf 'usage: bash scripts/linux-release.sh build [--target <triple>]\n' >&2
  printf '       bash scripts/linux-release.sh verify <binary>\n' >&2
  exit 2
}

script_dir="$(cd "$(dirname "$0")" && pwd -P)"
repo_root="$(cd "${script_dir}/.." && pwd -P)"
images_file="${repo_root}/packaging/linux-release-images.txt"

lookup_pinned_image() {
  local want="$1"
  [ -f "$images_file" ] && [ -r "$images_file" ] || fail "cannot read image pins: ${images_file}"

  local found="" count=0 line key ref rest
  while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in
      ''|'#'*) continue ;;
    esac
    read -r key ref rest <<EOF_LINE
$line
EOF_LINE
    [ -n "${key:-}" ] && [ -n "${ref:-}" ] && [ -z "${rest:-}" ] || {
      fail "${images_file} holds malformed entry: ${line}"
    }
    if [ "$key" = "$want" ]; then
      found="$ref"
      count=$((count + 1))
    fi
  done < "$images_file"

  [ "$count" -eq 1 ] || fail "${images_file} must declare ${want} once (found ${count})"
  if ! printf '%s\n' "$found" | grep -Eq '^[a-z0-9._/-]+:[A-Za-z0-9._-]+@sha256:[0-9a-f]{64}$'; then
    fail "${images_file} entry ${want} is not pinned by tag and sha256 digest: ${found}"
  fi
  printf '%s\n' "$found"
}

cmd_build() {
  local target="" arch=""
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --target)
        [ "$#" -ge 2 ] || usage
        [ -z "$target" ] || fail "--target passed more than once"
        target="$2"
        shift 2
        ;;
      *) usage ;;
    esac
  done

  local host_machine host_arch
  host_machine="$(uname -m)"
  case "$host_machine" in
    x86_64) host_arch="x86_64" ;;
    aarch64|arm64) host_arch="aarch64" ;;
    *) fail "unsupported host architecture: ${host_machine}" ;;
  esac

  if [ -n "$target" ]; then
    case "$target" in
      x86_64-unknown-linux-gnu) arch="x86_64" ;;
      aarch64-unknown-linux-gnu) arch="aarch64" ;;
      *) fail "unsupported Linux release target: ${target}" ;;
    esac
    if [ "$arch" != "$host_arch" ]; then
      fail "target ${target} (${arch}) does not match host architecture ${host_arch} (${host_machine}); cross-architecture container builds are not supported"
    fi
  else
    arch="$host_arch"
  fi

  local image
  image="$(lookup_pinned_image "build-${arch}")"

  local tool
  for tool in cargo rustc docker; do
    command -v "$tool" >/dev/null 2>&1 || fail "${tool} is not on PATH"
  done

  local sysroot cargo_home target_dir
  sysroot="$(cd "$repo_root" && rustc --print sysroot)" || fail "rustc --print sysroot failed"
  sysroot="$(cd "$sysroot" && pwd -P)"
  [ -x "${sysroot}/bin/cargo" ] && [ -x "${sysroot}/bin/rustc" ] || {
    fail "toolchain sysroot lacks bin/cargo or bin/rustc: ${sysroot}"
  }

  cargo_home="${CARGO_HOME:-${HOME}/.cargo}"
  target_dir="${CARGO_TARGET_DIR:-${repo_root}/target}"
  # Create writable mount directories as the runner user before starting the
  # container, and run the container as the same UID:GID so build artifacts
  # are never left root-owned for downstream packaging or cache steps.
  mkdir -p "$cargo_home" "$target_dir"
  cargo_home="$(cd "$cargo_home" && pwd -P)"
  target_dir="$(cd "$target_dir" && pwd -P)"

  # Fetch crate dependencies on the runner first so the build container runs
  # with --network none and never fetches anything over the network.
  (cd "$repo_root" && CARGO_HOME="$cargo_home" CARGO_TARGET_DIR="$target_dir" cargo fetch --locked)

  if [ -n "$target" ]; then
    set -- --target "$target"
  else
    set --
  fi

  printf 'linux-release build: %s (%s)\n' "$arch" "$image"
  docker run --rm --network none \
    --user "$(id -u):$(id -g)" \
    -v "${repo_root}:/src:ro" \
    -v "${sysroot}:/toolchain:ro" \
    -v "${cargo_home}:/cargo-home" \
    -v "${target_dir}:/target" \
    -w /src \
    -e HOME=/tmp \
    -e CARGO_HOME=/cargo-home \
    -e CARGO_TARGET_DIR=/target \
    "$image" \
    sh -eu -c 'export PATH="/toolchain/bin:$PATH"; exec cargo build --release --locked --offline -p brokkr-cli "$@"' \
    sh ${1+"$@"}
}

cmd_verify() {
  [ "$#" -eq 1 ] || usage
  local binary="$1"
  [ -f "$binary" ] && [ -x "$binary" ] || fail "binary is missing or not executable: ${binary}"
  command -v docker >/dev/null 2>&1 || fail "docker is not on PATH"

  local binary_dir binary_abs
  binary_dir="$(cd "$(dirname "$binary")" && pwd -P)"
  binary_abs="${binary_dir}/$(basename "$binary")"

  # Check both the issue's acceptance distribution (ubuntu:22.04, glibc 2.35)
  # and a distribution at the recorded floor itself (almalinux:8, glibc 2.28),
  # with no network. Each exercises dynamic loading (--version), scaffolding
  # (init), schema-validated bundle compilation (library compile), and SQLite
  # journal creation and read-back (queue sweep + runs).
  local key image
  for key in check-ubuntu-22-04 check-floor-almalinux-8; do
    image="$(lookup_pinned_image "$key")"
    printf 'linux-release verify: %s (%s)\n' "$key" "$image"
    docker run --rm --network none \
      --user "$(id -u):$(id -g)" \
      -v "${binary_abs}:/usr/local/bin/brokkr:ro" \
      -e TMPDIR=/tmp \
      "$image" \
      sh -eu -c '
        work="$(mktemp -d)"
        export HOME="$work/home"
        mkdir -p "$HOME" "$work/repo"
        cd "$work/repo"
        /usr/local/bin/brokkr --version
        /usr/local/bin/brokkr init --cli claude . >/dev/null
        /usr/local/bin/brokkr library compile --bundle .brokkr >/dev/null
        /usr/local/bin/brokkr queue sweep --db "$work/forge.db" >/dev/null
        /usr/local/bin/brokkr runs --db "$work/forge.db"
      '
  done
}

[ "$#" -ge 1 ] || usage
subcommand="$1"
shift
case "$subcommand" in
  build) cmd_build "$@" ;;
  verify) cmd_verify "$@" ;;
  *) usage ;;
esac
