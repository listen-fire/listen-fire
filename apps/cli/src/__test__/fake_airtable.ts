// What the Airtable end to end tests share: fake Airtable (packages/fake-channels)
// and the built Airtable component, published to the in-memory registry by `listen-fire modules publish`.

import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { createInterface } from 'node:readline';

import { startFakeModulesList, type FakeModulesList } from './fake_modules_list';
import type { FakeRegistry } from './fake_registry';
import { PUBLISH_TOKEN, publishModule, type Published } from './installed_project';

const AIRTABLE_FOLDER = resolve(__dirname, '../../../../modules/airtable');
export const WASM_PATH = join(AIRTABLE_FOLDER, 'dist/airtable.wasm');

/** The `major.minor` Airtable's package.json states, read so a test's `add @lf/airtable@...` cannot go stale when the module's version moves. */
export function airtableSpec(): string {
  const pkg: unknown = JSON.parse(readFileSync(join(AIRTABLE_FOLDER, 'package.json'), 'utf8'));
  const version = typeof pkg === 'object' && pkg !== null && 'version' in pkg && typeof pkg.version === 'string' ? pkg.version : undefined;
  const match = version === undefined ? null : /^(\d+\.\d+)\./.exec(version);
  if (match === null) throw new Error("Airtable's package.json states no version");
  return `@lf/airtable@${match[1]}`;
}

/** A modules list whose entry for @lf/airtable names the fake registry and the hosts Airtable's package.json lists,
 *  and lists each version `publishAirtable` publishes there with the checksum of the release. */
export async function airtableListed(registry: FakeRegistry): Promise<FakeModulesList> {
  const pkg: unknown = JSON.parse(readFileSync(join(AIRTABLE_FOLDER, 'package.json'), 'utf8'));
  const reaches = typeof pkg === 'object' && pkg !== null && 'lf' in pkg && typeof pkg.lf === 'object' && pkg.lf !== null && 'reaches' in pkg.lf ? pkg.lf.reaches : undefined;
  if (!Array.isArray(reaches) || !reaches.every((host) => typeof host === 'string')) throw new Error("Airtable's package.json lists no lf.reaches");
  const list = await startFakeModulesList();
  list.follow('@lf/airtable', registry, reaches);
  return list;
}

export { PUBLISH_TOKEN, type Published };

/** Publishes a copy of Airtable's folder holding only what the command reads, then reports what the module states of itself. */
export function publishAirtable(registry: FakeRegistry, options: { workDir: string; env: Record<string, string> }): Promise<Published> {
  return publishModule(registry, { folder: AIRTABLE_FOLDER, name: '@lf/airtable', ...options });
}

export interface Fake {
  url: string;
  json(path: string): Promise<unknown>;
  stop(): Promise<void>;
}

export async function fakeChannels(): Promise<Fake> {
  const cwd = mkdtempSync(join(tmpdir(), 'lf-airtable-fake-'));
  const child: ChildProcess = spawn(process.execPath, [require.resolve('@listen-fire/fake-channels/bin/fake-channels.cjs')], {
    cwd,
    env: { ...process.env, FAKE_CHANNELS_PORT: '0' },
    stdio: ['ignore', 'pipe', 'inherit'],
  });
  const exited = new Promise<void>((done) => child.once('exit', () => done()));
  const url = await new Promise<string>((found, failed) => {
    createInterface({ input: child.stdout! }).on('line', (line) => {
      const port = /running on http:\/\/127\.0\.0\.1:(\d+)/.exec(line)?.[1];
      if (port !== undefined) found(`http://127.0.0.1:${port}`);
    });
    void exited.then(() => failed(new Error('fake-channels exited before listening')));
  });
  return { url, json: async (path) => (await fetch(`${url}${path}`)).json(), stop: async () => (child.kill('SIGTERM'), await exited, rmSync(cwd, { recursive: true, force: true })) };
}

export async function companies(fake: Fake): Promise<string[]> {
  const body = await fake.json('/airtable/v0/appTEST001/tblCOMPANIES');
  assert.ok(typeof body === 'object' && body !== null && 'records' in body && Array.isArray(body.records), `fake Airtable listed no records array: ${JSON.stringify(body)}`);
  return body.records.map((record) => JSON.stringify(record));
}
