// `listen-fire --version`: the first line is `listen-fire <version>` (Homebrew's test and the
// upgrade tests read it), then the adapter protocol range listen-fire speaks, then the
// modules bundled beside it with the versions they carry.

import { test } from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { RELEASE, RELEASE_RE } from './release';
import { lf, lfCommand, project } from './example';

function version(env: Record<string, string>): string[] {
  const run = spawnSync(...lfCommand(['--version']), { encoding: 'utf8', env: { ...process.env, ...env } });
  assert.equal(run.status, 0, run.stderr);
  return run.stdout.trimEnd().split('\n');
}

test('listen-fire --version starts with listen-fire <version>, names the protocol range, and lists the bundled modules from VERSIONS', () => {
  const bundle = mkdtempSync(join(tmpdir(), 'lf-bundle-'));
  writeFileSync(join(bundle, 'VERSIONS'), '@listen-fire/slack 0.12.7\nmodule-kit 0.12.6\n');
  const lines = version({ LF_MODULES_DIR: bundle });
  assert.match(lines[0], /^listen-fire \d+\.\d+\.\d+/);
  assert.match(lines[1], /^adapter protocol 2\.0–2\.\d+$/);
  assert.equal(lines[2], `bundled modules (${bundle}):`);
  assert.deepEqual(lines.slice(3), ['  @listen-fire/slack 0.12.7', '  module-kit 0.12.6']);
});

test('without a VERSIONS file, listen-fire --version reads each bundled folder\'s package.json', () => {
  const bundle = mkdtempSync(join(tmpdir(), 'lf-bundle-'));
  mkdirSync(join(bundle, 'slack'));
  writeFileSync(join(bundle, 'slack', 'package.json'), JSON.stringify({ name: '@listen-fire/slack', version: '0.12.9' }));
  const lines = version({ LF_MODULES_DIR: bundle });
  assert.match(lines[0], /^listen-fire \d/);
  assert.ok(lines.includes('  @listen-fire/slack 0.12.9'), lines.join('\n'));
});

test('a project pinned to 0.12 is refused by name and upgrade moves its pin to this release', () => {
  const dir = project();
  writeFileSync(join(dir, 'lf.yaml'), readFileSync(join(dir, 'lf.yaml'), 'utf8').replace(/^engine: .*$/m, 'engine: 0.12.13'));
  const checked = lf(dir, 'check');
  assert.equal(checked.code, 1, checked.out);
  assert.match(checked.out, new RegExp(String.raw`lf\.yaml pins engine 0\.12\.13, which this listen-fire \(${RELEASE_RE}\) does not read; run \`listen-fire upgrade\``));
  assert.equal(lf(dir, 'upgrade').code, 0);
  assert.match(readFileSync(join(dir, 'lf.yaml'), 'utf8'), new RegExp(String.raw`^engine: ${RELEASE_RE}$`, 'm'));
});

// The keys either side of this release, from its own version, so the test
// follows every release bump: a pin of the key before is refused by `check`
// and `run` and moved by `upgrade`; a pin of the key after is refused and
// left alone.
const [major, minor] = RELEASE.split('.').map(Number);
const previousKey = major === 0 ? `0.${minor - 1}.9` : `${major - 1}.9.0`;
const nextKey = major === 0 ? `0.${minor + 1}.0` : `${major + 1}.0.0`;
const escaped = (version: string): string => version.replace(/\./g, '\\.');

test('a project pinned to the key before this release is refused by check and run, and upgrade moves its pin', () => {
  const dir = project();
  writeFileSync(join(dir, 'lf.yaml'), readFileSync(join(dir, 'lf.yaml'), 'utf8').replace(/^engine: .*$/m, `engine: ${previousKey}`));
  const refusal = new RegExp(String.raw`lf\.yaml pins engine ${escaped(previousKey)}, which this listen-fire \(${RELEASE_RE}\) does not read; run \`listen-fire upgrade\``);
  for (const args of [['check'], ['run', 'companies']]) {
    const refused = lf(dir, ...args);
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, refusal);
  }
  const upgraded = lf(dir, 'upgrade');
  assert.equal(upgraded.code, 0, upgraded.out);
  assert.match(upgraded.out, new RegExp(String.raw`lf\.yaml: engine: ${RELEASE_RE} \(was ${escaped(previousKey)}\)`));
  assert.equal(lf(dir, 'check').code, 0);
});

test('a project pinned to the key after this release is refused by check, run and upgrade, which say to upgrade listen-fire', () => {
  const dir = project();
  writeFileSync(join(dir, 'lf.yaml'), readFileSync(join(dir, 'lf.yaml'), 'utf8').replace(/^engine: .*$/m, `engine: ${nextKey}`));
  const refusal = new RegExp(String.raw`lf\.yaml pins engine ${escaped(nextKey)}, newer than this listen-fire \(${RELEASE_RE}\); upgrade listen-fire`);
  for (const args of [['check'], ['run', 'companies'], ['upgrade']]) {
    const refused = lf(dir, ...args);
    assert.equal(refused.code, 1, refused.out);
    assert.match(refused.out, refusal);
  }
  assert.match(readFileSync(join(dir, 'lf.yaml'), 'utf8'), new RegExp(String.raw`^engine: ${escaped(nextKey)}$`, 'm'));
});
