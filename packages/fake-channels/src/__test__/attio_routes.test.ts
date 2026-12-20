// Attio's records query reads by the page: `limit` and `offset`. The module
// counts the records that fit a write's unique by past one page this way, so
// the fake answers the page asked for, not always the first.

import assert from 'node:assert/strict';
import fs from 'node:fs';
import { request } from 'node:http';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';

import express from 'express';

import { attioRoutes } from '../routes/attio';
import { EntityStore } from '../store';

/** Posts a JSON body to a fake mounted at /attio and answers the JSON. */
async function post(port: number, url: string, body: unknown): Promise<unknown> {
  const sent = JSON.stringify(body);
  return new Promise((done, failed) => {
    const req = request({ host: '127.0.0.1', port, path: `/attio${url}`, method: 'POST', headers: { 'content-type': 'application/json', 'content-length': Buffer.byteLength(sent) } }, (res) => {
      const chunks: Buffer[] = [];
      res.on('data', (chunk: Buffer) => chunks.push(chunk));
      res.on('end', () => done(JSON.parse(Buffer.concat(chunks).toString())));
    });
    req.on('error', failed);
    req.end(sent);
  });
}

test('the records query answers the page its offset names', async () => {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'attio-routes-test-'));
  const store = new EntityStore(path.join(folder, 'fake-channels.db'));
  for (let n = 0; n < 5; n += 1) store.create('attio', 'record:deals', { id: { record_id: `rec-${n}` }, values: {} });
  const app = express();
  app.use(express.json());
  app.use('/attio', attioRoutes(store));
  const server = app.listen(0, '127.0.0.1');
  await new Promise<void>((listening) => server.once('listening', () => listening()));
  try {
    const address = server.address();
    assert.ok(address !== null && typeof address === 'object');
    const page = (await post(address.port, '/v2/objects/deals/records/query', { limit: 2, offset: 2 })) as { data: { id: { record_id: string } }[] };
    assert.deepEqual(
      page.data.map((record) => record.id.record_id),
      ['rec-2', 'rec-3'],
    );
  } finally {
    server.close();
    fs.rmSync(folder, { recursive: true, force: true });
  }
});
