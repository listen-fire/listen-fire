// A module that checks its own inbound requests, run as a built
// WebAssembly component (no `Buffer`, no `crypto`): the fixture
// `fixtures/inbounder` reads each request with `inboundRequest`, verifies its
// Stripe signature, and replies with what it read. It is built with the kit's
// own component build and loaded with the kit's own loader.

import { execFile } from 'node:child_process';
import { createHmac } from 'node:crypto';
import path from 'node:path';
import { promisify } from 'node:util';

import { PROTOCOL_VERSION } from 'engine-contracts';

import { loadComponent } from '../component_host';
import { moduleContext, noCredential, refusingFiles, refusingKv } from '../in_process';

jest.setTimeout(180_000);

const quiet = () => undefined;
const ctx = moduleContext({
  tenant: 't',
  credential: noCredential('no credential here'),
  log: { debug: quiet, info: quiet, warn: quiet, error: quiet },
  files: refusingFiles('no files here'),
  kv: refusingKv('no kv here'),
  validateResults: true,
});

const SECRET = 'whsec_café_日本語';
const BODY = '{"id":"evt_1","note":"café 日本語 🔥"}';
const now = () => Math.floor(Date.now() / 1000);
const signature = (body: Uint8Array | string, at = now(), secret = SECRET) =>
  `t=${at},v1=${createHmac('sha256', secret).update(`${at}.`).update(body).digest('hex')}`;

interface Sent {
  path?: string;
  method?: string;
  query?: string;
  headers?: Record<string, string>;
  /** What goes in the envelope's `body`; by default the base64 of `bytes`. */
  body?: string;
  secret?: string | null;
}

let component: Awaited<ReturnType<typeof loadComponent>>;

async function check(bytes: Uint8Array | string, sent: Sent = {}): Promise<Record<string, unknown>> {
  const buffer = typeof bytes === 'string' ? Buffer.from(bytes) : Buffer.from(bytes);
  const params = {
    request: {
      method: sent.method ?? 'POST',
      path: sent.path ?? '/hooks/inbounder/acme',
      query: sent.query ?? '',
      headers: sent.headers ?? { 'stripe-signature': signature(buffer) },
      body: sent.body ?? buffer.toString('base64'),
    },
    ...(sent.secret === null ? {} : { secret: sent.secret ?? SECRET }),
  };
  const envelope = { protocolVersion: PROTOCOL_VERSION, cacheScopeId: 's', method: 'checkInbound', params };
  const answer = JSON.parse(await component.call(ctx, { envelope, method: 'checkInbound' }));
  if (answer.ok !== true) throw new Error(`the component refused: ${JSON.stringify(answer)}`);
  return answer.result;
}

beforeAll(async () => {
  // Built in a child process: the build is an ES module, which jest does not load.
  const { stdout } = await promisify(execFile)(process.execPath, [path.join(__dirname, 'fixtures/inbounder/build.mjs')]);
  const built: { path: string; bytes: number } = JSON.parse(stdout);
  console.log(`inbounder.wasm: ${built.bytes} bytes`);
  component = await loadComponent(built.path);
});

test('a signed request is accepted, and the reply carries its status and what the module read', async () => {
  const answer = await check(BODY, { query: 'a=1&a=2&b=%C3%A9' });
  expect(answer).toEqual({
    outcome: 'reply',
    status: 202,
    json: { method: 'POST', length: Buffer.byteLength(BODY), text: BODY, body: JSON.parse(BODY), form: { '{"id":"evt_1","note":"café 日本語 🔥"}': '' }, query: { a: '1', b: 'é' } },
  });
});

test('a form body is read as a form, and a body that is not JSON as no JSON', async () => {
  const form = 'name=Zo%C3%AB&x=1';
  expect(await check(form)).toMatchObject({ outcome: 'reply', json: { body: null, form: { name: 'Zoë', x: '1' } } });
});

test('a tampered body, a body signed for another secret and a stale signature are refused', async () => {
  const signed = signature(BODY);
  expect(await check(BODY.replace('evt_1', 'evt_2'), { headers: { 'stripe-signature': signed } })).toEqual({ outcome: 'refused', status: 401 });
  expect(await check(BODY, { headers: { 'stripe-signature': signature(BODY, now(), 'whsec_other') } })).toEqual({ outcome: 'refused', status: 401 });
  expect(await check(BODY, { headers: { 'stripe-signature': signature(BODY, now() - 301) } })).toEqual({ outcome: 'refused', status: 401 });
});

test('a missing header, a blank header and a missing secret are refused', async () => {
  expect(await check(BODY, { headers: {} })).toEqual({ outcome: 'refused', status: 401 });
  expect(await check(BODY, { headers: { 'stripe-signature': ' ' } })).toEqual({ outcome: 'refused', status: 401 });
  expect(await check(BODY, { secret: null })).toEqual({ outcome: 'refused', status: 401 });
  expect(await check(BODY, { secret: '  ' })).toEqual({ outcome: 'refused', status: 401 });
});

test('an empty body signed over nothing is accepted, and the same signature over a body is not', async () => {
  const signed = signature('');
  expect(await check('', { headers: { 'stripe-signature': signed } })).toMatchObject({ outcome: 'reply', status: 202, json: { length: 0, text: '', body: null } });
  expect(await check(BODY, { headers: { 'stripe-signature': signed } })).toEqual({ outcome: 'refused', status: 401 });
});

test('the bytes are what arrived: a body that is not UTF-8 is signed over its bytes, and a body written without padding reads as Node read it', async () => {
  const raw = Uint8Array.from([0xef, 0xbb, 0xbf, 0x7b, 0xff, 0xfe, 0x7d]);
  const answer = await check(raw);
  expect(answer).toMatchObject({ outcome: 'reply', json: { length: 7, text: Buffer.from(raw).toString('utf-8'), body: null } });
  const unpadded = Buffer.from(BODY).toString('base64').replace(/=+$/, '').replace(/\+/g, '-').replace(/\//g, '_');
  expect(await check(BODY, { body: unpadded })).toMatchObject({ outcome: 'reply', json: { length: Buffer.byteLength(BODY), text: BODY } });
});

test('there is no Buffer in the component, and a body whose characters are above U+00FF reads as Node reads it', async () => {
  const bodies = ['\u0141QUJ', 'QUJ\u013dQUJD', 'QU\ud800JD'];
  for (const body of bodies) {
    const answer = await check('', { path: '/bytes', body });
    expect(answer).toEqual({ outcome: 'reply', status: 200, json: { buffer: 'undefined', bytes: Array.from(Buffer.from(body, 'base64')) } });
  }
  expect(Array.from(Buffer.from(bodies[0], 'base64'))).toEqual([1, 5, 9]);
});
