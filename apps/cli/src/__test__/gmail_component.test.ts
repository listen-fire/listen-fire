// `@lf/gmail` built as a WebAssembly component, through the built listen-fire, against the fake Gmail in
// packages/fake-channels (the fake sign in too): a walk of the mailbox, a send, a draft, and a poll that fires one run, each
// read back with `listen-fire runs show --json`. Then attachments: one read out of a message into the file store, one
// forwarded from a message or made from text in the program and attached to a send, and what each setting refuses.

import './no_module_process';

import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { appendFileSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { test } from 'node:test';

import { fakeChannels, gmailProject } from './gmail_fixture';
import { lf } from './interactive';
import { ok, within } from './step_helpers';

const PRELUDE = `import { gmail } from adapters
import { henry_mail } from credentials

mail = connect gmail using henry_mail
`;

const PROGRAMS: Record<string, string> = {
  walk: `${PRELUDE}
function walk(run: <manual-[:Invocations]->>) {
  return { subjects: mail-[m:Messages WHERE List.includes(m.Labels, "INBOX")]->.Subject }
}

listen to manual-[:Invocations]-> fire walk
`,
  send: `${PRELUDE}
function send(run: <manual-[:Invocations]->>) {
  write mail-[:Messages]-> { To: ["rita@acme.example"], Subject: "Figures", Body: "Sent by a component." }
}

listen to manual-[:Invocations]-> fire send
`,
  draft: `${PRELUDE}
function draft(run: <manual-[:Invocations]->>) {
  write mail-[:Drafts]-> { To: ["rita@acme.example"], Subject: "Figures", Body: "Drafted by a component." }
}

listen to manual-[:Invocations]-> fire draft
`,
  inline: `${PRELUDE}
function inline(run: <manual-[:Invocations]->>) {
  write mail-[:Messages]-> { To: ["rita@acme.example"], Subject: "Notes", Body: "Attached inline.", Files: File.from("a,b\\n1,2\\n", "text") }
}

listen to manual-[:Invocations]-> fire inline
`,
  read_attachment: `${PRELUDE}
function read_attachment(run: <manual-[:Invocations]->>) {
  msg = only(mail-[m:Messages WHERE m.Subject == "Q3 figures"]->)
  if (msg == null) { fail("no message 'Q3 figures'") }
  pdf = first(msg-[a:Attachments]->)
  if (pdf == null) { fail("no attachment") }
  return { text: File.read(pdf.File) }
}

listen to manual-[:Invocations]-> fire read_attachment
`,
  forward_attachment: `${PRELUDE}
function forward_attachment(run: <manual-[:Invocations]->>) {
  msg = only(mail-[m:Messages WHERE m.Subject == "Q3 figures"]->)
  if (msg == null) { fail("no message 'Q3 figures'") }
  pdf = first(msg-[a:Attachments]->)
  if (pdf == null) { fail("no attachment") }
  write mail-[:Messages]-> { To: ["rita@acme.example"], Subject: "Fwd", Body: "See attached.", Files: pdf.File }
}

listen to manual-[:Invocations]-> fire forward_attachment
`,
  count_all: `${PRELUDE}
function count_all(run: <manual-[:Invocations]->>) {
  ones = mail-[m:Messages]-> {
    return 1
  }
  return { count: Number.sum(ones) }
}

listen to manual-[:Invocations]-> fire count_all
`,
  count_twenty: `${PRELUDE}
function count_twenty(run: <manual-[:Invocations]->>) {
  ones = mail-[m:Messages ORDER BY m.Date DESC LIMIT 20]-> {
    return 1
  }
  return { count: Number.sum(ones) }
}

listen to manual-[:Invocations]-> fire count_twenty
`,
  newest_hundred: `${PRELUDE}
function newest_hundred(run: <manual-[:Invocations]->>) {
  ones = mail-[m:Messages ORDER BY m.Date DESC LIMIT 100]-> {
    return 1
  }
  return { count: Number.sum(ones) }
}

listen to manual-[:Invocations]-> fire newest_hundred
`,
  got: `${PRELUDE}
function got(m: <mail-[:Messages]->>) {
  return { subject: m.Subject }
}

listen to mail-[m:Messages WHERE List.includes(m.Labels, "INBOX") AND m.Query == "from:acme"]-> fire got
`,
};

/** listen-fire run without blocking this process, which serves nothing: a step that never ends fails by name. */
async function run(dir: string, ...args: string[]): Promise<{ code: number; out: string }> {
  const running = lf(dir, args);
  try {
    return await within(args.join(' '), running.done);
  } catch (e) {
    running.stop();
    throw e;
  }
}

function isObject(value: unknown): value is object {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

interface Shown {
  status?: string;
  value?: unknown;
  writes: Array<[string | undefined, string | undefined, boolean | undefined]>;
}

function shownOf(json: unknown): Shown {
  const run = isObject(json) ? Reflect.get(json, 'run') : undefined;
  if (!isObject(run)) throw new Error(`no run in ${JSON.stringify(json)}`);
  const status = Reflect.get(run, 'status');
  const returned = Reflect.get(run, 'returned');
  const records = Reflect.get(run, 'writeRecords');
  const text = (value: unknown, key: string): string | undefined => {
    const member = isObject(value) ? Reflect.get(value, key) : undefined;
    return typeof member === 'string' ? member : undefined;
  };
  const committed = (value: unknown): boolean | undefined => {
    const member = isObject(value) ? Reflect.get(value, 'committed') : undefined;
    return typeof member === 'boolean' ? member : undefined;
  };
  return {
    ...(typeof status === 'string' ? { status } : {}),
    ...(isObject(returned) ? { value: Reflect.get(returned, 'value') } : {}),
    writes: Array.isArray(records) ? records.map((record: unknown): [string | undefined, string | undefined, boolean | undefined] => [text(record, 'recordType'), text(record, 'action'), committed(record)]) : [],
  };
}

/** The latest run of a movement, as `listen-fire runs show --json` gives it. */
async function shown(dir: string, movement: string): Promise<{ record: Shown; out: string }> {
  const runs = await ok('runs', lf(dir, ['runs']));
  const id = runs.trim().split('\n').find((line) => line.includes(`${movement}:${movement}`))?.split(' ')[0];
  assert.ok(id !== undefined, `no run of ${movement}:\n${runs}`);
  const out = await ok('runs show', lf(dir, ['runs', 'show', id, '--json']));
  return { record: shownOf(JSON.parse(out)), out };
}

function written(dir: string): void {
  for (const [name, text] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), text);
}

test('Gmail as a component: a walk, a send, and a poll that fires one run', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    const { dir } = await gmailProject(fake, 'gmail');
    assert.match(readFileSync(join(dir, 'externals/gmail/lf-external.yaml'), 'utf8'), /^component:/m, 'Gmail is installed as a component');
    written(dir);
    const checked = await run(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    await fake.message({ id: 'm-1', subject: 'Q3 figures', from: 'Rita <rita@acme.example>', bodyText: 'Attached.' });
    await fake.message({ id: 'm-2', subject: 'Hello', from: 'Ben <ben@other.example>', bodyText: 'Hi.' });
    const walked = await run(dir, 'run', 'walk');
    assert.equal(walked.code, 0, walked.out);
    const walk = await shown(dir, 'walk');
    assert.equal(walk.record.status, 'completed', walk.out);
    const subjects = isObject(walk.record.value) ? Reflect.get(walk.record.value, 'subjects') : undefined;
    assert.ok(Array.isArray(subjects) && subjects.length === 2 && subjects.includes('Q3 figures') && subjects.includes('Hello'), walk.out);

    const sent = await run(dir, 'run', 'send');
    assert.equal(sent.code, 0, sent.out);
    const send = await shown(dir, 'send');
    assert.equal(send.record.status, 'completed', send.out);
    assert.deepEqual(send.record.writes, [['gmail:message', 'create', true]], send.out);
    const held = await fake.state();
    assert.equal(held.outbox.length, 1, JSON.stringify(held.outbox));

    // The poll: armed from now, then one message that matches fires one run of the program.
    const armed = await run(dir, 'run', '--poll', 'got');
    assert.match(armed.out, /^gmail: got:got armed; it fires on changes from now$/m, armed.out);
    await fake.message({ id: 'm-3', subject: 'Your invoice', from: 'Rita <rita@acme.example>' });
    const fired = await run(dir, 'run', '--poll', 'got');
    assert.equal(fired.code, 0, fired.out);
    const runs = (await ok('runs', lf(dir, ['runs']))).trim().split('\n').filter((line) => line.includes('got:got'));
    assert.equal(runs.length, 1, runs.join('\n'));
    assert.deepEqual((await shown(dir, 'got')).record.value, { subject: 'Your invoice' });
  } finally {
    await fake.stop();
  }
});

test("a component's requests are counted by the host, one per request it sends", { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    const { dir } = await gmailProject(fake, 'gmail');
    written(dir);
    appendFileSync(join(dir, 'lf.yaml'), '\nmaxRunRequests: 4\n');
    // The walk sends one request for the list, one for each message and one for the mailbox's labels: two messages are four.
    await fake.message({ id: 'm-1', subject: 'Q3 figures', from: 'Rita <rita@acme.example>', bodyText: 'Attached.' });
    await fake.message({ id: 'm-2', subject: 'Hello', from: 'Ben <ben@other.example>', bodyText: 'Hi.' });
    const within = await run(dir, 'run', 'walk');
    assert.equal(within.code, 0, within.out);
    // A third message is a fifth request, which the host does not send.
    await fake.message({ id: 'm-3', subject: 'Your invoice', from: 'Rita <rita@acme.example>' });
    const past = await run(dir, 'run', 'walk');
    assert.notEqual(past.code, 0, past.out);
    assert.ok(
      past.out.includes('Run request limit reached: this run made 4 requests to outside systems, the most one run may make (lf.yaml\'s maxRunRequests). The next was to "@lf/gmail".'),
      past.out,
    );
  } finally {
    await fake.stop();
  }
});

/** A mailbox of 150 messages, which is more than the module's ceiling of 100. */
async function mailboxOf150(fake: Awaited<ReturnType<typeof fakeChannels>>): Promise<void> {
  for (let at = 0; at < 150; at += 1) await fake.message({ id: `m-${at}`, subject: `Message ${at}`, from: 'Rita <rita@acme.example>', bodyText: 'Hi.' });
}

test('a walk of Messages with no LIMIT fails by name past the ceiling', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    const { dir } = await gmailProject(fake, 'gmail');
    written(dir);
    await mailboxOf150(fake);
    const checked = await run(dir, 'check');
    assert.ok(checked.out.includes("MOV_WALK_CEILING") && checked.out.includes("Every run reads at most 100 records of 'Messages', the module's own ceiling"), checked.out);
    const walked = await run(dir, 'run', 'count_all');
    assert.notEqual(walked.code, 0, walked.out);
    assert.ok(walked.out.includes('MOVENG_WALK_CUT'), walked.out);
    assert.ok(walked.out.includes("The walk over 'Messages' stopped at"), walked.out);
    assert.ok(walked.out.includes("raise the module's ceiling setting"), walked.out);
  } finally {
    await fake.stop();
  }
});

test('search_ceiling 200 reads all 150', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    const { dir } = await gmailProject(fake, 'gmail', 'henry_mail', { search_ceiling: '200' });
    written(dir);
    await mailboxOf150(fake);
    const walked = await run(dir, 'run', 'count_all');
    assert.equal(walked.code, 0, walked.out);
    assert.deepEqual((await shown(dir, 'count_all')).record.value, { count: 150 });
  } finally {
    await fake.stop();
  }
});

test('LIMIT 20 reads 20 and passes', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    const { dir } = await gmailProject(fake, 'gmail');
    written(dir);
    await mailboxOf150(fake);
    const walked = await run(dir, 'run', 'count_twenty');
    assert.equal(walked.code, 0, walked.out);
    assert.deepEqual((await shown(dir, 'count_twenty')).record.value, { count: 20 });
  } finally {
    await fake.stop();
  }
});

test('the newest n messages of a mailbox with more than the ceiling: Gmail applies that order, so the walk passes', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    const { dir } = await gmailProject(fake, 'gmail');
    written(dir);
    await mailboxOf150(fake);
    const walked = await run(dir, 'run', 'newest_hundred');
    assert.equal(walked.code, 0, walked.out);
    assert.deepEqual((await shown(dir, 'newest_hundred')).record.value, { count: 100 });
  } finally {
    await fake.stop();
  }
});

test('a setting that cannot be read fails the call by name', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    const { dir } = await gmailProject(fake, 'gmail', 'henry_mail', { search_ceiling: 'lots' });
    written(dir);
    await fake.message({ id: 'm-1', subject: 'Hello', from: 'Ben <ben@other.example>', bodyText: 'Hi.' });
    const walked = await run(dir, 'run', 'count_all');
    assert.notEqual(walked.code, 0, walked.out);
    assert.ok(walked.out.includes('Gmail setting search_ceiling: a whole number from 1 to 500 (default 100), got "lots"'), walked.out);
  } finally {
    await fake.stop();
  }
});

test('Gmail as a component: a value that is not a whole number for an attachment setting fails the call, naming the setting', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    await fake.message({ id: 'm-att', subject: 'Q3 figures', from: 'Rita <rita@acme.example>', bodyText: 'Attached.', attachments: [{ filename: 'figures.csv', contentType: 'text/csv', content: 'a,b\n1,2\n' }] });
    for (const [setting, movement] of [['max_attachment_bytes', 'read_attachment'], ['max_attached_bytes', 'inline']] as const) {
      const { dir } = await gmailProject(fake, 'gmail', 'henry_mail', { [setting]: 'lots' });
      written(dir);
      const failed = await run(dir, 'run', movement);
      assert.notEqual(failed.code, 0, failed.out);
      assert.ok(failed.out.includes(`Gmail setting ${setting}: a whole number from 1 to`) && failed.out.includes('got "lots"'), failed.out);
    }
    assert.equal((await fake.state()).outbox.length, 0, 'nothing was sent');
  } finally {
    await fake.stop();
  }
});

test('Gmail as a component: a draft is kept unsent, signed in with drafts enabled', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    const { dir } = await gmailProject(fake, 'gmail_drafts');
    written(dir);
    const drafted = await run(dir, 'run', 'draft');
    assert.equal(drafted.code, 0, drafted.out);
    const draft = await shown(dir, 'draft');
    assert.equal(draft.record.status, 'completed', draft.out);
    assert.deepEqual(draft.record.writes, [['gmail:draft', 'create', true]], draft.out);
    const held = await fake.state();
    assert.equal(held.drafts.length, 1, JSON.stringify(held.drafts));
    assert.equal(held.outbox.length, 0, 'nothing was sent');
  } finally {
    await fake.stop();
  }
});

/** The bytes of the first attachment of a message the fake holds, as Gmail's own attachment endpoint serves them. */
async function attachmentOf(fake: Awaited<ReturnType<typeof fakeChannels>>, messageId: string): Promise<Buffer> {
  const answer = await fetch(`${fake.url}/gmail/v1/users/me/messages/${messageId}/attachments/${messageId}-att-1`);
  assert.equal(answer.status, 200, await answer.clone().text());
  const body: unknown = await answer.json();
  assert.ok(isObject(body) && typeof Reflect.get(body, 'data') === 'string', JSON.stringify(body));
  return Buffer.from(String(Reflect.get(body, 'data')), 'base64url');
}

async function sentId(fake: Awaited<ReturnType<typeof fakeChannels>>): Promise<string> {
  const { outbox } = await fake.state();
  assert.equal(outbox.length, 1, JSON.stringify(outbox));
  const first = outbox[0];
  const id = isObject(first) ? Reflect.get(first, 'id') : undefined;
  assert.equal(typeof id, 'string', JSON.stringify(first));
  return String(id);
}

test('Gmail as a component: an attachment is read into the file store, and a stored file is attached to a send', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    const { dir } = await gmailProject(fake, 'gmail');
    written(dir);
    await fake.message({ id: 'm-att', subject: 'Q3 figures', from: 'Rita <rita@acme.example>', bodyText: 'Attached.', attachments: [{ filename: 'figures.csv', contentType: 'text/csv', content: 'a,b\n1,2\n' }] });

    const read = await run(dir, 'run', 'read_attachment');
    assert.equal(read.code, 0, read.out);
    assert.deepEqual((await shown(dir, 'read_attachment')).record.value, { text: 'a,b\n1,2\n' });

    // A file a program makes from text is a stored file: it is attached to a send as its bytes.
    const made = await run(dir, 'run', 'inline');
    assert.equal(made.code, 0, made.out);
    assert.equal((await attachmentOf(fake, await sentId(fake))).toString('utf8'), 'a,b\n1,2\n');
  } finally {
    await fake.stop();
  }
});

test('Gmail as a component: an attachment of 2 MiB is read into the store and sent on as a new email with the same bytes', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    const { dir } = await gmailProject(fake, 'gmail');
    written(dir);
    const bytes = Buffer.alloc(2 * 1024 * 1024);
    for (let at = 0; at < bytes.length; at += 1) bytes[at] = (at * 31 + (at >> 8)) & 0xff;
    await fake.message({ id: 'm-att', subject: 'Q3 figures', from: 'Rita <rita@acme.example>', bodyText: 'Attached.', attachments: [{ filename: 'scan.bin', contentType: 'application/octet-stream', contentBase64: bytes.toString('base64') }] });

    const forwarded = await run(dir, 'run', 'forward_attachment');
    assert.equal(forwarded.code, 0, forwarded.out);
    const arrived = await attachmentOf(fake, await sentId(fake));
    assert.equal(arrived.length, bytes.length);
    assert.equal(createHash('sha256').update(arrived).digest('hex'), createHash('sha256').update(bytes).digest('hex'));
  } finally {
    await fake.stop();
  }
});

test('Gmail as a component: an attachment named outside ASCII is sent on with its whole name, in headers that are all 7 bit', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    const { dir } = await gmailProject(fake, 'gmail');
    written(dir);
    await fake.message({ id: 'm-att', subject: 'Q3 figures', from: 'Rita <rita@acme.example>', bodyText: 'Attached.', attachments: [{ filename: 'Rechnung März 請求書.csv', contentType: 'text/csv', content: 'a,b\n1,2\n' }] });

    // The fake refuses a message whose headers hold an 8 bit byte, so a send that arrives is a 7 bit one.
    const forwarded = await run(dir, 'run', 'forward_attachment');
    assert.equal(forwarded.code, 0, forwarded.out);
    const answer = await fetch(`${fake.url}/gmail/v1/users/me/messages/${await sentId(fake)}`);
    const sent: unknown = await answer.json();
    assert.ok(isObject(sent), JSON.stringify(sent));
    const payload = Reflect.get(sent, 'payload');
    const parts = isObject(payload) ? Reflect.get(payload, 'parts') : undefined;
    const names = Array.isArray(parts) ? parts.map((part) => (isObject(part) ? Reflect.get(part, 'filename') : undefined)).filter((name) => name !== '') : [];
    assert.deepEqual(names, ['Rechnung März 請求書.csv']);
  } finally {
    await fake.stop();
  }
});

test('Gmail as a component: each attachment setting refuses by its own name, and nothing is sent', { timeout: 5 * 60_000 }, async () => {
  const fake = await fakeChannels();
  try {
    await fake.message({ id: 'm-att', subject: 'Q3 figures', from: 'Rita <rita@acme.example>', bodyText: 'Attached.', attachments: [{ filename: 'figures.csv', contentType: 'text/csv', content: 'x'.repeat(500) }] });

    // 500 bytes are past what one attachment may be: a read refuses, and so does a forward, which reads first.
    const small = await gmailProject(fake, 'gmail', 'henry_mail', { max_attachment_bytes: '100', max_attached_bytes: '100' });
    written(small.dir);
    const read = await run(small.dir, 'run', 'read_attachment');
    assert.notEqual(read.code, 0, read.out);
    assert.match(read.out, /500 bytes, past the 100 bytes this module reads for one attachment \(the setting max_attachment_bytes\)/);
    const made = await run(small.dir, 'run', 'inline');
    assert.equal(made.code, 0, made.out);
    const forwardedPastRead = await run(small.dir, 'run', 'forward_attachment');
    assert.notEqual(forwardedPastRead.code, 0, forwardedPastRead.out);
    assert.match(forwardedPastRead.out, /\(the setting max_attachment_bytes\)/);
    assert.doesNotMatch(forwardedPastRead.out, /max_attached_bytes/);

    // 500 bytes may be read, and are past what one message may carry: the send refuses, naming the other setting.
    const narrow = await gmailProject(fake, 'gmail', 'henry_mail', { max_attachment_bytes: '1000', max_attached_bytes: '100' });
    written(narrow.dir);
    const forwarded = await run(narrow.dir, 'run', 'forward_attachment');
    assert.notEqual(forwarded.code, 0, forwarded.out);
    assert.match(forwarded.out, /the files attached to this message past the 100 bytes this module attaches to one message \(the setting max_attached_bytes\)/);
    assert.doesNotMatch(forwarded.out, /max_attachment_bytes/);
    assert.equal((await fake.state()).outbox.length, 1, 'only the small inline file was sent');
  } finally {
    await fake.stop();
  }
});
