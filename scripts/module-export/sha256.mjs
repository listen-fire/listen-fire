#!/usr/bin/env node
// Prints a file's sha256 as listen-fire writes a checksum: sha256:<hex>.
//
//   node scripts/sha256.mjs <file>
import { createHash } from 'node:crypto';
import { existsSync, readFileSync, statSync } from 'node:fs';

const file = process.argv[2];
if (file === undefined) {
  console.error('usage: node scripts/sha256.mjs <file>');
  process.exit(2);
}
if (!existsSync(file) || !statSync(file).isFile()) {
  console.error(`Expected a file at ${file}; found none.`);
  process.exit(1);
}
console.log(`sha256:${createHash('sha256').update(readFileSync(file)).digest('hex')}`);
