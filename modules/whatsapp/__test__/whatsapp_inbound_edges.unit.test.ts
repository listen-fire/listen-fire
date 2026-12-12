// WhatsApp's check of a request at its door, on the inputs the main test does
// not try: a verify token that is empty or not ASCII, and a signature header
// that is absent, bare, given twice, or checked against an empty secret. Each
// outcome is also computed by a copy of the check as it was before the kit
// hashed without Node (`node:crypto`, `Buffer`), and the two must agree.

import { createHmac, timingSafeEqual } from 'node:crypto';

import type { CredentialFields, ModuleCredential } from 'module-kit';
import type { InboundCheckInput } from 'movement-engine/public/adapter';

import { adapterInProcess, refusingFiles, refusingKv } from 'module-kit';

import { whatsappModule } from '../index';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const APP_SECRET = 'meta-app-secret';

function load(fields: CredentialFields) {
  const credential: ModuleCredential = { name: 'whatsapp', fields: async () => fields, update: async () => {} };
  return adapterInProcess(whatsappModule, {
    tenant: 'team-1',
    credential,
    fetch: globalThis.fetch,
    log: silent,
    files: refusingFiles('no files'),
    kv: refusingKv('no kv'),
    validateResults: true,
  }).adapter;
}

const own = (webhookVerifyToken?: string): CredentialFields => ({ accessToken: 'TOKEN', phoneNumberId: 'PN-1', ...(webhookVerifyToken !== undefined ? { webhookVerifyToken } : {}) });

// What the check was before: `Buffer` and `timingSafeEqual`.
function oldSameText(expected: string, presented: string): boolean {
  const a = Buffer.from(expected, 'utf-8');
  const b = Buffer.from(presented, 'utf-8');
  return a.length === b.length && timingSafeEqual(a, b);
}

const handshake = (presented: string | undefined): InboundCheckInput => ({
  request: {
    method: 'GET',
    path: '/api/public/webhook-sync/whatsapp/wa',
    query: `hub.mode=subscribe&${presented === undefined ? '' : `hub.verify_token=${encodeURIComponent(presented)}&`}hub.challenge=77`,
    headers: {},
    body: '',
  },
});

describe("Meta's verification handshake (GET)", () => {
  const cases: Array<{ name: string; stored: string | undefined; presented: string | undefined; expected: 'accepted' | 'refused' }> = [
    { name: 'the right token', stored: 'verify-me', presented: 'verify-me', expected: 'accepted' },
    { name: 'a wrong token', stored: 'verify-me', presented: 'verify-you', expected: 'refused' },
    { name: 'the right token in another letter case', stored: 'verify-me', presented: 'Verify-Me', expected: 'refused' },
    { name: 'a token with one more character', stored: 'verify-me', presented: 'verify-me ', expected: 'refused' },
    { name: 'an empty token against a stored one', stored: 'verify-me', presented: '', expected: 'refused' },
    { name: 'no token in the query', stored: 'verify-me', presented: undefined, expected: 'refused' },
    { name: 'an empty token when none is stored', stored: undefined, presented: '', expected: 'refused' },
    { name: 'an empty token when the stored one is empty', stored: '', presented: '', expected: 'refused' },
    { name: 'a blank token when the stored one is blank', stored: '   ', presented: '   ', expected: 'refused' },
    { name: 'the right non ASCII token', stored: 'vérifié-日本語-🔥', presented: 'vérifié-日本語-🔥', expected: 'accepted' },
    { name: 'a non ASCII token that looks the same but is decomposed', stored: 'vérifié', presented: 'vérifié', expected: 'refused' },
    { name: 'a non ASCII token with the same number of characters and other bytes', stored: 'é', presented: 'e', expected: 'refused' },
    { name: 'a non ASCII token with the same length in bytes', stored: 'é', presented: 'ab', expected: 'refused' },
  ];

  it.each(cases)('answers $name', async ({ stored, presented, expected }) => {
    const answer = await load(own(stored)).checkInbound!(handshake(presented));
    expect(answer).toEqual(expected === 'accepted' ? { outcome: 'reply', status: 200, text: '77' } : { outcome: 'refused', status: 403 });
    // The old comparison, where there is a comparison to make.
    if (stored !== undefined && stored.trim() !== '' && presented !== undefined) expect(oldSameText(stored, presented)).toBe(expected === 'accepted');
  });
});

describe("a signed delivery (POST) through the module's own check", () => {
  const BODY = JSON.stringify({ object: 'whatsapp_business_account', entry: [] });
  const sha = (secret: string, body: string) => createHmac('sha256', secret).update(body).digest('hex');
  const post = (headers: Record<string, unknown>, secret: string | undefined, body = BODY, replayed?: boolean): InboundCheckInput =>
    // The header record is typed as text; a header given twice is an array, which only an in-process caller can hand over.
    ({
      request: { method: 'POST', path: '/api/public/webhook-sync/whatsapp/wa', query: '', headers: headers as Record<string, string>, body: Buffer.from(body).toString('base64') },
      ...(secret !== undefined ? { secret } : {}),
      ...(replayed !== undefined ? { replayed } : {}),
    });

  // The outcome the check had before: the header minus its `sha256=`, lower cased, against the hex HMAC.
  function oldOutcome(header: unknown, secret: string | undefined, body = BODY): 'accepted' | 'refused' | 'threw' {
    try {
      if (secret === undefined || secret.trim() === '') return 'refused';
      const presented = ((header as string | undefined) ?? '').replace(/^sha256=/, '');
      return presented === '' || !oldSameText(sha(secret, body), presented.toLowerCase()) ? 'refused' : 'accepted';
    } catch {
      return 'threw';
    }
  }

  async function outcome(input: InboundCheckInput): Promise<'accepted' | 'refused' | 'threw'> {
    try {
      return (await load(own()).checkInbound!(input)).outcome === 'accepted' ? 'accepted' : 'refused';
    } catch {
      return 'threw';
    }
  }

  const good = sha(APP_SECRET, BODY);
  const cases: Array<{ name: string; header: unknown; secret: string | undefined; expected: 'accepted' | 'refused' | 'threw' }> = [
    { name: 'a header with sha256= and the right digest', header: `sha256=${good}`, secret: APP_SECRET, expected: 'accepted' },
    { name: 'a right digest in capitals', header: `sha256=${good.toUpperCase()}`, secret: APP_SECRET, expected: 'accepted' },
    { name: 'a right digest with no sha256= (read as it is)', header: good, secret: APP_SECRET, expected: 'accepted' },
    { name: 'the header absent', header: undefined, secret: APP_SECRET, expected: 'refused' },
    { name: 'sha256= and nothing after it', header: 'sha256=', secret: APP_SECRET, expected: 'refused' },
    { name: 'an empty header', header: '', secret: APP_SECRET, expected: 'refused' },
    { name: 'SHA256= in capitals before the right digest (not stripped)', header: `SHA256=${good}`, secret: APP_SECRET, expected: 'refused' },
    { name: 'sha256= twice', header: `sha256=sha256=${good}`, secret: APP_SECRET, expected: 'refused' },
    { name: 'a digest with a space after it', header: `sha256=${good} `, secret: APP_SECRET, expected: 'refused' },
    { name: 'a digest one character short', header: `sha256=${good.slice(1)}`, secret: APP_SECRET, expected: 'refused' },
    { name: 'a digest of another secret', header: `sha256=${sha('other', BODY)}`, secret: APP_SECRET, expected: 'refused' },
    { name: 'a header given twice (an array), the right digest first', header: [`sha256=${good}`, `sha256=${good}`], secret: APP_SECRET, expected: 'threw' },
    { name: 'an empty secret, with a digest made with the empty key', header: `sha256=${sha('', BODY)}`, secret: '', expected: 'refused' },
    { name: 'a blank secret, with a digest made with it', header: `sha256=${sha('  ', BODY)}`, secret: '  ', expected: 'refused' },
    { name: 'no secret', header: `sha256=${good}`, secret: undefined, expected: 'refused' },
    { name: 'a non ASCII secret with its own digest', header: `sha256=${sha('clé-日本語', BODY)}`, secret: 'clé-日本語', expected: 'accepted' },
    { name: 'a non ASCII secret with the digest of its ASCII look-alike', header: `sha256=${sha('cle-日本語', BODY)}`, secret: 'clé-日本語', expected: 'refused' },
  ];

  it.each(cases)('answers $name', async ({ header, secret, expected }) => {
    const input = post(header === undefined ? {} : { 'x-hub-signature-256': header }, secret);
    expect(await outcome(input)).toBe(expected);
    expect(oldOutcome(header, secret)).toBe(expected);
  });

  it('refuses a delivery signed over another body, and accepts an empty body signed as an empty body (it carries no arrivals)', async () => {
    expect(await outcome(post({ 'x-hub-signature-256': `sha256=${good}` }, APP_SECRET, `${BODY} `))).toBe('refused');
    expect(await outcome(post({ 'x-hub-signature-256': `sha256=${sha(APP_SECRET, '')}` }, APP_SECRET, ''))).toBe('accepted');
    expect(await outcome(post({ 'x-hub-signature-256': `sha256=${good}` }, APP_SECRET, ''))).toBe('refused');
  });

  it('reads the header by name in any letter case, as the host lowercases it', async () => {
    expect(await outcome(post({ 'X-Hub-Signature-256': `sha256=${good}` }, APP_SECRET))).toBe('accepted');
  });
});
