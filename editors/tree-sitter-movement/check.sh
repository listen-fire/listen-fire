#!/usr/bin/env bash
# Regenerates the parser and parses every .mvt in the repository (plus any
# directories given as arguments). Fails when a file has an ERROR or MISSING
# node: the grammar then needs widening (it is for highlighting; `listen-fire check`
# decides what is valid). Needs the tree-sitter CLI.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../.." && pwd)"
# ABI 14: older editors (Zed before tree-sitter 0.25) panic on ABI 15.
(cd "$here" && tree-sitter generate --abi 14)
failed=0
count=0
while IFS= read -r file; do
  count=$((count + 1))
  # tree-sitter exits non-zero on a bad parse; the tree is what is judged. It
  # finds the grammar from the working directory, so a tool failure (no tree at
  # all) is a failure here too, never a silent pass.
  tree="$(cd "$here" && tree-sitter parse "$file" 2>/dev/null || true)"
  if [[ "$tree" != "(source_file"* ]] || grep -qE 'ERROR|MISSING' <<<"$tree"; then
    echo "does not parse cleanly: $file"
    failed=1
  fi
done < <(find "$repo" "$@" -name '*.mvt' -not -path '*/node_modules/*' -not -path "$repo/.claude/*")
echo "$count files parsed"
exit $failed
