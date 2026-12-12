// The webhook module's use of the Stripe check on the inputs the main test does
// not try: a secret that is not ASCII, a credential with an empty secret, and
// an empty body. Signatures are made by `node:crypto`.

import { createHmac } from 'node:crypto';

import type { CredentialFields, ModuleCredential } from 'module-kit';
import type { InboundCheckInput } from 'movement-engine/public/adapter';

import { adapterInProcess, refusingFiles, refusingKv } from 'module-kit';

import { webhookModule } from '../index';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

function load(fields: CredentialFields) {
  const credential: ModuleCredential = { name: 'StripeHook', fields: async () => fields, update: async () => {} };
  return adapterInProcess(webhookModule, { tenant: 'team-1', credential, fetch: globalThis.fetch, log: silent, files: refusingFiles('no files'), kv: refusingKv('no kv'), validateResults: true }).adapter;
}

const now = () => Math.floor(Date.now() / 1000);
const nodeHeader = (secret: string, body: string, at = now()) => `t=${at},v1=${createHmac('sha256', secret).update(`${at}.${body}`, 'utf-8').digest('hex')}`;
const post = (body: string, header?: string): InboundCheckInput => ({
  request: { method: 'POST', path: '/hooks/webhook/StripeHook', query: '', headers: header === undefined ? {} : { 'stripe-signature': header }, body: Buffer.from(body).toString('base64') },
});

const BODY = '{"id":"pay_é","amount":1200}';
const REFUSED = { outcome: 'refused', status: 401 };

describe('the webhook module with the stripe scheme', () => {
  it('accepts a body signed with a secret that is not ASCII, and refuses its look-alike', async () => {
    const secret = 'whsec_café_日本語_🔥';
    const hook = load({ scheme: 'stripe', secret });
    expect(await hook.checkInbound!(post(BODY, nodeHeader(secret, BODY)))).toMatchObject({ outcome: 'accepted', deliveryId: 'pay_é' });
    expect(await hook.checkInbound!(post(BODY, nodeHeader('whsec_cafe_日本語_🔥', BODY)))).toEqual(REFUSED);
  });

  it('reads the secret with its surrounding blanks trimmed', async () => {
    expect(await load({ scheme: 'stripe', secret: ' whsec_test ' }).checkInbound!(post(BODY, nodeHeader('whsec_test', BODY)))).toMatchObject({ outcome: 'accepted' });
  });

  it.each(['', '   '])('fails, naming what to set, when the credential holds the secret %j (nothing is checked with an empty key)', async (secret) => {
    await expect(load({ scheme: 'stripe', secret }).checkInbound!(post(BODY, nodeHeader(secret, BODY)))).rejects.toThrow('is signed with stripe but holds no secret');
  });

  it('verifies an empty body signed over nothing and then answers 400; signed over a body, or unsigned, it is refused', async () => {
    const hook = load({ scheme: 'stripe', secret: 'whsec_test' });
    expect(await hook.checkInbound!(post('', nodeHeader('whsec_test', '')))).toMatchObject({ outcome: 'reply', status: 400, json: { error: 'body_not_object' } });
    expect(await hook.checkInbound!(post('', nodeHeader('whsec_test', BODY)))).toEqual(REFUSED);
    expect(await hook.checkInbound!(post(''))).toEqual(REFUSED);
  });
});
