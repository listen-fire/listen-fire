#!/usr/bin/env node
// A process module's npm tarball carries npm-shrinkwrap.json, the list of every package a person's npm installs for it, each with its checksum.
// This proves the list is what an install gives: in an empty folder npm installs the package the way a person's npm does (install scripts off,
// development packages left out), and every package npm installed is compared with the list by path, name, version and checksum. Any package
// more, less or different is named, and the run fails.
//
//   node scripts/install-matches-shrinkwrap.mjs <tarball> [--registry <url>]      (the registry is https://registry.npmjs.org/ unless named)
//
// npm reads a dependency's npm-shrinkwrap.json only when the registry's record of that version says it holds one (`_hasShrinkwrap`, which the
// npm registry writes when a version is published). Installed from the tarball file itself, npm ignores the list and resolves every range again.
// The tarball is not on the registry before it is published, so a registry on this machine's loopback answers for this one package (its record,
// with `_hasShrinkwrap`, and the tarball) and sends every other request on to the given registry with a redirect; npm fetches each package the
// list names from the address the list gives.
//
// npm installs the list inside the package (node_modules/<package>/node_modules/...), and a peer dependency of the package beside it, resolved
// when the person installs: a list inside the package cannot fix that copy, so it is named as a package more.
import { spawn } from 'node:child_process';
import crypto from 'node:crypto';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { Refusal } from './load-semver.mjs';

export const NPM_REGISTRY = 'https://registry.npmjs.org/';
const NPM_TIMEOUT_MS = 15 * 60 * 1000;

const nameAt = (at, entry) => entry.name ?? at.replace(/^(?:.*\/)?node_modules\//, '');

/** Whether npm installs an entry with `os` and `cpu` (lists that may say `!name`) on this machine. */
export function onThisSystem(entry, { platform = process.platform, arch = process.arch } = {}) {
  const fits = (list, value) => {
    if (!Array.isArray(list) || list.length === 0) return true;
    if (list.includes(`!${value}`)) return false;
    const allowed = list.filter((each) => !each.startsWith('!'));
    return allowed.length === 0 || allowed.includes(value);
  };
  return fits(entry.os, platform) && fits(entry.cpu, arch);
}

/**
 * Every difference between the list (`shrinkwrap`, the package's npm-shrinkwrap.json) and what npm installed (`installed`, the `packages` of
 * node_modules/.package-lock.json in the folder npm installed the package `name` into). `peers` names the package's own peer dependencies.
 * Returns { problems, notes, compared }: a problem names one package more, less or different; a note names a listed package npm leaves out
 * on this system because the list gives it for another (os, cpu).
 */
export function compareInstall({ name, shrinkwrap, installed, peers = [] }) {
  const inside = `node_modules/${name}/`;
  const got = new Map();
  const beside = [];
  for (const [at, entry] of Object.entries(installed)) {
    if (at === '' || at === `node_modules/${name}`) continue;
    if (at.startsWith(inside)) got.set(at.slice(inside.length), entry);
    else beside.push([at, entry]);
  }
  const problems = [];
  const notes = [];
  let compared = 0;
  for (const [at, entry] of Object.entries(shrinkwrap.packages ?? {})) {
    if (at === '') continue;
    const label = `${nameAt(at, entry)}@${entry.version}`;
    const found = got.get(at);
    if (found === undefined) {
      if (entry.optional === true && !onThisSystem(entry)) notes.push(`${label} (${at}) is listed for another system (os ${JSON.stringify(entry.os ?? [])}, cpu ${JSON.stringify(entry.cpu ?? [])}), and npm left it out here`);
      else problems.push(`one package less: the list holds ${label} at ${at}, and npm did not install it there`);
      continue;
    }
    compared += 1;
    const differences = [];
    if (nameAt(at, found) !== nameAt(at, entry)) differences.push(`the package ${nameAt(at, found)}, not ${nameAt(at, entry)}`);
    if (found.version !== entry.version) differences.push(`version ${found.version}, not ${entry.version}`);
    if (found.integrity !== entry.integrity) differences.push(`checksum ${found.integrity ?? 'none'}, not ${entry.integrity ?? 'none'}`);
    if (differences.length > 0) problems.push(`one package different: the list holds ${label} at ${at}, and npm installed ${differences.join(', ')}`);
  }
  for (const [at, entry] of got) {
    if (shrinkwrap.packages?.[at] === undefined) problems.push(`one package more: npm installed ${nameAt(at, entry)}@${entry.version} at ${inside}${at}, and the list does not hold it`);
  }
  // npm installs a dependency's list as written: an entry the list lacks is not fetched, and an entry nothing needs is installed all the same.
  // So the tree npm made is walked from the package: each dependency must reach a copy, and each copy must be reached.
  const reached = new Set();
  const nearest = (from, wanted) => {
    for (let at = from; ; at = at.replace(/\/?node_modules\/(?:@[^/]+\/)?[^/]+$/, '')) {
      const candidate = `${at === '' ? '' : `${at}/`}node_modules/${wanted}`;
      if (installed[candidate] !== undefined) return candidate;
      if (at === '') return undefined;
    }
  };
  const queue = [`node_modules/${name}`];
  for (let head = 0; head < queue.length; head += 1) {
    const at = queue[head];
    const entry = installed[at] ?? {};
    const optionalPeers = new Set(Object.entries(entry.peerDependenciesMeta ?? {}).filter(([, meta]) => meta?.optional === true).map(([peer]) => peer));
    const needs = [...Object.keys(entry.dependencies ?? {}).map((each) => [each, true]), ...Object.keys(entry.optionalDependencies ?? {}).map((each) => [each, false]), ...Object.keys(entry.peerDependencies ?? {}).map((each) => [each, !optionalPeers.has(each)])];
    for (const [wanted, required] of needs) {
      const copy = nearest(at, wanted);
      if (copy === undefined) {
        if (required) problems.push(`one package less: ${nameAt(at, entry)}@${entry.version} (${at}) needs ${wanted}, and npm installed no ${wanted} it can reach`);
      } else if (!reached.has(copy)) {
        reached.add(copy);
        queue.push(copy);
      }
    }
  }
  for (const [at, entry] of Object.entries(installed)) {
    if (at === '' || at === `node_modules/${name}` || reached.has(at)) continue;
    const listed = at.startsWith(inside) && shrinkwrap.packages?.[at.slice(inside.length)] !== undefined;
    if (listed) problems.push(`one package more: npm installed ${nameAt(at, entry)}@${entry.version} at ${at}, and nothing the package needs depends on it`);
  }
  for (const [at, entry] of beside) {
    const label = `${nameAt(at, entry)}@${entry.version}`;
    problems.push(
      peers.includes(nameAt(at, entry)) && at === `node_modules/${nameAt(at, entry)}`
        ? `one package more: npm installed ${label} beside the package, at ${at}, because ${name} declares it as a peer dependency; npm resolves a peer beside the package when the person installs, so the list inside the package cannot fix it`
        : `one package more: npm installed ${label} beside the package, at ${at}, and the list does not hold it`,
    );
  }
  return { problems, notes, compared };
}

const readFromTarball = (tarball, file) => {
  try {
    return execFileSync('tar', ['-xzOf', tarball, `package/${file}`], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
  } catch {
    return undefined;
  }
};

/** A loopback registry: the record and the tarball of one package, and a redirect to `upstream` for every other request. */
function frontRegistry({ tarball, manifest, upstream }) {
  const bytes = fs.readFileSync(tarball);
  const file = `-/front/${manifest.name.split('/').pop()}-${manifest.version}.tgz`;
  const server = http.createServer((request, response) => {
    const asked = decodeURIComponent(request.url.split('?')[0]).replace(/^\//, '');
    const here = `http://127.0.0.1:${server.address().port}/`;
    if (asked === manifest.name) {
      const integrity = `sha512-${crypto.createHash('sha512').update(bytes).digest('base64')}`;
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

/** The environment npm runs in: none of this machine user's npm settings, no token, nothing inherited that configures npm. */
export function npmEnvironment(home) {
  const env = {};
  for (const [key, value] of Object.entries(process.env)) {
    if (/^npm_config_/i.test(key) || /token|auth|password/i.test(key)) continue;
    env[key] = value;
  }
  fs.mkdirSync(path.join(home, 'cache'), { recursive: true });
  fs.writeFileSync(path.join(home, 'npmrc'), '');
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

async function run(args) {
  const [tarball, ...rest] = args;
  if (tarball === undefined || (rest.length > 0 && (rest[0] !== '--registry' || rest[1] === undefined))) throw new Refusal('usage: node scripts/install-matches-shrinkwrap.mjs <tarball> [--registry <url>]');
  const upstream = rest[1] === undefined ? NPM_REGISTRY : rest[1].replace(/\/?$/, '/');
  if (upstream !== NPM_REGISTRY && (process.env.GITHUB_ACTIONS ?? '') !== '') throw new Refusal(`Expected the npm registry, ${NPM_REGISTRY}, in GitHub Actions, where a release is proved; found --registry ${upstream}.`);
  if (!fs.existsSync(tarball)) throw new Refusal(`Expected the npm tarball at ${tarball}; found no such file.`);
  const manifestText = readFromTarball(tarball, 'package.json');
  if (manifestText === undefined) throw new Refusal(`Expected ${tarball} to be an npm tarball holding package/package.json; it holds none.`);
  const manifest = JSON.parse(manifestText);
  const listText = readFromTarball(tarball, 'npm-shrinkwrap.json');
  if (listText === undefined) throw new Refusal(`Expected ${tarball} to hold npm-shrinkwrap.json, the list of what it installs; it holds none.`);
  const shrinkwrap = JSON.parse(listText);
  const scratch = fs.mkdtempSync(path.join(os.tmpdir(), 'lf-install-check-'));
  const server = await frontRegistry({ tarball, manifest, upstream });
  try {
    const project = path.join(scratch, 'project');
    fs.mkdirSync(project);
    fs.writeFileSync(path.join(project, 'package.json'), `${JSON.stringify({ name: 'install-check', version: '0.0.0', private: true }, null, 2)}\n`);
    const front = `http://127.0.0.1:${server.address().port}/`;
    const npmArgs = ['install', `${manifest.name}@${manifest.version}`, '--ignore-scripts', '--omit=dev', '--no-audit', '--no-fund', '--no-update-notifier', '--replace-registry-host=never', '--fetch-retries=2', '--fetch-retry-mintimeout=2000', '--fetch-retry-maxtimeout=10000', '--registry', front];
    console.log(`npm ${npmArgs.join(' ')}   (in ${project}; ${front} answers for ${manifest.name}@${manifest.version} from ${tarball} and sends every other request to ${upstream})`);
    const ran = await runNpm(npmArgs, { cwd: project, env: npmEnvironment(path.join(scratch, 'home')) });
    if (ran.status !== 0) {
      console.error(ran.output.trimEnd());
      throw new Refusal(`Expected npm to install ${manifest.name}@${manifest.version} from its list; npm refused (above, exit ${ran.status}), so the list is not what an install gives.`);
    }
    const record = path.join(project, 'node_modules', '.package-lock.json');
    if (!fs.existsSync(record)) throw new Refusal(`Expected npm to write its record of what it installed, ${record}; found none.`);
    const installed = JSON.parse(fs.readFileSync(record, 'utf8')).packages ?? {};
    if (installed[`node_modules/${manifest.name}`]?.hasShrinkwrap !== true) throw new Refusal(`Expected npm to read the npm-shrinkwrap.json of ${manifest.name}@${manifest.version}; its record does not say it did (no hasShrinkwrap), so nothing was compared.`);
    const { problems, notes, compared } = compareInstall({ name: manifest.name, shrinkwrap, installed, peers: Object.keys(manifest.peerDependencies ?? {}).filter((peer) => manifest.peerDependenciesMeta?.[peer]?.optional !== true) });
    for (const note of notes) console.log(`left out on this system: ${note}`);
    console.log(`npm installed ${Object.keys(installed).length} packages, the package included: ${bytesUnder(path.join(project, 'node_modules'))} bytes on disk`);
    if (problems.length > 0) {
      console.error(`${manifest.name}@${manifest.version}: what npm installed differs from its npm-shrinkwrap.json in ${problems.length} package${problems.length === 1 ? '' : 's'}:`);
      for (const problem of problems) console.error(`  ${problem}`);
      return 1;
    }
    console.log(`${manifest.name}@${manifest.version}: npm installed exactly the ${compared} packages its npm-shrinkwrap.json lists (same paths, versions and checksums), and nothing else, from ${upstream}; ${bytesUnder(path.join(project, 'node_modules'))} bytes on disk, the package included`);
    return 0;
  } finally {
    server.close();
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
