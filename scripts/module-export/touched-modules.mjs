#!/usr/bin/env node
// Reads the paths a change touched, one per line, and prints the module
// folders to check as a JSON array, for check.yml. A module is checked when a
// file in its folder changed. Every module is checked when a file outside
// modules/ changed (programs.json, a script, the root package files), except
// a Markdown file. A module folder the change deleted is not checked, and it
// says so on stderr.
//
//   git diff --no-renames --name-only <base> HEAD | node scripts/touched-modules.mjs
//   node scripts/touched-modules.mjs --all
import { existsSync, readFileSync, readdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const every = readdirSync(join(root, 'modules'))
  .filter((dir) => existsSync(join(root, 'modules', dir, 'package.json')))
  .sort()
  .map((dir) => `modules/${dir}`);

let wanted;
if (process.argv[2] === '--all') {
  wanted = every;
} else {
  const paths = readFileSync(0, 'utf8').split('\n').map((line) => line.trim()).filter((line) => line !== '');
  const inModule = (path) => /^modules\/[^/]+\//.exec(path)?.[0].slice(0, -1);
  if (paths.some((path) => inModule(path) === undefined && !path.endsWith('.md'))) {
    wanted = every;
  } else {
    wanted = every.filter((folder) => paths.some((path) => inModule(path) === folder));
    for (const gone of new Set(paths.map(inModule).filter((folder) => folder !== undefined && !every.includes(folder)))) {
      console.error(`${gone} is not in this commit, so it has nothing to check.`);
    }
  }
}
console.log(JSON.stringify(wanted));
