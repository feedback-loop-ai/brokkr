#!/usr/bin/env bash
# Render every mermaid diagram in the tracked Markdown with the pinned
# mermaid-cli, so a diagram that does not parse fails (issue #339). Needs
# `npm ci --prefix .github/lint --ignore-scripts` first, and the Chrome
# that .github/lint/puppeteer.json names.
#
# A fence is found however Markdown allows it to open: indented up to three
# spaces, with backticks or tildes. mermaid-cli renders only some of those
# forms, so each file must yield one rendered diagram per fence found, or
# the file is refused rather than passed half-read.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

mmdc=.github/lint/node_modules/.bin/mmdc
[ -x "$mmdc" ] || {
  printf '%s\n' 'lint-diagrams: run npm ci --prefix .github/lint --ignore-scripts first' >&2
  exit 1
}

fence='^ {0,3}(```|~~~)[[:space:]]*mermaid'
files=()
while IFS= read -r -d '' file; do
  files+=("$file")
done < <(git grep -l -z -E -e "$fence" -- '*.md')
# The tree has diagrams; finding none means this search broke, not that
# every diagram is fine.
[ "${#files[@]}" -gt 0 ] || {
  printf '%s\n' 'lint-diagrams: no mermaid diagram found in the tracked Markdown' >&2
  exit 1
}

out="$(mktemp -d "${TMPDIR:-/tmp}/brokkr-diagrams.XXXXXX")"
trap 'rm -rf "$out"' EXIT
err="$out/mmdc.stderr"
# Renders one file, showing mmdc's stderr whatever it returns.
render() {
  local status=0
  "$mmdc" -q -p .github/lint/puppeteer.json -i "$1" -o "$2" 2> "$err" || status=$?
  cat "$err" >&2
  return "$status"
}
launch_timeout='Timed out after [0-9]+ ms while waiting for the WS endpoint URL to appear in stdout'
for file in "${files[@]}"; do
  flat="${file//\//_}"
  status=0
  render "$file" "$out/$flat" || status=$?
  # A launch timeout is the runner's: the browser never started, so no
  # diagram was read. Retry that alone, once, so the cost stays bounded.
  if [ "$status" -ne 0 ] && grep -q -E "$launch_timeout" "$err"; then
    printf 'lint-diagrams: %s: the browser did not start in time; retrying the launch once\n' "$file" >&2
    status=0
    render "$file" "$out/$flat" || status=$?
  fi
  [ "$status" -eq 0 ] || exit "$status"
  found="$(grep -c -E "$fence" "$file")"
  rendered="$(find "$out" -maxdepth 1 -name "${flat%.md}-*.svg" | wc -l | tr -d ' ')"
  [ "$rendered" -eq "$found" ] || {
    printf 'lint-diagrams: %s renders %s of its %s mermaid diagrams; open each with ```mermaid\n' "$file" "$rendered" "$found" >&2
    exit 1
  }
  printf 'lint-diagrams: %s renders\n' "$file"
done
