// What `listen-fire install` writes is what the embedded host loads: the
// Airtable component is published to the in-memory registry (fake_registry.ts)
// by `listen-fire modules publish`, installed from it into a clean project, loaded by `loadInstalledModules`,
// and run against fake Airtable. `LF_MODULES_DIR` names an empty folder for
// the listen-fire commands, so they find no bundled Airtable. The embedded host
// never reads it: it loads only what the project's lf-modules/ holds.

import './no_module_process';
import assert from 'node:assert/strict';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { createEmbeddedHost, loadInstalledModules, type PackagedModule } from 'embed';
import type { ModuleLog } from 'module-kit';

import { airtableListed, airtableSpec, companies, fakeChannels, PUBLISH_TOKEN, publishAirtable, WASM_PATH, type Fake } from './fake_airtable';
import { ok } from './step_helpers';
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

/** Runs the program once over `modules`, as an embedder that loaded them would: what it writes lands in fake Airtable. */
async function tag(fake: Fake, modules: PackagedModule[], text: string): Promise<void> {
  const host = createEmbeddedHost({ modules, moduleHost: () => ({ log: SILENT, constructionArgs: { base: 'Pipeline Tracker' }, fetch }) });
  await host.connect('acme', { name: 'crm_key', module: modules[0]?.module ?? assert.fail('no module loaded'), credential: { access_token: 'fake', baseUrl: `${fake.url}/airtable` } });
  const saved = await host.save('acme', { name: 'tag', source: PROGRAM });
  assert.deepEqual(saved.saved ? [] : saved.problems, []);
  const [ran, ...more] = await host.run('acme', { program: 'tag', text });
  assert.deepEqual(more, []);
  assert.equal(ran?.outcome.ok, true);
}

test('installed by listen-fire, loaded by the embedded host', async () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/airtable build:component`);
  const registry = await startFakeRegistry({ pushPassword: PUBLISH_TOKEN });
  const list = await airtableListed(registry);
  let fake: Fake | undefined;
  const made: string[] = [];
  try {
    fake = await fakeChannels();

    const parent = mkdtempSync(join(tmpdir(), 'lf-embedded-'));
    const noBundled = mkdtempSync(join(tmpdir(), 'lf-no-bundled-modules-'));
    made.push(parent, noBundled);
    const env = { LF_MODULES_DIR: noBundled, LF_MODULES_LIST: list.base, LF_CACHE_DIR: join(parent, 'cache') };
    await ok('init', lf(parent, ['init', 'proj'], { env }));
    const source = join(parent, 'proj');
    await publishAirtable(registry, { workDir: source, env });
    await ok('add', lf(source, ['add', airtableSpec(), '--yes'], { env }));

    const clean = join(mkdtempSync(join(tmpdir(), 'lf-embedded-clean-')), 'proj');
    made.push(join(clean, '..'));
    mkdirSync(clean, { recursive: true });
    for (const name of ['lf.yaml', 'lf.lock']) cpSync(join(source, name), join(clean, name));
    // A fresh cache, as on another machine: install fetches from the registry.
    const filesBefore = registry.requests.filter((r) => r.path.includes('/blobs/')).length;
    await ok('install --frozen', lf(clean, ['install', '--frozen'], { env: { ...env, LF_CACHE_DIR: join(clean, '..', 'cache') } }));
    assert.ok(registry.requests.filter((r) => r.path.includes('/blobs/')).length > filesBefore, 'the clean install fetched the file from the registry');

    const requested = registry.requests.length;
    // The fake is plain http on loopback, a customer's address only an embedding program that sets lendAnyAddress lends.
    await tag(fake, await loadInstalledModules(join(clean, 'lf-modules'), { lendAnyAddress: true }), 'Acme');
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
    const running = fake;
    // As an embedder would: run whatever the load gives. A load that let the changed file through would write a second company.
    await assert.rejects(
      loadInstalledModules(join(tampered, 'lf-modules'), { lendAnyAddress: true }).then((loaded) => tag(running, loaded, 'Tampered')),
      { code: 'MODULE_CHECKSUM_MISMATCH' },
    );
    assert.equal((await companies(fake)).length, 1, 'nothing more was written');
  } finally {
    await registry.close();
    await list.close();
    await fake?.stop();
    for (const folder of made) rmSync(folder, { recursive: true, force: true });
  }
});
