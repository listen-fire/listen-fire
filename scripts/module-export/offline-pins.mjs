#!/usr/bin/env node
// What the offline proof (scripts/against-local-engine.sh) may decide about versions, with no network. Three commands:
//
//   node scripts/offline-pins.mjs packed    --modules <folder> --engine <checkout> <name@version>...
//       each engine package the proof packed against the range every module declares for it; a range it fails to meet stops the proof.
//   node scripts/offline-pins.mjs pin       --log <install log> --lock <engine lock file> --package <root package.json>
//                                           --modules <folder> --engine <checkout> --pins <record file> [--audit <engine package.json>]
//       reads the package pnpm could not find in the offline store from its log, and pins it, or stops the proof by name.
//       Exits 0 when it pinned (install again), 3 when the log names no missing package, 1 when it refused.
//   node scripts/offline-pins.mjs bound     --lock <engine lock file> --modules <folder>
//       the most installs the proof may try: one pin is made for each failed install, so it follows the number of dependency lines in the
//       modules' closure in the lock file (the most distinct pins there could be), up to a hard cap.
//   node scripts/offline-pins.mjs list      --pins <record file> --out <file>
//       writes each hold and pin, one line each and named, so the proof's output folder keeps what the log scrolled past.
//   node scripts/offline-pins.mjs installed --modules <folder> --packed <name@version>...
//       the version each of the engine's packages resolved to in the install, against the declared range.
//
// A pin is taken only when the version satisfies the range the declaring package's own package.json gives:
//   - a dependency of a module (a direct one) is pinned to a version the engine checkout's lock file holds, in the module's range, and the
//     override is scoped to that module (`<module>>name`), so no other package's dependency on the same name moves;
//   - a dependency of a dependency is held to the version the lock file holds for the same parent version, in the range the parent declares.
// Anything else is a refusal that names the range and what the lock file holds. Nothing is written but the scratch copy's root package.json.
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { brokenOverride, readOverrides } from './audit-overrides.mjs';
import { closureOf, parseLock } from './closure-overrides.mjs';
import { Refusal, loadSemver } from './load-semver.mjs';

export { Refusal, loadSemver };

const DEPENDENCY_FIELDS = ['dependencies', 'devDependencies', 'peerDependencies', 'optionalDependencies'];

// A range the proof can judge. `workspace:`, `file:`, `npm:` and the like are no published range: the proof says so by name.
function rangeOf({ semver, name, range, where }) {
  if (semver.validRange(range) === null) throw new Refusal(`Expected ${where} to give ${name} as a published version range; found "${range}", which the proof cannot judge a version against.`);
  return range;
}

// ---- the ranges the modules declare ------------------------------------------------------------------------------------------

export function moduleManifests(modulesFolder) {
  return fs.readdirSync(modulesFolder, { withFileTypes: true })
    .filter((entry) => entry.isDirectory() && fs.existsSync(path.join(modulesFolder, entry.name, 'package.json')))
    .map((entry) => ({ folder: entry.name, manifest: JSON.parse(fs.readFileSync(path.join(modulesFolder, entry.name, 'package.json'), 'utf8')) }));
}

/** Each range a module declares for `name`: { where, package, field, range }. */
export function declaredFor(manifests, name) {
  const found = [];
  for (const { folder, manifest } of manifests) {
    for (const field of DEPENDENCY_FIELDS) {
      const range = manifest[field]?.[name];
      if (range !== undefined) found.push({ where: `modules/${folder}/package.json`, package: manifest.name, field, range });
    }
  }
  return found;
}

// ---- the engine's packages ----------------------------------------------------------------------------------------------------

/** One line per packed package: its version, and every range a module declares for it; a range it does not meet is a refusal. */
export function checkPacked({ manifests, packed, semver, engine }) {
  const lines = [];
  for (const { name, version } of packed) {
    const declared = declaredFor(manifests, name);
    if (declared.length === 0) {
      lines.push(`${name} ${version}: packed from ${engine}; no module declares it (an engine package a declared one needs)`);
      continue;
    }
    for (const { where, field, range } of declared) {
      rangeOf({ semver, name, range, where });
      if (!semver.satisfies(version, range)) {
        throw new Refusal(`Expected ${engine}'s ${name} ${version} to satisfy the range ${where} declares for it in ${field}, "${range}"; it does not. The proof would install the checkout's package in place of the one the module asks for.`);
      }
      lines.push(`${name} ${version}: packed from ${engine}; ${where} declares "${range}" in ${field}, which it satisfies`);
    }
  }
  return lines;
}

/** What each of the engine's packages resolved to in the install, as `node_modules/<name>/package.json` of each module says. */
export function checkInstalled({ modulesFolder, manifests, packed, semver }) {
  const lines = [];
  const packedNames = new Set(packed.map((each) => each.name));
  for (const { folder, manifest } of manifests) {
    for (const field of DEPENDENCY_FIELDS) {
      for (const [name, range] of Object.entries(manifest[field] ?? {})) {
        if (!packedNames.has(name) && !name.startsWith('@listen-fire/')) continue;
        const file = path.join(modulesFolder, folder, 'node_modules', name, 'package.json');
        const where = `modules/${folder}/package.json`;
        if (!fs.existsSync(file)) {
          if (field === 'peerDependencies') {
            lines.push(`${where} ${field} ${name} "${range}": not installed under the module, so not checked`);
            continue;
          }
          throw new Refusal(`Expected ${where} ${field} ${name} to be installed in ${path.dirname(file)}; it is not.`);
        }
        const version = JSON.parse(fs.readFileSync(file, 'utf8')).version;
        rangeOf({ semver, name, range, where });
        if (!semver.satisfies(version, range)) {
          throw new Refusal(`Expected the install to give ${where} ${name} a version in "${range}" (${field}); it resolved to ${version}.`);
        }
        lines.push(`${where} ${field} ${name} "${range}": installed ${version}, from ${packedNames.has(name) ? 'the tarball packed from the engine checkout' : 'the pnpm store'}`);
      }
    }
  }
  return lines;
}

// ---- the lock file ----------------------------------------------------------------------------------------------------------------

const splitKey = (key) => {
  const base = key.replace(/^'|'$/g, '').split('(')[0];
  const at = base.lastIndexOf('@');
  return at > 0 ? { name: base.slice(0, at), version: base.slice(at + 1) } : undefined;
};

/** The lock file's packages and snapshots: each `name@version` it holds, and for each snapshot the version it gives each dependency. */
export function readLock(text) {
  const versions = new Map();
  const dependenciesOf = new Map();
  let section = '';
  let snapshot;
  let listed = false;
  for (const line of text.split('\n')) {
    const top = /^([a-zA-Z]+):/.exec(line);
    if (top !== null) {
      section = top[1];
      snapshot = undefined;
      continue;
    }
    if (section !== 'packages' && section !== 'snapshots') continue;
    const key = /^ {2}(\S.*):(?: \{\})?$/.exec(line);
    if (key !== null) {
      const parts = splitKey(key[1]);
      snapshot = parts;
      listed = false;
      if (parts === undefined) continue;
      versions.set(parts.name, new Set([...(versions.get(parts.name) ?? []), parts.version]));
      continue;
    }
    if (section !== 'snapshots' || snapshot === undefined) continue;
    const field = /^ {4}(\w+):/.exec(line);
    if (field !== null) {
      listed = field[1] === 'dependencies' || field[1] === 'optionalDependencies';
      continue;
    }
    const dependency = /^ {6}(\S.*?): (\S+)$/.exec(line);
    if (listed && dependency !== null) {
      const version = dependency[2].replace(/^'|'$/g, '').split('(')[0];
      if (!/^\d/.test(version)) continue;
      const id = `${snapshot.name}@${snapshot.version}`;
      const held = dependenciesOf.get(id) ?? new Map();
      const name = dependency[1].replace(/^'|'$/g, '');
      held.set(name, new Set([...(held.get(name) ?? []), version]));
      dependenciesOf.set(id, held);
    }
  }
  return { versions, dependenciesOf };
}

// ---- what pnpm could not find ----------------------------------------------------------------------------------------------------

/**
 * From pnpm's install log: each package it could not take from the store, with the chain of packages that asked for it.
 * Two errors name one. A missing tarball names the package itself (`parent` is the last package of the chain, which asked for it). A dependency with
 * no cached metadata names the package that asked for it (the last of the chain, which pnpm chose a version of that has no cached dependency), and
 * that package is what is held: `parent` is the one before it in the chain.
 */
export function parseMissing(log) {
  const lines = log.split('\n');
  const missing = [];
  for (let at = 0; at < lines.length; at += 1) {
    const tarball = /ERR_PNPM_NO_OFFLINE_TARBALL.*registry\.npmjs\.org\/((?:@[^/]+\/)?[^/]+)\/-\/[^/\s]*?-(\d+\.\d+\.\d+[^/\s]*?)\.tgz/.exec(lines[at]);
    const metadata = /ERR_PNPM_NO_OFFLINE_META\s+Failed to resolve (\S.*?) in package mirror/.exec(lines[at]);
    if (tarball === null && metadata === null) continue;
    // The lines after the error name the packages that asked for it: "the dependencies of A", then " at B" for each one further down.
    const chain = [];
    for (const line of lines.slice(at + 1, at + 7)) {
      const asked = /^(?:This error happened while installing the dependencies of| at) (\S+)\s*$/.exec(line);
      if (asked !== null) chain.push(asked[1]);
    }
    if (tarball !== null) {
      missing.push({ name: tarball[1], version: tarball[2], parent: chain.length === 0 ? undefined : splitKey(chain[chain.length - 1]) });
      continue;
    }
    const held = chain.length === 0 ? undefined : splitKey(chain[chain.length - 1]);
    if (held === undefined) continue;
    missing.push({ name: held.name, version: held.version, parent: chain.length < 2 ? undefined : splitKey(chain[chain.length - 2]), because: `its dependency ${metadata[1]} has no metadata offline` });
  }
  return missing;
}

// ---- how many installs to try ---------------------------------------------------------------------------------------------------

/** A pin is never made twice, so more pins than the lock file has dependency lines in the closure cannot be wanted; beyond this the proof stops by name. */
export const HARD_MAX_PINS = 1500;
const SLACK = 25;

/** The installs to try: the pins the closure could need (its dependency lines, a module the lock does not hold giving the cap), and the install that finishes. */
export function triesBound({ lock, folders }) {
  let lines = 0;
  for (const folder of folders) {
    const importer = [`modules/${folder}`, `role-modules/${folder}`].find((candidate) => lock.importers.has(candidate));
    if (importer === undefined) return HARD_MAX_PINS + 1;
    lines += closureOf(lock, importer).edges;
  }
  return Math.min(lines + SLACK, HARD_MAX_PINS) + 1;
}

// ---- the decision --------------------------------------------------------------------------------------------------------------------

/**
 * One missing package to one pin, or a refusal that names it.
 * `parentDependencies(name, version)` gives the dependencies a published package declares, or undefined when it cannot be read.
 * `existing` is every pin already made in this run.
 * `audit` is the engine's audit overrides, [{ key, value }]: a version that one of them names and does not allow is never taken. Among the
 * versions the declared range allows, the highest one every override allows is chosen (the override wins over the lock's own version, and the
 * pin says so); where none is, the proof stops by name.
 */
export function decide({ missing, manifests, lock, parentDependencies, semver, existing, audit = [] }) {
  const allowed = (candidates, parentOf, said) => {
    const breaks = (version) => brokenOverride({ name, version, parent: parentOf, overrides: audit, semver });
    const ok = candidates.filter((version) => breaks(version) === undefined);
    if (candidates.length > 0 && ok.length === 0) {
      const broken = breaks(candidates[candidates.length - 1]);
      throw new Refusal(`Expected ${said} to give ${name} a version the engine's audit override "${broken.key}": "${broken.value}" allows; it gives ${candidates.join(', ')}, none of them inside it, so a hold or pin would put an unpatched ${name} in. The store lacks ${name} ${version}.`);
    }
    const best = candidates[candidates.length - 1];
    const chosen = ok[ok.length - 1];
    return { chosen, overrideWon: chosen === best || best === undefined ? undefined : { ...breaks(best), instead: best } };
  };
  const { name, version, parent, because } = missing;
  const moduleNames = new Set(manifests.map(({ manifest }) => manifest.name));
  const direct = parent === undefined || moduleNames.has(parent.name);
  const held = [...(lock.versions.get(name) ?? [])];
  const earlier = existing.find((pin) => pin.name === name && (direct ? pin.kind === 'direct' : pin.parent === `${parent.name}@${parent.version}`));
  if (earlier !== undefined) {
    throw new Refusal(`Expected the store to hold ${name} ${earlier.version}, which the proof pinned it to (${earlier.kind === 'direct' ? 'declared range' : 'the parent\'s declared range'} "${earlier.range}"); pnpm still reports ${name} ${version} missing, so the pin is not in effect or the store holds neither.`);
  }
  if (direct) {
    const declared = declaredFor(manifests, name);
    if (declared.length === 0) {
      throw new Refusal(`Expected a module to declare ${name}, which the offline install could not find (${version}); none does, and pnpm names no package that asked for it, so the proof cannot say which range a pin would have to meet.`);
    }
    for (const each of declared) rangeOf({ semver, name, range: each.range, where: each.where });
    const fits = held.filter((candidate) => declared.every(({ range }) => semver.satisfies(candidate, range))).sort(semver.compare);
    if (fits.length === 0) {
      throw new Refusal(`Expected the engine's lock file to hold a ${name} in ${declared.map(({ where, range }) => `"${range}" (${where})`).join(' and ')}, for pnpm's ${version} is not in the store; it holds ${held.length === 0 ? 'none' : held.join(', ')}.`);
    }
    // The scope is each module that declares the package: the pin was checked against those modules' ranges alone, so it reaches nothing else.
    const { chosen, overrideWon } = allowed(fits, undefined, `the engine's lock file, inside ${declared.map(({ range }) => `"${range}"`).join(' and ')},`);
    return { kind: 'direct', name, parent: undefined, scope: [...new Set(declared.map((each) => each.package))], range: declared.map(({ range }) => range).join(' && '), version: chosen, missing: version, ...(overrideWon === undefined ? {} : { overrideWon }) };
  }
  const parentId = `${parent.name}@${parent.version}`;
  const fromParent = [...(lock.dependenciesOf.get(parentId)?.get(name) ?? [])];
  if (fromParent.length === 0) {
    throw new Refusal(`Expected the engine's lock file to hold ${parentId} with a ${name} to hold ${name} to, since the store lacks ${name} ${version}; it holds ${held.length === 0 ? `no ${name}` : `${name} ${held.join(', ')}, none of them under ${parentId}`}.`);
  }
  const declared = parentDependencies(parent.name, parent.version);
  const range = declared?.[name];
  if (range === undefined) {
    throw new Refusal(`Expected to read the range ${parentId} declares for ${name}, in pnpm's cached list of ${parent.name}'s versions; found none, so the proof cannot judge a held ${name} against it.`);
  }
  rangeOf({ semver, name, range, where: `${parentId}'s package.json` });
  const fits = fromParent.filter((candidate) => semver.satisfies(candidate, range)).sort(semver.compare);
  if (fits.length === 0) {
    throw new Refusal(`Expected the engine's lock file to give ${parentId} a ${name} in its declared range "${range}"; it gives ${fromParent.join(', ')}, and the store lacks ${name} ${version}.`);
  }
  const { chosen, overrideWon } = allowed(fits, parent, `the engine's lock file, for ${parentId} inside its declared range "${range}",`);
  return { kind: 'held', name, parent: parentId, range, version: chosen, missing: version, ...(because === undefined ? {} : { because }), ...(overrideWon === undefined ? {} : { overrideWon }) };
}

/**
 * The overrides pnpm takes for a pin, each in its `parent>dependency` form: a direct pin under each module that declares the package, a held
 * one under its parent version. An override by bare name would also move every other package that depends on the same name, unchecked.
 */
export const overrideKeys = (pin) => (pin.kind === 'direct' ? pin.scope.map((module) => `${module}>${pin.name}`) : [`${pin.parent}>${pin.name}`]);

/** What a pin says when it is made. */
const overrideSaid = (pin) => (pin.overrideWon === undefined ? '' : `; the audit override "${pin.overrideWon.key}": "${pin.overrideWon.value}" wins over ${pin.overrideWon.instead}, which the lock would otherwise have given`);
export const pinSaid = (pin) => `${pinSaidWithout(pin)}${overrideSaid(pin)}`;
const pinSaidWithout = (pin) =>
  pin.kind === 'direct'
    ? `pinned: ${pin.name} declared "${pin.range}", pinned to ${pin.version} for ${pin.scope.join(', ')} only (the version the engine's lock file holds; pnpm wanted ${pin.missing})`
    : `held: ${pin.name} of ${pin.parent}, which declares "${pin.range}" for it, held to ${pin.version} (the version the engine's lock file gives that parent; pnpm wanted ${pin.missing}${pin.because === undefined ? '' : `; ${pin.because}`})`;

// ---- pnpm's cached list of a package's versions ----------------------------------------------------------------------------

export function metadataReader(dirs) {
  return (name, version) => {
    for (const dir of dirs) {
      for (const kind of ['metadata-v1.3', 'metadata']) {
        const file = path.join(dir, kind, 'registry.npmjs.org', `${name}.json`);
        if (!fs.existsSync(file)) continue;
        const entry = JSON.parse(fs.readFileSync(file, 'utf8')).versions?.[version];
        if (entry !== undefined) return { ...entry.peerDependencies, ...entry.optionalDependencies, ...entry.dependencies };
      }
    }
    return undefined;
  };
}

const pnpmCaches = () => {
  const asked = (() => {
    try {
      return execFileSync('corepack', ['pnpm', 'config', 'get', 'cache-dir'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
    } catch {
      return '';
    }
  })();
  return [asked, path.join(os.homedir(), 'Library', 'Caches', 'pnpm'), path.join(process.env.XDG_CACHE_HOME ?? path.join(os.homedir(), '.cache'), 'pnpm')].filter((dir) => dir !== '' && dir !== 'undefined');
};

// ---- the commands ----------------------------------------------------------------------------------------------------------------

function options(args) {
  const found = { rest: [] };
  for (let at = 0; at < args.length; at += 1) {
    if (args[at].startsWith('--')) {
      found[args[at].slice(2)] = args[at + 1];
      at += 1;
    } else found.rest.push(args[at]);
  }
  return found;
}

const parsePacked = (specs) => specs.map((spec) => ({ name: spec.slice(0, spec.lastIndexOf('@')), version: spec.slice(spec.lastIndexOf('@') + 1) }));

function run(command, args) {
  const given = options(args);
  const need = (key) => {
    if (given[key] === undefined) throw new Refusal(`usage: node scripts/offline-pins.mjs ${command} needs --${key}`);
    return path.resolve(given[key]);
  };
  if (command === 'list') {
    const pins = fs.existsSync(need('pins')) ? JSON.parse(fs.readFileSync(need('pins'), 'utf8')) : [];
    fs.writeFileSync(path.resolve(given.out ?? need('out')), `${pins.map(pinSaid).join('\n')}${pins.length === 0 ? '' : '\n'}`);
    console.log(`${pins.length} holds and pins, each by name, in ${path.resolve(given.out)}`);
    return 0;
  }
  const modulesFolder = need('modules');
  if (command === 'bound') {
    console.log(triesBound({ lock: parseLock(fs.readFileSync(need('lock'), 'utf8')), folders: moduleManifests(modulesFolder).map(({ folder }) => folder) }));
    return 0;
  }
  const semver = loadSemver(need('engine'));
  const manifests = moduleManifests(modulesFolder);
  if (command === 'packed') {
    for (const line of checkPacked({ manifests, packed: parsePacked(given.rest), semver, engine: need('engine') })) console.log(line);
    return 0;
  }
  if (command === 'installed') {
    for (const line of checkInstalled({ modulesFolder, manifests, packed: parsePacked(given.rest), semver })) console.log(line);
    return 0;
  }
  if (command === 'pin') {
    const missing = parseMissing(fs.readFileSync(need('log'), 'utf8'));
    if (missing.length === 0) return 3;
    const lock = readLock(fs.readFileSync(need('lock'), 'utf8'));
    const record = need('pins');
    const existing = fs.existsSync(record) ? JSON.parse(fs.readFileSync(record, 'utf8')) : [];
    const read = metadataReader(pnpmCaches());
    const pins = [];
    const audit = given.audit === undefined ? [] : readOverrides(fs.readFileSync(path.resolve(given.audit), 'utf8'), given.audit).list;
    for (const each of missing) pins.push(decide({ missing: each, manifests, lock, parentDependencies: read, semver, existing: [...existing, ...pins], audit }));
    const packageFile = need('package');
    const root = JSON.parse(fs.readFileSync(packageFile, 'utf8'));
    for (const pin of pins) for (const key of overrideKeys(pin)) root.pnpm.overrides[key] = pin.version;
    fs.writeFileSync(packageFile, `${JSON.stringify(root, null, 2)}\n`);
    fs.writeFileSync(record, `${JSON.stringify([...existing, ...pins], null, 2)}\n`);
    for (const pin of pins) console.log(pinSaid(pin));
    return 0;
  }
  throw new Refusal(`usage: node scripts/offline-pins.mjs <packed|pin|bound|installed|list> ...; found "${command}"`);
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url))) {
  try {
    process.exitCode = run(process.argv[2], process.argv.slice(3));
  } catch (error) {
    if (!(error instanceof Refusal)) throw error;
    console.error(error.message);
    process.exitCode = 1;
  }
}
