// What `listen-fire install` writes is what the embedded host loads: the
// Airtable component is installed from the in-memory registry
// (fake_registry.ts) into a clean project, loaded by `loadInstalledModules`,
// and run against fake Airtable. `LF_MODULES_DIR` names an empty folder, so
// the bundled Airtable cannot stand in for the installed one.

import './no_module_process';
import assert from 'node:assert/strict';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { createEmbeddedHost, loadInstalledModules } from 'embed';
import type { ModuleLog } from 'module-kit';

import { companies, fakeChannels, ok, pushAirtable, WASM_PATH } from './fake_airtable';
import { startFakeRegistry } from './fake_registry';
import { lf } from './interactive';

const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

// The credential is named as the embedder connects it, and no base is given:
// an embedded connection is positioned by its host.
const PROGRAM = `import { \`@lf/airtable\` as airtable } from adapters
import { crm_key } from credentials

crm = connect airtable using crm_key

function tag(run: <manual-[:Invocations]->>) {
  write crm-[:Companies]-> { unique by (Name)
    Name: run.Text ?? "nobody"
    Stage: "Won"
    Tags: ["Hot"] }
}

listen to manual-[:Invocations]-> fire tag
`;

test('installed by listen-fire, loaded by the embedded host', async () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/airtable build:component`);
  const registry = await startFakeRegistry();
  const fake = await fakeChannels();
  const made: string[] = [];
  try {
    pushAirtable(registry);

    const parent = mkdtempSync(join(tmpdir(), 'lf-embedded-'));
    const noBundled = mkdtempSync(join(tmpdir(), 'lf-no-bundled-modules-'));
    made.push(parent, noBundled);
    const env = { LF_MODULES_DIR: noBundled, LF_REGISTRY_BASE: `${registry.address}/listen-fire/modules`, LF_CACHE_DIR: join(parent, 'cache') };
    await ok('init', lf(parent, ['init', 'proj'], { env }));
    const source = join(parent, 'proj');
    await ok('add', lf(source, ['add', '@lf/airtable@0.14', '--yes'], { env }));

    const clean = join(mkdtempSync(join(tmpdir(), 'lf-embedded-clean-')), 'proj');
    made.push(join(clean, '..'));
    mkdirSync(clean, { recursive: true });
    for (const name of ['lf.yaml', 'lf.lock']) cpSync(join(source, name), join(clean, name));
    // A fresh cache, as on another machine: install fetches from the registry.
    await ok('install --frozen', lf(clean, ['install', '--frozen'], { env: { ...env, LF_CACHE_DIR: join(clean, '..', 'cache') } }));

    const requested = registry.requests.length;
    const modules = await loadInstalledModules(join(clean, 'lf-modules'));
    const host = createEmbeddedHost({ modules, moduleHost: () => ({ log: SILENT, constructionArgs: { base: 'Pipeline Tracker' }, fetch }) });
    await host.connect('acme', { name: 'crm_key', module: modules[0]?.module ?? assert.fail('no module loaded'), credential: { access_token: 'fake', baseUrl: `${fake.url}/airtable` } });
    const saved = await host.save('acme', { name: 'tag', source: PROGRAM });
    assert.deepEqual(saved.saved ? [] : saved.problems, []);
    const [ran, ...more] = await host.run('acme', { program: 'tag', text: 'Acme' });
    assert.deepEqual(more, []);
    assert.equal(ran?.outcome.ok, true);
    const stored = await companies(fake);
    assert.equal(stored.length, 1);
    assert.match(stored[0] ?? '', /Acme/);
    assert.equal(registry.requests.length, requested, 'loading and running sent no request to the registry');

    const tampered = join(mkdtempSync(join(tmpdir(), 'lf-embedded-tampered-')), 'proj');
    made.push(join(tampered, '..'));
    cpSync(clean, tampered, { recursive: true });
    const wasmPath = join(tampered, 'lf-modules/@lf/airtable/module.wasm');
    const bytes = readFileSync(wasmPath);
    bytes[bytes.length - 1] = (bytes[bytes.length - 1] ?? 0) ^ 0xff;
    writeFileSync(wasmPath, bytes);
    await assert.rejects(loadInstalledModules(join(tampered, 'lf-modules')), { code: 'MODULE_CHECKSUM_MISMATCH' });
    assert.equal((await companies(fake)).length, 1);
  } finally {
    await registry.close();
    await fake.stop();
    for (const folder of made) rmSync(folder, { recursive: true, force: true });
  }
});
