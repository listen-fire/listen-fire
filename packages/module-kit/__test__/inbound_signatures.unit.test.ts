// The inbound signature checks the kit holds, now over the kit's own hashing:
// each accepts what `node:crypto` signs, and refuses a signature off by one
// byte, of the wrong length, or stale, exactly as it did when it called
// `node:crypto` itself.

import { createHmac, timingSafeEqual } from 'node:crypto';

import { hmacSha256Hex, sameText } from '../inbound';
import { verifyStripeSignature, type SignatureVerdict, type SignedBytes, type SignedRequest } from '../stripe_signature';

const SECRET = 'whsec_test_secret';
const BODY = '{"id":"evt_1","note":"café 日本語 🔥"}';
const NOW = 1_800_000_000;

const nodeHex = (secret: string, data: string | Buffer) => createHmac('sha256', secret).update(data).digest('hex');
const request = (header: string | undefined, body = BODY): SignedRequest => ({
  header: (name) => (name === 'stripe-signature' ? header : undefined),
  bytes: Buffer.from(body, 'utf-8'),
});
const verify = (header: string | undefined, body = BODY): SignatureVerdict => verifyStripeSignature(request(header, body), { secret: SECRET, nowSeconds: NOW });
const nodeStripe = (at: number, body = BODY) => nodeHex(SECRET, `${at}.${body}`);
const flipLast = (hex: string) => hex.slice(0, -1) + (hex.endsWith('0') ? '1' : '0');

describe('Stripe signatures, made with node:crypto', () => {
  it('verifies one made by node:crypto', () => {
    expect(verify(`t=${NOW},v1=${nodeStripe(NOW)}`)).toEqual({ ok: true });
  });

  it('refuses one off by one byte, in the first byte or the last', () => {
    const good = nodeStripe(NOW);
    const first = (good[0] === '0' ? '1' : '0') + good.slice(1);
    for (const bad of [flipLast(good), first]) expect(verify(`t=${NOW},v1=${bad}`)).toEqual({ ok: false, reason: 'the signature does not match the secret' });
  });

  it('refuses one of the wrong length', () => {
    const good = nodeStripe(NOW);
    for (const bad of [good.slice(0, 62), good.slice(0, 32), `${good}00`, `${good}${good}`]) {
      expect(verify(`t=${NOW},v1=${bad}`)).toEqual({ ok: false, reason: 'the signature does not match the secret' });
    }
    expect(verify(`t=${NOW},v1=`)).toEqual({ ok: false, reason: 'the signature does not match the secret' });
  });

  it('reads hex in either letter case', () => {
    expect(verify(`t=${NOW},v1=${nodeStripe(NOW).toUpperCase()}`)).toEqual({ ok: true });
  });

  it('refuses a stale timestamp, and one signed for another body', () => {
    expect(verify(`t=${NOW - 301},v1=${nodeStripe(NOW - 301)}`)).toEqual({ ok: false, reason: 'the signature is older than 300 seconds' });
    expect(verify(`t=${NOW},v1=${nodeStripe(NOW)}`, BODY.replace('evt_1', 'evt_2')).ok).toBe(false);
  });

  it('keeps the old reading of an odd length: the last half byte is not read', () => {
    // `Buffer.from(hex, 'hex')` drops a trailing digit, so a signature with one extra digit has always matched.
    expect(verify(`t=${NOW},v1=${nodeStripe(NOW)}f`)).toEqual({ ok: true });
    expect(verify(`t=${NOW},v1=${flipLast(nodeStripe(NOW))}f`).ok).toBe(false);
  });

  // The check as it was written over `node:crypto`, run on the same inputs as the kit's.
  function legacy(header: string, body: string): SignatureVerdict {
    if (header.trim() === '') return { ok: false, reason: 'no stripe-signature header' };
    const parts = header.split(',').map((part) => {
      const [key, value] = part.trim().split('=', 2);
      return { key, value };
    });
    const timestamp = parts.find((part) => part.key === 't')?.value;
    const signatures = parts.flatMap((part) => (part.key === 'v1' && part.value !== undefined ? [part.value] : []));
    if (timestamp === undefined || !/^\d+$/.test(timestamp) || signatures.length === 0) return { ok: false, reason: 'the stripe-signature header has no t= and v1=' };
    const expected = createHmac('sha256', SECRET).update(Buffer.concat([Buffer.from(`${timestamp}.`, 'utf-8'), Buffer.from(body, 'utf-8')])).digest();
    const matches = (signature: string) => {
      const presented = /^[0-9a-f]+$/i.test(signature) ? Buffer.from(signature, 'hex') : Buffer.alloc(0);
      return presented.length === expected.length && timingSafeEqual(expected, presented);
    };
    if (!signatures.some(matches)) return { ok: false, reason: 'the signature does not match the secret' };
    if (NOW - Number(timestamp) > 300) return { ok: false, reason: 'the signature is older than 300 seconds' };
    return { ok: true };
  }

  it('answers every malformed header as the old check did', () => {
    const good = nodeStripe(NOW);
    const odd = ['', ' ', 'v1=', 't=', `t=${NOW}`, `v1=${good}`, `t=x,v1=${good}`, `t=-5,v1=${good}`, `t=${NOW},v1`, `t=${NOW},v1==${good}`, `t=${NOW},v1=${good}=`, `t=${NOW}, v1=${good}`, `t=${NOW} ,v1=${good}`, `T=${NOW},v1=${good}`, `t=${NOW},V1=${good}`, `t=${NOW},v1=${good},v1=${good}`, `t=${NOW},v1=zz,v1=${good}`, `t=${NOW},v1=${good}\n`, `t=${NOW},v1=0x${good}`, `t=${NOW},v1=${good.slice(0, 63)}`, `t=${NOW},v1=${good}0`, `t=${NOW},v1=${good}00`, `t=${NOW},v1=${good.replace(/./, 'g')}`, `t=${NOW},v1=${good.toUpperCase().slice(0, 63)}`, `t=${NOW},v1=${'0'.repeat(64)},v1=${good}`, `t=${NOW - 300},v1=${nodeStripe(NOW - 300)}`, `t=${NOW - 301},v1=${nodeStripe(NOW - 301)}`, `t=${NOW + 1000},v1=${nodeStripe(NOW + 1000)}`, `t=007,v1=${nodeStripe(7)}`];
    for (const header of odd) expect({ header, verdict: verify(header) }).toEqual({ header, verdict: legacy(header, BODY) });
  });

  it('verifies when the body is a plain Uint8Array, not a Buffer', () => {
    const signed: SignedBytes = { header: () => `t=${NOW},v1=${nodeStripe(NOW)}`, bytes: new Uint8Array(Buffer.from(BODY, 'utf-8')) };
    expect(verifyStripeSignature(signed, { secret: SECRET, nowSeconds: NOW })).toEqual({ ok: true });
  });
});

describe('a hex HMAC signature compared as text (WhatsApp, GitHub shape)', () => {
  // The call shape of `modules/whatsapp`: the presented hex is lower cased by the caller.
  const check = (presented: string, body: Buffer, secret = 'app-secret') => sameText(hmacSha256Hex(secret, body), presented.toLowerCase());
  const body = Buffer.from('{"entry":[{"text":"café 日本語"}]}', 'utf-8');

  it('hmacSha256Hex is node:crypto for text and for bytes, key and data', () => {
    expect(hmacSha256Hex('app-secret', body)).toBe(nodeHex('app-secret', body));
    expect(hmacSha256Hex('clé', 'données')).toBe(nodeHex('clé', 'données'));
    expect(hmacSha256Hex(Buffer.from('clé'), Buffer.from('données'))).toBe(nodeHex('clé', 'données'));
    expect(hmacSha256Hex('', '')).toBe(nodeHex('', ''));
  });

  it('accepts what node:crypto signs, in either letter case', () => {
    const signature = nodeHex('app-secret', body);
    expect(check(signature, body)).toBe(true);
    expect(check(signature.toUpperCase(), body)).toBe(true);
  });

  it('refuses a signature off by one byte, or of the wrong length, without throwing', () => {
    const signature = nodeHex('app-secret', body);
    for (const bad of [flipLast(signature), signature.slice(0, 63), `${signature}0`, '', 'x']) expect(check(bad, body)).toBe(false);
    expect(check(signature, Buffer.from('another body'))).toBe(false);
    expect(check(signature, body, 'another secret')).toBe(false);
  });

  it('sameText is exact on case and on non ASCII text, and false for unequal lengths', () => {
    expect(sameText('abc', 'abc')).toBe(true);
    expect(sameText('abc', 'ABC')).toBe(false);
    expect(sameText('café', 'café')).toBe(true);
    expect(sameText('café', 'cafe')).toBe(false);
    expect(sameText('abc', 'abcd')).toBe(false);
    expect(sameText('', '')).toBe(true);
    // The same number of bytes (two), different bytes.
    expect(sameText('é', 'ab')).toBe(false);
  });
});
