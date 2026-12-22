#!/usr/bin/env node
// A job that takes files from an earlier job downloads them to a fresh folder outside its checkout (under runner.temp), and only this
// script moves them in: an artifact is written by a job that ran code not from the commit, so whatever else it holds (a script, an
// .npmrc, a package.json) must never land where this job reads code or configuration. It refuses unless the downloaded folder holds
// exactly the files named, each a regular file, and nothing else; only then does it copy each to the same path under the destination,
// where none may exist yet (a fresh checkout has none of them).
//
//   node scripts/take-handed-files.mjs <downloaded folder> <destination folder> <path inside it>...
import { copyFileSync, lstatSync, mkdirSync, readdirSync } from 'node:fs';
import { dirname, join, normalize, sep } from 'node:path';

const [from, to, ...wanted] = process.argv.slice(2);
if (from === undefined || to === undefined || wanted.length === 0) {
  console.error('usage: node scripts/take-handed-files.mjs <downloaded folder> <destination folder> <path inside it>...');
  process.exit(2);
}
for (const file of wanted) {
  if (file.startsWith('/') || normalize(file) !== file || file.split('/').some((part) => part === '' || part === '.' || part === '..')) {
    console.error(`Expected each path to take to be a plain relative path; found ${JSON.stringify(file)}.`);
    process.exit(2);
  }
}

const kind = (stat) => (stat.isSymbolicLink() ? 'a symbolic link' : stat.isDirectory() ? 'a folder' : stat.isFile() ? 'a file' : 'neither a file nor a folder');
const statOf = (place) => {
  try {
    return lstatSync(place);
  } catch (error) {
    if (error?.code === 'ENOENT') return null;
    throw error;
  }
};
const problems = [];
const rootStat = statOf(from);
if (rootStat === null || !rootStat.isDirectory()) {
  console.error(`Expected ${from} to be the folder the files were downloaded to; it is ${rootStat === null ? 'absent' : kind(rootStat)}. Nothing was taken.`);
  process.exit(1);
}
const parents = new Set(wanted.flatMap((file) => file.split('/').slice(0, -1).map((_, index, parts) => parts.slice(0, index + 1).join('/'))));
const walk = (inside) => {
  for (const entry of readdirSync(join(from, inside)).sort()) {
    const relative = inside === '' ? entry : `${inside}/${entry}`;
    const stat = lstatSync(join(from, relative));
    if (stat.isDirectory() && parents.has(relative)) walk(relative);
    else if (stat.isFile() && wanted.includes(relative)) continue;
    else problems.push(`it holds ${JSON.stringify(relative)}, ${kind(stat)} that is not one of the files to take`);
  }
};
walk('');
for (const file of wanted) {
  const stat = statOf(join(from, file));
  if (stat === null) problems.push(`it holds no ${file}`);
  else if (!stat.isFile()) problems.push(`its ${file} is ${kind(stat)}, not a file`);
}
if (problems.length > 0) {
  console.error(`Expected ${from} to hold exactly ${wanted.join(', ')}, each a file, and nothing else; ${problems.join('; ')}. Nothing was taken.`);
  process.exit(1);
}
for (const file of wanted) {
  const parts = file.split('/');
  for (let index = 1; index <= parts.length; index++) {
    const place = join(to, ...parts.slice(0, index));
    const stat = statOf(place);
    if (stat === null) break;
    if (index === parts.length || !stat.isDirectory()) {
      console.error(`Expected no ${place.split(sep).join('/')} before the files are taken (a fresh checkout has none); it is ${kind(stat)}. Nothing was taken.`);
      process.exit(1);
    }
  }
}
for (const file of wanted) {
  mkdirSync(dirname(join(to, file)), { recursive: true });
  copyFileSync(join(from, file), join(to, file));
  console.log(`${file}: taken from ${from}`);
}
