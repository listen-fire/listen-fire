#!/usr/bin/env bash
# The release's verify job, for a process module: judges the npm tarball the
# test job packed, in a fresh checkout where none of the repository's packages
# is installed, so no package's code has run here before the verdict. It runs
# only git's checkout, Node, npm and tar, and these scripts.
#   1. makes npm-shrinkwrap.json from the committed pnpm-lock.yaml
#      (scripts/make-shrinkwrap.mjs --lock) and holds the list inside the file
#      to it byte for byte;
#   2. holds each install entry (lf-external*.yaml) inside the file to the
#      committed one byte for byte, and lfNode, the hosts it declares, to the
#      committed package.json's;
#   3. runs the pack check on the file (scripts/pack-module.mjs --packed);
#   4. runs the install check on it (scripts/install-matches-shrinkwrap.mjs:
#      the install listen-fire add does, npm with install scripts off, which
#      fetches the list's packages and runs none of their code), and with
#      --sha512-to appends sha512=<the file's sha512> to the file named;
#   5. keeps the file as .checked/<folder name>.tgz with its sha256 in
#      .checked/<folder name>.sha256, which scripts/publish-module.sh --checked
#      takes.
# What it cannot judge: the JavaScript inside the file. The build that makes it
# runs among the repository's installed packages, in the test job, so code run
# there can shape it.
#
#   scripts/verify-module.sh <module folder> <tarball the test job packed> [--sha512-to <file>]
#
# The install check reads the npm registry; LF_NPM_REGISTRY names another, for a
# test, as an http address on 127.0.0.1, and is refused in GitHub Actions.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
usage="usage: scripts/verify-module.sh <module folder> <tarball the test job packed> [--sha512-to <file>], for example scripts/verify-module.sh modules/wake-cloud-tasks tested/wake-cloud-tasks.tgz --sha512-to \"\$GITHUB_OUTPUT\""
[ $# -eq 2 ] || { [ $# -eq 4 ] && [ "$3" = --sha512-to ]; } || { echo "$usage" >&2; exit 2; }
sha512_to=()
[ $# -eq 2 ] || sha512_to=(--sha512-to "$4")
[ -d "$1" ] || { echo "Expected a module folder; found no folder at $1." >&2; exit 1; }
folder="$(cd "$1" && pwd)"
name="$(basename "$folder")"
[ "$folder" = "$root/modules/$name" ] && [ -f "$folder/package.json" ] || { echo "Expected a module folder with a package.json in $root/modules; found $1." >&2; exit 1; }
[ -f "$2" ] || { echo "Expected the tarball the test job packed at $2; found no such file." >&2; exit 1; }
tested="$(cd "$(dirname "$2")" && pwd)/$(basename "$2")"
read_module() { node "$root/scripts/read-module.mjs" "$folder" "$1"; }
shown() { node -p 'JSON.stringify(process.argv[1])' "$1"; }
kind="$(read_module kind)"
[ "$kind" = process ] || { echo "Expected modules/$name to be a process module, which this script verifies; it is $kind." >&2; exit 1; }
for installed in "$root/node_modules" "$folder/node_modules"; do
  [ ! -e "$installed" ] || { echo "Expected no $installed: this step installs none of the repository's packages, so that none of their code runs before its verdict. Run it in a fresh checkout." >&2; exit 1; }
done
[ ! -e "$folder/npm-shrinkwrap.json" ] || { echo "Expected no modules/$name/npm-shrinkwrap.json in the checkout: the list is made here, from pnpm-lock.yaml." >&2; exit 1; }
registry="https://registry.npmjs.org/"
lock_registry=()
if [ -n "${LF_NPM_REGISTRY:-}" ]; then
  [ -z "${GITHUB_ACTIONS:-}" ] || { echo "Expected LF_NPM_REGISTRY to be unset in GitHub Actions, where the install check reads the npm registry; found $(shown "$LF_NPM_REGISTRY")." >&2; exit 1; }
  [[ "$LF_NPM_REGISTRY" =~ ^http://127\.0\.0\.1:[0-9]+/$ ]] || { echo "Expected LF_NPM_REGISTRY to be an http address on 127.0.0.1, as http://127.0.0.1:<port>/; found $(shown "$LF_NPM_REGISTRY")." >&2; exit 1; }
  registry="$LF_NPM_REGISTRY"
  lock_registry=(--registry "$registry")
fi

scratch="$(mktemp -d "${TMPDIR:-/tmp}/lf-modules-verify-XXXXXX")"
trap 'rm -rf "$scratch"; rm -f "$folder/npm-shrinkwrap.json"' EXIT
step() { printf '\n== %s: %s\n' "$name" "$*"; }
from_file() { tar -xzOf "$tested" "package/$1" 2>/dev/null; }

step "the list, made from the committed pnpm-lock.yaml, is the one the file carries"
node "$root/scripts/make-shrinkwrap.mjs" "$folder" --lock "$root/pnpm-lock.yaml" "${lock_registry[@]+"${lock_registry[@]}"}"
from_file npm-shrinkwrap.json >"$scratch/carried.json" || { echo "Expected the tarball the test job packed to hold package/npm-shrinkwrap.json; it holds none. Nothing is kept." >&2; exit 1; }
cmp -s "$scratch/carried.json" "$folder/npm-shrinkwrap.json" || { echo "Expected the npm-shrinkwrap.json inside the tarball the test job packed to be byte for byte the one made here from the committed pnpm-lock.yaml; it differs. Nothing is kept." >&2; exit 1; }

step "the install entries and the hosts it declares are the committed ones"
for entry in "$folder"/lf-external*.yaml; do
  file="$(basename "$entry")"
  from_file "$file" >"$scratch/entry" || { echo "Expected the tarball the test job packed to hold package/$file; it holds none. Nothing is kept." >&2; exit 1; }
  cmp -s "$scratch/entry" "$entry" || { echo "Expected package/$file inside the tarball the test job packed to be byte for byte modules/$name/$file; it differs. Nothing is kept." >&2; exit 1; }
done
from_file package.json >"$scratch/package.json" || { echo "Expected the tarball the test job packed to hold package/package.json; it holds none. Nothing is kept." >&2; exit 1; }
node -e '
  const fs = require("node:fs");
  const [packed, committed] = process.argv.slice(1).map((file) => JSON.parse(fs.readFileSync(file, "utf8")).lfNode);
  if (JSON.stringify(packed) !== JSON.stringify(committed)) {
    console.error(`Expected lfNode inside the tarball the test job packed to be the committed one, ${JSON.stringify(committed)}; it is ${JSON.stringify(packed)}. Nothing is kept.`);
    process.exit(1);
  }
' "$scratch/package.json" "$folder/package.json"

step "the pack check, on the file the test job packed"
node "$root/scripts/pack-module.mjs" "$folder" "$scratch/pack-check" --packed "$tested" "${lock_registry[@]+"${lock_registry[@]}"}" >/dev/null

mkdir -p "$root/.checked"
kept="$root/.checked/$name.tgz"
record="$root/.checked/$name.sha256"
rm -f "$record"
cp "$tested" "$kept"
step "the npm tarball installs exactly the list it carries"
node "$root/scripts/install-matches-shrinkwrap.mjs" "$kept" --registry "$registry" "${sha512_to[@]+"${sha512_to[@]}"}"
printf '%s  %s\n' "$(node "$root/scripts/sha256.mjs" "$kept")" ".checked/$name.tgz" >"$record"
step "every check passed; .checked/$name.tgz is kept, recorded in .checked/$name.sha256"
