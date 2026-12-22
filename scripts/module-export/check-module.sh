#!/usr/bin/env bash
# Checks one module the way a pull request does:
#   1. installs the repository's packages from pnpm-lock.yaml, checks that every installed package an engine audit override names is inside
#      that override (audit-overrides.json, scripts/audit-overrides.mjs), and checks that NOTICE equals what scripts/write-notice.mjs makes from them;
#   2. type-checks the module and runs its unit tests;
#   3. builds its component and, unless it fills a role (lf.role), its npm package, packs that package and checks it as npm would receive it
#      (a process module's package carries the list of what listen-fire add installs, made from the lock file the install and tests ran on);
#   4. checks that the newest listen-fire would publish it (--dry-run);
#   5. runs listen-fire's module tests with each release scripts/programs.mjs names; a module whose manifest marks a setting as a
#      database's address (a limiter) is run against the database LF_KIT_DATABASE_URL gives, and the check fails without one.
# A process module (no lf block, an lf-external*.yaml beside its package.json: an npm package listen-fire starts as a
# process) has no component, so its NOTICE, its component build, the dry run and the module tests are skipped, by name.
# The component and the npm tarball are fingerprinted before step 5 runs the
# module's fake, and again after it. When every check passes, it records the
# sha256 of each in .checked/<folder name>.sha256 and keeps the tarball as
# .checked/<folder name>.tgz. scripts/publish-module.sh publishes those files
# and no other build; for a process module's release the verify job judges the
# packed file again (scripts/verify-module.sh) and publishes its own copy.
#
#   scripts/check-module.sh <module folder>       for example: scripts/check-module.sh modules/airtable
#   corepack pnpm check <module folder>
#
# Each release is installed into .programs/<release> the first time. Set
# LF_PROGRAMS to a listen-fire program to use it for every release instead.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
[ $# -eq 1 ] || { echo "usage: scripts/check-module.sh <module folder>, for example scripts/check-module.sh modules/airtable" >&2; exit 2; }
[ -d "$1" ] || { echo "Expected a module folder; found no folder at $1." >&2; exit 1; }
folder="$(cd "$1" && pwd)"
name="$(basename "$folder")"
[ "$folder" = "$root/modules/$name" ] && [ -f "$folder/package.json" ] || { echo "Expected a module folder with a package.json in $root/modules; found $1." >&2; exit 1; }
source "$root/scripts/program.sh"
read_module() { node "$root/scripts/read-module.mjs" "$folder" "$1"; }
# Read from the module's own files: adapter, role or process. A folder that is none of them is refused here, by name.
kind="$(read_module kind)"
# pnpm 9 runs every dependency's install scripts when the root names no list, and a workspace package's own install scripts whatever the list
# says; the move writes the list and refuses those scripts, and this holds a repository edited later to the same.
node -e '
  const fs = require("node:fs");
  const [rootFile, moduleFile] = process.argv.slice(1);
  const own = ["preinstall", "install", "postinstall", "prepare", "preprepare", "postprepare"];
  const problems = [];
  const root = JSON.parse(fs.readFileSync(rootFile, "utf8"));
  if (!Array.isArray(root.pnpm?.onlyBuiltDependencies)) problems.push("the root package.json has no list pnpm.onlyBuiltDependencies (with none, pnpm runs every dependency'"'"'s install scripts; write [] for none)");
  for (const [file, label] of [[rootFile, "the root package.json"], [moduleFile, "its package.json"]]) {
    const scripts = JSON.parse(fs.readFileSync(file, "utf8")).scripts ?? {};
    for (const each of own) if (Object.hasOwn(scripts, each)) problems.push(`${label} has a ${each} script, which pnpm runs on install whatever the list says`);
  }
  if (problems.length > 0) { console.error(`Expected install scripts to run only for the packages pnpm.onlyBuiltDependencies names; ${problems.join("; ")}.`); process.exit(1); }
' "$root/package.json" "$folder/package.json"
# What the type check and test refusals call the module.
case "$kind" in
  process) a_kind="a process module" ;;
  *) a_kind="an adapter" ;;
esac
if [ "$kind" = process ]; then
  role=""
  component=""
else
  # The tag that publishes a module names its folder, and the program reads lf.name from the module, so the two must agree.
  lf_name="$(read_module name)"
  # A module that fills a host role is named by what it provides, not by its folder: models-anthropic is @lf/anthropic.
  role="$(read_module role)"
  if [ -n "$role" ]; then
    case "$lf_name" in
      @lf/?*) ;;
      *) echo "Expected modules/$name/package.json to give lf.name \"@lf/<name>\", as a module that fills the $role role does; found \"$lf_name\"." >&2; exit 1 ;;
    esac
  else
    [ "$lf_name" = "@lf/$name" ] || { echo "Expected modules/$name/package.json to give lf.name \"@lf/$name\"; found \"$lf_name\"." >&2; exit 1; }
  fi
  component="modules/$name/$(read_module component)"
fi
# A module that fills a role is not an npm package; an adapter that says "private": true is refused here, by name.
npm_package="$(read_module npm-package)"
record="$root/.checked/$name.sha256"
kept_tarball="$root/.checked/$name.tgz"
skipped_record="$root/.checked/$name.skipped"
rm -f "$record" "$kept_tarball" "$skipped_record"

# A process module uses no listen-fire here, so it resolves none: resolving one can download listen-fire's installer and run it.
if [ "$kind" != process ]; then
  newest="$(node -p 'require(process.argv[1]).newest' "$root/programs.json")"
  newest_program="$(program_for "$newest")"
fi

scratch="$(mktemp -d "${TMPDIR:-/tmp}/lf-modules-check-XXXXXX")"
trap 'rm -rf "$scratch"' EXIT
step() { printf '\n== %s: %s\n' "$name" "$*"; }
# Only a module that fills a role may go without a script for a step (a Rust module has none); an adapter or a process module without one is
# refused, by name. Every skip is kept in .checked/<folder name>.skipped, one line each, for the proof's last line.
skipped=""
skip() { skipped="$skipped$1"$'\n'; }

step "install"
[ -f "$root/pnpm-lock.yaml" ] || { echo "Expected pnpm-lock.yaml in $root, which fixes every package's version; found none. Run corepack pnpm install there once, and commit the file it writes." >&2; exit 1; }
# The install scripts that run are those of the packages the root package.json names in pnpm.onlyBuiltDependencies (the list is empty unless a
# module needs one built, and each is named there with its reason); no other package's install script runs.
(cd "$root" && corepack pnpm install --frozen-lockfile)

# The engine's audit overrides hold some packages to patched versions; the move copies only some into package.json, so this is what says the install
# did not put an unpatched one in (a package that only this install reaches, say). The list is the engine's, as data, with the commit it came from.
step "audit overrides"
[ -f "$root/audit-overrides.json" ] || { echo "Expected audit-overrides.json in $root, the engine's audit overrides with the commit they were taken from; found none. The move writes it." >&2; exit 1; }
node "$root/scripts/audit-overrides.mjs" check --overrides "$root/audit-overrides.json" --lock "$root/pnpm-lock.yaml" --root "$root"

if [ "$kind" = process ]; then
  step "NOTICE: skipped, a process module has no component, so it bundles no package"
  skip "NOTICE (a process module has no component, so it bundles no package: npm installs its dependencies)"
else
  step "NOTICE"
  [ -f "$root/NOTICE" ] || { echo "Expected NOTICE in $root, listing the packages this module bundles; found none. Make it with node scripts/write-notice.mjs modules/$name and commit it." >&2; exit 1; }
  # An assignment first, so a writer that fails (a module with no component.ts, say) is said to have failed, not to differ.
  made="$(node "$root/scripts/write-notice.mjs" "$folder" --stdout)" || { echo "Expected node scripts/write-notice.mjs modules/$name to make NOTICE; it failed (above)." >&2; exit 1; }
  printf '%s\n' "$made" | cmp -s - "$root/NOTICE" || { echo "Expected NOTICE to equal the output of node scripts/write-notice.mjs modules/$name, the packages the install bundles; it differs. Run that command and commit the file." >&2; exit 1; }
fi

cd "$folder"
if [ "$(read_module has-script:code:type-check)" = true ]; then
  step "type-check"
  corepack pnpm code:type-check
elif [ -n "$role" ]; then
  step "type-check: skipped, package.json has no code:type-check script (it fills the $role role)"
  skip "type-check (no code:type-check script; it fills the $role role)"
else
  echo "Expected modules/$name/package.json to have a code:type-check script, as $a_kind does; it has none, and the type check of $a_kind is never skipped." >&2
  exit 1
fi
if [ "$(read_module has-script:test)" = true ] && [ -f Cargo.toml ]; then
  # A Rust module's test script runs cargo, which reads no jest flag.
  step "unit tests"
  corepack pnpm test
elif [ "$(read_module has-script:test)" = true ]; then
  step "unit tests"
  corepack pnpm test -- --maxWorkers=2
elif [ -n "$role" ]; then
  step "unit tests: skipped, package.json has no test script (it fills the $role role)"
  skip "unit tests (no test script; it fills the $role role)"
else
  echo "Expected modules/$name/package.json to have a test script, as $a_kind does; it has none, and the unit tests of $a_kind are never skipped." >&2
  exit 1
fi
if [ "$npm_package" = true ]; then
  step "build the npm package"
  corepack pnpm build:npm
fi
if [ "$kind" = process ]; then
  step "build the component: skipped, a process module has no component"
  skip "the component build (a process module has no component: listen-fire starts it from its lf-external.yaml)"
else
  step "build the component"
  corepack pnpm build:component
  tested="$(node "$root/scripts/sha256.mjs" "$root/$component")"
  echo "$component: $tested"
fi
if [ "$npm_package" = true ]; then
  # Packed now, before modules test runs the module's fake, so the tarball holds the JavaScript the tests ran.
  step "pack the npm package and check it"
  if [ "$kind" = process ]; then
    # The list of what listen-fire add installs, fixed by this version, packed with the package, and removed again so the folder is as it was.
    # It is made from the repository's own lock file, the one the install and the tests above ran on, so a release publishes the tree its tests
    # ran on and npm chooses no version on the day. The release's gate then installs the packed file the way listen-fire add does and compares.
    node "$root/scripts/make-shrinkwrap.mjs" "$folder" --lock "$root/pnpm-lock.yaml"
    trap 'rm -rf "$scratch"; rm -f "$folder/npm-shrinkwrap.json"' EXIT
  fi
  tarball="$(node "$root/scripts/pack-module.mjs" "$folder" "$scratch/packed")"
  npm_tested="$(node "$root/scripts/sha256.mjs" "$tarball")"
  echo "$(basename "$tarball"): $npm_tested"
fi

cd "$root"
if [ "$kind" = process ]; then
  step "modules publish --dry-run: skipped, a process module publishes to no registry"
  skip "the publish dry run (modules publish --dry-run; a process module publishes to no registry)"
  step "modules test: skipped, it does not test a process module"
  skip "the kit run (modules test; it does not test a process module)"
  mkdir -p "$root/.checked"
  cp "$tarball" "$kept_tarball"
  now="$(node scripts/sha256.mjs "$kept_tarball")"
  [ "$now" = "$npm_tested" ] || { echo "Expected the npm tarball to be the one packed, $npm_tested; found $now." >&2; exit 1; }
  printf '%s  %s\n' "$npm_tested" ".checked/$name.tgz" >"$record"
  printf '%s' "$skipped" >"$skipped_record"
  step "every check passed, with skips (see .checked/$name.skipped); .checked/$name.tgz is $npm_tested, recorded in .checked/$name.sha256"
  exit 0
fi

releases="$(node scripts/programs.mjs "modules/$name")"
echo "$releases"

step "modules publish --dry-run, with listen-fire $newest"
"$newest_program" modules publish "modules/$name" --dry-run --to "$(read_module publish-to)"

# A module whose manifest marks a setting as a database's address (a limiter) is judged against a database the person gives: the kit never has a
# default one. The manifest is inside the component, so the kit says which setting that is: a run without a database ends with exit 2 and writes
# the setting's name alone in the report's coverage.databaseSetting. Only a plain name is taken; anything else counts as absent, and no sentence is read.
# The address comes from LF_KIT_DATABASE_URL; without it the step fails here, by name. It is never skipped.
database_setting() {
  node -e '
    const fs = require("node:fs");
    let report;
    try { report = JSON.parse(fs.readFileSync(process.argv[1], "utf8")); } catch { process.exit(0); }
    const setting = report?.coverage?.databaseSetting;
    if (typeof setting === "string" && /^[A-Za-z0-9_]+$/.test(setting)) console.log(setting);
  ' "$folder/kit-report.json"
}
while read -r release _ <&3; do
  step "modules test, with listen-fire $release"
  program="$(program_for "$release")"
  rm -f "$folder/kit-report.json"
  code=0
  "$program" modules test "modules/$name" || code=$?
  [ "$code" -eq 2 ] || [ "$code" -eq 0 ] || exit "$code"
  if [ "$code" -eq 2 ]; then
    setting="$(database_setting)"
    [ -n "$setting" ] || { echo "Expected listen-fire $release modules test to judge modules/$name; it ended with exit 2, the kit's own error (above)." >&2; exit 2; }
    [ -n "${LF_KIT_DATABASE_URL:-}" ] || { echo "Expected LF_KIT_DATABASE_URL to give the database the kit run of modules/$name needs (its setting $setting); found it unset. Start a throwaway Postgres and give its address, such as LF_KIT_DATABASE_URL='postgres://user:password@127.0.0.1:5432/lf_kit?sslmode=disable': the run leaves its rows there. The step is never skipped." >&2; exit 1; }
    step "modules test, with listen-fire $release, the database given as its setting $setting (LF_KIT_DATABASE_URL)"
    "$program" modules test "modules/$name" --setting "$setting=$LF_KIT_DATABASE_URL"
  fi
done 3<<<"$releases"

now="$(node scripts/sha256.mjs "$component")"
[ "$now" = "$tested" ] || { echo "Expected $component to be the file the checks tested, $tested; found $now. Something built it again." >&2; exit 1; }
mkdir -p "$root/.checked"
if [ "$npm_package" = true ]; then
  cp "$tarball" "$kept_tarball"
  now="$(node scripts/sha256.mjs "$kept_tarball")"
  [ "$now" = "$npm_tested" ] || { echo "Expected the npm tarball to be the one packed before the module tests ran, $npm_tested; found $now. Something changed it while the tests ran." >&2; exit 1; }
  printf '%s  %s\n%s  %s\n' "$tested" "$component" "$npm_tested" ".checked/$name.tgz" >"$record"
  printf '%s' "$skipped" >"$skipped_record"
  step "every check passed${skipped:+, with skips (see .checked/$name.skipped)}; $component is $tested and .checked/$name.tgz is $npm_tested, recorded in .checked/$name.sha256"
else
  printf '%s  %s\n' "$tested" "$component" >"$record"
  printf '%s' "$skipped" >"$skipped_record"
  step "every check passed${skipped:+, with skips (see .checked/$name.skipped)}; $component is $tested, recorded in .checked/$name.sha256"
fi
