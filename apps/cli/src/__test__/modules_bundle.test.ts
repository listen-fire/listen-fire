// The modules bundle a release carries beside the binary
// (scripts/dist/build-modules-bundle.mjs), built here into a temporary folder.
// The script installs third party packages with `npm`, which needs a network:
// a stand-in `npm` on the PATH lays down only what the script checks for at its
// end, so what is under test is which of this repository's modules it ships.

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

const REPO = resolve(__dirname, '../../../..');

const work = mkdtempSync(join(tmpdir(), 'lf-bundle-'));
after(() => rmSync(work, { recursive: true, force: true }));

test('the release bundle carries web and no adapter', { timeout: 280_000 }, () => {
  const stand = join(work, 'bin');
  mkdirSync(stand);
  writeFileSync(join(stand, 'npm'), '#!/bin/sh\nmkdir -p node_modules/tsx && echo \'{"name":"tsx"}\' > node_modules/tsx/package.json\n');
  chmodSync(join(stand, 'npm'), 0o755);
  const out = join(work, 'out');

  execFileSync(process.execPath, ['scripts/dist/build-modules-bundle.mjs', out], {
    cwd: REPO,
    env: { ...process.env, PATH: `${stand}:${process.env.PATH ?? ''}` },
    stdio: 'pipe',
    timeout: 270_000,
  });

  assert.ok(existsSync(join(out, 'web')), 'web ships');
  assert.ok(existsSync(join(out, 'node_modules/module-kit/bin/serve-module.cjs')), 'web is served by the kit');
  const adapters = readdirSync(join(REPO, 'modules'), { withFileTypes: true })
    .filter((e) => e.isDirectory() && e.name !== 'web')
    .map((e) => e.name);
  assert.ok(adapters.includes('slack') && adapters.includes('google-drive'), 'the repository still holds the adapter folders');
  for (const name of adapters) assert.equal(existsSync(join(out, name)), false, `${name} is in the bundle`);
  assert.equal(existsSync(join(out, 'node_modules/@listen-fire/google-drive')), false, 'a google-drive copy ships inside node_modules');
  const versions = readFileSync(join(out, 'VERSIONS'), 'utf8');
  assert.match(versions, /^@listen-fire\/web /m);
  assert.doesNotMatch(versions, /@listen-fire\/(slack|google-drive|system)/);
});
