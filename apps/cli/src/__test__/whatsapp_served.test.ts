// `@lf/whatsapp` built as a WebAssembly component that declares files, through the built listen-fire, against the shared
// fake Meta (packages/fake-channels). A document a person sent, 5 MiB, is read from Meta by its id (described, then fetched
// with the access token), stored by the host, and sent back in a reply as one multipart upload; the fake keeps what it was
// sent and the copy is compared by SHA-256. A second program reads a small document's text. The fake's media link is on the
// host the Graph base URL names, so the token goes only to a host the module may send it to.

import './no_module_process';

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash, createHmac } from 'node:crypto';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';

import { fakeChannels, until, type Fake } from './attio_fixture';
import { lf, served } from './example';
import { lf as interactive, ok } from './interactive';

const APP_SECRET = 'meta-app-secret';
const TOKEN = 'EAAserved-access-token';
const SIZE = 5 * 1024 * 1024;

/** Byte i of the file: a pattern no shorter or reordered copy matches. */
const BYTES = Buffer.from(Uint8Array.from({ length: SIZE }, (_, i) => (i * 7 + Math.floor(i / 251)) % 256));
const EXPECTED = createHash('sha256').update(BYTES).digest('hex');

const COPY = `import { whatsapp } from adapters
import { wa } from credentials

number = connect whatsapp using wa

function copy_back(m: <number-[:Messages]->>) {
  source = only(m-[:Attachments]->)
  if (source == null) { fail("no attachment") }
  write m-[:Replies]-> { Body: "The document back", File: source.File }
}

function read_text(m: <number-[:Messages]->>) {
  source = only(m-[:Attachments]->)
  if (source == null) { fail("no attachment") }
  text = File.read(source.File)
  if (text == null) { fail("the document could not be read") }
  write m-[:Replies]-> { Body: "Read \${text}" }
}

listen to number-[m:Messages WHERE m.Body == "copy"]-> fire copy_back
listen to number-[m:Messages WHERE m.Body == "read"]-> fire read_text
`;

/** A project with the module connected as a component, its credential the made-up token and its Graph base URL the fake's. */
async function project(fake: Fake, name: string): Promise<string> {
  const dir = join(mkdtempSync(join(tmpdir(), `lf-${name}-`)), name);
  assert.equal(lf(join(dir, '..'), 'init', name).code, 0);
  await ok(interactive(dir, ['connect', '@lf/whatsapp', '--yes', '--webhook-secret', APP_SECRET], { answers: [] }));
  assert.match(readFileSync(join(dir, 'externals/whatsapp/lf-external.yaml'), 'utf8'), /^component:/m, 'WhatsApp is installed as a component');
  await ok(
    interactive(dir, ['credential', 'add', '--module', 'whatsapp', 'wa', '--credential', 'whatsapp'], {
      answers: [TOKEN, 'PN-1', '', `${fake.url}/whatsapp/graph`, '', ''],
    }),
  );
  const secrets = join(dir, '.lf/secrets.yaml');
  writeFileSync(secrets, readFileSync(secrets, 'utf8').replace(/^wa:\n/m, `wa:\n  webhook_secret: ${APP_SECRET}\n`));
  writeFileSync(join(dir, 'movements/whatsapp.mvt'), COPY);
  return dir;
}

async function seed(fake: Fake, media: { id: string; mimeType: string; filename: string; bytes: Buffer }): Promise<void> {
  await fake.json('/whatsapp/media', { id: media.id, mimeType: media.mimeType, filename: media.filename, base64: media.bytes.toString('base64') });
}

const documentMessage = (id: string, caption: string, mediaId: string, filename: string, mimeType = 'application/pdf') => ({
  from: '447700900001',
  id,
  timestamp: '1760000000',
  type: 'document',
  document: { id: mediaId, mime_type: mimeType, filename, caption },
});

async function deliver(url: string, message: Record<string, unknown>): Promise<{ status: number; text: string }> {
  const body = JSON.stringify({
    object: 'whatsapp_business_account',
    entry: [{ changes: [{ field: 'messages', value: { metadata: { display_phone_number: '+447700900000' }, contacts: [{ profile: { name: 'Ada' } }], messages: [message] } }] }],
  });
  const signature = `sha256=${createHmac('sha256', APP_SECRET).update(body).digest('hex')}`;
  const answer = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json', 'x-hub-signature-256': signature }, body });
  return { status: answer.status, text: await answer.text() };
}

interface MediaItem {
  id: string;
  byteLength: number;
  sha256: string | null;
  filename: string | null;
  mimeType: string;
}

async function mediaIn(fake: Fake): Promise<MediaItem[]> {
  const answer: unknown = await fake.json('/whatsapp/media');
  const rows = typeof answer === 'object' && answer !== null ? Reflect.get(answer, 'data') : undefined;
  assert.ok(Array.isArray(rows), JSON.stringify(answer));
  return rows.map((row: unknown) => {
    assert.ok(typeof row === 'object' && row !== null, JSON.stringify(row));
    return {
      id: String(Reflect.get(row, 'id')),
      byteLength: Number(Reflect.get(row, 'byteLength')),
      sha256: typeof Reflect.get(row, 'sha256') === 'string' ? String(Reflect.get(row, 'sha256')) : null,
      filename: typeof Reflect.get(row, 'filename') === 'string' ? String(Reflect.get(row, 'filename')) : null,
      mimeType: String(Reflect.get(row, 'mimeType')),
    };
  });
}

/** The messages the fake received on its Graph send door. */
async function sent(fake: Fake): Promise<string> {
  return JSON.stringify(await fake.json('/whatsapp/outbox'));
}

const build = () => execFileSync(process.execPath, [join(__dirname, '../../../../packages/module-kit/component/build.mjs')], { cwd: join(__dirname, '../../../../modules/whatsapp'), stdio: 'inherit' });

test('WhatsApp as a component: a 5 MiB document is read by its media id and sent back as one upload with the same bytes', { timeout: 10 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    // The component is built from the module's sources, as `pnpm build:component` does.
    build();
    const dir = await project(fake, 'whatsapp-served');
    await seed(fake, { id: 'doc-big', mimeType: 'application/pdf', filename: 'big.pdf', bytes: BYTES });
    const checked = lf(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    const serving = await served(dir);
    try {
      const url = `${new URL((await serving.waitFor(/^whatsapp wa: /)).replace(/^whatsapp wa: /, '')).origin}/api/public/webhook-sync/whatsapp/wa`;
      const delivered = await deliver(url, documentMessage('wamid.BIG', 'copy', 'doc-big', 'big.pdf'));
      assert.equal(delivered.status, 200, delivered.text);
      await until(() => serving.lines.some((line) => /^run \S+ whatsapp:copy_back (completed|failed)/.test(line)), serving.lines);
      assert.ok(serving.lines.some((line) => /^run \S+ whatsapp:copy_back completed$/.test(line)), serving.lines.join('\n'));
    } finally {
      await serving.stop();
    }

    const uploads = (await mediaIn(fake)).filter((item) => item.id.startsWith('upload_'));
    assert.equal(uploads.length, 1, 'one upload');
    assert.equal(uploads[0]?.byteLength, SIZE, 'the whole file was uploaded');
    assert.equal(uploads[0]?.sha256, EXPECTED, 'the fake holds the same bytes');
    assert.equal(uploads[0]?.filename, 'big.pdf');
    assert.match(await sent(fake), /"type":"document"/);
  } finally {
    await fake.stop();
  }
});

test('WhatsApp as a component: a document read back is the text Meta holds', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    build();
    const dir = await project(fake, 'whatsapp-served-read');
    await seed(fake, { id: 'doc-text', mimeType: 'text/plain', filename: 'hello.txt', bytes: Buffer.from('Hello WhatsApp') });
    const serving = await served(dir);
    try {
      const url = `${new URL((await serving.waitFor(/^whatsapp wa: /)).replace(/^whatsapp wa: /, '')).origin}/api/public/webhook-sync/whatsapp/wa`;
      assert.equal((await deliver(url, documentMessage('wamid.TXT', 'read', 'doc-text', 'hello.txt', 'text/plain'))).status, 200);
      await until(() => serving.lines.some((line) => /^run \S+ whatsapp:read_text (completed|failed)/.test(line)), serving.lines);
      assert.ok(serving.lines.some((line) => /^run \S+ whatsapp:read_text completed$/.test(line)), serving.lines.join('\n'));
    } finally {
      await serving.stop();
    }
    assert.match(await sent(fake), /Read Hello WhatsApp/);
    // The access token is in no line the tool printed.
    const shown = lf(dir, 'runs', '--json').out;
    assert.doesNotMatch(shown, new RegExp(TOKEN));
  } finally {
    await fake.stop();
  }
});

test('the module under test is built as a component that declares files', () => {
  const manifest: unknown = JSON.parse(readFileSync(join(__dirname, '../../../../modules/whatsapp/package.json'), 'utf8'));
  const lfBlock = typeof manifest === 'object' && manifest !== null ? Reflect.get(manifest, 'lf') : undefined;
  assert.equal(typeof lfBlock === 'object' && lfBlock !== null ? Reflect.get(lfBlock, 'component') : undefined, 'dist/whatsapp.wasm');
  assert.deepEqual(typeof lfBlock === 'object' && lfBlock !== null ? Reflect.get(lfBlock, 'capabilities') : undefined, ['files']);
});
