#!/usr/bin/env bash
# Publishes one module from its version tag: the component to its registry
# address, then the npm tarball. Both are the files scripts/check-module.sh
# tested. Two builds of one source do not give the same file, so nothing here
# builds: without --checked, it runs the check first and publishes what the
# check built. A module that fills a role (lf.role) has no npm package.
#
#   GITHUB_REF_NAME=<tag> scripts/publish-module.sh <module folder>
#   GITHUB_REF_NAME=<tag> scripts/publish-module.sh --checked <module folder>
#   GITHUB_REF_NAME=<tag> scripts/publish-module.sh --npm-only <module folder>
#   GITHUB_REF_NAME=<tag> scripts/publish-module.sh --checked --gate-passed <sha512> <module folder>
#   GITHUB_REF_NAME=<tag> corepack pnpm release <module folder>
#
# The tag is <module folder name>-v<version in its package.json>, for example
# airtable-v0.14.0. publish.yml runs this when a maintainer pushes the tag. In
# GitHub Actions it also stops unless the tag is on a commit of the default
# branch (scripts/tag-on-default-branch.sh); elsewhere it says it did not check.
#
# --checked publishes the files a check already made in this run: the
# component and the npm tarball, whose sha256s the check wrote to
# .checked/<folder name>.sha256. It installs none of the module's packages and
# runs none of its code. publish.yml's publish job uses it, with the files the
# job before it uploaded (the verify job's, for a process module). If the registry already has the version, it compares the
# registry's file with the tested one: the same file means an earlier attempt
# published it, so it goes on to npm; any other file stops it.
# --npm-only stages the npm package and publishes nothing to the registry: for
# a tag whose component the registry already has, when staging on npm failed.
# LF_SKIP_NPM=1 publishes the component and stages nothing on npm.
# The listen-fire that publishes is programs.json's newest, or LF_PROGRAMS. It is
# resolved only to publish a component: a process module, and --npm-only, never
# resolve it, so they install and run no listen-fire.
# The registry address is publishTo in the module's package.json. LF_PUBLISH_TO,
# when set, is given instead: scripts/against-local-engine.sh uses it to publish
# to a registry on this machine.
# A published version is not yet listed. A run that finds the registry holding
# the version, by publishing it or by finding it already there, says which line
# to add to the modules list and that until then the module is added by its
# address. It says so right then, before npm, and again as its last lines.
# LF_PUBLISH_TO is refused in GitHub Actions; elsewhere the script says, before
# it sends anything, where it publishes and what publishTo says (not under
# --npm-only, which sends nothing to the registry).
# Every route that stages the npm tarball goes through this script's one `npm
# stage`, and just before it the tarball is run through
# scripts/install-matches-shrinkwrap.mjs (the install listen-fire add does,
# compared with the list the tarball carries): a tarball that fails stages
# nothing, with or without --checked and under --npm-only. One statement
# replaces the gate here: --gate-passed <sha512> says the gate passed, in an
# earlier job, for the file with that sha512 (as npm writes it, sha512-<base64>).
# publish.yml's publish job gives it, so that the job that can publish installs
# no package and runs no install check (whose npm fetches the list's packages).
# In that form, for a process module, this script runs node, git, npm (its
# --version and the one stage) and the shell's own tools (mktemp, tee, grep, cat),
# and no installer. It is accepted only
# with --checked, only in GitHub Actions, and only when the tarball's own sha512
# equals it, checked before anything is published; any other case is refused,
# never turned into a run of the gate. It is a guard against a mistake: whoever
# can edit the workflow or set GITHUB_ACTIONS can state it falsely, and that is
# the publisher's own right. Code that runs in the job that gives it, before the
# gate, could state it falsely too (by changing the file, the gate script or the
# job's output): publish.yml gives it from the verify job, a fresh checkout in
# which none of the repository's packages is installed. By hand, with no --gate-passed, the gate runs here. The gate reads the
# npm registry; LF_NPM_REGISTRY names another, for a test, as an http address
# on 127.0.0.1, and is refused in GitHub Actions. LF_OFFLINE_PROOF=1 marks a
# run that is an offline proof, which cannot reach the registry: such a run
# stages nothing (the proof sets LF_SKIP_NPM), and staging with it set is
# refused.
# A process module (no lf block, an lf-external*.yaml beside its package.json)
# has no component: nothing goes to a registry and no line is printed for the
# modules list. Its record holds the npm tarball alone, which is staged.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
usage="usage: GITHUB_REF_NAME=<tag> scripts/publish-module.sh [--checked] [--npm-only] [--gate-passed <sha512>] <module folder>, for example GITHUB_REF_NAME=airtable-v0.14.0 scripts/publish-module.sh modules/airtable"
npm_only=false
checked=false
gate_passed=""
gate_passed_given=false
while [ $# -gt 0 ]; do
  case "$1" in
    --npm-only) npm_only=true; shift ;;
    --checked) checked=true; shift ;;
    --gate-passed) [ $# -ge 2 ] || { echo "$usage" >&2; exit 2; }; gate_passed_given=true; gate_passed="$2"; shift 2 ;;
    *) break ;;
  esac
done
[ $# -eq 1 ] || { echo "$usage" >&2; exit 2; }
if [ "$gate_passed_given" = true ]; then
  [ -n "${GITHUB_ACTIONS:-}" ] || { echo "Expected --gate-passed only in GitHub Actions, where an earlier job's gate passed; found GITHUB_ACTIONS unset. By hand, leave it out and the gate runs here." >&2; exit 1; }
  [ "$checked" = true ] || { echo "Expected --gate-passed with --checked, the files an earlier job checked; found no --checked." >&2; exit 1; }
  [[ "$gate_passed" =~ ^sha512-[A-Za-z0-9+/]{86}==$ ]] || { echo "Expected --gate-passed to give a sha512 as npm writes it, sha512- and 88 base64 characters; found $(node -p 'JSON.stringify(process.argv[1])' "$gate_passed")." >&2; exit 1; }
fi
[ -d "$1" ] || { echo "Expected a module folder; found no folder at $1." >&2; exit 1; }
folder="$(cd "$1" && pwd)"
name="$(basename "$folder")"
[ "$folder" = "$root/modules/$name" ] && [ -f "$folder/package.json" ] || { echo "Expected a module folder with a package.json in $root/modules; found $1." >&2; exit 1; }
source "$root/scripts/program.sh"
read_module() { node "$root/scripts/read-module.mjs" "$folder" "$1"; }

kind="$(read_module kind)"
version="$(read_module version)"
package="$(read_module package)"
if [ "$kind" = process ]; then
  module="$package"
  publish_to=""
else
  module="$(read_module name)"
  publish_to="$(read_module publish-to)"
fi
# Text from outside (an address from the environment or a package.json) is shown as a JSON string, so a control character in it cannot drive the terminal.
shown() { node -p 'JSON.stringify(process.argv[1])' "$1"; }
# Under --npm-only nothing goes to the registry, so there is no address to announce.
if [ -n "${LF_PUBLISH_TO:-}" ] && [ "$npm_only" = false ] && [ "$kind" != process ]; then
  # Its own statement, so that a failed read stops the script with the reader's message.
  declared="$(env -u LF_PUBLISH_TO node "$root/scripts/read-module.mjs" "$folder" publish-to)"
  echo "Publishing to $(shown "$publish_to") (LF_PUBLISH_TO), not to $(shown "$declared"), which is publishTo in modules/$name/package.json." >&2
fi
# The registry the gate installs from: npm's, or, for a test, an http address on this machine's loopback.
gate_registry="https://registry.npmjs.org/"
if [ -n "${LF_NPM_REGISTRY:-}" ]; then
  [ -z "${GITHUB_ACTIONS:-}" ] || { echo "Expected LF_NPM_REGISTRY to be unset in GitHub Actions, where the gate reads the npm registry; found $(shown "$LF_NPM_REGISTRY")." >&2; exit 1; }
  [[ "$LF_NPM_REGISTRY" =~ ^http://127\.0\.0\.1:[0-9]+/$ ]] || { echo "Expected LF_NPM_REGISTRY to be an http address on 127.0.0.1, as http://127.0.0.1:<port>/; found $(shown "$LF_NPM_REGISTRY")." >&2; exit 1; }
  gate_registry="$LF_NPM_REGISTRY"
fi
component=""
[ "$kind" = process ] || component="modules/$name/$(read_module component)"
# A module that fills a role is not an npm package; an adapter that says "private": true is refused by read-module.mjs, by name.
npm_package="$(read_module npm-package)"
[ "$npm_only" = false ] || [ "$npm_package" = true ] || { echo "Expected an npm package for --npm-only; modules/$name/package.json gives lf.role, so it has none." >&2; exit 1; }
tag="${GITHUB_REF_NAME:-}"
[ -n "$tag" ] || { echo "Expected GITHUB_REF_NAME to give the tag to publish, $name-v$version; found it unset. $usage" >&2; exit 1; }
[ "${tag%-v*}" = "$name" ] || { echo "Expected a tag for modules/$name, $name-v$version; found $tag, which names ${tag%-v*}." >&2; exit 1; }
[ "$tag" = "$name-v$version" ] || { echo "Expected the tag $name-v$version, since modules/$name/package.json gives version $version; found $tag." >&2; exit 1; }
if [ -n "${GITHUB_ACTIONS:-}" ]; then
  (cd "$root" && scripts/tag-on-default-branch.sh)
else
  echo "Not checked that $tag is on a commit of the default branch: that check runs only in GitHub Actions."
fi

scratch="$(mktemp -d "${TMPDIR:-/tmp}/lf-modules-publish-XXXXXX")"
trap 'rm -rf "$scratch"' EXIT
step() { printf '\n== %s %s: %s\n' "$module" "$version" "$*"; }

record="$root/.checked/$name.sha256"
tarball="$root/.checked/$name.tgz"
if [ "$checked" = false ]; then
  step "check, which builds the files this run publishes"
  "$root/scripts/check-module.sh" "modules/$name"
fi
step "the files the check tested"
[ -f "$record" ] || { echo "Expected .checked/$name.sha256, which a passing check of modules/$name writes; found none. Run scripts/check-module.sh modules/$name, or leave out --checked." >&2; exit 1; }
tested="" recorded="" npm_tested="" npm_recorded=""
if [ "$kind" = process ]; then
  # A process module's record names its npm tarball alone.
  { read -r npm_tested npm_recorded || true; } <"$record"
else
  { read -r tested recorded || true; read -r npm_tested npm_recorded || true; } <"$record"
fi
if [ "$kind" != process ]; then
  [ "$recorded" = "$component" ] || { echo "Expected .checked/$name.sha256 to name $component on its first line; it names \"$recorded\"." >&2; exit 1; }
  found="$(node "$root/scripts/sha256.mjs" "$root/$component")"
  [ "$found" = "$tested" ] || { echo "Expected $component to be the file the check tested, $tested; found $found." >&2; exit 1; }
  echo "$component: $tested, the file the check tested"
fi
if [ "$npm_package" = true ]; then
  [ "$npm_recorded" = ".checked/$name.tgz" ] || { echo "Expected .checked/$name.sha256 to name .checked/$name.tgz on its $([ "$kind" = process ] && echo first || echo second) line; it names \"$npm_recorded\"." >&2; exit 1; }
  found="$(node "$root/scripts/sha256.mjs" "$tarball")"
  [ "$found" = "$npm_tested" ] || { echo "Expected .checked/$name.tgz to be the npm tarball the check tested, $npm_tested; found $found." >&2; exit 1; }
  if [ "$kind" != process ]; then
    mkdir "$scratch/unpacked"
    tar -xzf "$tarball" -C "$scratch/unpacked"
    in_package="$(node "$root/scripts/sha256.mjs" "$scratch/unpacked/package/${component#modules/$name/}")"
    [ "$in_package" = "$tested" ] || { echo "Expected the npm tarball to carry the component the check tested, $tested; it carries $in_package." >&2; exit 1; }
  fi
  echo ".checked/$name.tgz: $npm_tested, the tarball the check tested"
  if [ "$gate_passed_given" = true ]; then
    own_sha512="$(node -p 'const c = require("node:crypto"); `sha512-${c.createHash("sha512").update(require("node:fs").readFileSync(process.argv[1])).digest("base64")}`' "$tarball")"
    [ "$own_sha512" = "$gate_passed" ] || { echo "Expected .checked/$name.tgz to be the file the gate passed for in an earlier job, $gate_passed; its sha512 is $own_sha512. Nothing was published." >&2; exit 1; }
    echo ".checked/$name.tgz: sha512 $own_sha512, the file the gate passed for in an earlier job"
  fi
fi

ways_on() {
  cat >&2 <<EOF
- If an earlier run for $tag published the component and then failed on npm, re-run that run's failed jobs on GitHub. The rerun keeps the files that run's earlier job judged, finds them in the registry, and goes on to npm.
- If that run's files have expired, run GITHUB_REF_NAME=$tag scripts/publish-module.sh --npm-only modules/$name. npm then gets a second build of the same source, a different file from the registry's.
- Otherwise, raise version in modules/$name/package.json and push a new tag.
EOF
}

# The line a person adds to the modules list, as listen-fire gave it, once the registry is known to hold this release.
listing_line=""
say_listing() {
  [ -n "$listing_line" ] || return 0
  cat <<EOF

$module $version is published, and it is not in the modules list yet. To list it, add this line to "versions" in the module's entry in the modules list, https://github.com/listen-fire/modules. It is the checksum of the release, which covers the module's file and its manifest.
$listing_line
Until it is listed, a project adds it by its address: listen-fire add $publish_to@$version
EOF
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
if [ "$kind" = process ]; then
  echo "Nothing is published to a registry, and no line is printed for the modules list: modules/$name is a process module, which has no component (listen-fire starts it from its lf-external.yaml)."
elif [ "$npm_only" = true ]; then
  echo "Nothing is published to the registry (--npm-only). The registry's component came from an earlier build of this source; two builds of one source do not give the same file, so npm's file and the registry's differ."
else
  # Resolved only here, where a component goes to the registry: resolving it can download listen-fire's installer and run it.
  newest="$(node -p 'require(process.argv[1]).newest' "$root/programs.json")"
  program="$(program_for "$newest")"
  step "publish to the registry, with listen-fire $newest"
  if "$program" modules publish "modules/$name" --to "$publish_to" --json >"$scratch/publish.json"; then
    read -r address checksum digest <<<"$(node -p 'const r = JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8")); `${r.address} ${r.checksum} ${r.digest}`' "$scratch/publish.json")"
    [ "$checksum" = "$tested" ] || { echo "Expected listen-fire to publish the file the check tested, $tested; it published $checksum." >&2; exit 1; }
    echo "published $module $version to $address"
    echo "checksum $checksum, the file the check tested"
    [[ "$digest" =~ ^sha256:[0-9a-f]{64}$ ]] || { echo "Expected listen-fire modules publish --json to give digest, the checksum of the release, as sha256: and 64 lower case hex digits; found \"$digest\"." >&2; exit 1; }
    listing_line="\"$version\": \"$digest\""
    say_listing
  else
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
    if [ "$checked" = false ]; then
      echo "" >&2
      echo "The registry already has $module $version, and a published version is never replaced, so this run stops." >&2
      ways_on
      exit 1
    fi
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
  fi
fi

if [ "$npm_package" = false ]; then
  echo "Nothing is staged on npm: modules/$name/package.json gives lf.role, so the module has no npm package."
  say_listing
  exit 0
fi
if [ "${LF_SKIP_NPM:-}" = "1" ]; then
  echo "Nothing is staged on npm (LF_SKIP_NPM=1)."
  say_listing
  exit 0
fi

# An offline proof has no registry to read, so a run that says it is one never stages: the release is the run that reads the registry.
[ -z "${LF_OFFLINE_PROOF:-}" ] || { echo "Expected LF_OFFLINE_PROOF to be unset when a package is staged on npm; found $(shown "$LF_OFFLINE_PROOF"), which marks a run that is an offline proof, not a release." >&2; exit 1; }
if [ "$gate_passed_given" = true ]; then
  # Held to the file's own sha512 above, before anything was published; no install check runs in this job.
  step "the npm tarball installs exactly the list it carries: the gate passed for this file in an earlier job (sha512 held above)"
else
  step "the npm tarball installs exactly the list it carries"
  # The gate every route without --gate-passed passes, on the file that is staged next.
  node "$root/scripts/install-matches-shrinkwrap.mjs" "$tarball" --registry "$gate_registry"
fi
step "stage the npm tarball the check tested"
npm_version="$(npm --version)"
node -e 'const [a, b] = process.argv[1].split(".").map(Number); process.exit(a > 11 || (a === 11 && b >= 15) ? 0 : 1)' "$npm_version" ||
  { echo "Expected npm 11.15.0 or later, which has npm stage; found npm $npm_version." >&2; exit 1; }
npm_tag="$(read_module npm-tag)"
# Staged as the engine's own release stages it: no --provenance flag, because the release workflow sets npm_config_provenance and trusted publishing adds provenance itself; --ignore-scripts, because nothing in the tarball runs again.
# From the scratch folder, so that the stage reads no .npmrc or package.json of this repository (the npm --version above runs in the checkout and so
# reads the repository's own .npmrc: that is the publisher's right).
if ! (cd "$scratch" && npm stage publish "$tarball" --access public --tag "$npm_tag" --ignore-scripts) 2>&1 | tee "$scratch/stage.log"; then
  if grep -qE 'E409|409 Conflict|already staged|already exists' "$scratch/stage.log"; then
    echo "" >&2
    echo "npm already has $package $version, staged or published, so nothing was staged. A maintainer approves a staged version on npmjs.com." >&2
  fi
  exit 1
fi
echo "Staged $package $version on npm. A maintainer approves it on npmjs.com before it is published."
say_listing
