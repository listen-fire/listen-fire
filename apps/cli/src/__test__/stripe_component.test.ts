// `@lf/stripe` run as the WebAssembly component it ships (modules/stripe,
// dist/stripe.wasm), through the built listen-fire, against the fake Stripe
// (modules/stripe/__test__/fake_stripe.ts): a walk over customers and their
// invoices, and the module's own check of Stripe's signature on a webhook
// delivery. A delivery signed as Stripe signs it reaches a program as an
// arrival; one with a tampered body, a stale timestamp, no signature header or
// the wrong secret is refused. The same deliveries to the module served as a
// Node process get the same answers, start the same runs, and are refused for
// the same reasons: the host answers every refusal with the same 401, so the
// reason the module logs is what shows whose check refused. Stripe writes
// nothing, so there is no write to prove.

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
import { startFakeStripe } from '../../../../modules/stripe/__test__/fake_stripe';
import { stripeCustomer, stripeEvent, stripeInvoice } from '../../../../modules/stripe/__test__/fixtures';

const STRIPE = resolve(__dirname, '../../../../modules/stripe');
const WASM_PATH = join(STRIPE, 'dist/stripe.wasm');
const SERVE_MODULE = resolve(__dirname, '../../node_modules/.bin/serve-module');
const API_KEY = 'rk_test_component';
const SECRET = 'whsec_component_secret';

const work = mkdtempSync(join(tmpdir(), 'lf-stripe-component-'));
after(() => rmSync(work, { recursive: true, force: true }));

const PROGRAMS: Record<string, string> = {
  walk: `pay = connect \`@lf/stripe\` using stripe_account

function walk(run: <manual-[:Invocations]->>) {
  jenny = only(pay-[c:Customers WHERE c.Email == "jennyrosen@example.com"]->)
  if (jenny == null) { fail("no customer jennyrosen@example.com") }
  return "\${jenny.Name}: \${Text.join(jenny-[:Invoices]->.Number, \",\")}"
}

listen to manual-[:Invocations]-> fire walk
`,
  failed: `pay = connect \`@lf/stripe\` using stripe_account

function failed(e: <pay-[:InvoiceChange]->>) {
  inv = only(e-[:Invoice]->)
  return "\${e.Type}: \${inv.Number} for \${inv.\`Customer Email\`}"
}

listen to pay-[:Invoices]->-[c:Changes WHERE c.Kind == "payment_failed"]-> fire failed
`,
};

type Form = 'component' | 'served';

/** The environment a form's listen-fire runs in: the module served as a Node process needs serve-module, the component must never start one. */
const envOf = (form: Form): Record<string, string> => (form === 'served' ? { LF_SERVE_MODULE: SERVE_MODULE } : {});

/** listen-fire run without blocking this process, which serves the fake Stripe: a step that never ends fails by name. */
async function run(dir: string, form: Form, ...args: string[]): Promise<{ code: number; out: string }> {
  const running = lf(dir, args, { env: envOf(form) });
  try {
    return await within(args.join(' '), running.done);
  } catch (e) {
    running.stop();
    throw e;
  }
}

interface Shown {
  run?: { status?: string; returned?: { value?: unknown } };
}

async function shown(dir: string, form: Form, movement: string): Promise<{ record: Shown; out: string }> {
  const runs = await ok('runs', lf(dir, ['runs'], { env: envOf(form) }));
  const id = runs.trim().split('\n').find((line) => line.includes(`${movement}:${movement}`))?.split(' ')[0];
  assert.ok(id !== undefined, `no run of ${movement}:\n${runs}`);
  const out = await ok('runs show', lf(dir, ['runs', 'show', id, '--json'], { env: envOf(form) }));
  return { record: JSON.parse(out) as Shown, out };
}

/** A project with Stripe connected to the fake, as the component or as the module served as a Node process. */
async function project(form: Form, stripeUrl: string): Promise<string> {
  await ok('init', lf(work, ['init', form]));
  const dir = join(work, form);
  await ok('connect', lf(dir, ['connect', '@lf/stripe', '--yes', '--base-url', stripeUrl], { env: envOf(form) }));
  const yaml = join(dir, 'externals/stripe/lf-external.yaml');
  if (form === 'component') {
    assert.match(readFileSync(yaml, 'utf8'), /^component: "@lf\/stripe"$/m, 'connect installs Stripe as its component');
  } else {
    writeFileSync(yaml, `name: stripe\nkind: adapter\nmodule: ${JSON.stringify(STRIPE)}\n`);
  }
  await ok('credential add', lf(dir, ['credential', 'add', '--module', 'stripe', 'stripe_account'], { answers: [API_KEY, SECRET], env: envOf(form) }));
  // A module served as a Node process is an adapter the program imports by its name; the component is named by its address.
  const served = 'import { stripe } from adapters\nimport { stripe_account } from credentials\n\n';
  for (const [name, text] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), form === 'component' ? text : served + text.replace('connect `@lf/stripe`', 'connect stripe'));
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

/** What names the module rather than describes it: how it is addressed (`@lf/stripe` as a component, `stripe` as a served module, and the package a component's catalog entry adds), and each movement's source, which imports the served module and names the component. */
function withoutLabels(value: unknown): unknown {
  if (Array.isArray(value)) return value.map(withoutLabels);
  if (typeof value !== 'object' || value === null) return value;
  return Object.fromEntries(Object.entries(value).filter(([key]) => !['module', 'package', 'source'].includes(key)).map(([key, inner]) => [key, withoutLabels(inner)]));
}

const now = () => Math.floor(Date.now() / 1000);

/** Stripe's documented `Stripe-Signature`: `t=<unix seconds>,v1=<hex HMAC-SHA256 of "<t>.<body>">`, made here with Node's crypto, not the module kit's own function. */
function sign(secret: string, body: string, timestamp: number): string {
  return `t=${timestamp},v1=${createHmac('sha256', secret).update(`${timestamp}.${body}`).digest('hex')}`;
}

/** One POST to the webhook address, with the headers given. */
async function post(url: string, body: string, headers: Record<string, string>): Promise<{ status: number; body: string }> {
  const response = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json', ...headers }, body });
  return { status: response.status, body: await response.text() };
}

const sleep = (ms: number) => new Promise((done) => setTimeout(done, ms));

/** A payment_failed event of its own id, so a refused delivery that wrongly ran something is never hidden as a redelivery of the accepted one. */
const eventBody = (id: string) => JSON.stringify(stripeEvent('invoice.payment_failed', stripeInvoice({ id: `in_${id}`, number: 'LL-0042', customer_email: 'jennyrosen@example.com' }), { id }));

const countRuns = async (dir: string, form: Form) => (await run(dir, form, 'runs')).out.split('\n').filter((line) => line.includes('failed:failed')).length;

/** The reason the module logs for each refusal (module-kit's Stripe check), which the host's one 401 does not show. */
const REASONS = {
  tampered: /the signature does not match the secret/,
  stale: /the signature is older than 300 seconds/,
  unsigned: /no Stripe-Signature header/i,
  wrongSecret: /the signature does not match the secret/,
} as const;

interface Deliveries {
  accepted: { status: number; body: string };
  refusals: Record<keyof typeof REASONS, { status: number; body: string }>;
  /** Milliseconds from the accepted delivery's answer to its run being listed. */
  appeared: number;
  runsAfterAccepted: number;
  runsAfterRefusals: number;
  arrival: { status?: string; value?: unknown };
}

/** The same five deliveries to a served project: the signed one first (its run's arrival time sets how long a refusal's run would be waited for), then the four unsound ones, each asserted to be refused for the module's own reason. */
async function deliveries(dir: string, form: Form): Promise<Deliveries> {
  const serving = await served(dir, [], envOf(form));
  try {
    const url = (await serving.waitFor(/^stripe stripe_account: /)).replace(/^stripe stripe_account: /, '');
    assert.equal(url, `http://127.0.0.1:${serving.port}/hooks/stripe/stripe_account`);

    const signed = eventBody('evt_signed');
    const accepted = await post(url, signed, { 'stripe-signature': sign(SECRET, signed, now()) });
    const answeredAt = Date.now();
    assert.equal(accepted.status, 202, accepted.body);
    let appeared = 0;
    const deadline = answeredAt + 30_000;
    while ((await countRuns(dir, form)) === 0) {
      assert.ok(Date.now() < deadline, `the signed delivery ran nothing (${form})`);
      await sleep(100);
    }
    appeared = Date.now() - answeredAt;
    const runsAfterAccepted = await countRuns(dir, form);

    const refusals = {} as Deliveries['refusals'];
    const refuse = async (what: keyof typeof REASONS, body: string, signature: string | undefined, sent = body) => {
      const before = serving.lines.length;
      refusals[what] = await post(url, sent, signature === undefined ? {} : { 'stripe-signature': signature });
      // The module logs its reason as it refuses; it is read off this delivery's own lines, not an earlier one's.
      const until = Date.now() + 10_000;
      while (!serving.lines.slice(before).some((line) => REASONS[what].test(line))) {
        assert.ok(Date.now() < until, `${form}: no log line with the module's reason for the ${what} refusal (${REASONS[what]}); this delivery's lines:\n${serving.lines.slice(before).join('\n')}`);
        await sleep(50);
      }
    };
    const tampered = eventBody('evt_tampered');
    await refuse('tampered', tampered, sign(SECRET, tampered, now()), tampered.replace('LL-0042', 'LL-9999'));
    const stale = eventBody('evt_stale');
    await refuse('stale', stale, sign(SECRET, stale, now() - 3600));
    await refuse('unsigned', eventBody('evt_unsigned'), undefined);
    const wrong = eventBody('evt_wrong_secret');
    await refuse('wrongSecret', wrong, sign('whsec_someone_else', wrong, now()));

    // A run that wrongly started would be listed within a few of the time the signed one took.
    await sleep(Math.min(Math.max(appeared * 3, 2_000), 30_000));
    const runsAfterRefusals = await countRuns(dir, form);

    const arrival = await shown(dir, form, 'failed');
    return { accepted, refusals, appeared, runsAfterAccepted, runsAfterRefusals, arrival: { status: arrival.record.run?.status, value: arrival.record.run?.returned?.value } };
  } finally {
    await serving.stop();
  }
}

test('Stripe as its WebAssembly component: a walk, and a signed webhook delivery that arrives while four unsound ones are refused for the module\'s own reasons, as the served Node module does', { timeout: 5 * 60_000 }, async () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/stripe build:component`);
  const stripe = await startFakeStripe({ apiKey: API_KEY });
  try {
    stripe.customer(stripeCustomer());
    stripe.invoice(stripeInvoice());
    const component = await project('component', stripe.url);
    const nodeProcess = await project('served', stripe.url);

    // The read: a customer found by email, and the invoices listed through it.
    const walked = await run(component, 'component', 'run', 'walk');
    assert.equal(walked.code, 0, walked.out);
    const walk = await shown(component, 'component', 'walk');
    assert.equal(walk.record.run?.status, 'completed', walk.out);
    assert.match(String(JSON.stringify(walk.record.run?.returned?.value)), /Jenny Rosen: .*D2A1F3B4-0001/, walk.out);
    assert.ok(stripe.requests.some((r) => r.path.startsWith('/v1/customers') && r.authorization === `Bearer ${API_KEY}`), 'the fake was reached with the API key');

    // The door, in each form.
    const fromComponent = await deliveries(component, 'component');
    const fromNode = await deliveries(nodeProcess, 'served');
    console.log(`signed delivery's run listed after ${fromComponent.appeared} ms (component), ${fromNode.appeared} ms (served)`);
    for (const [form, result] of Object.entries({ component: fromComponent, served: fromNode })) {
      assert.equal(result.accepted.status, 202, form);
      assert.equal(result.runsAfterAccepted, 1, `${form}: one arrival, one run`);
      for (const [what, refusal] of Object.entries(result.refusals)) assert.deepEqual([refusal.status, refusal.body], [401, '{"error":"signature_invalid"}'], `${form}: ${what}`);
      assert.equal(result.runsAfterRefusals, 1, `${form}: a refused delivery runs nothing (waited ${Math.min(Math.max(result.appeared * 3, 2_000), 30_000)} ms; the signed one's run took ${result.appeared} ms to be listed)`);
      assert.equal(result.arrival.status, 'completed', form);
      assert.equal(result.arrival.value, 'invoice.payment_failed: LL-0042 for jennyrosen@example.com', form);
    }
    const withoutRunId = (answer: { status: number; body: string }) => ({ status: answer.status, body: answer.body.replace(/"runId":"[^"]*"/, '"runId":""') });
    assert.deepEqual(withoutRunId(fromComponent.accepted), withoutRunId(fromNode.accepted), 'the signed delivery is answered alike, a run id apart');
    assert.deepEqual(fromComponent.refusals, fromNode.refusals, 'each refusal is answered alike');

    // A program sees the same module, whichever way it runs.
    assert.deepEqual(await seen(component, 'component', '@lf/stripe'), await seen(nodeProcess, 'served', 'stripe'));
  } finally {
    await stripe.close();
  }
});
