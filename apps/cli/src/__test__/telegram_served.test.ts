// `@lf/telegram` built as a WebAssembly component that declares files, through the built listen-fire. A Telegram
// stand-in on loopback holds three files for a bot with a made-up token: one whole, one it stops sending midway, and
// one shorter than the size it states. A program reads the file each delivered message carries. The first run returns the
// file's text. For the other two the tool names what failed to store. Telegram's file link holds the bot token, so what the run records and what
// the tool prints are searched for it: it is in no text.

import './no_module_process';

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { until } from './attio_fixture';
import { lf as lfSync, served } from './example';
import { lf, ok } from './interactive';

const TOKEN = '7000001:AAFAKE-token-for-the-test';
const SECRET = 'tok';
const TEXT = 'Hello from a Telegram file';

const READ = `import { telegram } from adapters
import { tg } from credentials

bot = connect telegram using tg

function read(m: <bot-[:Messages]->>) {
  source = only(m-[:Attachments]->)
  if (source == null) { fail("no attachment") }
  return "Read \${File.read(source.File)}"
}

listen to bot-[:Messages]-> fire read
`;

interface Held {
  path: string;
  /** What getFile states. */
  stated: number;
  /** What the stand-in sends: the file's text, cut off or short of the stated size. */
  body: Buffer;
  /** Stop sending after this many bytes, with the connection dropped. */
  cutAt?: number;
  /** Answer the file's fetch with this status and a description that quotes the file's URL, as a vendor's error text may. */
  refusedWith?: number;
}

interface Stand {
  url: string;
  asked: string[];
  stop(): Promise<void>;
}

function isObject(value: unknown): value is object {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

async function telegramStandIn(held: Record<string, Held>): Promise<Stand> {
  const state: Stand = { url: '', asked: [], stop: async () => undefined };
  const handle = async (request: IncomingMessage, response: ServerResponse) => {
    state.asked.push(`${request.method} ${request.url}`);
    if (request.method === 'POST' && request.url === `/bot${TOKEN}/getFile`) {
      let text = '';
      for await (const chunk of request) text += String(chunk);
      const wanted: unknown = JSON.parse(text);
      const file = held[String(isObject(wanted) ? Reflect.get(wanted, 'file_id') : '')];
      if (file === undefined) {
        response.writeHead(400, { 'content-type': 'application/json' }).end(JSON.stringify({ ok: false, error_code: 400, description: 'Bad Request: wrong file_id' }));
        return;
      }
      response.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ ok: true, result: { file_id: 'x', file_unique_id: 'x-u', file_size: file.stated, file_path: file.path } }));
      return;
    }
    const prefix = `/file/bot${TOKEN}/`;
    const file = request.url?.startsWith(prefix) === true ? Object.values(held).find((candidate) => candidate.path === request.url?.slice(prefix.length)) : undefined;
    if (request.method === 'GET' && file?.refusedWith !== undefined) {
      response.writeHead(file.refusedWith, { 'content-type': 'application/json' }).end(JSON.stringify({ ok: false, error_code: file.refusedWith, description: `cannot serve http://127.0.0.1${request.url}` }));
      return;
    }
    if (request.method === 'GET' && file !== undefined) {
      response.writeHead(200, { 'content-type': 'text/plain', 'content-length': String(file.cutAt === undefined ? file.body.length : file.stated) });
      if (file.cutAt === undefined) {
        response.end(file.body);
        return;
      }
      response.write(file.body.subarray(0, file.cutAt));
      setTimeout(() => response.destroy(), 50);
      return;
    }
    response.writeHead(404).end();
  };
  const server: Server = createServer((request, response) => void handle(request, response));
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object');
  state.url = `http://127.0.0.1:${address.port}`;
  state.stop = () => new Promise<void>((closed) => (server.closeAllConnections(), server.close(() => closed())));
  return state;
}

/** A project with Telegram connected as a component, its bot token the made-up one and its base URL the stand-in's. */
async function connected(base: string): Promise<string> {
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-telegram-served-')), 'tg-project');
  assert.equal(lfSync(join(dir, '..'), 'init', 'tg-project').code, 0);
  await ok(lf(dir, ['connect', '@lf/telegram', '--yes', '--webhook-secret', SECRET]));
  assert.match(readFileSync(join(dir, 'externals/telegram/lf-external.yaml'), 'utf8'), /^component:/m, 'Telegram is installed as a component');
  await ok(lf(dir, ['credential', 'add', '--module', 'telegram', 'tg', '--credential', 'telegram'], { answers: [TOKEN, base] }));
  // The door finds the install by the secret the credential holds.
  const secrets = join(dir, '.lf/secrets.yaml');
  writeFileSync(secrets, readFileSync(secrets, 'utf8').replace(/^tg:\n/m, `tg:\n  webhook_secret: ${SECRET}\n`));
  writeFileSync(join(dir, 'movements/read.mvt'), READ);
  return dir;
}

const withFile = (id: number, fileId: string, name: string) => ({
  update_id: id,
  message: { message_id: id, date: 1_760_000_000 + id, chat: { id: 42, type: 'private' }, from: { id: 42, is_bot: false, first_name: 'Ada' }, caption: 'a file', document: { file_id: fileId, file_unique_id: `${fileId}-u`, file_name: name, mime_type: 'text/plain' } },
});

async function deliver(url: string, body: unknown): Promise<{ status: number; text: string }> {
  const answer = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json', 'x-telegram-bot-api-secret-token': SECRET }, body: JSON.stringify(body) });
  return { status: answer.status, text: await answer.text() };
}

test('Telegram as a component: a file is read through the host, and a cut or a short download is named by the tool, and no token is in any text', { timeout: 10 * 60_000 }, async () => {
  const whole = Buffer.from(TEXT);
  const stand = await telegramStandIn({
    'doc-whole': { path: 'documents/whole.txt', stated: whole.length, body: whole },
    'doc-cut': { path: 'documents/cut.txt', stated: 4_000, body: Buffer.alloc(4_000, 97), cutAt: 1_000 },
    'doc-short': { path: 'documents/short.txt', stated: 4_000, body: Buffer.alloc(100, 98) },
  });
  try {
    // The component is built from the module's sources, as `pnpm build:component` does.
    execFileSync(process.execPath, [join(__dirname, '../../../../packages/module-kit/component/build.mjs')], { cwd: join(__dirname, '../../../../modules/telegram'), stdio: 'inherit' });
    const dir = await connected(stand.url);
    const checked = lfSync(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    const serving = await served(dir);
    try {
      const url = (await serving.waitFor(/^telegram tg: /)).replace(/^telegram tg: /, '');
      const finished = () => serving.lines.filter((line) => /^run \S+ read:read (completed|failed)/.test(line));
      let id = 0;
      for (const fileId of ['doc-whole', 'doc-cut', 'doc-short']) {
        id += 1;
        const delivered = await deliver(url, withFile(id, fileId, `${fileId}.txt`));
        assert.equal(delivered.status, 202, delivered.text);
        await until(() => finished().length === id, serving.lines);
      }

      const listed: unknown = JSON.parse(lfSync(dir, 'runs', '--json').out);
      const runs = isObject(listed) ? Reflect.get(listed, 'runs') : undefined;
      assert.ok(Array.isArray(runs) && runs.length === 3, JSON.stringify(listed));
      const shown = runs.map((run: unknown) => lfSync(dir, 'runs', 'show', String(isObject(run) ? Reflect.get(run, 'runId') : ''), '--json').out);
      const complete = shown.find((out) => out.includes(TEXT));
      assert.ok(complete !== undefined && complete.includes(`Read ${TEXT}`) && /"status":"completed"/.test(complete), shown.join('\n'));
      // The host says by name what failed to store, on the tool's own output.
      const said = serving.lines.join('\n');
      assert.match(said, /the file \\?"doc-cut\.txt\\?" was declared to be 4000 bytes, but 1000 arrived/, said);
      assert.match(said, /the file \\?"doc-short\.txt\\?" was declared to be 4000 bytes, but 100 arrived/, said);

      // The module reached the stand-in through the token's own path, and the token is in no text the run or the tool made.
      assert.ok(stand.asked.some((line) => line.includes(`/bot${TOKEN}/getFile`)), stand.asked.join('\n'));
      for (const text of [...shown, ...serving.lines, lfSync(dir, 'runs').out]) {
        assert.ok(!text.includes(TOKEN), `the bot token is in a text:\n${text}`);
        assert.ok(!text.includes(encodeURIComponent(TOKEN)), `the encoded bot token is in a text:\n${text}`);
        assert.ok(!text.includes(`bot${TOKEN.split(':')[0]}`), `the token's bot path is in a text:\n${text}`);
      }
    } finally {
      await serving.stop();
    }
  } finally {
    await stand.stop();
  }
});

test('Telegram as a component: a file fetch answered 404 or 500 fails the run naming the file, and no token is in any text', { timeout: 10 * 60_000 }, async () => {
  const stand = await telegramStandIn({
    'doc-gone': { path: 'documents/gone.txt', stated: 10, body: Buffer.alloc(10), refusedWith: 404 },
    'doc-broken': { path: 'documents/broken.txt', stated: 10, body: Buffer.alloc(10), refusedWith: 500 },
  });
  try {
    execFileSync(process.execPath, [join(__dirname, '../../../../packages/module-kit/component/build.mjs')], { cwd: join(__dirname, '../../../../modules/telegram'), stdio: 'inherit' });
    const dir = await connected(stand.url);
    const checked = lfSync(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    const serving = await served(dir);
    try {
      const url = (await serving.waitFor(/^telegram tg: /)).replace(/^telegram tg: /, '');
      const finished = () => serving.lines.filter((line) => /^run \S+ read:read (completed|failed)/.test(line));
      let id = 0;
      for (const fileId of ['doc-gone', 'doc-broken']) {
        id += 1;
        const delivered = await deliver(url, withFile(id, fileId, `${fileId}.txt`));
        assert.equal(delivered.status, 202, delivered.text);
        await until(() => finished().length === id, serving.lines);
      }

      const listed: unknown = JSON.parse(lfSync(dir, 'runs', '--json').out);
      const runs = isObject(listed) ? Reflect.get(listed, 'runs') : undefined;
      assert.ok(Array.isArray(runs) && runs.length === 2, JSON.stringify(listed));
      const shown = runs.map((run: unknown) => lfSync(dir, 'runs', 'show', String(isObject(run) ? Reflect.get(run, 'runId') : ''), '--json').out);
      for (const out of shown) assert.ok(/"status":"failed"/.test(out), `a run did not fail:\n${out}`);
      assert.equal(finished().filter((line) => / failed/.test(line)).length, 2, serving.lines.join('\n'));
      const record = shown.join('\n');
      assert.match(record, /doc-gone\.txt/, record);
      assert.match(record, /doc-broken\.txt/, record);
      // The 500 is sent again before it gives up: the stand-in saw the file asked for more than once.
      assert.ok(stand.asked.filter((line) => line.includes('documents/broken.txt')).length > 1, stand.asked.join('\n'));

      for (const text of [...shown, ...serving.lines, lfSync(dir, 'runs').out]) {
        assert.ok(!text.includes(TOKEN), `the bot token is in a text:\n${text}`);
        assert.ok(!text.includes(encodeURIComponent(TOKEN)), `the encoded bot token is in a text:\n${text}`);
        assert.ok(!text.includes(`bot${TOKEN.split(':')[0]}`), `the token's bot path is in a text:\n${text}`);
      }
    } finally {
      await serving.stop();
    }
  } finally {
    await stand.stop();
  }
});

test('the module under test is built as a component that declares files', () => {
  const manifest: unknown = JSON.parse(readFileSync(join(__dirname, '../../../../modules/telegram/package.json'), 'utf8'));
  const lfBlock = isObject(manifest) ? Reflect.get(manifest, 'lf') : undefined;
  assert.equal(isObject(lfBlock) ? Reflect.get(lfBlock, 'component') : undefined, 'dist/telegram.wasm');
  assert.deepEqual(isObject(lfBlock) ? Reflect.get(lfBlock, 'capabilities') : undefined, ['files']);
});
