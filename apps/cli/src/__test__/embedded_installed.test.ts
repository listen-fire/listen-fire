// What `listen-fire install` writes is what the embedded host loads: the
// Airtable component is published to the in-memory registry (fake_registry.ts)
// by `listen-fire modules publish`, installed from it into a clean project, loaded by `loadInstalledModules`,
// and run against fake Airtable. `LF_MODULES_DIR` names an empty folder for
// the listen-fire commands, so they find no bundled Airtable. The embedded host
// never reads it: it loads only what the project's lf-modules/ holds.

import './no_module_process';
import assert from 'node:assert/strict';
import { cpSync, existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { createEmbeddedHost, loadInstalledModules, loadVerifiedModules, lockEntryText, verifyLockEntry, type PackagedModule, type PackagedPlugin, type PackagedRole } from 'embed';
import type { ModuleLog } from 'module-kit';

import { airtableSpec, companies, fakeChannels, WASM_PATH, type Fake } from './fake_airtable';
import { installedProject, lockTextOf, type InstalledProject } from './installed_project';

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

function adapterIn(modules: Array<PackagedModule | PackagedPlugin | PackagedRole>): PackagedModule['module'] {
  const [first] = modules;
  return first !== undefined && 'module' in first ? first.module : assert.fail('no adapter module loaded');
}

/** Runs the program once over `modules`, as an embedder that loaded them would: what it writes lands in fake Airtable. */
async function tag(fake: Fake, modules: Array<PackagedModule | PackagedPlugin | PackagedRole>, text: string): Promise<void> {
  const host = createEmbeddedHost({ modules, moduleHost: () => ({ log: SILENT, constructionArgs: { base: 'Pipeline Tracker' }, fetch }) });
  await host.connect('acme', { name: 'crm_key', module: adapterIn(modules), credential: { access_token: 'fake', baseUrl: `${fake.url}/airtable` } });
  const saved = await host.save('acme', { name: 'tag', source: PROGRAM });
  assert.deepEqual(saved.saved ? [] : saved.problems, []);
  const [ran, ...more] = await host.run('acme', { program: 'tag', text });
  assert.deepEqual(more, []);
  assert.equal(ran?.outcome.ok, true);
}

const AIRTABLE_FOLDER = resolve(__dirname, '../../../../modules/airtable');

/** `modules/airtable`'s package.json lists the hosts it may reach; the project is published and installed from the built folder. */
async function airtableProject(): Promise<InstalledProject> {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/airtable build:component`);
  const pkg: unknown = JSON.parse(readFileSync(join(AIRTABLE_FOLDER, 'package.json'), 'utf8'));
  const reaches = typeof pkg === 'object' && pkg !== null && 'lf' in pkg && typeof pkg.lf === 'object' && pkg.lf !== null && 'reaches' in pkg.lf ? pkg.lf.reaches : undefined;
  if (!Array.isArray(reaches) || !reaches.every((host) => typeof host === 'string')) throw new Error("Airtable's package.json lists no lf.reaches");
  return installedProject({ modules: [{ folder: AIRTABLE_FOLDER, spec: airtableSpec(), hosts: reaches }], env: {} });
}

test('installed by listen-fire, loaded by the embedded host', async () => {
  const project = await airtableProject();
  let fake: Fake | undefined;
  const made: string[] = [];
  try {
    fake = await fakeChannels();
    const clean = project.dir;
    const requested = project.registry.requests.length;
    // The fake is plain http on loopback, a customer's address only an embedding program that sets lendAnyAddress lends.
    await tag(fake, await loadInstalledModules(project.lfModules, { lendAnyAddress: true }), 'Acme');
    const stored = await companies(fake);
    assert.equal(stored.length, 1);
    assert.match(stored[0] ?? '', /Acme/);
    assert.equal(project.registry.requests.length, requested, 'loading and running sent no request to the registry');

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
    await project.close();
    await fake?.stop();
    for (const folder of made) rmSync(folder, { recursive: true, force: true });
  }
});

test('a lock entry and its file, kept elsewhere, load as the folder does', async () => {
  const project = await airtableProject();
  let fake: Fake | undefined;
  try {
    fake = await fakeChannels();
    // What a host keeps in its own storage: the entry as text, and the module's file.
    const entry = lockEntryText(lockTextOf(project), '@lf/airtable');
    assert.deepEqual(JSON.parse(entry), JSON.parse(readFileSync(join(project.dir, 'lf.lock'), 'utf8')).modules['@lf/airtable']);
    const bytes = new Uint8Array(readFileSync(join(project.lfModules, '@lf/airtable/module.wasm')));
    const verdict = verifyLockEntry({ name: '@lf/airtable', entry, bytes });
    if (!('ready' in verdict)) return assert.fail(`not ready: ${verdict.refused.message}`);
    await tag(fake, await loadVerifiedModules([verdict.ready], { lendAnyAddress: true }), 'Acme');
    const stored = await companies(fake);
    assert.equal(stored.length, 1);
    assert.match(stored[0] ?? '', /Acme/);

    const tampered = Uint8Array.from(bytes);
    tampered[tampered.length - 1] = (tampered[tampered.length - 1] ?? 0) ^ 0xff;
    const refused = verifyLockEntry({ name: '@lf/airtable', entry, bytes: tampered });
    assert.ok('refused' in refused && refused.refused.code === 'MODULE_CHECKSUM_MISMATCH', 'the changed file was refused');
    assert.throws(() => lockEntryText(lockTextOf(project), '@lf/missing'), { code: 'MODULE_NOT_INSTALLED' });
  } finally {
    await project.close();
    await fake?.stop();
  }
});
