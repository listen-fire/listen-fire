import assert from 'node:assert/strict';
import test from 'node:test';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import express from 'express';
import type { AddressInfo } from 'node:net';
import { EntityStore } from '../../store';
import { dropboxRoutes } from '../dropbox';

/** Route-level tests for the fake Dropbox: a folder listing is paged and resumed as Dropbox does. */

async function bootApp(): Promise<{ baseUrl: string; close: () => Promise<void> }> {
  const dbPath = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'dropbox-test-')), 'fake-channels.db');
  const store = new EntityStore(dbPath);
  const app = express();
  app.use(express.json());
  app.use('/dropbox', dropboxRoutes(store));
  const server = await new Promise<import('http').Server>((resolve) => {
    const s = app.listen(0, () => resolve(s));
  });
  const { port } = server.address() as AddressInfo;
  return {
    baseUrl: `http://localhost:${port}`,
    close: () => new Promise<void>((resolve, reject) => server.close((err) => (err ? reject(err) : resolve()))),
  };
}

const post = (baseUrl: string, endpoint: string, body: Record<string, unknown>) =>
  fetch(`${baseUrl}/dropbox/2/${endpoint}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) });

test('dropbox: a listing with a limit is paged, and list_folder/continue resumes it to the end', async () => {
  const { baseUrl, close } = await bootApp();
  try {
    for (let n = 0; n < 5; n++) await post(baseUrl, 'files/create_folder_v2', { path: `/Deals/f${n}` });
    const first = await (await post(baseUrl, 'files/list_folder', { path: '/Deals', limit: 2 })).json();
    assert.equal(first.entries.length, 2);
    assert.equal(first.has_more, true);
    const second = await (await post(baseUrl, 'files/list_folder/continue', { cursor: first.cursor })).json();
    assert.equal(second.entries.length, 2);
    assert.equal(second.has_more, true);
    const third = await (await post(baseUrl, 'files/list_folder/continue', { cursor: second.cursor })).json();
    assert.equal(third.entries.length, 1);
    assert.equal(third.has_more, false);
    const seen = [...first.entries, ...second.entries, ...third.entries].map((e: { name: string }) => e.name).sort();
    assert.deepEqual(seen, ['f0', 'f1', 'f2', 'f3', 'f4']);
  } finally {
    await close();
  }
});

test('dropbox: a listing with no limit answers every entry at once, and a cursor it did not give is a reset', async () => {
  const { baseUrl, close } = await bootApp();
  try {
    for (let n = 0; n < 3; n++) await post(baseUrl, 'files/create_folder_v2', { path: `/Deals/f${n}` });
    const all = await (await post(baseUrl, 'files/list_folder', { path: '/Deals' })).json();
    assert.equal(all.entries.length, 3);
    assert.equal(all.has_more, false);
    const reset = await post(baseUrl, 'files/list_folder/continue', { cursor: 'garbage' });
    assert.equal(reset.status, 409);
  } finally {
    await close();
  }
});
