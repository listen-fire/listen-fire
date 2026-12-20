#!/usr/bin/env node
// Builds a module's npm package into its dist/: the JavaScript and declarations
// a Node host loads, from the module's tsconfig.build.json. Run it before
// lf-build-component, which writes the component into the same dist/.
//
//   node scripts/build-npm-package.mjs <module folder>
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, rmSync } from 'node:fs';
import { createRequire } from 'node:module';
import { basename, dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const given = process.argv[2];
if (given === undefined) {
  console.error('usage: node scripts/build-npm-package.mjs <module folder>, for example modules/airtable');
  process.exit(2);
}
const folder = resolve(given);
if (dirname(folder) !== join(root, 'modules') || !existsSync(join(folder, 'package.json'))) {
  console.error(`Expected a module folder with a package.json in ${join(root, 'modules')}; found ${given}.`);
  process.exit(1);
}
if (!existsSync(join(folder, 'tsconfig.build.json'))) {
  console.error(`Expected ${relative(root, folder)}/tsconfig.build.json, which says how to build the npm package; found none.`);
  process.exit(1);
}

const manifest = JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8'));
const dist = join(folder, 'dist');
rmSync(dist, { recursive: true, force: true });
const tsc = createRequire(join(folder, 'package.json')).resolve('typescript/bin/tsc');
execFileSync(process.execPath, [tsc, '-p', 'tsconfig.build.json'], { cwd: folder, stdio: 'inherit' });

const { publishConfig = {} } = manifest;
const entries = [publishConfig.main, publishConfig.types];
for (const [subpath, target] of Object.entries(publishConfig.exports ?? {})) {
  if (subpath.includes('*')) continue;
  entries.push(...(typeof target === 'string' ? [target] : Object.values(target)));
}
const missing = entries.filter((entry) => typeof entry === 'string' && entry !== './package.json' && !existsSync(join(folder, entry)));
if (missing.length > 0) {
  console.error(`${basename(folder)}/package.json publishes ${missing.join(', ')}; the build made no such file.`);
  process.exit(1);
}
console.log(`built ${manifest.name} ${manifest.version} into ${relative(root, dist)}`);
