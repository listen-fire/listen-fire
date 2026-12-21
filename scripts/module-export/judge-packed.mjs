#!/usr/bin/env node
// The release's verify job reads the packed file against its own fresh checkout, and the file is judged whole before anything of it is used.
// It judges the npm file of both kinds of module: a process module's (--list), and a module with a component's (--component).
// The strict reader (filesIn) refuses every entry that is not a plain file or a folder and every name that is absolute, holds `..` or lies
// outside package/; nothing is unpacked here. Then every file in it must be one of:
//   - the package.json, which must equal the committed one in every field but those the pack itself rewrites (PACK_REWRITES below);
//   - the npm-shrinkwrap.json the verify job made itself from the committed pnpm-lock.yaml, byte for byte;
//   - a file of the module's folder at the same path in this checkout, with the same bytes (LICENSE may instead be the repository root's: ROOT_LICENSE);
//   - a file under the build output folder (BUILD_OUTPUT), when the committed package.json names it in "files".
// Anything else fails by name. What this cannot judge is the JavaScript under the build output folder: the build that writes it runs among the
// repository's installed packages (in the test job for a process module, in the verify job itself for a module with a component), so code run
// there can shape those files.
// A module with a component differs in three ways, each for a reason:
//   - its committed files are read from the commit (HEAD), not from the checkout: its verify job builds and packs in this same checkout before it
//     judges, and the build runs the repository's packages, which could rewrite a file of the folder or add one beside the committed ones;
//   - its package.json keeps its "lf" block, which is compared as any other field (a process module has none, and one is refused);
//   - it has no list and no install entry; instead the component under the build output folder must be, byte for byte, the file the check built
//     and recorded, which the registry gets.
//
//   node scripts/judge-packed.mjs <module folder> <packed file> --list <the npm-shrinkwrap.json made here>
//   node scripts/judge-packed.mjs <module folder> <packed file> --component <the component the check built, under the build output folder>
import { execFileSync } from 'node:child_process';
import { lstatSync, readFileSync, readdirSync, realpathSync } from 'node:fs';
import { basename, dirname, join, relative, resolve } from 'node:path';
import { isDeepStrictEqual } from 'node:util';
import { fileURLToPath } from 'node:url';
import { filesIn } from './install-matches-shrinkwrap.mjs';
import { Refusal } from './load-semver.mjs';

// The folder build-npm-package.mjs writes the JavaScript and declarations into (it removes and recreates `dist`), and so the only folder of the
// packed file that is not a committed file.
export const BUILD_OUTPUT = 'dist';

// The fields of package.json that `pnpm pack` moves out of publishConfig to the top of the packed package.json, so that the published package points at
// the build and not at the sources (pnpm's publishConfig whitelist). Each is the committed publishConfig's value in the packed file, and it is removed from
// the packed publishConfig, which is removed when it is then empty. Nothing else about package.json differs from the committed file: the move already
// writes published ranges for every workspace dependency, so pnpm has no `workspace:` range to rewrite, and the release step sets no field of its own.
export const PACK_REWRITES = ['bin', 'main', 'module', 'types', 'typings', 'exports', 'imports', 'browser', 'esnext', 'es2015', 'unpkg', 'umd:main', 'typesVersions', 'type', 'cpu', 'os', 'libc'];

/** The package.json `pnpm pack` makes from the committed one. */
export function packedManifestOf(committed) {
  const expected = structuredClone(committed);
  if (expected.publishConfig !== null && typeof expected.publishConfig === 'object') {
    for (const field of PACK_REWRITES) {
      if (!(field in expected.publishConfig)) continue;
      expected[field] = expected.publishConfig[field];
      delete expected.publishConfig[field];
    }
    if (Object.keys(expected.publishConfig).length === 0) delete expected.publishConfig;
  }
  return expected;
}

// pnpm pack copies the repository root's LICENSE into a package whose folder holds none (seen in the real pack of wake-cloud-tasks); the one file the
// packed file may hold that is not in the module's folder, and only with the root file's bytes.
const ROOT_LICENSE = 'LICENSE';

const shown = (value) => JSON.stringify(value) ?? 'absent';

/** The committed file at `inside` in the module folder, as bytes, or null when the checkout holds no plain file there. */
function committedFile(folder, inside) {
  try {
    const at = join(folder, inside);
    // The real path, so that a link to a folder on the way cannot pass a file outside the module's folder as committed.
    if (realpathSync(at) !== join(realpathSync(folder), inside)) return null;
    return lstatSync(at).isFile() ? readFileSync(at) : null;
  } catch {
    return null;
  }
}

/** The file at `inside` in `folder` as the commit (HEAD) holds it, as bytes, or null when the commit holds no plain file there (a link is not one). */
function fileAtCommit(folder, inside) {
  let listed;
  try {
    listed = execFileSync('git', ['--literal-pathspecs', '-C', folder, 'ls-tree', '-z', 'HEAD', '--', `./${inside}`], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });
  } catch {
    return null;
  }
  const match = /^(100644|100755) blob ([0-9a-f]+)\t/.exec(listed);
  if (match === null || listed.split('\0').filter(Boolean).length !== 1) return null;
  return execFileSync('git', ['-C', folder, 'cat-file', 'blob', match[2]], { maxBuffer: 1 << 30 });
}

/**
 * What is wrong with the packed `files` (a Map of name inside package/ to bytes), as sentences; empty when nothing is. A process module gives
 * `list`; a module with a component gives `component`, { inside, bytes }: where the packed file carries it, and the bytes the check built.
 */
export function problemsWith({ folder, files, list, component }) {
  const name = basename(folder);
  const withComponent = component !== undefined;
  const committedAt = withComponent ? fileAtCommit : committedFile;
  const atThisCommit = withComponent ? `modules/${name} at this commit (HEAD)` : `modules/${name} at this commit`;
  const problems = [];
  const packedText = files.get('package.json');
  let committed;
  try {
    const text = committedAt(folder, 'package.json');
    if (text === null) return [`${atThisCommit} holds no package.json`];
    committed = JSON.parse(text.toString('utf8'));
  } catch (error) {
    return [`modules/${name}/package.json is not JSON (${error.message})`];
  }
  let packed;
  if (packedText === undefined) problems.push('the file holds no package/package.json');
  else {
    try {
      packed = JSON.parse(packedText.toString('utf8'));
    } catch (error) {
      problems.push(`package/package.json is not JSON (${error.message})`);
    }
  }
  if (packed !== undefined) {
    if (packed === null || typeof packed !== 'object' || Array.isArray(packed)) problems.push('package/package.json is not an object');
    else {
      if (!withComponent && packed.lf !== undefined) problems.push('package/package.json holds an "lf" block, which a process module has none of: it would skip the process module checks of the pack check');
      const expected = packedManifestOf(committed);
      for (const field of [...new Set([...Object.keys(expected), ...Object.keys(packed)])]) {
        if (!withComponent && field === 'lf' && packed.lf !== undefined) continue;
        if (!isDeepStrictEqual(packed[field], expected[field])) problems.push(`package.json field ${JSON.stringify(field)} is ${shown(packed[field])} in the file; the committed package.json makes it ${shown(expected[field])}`);
      }
    }
  }
  const named = (committed.files ?? []).map((entry) => String(entry).replace(/^\.\//, '').replace(/\/+$/, ''));
  const builtHere = named.includes(BUILD_OUTPUT);
  if (withComponent) {
    const carried = files.get(component.inside);
    if (carried === undefined) problems.push(`the file holds no package/${component.inside}, the component the check built`);
    else if (!carried.equals(component.bytes)) problems.push(`package/${component.inside} differs from modules/${name}/${component.inside}, the component the check built: it must be byte for byte that file`);
  } else {
    const entries = readdirSync(folder).filter((file) => /^lf-external(?:\.[a-z0-9_-]+)?\.yaml$/.test(file));
    for (const entry of entries) if (!files.has(entry)) problems.push(`the file holds no package/${entry}, the install entry modules/${name}/${entry}`);
    if (!files.has('npm-shrinkwrap.json')) problems.push('the file holds no package/npm-shrinkwrap.json');
  }
  for (const [inside, bytes] of files) {
    if (inside === 'package.json') continue;
    if (!withComponent && inside === 'npm-shrinkwrap.json') {
      if (!bytes.equals(list)) problems.push('the npm-shrinkwrap.json inside the file differs from the one made here from the committed pnpm-lock.yaml: it must be byte for byte that one');
      continue;
    }
    if (inside.startsWith(`${BUILD_OUTPUT}/`)) {
      if (!builtHere) problems.push(`package/${inside} is under ${BUILD_OUTPUT}/, which the committed package.json does not name in "files"`);
      continue;
    }
    const own = committedAt(folder, inside);
    const atCheckout = own ?? (inside === ROOT_LICENSE ? committedAt(dirname(dirname(folder)), inside) : null);
    if (atCheckout === null) problems.push(`package/${inside} is neither a file of ${atThisCommit} nor under ${BUILD_OUTPUT}/ (the build output folder)`);
    else if (!atCheckout.equals(bytes)) problems.push(`package/${inside} differs from the committed ${own === null ? `${inside} of the repository root` : `modules/${name}/${inside}`}: it must be byte for byte that file`);
  }
  return problems;
}

const USAGE = `usage: node scripts/judge-packed.mjs <module folder> <packed file> --list <the npm-shrinkwrap.json made here>
       node scripts/judge-packed.mjs <module folder> <packed file> --component <the component the check built, under ${BUILD_OUTPUT}/>`;

function run(args) {
  const [folder, packedFile, flag, given, ...extra] = args;
  if (folder === undefined || packedFile === undefined || !['--list', '--component'].includes(flag) || given === undefined || extra.length > 0) {
    console.error(USAGE);
    return 2;
  }
  let component;
  if (flag === '--component') {
    const inside = relative(resolve(folder), resolve(given));
    if (!inside.startsWith(`${BUILD_OUTPUT}/`)) {
      console.error(`Expected --component to name the component under ${join(folder, BUILD_OUTPUT)}/; found ${JSON.stringify(given)}.\n${USAGE}`);
      return 2;
    }
    component = { inside, bytes: readFileSync(given) };
  }
  let files;
  try {
    files = filesIn(readFileSync(packedFile), null);
  } catch (error) {
    if (!(error instanceof Refusal)) throw error;
    console.error(`The packed file ${packedFile} ${error.message}, so listen-fire add refuses it (it reads a package file this way). Nothing is kept.`);
    return 1;
  }
  const problems = problemsWith(component === undefined ? { folder, files, list: readFileSync(given) } : { folder, files, component });
  const shownFile = relative(process.cwd(), packedFile) || packedFile;
  if (problems.length > 0) {
    const what = component === undefined
      ? `the tarball the test job packed to hold only what modules/${basename(folder)} commits, its build under ${BUILD_OUTPUT}/ and the list made here`
      : `${shownFile} to hold only what modules/${basename(folder)} commits and its build under ${BUILD_OUTPUT}/, the component the check built among it`;
    console.error(`Expected ${what}:\n  ${problems.join('\n  ')}\nNothing is kept.`);
    return 1;
  }
  console.log(component === undefined
    ? `${shownFile}: ${files.size} files, each committed, the list made here, or under ${BUILD_OUTPUT}/; its package.json is the committed one.`
    : `${shownFile}: ${files.size} files, each committed or under ${BUILD_OUTPUT}/, ${component.inside} the component the check built; its package.json is the committed one.`);
  return 0;
}

if (process.argv[1] && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) process.exitCode = run(process.argv.slice(2));
