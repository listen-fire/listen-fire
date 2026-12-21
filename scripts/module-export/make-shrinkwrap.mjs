#!/usr/bin/env node
// A process module is installed by npm on a person's machine, so each published version carries npm's own fixed list of what it installs:
// npm-shrinkwrap.json. It lists every runtime package of the module's dependency tree with the version npm will place, the URL it comes from
// and the checksum (integrity) of its file, so one published version always installs the same packages, and npm refuses a file whose checksum
// differs. This script makes it from the pnpm-lock.yaml of the install that honoured the engine's audit overrides, and checks one.
//
//   node scripts/make-shrinkwrap.mjs <module folder> [--lock <pnpm-lock.yaml>]
//       writes <module folder>/npm-shrinkwrap.json: the module's dependencies and optionalDependencies and everything they reach, no
//       development package. pack-module.mjs checks the packed copy with checkShrinkwrap below.
//
// What it is made from, and how that differs from npm making it itself (npm install --package-lock-only), so a reader knows what the list's own
// check (a real npm install) will test:
//   - the packages, their versions, their checksums and what depends on what are the install's: pnpm-lock.yaml, as the install resolved it.
//     In a release that install resolved against the npm registry; in the offline proof it resolved against this machine's pnpm store, with the
//     proof's holds and pins (offline-pins.mjs), and the engine's own packages are the tarballs packed from the checkout (stood in below).
//   - the tree (which package sits at which node_modules path) is laid out here, the nearest place that gives every package the version that
//     asked for it, and not by npm's own placement, so it may differ from the one npm would make.
//   - a package's `dependencies` hold the exact version the install resolved, not the range the package declares (the lock has only the former).
//   - a peer dependency pnpm resolved is an ordinary dependency here, and the peers a package declares are not recorded.
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { Refusal, loadSemver } from './load-semver.mjs';

const unquote = (text) => text.replace(/^'|'$/g, '');
const REGISTRY = 'https://registry.npmjs.org/';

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

const registryUrl = (name, version) => `${REGISTRY}${name}/-/${name.split('/').pop()}-${version}.tgz`;
const sha512Of = (file) => `sha512-${crypto.createHash('sha512').update(fs.readFileSync(file)).digest('base64')}`;
const parentPath = (at) => at.replace(/\/?node_modules\/(?:@[^/]+\/)?[^/]+$/, '');
const sortedObject = (map) => Object.fromEntries([...map].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)));

/**
 * The shrinkwrap of `manifest` (the module's package.json), from the importer `importer` of the lock `lock` (readFullLock).
 * `offline`, true only in the offline proof, lets a package that the lock gives as a local tarball stand in for the registry's:
 * it is written with the registry's address and the checksum of that tarball, and listed in `standIns`.
 * Returns { shrinkwrap, standIns }.
 */
export function makeShrinkwrap({ lock, importer, manifest, offline = false, lockFolder = '.' }) {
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
    let resolved = registryUrl(realName, actual);
    let integrity = info.integrity;
    if (info.tarball !== undefined) {
      if (!offline || !info.tarball.startsWith('file:')) throw new Refusal(`${realName}@${actual} (${where}) comes from ${info.tarball}, not the npm registry: a shrinkwrap lists registry packages with a checksum only.`);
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
  const needed = new Set();
  const walk = (list) => {
    for (const edge of list) {
      if (edge.optional || needed.has(edge.at)) continue;
      needed.add(edge.at);
      walk(edges.get(edge.at) ?? []);
    }
  };
  walk(rootEdges);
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
      ...(needed.has(at) ? {} : { optional: true }),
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
export function checkShrinkwrap({ shrinkwrap, packageJson, semver }) {
  const problems = [];
  if (![2, 3].includes(shrinkwrap.lockfileVersion)) problems.push(`lockfileVersion is ${JSON.stringify(shrinkwrap.lockfileVersion)}; npm 7 and later write 2 or 3`);
  const packages = shrinkwrap.packages;
  if (packages === undefined || typeof packages !== 'object') return [...problems, 'it has no "packages" table'];
  const root = packages[''];
  if (root === undefined) problems.push('its "packages" table has no root entry ("")');
  else {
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
    if (entry.link === true) problems.push(`${label} is a link to a folder`);
    if (entry.dev === true || entry.devOptional === true) problems.push(`${label} is a development package: a shrinkwrap of a published package lists runtime packages only`);
    if (typeof entry.version !== 'string') problems.push(`${label} has no version`);
    if (typeof entry.resolved !== 'string' || !entry.resolved.startsWith(REGISTRY)) problems.push(`${label} comes from ${entry.resolved === undefined ? 'no address' : entry.resolved}, not from ${REGISTRY} (a git repository, a web address and a local path are refused)`);
    if (typeof entry.integrity !== 'string' || !/^sha512-[A-Za-z0-9+/]+={0,2}$/.test(entry.integrity)) problems.push(`${label} has no integrity value (a sha512 checksum of its file)`);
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
  return problems;
}

function run(args) {
  const [givenFolder, ...rest] = args;
  if (givenFolder === undefined) throw new Refusal('usage: node scripts/make-shrinkwrap.mjs <module folder> [--lock <pnpm-lock.yaml>]');
  // Real paths on both sides: a shell's path can pass through a link, as macOS's /var does to /private/var.
  const folder = fs.realpathSync(givenFolder);
  const root = fs.realpathSync(path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..'));
  const lockAt = rest[0] === '--lock' ? path.resolve(rest[1]) : path.join(root, 'pnpm-lock.yaml');
  if (!fs.existsSync(lockAt)) throw new Refusal(`Expected ${lockAt}, the lock file of the install; found none.`);
  const offline = process.env.LF_OFFLINE_PROOF === '1';
  if (offline && (process.env.GITHUB_ACTIONS ?? '') !== '') throw new Refusal('Expected no LF_OFFLINE_PROOF in GitHub Actions, which makes the shrinkwrap a release publishes; found LF_OFFLINE_PROOF=1. Unset it.');
  const manifest = JSON.parse(fs.readFileSync(path.join(folder, 'package.json'), 'utf8'));
  const importer = path.relative(root, folder).split(path.sep).join('/');
  const { shrinkwrap, standIns } = makeShrinkwrap({ lock: readFullLock(fs.readFileSync(lockAt, 'utf8')), importer, manifest, offline, lockFolder: path.dirname(lockAt) });
  const problems = checkShrinkwrap({ shrinkwrap, packageJson: manifest, semver: loadSemver(root) });
  if (problems.length > 0) throw new Refusal(`The shrinkwrap made from ${lockAt} for ${manifest.name} is not fit to publish:\n  ${problems.join('\n  ')}`);
  const file = path.join(folder, 'npm-shrinkwrap.json');
  fs.writeFileSync(file, `${JSON.stringify(shrinkwrap, null, 2)}\n`);
  console.log(`wrote ${path.relative(root, file)}: ${Object.keys(shrinkwrap.packages).length - 1} packages of ${manifest.name} ${manifest.version}, each with a sha512 checksum, from ${lockAt}`);
  for (const standIn of standIns) console.log(`stood in for: ${standIn}`);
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
