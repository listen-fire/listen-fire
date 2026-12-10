// The one test here that publishes a real module. When Airtable's source moves to the modules repository, it publishes test-modules/pipedrive instead.
//
// The guide's path for a module from a registry, end to end: the built Airtable
// component is published by `listen-fire modules publish` to a container registry
// in memory (fake_registry.ts), `listen-fire add` pins it, `connect` and `credential add` point it at fake
// Airtable (packages/fake-channels), a clean copy of what version control holds
// is rebuilt with `install --frozen`, and the program there runs twice, the
// second time with the registry gone. `LF_MODULES_DIR` names an empty folder
// throughout, so the bundled Airtable cannot stand in for the installed one.

import './no_module_process';
import assert from 'node:assert/strict';
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { airtableListed, companies, fakeChannels, ok, PUBLISH_TOKEN, publishAirtable, WASM_PATH, within } from './fake_airtable';
import { startFakeRegistry } from './fake_registry';
import { freePort, lf, type Running } from './interactive';

// The program names the adapter by its import name, not as @lf/airtable.
const NO_MODULE_OUTPUT = /MOV_IMPORT_UNKNOWN .*Unknown adapter 'airtable'/;
const NO_MODULE_HINT = 'If airtable is a module from the registry, run listen-fire add @lf/airtable.';

const PROGRAM = `import { \`@lf/airtable\` as airtable } from adapters
import { henry_airtable } from credentials

crm = connect airtable using henry_airtable { base: "Pipeline Tracker" }

function tag(run: <manual-[:Invocations]->>) {
  write crm-[:Companies]-> { unique by (Name)
    Name: run.Text ?? "nobody"
    Stage: "Won"
    Tags: ["Hot"] }
}

listen to manual-[:Invocations]-> fire tag
`;

/** What version control holds of `from`, in a new folder: no lf-modules/. */
function cleanCopy(from: string): string {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-airtable-clean-')), 'proj');
  mkdirSync(join(dir, '.lf'), { recursive: true });
  for (const name of ['lf.yaml', 'lf.lock', '.lf/secrets.yaml', 'movements']) cpSync(join(from, name), join(dir, name), { recursive: true });
  return dir;
}

function lockedAirtable(dir: string): { checksum: string; protocolMinor: unknown } {
  const lock: unknown = JSON.parse(readFileSync(join(dir, 'lf.lock'), 'utf8'));
  if (typeof lock !== 'object' || lock === null || !('modules' in lock) || typeof lock.modules !== 'object' || lock.modules === null) throw new Error('lf.lock has no modules');
  const entry: unknown = Object.entries(lock.modules).find(([name]) => name === '@lf/airtable')?.[1];
  if (typeof entry !== 'object' || entry === null || !('checksum' in entry) || typeof entry.checksum !== 'string' || !('manifest' in entry) || typeof entry.manifest !== 'object' || entry.manifest === null) {
    throw new Error('lf.lock has no entry for @lf/airtable');
  }
  return { checksum: entry.checksum, protocolMinor: 'protocolMinor' in entry.manifest ? entry.manifest.protocolMinor : undefined };
}

async function refused(step: string, running: Running): Promise<{ code: number; out: string }> {
  try {
    return await within(step, running.done);
  } catch (e) {
    running.stop();
    throw e;
  }
}

async function line(step: string, running: Running, pattern: RegExp): Promise<string> {
  try {
    return await within(step, running.line(pattern));
  } catch (e) {
    running.stop();
    throw e;
  }
}

test('airtable from the registry: publish, add, install --frozen in a clean copy, then a run that fetches nothing', async () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/airtable build:component`);
  const registry = await startFakeRegistry({ pushPassword: PUBLISH_TOKEN });
  const fake = await fakeChannels();
  const list = await airtableListed(registry);
  let registryOpen = true;
  const made: string[] = [];
  try {
    const parent = mkdtempSync(join(tmpdir(), 'lf-airtable-registry-'));
    const noBundled = mkdtempSync(join(tmpdir(), 'lf-no-bundled-modules-'));
    made.push(parent, noBundled);
    const env = { LF_MODULES_DIR: noBundled, LF_REGISTRY_BASE: `${registry.address}/listen-fire/modules`, LF_MODULES_LIST: list.base, LF_CACHE_DIR: join(parent, 'cache') };
    await ok('init', lf(parent, ['init', 'proj'], { env }));
    const dir = join(parent, 'proj');

    const published = await publishAirtable(registry, { workDir: dir, env });
    await ok('add', lf(dir, ['add', '@lf/airtable@0.14', '--yes'], { env }));
    // Only add reads the list: install, check and run below go on with it closed.
    await list.close();
    const locked = lockedAirtable(dir);
    assert.equal(locked.protocolMinor, published.stated);
    assert.ok(published.out.includes(`checksum ${locked.checksum}\n`), published.out);

    await ok(
      'connect',
      lf(dir, ['connect', '@lf/airtable', '--yes', '--base-url', `${fake.url}/airtable`, '--oauth-authorize-url', `${fake.url}/oauth/authorize`, '--oauth-token-url', `${fake.url}/oauth/token`, '--client-id', 'lf-airtable-app', '--client-secret', 'lf-airtable-secret', '--redirect-port', '0'], { env }),
    );
    const adding = lf(dir, ['credential', 'add', '--module', '@lf/airtable', 'henry_airtable', '--credential', 'airtable', '--headless', '--redirect-port', String(await freePort())], { answers: ['', ''], env });
    const authorize = (await line('credential add: authorize URL', adding, /^\s+http:\/\/127\.0\.0\.1:\d+\/oauth\/authorize\?/)).trim();
    const location = (await fetch(authorize, { redirect: 'manual', signal: AbortSignal.timeout(60_000) })).headers.get('location');
    assert.ok(location !== null);
    await line('credential add: paste prompt', adding, /paste the URL your browser was sent back to/);
    adding.answer(location);
    await ok('credential add', adding);
    assert.ok(!existsSync(join(dir, 'externals/airtable')), 'connect writes no externals/airtable for an installed module');
    mkdirSync(join(dir, 'movements'), { recursive: true });
    writeFileSync(join(dir, 'movements/tag.mvt'), PROGRAM);

    // A fresh cache, as on another machine: install fetches from the registry.
    const clean = cleanCopy(dir);
    made.push(join(clean, '..'));
    const elsewhere = { ...env, LF_CACHE_DIR: join(clean, '..', 'cache') };
    const fetched = registry.requests.length;
    await ok('install --frozen', lf(clean, ['install', '--frozen'], { env: elsewhere }));
    assert.ok(registry.requests.slice(fetched).some((r) => r.path.startsWith('/hop/')), 'install fetched the file');
    assert.equal(readFileSync(join(clean, 'lf.lock'), 'utf8'), readFileSync(join(dir, 'lf.lock'), 'utf8'));
    assert.deepEqual((await companies(fake)), [], 'nothing in fake Airtable before any run');

    // Nothing bundled can supply Airtable here: with the lock file and
    // lf-modules/ gone, the same project cannot find @lf/airtable at all. So the
    // only Airtable in this environment is the one in lf-modules/.
    const bare = cleanCopy(clean);
    made.push(join(bare, '..'));
    rmSync(join(bare, 'lf.lock'), { force: true });
    assert.ok(!existsSync(join(bare, 'lf-modules')));
    const noModule = await refused('run with no installed module', lf(bare, ['run', 'tag', '--text', 'Initech'], { env: elsewhere }));
    assert.notEqual(noModule.code, 0, noModule.out);
    assert.match(noModule.out, NO_MODULE_OUTPUT);
    assert.match(noModule.out, new RegExp(`^ *${NO_MODULE_HINT.replaceAll('.', '\\.')}$`, 'm'));
    assert.equal((await companies(fake)).length, 0, 'the refused run wrote no record');

    const before = registry.requests.length;
    await ok('check', lf(clean, ['check'], { env: elsewhere }));
    await ok('run Acme', lf(clean, ['run', 'tag', '--text', 'Acme'], { env: elsewhere }));
    const first = await companies(fake);
    assert.equal(first.length, 1);
    assert.match(first[0] ?? '', /Acme/);
    assert.equal(registry.requests.length, before, 'check and run send no request to the registry');

    // The run reads the installed file: with one byte of it changed, the run is
    // refused by its checksum, so the file in lf-modules/ is what runs.
    const tampered = join(mkdtempSync(join(tmpdir(), 'lf-airtable-tampered-')), 'proj');
    made.push(join(tampered, '..'));
    cpSync(clean, tampered, { recursive: true });
    const wasmPath = join(tampered, 'lf-modules/@lf/airtable/module.wasm');
    const bytes = readFileSync(wasmPath);
    bytes[bytes.length - 1] = (bytes[bytes.length - 1] ?? 0) ^ 0xff;
    writeFileSync(wasmPath, bytes);
    const changed = await refused('run with one byte changed', lf(tampered, ['run', 'tag', '--text', 'Initech'], { env: elsewhere }));
    assert.notEqual(changed.code, 0, changed.out);
    assert.match(changed.out, /MODULE_CHECKSUM_MISMATCH/);
    assert.equal((await companies(fake)).length, 1, 'the refused run wrote no record');

    registryOpen = false;
    await registry.close();
    await ok('run Globex, registry closed', lf(clean, ['run', 'tag', '--text', 'Globex'], { env: elsewhere }));
    const stored = await companies(fake);
    assert.equal(stored.length, 2);
    assert.equal(stored.filter((r) => /Acme/.test(r)).length, 1);
    assert.equal(stored.filter((r) => /Globex/.test(r)).length, 1);
  } finally {
    if (registryOpen) await registry.close();
    await list.close();
    await fake.stop();
    for (const folder of made) rmSync(folder, { recursive: true, force: true });
  }
});
