#!/usr/bin/env node
// Packs a built module as npm would receive it, unpacks it, and checks the
// package a Node host would install:
// - `main`, `types` and each exact `exports` target are files in it;
// - the component `lf.component` names is in it, for a module with an lf block; for a process module (no lf block),
//   each lf-external*.yaml beside its package.json, the install entry an operator copies, and each `bin` file;
// - every dependency is a range a registry can resolve (no workspace:, file:,
//   link:, catalog: or portal:);
// - a process module's tarball (no lf block) holds npm-shrinkwrap.json, which lists the packages it installs, its peers included, each
//   the npm registry's file with a sha512 integrity value and none of them a development package, agrees with the package file's own name,
//   version and dependencies, and puts no package inside the engine's audit overrides (audit-overrides.json, refused when absent) out of them;
// - each package its JavaScript requires is a dependency or a peer dependency.
// Prints the tarball's path. Run it after build-npm-package.mjs and lf-build-component.
//
//   node scripts/pack-module.mjs <module folder> <empty folder for the tarball>
//   node scripts/pack-module.mjs <module folder> <empty folder> --packed <tarball> [--registry <url>]
//       checks a file packed earlier (a release's verify job: the test job's file), with the module folder's install entries; packs nothing,
//       so it runs neither pnpm nor npm.
import { execFileSync } from 'node:child_process';
import { builtinModules } from 'node:module';
import { copyFileSync, existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { brokenText, checkShrinkwrapPackages, readOverrides } from './audit-overrides.mjs';
import { Refusal, loadSemver } from './load-semver.mjs';
import { filesIn } from './install-matches-shrinkwrap.mjs';
import { checkShrinkwrap } from './make-shrinkwrap.mjs';

const [givenFolder, givenOut, ...rest] = process.argv.slice(2);
const options = {};
for (let at = 0; at < rest.length; at += 2) {
  if (!['--packed', '--registry'].includes(rest[at]) || rest[at + 1] === undefined || rest[at] in options) options.bad = true;
  else options[rest[at]] = rest[at + 1];
}
if (givenFolder === undefined || givenOut === undefined || options.bad) {
  console.error('usage: node scripts/pack-module.mjs <module folder> <empty folder for the tarball> [--packed <tarball>] [--registry <url>]');
  process.exit(2);
}
const givenPacked = options['--packed'];
// The registry every entry of the list must come from: the npm registry's, or, for a test, an http address on 127.0.0.1 outside GitHub Actions.
const registry = options['--registry'];
if (registry !== undefined && (!/^http:\/\/127\.0\.0\.1:\d+\/$/.test(registry) || (process.env.GITHUB_ACTIONS ?? '') !== '')) {
  console.error(`Expected --registry to be an http address on 127.0.0.1, for a test, and only outside GitHub Actions; found ${registry}.`);
  process.exit(1);
}
const folder = resolve(givenFolder);
const out = resolve(givenOut);
mkdirSync(out, { recursive: true });
if (readdirSync(out).length > 0) {
  console.error(`Expected an empty folder for the tarball; ${out} holds ${readdirSync(out).join(', ')}.`);
  process.exit(1);
}

if (givenPacked === undefined) {
  // The module is already built: a prepack or prepare script would build it again, and the file would no longer be the one the check tested.
  execFileSync('corepack', ['pnpm', 'pack', '--pack-destination', out], { cwd: folder, env: { ...process.env, npm_config_ignore_scripts: 'true' }, stdio: ['ignore', 'ignore', 'inherit'] });
} else {
  if (!existsSync(givenPacked)) {
    console.error(`Expected a packed file at ${givenPacked}; found none.`);
    process.exit(1);
  }
  copyFileSync(givenPacked, join(out, 'packed.tgz'));
}
const tarballs = readdirSync(out).filter((file) => file.endsWith('.tgz'));
if (tarballs.length !== 1) {
  console.error(`Expected pnpm pack to make one tarball in ${out}; found ${tarballs.length}.`);
  process.exit(1);
}
const tarball = join(out, tarballs[0]);
// The file is read by the strict reader and nothing else: it refuses every entry that is not a plain file or a folder, and every name that is
// absolute, climbs out with `..` or lies outside package/, before one byte is written; then each file is written under `out` by this script, so
// no tool follows a link or a name the file chose.
const unpacked = join(out, 'package');
try {
  for (const [inside, bytes] of filesIn(readFileSync(tarball), null)) {
    mkdirSync(dirname(join(unpacked, inside)), { recursive: true });
    writeFileSync(join(unpacked, inside), bytes);
  }
} catch (error) {
  if (!(error instanceof Refusal)) throw error;
  console.error(`The packed file ${tarball} ${error.message}, so listen-fire add refuses it (it reads a package file this way). Nothing was unpacked.`);
  process.exit(1);
}
if (!existsSync(join(unpacked, 'package.json'))) {
  console.error(`Expected ${tarball} to hold package/package.json; it holds none.`);
  process.exit(1);
}
const packed = JSON.parse(readFileSync(join(unpacked, 'package.json'), 'utf8'));

const problems = [];
const entries = [['main', packed.main], ['types', packed.types]];
if (packed.lf !== undefined) entries.push(['lf.component', packed.lf?.component]);
else {
  for (const file of readdirSync(folder).filter((name) => /^lf-external(?:\.[a-z0-9_-]+)?\.yaml$/.test(name))) entries.push([`the install entry ${file} (add it to "files")`, file]);
  for (const [bin, file] of Object.entries(typeof packed.bin === 'string' ? { [packed.name]: packed.bin } : packed.bin ?? {})) entries.push([`bin["${bin}"]`, file]);
}
for (const [subpath, target] of Object.entries(packed.exports ?? {})) {
  if (subpath.includes('*')) continue;
  for (const [condition, file] of typeof target === 'string' ? [['', target]] : Object.entries(target)) entries.push([`exports["${subpath}"]${condition ? `.${condition}` : ''}`, file]);
}
for (const [field, file] of entries) {
  if (typeof file !== 'string') problems.push(`${field} is not set`);
  else if (!existsSync(join(unpacked, file))) problems.push(`${field} names ${file}, which the package does not hold`);
}

if (packed.lf === undefined) {
  // The hosts it reaches are declared in its own package, as a statement the list shows and a reviewer checks against the source; the host limits nothing.
  const node = packed.lfNode;
  const isHostName = (host) => typeof host === 'string' && /^(?=.{1,253}$)[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)*$/.test(host);
  const isHosts = (value) => Array.isArray(value) && value.length > 0 && value.every(isHostName);
  if (node === null || typeof node !== 'object' || Array.isArray(node)) problems.push('package.json has no "lfNode" block: a process module declares the hosts it reaches, as { "reaches": [...] } or { "reachesAnyHost": true }');
  else {
    const named = node.reaches !== undefined;
    const any = node.reachesAnyHost !== undefined;
    const others = Object.keys(node).filter((key) => key !== 'reaches' && key !== 'reachesAnyHost');
    if (others.length > 0) problems.push(`lfNode holds ${others.map((key) => JSON.stringify(key)).join(', ')}, which listen-fire does not read: it holds exactly one of "reaches" and "reachesAnyHost"`);
    else if (named === any) problems.push(`lfNode must hold exactly one of "reaches" and "reachesAnyHost"; it holds ${named ? 'both' : 'neither'}`);
    else if (named && !isHosts(node.reaches)) problems.push('lfNode.reaches must be a list of host names (lower case letters, digits, hyphens and dots, such as api.example.com), at least one');
    else if (any && node.reachesAnyHost !== true) problems.push('lfNode.reachesAnyHost must be true');
  }
  const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
  const file = join(unpacked, 'npm-shrinkwrap.json');
  if (!existsSync(file)) {
    problems.push('the tarball holds no npm-shrinkwrap.json: make it with scripts/make-shrinkwrap.mjs --lock <pnpm-lock.yaml> before packing, and name it in "files" of package.json');
  } else {
    let shrinkwrap;
    try {
      shrinkwrap = JSON.parse(readFileSync(file, 'utf8'));
    } catch (error) {
      problems.push(`npm-shrinkwrap.json is not JSON: ${error.message}`);
    }
    if (shrinkwrap !== undefined) {
      // `listen-fire add` installs a Node module with every install script off, so a package of its list that needs its own would not work there.
      const rootPackage = join(root, 'package.json');
      const buildNamed = existsSync(rootPackage) ? JSON.parse(readFileSync(rootPackage, 'utf8')).pnpm?.onlyBuiltDependencies ?? [] : [];
      const shipped = new Set(Object.keys(shrinkwrap.packages ?? {}).map((key) => key.slice(key.lastIndexOf('node_modules/') + 'node_modules/'.length)));
      for (const each of buildNamed.filter((one) => shipped.has(one))) {
        problems.push(`the repository's package.json names ${each} in pnpm.onlyBuiltDependencies, so its install script must run, and npm-shrinkwrap.json lists ${each} as a package the module installs: listen-fire add installs a Node module with every install script off, so ${each} would not work there. Name it only if the tests alone need it (a development dependency is not in the list), or take it out of the module's dependencies`);
      }
      try {
        const semver = loadSemver(root);
        for (const problem of checkShrinkwrap({ shrinkwrap, packageJson: packed, semver, ...(registry === undefined ? {} : { registry }) })) problems.push(`npm-shrinkwrap.json: ${problem}`);
        const audit = join(root, 'audit-overrides.json');
        if (!existsSync(audit)) problems.push(`the repository holds no audit-overrides.json at ${audit}, so the list cannot be checked against the engine's audit overrides: the move writes it`);
        else {
          const { broken } = checkShrinkwrapPackages({ shrinkwrap, overrides: readOverrides(readFileSync(audit, 'utf8'), audit).list, semver });
          for (const each of broken) problems.push(`npm-shrinkwrap.json: ${brokenText({ ...each, cause: 'the shrinkwrap lists it' })}`);
        }
      } catch (error) {
        if (!(error instanceof Refusal)) throw error;
        problems.push(error.message);
      }
    }
  }
}

const UNRESOLVABLE = /^(workspace|file|link|catalog|portal):/;
for (const field of ['dependencies', 'peerDependencies', 'optionalDependencies', 'devDependencies']) {
  for (const [name, range] of Object.entries(packed[field] ?? {})) {
    if (UNRESOLVABLE.test(String(range))) problems.push(`${field}.${name} is "${range}", which a registry cannot resolve`);
  }
}

const declared = new Set([...Object.keys(packed.dependencies ?? {}), ...Object.keys(packed.peerDependencies ?? {})]);
const builtins = new Set(builtinModules);
const walk = (dir) =>
  readdirSync(dir, { withFileTypes: true }).flatMap((entry) => (entry.isDirectory() ? walk(join(dir, entry.name)) : [join(dir, entry.name)]));
for (const file of walk(unpacked).filter((file) => file.endsWith('.js'))) {
  for (const [, specifier] of readFileSync(file, 'utf8').matchAll(/require\(["']([^"'.][^"']*)["']\)/g)) {
    const name = specifier.startsWith('@') ? specifier.split('/').slice(0, 2).join('/') : specifier.split('/')[0];
    if (specifier.startsWith('node:') || builtins.has(name) || declared.has(name)) continue;
    problems.push(`${relative(unpacked, file)} requires ${specifier}, and ${name} is neither a dependency nor a peer dependency`);
  }
}

if (problems.length > 0) {
  console.error(`${packed.name} ${packed.version}, packed as ${tarball}:\n  ${problems.join('\n  ')}`);
  process.exit(1);
}
console.log(tarball);
