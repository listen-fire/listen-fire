#!/usr/bin/env node
// A process module's npm tarball carries npm-shrinkwrap.json, the list of every package it needs, each with its checksum. `listen-fire add`
// installs a Node module from that list and nothing else: it writes the lock of a staging folder from the list (the list's tree laid beside the
// module), runs `npm ci` with install scripts off, and compares what npm placed with the list. This proves, before a release uploads anything,
// that the same install of this tarball gives exactly the list: it builds the same staging folder, runs the same npm command line, and compares
// npm's record and the folders on the disk with the list. Any package more, less or different is named, and the run fails.
//
//   node scripts/install-matches-shrinkwrap.mjs <tarball> [--registry <url>] [--sha512-to <file>]
//
// The registry is https://registry.npmjs.org/ unless named. --sha512-to appends one line, sha512=<the file's sha512, as npm writes it>, to the
// file named, once the gate has passed: a release's verify job names $GITHUB_OUTPUT, so that the job that publishes can hold the file it is given
// to the one the gate passed (scripts/publish-module.sh --gate-passed) and install no package itself.
import { spawn } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import zlib from 'node:zlib';
import { Refusal, loadSemver } from './load-semver.mjs';

export const NPM_REGISTRY = 'https://registry.npmjs.org/';
const NPM_TIMEOUT_MS = 15 * 60 * 1000;
const SHRINKWRAP = 'npm-shrinkwrap.json';
// listen-fire's own names, as node_install.rs gives them.
const STAGING_NAME = 'lf-node-module';
const PLACED_RECORD = 'node_modules/.package-lock.json';
// What listen-fire runs, as node_install.rs gives it; npm_in adds the last two to every npm command.
export const LISTEN_FIRE_CI = ['ci', '--ignore-scripts', '--omit=dev', '--no-audit', '--no-fund', '--install-strategy=hoisted', '--legacy-peer-deps=false'];
const inFolder = (folder) => ['--prefix', folder, '--workspaces=false'];

const isPart = (part) => /^[a-z0-9][a-z0-9\-._~]*$/.test(part);
export const isPackageName = (text) => text.length <= 214 && (text.startsWith('@') ? /^@([^/]+)\/([^/]+)$/.test(text) && text.slice(1).split('/').every(isPart) : isPart(text));
export function isIntegrity(text) {
  if (typeof text !== 'string' || !text.startsWith('sha512-')) return false;
  const encoded = text.slice('sha512-'.length);
  const bytes = Buffer.from(encoded, 'base64');
  return bytes.length === 64 && bytes.toString('base64') === encoded;
}

/** The place of a package in a node_modules tree read as the package names along it; undefined for any other path. */
export function namesAlong(at) {
  if (!at.startsWith('node_modules/')) return undefined;
  const names = at.slice('node_modules/'.length).split('/node_modules/');
  return names.every(isPackageName) ? names : undefined;
}

const lastName = (at) => at.split('node_modules/').at(-1);

/** The file name `npm pack` gives a package: listen-fire names the staging folder's dependency after it. */
export const packFileName = ({ name, version }) => `${name.replace(/^@/, '').replace('/', '-')}-${version}.tgz`;

/** An origin a list's addresses must all be on: https, or http on this machine's loopback for a test's registry. */
function originOf(address) {
  try {
    const url = new URL(address);
    if (url.protocol === 'https:' || (url.protocol === 'http:' && url.hostname === '127.0.0.1')) return url.origin;
  } catch {}
  return undefined;
}

/**
 * The list read and checked before npm installs anything, as listen-fire's pinned_tree and every_dependency_pinned do: every entry is a
 * package from the registry, at an address on it, with one sha512 checksum, never a link; and every package the module or a listed package
 * depends on (a non-optional peer included) is listed where Node looks for it, so npm chooses nothing by range. Returns { packages, entries }:
 * `packages` maps each place to { version, integrity, mayBeAbsent }, and `entries` holds the list's entries as written.
 */
const MOST_U64 = 2n ** 64n - 1n;
// listen-fire's semver::Version::parse: a version as Semantic Versioning 2.0.0 writes it, nothing around it, each number one that fits in 64 bits.
const isVersion = (text) => {
  const parts = typeof text === 'string' ? /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-(?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*)(?:\.(?:0|[1-9]\d*|\d*[a-zA-Z-][0-9a-zA-Z-]*))*)?(?:\+[0-9a-zA-Z-]+(?:\.[0-9a-zA-Z-]+)*)?$/.exec(text) : null;
  return parts !== null && parts.slice(1, 4).every((number) => BigInt(number) <= MOST_U64);
};
// A lock field as npm reads it, as JavaScript does: `"link": 1` is a link.
const truthy = (value) => Boolean(value);
const shown = (text) => JSON.stringify(text);

/**
 * What npm reads as a version, a range or a tag of the package of that name on the registry, as listen-fire's is_registry_range. Every other
 * form npm takes (git, a web address, `file:`, `link:`, `workspace:`, an `npm:` alias, a path or a file name) names another host, another
 * package or a place on this machine, which npm acts on before `npm ci` compares the lock.
 */
export function isRegistryRange(spec) {
  return typeof spec === 'string' && /^[A-Za-z0-9 .\-+^~<>=|*]*$/.test(spec) && spec.trim() !== '' && !spec.startsWith('.') && !['.tgz', '.tar', '.tar.gz'].some((file) => spec.toLowerCase().endsWith(file));
}

/**
 * A refusal that names the refusal listen-fire gives for the same package, so that an author can look it up: listen-fire's codes are kept
 * across its releases.
 */
export const asListenFire = (code, text) => `${text} (listen-fire refuses it as ${code})`;
const refusedAs = (code, text) => new Refusal(asListenFire(code, text));
const TREE_DIFFERS = 'NODE_MODULE_TREE_DIFFERS';
const PACKAGE_DIFFERS = 'NODE_MODULE_PACKAGE_DIFFERS';

/** Each dependency, optional dependency and peer dependency of the module and of every listed package is a range of a registry package under its own name, as listen-fire's every_dependency_from_the_registry. */
function everyDependencyFromTheRegistry({ entries, manifest, whose }) {
  const listed = Object.entries(entries).map(([at, entry]) => [namesAlong(at).at(-1), entry]);
  for (const [who, fields] of [[manifest.name, manifest], ...listed]) {
    for (const field of ['dependencies', 'optionalDependencies', 'peerDependencies']) {
      const deps = fields[field];
      if (deps === undefined) continue;
      if (deps === null || typeof deps !== 'object' || Array.isArray(deps)) throw refusedAs(TREE_DIFFERS, `${whose} gives ${who} a "${field}" that is not an object`);
      const found = Object.entries(deps).find(([, spec]) => !isRegistryRange(spec));
      if (found !== undefined) throw refusedAs(TREE_DIFFERS, `${who} gives ${shown(found[0])} in its ${field} as ${typeof found[1] === 'string' ? shown(found[1]) : JSON.stringify(found[1])}, which is not a version or a range of a package on the registry, so npm would fetch it from where it points before it checks the lock`);
    }
  }
}

// npm unpacks an entry marked hasShrinkwrap first and reads that package's own npm-shrinkwrap.json, whose packages come from any
// address and are held to no checksum of this list; the registry record's _hasShrinkwrap is a different thing and is not read here.
function refuseOwnShrinkwrap(entry, whose) {
  for (const mark of ['hasShrinkwrap', '_hasShrinkwrap']) {
    if (entry[mark] !== undefined && entry[mark] !== false) throw refusedAs(TREE_DIFFERS, `${whose} as carrying ${mark}, so npm would read that package's own list of packages, which this list does not pin`);
  }
}

export function pinnedTree({ shrinkwrap, manifest, registry }) {
  const top = manifest.name;
  const whose = `${top}@${manifest.version}'s ${SHRINKWRAP}`;
  const origin = originOf(registry);
  if (origin === undefined) throw new Refusal(`Expected the registry to be an https address (or http on 127.0.0.1, for a test); found ${registry}.`);
  const listed = shrinkwrap.packages;
  if (listed === null || typeof listed !== 'object' || Array.isArray(listed)) throw refusedAs(TREE_DIFFERS, `${whose} has no "packages": it is not a lock npm 7 or later wrote`);
  const packages = new Map();
  const entries = {};
  for (const [at, entry] of Object.entries(listed)) {
    if (at === '') {
      refuseOwnShrinkwrap(entry, `${whose} lists the module itself`);
      continue;
    }
    const names = namesAlong(at);
    if (names === undefined) throw refusedAs(TREE_DIFFERS, `${whose} places a package at ${at}, which is not a place in node_modules`);
    if (at === `node_modules/${top}`) throw refusedAs(TREE_DIFFERS, `${whose} lists ${top} itself`);
    const label = `${names.at(-1)}@${entry.version ?? ''}`;
    if (!isVersion(entry.version)) throw refusedAs(TREE_DIFFERS, `${whose} lists ${label} at ${at}, and its "version" is not a version`);
    if (truthy(entry.link)) throw refusedAs(TREE_DIFFERS, `${whose} lists ${label} at ${at} as a link to ${entry.resolved ?? ''}, not a package from the registry`);
    if (truthy(entry.bundleDependencies) || truthy(entry.bundledDependencies)) throw refusedAs(TREE_DIFFERS, `${whose} lists ${label} at ${at} as bundling packages inside its own file, which npm takes from that file, not from the registry`);
    refuseOwnShrinkwrap(entry, `${whose} lists ${label} at ${at}`);
    if (truthy(entry.inBundle)) throw refusedAs(TREE_DIFFERS, `${whose} lists ${label} at ${at} as bundled inside another package, which npm takes from that package's file, not from the registry`);
    if ((entry.integrity ?? '') === '') throw refusedAs(TREE_DIFFERS, `${whose} lists ${label} with no integrity value`);
    if (!isIntegrity(entry.integrity)) throw refusedAs(TREE_DIFFERS, `${whose} lists ${label} with the integrity value ${entry.integrity}, which is not one sha512 value`);
    if (originOf(entry.resolved ?? '') !== origin) throw refusedAs(TREE_DIFFERS, `${whose} lists ${label} from ${entry.resolved ?? ''}, which is not an address on the registry ${top} is installed from (${origin})`);
    if (entry.name !== undefined && entry.name !== names.at(-1)) throw refusedAs(TREE_DIFFERS, `${whose} lists ${label} at ${at} under the name ${JSON.stringify(entry.name)}: an npm alias names another package than its place`);
    packages.set(at, { version: entry.version, integrity: entry.integrity, mayBeAbsent: truthy(entry.dev) || truthy(entry.optional) || truthy(entry.devOptional), dev: entry.dev === true });
    entries[at] = entry;
  }
  everyDependencyFromTheRegistry({ entries, manifest, whose });
  // As listen-fire's every_dependency_pinned: npm asks the registry about a name the lock does not place before `npm ci` refuses, for a
  // package npm may leave out (optional, development) as well, and for an optional dependency; an optional peer is the one name it does not ask.
  const topPlace = `node_modules/${top}`;
  const dependents = [['', manifest], ...Object.entries(entries)];
  for (const [place, fields] of dependents) {
    const optionalPeer = (name) => fields.peerDependenciesMeta?.[name]?.optional === true;
    const names = (field) => (fields[field] !== null && typeof fields[field] === 'object' && !Array.isArray(fields[field]) ? Object.keys(fields[field]) : []);
    const needed = [...names('dependencies').map((name) => [name, '']), ...names('optionalDependencies').map((name) => [name, ' optionally']), ...names('peerDependencies').filter((name) => !optionalPeer(name)).map((name) => [name, ' as a peer'])];
    for (const [name, how] of needed) {
      let found = false;
      for (let at = place; ; ) {
        const candidate = at === '' ? `node_modules/${name}` : `${at}/node_modules/${name}`;
        if (packages.has(candidate) || candidate === topPlace) {
          found = true;
          break;
        }
        const cut = at.lastIndexOf('/node_modules/');
        if (cut >= 0) at = at.slice(0, cut);
        else if (at !== '') at = '';
        else break;
      }
      if (!found) throw refusedAs(TREE_DIFFERS, `${whose} pins no ${name}, which ${place === '' ? top : namesAlong(place).at(-1)} depends on${how}, so npm would choose its version by range`);
    }
  }
  return { packages, entries };
}

/** The staging folder's package.json and package-lock.json, as listen-fire's write_lock writes them. */
export function stagingFiles({ manifest, file, integrity, tree }) {
  const dependencies = { [manifest.name]: `file:${file}` };
  const top = { version: manifest.version, resolved: `file:${file}`, integrity };
  // npm links a package's commands from its lock entry's `bin`; listen-fire copies it only when it is an object, as here.
  for (const field of ['dependencies', 'optionalDependencies', 'peerDependencies', 'peerDependenciesMeta', 'bin']) {
    const value = manifest[field];
    if (value !== null && typeof value === 'object' && !Array.isArray(value)) top[field] = value;
  }
  const packages = { '': { name: STAGING_NAME, dependencies }, [`node_modules/${manifest.name}`]: top, ...tree.entries };
  return { packageJson: { name: STAGING_NAME, private: true, dependencies }, lock: { name: STAGING_NAME, lockfileVersion: 3, requires: true, packages } };
}

/**
 * A placed package's own package.json (`place` its place under `folder`), read as npm reads it: a leading byte order mark dropped, then
 * parsed. One that still is not a JSON object is refused by name: never read as a package with no scripts.
 */
export function placedManifest(folder, place) {
  let bytes = fs.readFileSync(path.join(folder, place, 'package.json'));
  if (bytes[0] === 0xef && bytes[1] === 0xbb && bytes[2] === 0xbf) bytes = bytes.subarray(3);
  let value;
  try {
    value = JSON.parse(bytes.toString('utf8'));
  } catch {}
  if (value === null || typeof value !== 'object' || Array.isArray(value)) throw new Refusal(`the package.json npm placed at ${place} is not a JSON object (read as npm reads it, a leading byte order mark dropped)`);
  return value;
}

/**
 * What is under a node_modules folder, by place. A package's folder is named by its own package.json: { name, version }; a link is { link: true };
 * anything else a node_modules folder may not hold is { stray: <what it is> }. Node looks a name up in a node_modules folder as a file before it
 * tries the folder, so a stray file such as node_modules/lodash.js, or a folder whose name starts with a dot, would run in place of a pinned
 * package. Only these may sit directly in a node_modules folder: a package's folder, a scope folder (@name) of packages, `.bin` (links that
 * point inside the top node_modules folder), and, at the top, npm's own record file.
 */
export function packagesOnDisk(folder, under = 'node_modules', top = path.join(folder, 'node_modules')) {
  const found = new Map();
  const at = path.join(folder, under);
  if (!fs.existsSync(at)) return found;
  const stray = (place, what) => found.set(place, { stray: what });
  for (const entry of fs.readdirSync(at, { withFileTypes: true })) {
    const here = `${under}/${entry.name}`;
    if (entry.name === '.bin') {
      if (!entry.isDirectory()) stray(here, 'a .bin that is not a folder');
      else
        for (const bin of fs.readdirSync(path.join(at, '.bin'), { withFileTypes: true })) {
          const lands = bin.isSymbolicLink() ? path.resolve(path.join(at, '.bin'), fs.readlinkSync(path.join(at, '.bin', bin.name))) : undefined;
          if (lands === undefined || lands === top || !lands.startsWith(`${top}${path.sep}`)) stray(`${here}/${bin.name}`, 'a .bin entry that is not a link pointing inside node_modules');
        }
      continue;
    }
    if (entry.name === '.package-lock.json' && under === 'node_modules' && entry.isFile()) continue;
    if (entry.name.startsWith('.')) {
      stray(here, entry.isDirectory() ? 'a folder whose name starts with a dot' : 'a file whose name starts with a dot');
      continue;
    }
    const scoped = entry.name.startsWith('@') && entry.isDirectory();
    const names = scoped ? fs.readdirSync(path.join(at, entry.name), { withFileTypes: true }).map((inner) => ({ entry: inner, name: `${entry.name}/${inner.name}` })) : [{ entry, name: entry.name }];
    for (const { entry: each, name } of names) {
      const place = `${under}/${name}`;
      if (each.isSymbolicLink()) {
        found.set(place, { link: true });
        continue;
      }
      if (each.name.startsWith('.')) {
        stray(place, each.isDirectory() ? 'a folder whose name starts with a dot' : 'a file whose name starts with a dot');
        continue;
      }
      if (!each.isDirectory()) {
        stray(place, 'a file');
        continue;
      }
      const manifestAt = path.join(folder, place, 'package.json');
      const own = fs.existsSync(manifestAt) ? placedManifest(folder, place) : {};
      found.set(place, { name: own.name, version: own.version });
      for (const [inner, value] of contentsOnDisk(folder, place, top)) found.set(inner, value);
    }
  }
  return found;
}

/**
 * A package's own files and folders, as listen-fire's compare_disk walks them: a `node_modules` folder among them, at any depth (Node looks in
 * `lib/node_modules` from `lib/`), is read as one; a link, or an entry that is neither a file nor a folder, is named.
 */
function contentsOnDisk(folder, under, top) {
  const found = new Map();
  for (const entry of fs.readdirSync(path.join(folder, under), { withFileTypes: true })) {
    const at = `${under}/${entry.name}`;
    if (entry.isSymbolicLink()) found.set(at, { stray: "a link inside a package's folder" });
    else if (entry.isDirectory() && entry.name === 'node_modules') for (const [inner, value] of packagesOnDisk(folder, at, top)) found.set(inner, value);
    else if (entry.isDirectory()) for (const [inner, value] of contentsOnDisk(folder, at, top)) found.set(inner, value);
    else if (!entry.isFile()) found.set(at, { stray: 'an entry that is neither a file nor a folder' });
  }
  return found;
}

/**
 * The module's own package.json and npm-shrinkwrap.json as npm placed them in the staging folder, held to the bytes the gate read out of the
 * packed file (`read`: { 'package.json': Buffer, 'npm-shrinkwrap.json': Buffer }). The gate judges the list from what it read; this is what
 * makes that the list npm unpacked. Returns the differences, each by file name.
 */
export function placedFilesDiffer({ folder, name, read }) {
  const sum = (bytes) => crypto.createHash('sha256').update(bytes).digest('hex');
  const problems = [];
  for (const [file, expected] of Object.entries(read)) {
    const at = path.join(folder, 'node_modules', name, file);
    const placed = fs.existsSync(at) ? fs.readFileSync(at) : undefined;
    if (placed === undefined) problems.push(`one file different: npm placed no ${file} in node_modules/${name}, and the gate read one out of the packed file`);
    else if (!placed.equals(expected)) problems.push(`one file different: the ${file} npm placed in node_modules/${name} (${placed.length} bytes, sha256 ${sum(placed)}) is not byte for byte the ${file} the gate read out of the packed file (${expected.length} bytes, sha256 ${sum(expected)})`);
  }
  return problems;
}

/**
 * Every difference between what is expected (`expected`, a map of place to { version, integrity, mayBeAbsent, name }) and npm's record of what
 * it placed (`placed`, the packages of node_modules/.package-lock.json) and the folders on the disk (`onDisk`, from packagesOnDisk). As
 * listen-fire's differences, with the disk compared as well; every difference is named, not only the first.
 */
export function differences({ placed, onDisk, expected, whose }) {
  const problems = [];
  const left = new Map(expected);
  for (const [at, entry] of Object.entries(placed)) {
    const label = `${lastName(at)}@${entry.version ?? ''}`;
    if (entry.link === true) {
      problems.push(`one package different: npm placed ${label} at ${at} as a link, which ${whose} does not pin`);
      left.delete(at);
      continue;
    }
    const pinned = left.get(at);
    if (pinned === undefined) {
      problems.push(`one package more: npm installed ${label} at ${at}, which ${whose} does not list`);
      continue;
    }
    left.delete(at);
    if (pinned.dev === true) problems.push(`one package different: npm placed ${label} at ${at}, which ${whose} marks dev: true; npm leaves such an entry out of an install, and the list does not count it`);
    if (entry.version !== pinned.version || entry.integrity !== pinned.integrity) problems.push(`one package different: npm installed ${label} with integrity ${entry.integrity ?? ''} at ${at}, and ${whose} pins ${lastName(at)}@${pinned.version} with integrity ${pinned.integrity}`);
  }
  for (const [at, pinned] of left) if (!pinned.mayBeAbsent) problems.push(`one package less: ${whose} pins ${lastName(at)}@${pinned.version} at ${at}, and npm did not install it`);
  for (const [at, found] of onDisk) {
    const pinned = expected.get(at);
    if (found.stray !== undefined) problems.push(`one entry more: the disk holds ${found.stray} at ${at}, which ${whose} does not account for (a node_modules folder holds only the folders of pinned packages, scope folders of them, .bin links that point inside, and npm's own record file)`);
    else if (found.link === true) problems.push(`one package different: the disk holds a link at ${at}, which ${whose} does not pin`);
    else if (pinned === undefined) problems.push(`one package more: the disk holds ${found.name ?? '?'}@${found.version ?? '?'} at ${at}, which ${whose} does not list`);
    else if (found.version !== pinned.version || found.name !== pinned.name) problems.push(`one package different: the disk holds ${found.name ?? '?'}@${found.version ?? '?'} at ${at}, and ${whose} pins ${pinned.name}@${pinned.version}`);
  }
  for (const [at, pinned] of expected) if (!pinned.mayBeAbsent && !onDisk.has(at) && placed[at] !== undefined) problems.push(`one package less: npm's record holds ${lastName(at)}@${pinned.version} at ${at}, and the disk holds no folder there`);
  return problems;
}

/**
 * The entries of the list that may be absent (development, optional) and that npm did not place, by name and version. They fail nothing, since
 * listen-fire's own rule lets npm leave any of them out (its platform, say); the check says which, so a reader sees what a tree is without.
 */
export function optionalLeftOut({ placed, expected }) {
  return [...expected].filter(([at, pinned]) => pinned.mayBeAbsent && placed[at] === undefined).map(([at, pinned]) => `${lastName(at)}@${pinned.version}`);
}

/** A host name as listen-fire reads one (installed.rs is_host_name): dot separated labels of 1 to 63 lower case letters, digits and `-`, none starting or ending with `-`, at most 253 in all. */
export const isHostName = (text) => typeof text === 'string' && text.length > 0 && text.length <= 253 && text.split('.').every((label) => /^[a-z0-9-]{1,63}$/.test(label) && !label.startsWith('-') && !label.endsWith('-'));

/**
 * The module's `lfNode` block, as listen-fire's hosts_agree reads it: exactly one of `reaches`, a list of host names, at least one, or
 * `reachesAnyHost: true`. listen-fire also holds the hosts to the list entry's, which must be host names; the entry this check prints takes
 * them from here, so a name that is not a host name is refused here. Returns { hosts } (undefined for any host), or { problem }.
 */
export function lfNodeOf(manifest) {
  const whose = `${manifest.name}@${manifest.version}'s package.json`;
  const problem = (text) => ({ problem: asListenFire('NODE_MODULE_HOSTS_DIFFER', text) });
  const block = manifest.lfNode;
  if (block === undefined) return problem(`${whose} has no "lfNode" block, which says the hosts the module reaches`);
  if (block === null || typeof block !== 'object' || Array.isArray(block)) return problem(`${whose} has an "lfNode" that is not an object`);
  const named = Object.hasOwn(block, 'reaches');
  if (named === Object.hasOwn(block, 'reachesAnyHost')) return problem(`${whose} "lfNode" must hold exactly one of "reaches" and "reachesAnyHost"; it holds ${named ? 'both' : 'neither'}`);
  if (!named) return block.reachesAnyHost === true ? { hosts: undefined } : problem(`${whose} "lfNode".reachesAnyHost must be true`);
  const hosts = block.reaches;
  if (!Array.isArray(hosts) || hosts.length === 0 || !hosts.every((host) => typeof host === 'string')) return problem(`${whose} "lfNode".reaches must be a list of host names, at least one`);
  const odd = hosts.find((host) => !isHostName(host));
  if (odd !== undefined) return problem(`${whose} "lfNode".reaches names ${shown(odd)}, which is not a host name (lower case letters, digits, "-", dots): the modules list entry gives the same hosts, and listen-fire refuses an entry whose hosts are not host names`);
  return { hosts };
}

/** The capabilities listen-fire lends, as Capability::LENT names them (capabilities.rs). */
export const LENT_CAPABILITIES = ['state', 'connect', 'models', 'files'];

// The install entry fields this check reads. Every entry the export writes gives them as plain top-level lines, `command` as one flow list.
const ENTRY_KEY = /^([A-Za-z_][A-Za-z0-9_]*):(?:[ \t]+(.*?))?[ \t]*$/;
const unquoted = (text) => {
  const plain = text.replace(/[ \t]+#.*$/, '').trim();
  if (/^"(?:[^"\\]|\\.)*"$/.test(plain)) return JSON.parse(plain);
  if (/^'(?:[^']|'')*'$/.test(plain)) return plain.slice(1, -1).replaceAll("''", "'");
  return plain;
};

/**
 * An install entry (lf-external*.yaml) read for the fields a start of the module checks: `name`, `kind`, `slot`, `command`, `url`, `module`,
 * `component`, the names `env` sets and the `capabilities` it declares (each once, as written; a flow list or a block list). Returns the fields, or { problem } when the text gives one of
 * them in a form this check does not read (a block list for `command`, or a multi-line value); listen-fire's YAML reader reads more forms, so such an entry is refused here, not judged.
 */
export function installEntryFields(text) {
  const fields = { env: [], capabilities: [] };
  const lines = text.split('\n');
  for (let index = 0; index < lines.length; index++) {
    const line = lines[index];
    if (/^[ \t]*(#.*)?$/.test(line) || /^[ \t]/.test(line)) continue;
    const key = ENTRY_KEY.exec(line);
    if (key === null) return { problem: `line ${index + 1} is not a top-level \`key: value\` line this check reads` };
    const [, name, value = ''] = key;
    if (name === 'env') {
      const flow = /^\{(.*)\}$/.exec(unquoted(value));
      if (flow !== null) fields.env.push(...flow[1].split(',').map((pair) => unquoted(pair.split(':')[0] ?? '')).filter((env) => env !== ''));
      else if (unquoted(value) !== '') return { problem: '`env` is not a mapping' };
      else
        for (let inner = index + 1; inner < lines.length && /^([ \t]+|$)/.test(lines[inner]); inner++) {
          const pair = /^[ \t]+([^:#]+):/.exec(lines[inner]);
          if (pair !== null) fields.env.push(unquoted(pair[1]));
        }
      continue;
    }
    if (name === 'capabilities') {
      const notAList = { problem: '`capabilities` is not a list of names such as [models]' };
      const flow = /^\[(.*)\]$/.exec(unquoted(value));
      let names;
      if (flow !== null) names = flow[1].split(',').map(unquoted).filter((part) => part !== '');
      else if (unquoted(value) !== '') return notAList;
      else {
        // A block list, one `- name` line each, as listen-fire's YAML reader reads it too.
        names = [];
        for (let inner = index + 1; inner < lines.length && /^([ \t]+|$)/.test(lines[inner]); inner++) {
          if (/^[ \t]*(#.*)?$/.test(lines[inner])) continue;
          const item = /^[ \t]+-[ \t]+(.*?)[ \t]*$/.exec(lines[inner]);
          if (item === null) return notAList;
          names.push(unquoted(item[1]));
        }
        // Nothing after the key is YAML's null, which listen-fire refuses as no list.
        if (names.length === 0) return notAList;
      }
      fields.capabilities = [...new Set(names)];
      continue;
    }
    if (!['name', 'kind', 'slot', 'command', 'url', 'module', 'component'].includes(name)) continue;
    if (name === 'command') {
      const flow = /^\[(.*)\]$/.exec(unquoted(value));
      if (flow === null) return { problem: '`command` is not one flow list such as [node, node_modules/<package>/dist/serve.js]' };
      fields.command = flow[1].split(',').map(unquoted).filter((part, at, all) => part !== '' || at < all.length - 1);
    } else fields[name] = unquoted(value);
  }
  return fields;
}

/** Whether an install entry may set `name` in the module's environment, as listen-fire's may_set (node_start.rs). */
export function maySet(name) {
  // Rust's to_ascii_uppercase: a letter outside ASCII stays as it is.
  const upper = name.replace(/[a-z]/g, (letter) => letter.toUpperCase());
  return !(['NODE_', 'LD_', 'DYLD_'].some((prefix) => upper.startsWith(prefix)) || ['PATH', 'MODULE_TOKEN', 'PORT', 'MODULE_SOCKET', 'LF_EXIT_WITH_PARENT', 'LF_HOST_URL', 'LF_HOST_TOKEN'].includes(upper));
}

/**
 * What a start of the module refuses in each of its install entries (lf-external*.yaml at the top of the package), checked here on the folder
 * npm placed, as listen-fire's NodeStart checks the folder it installed (node_start.rs): the entry is `kind: core` with a `slot`, its command
 * is [node, <file>, ...] with the file read from the module's folder (the staging folder here) a file inside the package once links are
 * followed, and its `env` sets nothing that changes what node or the system loads. Returns one problem per entry that breaks one.
 */
export function startProblems({ folder, name }) {
  const packageAt = path.join(folder, 'node_modules', name);
  const problems = [];
  const entries = fs.readdirSync(packageAt).filter((file) => /^lf-external(?:\.[a-z0-9_-]+)?\.yaml$/.test(file)).sort();
  if (entries.length === 0) problems.push(asListenFire('NODE_MODULE_START_UNREADABLE', `${name} holds no install entry (lf-external.yaml) at its top, which a modules list entry names as its "start"`));
  for (const file of entries) {
    const where = `${name}/${file}`;
    const fields = installEntryFields(fs.readFileSync(path.join(packageAt, file), 'utf8'));
    const unreadable = (text) => problems.push(asListenFire('NODE_MODULE_START_UNREADABLE', `${where} ${text}, so a start of the module is refused`));
    if (fields.problem !== undefined) {
      unreadable(`cannot be read by this check: ${fields.problem}`);
      continue;
    }
    if ((fields.name ?? '') === '') unreadable('gives no `name`');
    else if (['command', 'url', 'module', 'component'].filter((key) => fields[key] !== undefined).length !== 1) unreadable('needs exactly one of `command`, `url`, `module` or `component`');
    else if (fields.kind !== 'core' || (fields.slot ?? '') === '') problems.push(asListenFire('NODE_MODULE_ROLE_DIFFERS', `${where} says it is ${fields.kind === 'core' ? 'a core module with no slot' : `a ${shown(fields.kind ?? 'adapter')}`}, not a module that fills a role (kind: core, with the role as its slot): listen-fire starts a Node module only in the role its list entry gives it`));
    else if (fields.command === undefined) unreadable('gives no `command` of the form [node, <a file in the package>, ...]');
    else if (fields.command.length < 2 || fields.command[0] !== 'node' || fields.command[1].startsWith('-')) unreadable(`gives the command [${fields.command.slice(0, 2).map(shown).join(', ')}, ...], not [node, <a file in the package>, ...]`);
    else {
      // listen-fire joins the file to the module's folder with Rust's Path::join, which takes an absolute path as it is.
      const absolute = path.isAbsolute(fields.command[1]);
      let real;
      try {
        real = fs.realpathSync(absolute ? fields.command[1] : path.join(folder, fields.command[1]));
      } catch {
        unreadable(`starts ${shown(fields.command[1])}, which is not there when ${absolute ? 'read as listen-fire reads an absolute path, from the root of this machine, not from the module\'s folder' : "read from the module's folder (the folder that holds node_modules)"}: the command names the file as node_modules/${name}/<file>`);
        continue;
      }
      if (!real.startsWith(`${fs.realpathSync(packageAt)}${path.sep}`) || !fs.statSync(real).isFile()) problems.push(asListenFire('NODE_MODULE_START_OUTSIDE', `${where} starts ${shown(fields.command[1])}, which leads to ${path.relative(folder, real)}, outside its package's folder node_modules/${name}`));
      const refused = fields.env.find((env) => !maySet(env));
      if (refused !== undefined) problems.push(asListenFire('NODE_MODULE_ENV_REFUSED', `${where} sets ${shown(refused)} in \`env\`: a Node module's install entry may not set a variable that changes what node or the system loads (NODE_*, LD_*, DYLD_*) or one listen-fire gives the process itself`));
      const unlent = fields.capabilities.find((capability) => !LENT_CAPABILITIES.includes(capability));
      if (unlent !== undefined) problems.push(asListenFire('MODULE_CAPABILITY_NOT_LENT', `${where}: lf.capabilities names ${shown(unlent)}, which this listen-fire does not lend (it lends: ${LENT_CAPABILITIES.join(', ')})`));
    }
  }
  return problems;
}

/** Each install entry at the top of the placed package with the slot it fills and the capabilities it declares, for the entries the check prints. */
function startsOf({ folder, name }) {
  const packageAt = path.join(folder, 'node_modules', name);
  return fs
    .readdirSync(packageAt)
    .filter((file) => /^lf-external(?:\.[a-z0-9_-]+)?\.yaml$/.test(file))
    .sort()
    .map((file) => {
      const { slot, capabilities } = installEntryFields(fs.readFileSync(path.join(packageAt, file), 'utf8'));
      return { file, slot, capabilities };
    });
}

/**
 * Each package npm placed whose own files declare install scripts that its shrinkwrap entry does not flag (`hasInstallScript`), as listen-fire's
 * as_listed and declares_install_script (node_install.rs at 008ed11927) find it: a preinstall, install or postinstall script in its package.json,
 * or a binding.gyp at its root (npm builds one with node-gyp; listen-fire counts a binding.gyp whatever the scripts say). The module itself is
 * held to the shrinkwrap's root entry. A package npm did not place on this machine is not fetched here: the modules list's check reads each
 * pinned package from its own file on the registry, placed or not.
 */
export function hiddenInstallScripts({ folder, placed, shrinkwrap, name }) {
  const whose = `${shrinkwrap.name}@${shrinkwrap.version}'s ${SHRINKWRAP}`;
  const problems = [];
  for (const [at, record] of Object.entries(placed)) {
    const pinned = shrinkwrap.packages?.[at === `node_modules/${name}` ? '' : at];
    if (pinned === undefined || pinned.hasInstallScript === true) continue;
    const manifest = fs.existsSync(path.join(folder, at, 'package.json')) ? placedManifest(folder, at) : {};
    const declared = ['preinstall', 'install', 'postinstall'].filter((script) => typeof manifest?.scripts?.[script] === 'string').map((script) => `its package.json names ${script}`);
    if (fs.existsSync(path.join(folder, at, 'binding.gyp'))) declared.push('it holds a binding.gyp, which npm builds with node-gyp');
    if (declared.length > 0) problems.push(asListenFire('NODE_MODULE_LISTING_DIFFERS', `${record.name ?? lastName(at)}@${record.version ?? ''} at ${at} declares an install script (${declared.join(', ')}), and ${whose} does not flag it (hasInstallScript), so the modules list entry's install script list would leave it out`));
  }
  return problems;
}

/** The staging folder holds, beside node_modules, only what this check wrote there, as listen-fire's only_what_was_written. */
function besideNodeModules({ folder, file }) {
  return fs.readdirSync(folder).filter((name) => !['node_modules', 'package.json', 'package-lock.json', file].includes(name)).map((name) => asListenFire(TREE_DIFFERS, `npm placed ${shown(name)} beside node_modules, which the check did not write there`));
}

/**
 * The facts a modules list entry gives for this version that listen-fire holds a listed Node module to, counted from the module's own
 * shrinkwrap, the same on every machine. The one rule (the same words in the modules list's check and in `listen-fire add`):
 * - The package count of a Node version is the number of entries under `packages` of the module's own shrinkwrap: the root, which is the
 *   module itself, and every other entry not marked `dev: true`; an optional package counts, whether or not npm places it on a person's
 *   machine.
 * - Its install script list is the SET of those counted entries whose shrinkwrap entry declares install scripts (`hasInstallScript`), each
 *   written `name@version` (one that sits at two places is written once), sorted; the root is written with the module's own name and version.
 * The root is refused when it is missing, when it is not an object, when it carries `dev`, `optional`, `devOptional` or `peer` at all, or when
 * its name or version is not that of `manifest`, the module's own package.json (the list's check and `listen-fire add` refuse the same).
 */
export function listedCounts(shrinkwrap, manifest) {
  const listed = shrinkwrap.packages ?? {};
  const whose = `the ${SHRINKWRAP} of ${manifest.name}@${manifest.version}`;
  if (!Object.hasOwn(listed, '')) throw refusedAs(TREE_DIFFERS, `${whose} has no root entry ("") under packages, so it does not say the module is the list's root: a shrinkwrap with no root entry is refused (the modules list's check refuses it too)`);
  const root = listed[''];
  if (root === null || typeof root !== 'object' || Array.isArray(root)) throw new Refusal(`the root entry ("") of ${whose} is not a JSON object`);
  for (const mark of ['dev', 'optional', 'devOptional', 'peer']) {
    if (Object.hasOwn(root, mark)) throw new Refusal(`the root entry ("") of ${whose} carries ${mark}: the root is the module itself, which an install always places, so a root entry carrying dev, optional, devOptional or peer at all is refused`);
  }
  if (root.name !== manifest.name || root.version !== manifest.version) throw new Refusal(`the root entry ("") of ${whose} names ${typeof root.name === 'string' ? root.name : '(no name)'}@${root.version}: the root is the module itself, so its name and version are those of the module's own package.json`);
  const entries = [['', root], ...Object.entries(listed).filter(([at, entry]) => at !== '' && entry?.dev !== true)];
  const label = ([at, entry]) => (at === '' ? `${manifest.name}@${manifest.version}` : `${entry.name ?? lastName(at)}@${entry.version}`);
  const installScripts = [...new Set(entries.filter(([, entry]) => entry.hasInstallScript === true).map(label))].sort();
  return { packages: entries.length, installScripts };
}

// The comparators of a range as Rust's semver crate (1.0.28, parse.rs) reads them, for listen-fire's Engines::parse. Each returns the rest of the
// text, or undefined where VersionReq::parse refuses it.
function numberOf(text) {
  let at = 0;
  let value = 0n;
  while (at < text.length && text[at] >= '0' && text[at] <= '9') {
    if (value === 0n && at > 0) return undefined;
    value = value * 10n + BigInt(text.charCodeAt(at) - 48);
    if (value > MOST_U64) return undefined;
    at += 1;
  }
  return at === 0 ? undefined : text.slice(at);
}
function identifierOf(text, pre) {
  let done = 0;
  for (;;) {
    const segment = /^[A-Za-z0-9-]*/.exec(text.slice(done))[0];
    const boundary = text[done + segment.length];
    if (segment === '') return done === 0 && boundary !== '.' ? { empty: true, rest: text } : undefined;
    if (pre && segment.length > 1 && /^\d+$/.test(segment) && segment.startsWith('0')) return undefined;
    done += segment.length;
    if (boundary !== '.') return { empty: false, rest: text.slice(done) };
    done += 1;
  }
}
const wildcardOf = (text) => (['*', 'x', 'X'].includes(text[0]) ? text.slice(1) : undefined);
function comparatorOf(input) {
  let text = input.replace(/^(?:>=|<=|[=><~^])/, '').replace(/^ +/, '');
  text = numberOf(text);
  if (text === undefined) return undefined;
  let wildcard = false;
  let patch = false;
  if (text.startsWith('.')) {
    const after = wildcardOf(text.slice(1));
    if (after !== undefined) [wildcard, text] = [true, after];
    else if ((text = numberOf(text.slice(1))) === undefined) return undefined;
  }
  if (text.startsWith('.')) {
    const after = wildcardOf(text.slice(1));
    if (after !== undefined) text = after;
    else if (wildcard) return undefined;
    else if ((text = numberOf(text.slice(1))) === undefined) return undefined;
    else patch = true;
  }
  for (const [mark, pre] of [['-', true], ['+', false]]) {
    if (!patch || !text.startsWith(mark)) continue;
    const read = identifierOf(text.slice(1), pre);
    if (read === undefined || read.empty) return undefined;
    text = read.rest;
  }
  return text.replace(/^ +/, '');
}
function isVersionReq(input) {
  let text = input.replace(/^ +/, '');
  const star = wildcardOf(text);
  if (star !== undefined) return star.replace(/^ +/, '') === '';
  for (let count = 1; ; count += 1) {
    text = comparatorOf(text);
    if (text === undefined) return false;
    if (text === '') return true;
    if (!text.startsWith(',') || count === 32) return false;
    text = text.slice(1).replace(/^ +/, '');
  }
}
// Rust's split_whitespace: Unicode's White_Space characters.
const WHITE_SPACE = /[\t\n\v\f\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+/;
/**
 * A Node version range listen-fire reads as a list entry's `engines` (Engines::parse in node_module.rs at 008ed11927): `||` alternatives, each
 * of comparators split at white space that each start with an operator, joined with ", " and read by Rust's VersionReq::parse.
 */
export const isEngines = (text) =>
  typeof text === 'string' &&
  text.split('||').every((alternative) => {
    const comparators = alternative.split(WHITE_SPACE).filter((part) => part !== '');
    return comparators.length > 0 && comparators.every((comparator) => /^[><=^~]/.test(comparator)) && isVersionReq(comparators.join(', '));
  });

/**
 * The parts of a modules list entry this check knows for each install entry of the package, as JSON a maintainer puts in the entry: `hosts`
 * (from lfNode, when it names them) and `node`, the package, the install entry as `start`, and this version's facts, with the `capabilities` that
 * install entry declares. The list entry's name,
 * its role (the install entry's slot, given beside each), `holdsKey` and, for a module that reaches any host, the `reachesAnyHost` sentence are
 * the maintainer's. `source` and `revision` are those given, else none.
 */
export function listedEntries({ manifest, shrinkwrap, integrity, bytes, hosts, starts, source, revision }) {
  const { packages, installScripts } = listedCounts(shrinkwrap, manifest);
  const facts = { integrity, engines: manifest.engines?.node, packages, installedBytes: bytes, installScripts, ...(source === undefined ? {} : { source }), ...(revision === undefined ? {} : { revision }) };
  // An entry that names no capabilities declares none, so the member is written only when the install entry declares one.
  const declared = (capabilities = []) => (capabilities.length === 0 ? {} : { capabilities });
  return starts.map(({ file, slot, capabilities }) => ({ role: slot, entry: { ...(hosts === undefined ? {} : { hosts }), node: { package: manifest.name, start: file, versions: { [manifest.version]: { ...facts, ...declared(capabilities) } } } } }));
}

/** The environment npm runs in: none of this machine user's npm settings, no token; `settings` are written as its user config. */
export function npmEnvironment(home, settings = {}) {
  const env = {};
  for (const [key, value] of Object.entries(process.env)) {
    if (/^npm_config_/i.test(key) || /token|auth|password/i.test(key)) continue;
    env[key] = value;
  }
  fs.mkdirSync(path.join(home, 'cache'), { recursive: true });
  fs.writeFileSync(path.join(home, 'npmrc'), Object.entries(settings).map(([key, value]) => `${key}=${value}\n`).join(''));
  fs.writeFileSync(path.join(home, 'npmrc-global'), '');
  return { ...env, HOME: home, npm_config_userconfig: path.join(home, 'npmrc'), npm_config_globalconfig: path.join(home, 'npmrc-global'), npm_config_cache: path.join(home, 'cache') };
}

/** The bytes of every file under a folder, links not followed: what an install puts on the disk. */
export function bytesUnder(folder) {
  let total = 0;
  for (const entry of fs.readdirSync(folder, { withFileTypes: true })) {
    const at = path.join(folder, entry.name);
    if (entry.isDirectory()) total += bytesUnder(at);
    else total += fs.lstatSync(at).size;
  }
  return total;
}

function runNpm(args, { cwd, env }) {
  return new Promise((resolve) => {
    const child = spawn('npm', args, { cwd, env, stdio: ['ignore', 'pipe', 'pipe'] });
    let output = '';
    child.stdout.on('data', (chunk) => (output += chunk));
    child.stderr.on('data', (chunk) => (output += chunk));
    const timer = setTimeout(() => child.kill('SIGTERM'), NPM_TIMEOUT_MS);
    child.on('error', (error) => {
      clearTimeout(timer);
      resolve({ status: null, output: `${output}${error.message}` });
    });
    child.on('close', (status) => {
      clearTimeout(timer);
      resolve({ status, output });
    });
  });
}

/**
 * What npm's `Missing: <name>@<range> from lock file` means for this list, when the files say so: a package asks for <range> of <name>, and no
 * version of <name> the list holds is in that range (`semver` judges; with none, or a range it cannot judge, nothing is said and npm's message
 * stands). Returns one sentence per such request, or undefined.
 */
export function outsideRangeCause({ output, shrinkwrap, manifest, semver }) {
  if (semver === undefined) return undefined;
  const lines = [];
  for (const missing of output.matchAll(/Missing: (\S+)@(\S+) from lock file/g)) {
    const [, name, range] = missing;
    if (semver.validRange(range) === null) continue;
    const held = Object.entries(shrinkwrap.packages ?? {}).filter(([at, entry]) => at !== '' && (entry.name ?? lastName(at)) === name).map(([, entry]) => entry.version);
    const askers = [{ label: `${manifest.name}@${manifest.version}`, fields: [manifest.dependencies, manifest.optionalDependencies, manifest.peerDependencies] }, ...Object.entries(shrinkwrap.packages ?? {}).filter(([at]) => at !== '').map(([at, entry]) => ({ label: `${entry.name ?? lastName(at)}@${entry.version}`, fields: [entry.dependencies, entry.optionalDependencies] }))];
    const asking = askers.filter(({ fields }) => fields.some((field) => field?.[name] === range));
    if (asking.length === 0 || held.length === 0 || held.some((version) => semver.satisfies(version, range))) continue;
    lines.push(`${asking[0].label} asks for ${name} ${range}, and the list holds ${name} ${held.join(' and ')}, which is outside that range; the staging folder this install writes carries no overrides.`);
  }
  return lines.length === 0 ? undefined : lines.join('\n');
}

/** The semver package of the repository this script sits in, or undefined: a job that installed nothing has none, and the gate does not need it. */
function semverIfHeld() {
  try {
    return loadSemver(path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..'));
  } catch (error) {
    if (error instanceof Refusal) return undefined;
    throw error;
  }
}

/**
 * The install `listen-fire add` does, of a tarball not yet published, in `scratch`. Returns { problems, packages, bytes, command }.
 *
 * Mirrors `stage` in crates/lf/src/node_install.rs of listen-fire at commit 008ed11927 (with read_package_file, files_in and plain_name, which
 * read the packed file, pinned_tree, every_dependency_from_the_registry, every_dependency_pinned, write_lock, the npm ci command line,
 * compare_placed, compare_disk, compare_unpacked, only_what_was_written and hosts_agree), and what a start of the module checks of the
 * package (NodeStart in node_start.rs: the install entry's role, command, start file and env). Each refusal names the one listen-fire gives.
 * Where it cannot do the same, and why:
 * - The package's file is the tarball the release packed, not one `npm pack` fetched (`npm view` and `npm pack` are not run): it is not on the
 *   registry before it is published. So its pin (name, version, sha512) is read from the file itself, and listen-fire's checks of the bytes
 *   against the modules list's integrity and of the name and version inside have nothing to compare.
 * - Every list entry must come from the registry given (the npm registry in a release), where listen-fire takes the origin of the address the
 *   registry gives for the package's file. http is accepted on 127.0.0.1 only, for the tests' loopback registry; listen-fire accepts https only.
 * - npm runs with a scratch home and a user config that names the registry and bounds npm's retries; listen-fire passes the person's own.
 * - The module's own package.json and npm-shrinkwrap.json that npm placed are compared byte for byte with what the gate read from the file.
 * - npm's record and the folders on the disk are compared, and every difference is named; listen-fire stops at the first.
 * - The install entries are read by a reader of the plain form the export writes (`command` as one flow list), not listen-fire's YAML reader:
 *   an entry in another form is refused here, not judged. The role an entry fills is held to the list entry by listen-fire; here, only that
 *   it fills one. listen-fire also holds lfNode's hosts to the list entry's, which a list entry must give the same.
 */
export async function installLikeListenFire({ tarball, manifest, shrinkwrap, registry, scratch, read, source, revision }) {
  const bytes = fs.readFileSync(tarball);
  const integrity = `sha512-${crypto.createHash('sha512').update(bytes).digest('base64')}`;
  const tree = pinnedTree({ shrinkwrap, manifest, registry });
  // Before npm runs: a shrinkwrap the list's count cannot be read from is refused here, not after the install.
  listedCounts(shrinkwrap, manifest);
  fs.mkdirSync(path.join(scratch, 'staging'), { recursive: true });
  // npm names the packages it records by their real path: a folder reached through a link reads to it as a link.
  const folder = fs.realpathSync(path.join(scratch, 'staging'));
  const file = packFileName(manifest);
  fs.copyFileSync(tarball, path.join(folder, file));
  const { packageJson, lock } = stagingFiles({ manifest, file, integrity, tree });
  fs.writeFileSync(path.join(folder, 'package.json'), `${JSON.stringify(packageJson, null, 2)}\n`);
  fs.writeFileSync(path.join(folder, 'package-lock.json'), `${JSON.stringify(lock, null, 2)}\n`);
  const args = [...LISTEN_FIRE_CI, ...inFolder(folder)];
  const settings = { registry, 'fetch-retries': 2, 'fetch-retry-mintimeout': 2000, 'fetch-retry-maxtimeout': 10000, 'update-notifier': false };
  const command = `npm ${args.join(' ')}   (in ${folder}, the staging folder listen-fire writes: its package.json and package-lock.json, and ${file}; npm's user config names only ${Object.entries(settings).map(([key, value]) => `${key}=${value}`).join(', ')})`;
  const ran = await runNpm(args, { cwd: folder, env: npmEnvironment(path.join(scratch, 'home'), settings) });
  if (ran.status !== 0) {
    console.error(ran.output.trimEnd());
    const cause = outsideRangeCause({ output: ran.output, shrinkwrap, manifest, semver: semverIfHeld() });
    if (cause !== undefined) console.error(cause);
    throw new Refusal(`Expected npm to install ${manifest.name}@${manifest.version} from its list the way listen-fire does; npm refused (above, exit ${ran.status}).`);
  }
  const recordAt = path.join(folder, PLACED_RECORD);
  if (!fs.existsSync(recordAt)) throw new Refusal(`Expected npm to write its record of what it installed, ${recordAt}; found none.`);
  const placed = JSON.parse(fs.readFileSync(recordAt, 'utf8')).packages ?? {};
  const expected = new Map([...tree.packages].map(([at, pinned]) => [at, { ...pinned, name: lastName(at) }]));
  expected.set(`node_modules/${manifest.name}`, { version: manifest.version, integrity, mayBeAbsent: false, name: manifest.name });
  // In listen-fire's order: the tree, the two files, beside node_modules, the hosts; then what a start of the module checks.
  const treeProblems = [...differences({ placed, onDisk: packagesOnDisk(folder), expected, whose: `${manifest.name}@${manifest.version}'s ${SHRINKWRAP}` }).map((problem) => asListenFire(TREE_DIFFERS, problem)), ...placedFilesDiffer({ folder, name: manifest.name, read }).map((problem) => asListenFire(PACKAGE_DIFFERS, problem)), ...besideNodeModules({ folder, file })];
  if (treeProblems.length === 0) treeProblems.push(...hiddenInstallScripts({ folder, placed, shrinkwrap, name: manifest.name }));
  const lfNode = lfNodeOf(manifest);
  const engines = manifest.engines?.node;
  const enginesProblem = isEngines(engines) ? [] : [asListenFire('MODULES_LIST_ENTRY_INVALID', `${manifest.name}@${manifest.version}'s package.json gives ${engines === undefined ? 'no "engines".node' : `"engines".node as ${shown(engines)}`}, and the modules list entry gives that as its "engines": a Node version range such as >=24.20.0`)];
  const problems = [...treeProblems, ...(lfNode.problem === undefined ? [] : [lfNode.problem]), ...enginesProblem, ...(treeProblems.length === 0 ? startProblems({ folder, name: manifest.name }) : [])];
  const installedBytes = bytesUnder(path.join(folder, 'node_modules'));
  const listed = problems.length > 0 ? [] : listedEntries({ manifest, shrinkwrap, integrity, bytes: installedBytes, hosts: lfNode.hosts, starts: startsOf({ folder, name: manifest.name }), source, revision });
  return { problems, integrity, packages: Object.keys(placed).length, bytes: installedBytes, command, leftOut: optionalLeftOut({ placed, expected }), listed, anyHost: lfNode.problem === undefined && lfNode.hosts === undefined };
}

/** A loopback registry: the record and the tarball of one package, and a redirect to `upstream` for every other request. */
function frontRegistry({ tarball, manifest, upstream }) {
  const bytes = fs.readFileSync(tarball);
  const file = `-/front/${manifest.name.split('/').pop()}-${manifest.version}.tgz`;
  const server = http.createServer((request, response) => {
    const asked = decodeURIComponent(request.url.split('?')[0]).replace(/^\//, '');
    const here = `http://127.0.0.1:${server.address().port}/`;
    if (asked === manifest.name) {
      const integrity = `sha512-${crypto.createHash('sha512').update(bytes).digest('base64')}`;
      // The npm registry writes _hasShrinkwrap when a version is published; npm reads a dependency's list only when the record says so.
      const record = { name: manifest.name, 'dist-tags': { latest: manifest.version }, versions: { [manifest.version]: { ...manifest, _hasShrinkwrap: true, dist: { tarball: `${here}${file}`, integrity } } } };
      response.writeHead(200, { 'content-type': 'application/json' });
      response.end(JSON.stringify(record));
    } else if (asked === file) {
      response.writeHead(200, { 'content-type': 'application/octet-stream' });
      response.end(bytes);
    } else {
      response.writeHead(302, { location: `${upstream}${request.url.replace(/^\//, '')}` });
      response.end();
    }
  });
  return new Promise((resolve) => server.listen(0, '127.0.0.1', () => resolve(server)));
}

/**
 * What a person who installs the package with npm directly, without listen-fire, gets beside it: npm installs the list inside the package and
 * the package's peers a second time beside it, by range. Measured, never judged: returns one line for the release log.
 */
export async function bareInstallBeside({ tarball, manifest, upstream, scratch }) {
  const server = await frontRegistry({ tarball, manifest, upstream });
  try {
    const project = path.join(scratch, 'bare');
    fs.mkdirSync(project);
    fs.writeFileSync(path.join(project, 'package.json'), `${JSON.stringify({ name: 'bare-install', version: '0.0.0', private: true }, null, 2)}\n`);
    const front = `http://127.0.0.1:${server.address().port}/`;
    const args = ['install', `${manifest.name}@${manifest.version}`, '--ignore-scripts', '--omit=dev', '--no-audit', '--no-fund', '--no-update-notifier', '--replace-registry-host=never', '--fetch-retries=2', '--fetch-retry-mintimeout=2000', '--fetch-retry-maxtimeout=10000', '--registry', front];
    const said = `a bare npm install of ${manifest.name}@${manifest.version} (npm without listen-fire: npm ${args.slice(0, -2).join(' ')}, through a loopback registry that answers for this package and sends every other request to ${upstream})`;
    const ran = await runNpm(args, { cwd: project, env: npmEnvironment(path.join(scratch, 'bare-home')) });
    if (ran.status !== 0) return `${said}: npm refused (exit ${ran.status}), so nothing was measured; this fails nothing`;
    let installed;
    try {
      installed = JSON.parse(fs.readFileSync(path.join(project, PLACED_RECORD), 'utf8')).packages ?? {};
    } catch {
      return `${said}: npm wrote no record of what it installed, so nothing was measured; this fails nothing`;
    }
    if (installed[`node_modules/${manifest.name}`]?.hasShrinkwrap !== true) return `${said}: npm did not read the list (no hasShrinkwrap in its record), so nothing was measured; this fails nothing`;
    const beside = Object.entries(installed).filter(([at]) => at !== `node_modules/${manifest.name}` && !at.startsWith(`node_modules/${manifest.name}/`)).map(([at, entry]) => `${entry.name ?? lastName(at)}@${entry.version}`);
    return `${said} puts ${beside.length} package${beside.length === 1 ? '' : 's'} beside the package that the list does not hold, at the versions npm picked today${beside.length > 0 ? `: ${beside.join(', ')}` : ''}; this fails nothing`;
  } finally {
    server.close();
  }
}

const PACKAGE_MAX_BYTES = 256 * 1024 * 1024;
const PACKAGE_MAX_BYTES_ENV = 'LF_NODE_PACKAGE_MAX_BYTES';
const packageMaxBytes = () => {
  const raw = process.env[PACKAGE_MAX_BYTES_ENV];
  if (raw === undefined) return PACKAGE_MAX_BYTES;
  if (!/^[1-9]\d*$/.test(raw)) throw new Refusal(`Expected ${PACKAGE_MAX_BYTES_ENV} to be a positive whole number of bytes; found ${shown(raw)}.`);
  return Number(raw);
};

/** The name of an entry under `package/`, read as npm unpacks it, as listen-fire's plain_name; a Refusal for any name npm would read otherwise. */
function plainName(name, folder) {
  const trimmed = folder && name.endsWith('/') ? name.slice(0, -1) : name;
  if (trimmed === 'package' && folder) return '';
  if (!trimmed.startsWith('package/')) throw new Refusal(`holds ${shown(name)}, which is not inside its top folder package/`);
  const parts = trimmed.slice('package/'.length).split('/');
  if (parts.some((part) => part === '' || part === '.' || part === '..')) throw new Refusal(`holds ${shown(name)}, a name with an empty, \`.\` or \`..\` part`);
  if (parts.includes('node_modules')) throw new Refusal(`holds ${shown(name)}, inside a node_modules folder: a package file brings no packages of its own`);
  return parts.join('/');
}

/**
 * The tar stream inside a gzipped file, refused unless the file is exactly one gzip member: Node's gunzip reads a second member on as more of
 * the same stream, and another reader may stop after the first, so a file of two members, or with any byte after its member, is read only one
 * way here by refusing it.
 */
function oneGzipMember(bytes, most) {
  if (bytes.length < 18 || bytes[0] !== 0x1f || bytes[1] !== 0x8b || bytes[2] !== 8) throw new Refusal('could not be read: it is not a gzipped file');
  const flags = bytes[3];
  if (flags & 0xe0) throw new Refusal('could not be read: its gzip header sets reserved flags');
  let at = 10;
  if (flags & 4) at += 2 + bytes.readUInt16LE(at);
  for (const flag of [8, 16]) {
    if (!(flags & flag)) continue;
    const end = bytes.indexOf(0, at);
    if (end < 0) throw new Refusal('could not be read: its gzip header runs past the end of the file');
    at = end + 1;
  }
  if (flags & 2) at += 2;
  if (at > bytes.length - 8) throw new Refusal('could not be read: its gzip header runs past the end of the file');
  let inflated;
  try {
    inflated = zlib.inflateRawSync(bytes.subarray(at), { info: true, maxOutputLength: most + 1 });
  } catch (error) {
    if (error?.code === 'ERR_BUFFER_TOO_LARGE') throw new Refusal(`unpacks to more than ${most} bytes, the most listen-fire reads of a package file (${PACKAGE_MAX_BYTES_ENV})`);
    throw new Refusal(`could not be read: it is not a gzipped file (${error.message})`);
  }
  const tar = inflated.buffer;
  const trailer = at + inflated.engine.bytesWritten;
  if (trailer + 8 > bytes.length) throw new Refusal('could not be read: its gzip stream ends without its checksum');
  if (bytes.readUInt32LE(trailer) !== zlib.crc32(tar) || bytes.readUInt32LE(trailer + 4) !== tar.length % 2 ** 32) throw new Refusal("could not be read: its gzip checksum or length is not the stream's");
  if (trailer + 8 !== bytes.length) throw new Refusal(`holds ${bytes.length - trailer - 8} bytes after its gzip stream (a second gzip member, or other bytes), which npm's tar and this reader could read differently`);
  return tar;
}

// The tar types a pack never writes for an ordinary package and that npm's tar reads as changing the next entry or the whole archive: a pax
// extended header (x), a pax global header (g), a GNU long name (L) and long link (K). Each is refused by name before the header is compared with
// the form below, so that the message says what the entry is.
const META_TYPES = { 0x78: 'a pax extended header', 0x67: 'a pax global header', 0x4c: 'a GNU long name', 0x4b: 'a GNU long link' };

// The one fixed reading of a header: of the fields, only name, prefix, size, type and mode are read from the 512 bytes; every other field is a
// constant, and the header must be byte for byte what `encodeHeader` writes from those five. A header that differs in any byte (a checksum
// field of another width, a magic or version of another kind, a size on a folder, a name field with bytes after its end, any number written
// another way) is refused, so no reader (npm's tar, node-tar in other versions, bsdtar, this one) can read it two ways.
//
// What the two packs of this release path write, read from a real `npm pack` (npm 11.21.3) and a real `pnpm pack` (pnpm 9.5.0) of a package with a
// path longer than 100 bytes: both write ustar with the magic `ustar\0` and version `00`, no link name, no user or group name, device numbers
// `000000 \0`, a checksum of six octal digits, a space and a NUL, the long path split between the prefix and the name, the fixed modification time
// of 1985-10-26T08:15:00Z, mode 0644 or 0755, and no folder entries and no pax header. They differ in the written form of three fields, and exactly
// these two forms are accepted:
//   npm pack:  user and group id are eight NUL bytes; size and mtime are ten octal digits, a space, a NUL.
//   pnpm pack: user and group id are `000000 \0`;     size and mtime are eleven octal digits and a space.
export const TAR_MTIME = 499162500;
const TAR_MODES = new Set([0o644, 0o755]);
const octal = (value, digits) => value.toString(8).padStart(digits, '0');
const TAR_FORMS = [
  { tool: 'npm pack (npm 11.21.3)', id: () => Buffer.alloc(8), long: (value) => `${octal(value, 10)} \0` },
  { tool: 'pnpm pack (pnpm 9.5.0)', id: () => Buffer.from('000000 \0', 'latin1'), long: (value) => `${octal(value, 11)} ` },
];
// Where each field of the 512 bytes lies, to name the one that differs.
const TAR_FIELDS = [['name', 0, 100], ['mode', 100, 108], ['user id', 108, 116], ['group id', 116, 124], ['size', 124, 136], ['modification time', 136, 148], ['checksum', 148, 156], ['type', 156, 157], ['link name', 157, 257], ['magic', 257, 263], ['version', 263, 265], ['user name', 265, 297], ['group name', 297, 329], ['device major number', 329, 337], ['device minor number', 337, 345], ['prefix', 345, 500], ['the padding after the prefix', 500, 512]];

/** The 512 bytes of a header in `form` for an entry with these fields, or null when a field does not fit in its place. */
function encodeHeader({ name, prefix, size, type, mode }, form) {
  const block = Buffer.alloc(512);
  let fits = true;
  const write = (text, at, width) => {
    const bytes = typeof text === 'string' ? Buffer.from(text, 'utf8') : text;
    if (bytes.length > width) fits = false;
    else bytes.copy(block, at);
  };
  write(name, 0, 100);
  write(`${octal(mode, 6)} \0`, 100, 8);
  write(form.id(), 108, 8);
  write(form.id(), 116, 8);
  write(form.long(size), 124, 12);
  write(form.long(TAR_MTIME), 136, 12);
  block.fill(0x20, 148, 156);
  write(String.fromCharCode(type), 156, 1);
  write('ustar\0', 257, 6);
  write('00', 263, 2);
  write('000000 \0', 329, 8);
  write('000000 \0', 337, 8);
  write(prefix, 345, 155);
  if (!fits) return null;
  let sum = 0;
  for (const byte of block) sum += byte;
  block.write(`${octal(sum, 6)} \0`, 148, 'latin1');
  return block;
}

/** What differs between a header and the form it is closest to, as a sentence, or null when it is exactly one of the forms. */
function headerFault(header, fields) {
  let closest;
  for (const form of TAR_FORMS) {
    const written = encodeHeader(fields, form);
    if (written === null) continue;
    // The checksum is made from every other byte, so it differs whenever one does: it is named only when it is the one field that differs.
    let differing = 0;
    let first = -1;
    let checksum = -1;
    for (let index = 0; index < 512; index++) {
      if (header[index] === written[index]) continue;
      if (index >= 148 && index < 156) {
        if (checksum < 0) checksum = index;
        continue;
      }
      differing += 1;
      if (first < 0) first = index;
    }
    if (differing === 0 && checksum < 0) return null;
    if (differing === 0) first = checksum;
    if (closest === undefined || differing < closest.differing) closest = { form, written, first, differing };
  }
  if (closest === undefined) return 'a name, prefix or size that does not fit the places of a header';
  const [field, from, to] = TAR_FIELDS.find(([, , end]) => closest.first < end);
  const bytes = (buffer) => shown(buffer.subarray(from, to).toString('latin1'));
  return `its ${field} field (bytes ${from} to ${to}) holds ${bytes(header)} where ${closest.form.tool} writes ${bytes(closest.written)}`;
}

/**
 * The files `wanted` names (every file when `wanted` is null) inside an npm package file, read strictly so that the check never reads one file
 * where npm unpacks another. The rule is one: every 512 byte header must be byte for byte what `encodeHeader` writes from the header's own name,
 * prefix, size, type and mode, in one of the two forms of the npm and pnpm packs above; a Refusal names the field that differs. Beyond the
 * header: only files and folders, under `package/`, each name plain (no `..`, `.` or empty part) and outside any `node_modules`, no two names
 * the same when case is ignored, the bytes after each entry's data up to the block boundary all zero, the archive ended by two zero blocks and
 * only zero bytes after them, and the file one gzip member with nothing after it.
 */
export function filesIn(bytes, wanted, most = packageMaxBytes()) {
  const tar = oneGzipMember(bytes, most);
  if (tar.length > most) throw new Refusal(`unpacks to more than ${most} bytes, the most listen-fire reads of a package file (${PACKAGE_MAX_BYTES_ENV})`);
  const text = (slice) => {
    const end = slice.indexOf(0);
    return slice.subarray(0, end < 0 ? slice.length : end).toString('utf8');
  };
  const number = (slice, field) => {
    const said = text(slice).trim();
    if (!/^[0-7]+$/.test(said)) throw new Refusal(`could not be read: a tar entry's ${field} is not a number`);
    return parseInt(said, 8);
  };
  const found = new Map();
  const names = new Set();
  const zero = (from, to) => tar.subarray(from, to).every((byte) => byte === 0);
  for (let at = 0; ; ) {
    if (at + 512 > tar.length) throw new Refusal('could not be read: it ends without the two zero blocks that end a tar archive');
    const header = tar.subarray(at, at + 512);
    if (zero(at, at + 512)) {
      // npm's tar ends at two zero blocks in a row and reads on past a lone one, so a lone zero block before more entries is refused.
      if (at + 1024 > tar.length || !zero(at + 512, at + 1024)) throw new Refusal('holds a lone zero block followed by more of the archive, which npm\'s tar reads on past');
      if (!zero(at + 1024, tar.length)) throw new Refusal('holds more than zero blocks after the end of its archive');
      break;
    }
    const fields = { name: text(header.subarray(0, 100)), prefix: text(header.subarray(345, 500)), type: header[156], mode: number(header.subarray(100, 108), 'mode'), size: number(header.subarray(124, 136), 'size') };
    const name = fields.prefix === '' ? fields.name : `${fields.prefix}/${fields.name}`;
    if (fields.type in META_TYPES) throw new Refusal(`holds ${META_TYPES[fields.type]} (tar type ${shown(String.fromCharCode(fields.type))}, ${shown(name)}), which an npm or pnpm pack of a package does not write and readers read differently`);
    if (fields.type !== 0x30 && fields.type !== 0x35) throw new Refusal(`holds ${shown(name)}, an entry that is neither a file nor a folder (tar type ${shown(String.fromCharCode(fields.type))})`);
    const folder = fields.type === 0x35;
    // A folder carries no data in any form, so it is encoded with size 0 and a size on it differs.
    const fault = TAR_MODES.has(fields.mode) ? headerFault(header, { ...fields, size: folder ? 0 : fields.size }) : `its mode field (bytes 100 to 108) holds mode ${octal(fields.mode, 6)}, where npm pack and pnpm pack write 000644 or 000755`;
    if (fault !== null) throw new Refusal(`holds ${shown(name)} with a header (at byte ${at}) that is not what npm pack or pnpm pack write: ${fault}. npm's tar and other readers read such a header differently`);
    const dataEnd = at + 512 + fields.size;
    if (dataEnd > tar.length) throw new Refusal('could not be read: a tar entry runs past the end of the file');
    const body = tar.subarray(at + 512, dataEnd);
    const next = at + 512 + Math.ceil(fields.size / 512) * 512;
    if (!zero(dataEnd, next)) throw new Refusal(`holds ${shown(name)} with bytes after its data that are not zero, in the block it ends in`);
    at = next;
    const inside = plainName(name, folder);
    const key = name.replace(/\/+$/, '').toLowerCase();
    if (names.has(key)) throw new Refusal(`holds ${shown(name)} twice, or with another of the same name but for case`);
    names.add(key);
    if (!folder && (wanted === null || wanted.includes(inside))) found.set(inside, Buffer.from(body));
  }
  return found;
}

async function run(args) {
  const [tarball, ...rest] = args;
  const usage = 'usage: node scripts/install-matches-shrinkwrap.mjs <tarball> [--registry <url>] [--sha512-to <file>] [--source <url>] [--revision <commit>]';
  const options = {};
  for (let at = 0; at < rest.length; at += 2) {
    const name = rest[at];
    if (!['--registry', '--sha512-to', '--source', '--revision'].includes(name) || rest[at + 1] === undefined || name in options) throw new Refusal(usage);
    options[name] = rest[at + 1];
  }
  if (tarball === undefined) throw new Refusal(usage);
  const upstream = options['--registry'] === undefined ? NPM_REGISTRY : options['--registry'].replace(/\/?$/, '/');
  if (upstream !== NPM_REGISTRY && (process.env.GITHUB_ACTIONS ?? '') !== '') throw new Refusal(`Expected the npm registry, ${NPM_REGISTRY}, in GitHub Actions, where a release is proved; found --registry ${upstream}.`);
  if (!fs.existsSync(tarball)) throw new Refusal(`Expected the npm tarball at ${tarball}; found no such file.`);
  const refusedFile = (text) => refusedAs(PACKAGE_DIFFERS, `The packed file ${tarball} ${text}, so listen-fire add refuses it (it reads a package file this way). Nothing was installed.`);
  const most = packageMaxBytes();
  let files;
  try {
    const bytes = fs.readFileSync(tarball);
    // listen-fire reads the file npm fetched only up to the limit, before it unpacks it.
    if (bytes.length > most) throw new Refusal(`is more than ${most} bytes, the most listen-fire reads of a package file (${PACKAGE_MAX_BYTES_ENV})`);
    files = filesIn(bytes, ['package.json', SHRINKWRAP], most);
  } catch (error) {
    if (!(error instanceof Refusal)) throw error;
    throw refusedFile(error.message);
  }
  const object = (file) => {
    const text = files.get(file);
    if (text === undefined) return undefined;
    // serde_json refuses a leading byte order mark, which npm and a TextDecoder drop.
    if (text[0] === 0xef && text[1] === 0xbb && text[2] === 0xbf) throw refusedFile(`could not be read: its ${file} is not a JSON object: it starts with a byte order mark`);
    // serde_json reads UTF-8 text only, and refuses a \u escape of half a surrogate pair.
    let decoded;
    try {
      decoded = new TextDecoder('utf-8', { fatal: true }).decode(text);
    } catch {
      throw refusedFile(`could not be read: its ${file} is not a JSON object: it is not UTF-8 text`);
    }
    let value;
    try {
      value = JSON.parse(decoded);
    } catch {}
    if (value === null || typeof value !== 'object' || Array.isArray(value)) throw refusedFile(`could not be read: its ${file} is not a JSON object`);
    const unpaired = (each) => (typeof each === 'string' ? !each.isWellFormed() : each !== null && typeof each === 'object' && Object.entries(each).some(([key, inner]) => !key.isWellFormed() || unpaired(inner)));
    if (unpaired(value)) throw refusedFile(`could not be read: its ${file} is not a JSON object: it holds an unpaired surrogate (a \\u escape of half a pair)`);
    return { text, value };
  };
  const manifestFile = object('package.json');
  if (manifestFile === undefined) throw refusedFile('could not be read: it holds no package.json');
  const { text: manifestText, value: manifest } = manifestFile;
  const listFile = object(SHRINKWRAP);
  if (listFile === undefined) throw refusedAs('NODE_MODULE_SHRINKWRAP_MISSING', `Expected ${tarball} to hold ${SHRINKWRAP}, the list of what it installs; it holds none.`);
  const { text: listText, value: shrinkwrap } = listFile;
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'lf-install-check-'));
  try {
    // In a release, the repository and the commit the release runs at.
    const env = process.env;
    const source = options['--source'] ?? (env.GITHUB_SERVER_URL && env.GITHUB_REPOSITORY ? `${env.GITHUB_SERVER_URL}/${env.GITHUB_REPOSITORY}` : undefined);
    const revision = options['--revision'] ?? (env.GITHUB_SHA || undefined);
    const gate = await installLikeListenFire({ tarball, manifest, shrinkwrap, registry: upstream, scratch, read: { 'package.json': manifestText, [SHRINKWRAP]: listText }, source, revision });
    console.log(gate.command);
    console.log(await bareInstallBeside({ tarball, manifest, upstream, scratch }));
    console.log(`npm placed ${gate.packages} packages on this machine, the package included: ${gate.bytes} bytes on disk`);
    console.log(gate.leftOut.length === 0 ? 'every optional package the list holds was installed, or the list holds none' : `npm left out ${gate.leftOut.length} optional package${gate.leftOut.length === 1 ? '' : 's'} the list holds, which fails nothing: ${gate.leftOut.join(', ')}; this check does not fetch ${gate.leftOut.length === 1 ? 'it' : 'them'}, and the modules list's check reads each from its own file on the registry for its install scripts`);
    if (gate.problems.length > 0) {
      console.error(`${manifest.name}@${manifest.version}: the install listen-fire add does, and what a start of the module checks, refuse it, for ${gate.problems.length === 1 ? 'one reason' : `${gate.problems.length} reasons`}:`);
      for (const problem of gate.problems) console.error(`  ${problem}`);
      return 1;
    }
    if (options['--sha512-to'] !== undefined) fs.appendFileSync(options['--sha512-to'], `sha512=${gate.integrity}\n`);
    for (const { role, entry } of gate.listed) console.log(`The modules list entry for the ${role ?? '?'} role (its name, "role": ${shown(role ?? '?')}, and "holdsKey" are yours to add${gate.anyHost ? ', and "reachesAnyHost", the sentence that says why it cannot name its hosts' : ''}${entry.node.versions[manifest.version].source === undefined ? '; "source" and "revision" were not given (--source, --revision), so add them' : ''}): ${JSON.stringify(entry)}`);
    console.log(`${manifest.name}@${manifest.version}: the install listen-fire add does placed exactly the ${gate.packages - 1} packages its ${SHRINKWRAP} lists and the package itself (same places, versions and checksums, in npm's record and on the disk), its own package.json and ${SHRINKWRAP} byte for byte as the gate read them from the file, and nothing else, from ${upstream}; ${gate.bytes} bytes on disk`);
    return 0;
  } finally {
    fs.rmSync(scratch, { recursive: true, force: true });
  }
}

if (process.argv[1] && fs.realpathSync(process.argv[1]) === fs.realpathSync(fileURLToPath(import.meta.url))) {
  try {
    process.exitCode = await run(process.argv.slice(2));
  } catch (error) {
    if (!(error instanceof Refusal)) throw error;
    console.error(error.message);
    process.exitCode = 1;
  }
}
