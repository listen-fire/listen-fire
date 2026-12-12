// The Stripe module's door on the inputs the main test does not try: a signing
// secret that is not ASCII, one that is empty or blank, and an empty body.
// Signatures are made by `node:crypto`.

import { createHmac } from 'node:crypto';

import type { CredentialFields, ModuleCredential } from 'module-kit';
import type { InboundCheckInput } from 'movement-engine/public/adapter';

import { adapterInProcess, refusingFiles, refusingKv } from 'module-kit';

import { stripeModule } from '../index';
import { stripeEvent, stripeInvoice } from './fixtures';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

function load(fields: CredentialFields) {
  const credential: ModuleCredential = { name: 'acme_stripe', fields: async () => fields, update: async () => {} };
  return adapterInProcess(stripeModule, { tenant: 'team-1', credential, fetch: globalThis.fetch, log: silent, files: refusingFiles('no files'), kv: refusingKv('no kv'), validateResults: true }).adapter;
}

const now = () => Math.floor(Date.now() / 1000);
const nodeHeader = (secret: string, body: string, at = now()) => `t=${at},v1=${createHmac('sha256', secret).update(`${at}.${body}`, 'utf-8').digest('hex')}`;
const post = (body: string, header?: string): InboundCheckInput => ({
  request: { method: 'POST', path: '/hooks/stripe/acme_stripe', query: '', headers: header === undefined ? {} : { 'stripe-signature': header }, body: Buffer.from(body).toString('base64') },
});

const BODY = JSON.stringify(stripeEvent('invoice.payment_failed', stripeInvoice(), { id: 'evt_failed_1' }));
const REFUSED = { outcome: 'refused', status: 401 };

describe('a Stripe delivery with a signing secret that is not ASCII', () => {
  const secret = 'whsec_café_日本語_🔥';
  const stripe = load({ apiKey: 'rk_test_x', webhookSecret: secret });

  it('is accepted when signed with it, and refused when signed with its look-alike', async () => {
    expect(await stripe.checkInbound!(post(BODY, nodeHeader(secret, BODY)))).toMatchObject({ outcome: 'accepted', deliveryId: 'evt_failed_1' });
    expect(await stripe.checkInbound!(post(BODY, nodeHeader('whsec_cafe_日本語_🔥', BODY)))).toEqual(REFUSED);
  });
});

describe('a Stripe delivery when the credential holds an empty or blank signing secret', () => {
  it.each(['', '   ', undefined])('is refused, even when signed with that secret (%j)', async (webhookSecret) => {
    const stripe = load({ apiKey: 'rk_test_x', ...(webhookSecret === undefined ? {} : { webhookSecret }) });
    expect(await stripe.checkInbound!(post(BODY, nodeHeader(webhookSecret ?? '', BODY)))).toEqual(REFUSED);
  });

  it('reads the secret with its surrounding blanks trimmed', async () => {
    const stripe = load({ apiKey: 'rk_test_x', webhookSecret: '  whsec_test  ' });
    expect(await stripe.checkInbound!(post(BODY, nodeHeader('whsec_test', BODY)))).toMatchObject({ outcome: 'accepted' });
  });
});

describe('a Stripe delivery with an empty body', () => {
  const stripe = load({ apiKey: 'rk_test_x', webhookSecret: 'whsec_test' });

  it('signed over nothing is verified and then answered 400 (a body no one could read); signed over a body, it is refused', async () => {
    expect(await stripe.checkInbound!(post('', nodeHeader('whsec_test', '')))).toMatchObject({ outcome: 'reply', status: 400, json: { error: 'not_json' } });
    expect(await stripe.checkInbound!(post('', nodeHeader('whsec_test', BODY)))).toEqual(REFUSED);
  });

  it('with no signature header is refused', async () => {
    expect(await stripe.checkInbound!(post(''))).toEqual(REFUSED);
  });
});
