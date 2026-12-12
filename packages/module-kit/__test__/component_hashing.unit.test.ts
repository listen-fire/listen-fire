// The kit's hashing inside a built WebAssembly component, which has no
// `crypto`: it answers what Node does for a non ASCII message, checks one
// Stripe signature, and hashes 1 MB. The component is the fixture
// `fixtures/hasher`, built with the kit's own component build and loaded with
// the kit's own loader (`loadComponent`), as the hosts load a module's.

import { execFile } from 'node:child_process';
import { createHash, createHmac } from 'node:crypto';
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

const KEY = 'clé secrète';
const MESSAGE = 'Zoë 日本語 🔥 café — "quoted"';
const SECRET = 'whsec_component_secret';
const BODY = '{"id":"evt_1","note":"café 日本語 🔥"}';
const NOW = 1_800_000_000;

const stripeHeader = (at: number) => `t=${at},v1=${createHmac('sha256', SECRET).update(`${at}.${BODY}`).digest('hex')}`;

let component: Awaited<ReturnType<typeof loadComponent>>;

async function hash(config: Record<string, string>): Promise<Record<string, string>> {
  const envelope = { protocolVersion: PROTOCOL_VERSION, cacheScopeId: 's', method: 'invokePlugin', params: { name: 'hash', config, extractedContext: {} } };
  const answer = JSON.parse(await component.call(ctx, { envelope, method: 'invokePlugin' }));
  if (answer.ok !== true) throw new Error(`the component refused: ${JSON.stringify(answer)}`);
  return answer.result.data;
}

beforeAll(async () => {
  // Built in a child process: the build is an ES module, which jest does not load.
  const { stdout } = await promisify(execFile)(process.execPath, [path.join(__dirname, 'fixtures/hasher/build.mjs')]);
  const built: { path: string; bytes: number } = JSON.parse(stdout);
  console.log(`hasher.wasm: ${built.bytes} bytes`);
  component = await loadComponent(built.path);
});

test('SHA-256 and HMAC SHA-256 of a non ASCII message are what Node answers', async () => {
  const answer = await hash({ mode: 'text', key: KEY, message: MESSAGE });
  expect(answer).toEqual({
    sha256: createHash('sha256').update(MESSAGE, 'utf-8').digest('hex'),
    hmac: createHmac('sha256', KEY).update(MESSAGE, 'utf-8').digest('hex'),
  });
});

test('a Stripe signature made by Node verifies in the component, and one off by a byte or stale is refused', async () => {
  const check = async (header: string) => JSON.parse((await hash({ mode: 'stripe', header, body: BODY, secret: SECRET, now: String(NOW) })).verdict);
  expect(await check(stripeHeader(NOW))).toEqual({ ok: true });
  const good = stripeHeader(NOW);
  expect(await check(good.slice(0, -1) + (good.endsWith('0') ? '1' : '0'))).toEqual({ ok: false, reason: 'the signature does not match the secret' });
  expect(await check(stripeHeader(NOW - 301))).toEqual({ ok: false, reason: 'the signature is older than 300 seconds' });
});

test('an HMAC of 1 MB is what Node answers', async () => {
  const big = Uint8Array.from({ length: 1_000_000 }, (_, i) => i % 251);
  const started = performance.now();
  const answer = await hash({ mode: 'big', key: KEY });
  const elapsed = performance.now() - started;
  expect(answer.hmac).toBe(createHmac('sha256', KEY).update(big).digest('hex'));
  // Not asserted: a machine's speed is not this test's business.
  console.log(`HMAC SHA-256 of 1 MB inside the component: ${elapsed.toFixed(0)} ms (the whole call)`);
});
