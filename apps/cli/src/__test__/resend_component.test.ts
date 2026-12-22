// `@lf/resend` built as a WebAssembly component that declares files, through the built listen-fire, against a Resend
// stand-in on loopback (a made-up API key; no real Resend). A signed notification at the module's door starts a run
// whose record holds the message's files; the program reads each file's text, and the test compares its digest with
// the bytes the stand-in holds. Resend does not document the host of an attachment's download link, so the package
// declares that it may reach any host: the stand-in serves the link on its own origin (the API base address), which a
// component may reach over plain http because the install was lent that origin.
//
// Build the component first: corepack pnpm --filter @listen-fire/resend build:component

import './no_module_process';

import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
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
import { svixSignature } from '../../../../modules/resend/svix';

const MODULE = resolve(__dirname, '../../../../modules/resend');
const WASM_PATH = join(MODULE, 'dist/resend.wasm');
const KEY = 're_component_test_key';
const SECRET = `whsec_${Buffer.from('resend-component-secret').toString('base64')}`;

/** What the module's package says it may reach, and why. */
function declaredReason(): string {
  const parsed: unknown = JSON.parse(readFileSync(join(MODULE, 'package.json'), 'utf8'));
  const block = typeof parsed === 'object' && parsed !== null ? Reflect.get(parsed, 'lf') : undefined;
  const reason = typeof block === 'object' && block !== null ? Reflect.get(block, 'reachesAnyHost') : undefined;
  assert.equal(typeof reason, 'string', 'modules/resend/package.json declares lf.reachesAnyHost');
  return String(reason);
}

const PROGRAM = `inbox = connect \`@lf/resend\` using mail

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
  id: string;
  filename: string;
  bytes: Buffer;
  /** The link the listing gives; the stand-in's own address for the file when absent. */
  link?: string;
  /** What the stand-in answers the download with, when not the bytes. */
  status?: number;
}

interface Asked {
  path: string;
  authorization: string | undefined;
}

interface StandIn {
  url: string;
  asked: Asked[];
  hold(email: string, attachments: Held[], key: string): void;
  stop(): Promise<void>;
}

async function resendStandIn(): Promise<StandIn> {
  const emails = new Map<string, { key: string; attachments: Held[] }>();
  const asked: Asked[] = [];
  let origin = '';
  const handle = (request: IncomingMessage, response: ServerResponse): void => {
    const url = new URL(request.url ?? '/', 'http://stand-in');
    asked.push({ path: `${url.pathname}${url.search}`, authorization: request.headers.authorization });
    const json = (value: unknown) => response.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(value));
    const parts = url.pathname.split('/').filter((part) => part !== '');
    if (parts[0] === 'emails' && parts[1] === 'receiving' && parts[2] !== undefined) {
      const held = emails.get(parts[2]);
      if (held === undefined) {
        response.writeHead(404).end();
        return;
      }
      if (parts[3] === 'attachments') {
        json({
          data: held.attachments.map((a) => ({ id: a.id, filename: a.filename, content_type: 'text/plain', size: a.bytes.length, download_url: a.link ?? `${origin}/dl/${parts[2]}/${a.id}` })),
          has_more: false,
        });
        return;
      }
      json({
        id: parts[2],
        from: 'Ada <ada@example.com>',
        to: [`inbox+${held.key}@acme.test`],
        subject: `Mail ${parts[2]}`,
        text: 'See the files.',
        message_id: `<${parts[2]}@example.com>`,
        attachments: held.attachments.map((a) => ({ id: a.id, filename: a.filename, content_type: 'text/plain', size: a.bytes.length })),
      });
      return;
    }
    if (parts[0] === 'dl' && parts[1] !== undefined && parts[2] !== undefined) {
      const file = emails.get(parts[1])?.attachments.find((a) => a.id === parts[2]);
      if (file === undefined) {
        response.writeHead(404).end();
        return;
      }
      if (file.status !== undefined) {
        response.writeHead(file.status).end();
        return;
      }
      response.writeHead(200, { 'content-type': 'text/plain', 'content-length': String(file.bytes.length) }).end(file.bytes);
      return;
    }
    response.writeHead(404).end();
  };
  const server: Server = createServer(handle);
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the stand-in did not listen on a port');
  origin = `http://127.0.0.1:${address.port}`;
  return {
    url: origin,
    asked,
    hold: (email, attachments, key) => void emails.set(email, { key, attachments }),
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

/** A project with `@lf/resend` connected as its component, lent the stand-in's origin, with the made-up API key. */
async function connected(stand: StandIn): Promise<string> {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: corepack pnpm --filter @listen-fire/resend build:component`);
  const dir = join(mkdtempSync(join(tmpdir(), 'lf-resend-component-')), 'proj');
  assert.equal(lfSync(join(dir, '..'), 'init', 'proj').code, 0);
  await ok(lf(dir, ['connect', '@lf/resend', '--yes', '--webhook-secret', SECRET, '--base-url', stand.url]));
  assert.match(readFileSync(join(dir, 'externals/resend/lf-external.yaml'), 'utf8'), /^component:/m, 'Resend is installed as a component');
  await ok(lf(dir, ['credential', 'add', '--module', 'resend', 'mail'], { answers: [KEY, stand.url] }));
  const secrets = join(dir, '.lf/secrets.yaml');
  writeFileSync(secrets, readFileSync(secrets, 'utf8').replace(/^mail:\n/m, `mail:\n  webhook_secret: ${SECRET}\n`));
  writeFileSync(join(dir, 'movements/intake.mvt'), PROGRAM);
  return dir;
}

async function notify(door: string, emailId: string, signing: { secret?: string } = {}): Promise<{ status: number; text: string }> {
  const body = JSON.stringify({ type: 'email.received', created_at: new Date().toISOString(), data: { email_id: emailId } });
  const id = `msg_${emailId}`;
  const timestamp = String(Math.floor(Date.now() / 1000));
  const signature = svixSignature({ secret: signing.secret ?? SECRET, id, timestamp, body });
  const answer = await fetch(door, {
    method: 'POST',
    headers: { 'content-type': 'application/json', 'svix-id': id, 'svix-timestamp': timestamp, 'svix-signature': `v1,${signature}` },
    body,
  });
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

test('Resend as a component: a signed notification starts a run holding the message’s files, whole by digest; the key goes to the API and never to a download link; a bad signature runs nothing', { timeout: 10 * 60_000 }, async () => {
  const stand = await resendStandIn();
  closing.push(() => stand.stop());
  const a = text('alpha', 30_000);
  const b = text('bravo', 1_234);
  stand.hold('em_note', [], 'note');
  stand.hold('em_first', [{ id: 'att_a', filename: 'a.txt', bytes: a }], 'first');
  stand.hold('em_both', [{ id: 'att_a', filename: 'a.txt', bytes: a }, { id: 'att_b', filename: 'b.txt', bytes: b }], 'both');
  const dir = await connected(stand);
  const checked = lfSync(dir, 'check');
  assert.equal(checked.code, 0, checked.out);

  const serving = await served(dir);
  try {
    const door = (await serving.waitFor(/^resend mail: /)).replace(/^resend mail: /, '');
    const finished = () => serving.lines.filter((line) => /^run \S+ \S+ (completed|failed)/.test(line));
    let runs = 0;
    for (const email of ['em_note', 'em_first', 'em_both']) {
      const delivered = await notify(door, email);
      assert.equal(delivered.status, 202, delivered.text);
      runs += 1;
      await until(() => finished().length === runs, serving.lines);
    }
    // A notification signed with another secret is refused and runs nothing.
    const forged = await notify(door, 'em_note', { secret: `whsec_${Buffer.from('another-secret').toString('base64')}` });
    assert.equal(forged.status, 406, forged.text);
    await new Promise((done) => setTimeout(done, 500));
    assert.equal(finished().length, 3, serving.lines.join('\n'));
  } finally {
    await serving.stop();
  }

  const shown = records(dir);
  assert.ok(shown.every((record) => /"status":"completed"/.test(record)), shown.join('\n'));
  const values = shown.map(returnedOf);
  assert.ok(values.some((value) => value === 'subject: Mail em_note'), JSON.stringify(values));
  const one = values.find((value) => typeof value === 'object' && value !== null && Reflect.get(value, 'name') === 'a.txt');
  assert.equal(sha(String(typeof one === 'object' && one !== null ? Reflect.get(one, 'text') : '')), sha(a), 'one file read back whole');
  const two = values.find((value) => typeof value === 'object' && value !== null && Reflect.has(value, 'b'));
  assert.equal(sha(String(typeof two === 'object' && two !== null ? Reflect.get(two, 'a') : '')), sha(a), 'the first of two files read back whole');
  assert.equal(sha(String(typeof two === 'object' && two !== null ? Reflect.get(two, 'b') : '')), sha(b), 'the second of two files read back whole');

  // The listing is asked for with the key; a download link is asked for with no credential at all.
  const downloads = stand.asked.filter((request) => request.path.startsWith('/dl/'));
  assert.ok(downloads.length >= 3, JSON.stringify(stand.asked));
  for (const request of downloads) assert.equal(request.authorization, undefined, `the download ${request.path} carried an authorization header`);
  const listings = stand.asked.filter((request) => request.path.includes('/attachments'));
  assert.ok(listings.length >= 3 && listings.every((request) => request.authorization === `Bearer ${KEY}`), JSON.stringify(listings));
  assert.ok(!stand.asked.some((request) => request.path.startsWith('/dl/') && request.path.includes(KEY)));
});

test('Resend as a component: a download link that answers 404 and one that is not https fail the run naming the attachment, and the key is in no text', { timeout: 10 * 60_000 }, async () => {
  const stand = await resendStandIn();
  closing.push(() => stand.stop());
  stand.hold('em_gone', [{ id: 'att_a', filename: 'a.txt', bytes: Buffer.from('x'), status: 404 }], 'first');
  stand.hold('em_plain', [{ id: 'att_a', filename: 'a.txt', bytes: Buffer.from('x'), link: 'http://files.example/a.txt?sig=SIGNED' }], 'first');
  const dir = await connected(stand);

  const serving = await served(dir);
  try {
    const door = (await serving.waitFor(/^resend mail: /)).replace(/^resend mail: /, '');
    const finished = () => serving.lines.filter((line) => /^run \S+ \S+ (completed|failed)/.test(line));
    let runs = 0;
    for (const email of ['em_gone', 'em_plain']) {
      assert.equal((await notify(door, email)).status, 202);
      runs += 1;
      await until(() => finished().length === runs, serving.lines);
    }
    const shown = records(dir);
    assert.ok(shown.every((record) => /"status":"failed"/.test(record)), shown.join('\n'));
    const said = [...shown, ...serving.lines].join('\n');
    assert.match(said, /resend: the download of Resend attachment att_a of email em_gone from 127\.0\.0\.1:\d+ failed \(status 404\)\./, said);
    assert.match(said, /resend: Resend attachment att_a of email em_plain has a download link on http:\/\/files\.example that is not https/, said);
    assert.ok(!said.includes(KEY), 'the API key is in a text');
    assert.ok(!said.includes('SIGNED'), 'the link’s query is in a text');
    assert.ok(!stand.asked.some((request) => request.path.includes('files.example')), 'a request went to the link that is not https');
  } finally {
    await serving.stop();
  }
});

test('listen-fire add shows that Resend may reach any host, and why, before anything is fetched', { skip: SKIP_WITHOUT_PYTHON }, async () => {
  const reason = declaredReason();
  const list = await startFakeModulesList();
  const registry = await startFakeRegistry();
  closing.push(() => list.close(), () => registry.close());
  const parent = mkdtempSync(join(tmpdir(), 'lf-resend-add-'));
  assert.equal(lfSync(parent, 'init', 'proj').code, 0);
  const dir = join(parent, 'proj');
  list.put('@lf/resend', { ...entryFor(registry, '@lf/resend', ['api.resend.com']), reachesAnyHost: reason });
  const digest = registry.push('listen-fire/modules/resend', '1.0.0', {
    manifest: { name: '@lf/resend', version: '1.0.0', protocol: 2, protocolMinor: 0, runs: 'component', reaches: ['api.resend.com'], reachesAnyHost: reason },
    wasm: Buffer.from('\0asm resend component bytes'),
  });
  list.listVersion('@lf/resend', '1.0.0', digest);
  const child = spawn('python3', ['-c', ON_A_TERMINAL, lfBinary(), 'add', '@lf/resend', '--dir', dir], { env: { ...process.env, LF_MODULES_LIST: list.base, LF_CACHE_DIR: join(parent, 'cache') } });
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
