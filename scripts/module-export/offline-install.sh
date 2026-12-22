#!/usr/bin/env bash
# The offline proof's install (scripts/against-local-engine.sh, step 3): `pnpm install --offline` (as the release's test job installs: the install scripts of the packages the root package.json names in pnpm.onlyBuiltDependencies run, no other) in the written repository, pinning what the
# store lacks, one package for each try (scripts/offline-pins.mjs). A pin is never made twice, so the tries are bounded by the dependency lines
# of the modules' closure in the engine's lock file, up to a hard cap. Exits 0 when an install finished, 1 when the tries ran out while it was
# still pinning, or when pnpm failed for a reason a pin cannot mend (what it could not find is printed).
#
#   scripts/offline-install.sh <written repository> <engine checkout> <pins record file> <scratch folder for the install log>
#
# LF_ENGINE_LOCK names another lock file for the holds and pins to read in place of the checkout's own: a module moved out of an older commit
# (a ref in which the checkout's lock still held its packages) needs the lock of that commit.
#
# The engine's audit overrides (the checkout's package.json) bound every pin: a version one of them forbids is never pinned (offline-pins.mjs).
set -euo pipefail

[ $# -eq 4 ] || { echo "usage: scripts/offline-install.sh <written repository> <engine checkout> <pins record file> <scratch folder>" >&2; exit 2; }
repo="$1"
engine="$2"
pins="$3"
scratch="$4"
here="$(cd "$(dirname "$0")/.." && pwd)"
lock="${LF_ENGINE_LOCK:-$engine/pnpm-lock.yaml}"

installed=no
tries="$(node "$here/scripts/offline-pins.mjs" bound --lock "$lock" --modules "$repo/modules")"
echo "the install may try $tries times (the dependency lines of the modules' closure in the engine's lock file, up to a hard cap)"
pinned=0
for attempt in $(seq 1 "$tries"); do
  if (cd "$repo" && corepack pnpm install --offline 2>&1 | tee "$scratch/install.log"); then installed=yes; break; fi
  pinned=0
  node "$here/scripts/offline-pins.mjs" pin --log "$scratch/install.log" --lock "$lock" --package "$repo/package.json" --modules "$repo/modules" --engine "$engine" --pins "$pins" --audit "$engine/package.json" || pinned=$?
  # 3: the log names no missing package, so the install's own failure is what is reported below.
  [ "$pinned" -ne 3 ] || break
  [ "$pinned" -eq 0 ] || exit 1
done
[ "$installed" = yes ] || {
  echo "" >&2
  if [ "$pinned" -eq 0 ]; then
    echo "Expected the offline install to finish within $tries tries; it was still pinning one package for each try when they ran out ($([ -f "$pins" ] && node -p 'JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8")).length' "$pins" || echo 0) pins made, listed in $pins)." >&2
  fi
  echo "The offline install failed. What pnpm could not find on this machine:" >&2
  grep -oE "ERR_PNPM_[A-Z_]+.*" "$scratch/install.log" | sort -u >&2 || echo "(nothing named; see $scratch/install.log)" >&2
  exit 1
}
