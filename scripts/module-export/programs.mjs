#!/usr/bin/env node
// Prints the listen-fire releases a module's checks run, one per line, each
// with why: programs.json's `newest`, and the later of its `tooling` and the
// first release that speaks the adapter protocol minor the module states.
// The module must be built: its stated minor is read from the module itself,
// with `listen-fire modules show`.
//
//   node scripts/programs.mjs <module folder>
//
// The listen-fire that reads the minor is LF_PROGRAMS when it is set, else the
// newest release, installed at .programs/<newest>/bin/listen-fire.
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const fail = (message) => {
  console.error(message);
  process.exit(1);
};

const given = process.argv[2];
if (given === undefined) {
  console.error('usage: node scripts/programs.mjs <module folder>, for example modules/airtable');
  process.exit(2);
}
const folder = resolve(given);
if (dirname(folder) !== join(root, 'modules') || !existsSync(join(folder, 'package.json'))) {
  fail(`Expected a module folder with a package.json in ${join(root, 'modules')}; found ${given}.`);
}

const programs = JSON.parse(readFileSync(join(root, 'programs.json'), 'utf8'));

// A module that fills a host role states no adapter protocol minor (it speaks its role's contract, and `modules show` refuses it),
// so only the newest release is named, which is the one check-module.sh skips the kit run under.
if (typeof JSON.parse(readFileSync(join(folder, 'package.json'), 'utf8')).lf?.role === 'string') {
  console.log(`${programs.newest} newest`);
  process.exit(0);
}
const local = process.env.LF_PROGRAMS || undefined;
const RELEASE = /^(\d+)\.(\d+)\.(\d+)(-[0-9A-Za-z.-]+)?$/;
for (const field of ['newest', 'tooling']) {
  if (local === undefined && !RELEASE.test(String(programs[field]))) {
    fail(`Expected programs.json to give ${field} as a listen-fire release, such as 0.16.5; found ${JSON.stringify(programs[field])}.`);
  }
}

const program = local ?? join(root, '.programs', programs.newest, 'bin', 'listen-fire');
if (!existsSync(program)) fail(`Expected listen-fire ${programs.newest} at ${relative(root, program)}; found nothing there. scripts/check-module.sh installs it.`);

let text;
try {
  text = execFileSync(program, ['modules', 'show', folder, '--json'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'] });
} catch (error) {
  fail(`listen-fire modules show ${relative(root, folder)} failed, so the adapter protocol minor it states is unknown:\n${error.stdout ?? ''}${error.stderr ?? ''}`);
}
const shown = JSON.parse(text);
const module = shown.module;
const minor = shown.protocolMinor;
if (!Number.isInteger(minor)) fail(`Expected listen-fire modules show ${module} to give protocolMinor as a whole number; found ${JSON.stringify(minor)}.`);
const first = programs.minors?.[String(minor)];
if (first === undefined) fail(`${module} states adapter protocol 2.${minor}, and programs.json has no minors entry "${minor}". Add the first listen-fire release that speaks 2.${minor}.`);

// A value that is not a release yet stands for one later than any minors entry.
const later = (a, b) => {
  const [x, y] = [RELEASE.exec(a), RELEASE.exec(b)];
  if (x === null) return a;
  if (y === null) return b;
  for (const i of [1, 2, 3]) if (Number(x[i]) !== Number(y[i])) return Number(x[i]) > Number(y[i]) ? a : b;
  if ((x[4] === undefined) !== (y[4] === undefined)) return x[4] === undefined ? a : b;
  return a;
};
const second = later(programs.tooling, first);
console.log(`${programs.newest} newest`);
if (second !== programs.newest) console.log(`${second} for adapter protocol 2.${minor}: the later of tooling (${programs.tooling}) and minors "${minor}" (${first})`);
