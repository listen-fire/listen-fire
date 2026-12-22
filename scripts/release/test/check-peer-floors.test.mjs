// Run from anywhere: node scripts/release/test/check-peer-floors.test.mjs
// Proves check-peer-floors.mjs finds every package it checks, with no network: only the test that lists the
// packages runs, and it reads each package.json from the tree. The checks that install older cores are left out.
import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = execFileSync('git', ['rev-parse', '--show-toplevel'], { cwd: here, encoding: 'utf8' }).trim();

const result = spawnSync('node', [join(root, 'scripts/release/check-peer-floors.mjs'), '--testNamePattern', 'are there to check'], { cwd: root, encoding: 'utf8' });
const out = `${result.stdout}${result.stderr}`;
assert.equal(result.status, 0, out);
assert.match(out, /Tests:\s+\d+ skipped, 1 passed/, out);
console.log('check-peer-floors finds every package it checks');
