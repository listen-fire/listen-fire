// The Svix check on the module kit's hashing gives the answers the check over
// Node's crypto gave (`@lf/email` 0.14.1): the expected signature below is
// computed the old way, with `createHmac` and `Buffer`.

import { createHmac } from 'node:crypto';

import { TIMESTAMP_TOLERANCE_MS, svixSignature, verifySvixSignature } from '../svix';

/** The signature as `@lf/email` 0.14.1 computed it. */
function nodeSignature(secret: string, id: string, timestamp: string, body: string): string {
  const base64 = secret.startsWith('whsec_') ? secret.slice('whsec_'.length) : secret;
  return createHmac('sha256', Buffer.from(base64, 'base64')).update(`${id}.${timestamp}.${body}`).digest('base64');
}

const NOW = 1_760_000_000_000;
const TS = String(NOW / 1000);
const BODY = '{"type":"email.received","data":{"email_id":"em_1","subject":"Grüße ✉"}}';

describe('svixSignature', () => {
  it.each([
    ['a padded whsec_ secret', `whsec_${Buffer.from('resend-secret').toString('base64')}`],
    ['a secret with no prefix', Buffer.from('another secret!').toString('base64')],
    ['a secret with its padding left off', `whsec_${Buffer.from('ab').toString('base64').replace(/=+$/, '')}`],
    ['a secret in the URL safe alphabet', `whsec_${Buffer.from([251, 255, 190, 1]).toString('base64url')}`],
  ])('matches Node’s answer for %s', (_name, secret) => {
    expect(svixSignature({ secret, id: 'msg_1', timestamp: TS, body: BODY })).toBe(nodeSignature(secret, 'msg_1', TS, BODY));
  });
});

describe('verifySvixSignature', () => {
  const secret = `whsec_${Buffer.from('resend-secret').toString('base64')}`;
  const good = nodeSignature(secret, 'msg_1', TS, BODY);
  const verify = (signature: string, timestamp = TS, now = NOW) => verifySvixSignature({ secret, headers: { id: 'msg_1', timestamp, signature }, body: BODY, now });

  it('verifies when any one of the listed signatures matches', () => {
    expect(verify(`v1,${good}`)).toBe('verified');
    expect(verify(`v1,bm90LXRoaXM= v1,${good}`)).toBe('verified');
  });

  it('refuses a signature one character off, of another version, or of another length', () => {
    const offByOne = `${good[0] === 'A' ? 'B' : 'A'}${good.slice(1)}`;
    expect(verify(`v1,${offByOne}`)).toBe('bad-signature');
    expect(verify(`v2,${good}`)).toBe('bad-signature');
    expect(verify('v1,short')).toBe('bad-signature');
  });

  it('refuses a timestamp outside the tolerance either way, and headers that are missing or not a number', () => {
    expect(verify(`v1,${good}`, TS, NOW + TIMESTAMP_TOLERANCE_MS + 1000)).toBe('stale');
    expect(verify(`v1,${good}`, TS, NOW - TIMESTAMP_TOLERANCE_MS - 1000)).toBe('stale');
    expect(verify('')).toBe('malformed');
    expect(verify(`v1,${good}`, 'soon')).toBe('malformed');
  });

  it('takes the tolerance in seconds when it is given', () => {
    const headers = { id: 'msg_1', timestamp: TS, signature: `v1,${good}` };
    const nineMinutesLate = NOW + 9 * 60 * 1000;
    expect(verifySvixSignature({ secret, headers, body: BODY, now: nineMinutesLate })).toBe('stale');
    expect(verifySvixSignature({ secret, headers, body: BODY, now: nineMinutesLate, toleranceSeconds: 600 })).toBe('verified');
    expect(verifySvixSignature({ secret, headers, body: BODY, now: NOW + 61 * 1000, toleranceSeconds: 60 })).toBe('stale');
  });

  it.each([['whsec_ alone', 'whsec_'], ['an empty text', ''], ['text with no base64 characters', 'whsec_!!! ???']])('refuses every delivery when the secret decodes to no bytes (%s), even one signed with the empty key', (_name, emptySecret) => {
    const signature = createHmac('sha256', Buffer.alloc(0)).update(`msg_1.${TS}.${BODY}`).digest('base64');
    expect(verifySvixSignature({ secret: emptySecret, headers: { id: 'msg_1', timestamp: TS, signature: `v1,${signature}` }, body: BODY, now: NOW })).toBe('no-key');
  });
});
