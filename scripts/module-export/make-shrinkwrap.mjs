#!/usr/bin/env node
// A process module is installed from the list its tarball carries, so each published version carries a fixed list of what it installs:
// npm-shrinkwrap.json. It lists every package the package needs standing alone, its peer dependencies included, with the version the module's
// own tests ran on, the URL it comes from and the checksum (integrity) of its file, so one published version always installs the same
// packages, and npm refuses a file whose checksum differs.
//
//   node scripts/make-shrinkwrap.mjs <module folder> --lock <pnpm-lock.yaml>
//       what a release publishes: this script makes the list from the repository's own pnpm-lock.yaml, the tree the module's tests ran on, with
//       no network and no version chosen on the day. The release's gate (install-matches-shrinkwrap.mjs) then installs the packed file the way
//       listen-fire add does, against the registry, and fails the release if npm does not land exactly this list. The list is checked
//       (checkShrinkwrap below, and the audit overrides) and written beside package.json. Outside the offline proof (LF_OFFLINE_PROOF=1) an entry
//       that is not the registry's own record in the lock file (a locally packed file, a file: or link: entry, a workspace package) is refused
//       by name, since the gate could not fetch it. The list differs from one npm would make in these ways:
//   node scripts/make-shrinkwrap.mjs <module folder> --npm [--registry <url>]
//       what npm would pick today, for a person to look at; no check and no release calls it. npm makes the list itself (npm install
//       --package-lock-only, install scripts off), from the module's package.json with its development packages left out and the engine's audit
//       overrides (audit-overrides.json) as npm overrides, against the npm registry, and it is checked and written like the other.
//   - the packages, their versions, their checksums and what depends on what are the install's: pnpm-lock.yaml, resolved against this
//     machine's pnpm store with the proof's holds and pins (offline-pins.mjs); the engine's own packages are the tarballs packed from the
//     checkout (stood in below).
//   - the tree (which package sits at which node_modules path) is laid out here, the nearest place that gives every package the version that
//     asked for it, and not by npm's own placement.
//   - a package's `dependencies` hold the exact version the install resolved, not the range the package declares (the lock has only the former).
//   - a peer dependency pnpm resolved for a dependency is an ordinary dependency here; the module's own peers are listed with `peer: true`.
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawnSync } from 'node:child_process';
import os from 'node:os';
import { checkShrinkwrapPackages, brokenText, readOverrides, segmentsOf } from './audit-overrides.mjs';
import { NPM_REGISTRY, npmEnvironment } from './install-matches-shrinkwrap.mjs';
import { Refusal, loadSemver } from './load-semver.mjs';

const unquote = (text) => text.replace(/^'|'$/g, '');
const REGISTRY = NPM_REGISTRY;

// A flow value of pnpm's lock: `{node: '>=14', npm: '>=6'}` or `[x64, arm64]`.
const flowMap = (text) => Object.fromEntries([...text.matchAll(/(?:^|[{,]\s*)('[^']*'|[^\s:,{}]+):\s*('[^']*'|[^,}]+)/g)].map((match) => [unquote(match[1]), unquote(match[2].trim())]));
const flowList = (text) => text.replace(/^\[|\]$/g, '').split(',').map((part) => unquote(part.trim())).filter(Boolean);

const splitId = (id) => {
  const base = id.split('(')[0];
  const at = base.indexOf('@', 1);
  return { name: base.slice(0, at), version: base.slice(at + 1) };
};

/**
 * The parts of pnpm-lock.yaml (lockfile 9) a shrinkwrap needs.
 * importers: path -> { dependencies: Map name -> { specifier, version }, optionalDependencies, ... };
 * packages: `name@version` -> { integrity, tarball, type, version, engines, cpu, os, requiresBuild };
 * snapshots: key (with its peer suffix) -> { dependencies: Map name -> value, optionalDependencies: Map }.
 */
export function readFullLock(text) {
  const importers = new Map();
  const packages = new Map();
  const snapshots = new Map();
  let section = '';
  let owner;
  let field;
  let dependency;
  for (const line of text.split('\n')) {
    const top = /^([a-zA-Z]+):/.exec(line);
    if (top !== null) {
      section = top[1];
      owner = undefined;
      continue;
    }
    if (section !== 'importers' && section !== 'packages' && section !== 'snapshots') continue;
    const key = /^ {2}(\S.*?):(?: \{\})?$/.exec(line);
    if (key !== null) {
      field = undefined;
      const name = unquote(key[1]);
      owner = { dependencies: new Map(), optionalDependencies: new Map(), devDependencies: new Map() };
      (section === 'importers' ? importers : section === 'packages' ? packages : snapshots).set(name, owner);
      continue;
    }
    if (owner === undefined) continue;
    const heading = /^ {4}(\w+):(?: (.*))?$/.exec(line);
    if (heading !== null) {
      field = heading[1];
      if (section === 'packages' && heading[2] !== undefined) {
        const value = heading[2];
        if (field === 'resolution') {
          owner.integrity = /integrity: ([^,}\s]+)/.exec(value)?.[1];
          owner.tarball = /tarball: ([^,}\s]+)/.exec(value)?.[1];
          owner.type = /type: ([^,}\s]+)/.exec(value)?.[1];
        } else if (field === 'engines') owner.engines = flowMap(value);
        else if (field === 'cpu') owner.cpu = flowList(value);
        else if (field === 'os') owner.os = flowList(value);
        else if (field === 'requiresBuild') owner.requiresBuild = value === 'true';
        else if (field === 'version') owner.version = unquote(value);
      }
      continue;
    }
    if (section === 'importers') {
      const named = /^ {6}(\S.*):$/.exec(line);
      if (named !== null) dependency = unquote(named[1]);
      const specifier = /^ {8}specifier: (.*)$/.exec(line);
      if (specifier !== null && owner[field] !== undefined) owner[field].set(dependency, { specifier: unquote(specifier[1]) });
      const version = /^ {8}version: (\S+)$/.exec(line);
      if (version !== null && owner[field] !== undefined) owner[field].get(dependency).version = unquote(version[1]);
    } else if (section === 'snapshots') {
      const entry = /^ {6}(\S.*?): (\S+)$/.exec(line);
      if (entry !== null && (field === 'dependencies' || field === 'optionalDependencies')) owner[field].set(unquote(entry[1]), unquote(entry[2]));
    }
  }
  return { importers, packages, snapshots };
}

const registryUrl = (name, version, registry = REGISTRY) => `${registry}${name}/-/${name.split('/').pop()}-${version}.tgz`;
const sha512Of = (file) => `sha512-${crypto.createHash('sha512').update(fs.readFileSync(file)).digest('base64')}`;
const parentPath = (at) => at.replace(/\/?node_modules\/(?:@[^/]+\/)?[^/]+$/, '');
const sortedObject = (map) => Object.fromEntries([...map].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)));

/**
 * The shrinkwrap of `manifest` (the module's package.json), from the importer `importer` of the lock `lock` (readFullLock).
 * `offline`, true only in the offline proof, lets a package that the lock gives as a local tarball stand in for the registry's:
 * it is written with the registry's address and the checksum of that tarball, and listed in `standIns`.
 * `registry` is the address each entry is written with: the npm registry, or a test's loopback one.
 * Returns { shrinkwrap, standIns }.
 */
export function makeShrinkwrap({ lock, importer, manifest, offline = false, lockFolder = '.', registry = REGISTRY }) {
  const own = lock.importers.get(importer);
  if (own === undefined) throw new Refusal(`Expected pnpm-lock.yaml to hold the importer ${importer}, the module's folder; found none. Run pnpm install and commit the lock file.`);
  const standIns = [];
  const nodes = new Map(); // path -> { key, name, version, entry, edges }
  // The lock's value for a dependency: `1.2.3`, `1.2.3(peer@1.0.0)`, an alias `real@1.2.3`, or a tarball `file:...`.
  const resolveTarget = (name, value) => {
    // A tarball's address (`file:...`) holds a ':' before any '@', and a peer suffix `(x@1)` follows the value: neither is an alias.
    const aliased = /^\d/.test(value) ? null : /^(@[^/@:()]+\/[^/@:()]+|[^/@:()]+)@/.exec(value);
    return aliased === null ? { key: `${name}@${value}`, realName: name } : { key: value, realName: aliased[1], alias: name };
  };
  const entryOf = ({ key, realName }, where) => {
    const { version } = splitId(key);
    const snapshot = lock.snapshots.get(key);
    const base = `${realName}@${version}`;
    const info = lock.packages.get(base) ?? lock.packages.get(key.split('(')[0]);
    if (info === undefined || snapshot === undefined) throw new Refusal(`Expected pnpm-lock.yaml to hold ${key}, which ${where} needs; found no such package or snapshot.`);
    const actual = info.version ?? version;
    if (info.type !== undefined && info.type !== 'tarball') throw new Refusal(`${realName}@${actual} (${where}) comes from a ${info.type} (a git repository, a folder), not the npm registry: a shrinkwrap lists registry packages with a checksum only.`);
    let resolved = registryUrl(realName, actual, registry);
    let integrity = info.integrity;
    if (info.tarball !== undefined) {
      if (!offline || !info.tarball.startsWith('file:')) throw new Refusal(`${realName}@${actual} (${where}) comes from ${info.tarball}, ${info.tarball.startsWith('file:') ? 'a file packed on this machine, which the registry does not hold and the release\'s gate could not fetch' : 'not the npm registry'}: a shrinkwrap lists registry packages with a checksum only.`);
      integrity ??= sha512Of(path.resolve(lockFolder, info.tarball.slice('file:'.length)));
      standIns.push(`${realName}@${actual}: the checksum is that of the tarball packed from the engine checkout (${info.tarball}), under the registry's address`);
    }
    if (integrity === undefined) throw new Refusal(`${realName}@${actual} (${where}) has no integrity value in pnpm-lock.yaml, so a shrinkwrap could not fix its file.`);
    return { snapshot, entry: { version: actual, resolved, integrity, ...(info.requiresBuild ? { hasInstallScript: true } : {}), ...(info.cpu ? { cpu: info.cpu } : {}), ...(info.os ? { os: info.os } : {}), ...(info.engines ? { engines: info.engines } : {}) } };
  };
  const find = (from, name) => {
    for (let at = from; ; at = parentPath(at)) {
      const candidate = `${at === '' ? '' : `${at}/`}node_modules/${name}`;
      if (nodes.has(candidate)) return candidate;
      if (at === '') return undefined;
    }
  };
  const queue = [];
  const place = (from, name, value) => {
    if (value.startsWith('link:')) throw new Refusal(`${name} is "${value}" in pnpm-lock.yaml, a link to a folder of the main repository: a shrinkwrap lists registry packages only. The move rewrites a workspace dependency to a published version.`);
    const target = resolveTarget(name, value);
    const near = find(from, name);
    // The same package whatever peers it was installed with.
    if (near !== undefined && nodes.get(near).key.split('(')[0] === target.key.split('(')[0]) return near;
    // The nearest copy is another version: this one nests under the package that asked for it, and a package asked for by the root has nowhere above it.
    const at = near === undefined ? `node_modules/${name}` : `${from === '' ? '' : `${from}/`}node_modules/${name}`;
    const { snapshot, entry } = entryOf(target, from === '' ? 'the module' : from);
    nodes.set(at, { key: target.key, name: target.realName, alias: target.alias, version: entry.version, entry, snapshot });
    queue.push(at);
    return at;
  };
  const edges = new Map(); // path -> [{ name, at, optional }]
  const rootEdges = [];
  for (const [field, optional] of [['dependencies', false], ['optionalDependencies', true]]) {
    for (const [name, { version }] of own[field]) rootEdges.push({ name, at: place('', name, version), optional });
  }
  // npm installs the module's own peer dependencies (all but those peerDependenciesMeta marks optional), so the list holds them too. pnpm
  // installs a module's peer as one of its development packages, which is where the importer gives its version.
  for (const name of Object.keys(manifest.peerDependencies ?? {})) {
    if (manifest.peerDependenciesMeta?.[name]?.optional === true || rootEdges.some((edge) => edge.name === name)) continue;
    const given = own.dependencies.get(name) ?? own.devDependencies.get(name) ?? own.optionalDependencies.get(name);
    if (given === undefined) throw new Refusal(`${manifest.name} declares ${name} as a peer dependency, which npm installs with it, and pnpm-lock.yaml's importer ${importer} gives no version of ${name}: add it to devDependencies and install again.`);
    rootEdges.push({ name, at: place('', name, given.version), optional: false, peer: true });
  }
  for (let head = 0; head < queue.length; head += 1) {
    const at = queue[head];
    const node = nodes.get(at);
    const list = [];
    for (const [field, optional] of [['dependencies', false], ['optionalDependencies', true]]) {
      for (const [name, value] of node.snapshot[field]) list.push({ name, at: place(at, name, value), optional });
    }
    edges.set(at, list);
  }
  // A package is optional when every way to it passes an optional dependency.
  // A package is a peer (`peer: true`, as npm writes it) when every way to it that is not optional starts at one of the module's peers.
  const walkFrom = (list) => {
    const reached = new Set();
    const walk = (each) => {
      for (const edge of each) {
        if (edge.optional || reached.has(edge.at)) continue;
        reached.add(edge.at);
        walk(edges.get(edge.at) ?? []);
      }
    };
    walk(list);
    return reached;
  };
  const needed = walkFrom(rootEdges.filter((edge) => !edge.peer));
  const neededByPeers = walkFrom(rootEdges.filter((edge) => edge.peer));
  const packages = new Map();
  const declared = (map) => (map === undefined ? undefined : sortedObject(new Map(Object.entries(map))));
  packages.set('', {
    name: manifest.name,
    version: manifest.version,
    ...(manifest.license ? { license: manifest.license } : {}),
    ...(manifest.dependencies ? { dependencies: declared(manifest.dependencies) } : {}),
    ...(manifest.optionalDependencies ? { optionalDependencies: declared(manifest.optionalDependencies) } : {}),
    ...(manifest.peerDependencies ? { peerDependencies: declared(manifest.peerDependencies) } : {}),
    ...(manifest.engines ? { engines: manifest.engines } : {}),
  });
  for (const [at, node] of [...nodes].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))) {
    const list = edges.get(at) ?? [];
    const pick = (optional) => {
      const map = new Map();
      for (const edge of list.filter((each) => each.optional === optional)) {
        const target = nodes.get(edge.at);
        map.set(edge.name, target.alias === undefined ? target.version : `npm:${target.name}@${target.version}`);
      }
      return map.size === 0 ? undefined : sortedObject(map);
    };
    const dependencies = pick(false);
    const optionalDependencies = pick(true);
    packages.set(at, {
      ...(node.alias === undefined ? {} : { name: node.name }),
      ...node.entry,
      ...(needed.has(at) ? {} : neededByPeers.has(at) ? { peer: true } : { optional: true }),
      ...(dependencies ? { dependencies } : {}),
      ...(optionalDependencies ? { optionalDependencies } : {}),
    });
  }
  return { shrinkwrap: { name: manifest.name, version: manifest.version, lockfileVersion: 3, requires: true, packages: Object.fromEntries(packages) }, standIns };
}

/**
 * What is wrong with a shrinkwrap, as lines that name the package: a list of problems, empty when it is fit to publish.
 * `packageJson` is the package.json of the same package; `semver` judges each top level version against the range it declares.
 */
export function checkShrinkwrap({ shrinkwrap, packageJson, semver, registry = REGISTRY }) {
  const problems = [];
  // A bundled dependency travels inside the tarball, outside the list and its checksums.
  for (const field of ['bundleDependencies', 'bundledDependencies']) {
    const bundled = packageJson[field];
    if (bundled === true || (Array.isArray(bundled) && bundled.length > 0)) problems.push(`package.json gives ${field} (${bundled === true ? 'every dependency' : bundled.join(', ')}): a bundled package is not in the list, so its file is fixed by no checksum of its own`);
  }
  if (![2, 3].includes(shrinkwrap.lockfileVersion)) problems.push(`lockfileVersion is ${JSON.stringify(shrinkwrap.lockfileVersion)}; npm 7 and later write 2 or 3`);
  const packages = shrinkwrap.packages;
  if (packages === undefined || typeof packages !== 'object') return [...problems, 'it has no "packages" table'];
  const root = packages[''];
  if (root === undefined) problems.push('its "packages" table has no root entry ("")');
  else {
    for (const field of ['name', 'version']) if (root[field] !== packageJson[field]) problems.push(`the root entry gives ${field} ${JSON.stringify(root[field] ?? null)} and package.json gives ${JSON.stringify(packageJson[field] ?? null)}`);
    if (root.devDependencies !== undefined) problems.push(`the root entry lists devDependencies (${Object.keys(root.devDependencies).join(', ')}): a shrinkwrap of a published package lists runtime dependencies only`);
    for (const field of ['dependencies', 'optionalDependencies', 'peerDependencies']) {
      const listed = root[field] ?? {};
      const declared = packageJson[field] ?? {};
      for (const name of new Set([...Object.keys(listed), ...Object.keys(declared)])) {
        if (listed[name] !== declared[name]) problems.push(`the root entry's ${field} gives ${name} as ${JSON.stringify(listed[name] ?? null)} and package.json declares ${JSON.stringify(declared[name] ?? null)}`);
      }
    }
  }
  for (const [at, entry] of Object.entries(packages)) {
    if (at === '') continue;
    const label = `${at.replace(/^(?:.*\/)?node_modules\//, '')}${entry.version ? ` ${entry.version}` : ''} (${at})`;
    // An alias (`cjs: npm:real@1`) sits at its own name and gives the package it is as `name`.
    const realName = entry.name ?? at.replace(/^(?:.*\/)?node_modules\//, '');
    if (entry.link === true) problems.push(`${label} is a link to a folder`);
    if (entry.dev === true || entry.devOptional === true) problems.push(`${label} is a development package: a shrinkwrap of a published package lists runtime packages only`);
    if (typeof entry.version !== 'string') problems.push(`${label} has no version`);
    if (typeof entry.resolved !== 'string' || !entry.resolved.startsWith(registry)) problems.push(`${label} comes from ${entry.resolved === undefined ? 'no address' : entry.resolved}, not from ${registry} (a git repository, a web address and a local path are refused)`);
    else if (typeof entry.version === 'string' && entry.resolved !== registryUrl(realName, entry.version, registry)) problems.push(`${label} comes from ${entry.resolved}, which is not the registry's file of ${realName} ${entry.version}`);
    // 64 bytes of sha512 are 88 characters of base64, the last two "=".
    if (typeof entry.integrity !== 'string' || !/^sha512-[A-Za-z0-9+/]{86}==$/.test(entry.integrity)) problems.push(`${label} has no integrity value (a sha512 checksum of its file)`);
  }
  for (const field of ['dependencies', 'optionalDependencies']) {
    for (const [name, range] of Object.entries(packageJson[field] ?? {})) {
      const top = packages[`node_modules/${name}`];
      if (top === undefined) {
        if (field === 'dependencies') problems.push(`package.json declares ${name} "${range}", and the shrinkwrap places no ${name} at node_modules/${name}`);
        continue;
      }
      // `npm:real@^1.0.0` is an alias: the package at this name must be `real`, in `^1.0.0`.
      const alias = /^npm:(@?[^@]+)@(.+)$/.exec(range);
      const wanted = alias === null ? range : alias[2];
      if (alias !== null && top.name !== alias[1]) problems.push(`package.json declares ${name} "${range}", and the shrinkwrap places ${top.name ?? name} at node_modules/${name}`);
      if (semver.validRange(wanted) === null) problems.push(`package.json declares ${name} as "${range}", which is no version range a shrinkwrap can be judged against`);
      else if (typeof top.version === 'string' && !semver.satisfies(top.version, wanted)) problems.push(`package.json declares ${name} "${range}", and the shrinkwrap places ${name} ${top.version}`);
    }
  }
  // npm installs a peer with the module, so the list pins one, at the version the importer gives it: the range the module declares for it must hold.
  for (const [name, range] of Object.entries(packageJson.peerDependencies ?? {})) {
    const top = packages[`node_modules/${name}`];
    const optional = packageJson.peerDependenciesMeta?.[name]?.optional === true;
    if (top === undefined) {
      if (!optional) problems.push(`package.json declares the peer ${name} "${range}", and the shrinkwrap places no ${name} at node_modules/${name}`);
    } else if (semver.validRange(range) === null) problems.push(`package.json declares the peer ${name} as "${range}", which is no version range a shrinkwrap can be judged against`);
    else if (typeof top.version === 'string' && !semver.satisfies(top.version, range)) problems.push(`package.json declares the peer ${name} "${range}", and the shrinkwrap places ${name} ${top.version}`);
  }
  return problems;
}

/**
 * npm's own overrides for the engine's audit overrides (pnpm's keys: `name`, `name@range`, `parent>name`, `parent@range>name@range`): a key
 * with parents nests under each, as npm writes it. An override of a package the module itself depends on is left out, since npm refuses one
 * whose value differs from the dependency's own range (EOVERRIDE); the audit check of the list still judges that package. Returns
 * { overrides, leftOut }.
 */
export function npmOverrides({ list, manifest }) {
  const direct = new Set(['dependencies', 'optionalDependencies', 'peerDependencies'].flatMap((field) => Object.keys(manifest[field] ?? {})));
  const overrides = {};
  const leftOut = [];
  for (const { key, value } of list) {
    const segments = segmentsOf(key);
    if (segments.length === 1 && direct.has(segments[0].name)) {
      leftOut.push(key);
      continue;
    }
    let into = overrides;
    for (const [at, { name, range }] of segments.entries()) {
      const spec = range === undefined ? name : `${name}@${range}`;
      if (at === segments.length - 1) {
        if (typeof into[spec] === 'object') into[spec]['.'] = value;
        else into[spec] = value;
      } else {
        if (typeof into[spec] === 'string') into[spec] = { '.': into[spec] };
        into[spec] ??= {};
        into = into[spec];
      }
    }
  }
  return { overrides, leftOut };
}

const UNRESOLVABLE = /^(workspace|file|link|catalog|portal|git|git\+[a-z]+|https?):/;

/** npm makes the list: what npm would pick today, for a person to run; no release calls it. Returns { shrinkwrap, leftOut }. */
export function listByNpm({ folder, manifest, audit, registry }) {
  for (const field of ['dependencies', 'optionalDependencies', 'peerDependencies']) {
    for (const [name, range] of Object.entries(manifest[field] ?? {})) {
      if (UNRESOLVABLE.test(String(range))) throw new Refusal(`${manifest.name} gives ${field}.${name} as "${range}", which the npm registry cannot resolve: a list npm makes holds registry packages only.`);
    }
  }
  const { overrides, leftOut } = npmOverrides({ list: audit, manifest });
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'lf-npm-list-'));
  try {
    const project = path.join(scratch, 'project');
    fs.mkdirSync(project);
    const standing = { name: manifest.name, version: manifest.version };
    for (const field of ['dependencies', 'optionalDependencies', 'peerDependencies', 'peerDependenciesMeta', 'engines']) if (manifest[field] !== undefined) standing[field] = manifest[field];
    // npm applies overrides only in the root package.json of a project, and here the package is that root. The module's own overrides are
    // the ones the move wrote from data/npm-overrides.json.
    const own = manifest.overrides ?? {};
    for (const key of Object.keys(own)) if (key in overrides) throw new Refusal(`${manifest.name} gives the npm override "${key}" in package.json, and the audit overrides give one for "${key}" too; npm takes one per key.`);
    if (Object.keys(own).length + Object.keys(overrides).length > 0) standing.overrides = { ...own, ...overrides };
    fs.writeFileSync(path.join(project, 'package.json'), `${JSON.stringify(standing, null, 2)}\n`);
    const npmArgs = ['install', '--package-lock-only', '--ignore-scripts', '--no-audit', '--no-fund', '--no-update-notifier', '--registry', registry];
    console.log(`npm ${npmArgs.join(' ')}   (in ${project}: the package.json of ${path.relative(process.cwd(), folder) || folder} without its development packages, with ${Object.keys(overrides).length} audit overrides as npm overrides${Object.keys(own).length > 0 ? ` and its own ${JSON.stringify(own)}` : ''})`);
    const ran = spawnSync('npm', npmArgs, { cwd: project, env: npmEnvironment(path.join(scratch, 'home')), encoding: 'utf8', timeout: 15 * 60 * 1000 });
    if (ran.status !== 0) throw new Refusal(`${ran.stdout ?? ''}${ran.stderr ?? ''}${ran.error?.message ?? ''}\nExpected npm to make the list of ${manifest.name} ${manifest.version}; npm failed (above, exit ${ran.status}).`);
    const shrinkwrap = JSON.parse(fs.readFileSync(path.join(project, 'package-lock.json'), 'utf8'));
    return { shrinkwrap, leftOut };
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
}

function run(args) {
  const [givenFolder, mode, ...rest] = args;
  const usage = 'usage: node scripts/make-shrinkwrap.mjs <module folder> --lock <pnpm-lock.yaml> [--registry <url>]   (a release: the list of the tree the tests ran on)\n       node scripts/make-shrinkwrap.mjs <module folder> --npm [--registry <url>]   (what npm would pick today, for a person to look at)';
  if (givenFolder === undefined || !['--npm', '--lock'].includes(mode) || (mode === '--lock' && (rest[0] === undefined || (rest.length > 1 && (rest[1] !== '--registry' || rest[2] === undefined || rest.length > 3)))) || (mode === '--npm' && rest.length > 0 && (rest[0] !== '--registry' || rest[1] === undefined))) throw new Refusal(usage);
  // Real paths on both sides: a shell's path can pass through a link, as macOS's /var does to /private/var.
  const folder = fs.realpathSync(givenFolder);
  const root = fs.realpathSync(path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..'));
  const inActions = (process.env.GITHUB_ACTIONS ?? '') !== '';
  const manifest = JSON.parse(fs.readFileSync(path.join(folder, 'package.json'), 'utf8'));
  const semver = loadSemver(root);
  const auditAt = path.join(root, 'audit-overrides.json');
  if (!fs.existsSync(auditAt)) throw new Refusal(`Expected ${auditAt}, the engine's audit overrides with the commit they were taken from; found none. The move writes it, and no list is made without it.`);
  const audit = readOverrides(fs.readFileSync(auditAt, 'utf8'), auditAt).list;
  let shrinkwrap;
  let registry = REGISTRY;
  let from;
  const notes = [];
  if (mode === '--npm') {
    registry = rest[1] === undefined ? REGISTRY : rest[1].replace(/\/?$/, '/');
    if (registry !== REGISTRY && inActions) throw new Refusal(`Expected the npm registry, ${REGISTRY}, in GitHub Actions, where a release runs; found --registry ${registry}.`);
    const made = listByNpm({ folder, manifest, audit, registry });
    shrinkwrap = made.shrinkwrap;
    from = `npm itself, against ${registry}`;
    for (const key of made.leftOut) notes.push(`the audit override "${key}" names a package ${manifest.name} depends on itself, so it is not given to npm (npm refuses one that differs from the dependency's range); the check below judges that package against it`);
  } else {
    const lockAt = path.resolve(rest[0]);
    // Another registry's addresses, for a test's loopback registry only: a release lists the npm registry's files.
    if (rest[2] !== undefined) {
      registry = rest[2].replace(/\/?$/, '/');
      if (inActions || !/^http:\/\/127\.0\.0\.1:\d+\/$/.test(registry)) throw new Refusal(`Expected --registry with --lock to be an http address on 127.0.0.1, for a test, and only outside GitHub Actions; found ${registry}.`);
    }
    if (!fs.existsSync(lockAt)) throw new Refusal(`Expected ${lockAt}, the lock file of the install; found none.`);
    const importer = path.relative(root, folder).split(path.sep).join('/');
    const made = makeShrinkwrap({ lock: readFullLock(fs.readFileSync(lockAt, 'utf8')), importer, manifest, offline: process.env.LF_OFFLINE_PROOF === '1', lockFolder: path.dirname(lockAt), registry });
    shrinkwrap = made.shrinkwrap;
    from = `${lockAt}, by this script (the lock file the module's tests ran on)`;
    for (const standIn of made.standIns) notes.push(`stood in for: ${standIn}`);
  }
  for (const note of notes) console.log(note);
  const problems = checkShrinkwrap({ shrinkwrap, packageJson: manifest, semver, registry });
  for (const each of checkShrinkwrapPackages({ shrinkwrap, overrides: audit, semver }).broken) problems.push(brokenText({ ...each, cause: 'the list holds it' }));
  if (problems.length > 0) throw new Refusal(`The npm-shrinkwrap.json made by ${from} for ${manifest.name} is not fit to publish:\n  ${problems.join('\n  ')}`);
  const file = path.join(folder, 'npm-shrinkwrap.json');
  fs.writeFileSync(file, `${JSON.stringify(shrinkwrap, null, 2)}\n`);
  const entries = Object.values(shrinkwrap.packages).slice(1);
  console.log(`wrote ${path.relative(root, file)}: ${entries.length} packages of ${manifest.name} ${manifest.version} (${entries.filter((entry) => entry.peer === true).length} of them peers), each with a sha512 checksum and a ${registry} address, checked against ${audit.length} audit overrides, made by ${from}`);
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
