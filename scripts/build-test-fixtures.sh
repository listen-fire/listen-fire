#!/usr/bin/env bash
# Deletes every built test fixture and builds it again from source, one at a
# time, then prints one line per fixture. Exits non zero if any build failed.
#
# Tests read whatever built file lies on disk; they never check it against its
# source. A gate that reuses a file built before the source last built at all
# passes on code that no longer builds (release 0.18.0 did exactly that for the
# limiter tests). Run this before the tests of a gate.
#
# Fixtures are found by rule:
#  - every tracked build.mjs under a test fixture folder, run with `node`;
#  - every package.json under modules/, role-modules/ and test-modules/ with a
#    build:component script, run with pnpm; the file removed first and checked
#    after is the one the package's own `lf.component` field names. The module
#    and role module components are read by the tool's end to end tests and
#    nothing else builds them.
# And named, because it builds with cargo through its own build.mjs:
#  - role-modules/limiter-postgres (node build.mjs).
#
# A fixture whose build.mjs takes a variant (`node build.mjs asking`) builds
# the plain build and then each variant: those named in `variants_of` below, and
# for kit_models_echo the list in the bracket of its own header comment.
#
# Left out on purpose: packages/module-kit/__test__/fixtures/loaddraw. Its
# build takes a variant and an output path and is DESIGNED to print the error
# it fails with and exit 0; its tests run it themselves and leave no file.
#
# What is removed first: the untracked, git-ignored *.wasm, *.wasm.* and
# kit-report.json files under the fixture's folder (not under target or
# node_modules, which are caches the build itself checks). A path git tracks is
# never removed: the script stops instead.
#
# `--without-rust` leaves out every fixture whose build.mjs runs cargo, for a
# machine with no Rust toolchain (or no wasm32-wasip2 target). Only the tool's
# own tests read those fixtures; CI's package test jobs build in this mode.
set -euo pipefail

WITHOUT_RUST=0
case "${1:-}" in
  "") ;;
  --without-rust) WITHOUT_RUST=1 ;;
  *)
    echo "usage: $0 [--without-rust]" >&2
    exit 2
    ;;
esac

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

# Cargo's incremental cache can hand back a file built from older source.
export CARGO_INCREMENTAL=0

if command -v pnpm >/dev/null 2>&1; then
  PNPM=(pnpm)
else
  PNPM=(corepack pnpm)
fi

NAMED_NODE_FIXTURES=(
  role-modules/limiter-postgres
)

SKIPPED_FIXTURES=(
  packages/module-kit/__test__/fixtures/loaddraw
)

is_skipped() {
  local dir="$1" skipped
  for skipped in "${SKIPPED_FIXTURES[@]}"; do
    [[ "$dir" == "$skipped" ]] && return 0
  done
  return 1
}

needs_rust() {
  [[ -f "$1/build.mjs" ]] && grep -qw cargo "$1/build.mjs"
}

# The build.mjs arguments, beyond none, that a fixture's tests need built.
variants_of() {
  case "$1" in
    packages/module-kit/__test__/fixtures/keeper) echo "judge" ;;
    packages/module-kit/__test__/fixtures/role-echoes) echo "ocr-reading files-keeping" ;;
    packages/module-kit/__test__/fixtures/models-echo) echo "judge limited unlimited asking" ;;
    apps/cli/src/__test__/kit_models_echo)
      sed -n 's/^\/\/   node .*\[\([a-z|-]*\)\]$/\1/p' "$1/build.mjs" | head -n 1 | tr '|' ' '
      ;;
  esac
}

remove_built_output() {
  local dir="$1" file
  while IFS= read -r file; do
    if [[ -n "$(git ls-files -- "$file")" ]]; then
      echo "REFUSED $file is tracked by git; not removing it" >&2
      return 1
    fi
    if ! git check-ignore -q -- "$file"; then
      echo "REFUSED $file is not git-ignored; not removing it" >&2
      return 1
    fi
    rm -f -- "$file"
  done < <(find "$dir" \( -name target -o -name node_modules \) -prune -o -type f \
    \( -name '*.wasm' -o -name '*.wasm.*' -o -name kit-report.json \) -print)
}

remove_component() {
  local dir="$1" file
  file="$dir/$(component_of "$dir")" || {
    echo "REFUSED $dir has no lf.component field to name its built file" >&2
    return 1
  }
  if [[ -n "$(git ls-files -- "$file")" ]]; then
    echo "REFUSED $file is tracked by git; not removing it" >&2
    return 1
  fi
  rm -f -- "$file"
}

# Runs each command of its arguments, the commands separated by ";", and
# stops at the first that fails.
run_builds() {
  local command=()
  local word
  for word in "$@" ";"; do
    if [[ "$word" == ";" ]]; then
      "${command[@]}" || return 1
      command=()
    else
      command+=("$word")
    fi
  done
}

BUILD_DIRS=()
BUILD_KINDS=()

# The path, inside the package folder, the package's lf.component field names.
component_of() {
  node -e 'const c = require(require("path").resolve(process.argv[1], "package.json")).lf?.component; if (!c) process.exit(1); console.log(c)' "$1"
}

is_listed() {
  local dir="$1" listed
  for listed in "${BUILD_DIRS[@]}"; do
    [[ "$dir" == "$listed" ]] && return 0
  done
  return 1
}

while IFS= read -r build; do
  dir="$(dirname "$build")"
  is_skipped "$dir" && continue
  BUILD_DIRS+=("$dir")
  BUILD_KINDS+=(node)
done < <(git ls-files -co --exclude-standard -- \
  '*/__test__/*build.mjs' '*/tests/fixture/*build.mjs' | sort -u)

for dir in "${NAMED_NODE_FIXTURES[@]}"; do
  BUILD_DIRS+=("$dir")
  BUILD_KINDS+=(node)
done

while IFS= read -r manifest; do
  dir="$(dirname "$manifest")"
  if grep -q '"build:component"' "$manifest" && ! is_listed "$dir"; then
    BUILD_DIRS+=("$dir")
    BUILD_KINDS+=(pnpm)
  fi
done < <(git ls-files -co --exclude-standard -- \
  'modules/*/package.json' 'role-modules/*/package.json' 'test-modules/*/package.json' | sort -u)

if ((WITHOUT_RUST)); then
  kept_dirs=()
  kept_kinds=()
  for i in "${!BUILD_DIRS[@]}"; do
    if needs_rust "${BUILD_DIRS[$i]}"; then
      echo "skipped ${BUILD_DIRS[$i]} (its build runs cargo)"
    else
      kept_dirs+=("${BUILD_DIRS[$i]}")
      kept_kinds+=("${BUILD_KINDS[$i]}")
    fi
  done
  BUILD_DIRS=("${kept_dirs[@]}")
  BUILD_KINDS=("${kept_kinds[@]}")
fi

failed=0
log="$(mktemp)"
trap 'rm -f "$log"' EXIT

for i in "${!BUILD_DIRS[@]}"; do
  dir="${BUILD_DIRS[$i]}"
  kind="${BUILD_KINDS[$i]}"
  # A package's component is its one built file; the wasm files elsewhere in
  # its folder can be tracked sources, so only that file is removed.
  if [[ "$kind" == pnpm ]]; then
    remove=(remove_component "$dir")
  else
    remove=(remove_built_output "$dir")
  fi
  if ! "${remove[@]}" >"$log" 2>&1; then
    echo "FAILED $dir"
    tail -n 20 "$log"
    failed=$((failed + 1))
    continue
  fi
  if [[ "$kind" == pnpm ]]; then
    builds=("${PNPM[@]}" build:component)
  else
    builds=(node build.mjs)
    for variant in $(variants_of "$dir"); do
      builds+=(";" node build.mjs "$variant")
    done
  fi
  if (cd "$dir" && run_builds "${builds[@]}") >"$log" 2>&1 \
    && { [[ "$kind" != pnpm ]] || [[ -s "$dir/$(component_of "$dir")" ]]; }; then
    echo "built $dir"
  else
    echo "FAILED $dir"
    tail -n 20 "$log"
    failed=$((failed + 1))
  fi
done

if ((failed > 0)); then
  echo "$failed of ${#BUILD_DIRS[@]} fixtures failed to build" >&2
  exit 1
fi
echo "${#BUILD_DIRS[@]} fixtures built"
