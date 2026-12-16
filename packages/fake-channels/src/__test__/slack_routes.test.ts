// Two things Slack's routes make: the address an upload is sent to comes from
// the Host the request came in on, as every other link the fake gives does, so
// a fake on any port or name hands out a URL that reaches it; and a message's
// ts can be counted from a fixed second, so two runs of one program agree.

import assert from 'node:assert/strict';
import fs from 'node:fs';
import { request } from 'node:http';
import os from 'node:os';
import path from 'node:path';
import test from 'node:test';

import express from 'express';

import { slackRoutes } from '../routes/slack';
import { EntityStore } from '../store';

/** A store of its own: the default file is shared by every store and every run, so a ts counted from one second would carry on from an earlier run's. */
function ownStore(): { store: EntityStore; remove: () => void } {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'slack-routes-test-'));
  return { store: new EntityStore(path.join(folder, 'fake-channels.db')), remove: () => fs.rmSync(folder, { recursive: true, force: true }) };
}

/** Posts `method` to a fake mounted at /slack, naming `host` as the Host header, and answers the JSON. */
async function post(port: number, options: { method: string; host: string }): Promise<unknown> {
  return new Promise((done, failed) => {
    const req = request({ host: '127.0.0.1', port, path: `/slack/${options.method}`, method: 'POST', headers: { host: options.host, 'content-length': 0 } }, (res) => {
      const chunks: Buffer[] = [];
      res.on('data', (chunk: Buffer) => chunks.push(chunk));
      res.on('end', () => done(JSON.parse(Buffer.concat(chunks).toString())));
    });
    req.on('error', failed);
    req.end();
  });
}

test('the upload address Slack hands out names the Host the request came in on', async () => {
  const { store, remove } = ownStore();
  const app = express();
  app.use(express.json());
  app.use(express.urlencoded({ extended: true }));
  app.use('/slack', slackRoutes(store));
  const server = app.listen(0, '127.0.0.1');
  await new Promise<void>((listening) => server.once('listening', () => listening()));
  try {
    const address = server.address();
    if (address === null || typeof address === 'string') throw new Error('the fake did not listen on a port');
    const answer = await post(address.port, { method: 'files.getUploadURLExternal', host: 'fake.example:4321' });
    assert.ok(typeof answer === 'object' && answer !== null && 'upload_url' in answer && 'file_id' in answer);
    assert.equal(answer.upload_url, `http://fake.example:4321/slack/upload/${String(answer.file_id)}`);
  } finally {
    server.close();
    server.closeAllConnections();
    remove();
  }
});

test('a message gets the next second after FAKE_SLACK_TS_BASE as its ts, when it is set', async () => {
  const { store, remove } = ownStore();
  const app = express();
  app.use(express.json());
  app.use(express.urlencoded({ extended: true }));
  app.use('/slack', slackRoutes(store));
  const server = app.listen(0, '127.0.0.1');
  await new Promise<void>((listening) => server.once('listening', () => listening()));
  process.env.FAKE_SLACK_TS_BASE = '1760000000';
  try {
    const address = server.address();
    if (address === null || typeof address === 'string') throw new Error('the fake did not listen on a port');
    const first = await post(address.port, { method: 'chat.postMessage', host: 'fake.example' });
    const second = await post(address.port, { method: 'chat.postMessage', host: 'fake.example' });
    assert.deepEqual([first, second].map((answer) => (typeof answer === 'object' && answer !== null && 'ts' in answer ? answer.ts : undefined)), ['1760000001.000100', '1760000002.000100']);
  } finally {
    delete process.env.FAKE_SLACK_TS_BASE;
    server.close();
    server.closeAllConnections();
    remove();
  }
});
