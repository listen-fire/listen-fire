// The audit overrides of the main repository's root package.json (`pnpm.overrides`) hold certain dependencies to patched versions. A module
// written out as a repository of its own would lose them and resolve the versions the main repository deliberately avoids, so the move copies
// the ones that apply to a package in the module's own dependency closure, read from the main repository's lock file, and only those.
//
// The closure of a module is every package its install reaches: all the fields of its own dependency lists, then for each package the lock
// file gives its dependencies. A workspace package it links to (an engine package, which the written repository installs as a published
// package) adds that package's own `dependencies` and `optionalDependencies`, not its development ones.

import path from 'node:path';

const FIELDS = ['dependencies', 'devDependencies', 'optionalDependencies'];
const RUNTIME_FIELDS = ['dependencies', 'optionalDependencies'];

const unquote = (text) => text.replace(/^'|'$/g, '');
// `3.649.0(peer@1)` is `3.649.0`; an aliased dependency `real@1.2.3` names its real package.
const versionOf = (value) => unquote(value).split('(')[0];

/** The lock file's importers (workspace projects) and snapshots (installed packages), each with the packages it depends on. */
export function parseLock(text) {
  const importers = new Map();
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
    if (section !== 'importers' && section !== 'snapshots') continue;
    const key = /^ {2}(\S.*):(?: \{\})?$/.exec(line);
    if (key !== null) {
      field = undefined;
      owner = section === 'importers' ? { path: unquote(key[1]), deps: [] } : { id: versionOf(key[1]), deps: [] };
      if (section === 'importers') importers.set(owner.path, owner);
      else snapshots.set(owner.id, [...(snapshots.get(owner.id) ?? []), owner]);
      continue;
    }
    if (owner === undefined) continue;
    const heading = /^ {4}(\w+):/.exec(line);
    if (heading !== null) {
      field = heading[1];
      continue;
    }
    if (section === 'importers') {
      const named = /^ {6}(\S.*):$/.exec(line);
      if (named !== null) dependency = unquote(named[1]);
      const version = /^ {8}version: (\S+)$/.exec(line);
      if (version !== null && FIELDS.includes(field)) owner.deps.push({ field, name: dependency, value: versionOf(version[1]) });
    } else {
      const entry = /^ {6}(\S.*?): (\S+)$/.exec(line);
      if (entry !== null && RUNTIME_FIELDS.includes(field)) owner.deps.push({ field, name: unquote(entry[1]), value: versionOf(entry[2]) });
    }
  }
  return { importers, snapshots };
}

// What a dependency's lock value names: a workspace project, or a package id (name@version).
export function target(dependency, from) {
  const { name, value } = dependency;
  if (value.startsWith('link:')) return { importer: path.posix.join(from, value.slice('link:'.length)) };
  const aliased = /^(@?[^@]+)@(.+)$/.exec(value);
  return aliased === null ? { id: `${name}@${value}`, name, version: value } : { id: value, name: aliased[1], version: aliased[2] };
}

/**
 * Each package name the module's install reaches, with the versions the lock holds, and how many dependency lines it walked (`edges`).
 * `importer` is the module's folder in the main repository.
 */
export function closureOf(lock, importer) {
  const names = new Map();
  let edges = 0;
  const seenImporters = new Set();
  const seenIds = new Set();
  const visitId = (id, name, version) => {
    if (seenIds.has(id)) return;
    seenIds.add(id);
    names.set(name, new Set([...(names.get(name) ?? []), version]));
    for (const snapshot of lock.snapshots.get(id) ?? []) {
      for (const dependency of snapshot.deps) {
        edges += 1;
        visitDependency(dependency, undefined);
      }
    }
  };
  const visitImporter = (path, fields) => {
    if (seenImporters.has(path)) return;
    seenImporters.add(path);
    for (const dependency of lock.importers.get(path)?.deps ?? []) {
      if (!fields.includes(dependency.field)) continue;
      edges += 1;
      visitDependency(dependency, path);
    }
  };
  const visitDependency = (dependency, from) => {
    const reached = target(dependency, from ?? '.');
    if (reached.importer !== undefined) visitImporter(reached.importer, RUNTIME_FIELDS);
    else visitId(reached.id, reached.name, reached.version);
  };
  visitImporter(importer, FIELDS);
  return { names, edges };
}

// `fast-xml-parser@>=4.0.0 <4.5.5` is the package fast-xml-parser; `a@1>b` is b under a. A `>` inside a range (`>=4`, `> 4`) is not a parent separator.
export function overriddenName(key) {
  const separators = [...key.matchAll(/(?<![<>=\s|])>(?=@?[a-zA-Z])/g)];
  const last = separators.length === 0 ? key : key.slice(separators[separators.length - 1].index + 1);
  const at = last.indexOf('@', 1);
  return at < 0 ? last : last.slice(0, at);
}

/**
 * The overrides that apply to a package in the closure, sorted by key so the same commit always gives the same list.
 * Each: { key, value, name, versions } (the versions of that package the lock holds).
 */
export function overridesInClosure({ overrides, closure }) {
  return Object.entries(overrides ?? {})
    .map(([key, value]) => ({ key, value, name: overriddenName(key), versions: [...(closure.get(overriddenName(key)) ?? [])].sort() }))
    .filter((each) => each.versions.length > 0)
    .sort((a, b) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
}
