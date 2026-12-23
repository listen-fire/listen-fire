// The models a product lends the installed modules that declare `models`: passed
// to each component as it loads, and not needed by a lock whose modules declare
// none, which loads as it did before.

import { createHash } from 'node:crypto';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import * as componentHost from 'module-kit/component_host';

import { loadInstalledModules, type HostModels } from '..';

jest.setTimeout(180_000);

const AIRTABLE_WASM = readFileSync(join(__dirname, '../../../modules/airtable/dist/airtable.wasm'));

const made: string[] = [];
afterEach(() => jest.restoreAllMocks());
afterAll(() => {
  for (const dir of made) rmSync(dir, { recursive: true, force: true });
});

function airtableProject(): string {
  const dir = mkdtempSync(join(tmpdir(), 'lf-embed-models-'));
  made.push(dir);
  const manifest = { name: '@lf/airtable', protocol: 2, runs: 'component', version: '0.1.0', reaches: ['api.airtable.com'] };
  const entry = {
    checksum: `sha256:${createHash('sha256').update(AIRTABLE_WASM).digest('hex')}`,
    digest: `sha256:${'a'.repeat(64)}`,
    manifest,
    range: '0.1',
    source: 'ghcr.io/listen-fire/modules/airtable',
    version: '0.1.0',
  };
  writeFileSync(join(dir, 'lf.lock'), JSON.stringify({ lockVersion: 1, modules: { '@lf/airtable': entry } }, null, 2));
  const folder = join(dir, 'lf-modules', '@lf/airtable');
  mkdirSync(folder, { recursive: true });
  writeFileSync(join(folder, 'lf-module.json'), JSON.stringify(manifest, null, 2));
  writeFileSync(join(folder, 'module.wasm'), AIRTABLE_WASM);
  return dir;
}

test('a lock of components that declare no models loads as before with no moduleHost', async () => {
  const [airtable, ...more] = await loadInstalledModules(join(airtableProject(), 'lf-modules'));
  expect(more).toEqual([]);
  expect(airtable !== undefined && 'module' in airtable && airtable.module.manifest.adapterType).toBe('airtable');
});

test("the product's models are handed to each component as it loads", async () => {
  const fromBytes = jest.spyOn(componentHost, 'loadModuleBytes');
  const models: HostModels = async () => ({ text: 'never asked', cost: [] });
  await loadInstalledModules(join(airtableProject(), 'lf-modules'), { moduleHost: { models } });
  expect(fromBytes).toHaveBeenCalledTimes(1);
  expect(fromBytes.mock.calls[0]?.[1]).toMatchObject({ declared: { package: '@lf/airtable', capabilities: [] }, moduleHost: { models } });
});
