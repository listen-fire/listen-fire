#!/usr/bin/env node
// The engine's audit overrides (the root package.json's `pnpm.overrides`) hold some packages to patched versions. The move copies into a
// written repository only those that name a package in the module's dependency closure as the engine's lock sees it, so a fresh install can
// still reach a package an override names that the move did not copy, and an offline proof's holds and pins can still pick an older version.
// So one rule is checked after every install, and nothing is trusted to have worked:
//
//   every installed package that ANY of the engine's audit overrides names satisfies that override.
//
//   node scripts/audit-overrides.mjs check --overrides <file> --lock <pnpm-lock.yaml> --root <folder holding the install> [--pins <pins.json>]
//       <file> is the engine's package.json, or audit-overrides.json (the full list a written repository carries, with the commit it came from).
//       Exits 0 when every installed package meets the override that names it, 1 and names each package that does not.
//
// An override `name@range: value` applies to each installed version of `name` inside `range`; that version must also be inside `value`.
// A bare `name: value` applies to every installed version. `parent>name` applies to a `name` that parent depends on (the last parent only).
import fs from 'node:fs';
import { fileURLToPath } from 'node:url';
import { parseLock, target } from './closure-overrides.mjs';
import { loadSemver, Refusal } from './load-semver.mjs';


const SEPARATOR = /(?<![<>=\s|])>(?=@?[a-zA-Z])/g;

/** `a@1>b@2` as [{ name: 'a', range: '1' }, { name: 'b', range: '2' }]; a `>` inside a range (`>=4`) is no parent separator. */
export function segmentsOf(key) {
  const cuts = [...key.matchAll(SEPARATOR)].map((match) => match.index);
  return [-1, ...cuts].map((cut, at) => {
    const text = key.slice(cut + 1, at < cuts.length ? cuts[at] : undefined);
    const split = text.indexOf('@', 1);
    return split < 0 ? { name: text } : { name: text.slice(0, split), range: text.slice(split + 1) };
  });
}

const sorted = (overrides) => Object.entries(overrides).map(([key, value]) => ({ key, value })).sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));

/** The overrides of a package.json (`pnpm.overrides`) or of audit-overrides.json (`overrides`, with `takenFrom`): { list, takenFrom }. */
export function readOverrides(text, where) {
  const parsed = JSON.parse(text);
  const overrides = parsed.overrides !== undefined && parsed.pnpm === undefined ? parsed.overrides : parsed.pnpm?.overrides;
  if (overrides === undefined || typeof overrides !== 'object' || overrides === null) {
    throw new Refusal(`Expected ${where} to give the engine's audit overrides, as pnpm.overrides of a package.json or as overrides of an audit-overrides.json; found none.`);
  }
  return { list: sorted(overrides), takenFrom: parsed.takenFrom };
}

function rangeOf(semver, text, where) {
  if (semver.validRange(text) === null) throw new Refusal(`Expected ${where} to be a published version range the check can judge a version against; found "${text}".`);
  return text;
}

/**
 * The override that `name@version` (a dependency of `parent`, `{ name, version }`, when known) breaks, or undefined.
 * It breaks one when the override applies to it and the version is outside the override's value.
 */
export function brokenOverride({ name, version, parent, overrides, semver }) {
  for (const { key, value } of overrides) {
    const segments = segmentsOf(key);
    const last = segments[segments.length - 1];
    if (last.name !== name) continue;
    // Which versions an override names includes prereleases (4.4.1-beta.1 is inside "<4.5.5"), so none passes unjudged; whether the version is
    // inside the value does not, so a prerelease passes only when the value itself admits it (^4.5.6-beta.0 admits 4.5.6-beta.1).
    const names = { includePrerelease: true };
    if (segments.length > 1) {
      const above = segments[segments.length - 2];
      if (parent === undefined || parent.name !== above.name) continue;
      if (above.range !== undefined && !semver.satisfies(parent.version, rangeOf(semver, above.range, `the override "${key}"`), names)) continue;
    }
    if (last.range !== undefined && !semver.satisfies(version, rangeOf(semver, last.range, `the override "${key}"`), names)) continue;
    if (!semver.satisfies(version, rangeOf(semver, value, `the value of the override "${key}"`))) return { key, value };
  }
  return undefined;
}

const idOf = (id) => {
  const at = id.lastIndexOf('@');
  return { name: id.slice(0, at), version: id.slice(at + 1) };
};

/**
 * Every installed package an override names, against the override. `lock` is the text of the pnpm-lock.yaml the install wrote.
 * Returns { lines, broken }: a line for each override saying what it was checked against, and each package that breaks one:
 * { name, version, key, value, parent, cause }. `pins` is the offline proof's record of holds and pins, which say how a version got there.
 */
export function checkInstalled({ lock, overrides, semver, pins = [] }) {
  const parsed = parseLock(lock);
  const packages = [...parsed.snapshots.keys()].map(idOf);
  const edges = [];
  for (const [id, owners] of parsed.snapshots) {
    for (const owner of owners) {
      for (const dependency of owner.deps) {
        if (dependency.value.startsWith('link:')) continue;
        const reached = target(dependency, '.');
        if (reached.name !== undefined) edges.push({ parent: idOf(id), name: reached.name, version: reached.version });
      }
    }
  }
  return checkTree({ packages, edges, overrides, semver, pins });
}

/** The same check on the packages a shrinkwrap lists, which is what a person's npm will install. */
export function checkShrinkwrapPackages({ shrinkwrap, overrides, semver }) {
  const all = shrinkwrap.packages ?? {};
  const entries = Object.entries(all).filter(([at]) => at !== '');
  const nameOf = (at, entry) => entry.name ?? at.replace(/^(?:.*\/)?node_modules\//, '');
  const packages = entries.map(([at, entry]) => ({ name: nameOf(at, entry), version: entry.version }));
  // A dependency line holds a range when npm wrote the list (an exact version when this repository's converter did), so the version a
  // parent gets is that of the copy Node finds from the parent's folder: the nearest node_modules/<name> on the way up.
  const found = (from, name) => {
    for (let at = from; ; at = at.replace(/\/?node_modules\/(?:@[^/]+\/)?[^/]+$/, '')) {
      const entry = all[`${at === '' ? '' : `${at}/`}node_modules/${name}`];
      if (entry !== undefined) return entry;
      if (at === '') return undefined;
    }
  };
  const edges = entries.flatMap(([at, entry]) =>
    Object.keys({ ...entry.dependencies, ...entry.optionalDependencies, ...entry.peerDependencies }).flatMap((name) => {
      const reached = found(at, name);
      return reached === undefined ? [] : [{ parent: { name: nameOf(at, entry), version: entry.version }, name: reached.name ?? name, version: reached.version }];
    }),
  );
  return checkTree({ packages, edges, overrides, semver });
}

/** `packages` is every installed { name, version }; `edges` each dependency line { parent: { name, version }, name, version }. */
export function checkTree({ packages, edges, overrides, semver, pins = [] }) {
  const installed = new Map();
  for (const { name, version } of packages) installed.set(name, new Set([...(installed.get(name) ?? []), version]));
  const broken = [];
  const causeOf = (name, version) => {
    const pin = pins.find((each) => each.name === name && each.version === version);
    if (pin === undefined) return 'no hold or pin of the offline proof put it there: the install resolved it';
    return pin.kind === 'direct' ? `a pin of the offline proof put it there (pinned for ${pin.scope.join(', ')}; pnpm wanted ${pin.missing})` : `a hold of the offline proof put it there (held under ${pin.parent}; pnpm wanted ${pin.missing})`;
  };
  const note = (name, version, parent) => {
    const found = brokenOverride({ name, version, parent, overrides, semver });
    if (found === undefined) return;
    if (broken.some((each) => each.name === name && each.version === version && each.key === found.key)) return;
    broken.push({ name, version, ...found, parent: parent === undefined ? undefined : `${parent.name}@${parent.version}`, cause: causeOf(name, version) });
  };
  for (const [name, versions] of installed) for (const version of versions) note(name, version, undefined);
  // A key with a parent is judged on each dependency line of that parent, so a copy of the package under another parent is not held to it.
  for (const { parent, name, version } of edges) note(name, version, parent);
  broken.sort((a, b) => (a.name + a.version + a.key < b.name + b.version + b.key ? -1 : 1));
  const lines = overrides.map(({ key, value }) => {
    const name = segmentsOf(key).at(-1).name;
    const versions = [...(installed.get(name) ?? [])].sort();
    return versions.length === 0
      ? `audit override "${key}": "${value}": no package named ${name} is installed`
      : `audit override "${key}": "${value}": ${name} installed as ${versions.join(', ')}, ${broken.some((each) => each.key === key) ? 'NOT all inside it' : 'all inside it'}`;
  });
  return { lines, broken };
}

export const brokenText = ({ name, version, key, value, parent, cause }) =>
  `${name} ${version}${parent === undefined ? '' : ` (a dependency of ${parent})`} is installed, and the audit override "${key}": "${value}" names it; ${cause}`;

const options = (args) => {
  const found = {};
  for (let at = 0; at < args.length; at += 2) found[args[at].replace(/^--/, '')] = args[at + 1];
  return found;
};

function run(args) {
  const [command, ...rest] = args;
  const given = options(rest);
  if (command !== 'check' || given.overrides === undefined || given.lock === undefined || given.root === undefined) {
    throw new Refusal('usage: node scripts/audit-overrides.mjs check --overrides <package.json or audit-overrides.json> --lock <pnpm-lock.yaml> --root <folder holding the install> [--pins <pins.json>]');
  }
  if (!fs.existsSync(given.overrides)) throw new Refusal(`Expected the audit overrides at ${given.overrides}; found no such file.`);
  const { list, takenFrom } = readOverrides(fs.readFileSync(given.overrides, 'utf8'), given.overrides);
  if (!fs.existsSync(given.lock)) throw new Refusal(`Expected the pnpm-lock.yaml the install wrote at ${given.lock}; found no such file.`);
  const pins = given.pins !== undefined && fs.existsSync(given.pins) ? JSON.parse(fs.readFileSync(given.pins, 'utf8')) : [];
  const { lines, broken } = checkInstalled({ lock: fs.readFileSync(given.lock, 'utf8'), overrides: list, semver: loadSemver(given.root), pins });
  console.log(`${list.length} audit overrides, ${takenFrom === undefined ? `read from ${given.overrides}` : `taken from ${takenFrom}`}, against the installed packages in ${given.lock}:`);
  for (const line of lines) console.log(`  ${line}`);
  if (broken.length > 0) {
    console.error(`\n${broken.length} installed package${broken.length === 1 ? '' : 's'} break an audit override:`);
    for (const each of broken) console.error(`  ${brokenText(each)}`);
    console.error('The install put an unpatched version in. Copy the override into pnpm.overrides of the root package.json (or move the hold or pin that disagrees with it), install again, and check again.');
    return 1;
  }
  console.log(`every installed package an audit override names is inside it (${list.length} overrides)`);
  return 0;
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url))) {
  try {
    process.exitCode = run(process.argv.slice(2));
  } catch (error) {
    if (!(error instanceof Refusal)) throw error;
    console.error(error.message);
    process.exitCode = 1;
  }
}
