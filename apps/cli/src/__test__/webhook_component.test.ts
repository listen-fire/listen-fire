// `@lf/webhook` run as the WebAssembly component it ships (modules/webhook,
// dist/webhook.wasm), through the built listen-fire: the module's own check of a
// signature it is configured for. Two connections, one signed in hex and one in
// base64. The same deliveries go to the component and to the module served as a
// Node process, and each must answer alike, start the same runs, and be refused
// for the module's own reason: the host answers every refusal with one 401, so
// the reason the module logs is what shows whose check refused. The signatures
// are made here with Node's crypto, never the module's or the kit's own
// function. A delivery with no delivery id draws its identity fresh inside the
// component (crypto.randomUUID), so the same one sent twice starts two runs.
// The module calls no vendor and writes nothing, so there is no read or write.

import './no_module_process';
import assert from 'node:assert/strict';
import { createHmac } from 'node:crypto';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { after, test } from 'node:test';

import { served } from './example';
import { ok, within } from './step_helpers';
import { lf } from './interactive';

const WEBHOOK = resolve(__dirname, '../../../../modules/webhook');
const WASM_PATH = join(WEBHOOK, 'dist/webhook.wasm');
const SERVE_MODULE = resolve(__dirname, '../../node_modules/.bin/serve-module');
const HEX_SECRET = 'hex-secret-ünï-κλειδί';
const B64_SECRET = 'b64-secret';

const work = mkdtempSync(join(tmpdir(), 'lf-webhook-component-'));
after(() => rmSync(work, { recursive: true, force: true }));

const PROGRAMS: Record<string, string> = {
  hexgot: `hex = connect \`@lf/webhook\` using hexhook

node Payment {
  id: <text>
  amount: <number>
}

function hexgot(e: <Payment>) {
  return "hex \${e.id} \${e.amount}"
}

listen to hex-[:Requests]-><Payment> fire hexgot
`,
  b64got: `b64 = connect \`@lf/webhook\` using b64hook

node Order {
  order: <text>
}

function b64got(e: <Order>) {
  return "b64 \${e.order}"
}

listen to b64-[:Requests]-><Order> fire b64got
`,
};

type Form = 'component' | 'served';

/** The environment a form's listen-fire runs in: the module served as a Node process needs serve-module, the component must never start one. */
const envOf = (form: Form): Record<string, string> => (form === 'served' ? { LF_SERVE_MODULE: SERVE_MODULE } : {});

/** listen-fire run without blocking this process: a step that never ends fails by name. */
async function run(dir: string, form: Form, ...args: string[]): Promise<{ code: number; out: string }> {
  const running = lf(dir, args, { env: envOf(form) });
  try {
    return await within(args.join(' '), running.done);
  } catch (e) {
    running.stop();
    throw e;
  }
}

/** A project with the webhook module connected twice: the hex connection names a delivery by its `ref` field, the base64 one names none. */
async function project(form: Form): Promise<string> {
  await ok('init', lf(work, ['init', form]));
  const dir = join(work, form);
  await ok('connect', lf(dir, ['connect', '@lf/webhook', '--yes'], { env: envOf(form) }));
  const yaml = join(dir, 'externals/webhook/lf-external.yaml');
  if (form === 'component') {
    assert.match(readFileSync(yaml, 'utf8'), /^component: "@lf\/webhook"$/m, 'connect installs the webhook module as its component');
  } else {
    writeFileSync(yaml, `name: webhook\nkind: adapter\nmodule: ${JSON.stringify(WEBHOOK)}\n`);
  }
  // Asked as a person answers: scheme, secret, header, encoding, idField.
  await ok('credential hexhook', lf(dir, ['credential', 'add', '--module', 'webhook', 'hexhook'], { answers: ['hmac-sha256', HEX_SECRET, 'X-Signature', 'hex', 'ref'], env: envOf(form) }));
  await ok('credential b64hook', lf(dir, ['credential', 'add', '--module', 'webhook', 'b64hook'], { answers: ['hmac-sha256', B64_SECRET, 'x-signature-64', 'base64', ''], env: envOf(form) }));
  // A module served as a Node process is an adapter the program imports by its name; the component is named by its address.
  const imports = (name: string) => `import { webhook } from adapters\nimport { ${name} } from credentials\n\n`;
  for (const [name, text] of Object.entries(PROGRAMS)) {
    const credential = name === 'hexgot' ? 'hexhook' : 'b64hook';
    writeFileSync(join(dir, 'movements', `${name}.mvt`), form === 'component' ? text : imports(credential) + text.replace('connect `@lf/webhook`', 'connect webhook'));
  }
  const checked = await run(dir, form, 'check');
  assert.equal(checked.code, 0, checked.out);
  return dir;
}

/** What a program sees of the module: `modules show` and the catalog. */
async function seen(dir: string, form: Form, module: string): Promise<unknown> {
  const env = envOf(form);
  const show = JSON.parse(await ok('modules show', lf(dir, ['modules', 'show', module, '--json'], { env }))) as Record<string, unknown>;
  const catalog = JSON.parse(await ok('catalog', lf(dir, ['catalog', '--json'], { env })));
  return withoutLabels({ show, catalog });
}

/** What names the module rather than describes it: how it is addressed (`@lf/webhook` as a component, `webhook` as a served module, and the package a component's catalog entry adds), and each movement's source, which imports the served module and names the component. */
function withoutLabels(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(withoutLabels);
  if (typeof value !== 'object' || value === null) return value;
  return Object.fromEntries(Object.entries(value).filter(([key]) => !['module', 'package', 'source'].includes(key)).map(([key, inner]) => [key, withoutLabels(inner)]));
}

/** One POST to the webhook address, with the headers given. */
async function post(url: string, body: string, headers: Record<string, string>): Promise<{ status: number; body: string }> {
  const response = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json', ...headers }, body });
  return { status: response.status, body: await response.text() };
}

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));

const hex = (secret: string, body: string) => createHmac('sha256', secret).update(body).digest('hex');
const base64 = (secret: string, body: string) => createHmac('sha256', secret).update(body).digest('base64');

const hexBody = (ref: string, amount = 5) => JSON.stringify({ id: `pay_${ref}`, amount, ref });
const b64Body = (order: string) => JSON.stringify({ order });

/** The runs of one program that listen-fire lists, newest first. */
async function runIds(dir: string, form: Form, movement: string): Promise<string[]> {
  const runs = await run(dir, form, 'runs');
  return runs.out.split('\n').filter((line) => line.includes(`${movement}:${movement}`)).map((line) => line.split(' ')[0]);
}

async function returned(dir: string, form: Form, id: string): Promise<{ status?: string; value?: unknown }> {
  const out = await ok('runs show', lf(dir, ['runs', 'show', id, '--json'], { env: envOf(form) }));
  const shown = JSON.parse(out) as { run?: { status?: string; returned?: { value?: unknown } } };
  return { status: shown.run?.status, value: shown.run?.returned?.value };
}

/** The module's own reason for each refusal, which the host's one 401 does not show. */
const REASONS = {
  tampered: /webhook delivery refused: the signature does not match the secret/,
  wrongSecret: /webhook delivery refused: the signature does not match the secret/,
  unsigned: /webhook delivery refused: no x-signature header/,
  wrongLength: /webhook delivery refused: the signature does not match the secret/,
  notBase64: /webhook delivery refused: the signature does not match the secret/,
} as const;

type Answer = { status: number; body: string };

interface Deliveries {
  hexAccepted: Answer[];
  b64Accepted: Answer[];
  duplicate: Answer;
  refusals: Record<keyof typeof REASONS, Answer>;
  hexRuns: string[];
  b64Runs: string[];
  hexValues: unknown[];
  b64Values: unknown[];
  appeared: number;
}

async function deliveries(dir: string, form: Form): Promise<Deliveries> {
  const serving = await served(dir, [], envOf(form));
  try {
    const hexUrl = (await serving.waitFor(/^webhook hexhook: /)).replace(/^webhook hexhook: /, '');
    const b64Url = (await serving.waitFor(/^webhook b64hook: /)).replace(/^webhook b64hook: /, '');
    assert.equal(hexUrl, `http://127.0.0.1:${serving.port}/hooks/webhook/hexhook`);
    assert.equal(b64Url, `http://127.0.0.1:${serving.port}/hooks/webhook/b64hook`);

    const waitForRuns = async (movement: string, count: number): Promise<void> => {
      const deadline = Date.now() + 30_000;
      while ((await runIds(dir, form, movement)).length < count) {
        assert.ok(Date.now() < deadline, `${form}: expected ${count} run(s) of ${movement}`);
        await sleep(100);
      }
    };

    // Hex: a right signature (the header name is read in lower case), a delivery with an id, the same id again (a retry), and the odd trailing digit Node's reading of hex has always dropped.
    const first = hexBody('r1');
    const startedAt = Date.now();
    const hexAccepted = [await post(hexUrl, first, { 'x-signature': hex(HEX_SECRET, first) })];
    await waitForRuns('hexgot', 1);
    const appeared = Date.now() - startedAt;
    const duplicate = await post(hexUrl, first, { 'x-signature': `sha256=${hex(HEX_SECRET, first).toUpperCase()}` });
    const second = hexBody('r2', 7);
    hexAccepted.push(await post(hexUrl, second, { 'x-signature': hex(HEX_SECRET, second) }));
    const third = hexBody('r3', 9);
    hexAccepted.push(await post(hexUrl, third, { 'x-signature': `${hex(HEX_SECRET, third)}a` }));
    await waitForRuns('hexgot', 3);

    // Base64, the connection that names no delivery id: the same delivery twice is two arrivals; then a signature Node reads leniently (no padding, URL safe letters, a prefix).
    const order = b64Body('o-1');
    const b64Accepted = [await post(b64Url, order, { 'x-signature-64': base64(B64_SECRET, order) })];
    b64Accepted.push(await post(b64Url, order, { 'x-signature-64': base64(B64_SECRET, order) }));
    b64Accepted.push(await post(b64Url, order, { 'x-signature-64': `sha256=${base64(B64_SECRET, order).replace(/=+$/, '').replace(/\+/g, '-').replace(/\//g, '_')}` }));
    await waitForRuns('b64got', 3);

    // Refusals: each is read for the module's own reason off this delivery's own lines.
    const refusals = {} as Deliveries['refusals'];
    const refuse = async (what: keyof typeof REASONS, url: string, body: string, headers: Record<string, string>) => {
      const before = serving.lines.length;
      refusals[what] = await post(url, body, headers);
      const until = Date.now() + 10_000;
      while (!serving.lines.slice(before).some((line) => REASONS[what].test(line))) {
        assert.ok(Date.now() < until, `${form}: no log line with the module's reason for the ${what} refusal (${REASONS[what]}); this delivery's lines:\n${serving.lines.slice(before).join('\n')}`);
        await sleep(50);
      }
    };
    const tampered = hexBody('t1');
    await refuse('tampered', hexUrl, tampered.replace('5', '6'), { 'x-signature': hex(HEX_SECRET, tampered) });
    const wrong = hexBody('t2');
    await refuse('wrongSecret', hexUrl, wrong, { 'x-signature': hex('someone else', wrong) });
    await refuse('unsigned', hexUrl, hexBody('t3'), {});
    const short = hexBody('t4');
    await refuse('wrongLength', hexUrl, short, { 'x-signature': hex(HEX_SECRET, short).slice(0, 62) });
    const text = b64Body('o-2');
    await refuse('notBase64', b64Url, text, { 'x-signature-64': 'not a signature!' });

    // A run that wrongly started would be listed within a few of the time a right one took.
    await sleep(Math.min(Math.max(appeared * 3, 2_000), 30_000));
    const hexRuns = await runIds(dir, form, 'hexgot');
    const b64Runs = await runIds(dir, form, 'b64got');
    const hexValues = (await Promise.all(hexRuns.map((id) => returned(dir, form, id)))).map((r) => `${r.status}: ${String(r.value)}`).sort();
    const b64Values = (await Promise.all(b64Runs.map((id) => returned(dir, form, id)))).map((r) => `${r.status}: ${String(r.value)}`).sort();
    return { hexAccepted, b64Accepted, duplicate, refusals, hexRuns, b64Runs, hexValues, b64Values, appeared };
  } finally {
    await serving.stop();
  }
}

const withoutRunIds = (answer: Answer): Answer => ({ status: answer.status, body: answer.body.replace(/"runId":"[^"]*"/g, '"runId":""').replace(/"id":"[0-9a-f-]{8,}"/g, '"id":""') });

test('Webhook as its WebAssembly component: signed deliveries in hex and base64 arrive, unsound ones are refused for the module\'s own reasons, a delivery with no id is two arrivals when sent twice, as the served Node module does', { timeout: 5 * 60_000 }, async () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/webhook build:component`);
  const component = await project('component');
  const nodeProcess = await project('served');

  const fromComponent = await deliveries(component, 'component');
  const fromNode = await deliveries(nodeProcess, 'served');
  console.log(`first signed delivery's run listed after ${fromComponent.appeared} ms (component), ${fromNode.appeared} ms (served)`);
  console.log(`answer to a delivery with the same delivery id again: ${JSON.stringify(withoutRunIds(fromNode.duplicate))} (served), ${JSON.stringify(withoutRunIds(fromComponent.duplicate))} (component)`);
  console.log(`answer to a signed delivery: ${JSON.stringify(withoutRunIds(fromNode.hexAccepted[0]))}`);

  for (const [form, result] of Object.entries({ component: fromComponent, served: fromNode })) {
    for (const answer of [...result.hexAccepted, ...result.b64Accepted]) assert.equal(answer.status, 202, `${form}: ${answer.body}`);
    // The same delivery id again is taken and answered as a duplicate, starting no run (the host's dedupe, by the id the module names).
    assert.deepEqual(withoutRunIds(result.duplicate), { status: 202, body: '{"runs":[],"duplicate":true}' }, form);
    for (const [what, refusal] of Object.entries(result.refusals)) assert.equal(refusal.status, 401, `${form}: ${what}: ${refusal.body}`);
    // Hex: the first delivery, the odd digit one and r2 ran; the retry of r1 (same delivery id) ran nothing.
    assert.equal(result.hexRuns.length, 3, `${form}: three hex arrivals, the retried one not run again, no refused one`);
    assert.deepEqual(result.hexValues, ['completed: hex pay_r1 5', 'completed: hex pay_r2 7', 'completed: hex pay_r3 9'], form);
    // Base64: no delivery id, so the same body sent twice, and the lenient signature, are three runs.
    assert.equal(result.b64Runs.length, 3, `${form}: three base64 arrivals, none refused`);
    assert.deepEqual(result.b64Values, ['completed: b64 o-1', 'completed: b64 o-1', 'completed: b64 o-1'], form);
  }

  // The same answers from both forms (a run id apart), the refusals exactly.
  assert.deepEqual(fromComponent.hexAccepted.map(withoutRunIds), fromNode.hexAccepted.map(withoutRunIds), 'signed hex deliveries are answered alike');
  assert.deepEqual(fromComponent.b64Accepted.map(withoutRunIds), fromNode.b64Accepted.map(withoutRunIds), 'signed base64 deliveries are answered alike');
  assert.deepEqual(withoutRunIds(fromComponent.duplicate), withoutRunIds(fromNode.duplicate), 'a retry of a delivery id is answered alike');
  assert.deepEqual(fromComponent.refusals, fromNode.refusals, 'each refusal is answered alike');

  // A program sees the same module, whichever way it runs.
  assert.deepEqual(await seen(component, 'component', '@lf/webhook'), await seen(nodeProcess, 'served', 'webhook'));
});
