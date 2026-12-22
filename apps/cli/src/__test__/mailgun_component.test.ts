// `@lf/mailgun` built as a WebAssembly component that declares files, through the built listen-fire, against a Mailgun
// stand-in on loopback (a made-up signing key and API key; no real Mailgun). A signed form post at the module's door
// starts a run whose record holds the message's files; the program reads each file's text, and the test compares its
// digest with the bytes the stand-in holds. Mailgun's storage hosts differ by region, so the package declares that it
// may reach any host; the key goes only to an https mailgun.net host or to the origin the install was lent (here the
// stand-in), which a component may reach over plain http.
//
// Build the component first: corepack pnpm --filter @listen-fire/mailgun build:component

import './no_module_process';

import assert from 'node:assert/strict';
import { createHash, createHmac } from 'node:crypto';
import { spawn } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { until } from './attio_fixture';
import { lf as lfSync, served } from './example';
import { entryFor, startFakeModulesList } from './fake_modules_list';
import { startFakeRegistry } from './fake_registry';
import { lf, ok } from './interactive';
import { lfBinary } from './lf_bin';
import { ON_A_TERMINAL, SKIP_WITHOUT_PYTHON } from './on_a_terminal';

const MODULE = resolve(__dirname, '../../../../modules/mailgun');
const WASM_PATH = join(MODULE, 'dist/mailgun.wasm');
const KEY = 'key-component-test-0123456789';
const SIGNING_KEY = 'mailgun-component-signing-key';
const DOMAIN = 'example.com';
const AUTHORIZATION = `Basic ${Buffer.from(`api:${KEY}`).toString('base64')}`;

/** What the module's package says it may reach, and why. */
function declaredReason(): string {
  const parsed: unknown = JSON.parse(readFileSync(join(MODULE, 'package.json'), 'utf8'));
  const block = typeof parsed === 'object' && parsed !== null ? Reflect.get(parsed, 'lf') : undefined;
  const reason = typeof block === 'object' && block !== null ? Reflect.get(block, 'reachesAnyHost') : undefined;
  assert.equal(typeof reason, 'string', 'modules/mailgun/package.json declares lf.reachesAnyHost');
  return String(reason);
}

const PROGRAM = `inbox = connect \`@lf/mailgun\` using mail

function note(m: <inbox-[:Emails]->>) {
  return "subject: \${m.Subject}"
}

function single(m: <inbox-[:Emails]->>) {
  a = only(m-[x:Attachments WHERE x.Name == "a.txt"]->)
  if (a == null) { fail("no a.txt") }
  return { name: a.Name, text: File.read(a.File) }
}

function both(m: <inbox-[:Emails]->>) {
  a = only(m-[x:Attachments WHERE x.Name == "a.txt"]->)
  b = only(m-[y:Attachments WHERE y.Name == "b.txt"]->)
  if (a == null || b == null) { fail("a file is missing") }
  return { a: File.read(a.File), b: File.read(b.File) }
}

listen to inbox-[e:Emails WHERE e.Key == "note"]-> fire note
listen to inbox-[e:Emails WHERE e.Key == "first"]-> fire single
listen to inbox-[e:Emails WHERE e.Key == "both"]-> fire both
`;

interface Held {
  name: string;
  bytes: Buffer;
  /** What the stand-in answers the download with, when not the bytes. */
  status?: number;
  /** The address the post lists for the file, when not the stand-in's own storage path. */
  link?: string;
}

interface Asked {
  path: string;
  authorization: string | undefined;
}

interface StandIn {
  url: string;
  asked: Asked[];
  stop(): Promise<void>;
}

/** A Mailgun storage stand-in: `/v3/domains/<domain>/messages/<id>/attachments/<n>` answers the bytes to the made-up key's Basic auth, and refuses a request without it. */
async function mailgunStandIn(held: Map<string, Held[]>): Promise<StandIn> {
  const asked: Asked[] = [];
  const server: Server = createServer((request: IncomingMessage, response: ServerResponse) => {
    const url = new URL(request.url ?? '/', 'http://stand-in');
    asked.push({ path: `${url.pathname}${url.search}`, authorization: request.headers.authorization });
    const parts = url.pathname.split('/').filter((part) => part !== '');
    const file = parts[0] === 'v3' && parts[1] === 'domains' && parts[3] === 'messages' && parts[5] === 'attachments' ? held.get(parts[4] ?? '')?.[Number(parts[6])] : undefined;
    if (request.headers.authorization !== AUTHORIZATION) {
      response.writeHead(401).end();
      return;
    }
    if (file === undefined) {
      response.writeHead(404).end();
      return;
    }
    if (file.status !== undefined) {
      response.writeHead(file.status, file.status >= 300 && file.status < 400 ? { location: 'http://127.0.0.1:1/elsewhere' } : {}).end();
      return;
    }
    response.writeHead(200, { 'content-type': 'text/plain', 'content-length': String(file.bytes.length) }).end(file.bytes);
  });
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the stand-in did not listen on a port');
  return {
    url: `http://127.0.0.1:${address.port}`,
    asked,
    stop: () => new Promise<void>((closed) => (server.closeAllConnections(), server.close(() => closed()))),
  };
}

const sha = (bytes: Buffer | string) => createHash('sha256').update(bytes).digest('hex');

/** Deterministic text of `size` bytes, different for each `seed`. */
function text(seed: string, size: number): Buffer {
  let out = '';
  for (let n = 0; out.length < size; n += 1) out += `${seed} line ${n} ${sha(`${seed}${n}`).slice(0, 12)}\n`;
  return Buffer.from(out.slice(0, size));
}

/** A project with `@lf/mailgun` connected as its component, lent the stand-in's origin, with the made-up API key and sending domain. */
async function connected(stand: StandIn): Promise<string> {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: corepack pnpm --filter @listen-fire/mailgun build:component`);
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-mailgun-component-')), 'proj');
  assert.equal(lfSync(join(dir, '..'), 'init', 'proj').code, 0);
  await ok(lf(dir, ['connect', '@lf/mailgun', '--yes', '--webhook-secret', SIGNING_KEY, '--base-url', stand.url]));
  assert.match(readFileSync(join(dir, 'externals/mailgun/lf-external.yaml'), 'utf8'), /^component:/m, 'Mailgun is installed as a component');
  await ok(lf(dir, ['credential', 'add', '--module', 'mailgun', 'mail'], { answers: [KEY, DOMAIN] }));
  const secrets = join(dir, '.lf/secrets.yaml');
  writeFileSync(secrets, readFileSync(secrets, 'utf8').replace(/^mail:\n/m, `mail:\n  webhook_secret: ${SIGNING_KEY}\n`));
  writeFileSync(join(dir, 'movements/intake.mvt'), PROGRAM);
  return dir;
}

interface Post {
  /** The box key after the plus sign of the address. */
  key: string;
  id: string;
  /** Where each attachment is stored, as Mailgun lists them. */
  files: Array<{ name: string; url: string }>;
  signedSecondsAgo?: number;
  secret?: string;
}

/** One message posted to the door as Mailgun's store route signs and posts it. */
async function post(door: string, input: Post): Promise<{ status: number; text: string }> {
  const timestamp = String(Math.floor(Date.now() / 1000) - (input.signedSecondsAgo ?? 0));
  const token = `tok-${input.id}`;
  const signature = createHmac('sha256', input.secret ?? SIGNING_KEY).update(timestamp + token).digest('hex');
  const form = new URLSearchParams({
    sender: 'ada@example.com',
    recipient: `inbox+${input.key}@acme.test`,
    To: `inbox+${input.key}@acme.test`,
    subject: `Mail ${input.id}`,
    'body-plain': 'See the files.',
    'Message-Id': `<${input.id}@example.com>`,
    attachments: JSON.stringify(input.files.map((file) => ({ url: file.url, name: file.name, 'content-type': 'text/plain', size: 1 }))),
    timestamp,
    token,
    signature,
  });
  const answer = await fetch(door, { method: 'POST', headers: { 'content-type': 'application/x-www-form-urlencoded' }, body: form.toString() });
  return { status: answer.status, text: await answer.text() };
}

/** Every run's record, as `listen-fire runs show --json` gives it. */
function records(dir: string): string[] {
  const listed: unknown = JSON.parse(lfSync(dir, 'runs', '--json').out);
  const runs = typeof listed === 'object' && listed !== null ? Reflect.get(listed, 'runs') : undefined;
  assert.ok(Array.isArray(runs), JSON.stringify(listed));
  return runs.map((run: unknown) => lfSync(dir, 'runs', 'show', String(typeof run === 'object' && run !== null ? Reflect.get(run, 'runId') : ''), '--json').out);
}

function returnedOf(record: string): unknown {
  const parsed: unknown = JSON.parse(record);
  const run = typeof parsed === 'object' && parsed !== null ? Reflect.get(parsed, 'run') : undefined;
  const returned = typeof run === 'object' && run !== null ? Reflect.get(run, 'returned') : undefined;
  return typeof returned === 'object' && returned !== null ? Reflect.get(returned, 'value') : undefined;
}

const closing: Array<() => Promise<void>> = [];
after(async () => {
  await Promise.all(closing.map((close) => close()));
});

const storage = (origin: string, id: string, n: number) => `${origin}/v3/domains/${DOMAIN}/messages/${id}/attachments/${n}`;

test('Mailgun as a component: a signed form post starts a run holding the message’s files, whole by digest; the key goes to the storage link; a bad signature and an old one run nothing', { timeout: 10 * 60_000 }, async () => {
  const held = new Map<string, Held[]>();
  const stand = await mailgunStandIn(held);
  closing.push(() => stand.stop());
  const a = text('alpha', 30_000);
  const b = text('bravo', 1_234);
  held.set('em_first', [{ name: 'a.txt', bytes: a }]);
  held.set('em_both', [{ name: 'a.txt', bytes: a }, { name: 'b.txt', bytes: b }]);
  const dir = await connected(stand);
  const checked = lfSync(dir, 'check');
  assert.equal(checked.code, 0, checked.out);

  const serving = await served(dir);
  try {
    const door = (await serving.waitFor(/^mailgun mail: /)).replace(/^mailgun mail: /, '');
    const finished = () => serving.lines.filter((line) => /^run \S+ \S+ (completed|failed)/.test(line));
    let runs = 0;
    const deliver = async (input: Post) => {
      const delivered = await post(door, input);
      assert.equal(delivered.status, 202, delivered.text);
      runs += 1;
      await until(() => finished().length === runs, serving.lines);
    };
    await deliver({ key: 'note', id: 'em_note', files: [] });
    await deliver({ key: 'first', id: 'em_first', files: [{ name: 'a.txt', url: storage(stand.url, 'em_first', 0) }] });
    await deliver({ key: 'both', id: 'em_both', files: [{ name: 'a.txt', url: storage(stand.url, 'em_both', 0) }, { name: 'b.txt', url: storage(stand.url, 'em_both', 1) }] });

    // A post signed with another key is refused and runs nothing.
    const forged = await post(door, { key: 'note', id: 'em_forged', files: [], secret: 'another-signing-key' });
    assert.equal(forged.status, 406, forged.text);
    // A post signed 16 minutes ago is refused by its age, and the text says the age and the limit.
    const old = await post(door, { key: 'note', id: 'em_old', files: [], signedSecondsAgo: 16 * 60 });
    assert.equal(old.status, 406, old.text);
    assert.match(old.text, /made 96\d seconds ago, and the limit is 300 seconds/);
    await new Promise((done) => setTimeout(done, 500));
    assert.equal(finished().length, 3, serving.lines.join('\n'));
  } finally {
    await serving.stop();
  }

  const shown = records(dir);
  assert.equal(shown.length, 3, shown.join('\n'));
  assert.ok(shown.every((record) => /"status":"completed"/.test(record)), shown.join('\n'));
  const values = shown.map(returnedOf);
  assert.ok(values.some((value) => value === 'subject: Mail em_note'), JSON.stringify(values));
  const one = values.find((value) => typeof value === 'object' && value !== null && Reflect.get(value, 'name') === 'a.txt');
  assert.equal(sha(String(typeof one === 'object' && one !== null ? Reflect.get(one, 'text') : '')), sha(a), 'one file read back whole');
  const two = values.find((value) => typeof value === 'object' && value !== null && Reflect.has(value, 'b'));
  assert.equal(sha(String(typeof two === 'object' && two !== null ? Reflect.get(two, 'a') : '')), sha(a), 'the first of two files read back whole');
  assert.equal(sha(String(typeof two === 'object' && two !== null ? Reflect.get(two, 'b') : '')), sha(b), 'the second of two files read back whole');

  assert.ok(stand.asked.length >= 3, JSON.stringify(stand.asked));
  for (const request of stand.asked) assert.equal(request.authorization, AUTHORIZATION, `${request.path} was asked for without the key`);
});

test('Mailgun as a component: a post delivered twice starts one run; a link on another host is refused before any request and the key goes to no other host', { timeout: 10 * 60_000 }, async () => {
  const held = new Map<string, Held[]>([['em_first', [{ name: 'a.txt', bytes: Buffer.from('once') }]]]);
  const stand = await mailgunStandIn(held);
  const elsewhere = await mailgunStandIn(new Map([['em_other', [{ name: 'a.txt', bytes: Buffer.from('x') }]]]));
  closing.push(() => stand.stop(), () => elsewhere.stop());
  const dir = await connected(stand);

  const serving = await served(dir);
  try {
    const door = (await serving.waitFor(/^mailgun mail: /)).replace(/^mailgun mail: /, '');
    const finished = () => serving.lines.filter((line) => /^run \S+ \S+ (completed|failed)/.test(line));
    const same: Post = { key: 'first', id: 'em_first', files: [{ name: 'a.txt', url: storage(stand.url, 'em_first', 0) }] };
    assert.equal((await post(door, same)).status, 202);
    await until(() => finished().length === 1, serving.lines);
    // The same signed post again, inside the age limit: the email's own id makes it the same record.
    const again = await post(door, same);
    await new Promise((done) => setTimeout(done, 1000));
    const runsAfterTwice = finished().length;
    // A link on a host the key does not belong to: the run fails by name and that host is never asked.
    assert.equal((await post(door, { key: 'first', id: 'em_other', files: [{ name: 'a.txt', url: storage(elsewhere.url, 'em_other', 0) }] })).status, 202);
    await until(() => finished().length === runsAfterTwice + 1, serving.lines);
    const said = [...records(dir), ...serving.lines].join('\n');
    assert.equal(runsAfterTwice, 1, `a second delivery (answered ${again.status}) made a second run: ${serving.lines.join('\n')}`);
    assert.match(said, /not one its owner mailgun issued/, said);
    assert.deepEqual(elsewhere.asked, [], 'a request went to the other host');
    assert.ok(!said.includes(KEY), 'the API key is in a text');
  } finally {
    await serving.stop();
  }
});

test('Mailgun as a component: a link that answers 404, one that redirects and one that is not https fail the run naming the attachment, and the key is in no text', { timeout: 10 * 60_000 }, async () => {
  const held = new Map<string, Held[]>([
    ['em_gone', [{ name: 'a.txt', bytes: Buffer.from('x'), status: 404 }]],
    ['em_moved', [{ name: 'a.txt', bytes: Buffer.from('x'), status: 302 }]],
  ]);
  const stand = await mailgunStandIn(held);
  closing.push(() => stand.stop());
  const dir = await connected(stand);

  const serving = await served(dir);
  try {
    const door = (await serving.waitFor(/^mailgun mail: /)).replace(/^mailgun mail: /, '');
    const finished = () => serving.lines.filter((line) => /^run \S+ \S+ (completed|failed)/.test(line));
    let runs = 0;
    const plain = `http://storage-eu.api.mailgun.net/v3/domains/${DOMAIN}/messages/em_plain/attachments/0?sig=SIGNED`;
    for (const [id, url] of [['em_gone', storage(stand.url, 'em_gone', 0)], ['em_moved', storage(stand.url, 'em_moved', 0)], ['em_plain', plain]] as const) {
      assert.equal((await post(door, { key: 'first', id, files: [{ name: 'a.txt', url }] })).status, 202);
      runs += 1;
      await until(() => finished().length === runs, serving.lines);
    }
    const shown = records(dir);
    assert.ok(shown.every((record) => /"status":"failed"/.test(record)), shown.join('\n'));
    const said = [...shown, ...serving.lines].join('\n');
    assert.match(said, /mailgun: the download of the attachment at 127\.0\.0\.1:\d+\/v3\/domains\/example\.com\/messages\/em_gone\/attachments\/0 failed \(status 404\)\./, said);
    assert.match(said, /mailgun: the download of the attachment at 127\.0\.0\.1:\d+\/v3\/domains\/example\.com\/messages\/em_moved\/attachments\/0 answered 302, a redirect this module does not follow\./, said);
    assert.match(said, /mailgun: the attachment at storage-eu\.api\.mailgun\.net\/v3\/domains\/example\.com\/messages\/em_plain\/attachments\/0 has a link that is not https/, said);
    assert.ok(!said.includes(KEY), 'the API key is in a text');
    // The posted record keeps the link as Mailgun gave it; what the module says of it carries no query.
    assert.ok(!(said.match(/mailgun: [^"\\\n]*/g) ?? []).some((sentence) => sentence.includes('SIGNED')), 'the link’s query is in a text the module wrote');
  } finally {
    await serving.stop();
  }
});

test('listen-fire add shows that Mailgun may reach any host, and why, before anything is fetched', { skip: SKIP_WITHOUT_PYTHON }, async () => {
  const reason = declaredReason();
  const list = await startFakeModulesList();
  const registry = await startFakeRegistry();
  closing.push(() => list.close(), () => registry.close());
  const parent = mkdtempSync(join(tmpdir(), 'lf-mailgun-add-'));
  assert.equal(lfSync(parent, 'init', 'proj').code, 0);
  const dir = join(parent, 'proj');
  list.put('@lf/mailgun', { ...entryFor(registry, '@lf/mailgun', []), reachesAnyHost: reason });
  const digest = registry.push('listen-fire/modules/mailgun', '1.0.0', {
    manifest: { name: '@lf/mailgun', version: '1.0.0', protocol: 2, protocolMinor: 0, runs: 'component', reaches: [], reachesAnyHost: reason },
    wasm: Buffer.from('\0asm mailgun component bytes'),
  });
  list.listVersion('@lf/mailgun', '1.0.0', digest);
  const child = spawn('python3', ['-c', ON_A_TERMINAL, lfBinary(), 'add', '@lf/mailgun', '--dir', dir], { env: { ...process.env, LF_MODULES_LIST: list.base, LF_CACHE_DIR: join(parent, 'cache') } });
  let out = '';
  child.stdout.on('data', (c) => (out += c));
  child.stderr.on('data', (c) => (out += c));
  child.stdin.end('n\n');
  const code = await new Promise<number>((done) => child.on('close', (c) => done(c ?? -1)));
  assert.equal(code, 1, out);
  assert.ok(out.split(/\r?\n/).includes(`It may send requests to any host. The module says why: "${reason}"`), out);
  assert.match(out, /Nothing was added\./);
  assert.ok(!registry.requests.some((r) => r.path.includes('/blobs/')), 'no file was fetched');
});
