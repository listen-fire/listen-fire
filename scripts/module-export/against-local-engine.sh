#!/usr/bin/env bash
# Proves the modules here against an engine checkout on this machine, with no
# network: the engine's packages as npm would receive them (packed from the
# checkout), every module's checks (scripts/check-module.sh), its tested npm
# tarball loaded in Node, the push of its component from a version tag
# (scripts/push-component.sh) to the engine's fake registry from a copy that
# holds only the files the check tested, as publish.yml's push-component job
# does, then the npm step (scripts/publish-module.sh --checked, npm left out)
# with no listen-fire to resolve, as publish.yml's publish job runs it, the
# same tag again, and `listen-fire add` of the published address and `check` in
# a new project. The push goes to the fake registry because the script sets
# LF_PUBLISH_TO, which scripts/push-component.sh uses in place of the module's
# publishTo.
#
#   LF_PROGRAMS=<listen-fire built from the engine checkout> scripts/against-local-engine.sh <engine checkout> <tarball folder>
#
# A module that fills a host role (package.json gives lf.role, and says "private": true) has no npm package: the steps
# that load or repack an npm tarball are skipped by name, and its add is followed by naming it under core: in lf.yaml for its
# role. Whether a module is one is read from its own package.json, never from its folder's name.
# A process module (no lf block, an lf-external*.yaml beside its package.json) has no component: its npm tarball is put in the
# externals/ folder of a new project as each install entry it ships says, the project names it under core:, and
# `listen-fire connect` starts it and reads its answer. Every step it has no part in is skipped by name.
#
# The last line is always qualified (offline, against a local engine): npm staging and the other platforms' tools are not run, and the registry,
# the engine's packages and the setting values are stood in. Only a proof with the network and released packages may say a bare "every step passed".
#
# The tarball folder must be empty or missing. LF_PROGRAMS is required: the
# listen-fire to run, built from the same checkout. Nothing is fetched, so this
# machine must already hold every package that is not the engine's own: pnpm's
# store holds the packages, and pnpm's cache holds each one's list of
# versions. A package missing from either stops the install, named.
# The work happens in a new folder under $TMPDIR, removed when every step
# passes and kept, named, when one fails.
set -euo pipefail

[ $# -eq 2 ] || { echo "usage: scripts/against-local-engine.sh <engine checkout> <tarball folder>" >&2; exit 2; }
engine="$(cd "$1" && pwd)"
mkdir -p "$2"
tarballs="$(cd "$2" && pwd)"
[ -z "$(ls -A "$tarballs")" ] || { echo "$tarballs is not empty. Give an empty folder for the tarballs." >&2; exit 2; }
here="$(cd "$(dirname "$0")/.." && pwd)"
lf="${LF_PROGRAMS:-}"
[ -n "$lf" ] || { echo "Expected LF_PROGRAMS to name the listen-fire built from $engine (cargo build there writes target/debug/listen-fire); found it unset." >&2; exit 2; }
[ -x "$lf" ] || { echo "Expected LF_PROGRAMS to name a listen-fire program; found $lf, which is not a program." >&2; exit 2; }

# The tests of the move write modules from fixtures/release-template, which copy the template's two workflows; a proof on a template that has
# moved on would pass on text the tests never saw. LF_MODULE_TEMPLATE names the template repository the move was given.
fixtures="$engine/scripts/module-export/fixtures/release-template"
template_unnamed=""
if [ -z "${LF_MODULE_TEMPLATE:-}" ]; then
  template_unnamed=1
else
  for workflow in check.yml publish.yml; do
    copy="$LF_MODULE_TEMPLATE/.github/workflows/$workflow"
    [ -f "$fixtures/$workflow" ] || { echo "$fixtures/$workflow is missing: the fixtures must hold the template's $workflow." >&2; exit 2; }
    [ -f "$copy" ] || { echo "$copy is missing: LF_MODULE_TEMPLATE must name the template repository." >&2; exit 2; }
    cmp -s "$fixtures/$workflow" "$copy" || { echo "$workflow differs between the fixtures ($fixtures/$workflow) and the template ($copy): either the fixtures or the template copy is old. Copy the template's file into the fixtures (and change the commit in the fixtures' README.md), or bring the template copy up to date." >&2; exit 2; }
  done
  echo "the fixtures of the move's tests equal the template's check.yml and publish.yml"
fi

# The engine's packages a module installs, packed in dependency order.
PACKAGES=(handbook movement-lang engine-contracts module-runtime movement-engine module-kit fake-channels)
# A module may also depend on another of the engine's packages (a role module on anthropic and model-providers, say); each one a module here
# names, and each of theirs, is packed too, after the ones above and ahead of what depends on it. The registry has none of them offline.
# Read into a variable first: a failure of node inside a process substitution would be dropped, and the module would then resolve an engine package from the store.
extras="$(node -e '
  const fs = require("node:fs");
  const path = require("node:path");
  const [engine, here, ...packed] = process.argv.slice(1);
  const read = (dir) => JSON.parse(fs.readFileSync(path.join(dir, "package.json"), "utf8"));
  const byName = new Map(fs.readdirSync(path.join(engine, "packages")).filter((dir) => fs.existsSync(path.join(engine, "packages", dir, "package.json"))).map((dir) => [read(path.join(engine, "packages", dir)).name, dir]));
  const namesIn = (pkg) => Object.keys({ ...pkg.dependencies, ...pkg.devDependencies, ...pkg.peerDependencies, ...pkg.optionalDependencies }).filter((name) => byName.has(name));
  const have = new Set(packed);
  const order = [];
  const visit = (dir) => {
    if (have.has(dir)) return;
    have.add(dir);
    for (const name of namesIn(read(path.join(engine, "packages", dir)))) visit(byName.get(name));
    order.push(dir);
  };
  for (const dir of fs.readdirSync(path.join(here, "modules"))) {
    for (const name of namesIn(read(path.join(here, "modules", dir)))) visit(byName.get(name));
  }
  for (const dir of order) console.log(dir);
' "$engine" "$here" "${PACKAGES[@]}")"
while IFS= read -r extra; do [ -z "$extra" ] || PACKAGES+=("$extra"); done <<<"$extras"
echo "the engine's packages to pack, in order: ${PACKAGES[*]}"

scratch="$(mktemp -d "${TMPDIR:-/tmp}/lf-modules-proof-XXXXXX")"
registry_pid=""
finish() {
  status=$?
  [ -n "$registry_pid" ] && kill "$registry_pid" 2>/dev/null || true
  if [ "$status" -eq 0 ]; then
    rm -rf "$scratch"
  else
    echo "" >&2
    echo "FAILED. The work is kept in $scratch" >&2
  fi
}
trap finish EXIT

step() { printf '\n== %s\n' "$*"; }
# What the proof skipped or stood in for, one line each. Each is printed where it happens, and all are named again in the last line:
# that line says "every step passed, offline against a local engine ..." and then names each of them.
skips="$scratch/skips.txt"
stand_ins="$scratch/stand-ins.txt"
: >"$skips"
: >"$stand_ins"
skip() { echo "skipped: $1"; echo "$1" >>"$skips"; }
stood_in() { echo "stood in for: $1"; echo "$1" >>"$stand_ins"; }
[ -z "$template_unnamed" ] || skip "release-template: LF_MODULE_TEMPLATE named no template, so the fixtures of the move's tests were not compared with the template's workflows"
# What the packing left in the engine checkout: nothing, or each path changed.
# Paths already changed before the first pack (untracked build output, say) are the caller's, not the packing's.
engine_before="$(git -C "$engine" status --short | sort)"
engine_changes() { comm -13 <(printf '%s\n' "$engine_before") <(git -C "$engine" status --short | sort); }
# A field of a module's package.json in the copy, the folder given as an argument.
read_module() { node "$scratch/repo/scripts/read-module.mjs" "$scratch/repo/modules/$1" "$2"; }

step "1. pack the engine's packages from $engine"
overrides="{}"
packed=()
for dir in "${PACKAGES[@]}"; do
  (cd "$engine/packages/$dir" && corepack pnpm pack --pack-destination "$tarballs" >"$scratch/pack-$dir.log" 2>&1) || {
    tail -20 "$scratch/pack-$dir.log" >&2
    echo "Packing packages/$dir failed. Its output is in $scratch/pack-$dir.log" >&2
    changed="$(engine_changes)"
    if [ -z "$changed" ]; then
      echo "The engine checkout is unchanged." >&2
    else
      echo "The failed pack left the engine checkout changed; restore these paths there (git checkout, and delete what is new):" >&2
      echo "$changed" >&2
    fi
    exit 1
  }
  changed="$(engine_changes)"
  [ -z "$changed" ] || { echo "Expected packing packages/$dir to leave the engine checkout unchanged; found these paths changed:" >&2; echo "$changed" >&2; exit 1; }
  name="$(node -p 'require(process.argv[1]).name' "$engine/packages/$dir/package.json")"
  version="$(node -p 'require(process.argv[1]).version' "$engine/packages/$dir/package.json")"
  tarball="$tarballs/$(echo "${name#@}" | tr / -)-$version.tgz"
  [ -f "$tarball" ] || { echo "Expected packing packages/$dir to make $tarball; found no such file." >&2; exit 1; }
  echo "$name $version  $tarball"
  packed+=("$name@$version")
  overrides="$(node -e 'const o = JSON.parse(process.argv[1]); o[process.argv[2]] = `file:${process.argv[3]}`; console.log(JSON.stringify(o))' "$overrides" "$name" "$tarball")"
done

# Each package the checkout packs against the range every module declares for it: the file: override below would hide a mismatch.
node "$here/scripts/offline-pins.mjs" packed --modules "$here/modules" --engine "$engine" "${packed[@]}"

step "2. copy the modules to $scratch/repo, each @listen-fire package pointed at its tarball"
mkdir "$scratch/repo"
(cd "$here" && tar -c --exclude node_modules --exclude dist --exclude kit-report.json --exclude .programs --exclude .checked .) | tar -x -C "$scratch/repo"
node -e '
  const fs = require("node:fs");
  const [file, given] = process.argv.slice(1);
  const root = JSON.parse(fs.readFileSync(file, "utf8"));
  root.pnpm = { ...root.pnpm, overrides: { ...root.pnpm?.overrides, ...JSON.parse(given) } };
  fs.writeFileSync(file, `${JSON.stringify(root, null, 2)}\n`);
' "$scratch/repo/package.json" "$overrides"
node -p 'JSON.stringify(require(process.argv[1]).pnpm.overrides, null, 2)' "$scratch/repo/package.json"

# Without a lock file, pnpm picks the newest version its cached metadata names, and the store may hold only the older one the engine's own lock file chose.
# A package the install names as missing is pinned (scripts/offline-pins.mjs) to the version the engine's lock file holds, and only when that version
# satisfies the range the declaring package gives; otherwise the proof stops, naming the range. Every pin is printed and counted in the last line.
pins="$scratch/pins.json"
if [ -n "${LF_ENGINE_LOCK:-}" ]; then
  [ -f "$LF_ENGINE_LOCK" ] || { echo "Expected LF_ENGINE_LOCK to name a lock file; found $LF_ENGINE_LOCK, which is not one." >&2; exit 2; }
  export LF_ENGINE_LOCK
  stood_in "the holds and pins read the lock file $LF_ENGINE_LOCK ($(node "$here/scripts/sha256.mjs" "$LF_ENGINE_LOCK"), said to be from another commit of the engine, not checked) in place of the checkout's own"
fi
step "3. install, offline"
"$here/scripts/offline-install.sh" "$scratch/repo" "$engine" "$pins" "$scratch"

# Every hold and pin by name, in a file that stays beside the tarballs: the log scrolls past them, and the scratch folder is removed when the proof passes.
pins_file="$tarballs/offline-pins.txt"
node "$here/scripts/offline-pins.mjs" list --pins "$pins" --out "$pins_file"

# After the install, not before: whatever put a version in (the lock, a hold, a pin, a fresh resolution), every installed package that any of the
# engine's audit overrides names must be inside that override. The written repository's own check does the same from audit-overrides.json.
step "3. the audit overrides of $engine/package.json, against what was installed"
node "$here/scripts/audit-overrides.mjs" check --overrides "$engine/package.json" --lock "$scratch/repo/pnpm-lock.yaml" --root "$scratch/repo" --pins "$pins"

step "3. the engine's packages as installed"
node "$here/scripts/offline-pins.mjs" installed --modules "$scratch/repo/modules" --engine "$engine" "${packed[@]}"

# listen-fire finds bundled modules beside its own binary; an empty folder
# keeps them from standing in for the module built here.
mkdir "$scratch/no-bundled-modules"
export LF_MODULES_DIR="$scratch/no-bundled-modules"
export LF_CACHE_DIR="$scratch/cache"
export LF_PROGRAMS="$lf"
# The checks install again from the lock file step 3 wrote; that must not reach the network either.
export npm_config_offline=true
# A process module's check makes its npm-shrinkwrap.json from the install's lock file; here the engine's packages in that lock are the tarballs
# packed above, which scripts/make-shrinkwrap.mjs may stand in for the registry's only when it is told this is the offline proof.
export LF_OFFLINE_PROOF=1

modules=()
for dir in "$scratch/repo/modules"/*/; do modules+=("$(basename "$dir")"); done

# Made up values for the settings an install entry does not mark optional; a setting named here for the first time is added to the table.
# Optional settings named in the second table are given too, so that no address of a real vendor is ever configured: a closed port on
# this machine stands in for each vendor address, and credentials are given so no environment's own are looked for.
PROCESS_SETTINGS='{"bucket":"proof-bucket","region":"eu-west-1","vendor":"gemini","project":"proof-project","location":"eu","processor_id":"proof-processor","queue":"projects/proof/locations/europe-west1/queues/proof","job":"projects/proof/locations/europe-west1/jobs/proof","invoker_service_account":"proof@proof.iam.gserviceaccount.com"}'
PROCESS_OPTIONAL_SETTINGS='{"endpoint":"http://127.0.0.1:9","base_url":"http://127.0.0.1:9","storage_url":"http://127.0.0.1:9","api_key":"proof-api-key-not-real","access_key_id":"AKIAPROOFPROOFPROOF","secret_access_key":"proof-secret-not-real"}'

# A process module's npm tarball, put in a new project's externals/<name>/ as each install entry it ships says, named under core:,
# and connected: `listen-fire connect` starts the module from the entry's command and reads its manifest answer.
prove_process() {
  local module="$1" package unpacked project entry_file entry slot dir core_lines="" settings said
  package="$(read_module "$module" package)"
  unpacked="$scratch/npm-$module"
  mkdir "$unpacked"
  tar -xzf "$scratch/repo/.checked/$module.tgz" -C "$unpacked"
  [ -f "$unpacked/package/npm-shrinkwrap.json" ] || { echo "Expected the npm tarball of $module to carry npm-shrinkwrap.json; it carries none." >&2; exit 1; }
  stood_in "$module: npm-shrinkwrap.json: scripts/make-shrinkwrap.mjs --lock made it from the offline install's pnpm-lock.yaml (with this proof's holds and pins, peers included), the checksum of each engine package is that of the tarball packed from the checkout, and the tree is laid out by that script; a release makes it the same way from the repository's own lock file, and the gate against the real registry (scripts/install-matches-shrinkwrap.mjs, which installs the tarball the way listen-fire add does and compares it with the list) was not run"
  # npm reads the file as one tree, peers included: no network, and none of this machine user's npm settings (a scratch home, cache and config).
  # It shows only that the file is consistent with itself: nothing is installed, so it proves nothing about what an install gives.
  mkdir -p "$scratch/npm-home"
  (cd "$unpacked/package" && HOME="$scratch/npm-home" npm_config_userconfig="$scratch/npm-home/npmrc" npm_config_globalconfig="$scratch/npm-home/npmrc-global" npm_config_cache="$scratch/npm-home/cache" npm_config_offline=true npm ls --package-lock-only --omit=dev --all >"$scratch/npm-ls-$module.log" 2>&1) || { cat "$scratch/npm-ls-$module.log" >&2; echo "Expected npm ls --package-lock-only to read the npm-shrinkwrap.json of $module, peers included, as a consistent tree; it did not (above)." >&2; exit 1; }
  echo "npm ls --package-lock-only reads the npm-shrinkwrap.json of $module as one consistent tree, peers included ($(node -p 'const p = require(process.argv[1]).packages; const e = Object.values(p).slice(1); `${e.length} packages, ${e.filter((x) => x.peer).length} of them peers`' "$unpacked/package/npm-shrinkwrap.json")): the file agrees with itself; npm installed nothing, so this proves no install"
  project="$scratch/process-$module"
  mkdir "$project"
  (cd "$project" && "$lf" init proj)
  project="$project/proj"
  local entries=()
  for entry_file in "$unpacked/package"/lf-external*.yaml; do [ -f "$entry_file" ] && entries+=("$entry_file"); done
  [ "${#entries[@]}" -gt 0 ] || { echo "Expected the npm tarball of $module to carry its install entries, lf-external*.yaml; it carries none. Add them to \"files\" in modules/$module/package.json." >&2; exit 1; }
  for entry_file in "${entries[@]}"; do
    entry="$(sed -n 's/^name:[[:space:]]*\([a-z0-9_]*\)[[:space:]]*$/\1/p' "$entry_file")"
    slot="$(sed -n 's/^slot:[[:space:]]*\([a-z]*\)[[:space:]]*$/\1/p' "$entry_file")"
    [ -n "$entry" ] && [ -n "$slot" ] || { echo "Expected $(basename "$entry_file") of $module to give a top-level name: and slot:, each one word; it does not." >&2; exit 1; }
    dir="$project/externals/$entry"
    mkdir -p "$dir/node_modules/$(dirname "$package")"
    cp -R "$unpacked/package" "$dir/node_modules/$package"
    # Each dependency and peer dependency, linked from the module's own install, as npm install would provide them.
    node -e '
      const fs = require("node:fs");
      const path = require("node:path");
      const [installedPackage, into, from] = process.argv.slice(1);
      const packed = JSON.parse(fs.readFileSync(path.join(installedPackage, "package.json"), "utf8"));
      for (const name of Object.keys({ ...packed.dependencies, ...packed.peerDependencies })) {
        const link = path.join(into, "node_modules", name);
        fs.mkdirSync(path.dirname(link), { recursive: true });
        fs.symlinkSync(fs.realpathSync(path.join(from, "node_modules", name)), link);
      }
    ' "$dir/node_modules/$package" "$dir" "$scratch/repo/modules/$module"
    stood_in "$module: npm install of $package into externals/$entry/ (offline, the tarball the check tested is unpacked there and each dependency and peer linked from the proof's own install)"
    cp "$entry_file" "$dir/lf-external.yaml"
    echo "externals/$entry/: lf-external.yaml ($(basename "$entry_file") of the tarball) and node_modules/$package"
    core_lines="$core_lines  $slot: $entry"$'\n'
  done
  printf 'core:\n%s' "$core_lines" >>"$project/lf.yaml"
  for entry_file in "${entries[@]}"; do
    entry="$(sed -n 's/^name:[[:space:]]*\([a-z0-9_]*\)[[:space:]]*$/\1/p' "$entry_file")"
    slot="$(sed -n 's/^slot:[[:space:]]*\([a-z]*\)[[:space:]]*$/\1/p' "$entry_file")"
    settings="$(node -e '
      const fs = require("node:fs");
      const [file, made, optional] = process.argv.slice(1);
      const madeUp = JSON.parse(made);
      const always = JSON.parse(optional);
      const lines = fs.readFileSync(file, "utf8").split("\n").filter((line) => /^\s*-\s*\{\s*name:/.test(line));
      if (lines.length === 0 && /^settings:/m.test(fs.readFileSync(file, "utf8"))) { console.error(`Expected the settings of ${file} as lines of the form "  - { name: <name>, ... }"; found none.`); process.exit(1); }
      for (const line of lines) {
        const name = /name:\s*([a-z0-9_]+)/.exec(line)[1];
        const isOptional = /optional:\s*true/.test(line);
        if (!isOptional && !Object.hasOwn(madeUp, name)) { console.error(`Expected the proof to hold a made up value for the setting ${name} of ${file}; it holds none: add it to PROCESS_SETTINGS in scripts/against-local-engine.sh.`); process.exit(1); }
        const value = isOptional ? always[name] : madeUp[name];
        if (value !== undefined) console.log(`${name}=${value}`);
      }
    ' "$entry_file" "$PROCESS_SETTINGS" "$PROCESS_OPTIONAL_SETTINGS")"
    local given=()
    while IFS= read -r setting; do [ -z "$setting" ] || given+=(--setting "$setting"); done <<<"$settings"
    step "5. $module: listen-fire connect $entry starts the module from externals/$entry/lf-external.yaml and reads its answer"
    said="$(cd "$project" && "$lf" connect "$entry" --yes ${given[@]+"${given[@]}"} 2>&1)" || { echo "$said" >&2; echo "Expected listen-fire connect $entry to start $module and connect it; it failed (above)." >&2; exit 1; }
    echo "$said"
    grep -qxF "$entry answered as a $slot module" <<<"$said" || { echo "Expected listen-fire connect $entry to say \"$entry answered as a $slot module\", the line it prints once the started process answered its manifest; it did not." >&2; exit 1; }
    echo "listen-fire started $entry (the $slot slot) from its install entry's command, and the process answered its manifest"
  done
}

for module in "${modules[@]}"; do
  kind="$(read_module "$module" kind)"
  # The move leaves NOTICE out, because it needs an install; a repository that already has one is checked as it is. A process module bundles nothing.
  if [ ! -f "$scratch/repo/NOTICE" ] && [ "$kind" != process ]; then
    echo "NOTICE: none in the folder, so it is made now with scripts/write-notice.mjs; check-module.sh then compares it with the script's output."
    (cd "$scratch/repo" && node scripts/write-notice.mjs "modules/$module")
  fi
  step "4. $module: scripts/check-module.sh modules/$module"
  (cd "$scratch/repo" && scripts/check-module.sh "modules/$module")
  [ -f "$scratch/repo/.checked/$module.skipped" ] || { echo "Expected scripts/check-module.sh to leave .checked/$module.skipped, the list of what it skipped (empty when nothing); found no such file." >&2; exit 1; }
  while IFS= read -r line; do [ -z "$line" ] || skip "$module: $line"; done <"$scratch/repo/.checked/$module.skipped"
  # An assignment, so a refusal of the module (an adapter that says private) stops the proof; in a condition it would not.
  npm_package="$(read_module "$module" npm-package)"
  if [ "$kind" = process ]; then
    step "5. $module: a process module: its npm tarball in a new project's externals/, as its install entries say"
    prove_process "$module"
    continue
  fi
  if [ "$npm_package" = false ]; then
    step "5. $module: it fills a role, so it has no npm package: step skipped"
    skip "$module: the npm build, pack, load in Node and repack (it fills a role, so it has no npm package)"
    continue
  fi
  step "5. $module: the npm tarball the check tested loads in Node"
  mkdir "$scratch/npm-$module"
  tar -xzf "$scratch/repo/.checked/$module.tgz" -C "$scratch/npm-$module"
  # Each dependency and peer dependency, linked from the module's own install, as an installer would provide them.
  node -e '
    const fs = require("node:fs");
    const path = require("node:path");
    const [unpacked, installed] = process.argv.slice(1);
    const packed = JSON.parse(fs.readFileSync(path.join(unpacked, "package.json"), "utf8"));
    for (const name of Object.keys({ ...packed.dependencies, ...packed.peerDependencies })) {
      const link = path.join(unpacked, "..", "node_modules", name);
      fs.mkdirSync(path.dirname(link), { recursive: true });
      fs.symlinkSync(fs.realpathSync(path.join(installed, "node_modules", name)), link);
    }
    const loaded = require(unpacked);
    const entry = loaded.default;
    if (entry === undefined || typeof entry !== "object") throw new Error(`${packed.name} loaded, and exports no default module`);
    console.log(`${packed.name} ${packed.version} loads from ${packed.main}: ${Object.keys(loaded).length} exports`);
  ' "$scratch/npm-$module/package" "$scratch/repo/modules/$module"
done

step "6. start the engine's fake registry"
password="$(node -p 'require("node:crypto").randomBytes(16).toString("hex")')"
(cd "$engine/apps/cli" && LF_FAKE_REGISTRY_PUSH_PASSWORD="$password" exec node --require tsx/cjs src/__test__/fake_registry_serve.ts >"$scratch/registry.log" 2>&1) &
registry_pid=$!
address=""
for _ in $(seq 1 150); do
  address="$(sed -n 's/^listening //p' "$scratch/registry.log")"
  [ -n "$address" ] && break
  kill -0 "$registry_pid" 2>/dev/null || { cat "$scratch/registry.log" >&2; echo "The fake registry ended before it listened." >&2; exit 1; }
  sleep 0.2
done
[ -n "$address" ] || { cat "$scratch/registry.log" >&2; echo "The fake registry did not listen within 30 seconds." >&2; exit 1; }
echo "listening $address"
port="${address##*:}"
export "LF_REGISTRY_TOKEN_127_0_0_1___$port=$password"

for module in "${modules[@]}"; do
  version="$(read_module "$module" version)"
  if [ "$(read_module "$module" kind)" = process ]; then
    # publish.yml's publish job for a process module: a fresh checkout and the tarball its check job uploaded, staged on npm and nothing else.
    step "6. $module: a tag for another version, or for another module, is refused"
    for case in "$module-v0.0.0-wrong|Expected the tag $module-v$version" "not-$module-v$version|Expected a tag for modules/$module"; do
      wrong="${case%%|*}"
      said="${case#*|}"
      if (cd "$scratch/repo" && GITHUB_REF_NAME="$wrong" LF_SKIP_NPM=1 scripts/publish-module.sh "modules/$module") 2>"$scratch/wrong-tag.err"; then
        echo "Expected scripts/publish-module.sh to refuse the tag $wrong; it went on." >&2
        exit 1
      fi
      grep -qF "$said" "$scratch/wrong-tag.err" || { cat "$scratch/wrong-tag.err" >&2; echo "Expected the refusal of the tag $wrong to say \"$said\"; it did not." >&2; exit 1; }
      cat "$scratch/wrong-tag.err"
    done
    step "6. $module: the verify job's judge reads the packed file: every file in it is a committed file, the list made again here or built output, and its package.json is the committed one"
    # The folder is the checkout the file was packed from (its dist/ holds the build), so this is the judge on a file a real pnpm pack made.
    (cd "$scratch/repo" && trap 'rm -f "modules/$module/npm-shrinkwrap.json"' EXIT && node scripts/make-shrinkwrap.mjs "modules/$module" --lock pnpm-lock.yaml && node scripts/judge-packed.mjs "modules/$module" ".checked/$module.tgz" --list "modules/$module/npm-shrinkwrap.json")
    job="$scratch/publish-job-$module"
    mkdir "$job"
    (cd "$here" && tar -c --exclude node_modules --exclude dist --exclude kit-report.json --exclude .programs --exclude .checked .) | tar -x -C "$job"
    cp -R "$scratch/repo/.checked" "$job/.checked"
    step "6. $module: the checked tarball from the tag $module-v$version, npm left out: nothing goes to a registry"
    (cd "$job" && GITHUB_REF_NAME="$module-v$version" LF_SKIP_NPM=1 scripts/publish-module.sh --checked "modules/$module") | tee "$scratch/published.out"
    grep -qF "Nothing is published to a registry, and no line is printed for the modules list" "$scratch/published.out" || { echo "Expected the publish of a process module to say nothing is published to a registry; it did not." >&2; exit 1; }
    ! grep -q "^\"$version\": \"sha256:" "$scratch/published.out" || { echo "Expected no line for the modules list from the publish of a process module; it printed one." >&2; exit 1; }
    skip "$module: the publish to the fake registry, its rerun, another build refused, the line for the modules list, and add and check in a new project (a process module has no component: listen-fire starts it from its install entry)"
    continue
  fi
  name="$(read_module "$module" name)"
  component="modules/$module/$(read_module "$module" component)"
  # The module's publishTo is its real address, read before LF_PUBLISH_TO is set (an earlier module's value is still exported);
  # the publish scripts publish to the fake registry instead.
  own_address="$(unset LF_PUBLISH_TO; read_module "$module" publish-to)"
  export LF_PUBLISH_TO="$address/listen-fire/modules/$module"
  read -r tested _ <"$scratch/repo/.checked/$module.sha256"
  npm_package="$(read_module "$module" npm-package)"
  role="$(read_module "$module" role)"
  # The name a lock and a command give a module: a module that fills a role is written role=@scope/name.
  written="${role:+$role=}$name"
  step "6. $module: a tag for another version, or for another module, is refused"
  for case in "$module-v0.0.0-wrong|Expected the tag $module-v$version" "not-$module-v$version|Expected a tag for modules/$module"; do
    wrong="${case%%|*}"
    said="${case#*|}"
    if (cd "$scratch/repo" && GITHUB_REF_NAME="$wrong" LF_SKIP_NPM=1 scripts/publish-module.sh "modules/$module") 2>"$scratch/wrong-tag.err"; then
      echo "Expected scripts/publish-module.sh to refuse the tag $wrong; it published." >&2
      exit 1
    fi
    grep -qF "$said" "$scratch/wrong-tag.err" || { cat "$scratch/wrong-tag.err" >&2; echo "Expected the refusal of the tag $wrong to say \"$said\"; it did not." >&2; exit 1; }
    cat "$scratch/wrong-tag.err"
  done
  # publish.yml's publish job: a fresh checkout, nothing installed, and only the files its check job uploaded.
  job="$scratch/publish-job-$module"
  mkdir "$job"
  (cd "$here" && tar -c --exclude node_modules --exclude dist --exclude kit-report.json --exclude .programs --exclude .checked .) | tar -x -C "$job"
  cp -R "$scratch/repo/.checked" "$job/.checked"
  mkdir "$job/modules/$module/dist"
  cp "$scratch/repo/$component" "$job/$component"
  [ ! -e "$job/node_modules" ] || { echo "Expected no node_modules in $job, as in the publish job; found one." >&2; exit 1; }
  step "6. $module: push the checked component from the tag $module-v$version to the fake registry, as the push-component job does"
  (cd "$job" && GITHUB_REF_NAME="$module-v$version" scripts/push-component.sh "modules/$module") | tee "$scratch/published.out"
  step "6. $module: the npm step as the publish job runs it, npm left out, with no listen-fire to resolve"
  # A program that does not exist: the npm step must never resolve listen-fire, so naming none it could run makes any attempt fail.
  (cd "$job" && GITHUB_REF_NAME="$module-v$version" LF_SKIP_NPM=1 LF_PROGRAMS="$scratch/no-listen-fire-here" scripts/publish-module.sh --checked "modules/$module") | tee -a "$scratch/published.out"
  listed="$(sed -n "s/^\"$version\": \"\(sha256:[0-9a-f]\{64\}\)\"\$/\1/p" "$scratch/published.out" | sort -u)"
  [ -n "$listed" ] || { echo "Expected the publish to end with the line to add to the modules list, \"$version\": \"sha256:…\"; found none." >&2; exit 1; }
  # LF_SKIP_NPM ends the run at "Nothing is staged on npm", so that line stands for the npm step's start: the line for the list must come before it, or a failing npm step would leave the person without it.
  listed_at="$(grep -n "^\"$version\": \"sha256:" "$scratch/published.out" | head -1 | cut -d: -f1)"
  npm_at="$(grep -n "^Nothing is staged on npm" "$scratch/published.out" | head -1 | cut -d: -f1)"
  { [ -n "$listed_at" ] && [ -n "$npm_at" ] && [ "$listed_at" -lt "$npm_at" ]; } || { cat "$scratch/published.out" >&2; echo "Expected the line for the modules list before the npm step's first line, at output line $npm_at; found it first at line \"$listed_at\"." >&2; exit 1; }
  if [ "$npm_package" = true ]; then
    echo "the line for the modules list comes before the npm step, at output line $listed_at"
  else
    echo "the line for the modules list comes before the line that says nothing is staged on npm (there is no npm step for a role module), at output line $listed_at"
  fi
  grep -qF "Until it is listed, a project adds it by its address: listen-fire add $LF_PUBLISH_TO@$version" "$scratch/published.out" || { echo "Expected the publish to say that until it is listed, the module is added by its address; it did not." >&2; exit 1; }
  step "6. $module: the same tag again, as a rerun of the same run, finds the tested file in the registry and goes on to npm"
  (cd "$job" && GITHUB_REF_NAME="$module-v$version" scripts/push-component.sh "modules/$module") >"$scratch/again.out" 2>&1 || { cat "$scratch/again.out" >&2; echo "Expected the same tag again, with the same checked files, to go on to npm; it stopped." >&2; exit 1; }
  grep -qF "the file this run's check tested. An earlier attempt of this run published it" "$scratch/again.out" || { cat "$scratch/again.out" >&2; echo "Expected the same tag again to say the registry holds the file this run's check tested; it did not." >&2; exit 1; }
  tail -3 "$scratch/again.out"
  listed_again="$(sed -n "s/^\"$version\": \"\(sha256:[0-9a-f]\{64\}\)\"\$/\1/p" "$scratch/again.out" | sort -u)"
  [ "$listed_again" = "$listed" ] || { cat "$scratch/again.out" >&2; echo "Expected the rerun to print the same line for the modules list as the first run, \"$version\": \"$listed\"; it printed \"$listed_again\"." >&2; exit 1; }
  echo "the rerun prints the line the first run printed, $listed_again"
  step "6. $module: LF_PUBLISH_TO is refused in GitHub Actions, and announced outside it"
  if (cd "$job" && GITHUB_ACTIONS=true node scripts/read-module.mjs "modules/$module" publish-to) >"$scratch/refused.out" 2>"$scratch/refused.err"; then
    echo "Expected read-module.mjs to refuse LF_PUBLISH_TO in GitHub Actions; it printed $(cat "$scratch/refused.out")." >&2
    exit 1
  fi
  grep -qF "Expected no LF_PUBLISH_TO in GitHub Actions" "$scratch/refused.err" || { cat "$scratch/refused.err" >&2; echo "Expected the refusal to say that GitHub Actions takes no LF_PUBLISH_TO; it did not." >&2; exit 1; }
  grep -qF "Publishing to \"$LF_PUBLISH_TO\" (LF_PUBLISH_TO), not to \"$own_address\"" "$scratch/again.out" || { cat "$scratch/again.out" >&2; echo "Expected a publish with LF_PUBLISH_TO set, outside GitHub Actions, to say where it publishes and what publishTo says; it did not." >&2; exit 1; }
  echo "a publish with LF_PUBLISH_TO set says where it publishes and what publishTo says"
  step "6. $module: the same tag again, from another build, stops"
  other="$scratch/publish-other-$module"
  cp -R "$job" "$other"
  # A second build differs from the first in a few bytes and is still a
  # component, so the stand-in is the same file with one empty custom section
  # added (id 0, 6 bytes: a 5 letter name, no data). Plain text added to the
  # end is not a component, and publish refuses that before it asks the registry.
  printf '\000\006\005other' >>"$other/$component"
  rebuilt="$(node "$here/scripts/sha256.mjs" "$other/$component")"
  # The push reads the component and the first line of the record; a role module's record holds that line alone.
  if [ "$npm_package" = false ]; then
    printf '%s  %s\n' "$rebuilt" "$component" >"$other/.checked/$module.sha256"
  else
    printf '%s  %s\n%s\n' "$rebuilt" "$component" "$(sed -n 2p "$other/.checked/$module.sha256")" >"$other/.checked/$module.sha256.new"
    mv "$other/.checked/$module.sha256.new" "$other/.checked/$module.sha256"
  fi
  if (cd "$other" && GITHUB_REF_NAME="$module-v$version" scripts/push-component.sh "modules/$module") >"$scratch/other.out" 2>&1; then
    echo "Expected a publish of another build of $name $version to stop; it went through." >&2
    exit 1
  fi
  grep -qF "so the registry's file is another build" "$scratch/other.out" || { cat "$scratch/other.out" >&2; echo "Expected the publish of another build to say the registry's file is another build; it did not." >&2; exit 1; }
  tail -5 "$scratch/other.out"
  step "6. $module: add and check in a new project, and lf.lock pins the file the check tested"
  rm -rf "$scratch/project"
  mkdir "$scratch/project"
  (cd "$scratch/project" && "$lf" init proj)
  (cd "$scratch/project/proj" && "$lf" add "$LF_PUBLISH_TO@$version" --yes)
  if [ -n "$role" ]; then
    # check refuses a role module that has no value for a setting that is not optional (ROLE_MODULE_NOT_READY), and connect sets them.
    # The values are made up, and fit what each module checks of a setting's shape; a setting named here for the first time is added to the table.
    required="$(
      cd "$scratch/project/proj" && "$lf" modules show "$written" --json | node -e '
        const shown = JSON.parse(require("node:fs").readFileSync(0, "utf8"));
        const made_up = { bucket: "proof-bucket", region: "eu-west-1", access_key_id: "AKIAPROOFPROOFPROOF", secret_access_key: "proof-secret-not-real", api_key: "proof-api-key-not-real" };
        // A database the module opens on connect (a limiter), by its setting: the one the check ran the kit against, never a made up one.
        const database = ["url"];
        for (const { name, optional } of shown.settings) {
          if (optional) continue;
          if (database.includes(name)) {
            if (!process.env.LF_KIT_DATABASE_URL) { console.error(`Expected LF_KIT_DATABASE_URL to give the database ${shown.module} opens on connect (its setting ${name}); found it unset.`); process.exit(1); }
            console.log(`${name}=${process.env.LF_KIT_DATABASE_URL}`);
            continue;
          }
          if (!Object.hasOwn(made_up, name)) { console.error(`Expected the proof to hold a made up value for the setting ${name} of ${shown.module}; it holds none: add it to the table in scripts/against-local-engine.sh.`); process.exit(1); }
          console.log(`${name}=${made_up[name]}`);
        }
      '
    )"
    settings=()
    while IFS= read -r setting; do [ -z "$setting" ] || settings+=(--setting "$setting"); done <<<"$required"
    (cd "$scratch/project/proj" && "$lf" connect "$written" --yes ${settings[@]+"${settings[@]}"})
    # The project names the module for its role under core:, as docs/contracts/role-modules.md says; check then loads it and asks its manifest.
    core_lines="  $role: \"$name\""
    if [ "$(node -p '(require(process.argv[1]).lf.capabilities ?? []).includes("models")' "$scratch/repo/modules/$module/package.json")" = true ]; then
      # A module that declares the models capability asks the models role, and check refuses a project in which nothing fills it.
      # The engine's own models module stands in: the registry holds no other, and this module's repository holds only itself.
      stand_in="models-anthropic"
      stand_in_folder="$engine/role-modules/$stand_in"
      [ -f "$stand_in_folder/dist/$stand_in.wasm" ] || { echo "Expected the stand in models module built at $stand_in_folder/dist/$stand_in.wasm (build it there with corepack pnpm build:component); found none." >&2; exit 1; }
      stand_in_address="$address/listen-fire/modules/$stand_in"
      stand_in_built="$stand_in_folder/dist/$stand_in.wasm"
      stand_in_sha="$(node "$here/scripts/sha256.mjs" "$stand_in_built")"
      stand_in_version="$(node -p 'require(process.argv[1]).version' "$stand_in_folder/package.json")"
      stand_in_date="$(date -r "$stand_in_built" '+%Y-%m-%d %H:%M')"
      stood_in "$module: the models role is filled by the engine's built $stand_in, which is not part of this module ($stand_in_built, $stand_in_sha, built $stand_in_date), and no judge call was made in this project: the kit run asks its own stand in"
      "$lf" modules publish "$stand_in_folder" --to "$stand_in_address"
      (cd "$scratch/project/proj" \
        && "$lf" add "$stand_in_address@$stand_in_version" --yes \
        && "$lf" connect models=@lf/anthropic --yes --setting api_key=proof-api-key-not-real)
      core_lines="$core_lines"$'\n'"  models: \"@lf/anthropic\""
    fi
    printf 'core:\n%s\n' "$core_lines" >>"$scratch/project/proj/lf.yaml"
  fi
  (cd "$scratch/project/proj" && "$lf" check)
  pinned="$(node -p 'JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8")).modules[process.argv[2]]?.checksum' "$scratch/project/proj/lf.lock" "$written")"
  [ "$pinned" = "$tested" ] || { echo "Expected lf.lock to pin the file the check tested, $tested; it pins $pinned." >&2; exit 1; }
  echo "lf.lock pins $written at $pinned, the file the check tested"
  digest="$(node -p 'JSON.parse(require("node:fs").readFileSync(process.argv[1], "utf8")).modules[process.argv[2]]?.digest' "$scratch/project/proj/lf.lock" "$written")"
  [ "$digest" = "$listed" ] || { echo "Expected the line the publish printed for the modules list to be the release lf.lock pins, $digest; it printed $listed." >&2; exit 1; }
  echo "the line for the modules list is the release lf.lock pins, $listed"
done

# The last line says in full what the run did not prove. This proof runs against a local engine with no network, so it always carries the offline
# clause: the bare "every step passed" is for a proof with the network and released packages, which this script is not (scripts/proof-line.mjs).
# An assignment, so a failure of the script stops the proof instead of printing a line without it.
line="$(node "$here/scripts/proof-line.mjs" --skips "$skips" --stand-ins "$stand_ins" --pins "$pins" --pins-file "$pins_file" --notice "$scratch/repo/NOTICE")"
step "$line"
