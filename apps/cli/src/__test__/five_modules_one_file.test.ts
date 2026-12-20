// One program moves one 5 MiB file through five WebAssembly components, through the built listen-fire: a WhatsApp message
// brings a document; the program saves it to Dropbox, attaches it to an Attio company, posts it to a Slack channel,
// renders a summary with the PDF plugin and posts that PDF to the same channel. WhatsApp, Attio, Slack and Dropbox's
// sign in are the shared fake (packages/fake-channels); WhatsApp's media is reached through a loopback front that counts
// what is fetched and can cut the document short, and Dropbox is a stand-in that keeps what it is sent by SHA-256 (the
// shared fake keeps text only). Each module's own test proves it alone; this proves they work on the same stored file.

import './no_module_process';

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash, createHmac } from 'node:crypto';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer, request as httpRequest, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { createRecord, fakeChannels, records, until, valueOf, type Fake } from './attio_fixture';
import { lf as lfSync, served } from './example';
import { freePort, lf, ok as succeeded } from './interactive';
import { ok, within } from './step_helpers';

const APP_SECRET = 'meta-app-secret-five';
const WHATSAPP_TOKEN = 'EAAfive-access-token';
const ATTIO_TOKEN = 'attio-five-token';
const SLACK_TOKEN = 'xoxb-five-token';
const DROPBOX_SECRET = 'lf-dropbox-five-secret';
const MADE_UP = [APP_SECRET, WHATSAPP_TOKEN, ATTIO_TOKEN, SLACK_TOKEN, DROPBOX_SECRET];

const SIZE = 5 * 1024 * 1024;
const CUT_AT = 2 * 1024 * 1024;
const FILENAME = 'contract.bin';

/** Byte i of the file: a pattern no shorter or reordered copy matches. */
const BYTES = Buffer.from(Uint8Array.from({ length: SIZE }, (_, i) => (i * 7 + Math.floor(i / 251)) % 256));
const EXPECTED = createHash('sha256').update(BYTES).digest('hex');

const PROGRAM = `inbox = connect \`@lf/whatsapp\` using wa
dropbox = connect \`@lf/dropbox\` using my_dropbox
crm = connect \`@lf/attio\` using henry_attio
chat = connect \`@lf/slack\` using team_slack

import { \`@lf/pdf\` as pdf } from plugins

function archive(m: <inbox-[:Messages]->>) {
  source = only(m-[:Attachments]->)
  if (source == null) { fail("no attachment") }
  write dropbox-[:Files]-> { Name: "${FILENAME}", File: source.File }
  company = only(crm-[c:Companies WHERE c.Name == "Target Co"]->)
  if (company == null) { fail("no company Target Co") }
  write company-[:Files]-> { File: source.File }
  general = only(chat-[c:Channels WHERE c.Name == "general"]->)
  if (general == null) { fail("no channel general") }
  write general-[:Messages]-> { Message: "The document", File: source.File }
  summary = pdf.render("Document ${FILENAME}, ${SIZE} bytes")
  write general-[:Messages]-> { Message: "The summary", File: summary }
}

listen to inbox-[m:Messages WHERE m.Body == "archive"]-> fire archive
`;

const build = (module: string) => execFileSync(process.execPath, [join(__dirname, '../../../../packages/module-kit/component/build.mjs')], { cwd: join(__dirname, '../../../../modules', module), stdio: 'inherit' });

interface Counted {
  url: string;
  /** Requests for the media's description and for its bytes. */
  described: number;
  downloaded: number;
  stop(): Promise<void>;
}

/** The fake Meta's Graph door, passed through on loopback: it counts the fetches of the document's bytes and, given `cutAt`, sends only that much of them. */
async function whatsappFront(fake: Fake, options: { cutAt?: number } = {}): Promise<Counted> {
  const target = new URL(fake.url);
  const state: Counted = { url: '', described: 0, downloaded: 0, stop: async () => undefined };
  const handle = (request: IncomingMessage, response: ServerResponse) => {
    const path = request.url ?? '';
    const isDownload = path.endsWith('/download');
    if (isDownload) state.downloaded += 1;
    else if (request.method === 'GET') state.described += 1;
    if (isDownload && options.cutAt !== undefined) {
      request.resume();
      response.writeHead(200, { 'content-type': 'application/octet-stream', 'content-length': String(SIZE) });
      response.write(BYTES.subarray(0, options.cutAt), () => response.destroy());
      return;
    }
    const upstream = httpRequest({ host: target.hostname, port: target.port, path, method: request.method, headers: request.headers }, (answer) => {
      response.writeHead(answer.statusCode ?? 502, answer.headers);
      answer.pipe(response);
    });
    request.pipe(upstream);
  };
  const server: Server = createServer(handle);
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object');
  state.url = `http://127.0.0.1:${address.port}`;
  state.stop = () => new Promise<void>((closed) => (server.closeAllConnections(), server.close(() => closed())));
  return state;
}

interface Upload {
  path: string;
  bytes: number;
  sha256: string;
}

interface Dropbox {
  url: string;
  uploads: Upload[];
  stop(): Promise<void>;
}

/** A Dropbox that keeps each upload's length and SHA-256: the shared fake keeps text only. */
async function dropboxStandIn(): Promise<Dropbox> {
  const state: Dropbox = { url: '', uploads: [], stop: async () => undefined };
  const handle = async (request: IncomingMessage, response: ServerResponse) => {
    if (request.url?.endsWith('/2/files/upload')) {
      const hash = createHash('sha256');
      let bytes = 0;
      for await (const chunk of request) {
        hash.update(chunk);
        bytes += chunk.length;
      }
      const arg: unknown = JSON.parse(String(request.headers['dropbox-api-arg'] ?? '{}'));
      const path = typeof arg === 'object' && arg !== null ? Reflect.get(arg, 'path') : undefined;
      state.uploads.push({ path: typeof path === 'string' ? path : '', bytes, sha256: hash.digest('hex') });
      response.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ path_display: path }));
      return;
    }
    request.resume();
    response.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ entries: [], has_more: false, cursor: 'c' }));
  };
  const server: Server = createServer((request, response) => void handle(request, response));
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const address = server.address();
  assert.ok(address !== null && typeof address === 'object');
  state.url = `http://127.0.0.1:${address.port}`;
  state.stop = () => new Promise<void>((closed) => (server.closeAllConnections(), server.close(() => closed())));
  return state;
}

interface World {
  dir: string;
  channels: Fake;
  whatsapp: Counted;
  dropbox: Dropbox;
  close(): Promise<void>;
}

/** One project with all five modules connected as components, each to its fake. */
async function world(options: { cutAt?: number } = {}): Promise<World> {
  for (const module of ['whatsapp', 'dropbox', 'attio', 'slack', 'pdf']) build(module);
  const channels = await fakeChannels();
  const whatsapp = await whatsappFront(channels, options);
  const dropbox = await dropboxStandIn();
  const close = async () => {
    await dropbox.stop();
    await whatsapp.stop();
    await channels.stop();
  };
  try {
    const dir = join(mkdtempSync(join(tmpdir(), 'lf-five-')), 'five');
    assert.equal(lfSync(join(dir, '..'), 'init', 'five').code, 0);

    await succeeded(lf(dir, ['connect', '@lf/whatsapp', '--yes', '--webhook-secret', APP_SECRET], { answers: [] }));
    await succeeded(lf(dir, ['credential', 'add', '--module', 'whatsapp', 'wa', '--credential', 'whatsapp'], { answers: [WHATSAPP_TOKEN, 'PN-1', '', `${whatsapp.url}/whatsapp/graph`, ''] }));
    const secrets = join(dir, '.lf/secrets.yaml');
    writeFileSync(secrets, readFileSync(secrets, 'utf8').replace(/^wa:\n/m, `wa:\n  webhook_secret: ${APP_SECRET}\n`));

    await succeeded(lf(dir, ['connect', '@lf/attio', '--yes']));
    await succeeded(lf(dir, ['credential', 'add', '--module', '@lf/attio', 'henry_attio', '--credential', 'attio_token'], { answers: [ATTIO_TOKEN, `${channels.url}/attio`] }));

    await succeeded(lf(dir, ['connect', '@lf/slack', '--yes', '--webhook-secret', 'slack-signing-secret-five']));
    await succeeded(lf(dir, ['credential', 'add', '--module', '@lf/slack', 'team_slack'], { answers: [SLACK_TOKEN, '', '', `${channels.url}/slack/`] }));

    await ok('connect dropbox', lf(dir, ['connect', '@lf/dropbox', '--yes', '--base-url', dropbox.url, '--oauth-authorize-url', `${channels.url}/oauth/authorize`, '--oauth-token-url', `${channels.url}/oauth/token`, '--client-id', 'lf-dropbox-app', '--client-secret', DROPBOX_SECRET, '--redirect-port', '0']));
    const adding = lf(dir, ['credential', 'add', '--module', '@lf/dropbox', 'my_dropbox', '--credential', 'dropbox', '--headless', '--redirect-port', String(await freePort())], { answers: [''], more: true });
    const authorize = (await within('authorize address', adding.line(/^\s+http:\/\/127\.0\.0\.1:\d+\/oauth\/authorize\?/))).trim();
    const location = (await fetch(authorize, { redirect: 'manual' })).headers.get('location');
    assert.ok(location !== null);
    await within('paste prompt', adding.line(/paste the URL your browser was sent back to/));
    adding.answer(location);
    await succeeded(adding);

    await ok('connect pdf', lf(dir, ['connect', '@lf/pdf', '--yes']));
    for (const module of ['whatsapp', 'dropbox', 'attio', 'slack', 'pdf']) {
      assert.match(readFileSync(join(dir, `externals/${module}/lf-external.yaml`), 'utf8'), /^component:/m, `${module} is installed as a component`);
    }

    await channels.json('/whatsapp/media', { id: 'doc-five', mimeType: 'application/octet-stream', filename: FILENAME, base64: BYTES.toString('base64') });
    await createRecord(channels, 'companies', { name: 'Target Co' });
    writeFileSync(join(dir, 'movements/five.mvt'), PROGRAM);
    const checked = await within('check', lf(dir, ['check']).done);
    assert.equal(checked.code, 0, checked.out);
    return { dir, channels, whatsapp, dropbox, close };
  } catch (error) {
    await close();
    throw error;
  }
}

async function deliver(url: string): Promise<{ status: number; text: string }> {
  const message = { from: '447700900001', id: 'wamid.FIVE', timestamp: '1760000000', type: 'document', document: { id: 'doc-five', mime_type: 'application/octet-stream', filename: FILENAME, caption: 'archive' } };
  const body = JSON.stringify({
    object: 'whatsapp_business_account',
    entry: [{ changes: [{ field: 'messages', value: { metadata: { display_phone_number: '+447700900000' }, contacts: [{ profile: { name: 'Ada' } }], messages: [message] } }] }],
  });
  const signature = `sha256=${createHmac('sha256', APP_SECRET).update(body).digest('hex')}`;
  const answer = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json', 'x-hub-signature-256': signature }, body });
  return { status: answer.status, text: await answer.text() };
}

/** Delivers the message to a served project and returns the serve's lines once the program's run has ended. */
async function runArchive(dir: string): Promise<{ lines: string[]; id: string; ended: string }> {
  const serving = await served(dir);
  try {
    const url = `${new URL((await serving.waitFor(/^whatsapp wa: /)).replace(/^whatsapp wa: /, '')).origin}/api/public/webhook-sync/whatsapp/wa`;
    const delivered = await deliver(url);
    assert.equal(delivered.status, 200, delivered.text);
    await until(() => serving.lines.some((line) => /^run \S+ five:archive (completed|failed)/.test(line)), serving.lines);
    const line = serving.lines.find((l) => /^run \S+ five:archive (completed|failed)/.test(l)) ?? '';
    const found = /^run (\S+) five:archive (completed|failed)/.exec(line);
    assert.ok(found?.[1] !== undefined && found[2] !== undefined, serving.lines.join('\n'));
    return { lines: [...serving.lines], id: found[1], ended: found[2] };
  } finally {
    await serving.stop();
  }
}

interface HeldSlackFile {
  uploaded: boolean;
  bytes: Buffer;
}

async function slackFiles(fake: Fake): Promise<HeldSlackFile[]> {
  const rows: unknown = await (await fetch(`${fake.url}/admin/slack/file/state`)).json();
  assert.ok(Array.isArray(rows), JSON.stringify(rows));
  return rows.map((row: unknown) => {
    assert.ok(typeof row === 'object' && row !== null, JSON.stringify(row));
    const base64: unknown = Reflect.get(row, 'content_base64');
    return { uploaded: Reflect.get(row, 'uploaded') === true, bytes: Buffer.from(typeof base64 === 'string' ? base64 : '', 'base64') };
  });
}

interface AttioFile {
  record_id: string;
  name: string;
  bytes: Buffer;
}

async function attioFiles(fake: Fake): Promise<AttioFile[]> {
  const rows: unknown = await (await fetch(`${fake.url}/admin/attio/file/state`)).json();
  assert.ok(Array.isArray(rows), JSON.stringify(rows));
  return rows.map((row: unknown) => {
    assert.ok(typeof row === 'object' && row !== null, JSON.stringify(row));
    const data: unknown = Reflect.get(row, 'data') ?? row;
    assert.ok(typeof data === 'object' && data !== null, JSON.stringify(row));
    const base64: unknown = Reflect.get(data, 'body_base64');
    return { record_id: String(Reflect.get(data, 'record_id')), name: String(Reflect.get(data, 'name')), bytes: Buffer.from(typeof base64 === 'string' ? base64 : '', 'base64') };
  });
}

const sha = (bytes: Buffer) => createHash('sha256').update(bytes).digest('hex');

test('five modules, one program: a WhatsApp document of 5 MiB is saved to Dropbox, attached in Attio and posted to Slack with the same bytes, and a PDF the PDF plugin made is posted too', { timeout: 10 * 60_000 }, async () => {
  const w = await world();
  try {
    const run = await runArchive(w.dir);
    const shownOut = await ok('runs show', lf(w.dir, ['runs', 'show', run.id, '--json']));
    const shown: unknown = JSON.parse(shownOut);
    const record = typeof shown === 'object' && shown !== null ? Reflect.get(shown, 'run') : undefined;
    assert.equal(run.ended, 'completed', `${run.lines.join('\n')}\n${shownOut}`);
    assert.equal(typeof record === 'object' && record !== null ? Reflect.get(record, 'status') : undefined, 'completed', shownOut);
    const writes: unknown = typeof record === 'object' && record !== null ? Reflect.get(record, 'writeRecords') : undefined;
    assert.ok(Array.isArray(writes), shownOut);
    assert.equal(writes.length, 4, `each of the four writes once: ${shownOut}`);
    assert.ok(writes.every((write: unknown) => typeof write === 'object' && write !== null && Reflect.get(write, 'committed') === true), shownOut);

    assert.deepEqual(w.dropbox.uploads, [{ path: `/${FILENAME}`, bytes: SIZE, sha256: EXPECTED }], 'Dropbox holds the document');

    const target = (await records(w.channels, 'companies')).find((company) => valueOf(company, 'name') === 'Target Co');
    assert.ok(target !== undefined);
    const attached = (await attioFiles(w.channels)).filter((file) => file.record_id === target.id.record_id);
    assert.equal(attached.length, 1, 'one file on the company');
    assert.equal(attached[0]?.bytes.length, SIZE, 'Attio holds the whole document');
    assert.equal(sha(attached[0]?.bytes ?? Buffer.alloc(0)), EXPECTED, 'Attio holds the same bytes');

    const posted = (await slackFiles(w.channels)).filter((file) => file.uploaded);
    assert.equal(posted.length, 2, 'the document and the PDF in Slack');
    const document = posted.find((file) => file.bytes.length === SIZE);
    assert.ok(document !== undefined, 'Slack holds a file of the document\'s length');
    assert.equal(sha(document.bytes), EXPECTED, 'Slack holds the same bytes');
    const pdf = posted.find((file) => file !== document);
    assert.ok(pdf !== undefined && pdf.bytes.toString('latin1').startsWith('%PDF-'), 'Slack also holds the PDF');
    assert.ok(pdf.bytes.toString('latin1').includes(`${FILENAME}, ${SIZE} bytes`), 'the PDF carries the summary text');

    // What happens, not what is hoped: the host stores the document once and each write reads the stored copy.
    console.log(`five modules: WhatsApp media described ${w.whatsapp.described} time(s), fetched ${w.whatsapp.downloaded} time(s); Dropbox uploads ${w.dropbox.uploads.length}`);
    assert.equal(w.whatsapp.downloaded, 1, 'the media was fetched once');

    const listed = await ok('runs', lf(w.dir, ['runs', '--json']));
    const everything = `${shownOut}\n${run.lines.join('\n')}\n${listed}`;
    for (const secret of MADE_UP) assert.ok(!everything.includes(secret), `a made up credential is in the run's JSON or the tool's output: ${secret}`);
  } finally {
    await w.close();
  }
});

test('five modules, one program: a WhatsApp document cut short fails the run at the first write that needs it, names the file, and no other module receives one', { timeout: 10 * 60_000 }, async () => {
  const w = await world({ cutAt: CUT_AT });
  try {
    const run = await runArchive(w.dir);
    const shownOut = await ok('runs show', lf(w.dir, ['runs', 'show', run.id, '--json']));
    assert.equal(run.ended, 'failed', `${run.lines.join('\n')}\n${shownOut}`);
    // The run's JSON escapes the quotes around the file's name.
    assert.match(shownOut, new RegExp(`the file \\\\"${FILENAME.replace('.', '\\.')}\\\\" was declared to be ${SIZE} bytes, but ${CUT_AT} arrived`), shownOut);
    console.log(`five modules, cut short: WhatsApp media described ${w.whatsapp.described} time(s), fetched ${w.whatsapp.downloaded} time(s)`);

    assert.deepEqual(w.dropbox.uploads, [], 'Dropbox received nothing');
    assert.deepEqual(await attioFiles(w.channels), [], 'Attio received nothing');
    assert.deepEqual((await slackFiles(w.channels)).filter((file) => file.uploaded), [], 'Slack received nothing');
  } finally {
    await w.close();
  }
});
