// `@lf/stripe` run as the WebAssembly component it ships (modules/stripe,
// dist/stripe.wasm), through the built listen-fire, against the fake Stripe
// (modules/stripe/__test__/fake_stripe.ts): a walk over customers and their
// invoices, and the module's own check of Stripe's signature on a webhook
// delivery. A delivery signed as Stripe signs it reaches a program as an
// arrival; one with a tampered body, a stale timestamp or no signature header
// is refused with the status the module gives served as a Node process (401).
// Stripe writes nothing, so there is no write to prove.

import './no_module_process';
import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { test } from 'node:test';

import { lf as lfSync, served } from './example';
import { ok, within } from './step_helpers';
import { lf } from './interactive';
import { startFakeStripe } from '../../../../modules/stripe/__test__/fake_stripe';
import { stripeCustomer, stripeEvent, stripeInvoice } from '../../../../modules/stripe/__test__/fixtures';
import { stripeSignature } from '../../../../packages/module-kit/stripe_signature';

const WASM_PATH = resolve(__dirname, '../../../../modules/stripe/dist/stripe.wasm');
const API_KEY = 'rk_test_component';
const SECRET = 'whsec_component_secret';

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

/** listen-fire run without blocking this process, which serves the fake Stripe: a step that never ends fails by name. */
async function run(dir: string, ...args: string[]): Promise<{ code: number; out: string }> {
  const running = lf(dir, args);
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

async function shown(dir: string, movement: string): Promise<{ record: Shown; out: string }> {
  const runs = await ok('runs', lf(dir, ['runs']));
  const id = runs.trim().split('\n').find((line) => line.includes(`${movement}:${movement}`))?.split(' ')[0];
  assert.ok(id !== undefined, `no run of ${movement}:\n${runs}`);
  const out = await ok('runs show', lf(dir, ['runs', 'show', id, '--json']));
  return { record: JSON.parse(out) as Shown, out };
}

const now = () => Math.floor(Date.now() / 1000);

/** One POST to the webhook address, with the headers given. */
async function post(url: string, body: string, headers: Record<string, string>): Promise<{ status: number; body: string }> {
  const response = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json', ...headers }, body });
  return { status: response.status, body: await response.text() };
}

test('Stripe as its WebAssembly component: a walk, and a signed webhook delivery that arrives while three unsound ones are refused', { timeout: 5 * 60_000 }, async () => {
  assert.ok(existsSync(WASM_PATH), `${WASM_PATH} is not built: build it: corepack pnpm --filter @listen-fire/stripe build:component`);
  const stripe = await startFakeStripe({ apiKey: API_KEY });
  try {
    stripe.customer(stripeCustomer());
    stripe.invoice(stripeInvoice());

    const dir = join(mkdtempSync(join(tmpdir(), 'lf-stripe-component-')), 'stripe');
    assert.equal(lfSync(join(dir, '..'), 'init', 'stripe').code, 0);
    await ok('connect', lf(dir, ['connect', '@lf/stripe', '--yes', '--base-url', stripe.url]));
    assert.match(readFileSync(join(dir, 'externals/stripe/lf-external.yaml'), 'utf8'), /^component: "@lf\/stripe"$/m, 'connect installs Stripe as its component');
    await ok('credential add', lf(dir, ['credential', 'add', '--module', 'stripe', 'stripe_account'], { answers: [API_KEY, SECRET] }));
    for (const [name, text] of Object.entries(PROGRAMS)) writeFileSync(join(dir, 'movements', `${name}.mvt`), text);
    const checked = await run(dir, 'check');
    assert.equal(checked.code, 0, checked.out);

    // The read: a customer found by email, and the invoices listed through it.
    const walked = await run(dir, 'run', 'walk');
    assert.equal(walked.code, 0, walked.out);
    const walk = await shown(dir, 'walk');
    assert.equal(walk.record.run?.status, 'completed', walk.out);
    assert.match(String(JSON.stringify(walk.record.run?.returned?.value)), /Jenny Rosen: .*D2A1F3B4-0001/, walk.out);
    assert.ok(stripe.requests.some((r) => r.path.startsWith('/v1/customers') && r.authorization === `Bearer ${API_KEY}`), 'the fake was reached with the API key');

    // The door: the module checks Stripe's signature on a delivery.
    const serving = await served(dir);
    try {
      const url = (await serving.waitFor(/^stripe stripe_account: /)).replace(/^stripe stripe_account: /, '');
      assert.equal(url, `http://127.0.0.1:${serving.port}/hooks/stripe/stripe_account`);
      const body = JSON.stringify(stripeEvent('invoice.payment_failed', stripeInvoice({ id: 'in_failed_1', number: 'LL-0042', customer_email: 'jennyrosen@example.com' }), { id: 'evt_component_1' }));

      // Refused first, so a refusal that wrongly ran something would show.
      const tampered = await post(url, body.replace('LL-0042', 'LL-9999'), { 'stripe-signature': stripeSignature(SECRET, body, now()) });
      const stale = await post(url, body, { 'stripe-signature': stripeSignature(SECRET, body, now() - 3600) });
      const unsigned = await post(url, body, {});
      const wrongSecret = await post(url, body, { 'stripe-signature': stripeSignature('whsec_someone_else', body, now()) });
      console.log(['tampered', tampered, 'stale', stale, 'unsigned', unsigned, 'wrong secret', wrongSecret].map((x) => (typeof x === 'string' ? x : `${x.status} ${x.body}`)).join('\n'));
      for (const [what, refusal] of Object.entries({ tampered, stale, unsigned, wrongSecret })) assert.deepEqual([refusal.status, refusal.body], [401, '{"error":"signature_invalid"}'], what);
      assert.equal((await run(dir, 'runs')).out.split('\n').filter((line) => line.includes('failed:failed')).length, 0, 'a refused delivery runs nothing');

      const accepted = await post(url, body, { 'stripe-signature': stripeSignature(SECRET, body, now()) });
      console.log(`signed ${accepted.status} ${accepted.body}`);
      assert.equal(accepted.status, 202, accepted.body);
      const deadline = Date.now() + 30_000;
      let runs = '';
      while (!(runs = (await run(dir, 'runs')).out).includes('failed:failed')) {
        assert.ok(Date.now() < deadline, `the arrival ran nothing:\n${runs}`);
        await new Promise((done) => setTimeout(done, 200));
      }
      assert.equal(runs.split('\n').filter((line) => line.includes('failed:failed')).length, 1, `one arrival, one run:\n${runs}`);
      const arrival = await shown(dir, 'failed');
      assert.equal(arrival.record.run?.status, 'completed', arrival.out);
      assert.equal(arrival.record.run?.returned?.value, 'invoice.payment_failed: LL-0042 for jennyrosen@example.com', arrival.out);
    } finally {
      await serving.stop();
    }
  } finally {
    await stripe.close();
  }
});
