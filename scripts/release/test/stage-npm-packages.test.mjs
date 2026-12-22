// Run from anywhere: node --test scripts/release/test/stage-npm-packages.test.mjs
// Proves which packages a push to main would stage: the packages under packages/ and the module folders this repository releases, and no adapter. Drives `--list` over a stand in npm that has nothing, so no network is used.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const root = execFileSync('git', ['rev-parse', '--show-toplevel'], { cwd: here, encoding: 'utf8' }).trim();
const scratch = mkdtempSync(join(tmpdir(), 'lf-stage-test-'));
const emptyRegistry = join(scratch, 'registry.json');
writeFileSync(emptyRegistry, '{}');

const staged = () =>
  execFileSync('node', ['scripts/release/stage-npm-packages.mjs', '--list'], {
    cwd: root,
    encoding: 'utf8',
    env: { ...process.env, LF_NPM: `node ${join(here, 'fake-npm.mjs')}`, FAKE_REGISTRY: emptyRegistry },
  })
    .split('\n')
    .filter((line) => line !== '');

const trackedPackages = () =>
  execFileSync('git', ['ls-files', '*/package.json'], { cwd: root, encoding: 'utf8' })
    .split('\n')
    .filter((file) => file !== '')
    .map((file) => ({ dir: file.slice(0, -'/package.json'.length), manifest: JSON.parse(readFileSync(join(root, file), 'utf8')) }));

test('the stage lists web and every public package under packages/, and no adapter', () => {
  const listed = staged();
  assert.ok(listed.includes('@listen-fire/web'), 'web stays in this repository');
  const core = trackedPackages().filter(({ dir, manifest }) => dir.startsWith('packages/') && !manifest.private && manifest.name !== undefined);
  assert.ok(core.length > 0);
  for (const { manifest } of core) assert.ok(listed.includes(manifest.name), `${manifest.name} is staged from here`);
  for (const adapter of ['@listen-fire/affinity', '@listen-fire/slack', '@listen-fire/google-drive', '@listen-fire/pdf']) {
    assert.ok(!listed.includes(adapter), `${adapter} is staged from its own repository`);
  }
});

test('no module folder is staged unless the shared list of released modules names it', async () => {
  const { releasedModules } = await import(pathToFileURL(join(root, 'scripts/release/released-modules.mjs')).href);
  const { publicPackages } = await import(pathToFileURL(join(root, 'scripts/release/npm-packages.mjs')).href);
  const stagedModules = publicPackages.filter(({ dir }) => dir.startsWith('modules/')).map(({ dir }) => dir.split('/')[1]);
  assert.deepEqual([...new Set(stagedModules)].sort(), [...releasedModules].sort());
});

test('the release bundle and the npm stage read the one list of released modules', () => {
  for (const script of ['scripts/dist/build-modules-bundle.mjs', 'scripts/release/npm-packages.mjs']) {
    const text = readFileSync(join(root, script), 'utf8');
    assert.match(text, /import \{[^}]*\breleasedModules\b[^}]*\} from '[^']*released-modules\.mjs'/, `${script} imports releasedModules`);
  }
  assert.doesNotMatch(readFileSync(join(root, 'scripts/dist/build-modules-bundle.mjs'), 'utf8'), /modules\s*=\s*\['/, 'the bundle keeps no list of its own');
});
