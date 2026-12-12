// The Stripe check on the inputs the other tests do not try: a secret that is
// not ASCII or is empty, and a body that is empty. Each is signed by
// `node:crypto`, which the check no longer calls, so the answers are Node's.

import { createHmac } from 'node:crypto';

import { stripeSignature, verifyStripeSignature, type SignedBytes } from '../stripe_signature';

const NOW = 1_800_000_000;
const nodeHeader = (secret: string, body: string, at = NOW) => `t=${at},v1=${createHmac('sha256', secret).update(`${at}.${body}`, 'utf-8').digest('hex')}`;
const signed = (header: string | undefined, body: string): SignedBytes => ({ header: (name) => (name === 'stripe-signature' ? header : undefined), bytes: new TextEncoder().encode(body) });
const verify = (secret: string, header: string | undefined, body: string) => verifyStripeSignature(signed(header, body), { secret, nowSeconds: NOW });
const MISMATCH = { ok: false, reason: 'the signature does not match the secret' };

describe('Stripe signatures with a secret that is not plain ASCII', () => {
  const secret = 'whsec_café_日本語_🔥';
  const body = '{"id":"evt_é"}';

  it('accepts what node:crypto signs with it, and what the kit signs with it', () => {
    expect(verify(secret, nodeHeader(secret, body), body)).toEqual({ ok: true });
    expect(stripeSignature(secret, body, NOW)).toBe(nodeHeader(secret, body));
  });

  it('refuses a secret that differs only in a character with the same UTF-8 length, or in its Unicode form', () => {
    expect(verify(secret, nodeHeader('whsec_cafè_日本語_🔥', body), body)).toEqual(MISMATCH);
    expect(verify('whsec_café', nodeHeader('whsec_café', body), body)).toEqual(MISMATCH);
  });
});

describe('Stripe signatures with an empty secret', () => {
  // The modules never pass one (the stripe module treats a blank webhookSecret as absent, the
  // webhook module refuses a credential with no secret); the check refuses it too.
  const NO_SECRET = { ok: false, reason: 'there is no signing secret to check the signature against' };
  it('refuses an empty or blank secret, even for a signature made with that key', () => {
    expect(verify('', nodeHeader('', '{"id":"x"}'), '{"id":"x"}')).toEqual(NO_SECRET);
    expect(verify('  ', nodeHeader('  ', '{"id":"x"}'), '{"id":"x"}')).toEqual(NO_SECRET);
    expect(verify('', nodeHeader('whsec_x', '{"id":"x"}'), '{"id":"x"}')).toEqual(NO_SECRET);
    expect(verify('whsec_x', nodeHeader('', '{"id":"x"}'), '{"id":"x"}')).toEqual(MISMATCH);
  });
});

describe('Stripe signatures over an empty body', () => {
  it('accepts a signature over nothing, and refuses it over any body, and a signature over a body over nothing', () => {
    expect(verify('whsec_x', nodeHeader('whsec_x', ''), '')).toEqual({ ok: true });
    expect(verify('whsec_x', nodeHeader('whsec_x', ''), ' ')).toEqual(MISMATCH);
    expect(verify('whsec_x', nodeHeader('whsec_x', '{}'), '')).toEqual(MISMATCH);
  });

  it('accepts a plain Uint8Array of length zero', () => {
    expect(verifyStripeSignature({ header: () => nodeHeader('whsec_x', ''), bytes: new Uint8Array(0) }, { secret: 'whsec_x', nowSeconds: NOW })).toEqual({ ok: true });
  });
});
