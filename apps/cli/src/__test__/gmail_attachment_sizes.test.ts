// What the Gmail component holds in memory for an attachment, shown by reading
// one of each size through the real component and the fake Gmail: the component
// is stopped by the host past 1 GiB of memory, so a size that completes here
// fits. The sizes are the default of max_attachment_bytes, its upper bound, and
// the most a message of 25,000,000 bytes holds of files.

import './no_module_process';

import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import { fakeChannels, gmailProject } from './gmail_fixture';
import { lf } from './interactive';
import { ok, within } from './step_helpers';

const MIB = 1024 * 1024;

const PROGRAMS = {
  // A `fire` that passes a file stores its bytes before the fired run starts, and a program holds a file as text only up to 16 MiB, so this is how a larger one is read.
  read_size: `import { gmail } from adapters
import { henry_mail } from credentials

mail = connect gmail using henry_mail

function got(f: <file>) {
  return { got: true }
}

function read_size(run: <manual-[:Invocations]->>) {
  msg = only(mail-[m:Messages WHERE m.Subject == "Big"]->)
  if (msg == null) { fail("no message 'Big'") }
  file = first(msg-[a:Attachments]->)
  if (file == null) { fail("no attachment") }
  fire got(file.File)
}

listen to manual-[:Invocations]-> fire read_size
`,
  forward: `import { gmail } from adapters
import { henry_mail } from credentials

mail = connect gmail using henry_mail

function forward(run: <manual-[:Invocations]->>) {
  msg = only(mail-[m:Messages WHERE m.Subject == "Big"]->)
  if (msg == null) { fail("no message 'Big'") }
  file = first(msg-[a:Attachments]->)
  if (file == null) { fail("no attachment") }
  write mail-[:Messages]-> { To: ["rita@acme.example"], Subject: "Fwd", Body: "See attached.", Files: file.File }
}

listen to manual-[:Invocations]-> fire forward
`,
};

function isObject(value: unknown): value is object {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

async function run(dir: string, ...args: string[]): Promise<{ code: number; out: string }> {
  const running = lf(dir, args);
  try {
    return await within(args.join(' '), running.done, 4 * 60_000);
  } catch (e) {
    running.stop();
    throw e;
  }
}

/** Text of `size` bytes that is the same at every size, so a read can be told from a short one by its length. */
const textOf = (size: number): Buffer => Buffer.alloc(size, 'abcdefghij\n');

async function sizeRead(input: { size: number; settings: Record<string, string> }): Promise<{ code: number; out: string }> {
  const fake = await fakeChannels();
  try {
    const { dir } = await gmailProject(fake, 'gmail', 'henry_mail', input.settings);
    for (const [name, text] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), text);
    await fake.message({ id: 'm-big', subject: 'Big', from: 'Rita <rita@acme.example>', bodyText: 'Attached.', attachments: [{ filename: 'big.txt', contentType: 'text/plain', contentBase64: textOf(input.size).toString('base64') }] });
    const read = await run(dir, 'run', 'read_size');
    return read;
  } finally {
    await fake.stop();
  }
}

// An attachment is read in full at the default of max_attachment_bytes (25 MiB) and at its upper bound (100 MiB).
test('Gmail as a component: an attachment of 25 MiB is read with the default limit', { timeout: 8 * 60_000 }, async () => {
  const read = await sizeRead({ size: 25 * MIB, settings: {} });
  assert.equal(read.code, 0, read.out);
  assert.match(read.out, /read_size:read_size completed/);
});

test('Gmail as a component: an attachment of 100 MiB is read with max_attachment_bytes at its upper bound', { timeout: 10 * 60_000 }, async () => {
  const read = await sizeRead({ size: 100 * MIB, settings: { max_attachment_bytes: String(100 * MIB) } });
  assert.equal(read.code, 0, read.out);
  assert.match(read.out, /read_size:read_size completed/);
});

test('Gmail as a component: the same program fails when the attachment is past the limit, so it does read the attachment', { timeout: 5 * 60_000 }, async () => {
  const read = await sizeRead({ size: 500, settings: { max_attachment_bytes: '100' } });
  assert.notEqual(read.code, 0, read.out);
  assert.match(read.out, /500 bytes, past the 100 bytes this module reads for one attachment \(the setting max_attachment_bytes\)/);
});

test('Gmail as a component: an attachment of 18,200,000 bytes, almost the most a message holds, is read and sent on, the same bytes arriving', { timeout: 8 * 60_000 }, async () => {
  // 24.9 MB once base64 encoded with its line breaks: under the 25,000,000 a message may be.
  const size = 18_200_000;
  const bytes = textOf(size);
  const fake = await fakeChannels();
  try {
    const { dir } = await gmailProject(fake, 'gmail', 'henry_mail', { max_attached_bytes: '25000000' });
    for (const [name, text] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), text);
    await fake.message({ id: 'm-big', subject: 'Big', from: 'Rita <rita@acme.example>', bodyText: 'Attached.', attachments: [{ filename: 'big.txt', contentType: 'text/plain', contentBase64: bytes.toString('base64') }] });
    const forwarded = await run(dir, 'run', 'forward');
    assert.equal(forwarded.code, 0, forwarded.out);
    const { outbox } = await fake.state();
    assert.equal(outbox.length, 1);
    const first = outbox[0];
    const id = isObject(first) ? Reflect.get(first, 'id') : undefined;
    const answer = await fetch(`${fake.url}/gmail/v1/users/me/messages/${String(id)}/attachments/${String(id)}-att-1`);
    const body: unknown = await answer.json();
    assert.ok(isObject(body) && typeof Reflect.get(body, 'data') === 'string');
    const arrived = Buffer.from(String(Reflect.get(body, 'data')), 'base64url');
    assert.equal(arrived.length, size);
    assert.equal(createHash('sha256').update(arrived).digest('hex'), createHash('sha256').update(bytes).digest('hex'));
  } finally {
    await fake.stop();
  }
});

for (const size of [22_000_000, 24_900_000]) {
  test(`Gmail as a component: files of ${size} bytes, past what a message holds once encoded, end in the refusal that names the cap, not in the host running out of memory`, { timeout: 8 * 60_000 }, async () => {
    // 29.9 MB once base64 encoded with its line breaks: past the 25,000,000 a message may be, though max_attached_bytes allows the files.
    const fake = await fakeChannels();
    try {
      const { dir } = await gmailProject(fake, 'gmail', 'henry_mail', { max_attached_bytes: '25000000' });
      for (const [name, text] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), text);
      await fake.message({ id: 'm-big', subject: 'Big', from: 'Rita <rita@acme.example>', bodyText: 'Attached.', attachments: [{ filename: 'big.txt', contentType: 'text/plain', contentBase64: textOf(size).toString('base64') }] });
      const forwarded = await run(dir, 'run', 'forward');
      assert.notEqual(forwarded.code, 0, forwarded.out);
      assert.match(forwarded.out, /the module sends at most 25000000 bytes/);
      assert.doesNotMatch(forwarded.out, /memory/i);
      assert.equal((await fake.state()).outbox.length, 0, 'nothing was sent');
    } finally {
      await fake.stop();
    }
  });
}
