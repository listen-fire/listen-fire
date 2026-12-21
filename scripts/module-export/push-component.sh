#!/usr/bin/env bash
# Pushes one module's component, the file scripts/check-module.sh tested, to
# its registry address with `listen-fire modules publish`, and prints the line
# a maintainer adds to the modules list. It stages nothing on npm and holds no
# npm command: scripts/publish-module.sh stages the npm tarball.
#
#   GITHUB_REF_NAME=<tag> scripts/push-component.sh [--listing-to <file>] <module folder>
#
# publish.yml's push-component job runs it, with the component and record the
# verify job uploaded; by hand, scripts/publish-module.sh runs it after the
# check. It never builds: it pushes the component whose sha256 the check wrote
# to .checked/<folder name>.sha256 (its first line), or stops.
# The tag is <module folder name>-v<version in its package.json>. In GitHub
# Actions it also stops unless the tag is on a commit of the default branch
# (scripts/tag-on-default-branch.sh); elsewhere it says it did not check.
# The listen-fire that pushes is programs.json's newest, or LF_PROGRAMS:
# resolving it can download listen-fire's installer by version tag and run it
# (scripts/program.sh), and this is the one release script that resolves it.
# The registry address is publishTo in the module's package.json. LF_PUBLISH_TO,
# when set, is given instead (scripts/against-local-engine.sh publishes to a
# registry on this machine with it); it is refused in GitHub Actions, and
# elsewhere the script says, before it sends anything, where it pushes and
# what publishTo says.
# If the registry already has the version, the script reads the registry's
# file back (listen-fire add in a scratch project) and compares it with the
# tested one: the same file means an earlier attempt pushed it, and the run
# goes on; any other file stops it. A rerun after a release that pushed the
# component and then failed on npm therefore passes here.
# Once the registry is known to hold this release, it prints the line for the
# modules list; --listing-to <file> also writes that line to the file, so that
# scripts/publish-module.sh can say it again as its last lines.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
usage="usage: GITHUB_REF_NAME=<tag> scripts/push-component.sh [--listing-to <file>] <module folder>, for example GITHUB_REF_NAME=airtable-v0.14.0 scripts/push-component.sh modules/airtable"
listing_to=""
while [ $# -gt 0 ]; do
  case "$1" in
    --listing-to) [ $# -ge 2 ] || { echo "$usage" >&2; exit 2; }; listing_to="$2"; shift 2 ;;
    *) break ;;
  esac
done
[ $# -eq 1 ] || { echo "$usage" >&2; exit 2; }
[ -d "$1" ] || { echo "Expected a module folder; found no folder at $1." >&2; exit 1; }
folder="$(cd "$1" && pwd)"
name="$(basename "$folder")"
[ "$folder" = "$root/modules/$name" ] && [ -f "$folder/package.json" ] || { echo "Expected a module folder with a package.json in $root/modules; found $1." >&2; exit 1; }
source "$root/scripts/program.sh"
read_module() { node "$root/scripts/read-module.mjs" "$folder" "$1"; }

[ "$(read_module kind)" != process ] || { echo "Expected a module with a component; modules/$name is a process module, which has none (listen-fire starts it from its lf-external.yaml)." >&2; exit 1; }
version="$(read_module version)"
module="$(read_module name)"
publish_to="$(read_module publish-to)"
component="modules/$name/$(read_module component)"
# Text from outside (an address from the environment or a package.json) is shown as a JSON string, so a control character in it cannot drive the terminal.
shown() { node -p 'JSON.stringify(process.argv[1])' "$1"; }
if [ -n "${LF_PUBLISH_TO:-}" ]; then
  # Its own statement, so that a failed read stops the script with the reader's message.
  declared="$(env -u LF_PUBLISH_TO node "$root/scripts/read-module.mjs" "$folder" publish-to)"
  echo "Publishing to $(shown "$publish_to") (LF_PUBLISH_TO), not to $(shown "$declared"), which is publishTo in modules/$name/package.json." >&2
fi
tag="${GITHUB_REF_NAME:-}"
[ -n "$tag" ] || { echo "Expected GITHUB_REF_NAME to give the tag to publish, $name-v$version; found it unset. $usage" >&2; exit 1; }
[ "${tag%-v*}" = "$name" ] || { echo "Expected a tag for modules/$name, $name-v$version; found $tag, which names ${tag%-v*}." >&2; exit 1; }
[ "$tag" = "$name-v$version" ] || { echo "Expected the tag $name-v$version, since modules/$name/package.json gives version $version; found $tag." >&2; exit 1; }
if [ -n "${GITHUB_ACTIONS:-}" ]; then
  (cd "$root" && scripts/tag-on-default-branch.sh)
else
  echo "Not checked that $tag is on a commit of the default branch: that check runs only in GitHub Actions."
fi

scratch="$(mktemp -d "${TMPDIR:-/tmp}/lf-modules-push-XXXXXX")"
trap 'rm -rf "$scratch"' EXIT
step() { printf '\n== %s %s: %s\n' "$module" "$version" "$*"; }

step "the component the check tested"
record="$root/.checked/$name.sha256"
[ -f "$record" ] || { echo "Expected .checked/$name.sha256, which a passing check of modules/$name writes; found none. Run scripts/check-module.sh modules/$name first. Nothing was pushed." >&2; exit 1; }
tested="" recorded=""
{ read -r tested recorded || true; } <"$record"
[ "$recorded" = "$component" ] || { echo "Expected .checked/$name.sha256 to name $component on its first line; it names \"$recorded\". Nothing was pushed." >&2; exit 1; }
found="$(node "$root/scripts/sha256.mjs" "$root/$component")"
[ "$found" = "$tested" ] || { echo "Expected $component to be the file the check tested, $tested; found $found. Nothing was pushed." >&2; exit 1; }
echo "$component: $tested, the file the check tested"

ways_on() {
  cat >&2 <<EOF
- If an earlier run for $tag pushed the component and then failed, re-run that run's failed jobs on GitHub. The rerun keeps the files that run's verify job made, finds them in the registry, and goes on to npm.
- If that run's files have expired, run the publish workflow by hand from the tag with npm_only checked (by hand: GITHUB_REF_NAME=$tag scripts/publish-module.sh --npm-only modules/$name). npm then gets a second build of the same source, a different file from the registry's.
- Otherwise, raise version in modules/$name/package.json and push a new tag.
EOF
}

listing_line=""
say_listing() {
  cat <<EOF

$module $version is published, and it is not in the modules list yet. To list it, add this line to "versions" in the module's entry in the modules list, https://github.com/listen-fire/modules. It is the checksum of the release, which covers the module's file and its manifest.
$listing_line
Until it is listed, a project adds it by its address: listen-fire add $publish_to@$version
EOF
  [ -z "$listing_to" ] || printf '%s\n' "$listing_line" >"$listing_to"
}

# The checksum of the file the registry holds for this version and the digest of its release, read the way a project reads them: listen-fire add in a scratch project, then its lf.lock.
registry_checksum() {
  # The lock's key is the written name: a module that fills a role is role=@scope/name.
  local role written
  role="$(read_module role)"
  written="${role:+$role=}$module"
  mkdir "$scratch/read-back"
  (cd "$scratch/read-back" && "$program" init project && cd project && "$program" add "$publish_to@$version" --yes) >"$scratch/read-back.log" 2>&1 || return 1
  node -e '
    const [file, name, version] = process.argv.slice(1);
    const entry = JSON.parse(require("node:fs").readFileSync(file, "utf8")).modules?.[name];
    if (entry?.version !== version || typeof entry.checksum !== "string" || !/^sha256:[0-9a-f]{64}$/.test(entry.digest)) {
      console.error(`Expected lf.lock to pin ${name} ${version} with a checksum and a digest; found ${JSON.stringify(entry ?? null)}.`);
      process.exit(1);
    }
    console.log(`${entry.checksum} ${entry.digest}`);
  ' "$scratch/read-back/project/lf.lock" "$written" "$version" 2>>"$scratch/read-back.log"
}

cd "$root"
newest="$(node -p 'require(process.argv[1]).newest' "$root/programs.json")"
program="$(program_for "$newest")"
step "push to the registry, with listen-fire $newest"
if "$program" modules publish "modules/$name" --to "$publish_to" --json >"$scratch/publish.json"; then
  read -r address checksum digest <<<"$(node -p 'const r = JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8")); `${r.address} ${r.checksum} ${r.digest}`' "$scratch/publish.json")"
  [ "$checksum" = "$tested" ] || { echo "Expected listen-fire to publish the file the check tested, $tested; it published $checksum." >&2; exit 1; }
  echo "published $module $version to $address"
  echo "checksum $checksum, the file the check tested"
  [[ "$digest" =~ ^sha256:[0-9a-f]{64}$ ]] || { echo "Expected listen-fire modules publish --json to give digest, the checksum of the release, as sha256: and 64 lower case hex digits; found \"$digest\"." >&2; exit 1; }
  listing_line="\"$version\": \"$digest\""
  say_listing
  exit 0
fi
read_field() { node -p 'try { JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8"))[process.argv[2]] ?? "" } catch { "" }' "$scratch/publish.json" "$1"; }
error="$(read_field error)"
code="$(read_field code)"
if [ -z "$error" ]; then
  cat "$scratch/publish.json" >&2
  echo "Expected listen-fire modules publish --json to print one JSON object with an error; found the text above." >&2
  exit 1
fi
echo "$error ($code)" >&2
[ "$code" = PUBLISH_VERSION_EXISTS ] || exit 1
step "the registry already has this version: compare its file with the tested one"
if ! read_back="$(registry_checksum)"; then
  cat "$scratch/read-back.log" >&2
  echo "" >&2
  echo "The registry already has $module $version. Expected listen-fire add $publish_to@$version to give the file the registry holds and the checksum of its release, to compare the file with the tested one. It could not: either the file could not be read back, or the lock entry holds no checksum of the release (its output is above). A published version is never replaced, so this run stops." >&2
  ways_on
  exit 1
fi
read -r held held_digest <<<"$read_back"
if [ "$held" != "$tested" ]; then
  echo "" >&2
  echo "The registry already has $module $version, and its file is $held. This run's check tested $tested, so the registry's file is another build. A published version is never replaced, so this run stops." >&2
  ways_on
  exit 1
fi
echo "The registry already has $module $version, and its file is $held, the file this run's check tested. An earlier attempt of this run published it, so this run goes on to npm."
listing_line="\"$version\": \"$held_digest\""
say_listing
