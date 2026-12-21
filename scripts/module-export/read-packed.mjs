#!/usr/bin/env node
// Prints one file of a packed npm file (package/<name>) to standard output, after the strict reader has judged the whole file: every entry must
// be a plain file or a folder, and no name may be absolute, hold `..` or lie outside package/. Nothing is unpacked, so no tool follows a link or
// a name the file chose. Exit 1, with the reason, when the file is refused or holds no such file.
//
//   node scripts/read-packed.mjs <packed file> <name inside package/>
import { readFileSync } from 'node:fs';
import { filesIn } from './install-matches-shrinkwrap.mjs';
import { Refusal } from './load-semver.mjs';

const [file, name] = process.argv.slice(2);
if (file === undefined || name === undefined) {
  console.error('usage: node scripts/read-packed.mjs <packed file> <name inside package/>');
  process.exit(2);
}
try {
  const bytes = filesIn(readFileSync(file), [name]).get(name);
  if (bytes === undefined) {
    console.error(`Expected the tarball the test job packed to hold package/${name}; it holds none. Nothing is kept.`);
    process.exit(1);
  }
  process.stdout.write(bytes);
} catch (error) {
  if (!(error instanceof Refusal)) throw error;
  console.error(`The packed file ${file} ${error.message}. Nothing is kept.`);
  process.exit(1);
}
