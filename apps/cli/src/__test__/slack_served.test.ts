// `@lf/slack` built as a WebAssembly component that declares files, through the built listen-fire, against the shared
// fake Slack (packages/fake-channels). A file attached to a message, 5 MiB, is read from Slack by its id (`files.info`,
// then the private link with the bot token), stored by the host, and posted back to a channel through the three upload
// calls; the fake keeps what it was sent and the copy is compared by SHA-256. A second program reads a small file's
// text. The fake's file link is on the origin the API base URL names, so the token goes only where the module sends it.

import './no_module_process';

import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import { lf } from './example';
import { botMessages, HEADER, seedSlack, slackWorld } from './slack_world';

const SIZE = 5 * 1024 * 1024;

/** Byte i of the file: a pattern no shorter or reordered copy matches. */
const BYTES = Buffer.from(Uint8Array.from({ length: SIZE }, (_, i) => (i * 7 + Math.floor(i / 251)) % 256));
const EXPECTED = createHash('sha256').update(BYTES).digest('hex');

const COPY = `${HEADER}
function copy_file(run: <manual-[:Invocations]->>) {
  general = only(chat-[c:Channels WHERE c.Name == "general"]->)
  if (general == null) { fail("no channel general") }
  source = only(general-[m:Messages WHERE m.Message == "Big file here"]->)
  if (source == null) { fail("no message with the file") }
  attached = only(source-[:Files]->)
  if (attached == null) { fail("no attachment") }
  write general-[:Messages]-> { Message: "The file back", File: attached.File }
}

function read_text(run: <manual-[:Invocations]->>) {
  general = only(chat-[c:Channels WHERE c.Name == "general"]->)
  if (general == null) { fail("no channel general") }
  source = only(general-[m:Messages WHERE m.Message == "Small file here"]->)
  if (source == null) { fail("no message with the file") }
  attached = only(source-[:Files]->)
  if (attached == null) { fail("no attachment") }
  text = File.read(attached.File)
  if (text == null) { fail("the file could not be read") }
  write general-[:Messages]-> { Message: "Read \${text}" }
}

listen to manual-[:Invocations]-> fire copy_file
listen to manual-[:Invocations]-> fire read_text
`;

const message = (id: string, ts: string, text: string, file: { id: string; name: string; mimetype: string; size: number }) => ({
  entity_type: 'message',
  id: ts,
  data: { channel: 'C001', ts, user: 'U001', text, files: [{ ...file, url_private: `http://files.invalid/${id}` }] },
});

interface HeldFile {
  id: string;
  uploaded?: boolean;
  content_base64?: string;
}

async function filesIn(url: string): Promise<HeldFile[]> {
  const rows: unknown = await (await fetch(`${url}/admin/slack/file/state`)).json();
  assert.ok(Array.isArray(rows), JSON.stringify(rows));
  return rows.map((row: unknown) => {
    assert.ok(typeof row === 'object' && row !== null, JSON.stringify(row));
    const base64: unknown = Reflect.get(row, 'content_base64');
    return { id: String(Reflect.get(row, 'id')), uploaded: Reflect.get(row, 'uploaded') === true, ...(typeof base64 === 'string' ? { content_base64: base64 } : {}) };
  });
}

const build = () => execFileSync(process.execPath, [join(__dirname, '../../../../packages/module-kit/component/build.mjs')], { cwd: join(__dirname, '../../../../modules/slack'), stdio: 'inherit' });

test('Slack as a component: a 5 MiB file on a message is read by its id and posted back through the upload calls with the same bytes', { timeout: 10 * 60_000 }, async () => {
  // The component is built from the module's sources, as `pnpm build:component` does.
  build();
  const world = await slackWorld(COPY);
  try {
    await seedSlack(world.channels, [
      { entity_type: 'file', id: 'FBIG', data: { name: 'big.bin', mimetype: 'application/octet-stream', content_base64: BYTES.toString('base64') } },
      message('FBIG', '1750009000.000100', 'Big file here', { id: 'FBIG', name: 'big.bin', mimetype: 'application/octet-stream', size: SIZE }),
    ]);
    const checked = lf(world.dir, 'check');
    assert.equal(checked.code, 0, checked.out);
    const ran = lf(world.dir, 'run', 'copy_file');
    assert.equal(ran.code, 0, ran.out);

    const uploads = (await filesIn(world.channels.url)).filter((file) => file.uploaded === true);
    assert.equal(uploads.length, 1, 'one upload');
    const held = Buffer.from(uploads[0]?.content_base64 ?? '', 'base64');
    assert.equal(held.length, SIZE, 'the whole file was uploaded');
    assert.equal(createHash('sha256').update(held).digest('hex'), EXPECTED, 'the fake holds the same bytes');
    const shown = lf(world.dir, 'runs', '--json').out;
    assert.doesNotMatch(shown, /xoxb-test/, 'the bot token is in no line the tool printed');
  } finally {
    await world.close();
  }
});

test('Slack as a component: a file read back is the text Slack holds', { timeout: 5 * 60_000 }, async () => {
  build();
  const world = await slackWorld(COPY);
  try {
    await seedSlack(world.channels, [
      { entity_type: 'file', id: 'FTXT', data: { name: 'hello.txt', mimetype: 'text/plain', content: 'Hello Slack' } },
      message('FTXT', '1750009100.000100', 'Small file here', { id: 'FTXT', name: 'hello.txt', mimetype: 'text/plain', size: 11 }),
    ]);
    const ran = lf(world.dir, 'run', 'read_text');
    assert.equal(ran.code, 0, ran.out);
    assert.ok((await botMessages(world.channels)).some((posted) => posted.text === 'Read Hello Slack'), 'the program wrote the text it read');
  } finally {
    await world.close();
  }
});

test('the module under test is built as a component that declares files and reaches the host Slack serves files from', () => {
  const manifest: unknown = JSON.parse(readFileSync(join(__dirname, '../../../../modules/slack/package.json'), 'utf8'));
  const lfBlock = typeof manifest === 'object' && manifest !== null ? Reflect.get(manifest, 'lf') : undefined;
  const field = (name: string): unknown => (typeof lfBlock === 'object' && lfBlock !== null ? Reflect.get(lfBlock, name) : undefined);
  assert.equal(field('component'), 'dist/slack.wasm');
  assert.deepEqual(field('capabilities'), ['files']);
  assert.deepEqual(field('reaches'), ['slack.com', 'files.slack.com']);
});

test('listen-fire check refuses SLACK_MESSAGE by name', { timeout: 5 * 60_000 }, async () => {
  build();
  const retired = `${HEADER}
function say_hello(run: <manual-[:Invocations]->>) {
  general = only(chat-[c:Channels WHERE c.Name == "general"]->)
  if (general == null) { fail("no channel general") }
  write general-[:Messages]-> { Message: SLACK_MESSAGE("Say hello") }
}

listen to manual-[:Invocations]-> fire say_hello
`;
  const world = await slackWorld(retired);
  try {
    const checked = lf(world.dir, 'check');
    assert.notEqual(checked.code, 0, checked.out);
    assert.match(checked.out, /MOV_FUNCTION_UNKNOWN/, checked.out);
    assert.match(checked.out, /SLACK_MESSAGE/, checked.out);
  } finally {
    await world.close();
  }
});
