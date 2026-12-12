// The hmac-sha256 check moved off Node's crypto and Buffer (a WebAssembly
// component has neither). The old check is kept here, whole, as the reference,
// and the new one must answer the same, reason included, for every request.
// Nothing in the module's source is used to make the reference: Node's
// `createHmac`, `timingSafeEqual` and `Buffer`.

import { createHmac, timingSafeEqual } from 'node:crypto';

import { lenientBase64 } from '../lenient_base64';
import { verify, type Signed, type Signing, type Verdict } from '../signing';

type Hmac = Extract<Signing, { scheme: 'hmac-sha256' }>;

function oldVerify(signing: Hmac, request: Signed): Verdict {
  const presented = request.header(signing.header)?.trim().replace(/^sha256=/i, '');
  if (presented === undefined || presented === '') return { ok: false, reason: `no ${signing.header} header` };
  const decoded = signing.encoding === 'hex' ? (/^[0-9a-f]+$/i.test(presented) ? Buffer.from(presented, 'hex') : Buffer.alloc(0)) : Buffer.from(presented, 'base64');
  const expected = createHmac('sha256', signing.secret).update(request.bytes).digest();
  const same = expected.length === decoded.length && timingSafeEqual(expected, decoded);
  return same ? { ok: true } : { ok: false, reason: 'the signature does not match the secret' };
}

/** A small seeded generator, so a failure names the same input on every run. */
function seeded(seed: number): () => number {
  let state = seed >>> 0;
  return () => {
    state = (state + 0x6d2b79f5) >>> 0;
    let t = state;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const SECRETS = ['s3cret', 'sécrèt-κλειδί-🔑', '', 'k'.repeat(100), 'a b\n'];
const BODIES: Uint8Array[] = [
  Buffer.from('{"id":"pay_1","amount":1200}'),
  Buffer.alloc(0),
  Buffer.from('{"name":"Zoë 日本語 🎉"}'),
  Uint8Array.from([0xff, 0xfe, 0x00, 0x80, 0x7f]),
];
const HEADER = 'x-signature';
const NOW = 1_800_000_000;

let compared = 0;
let accepted = 0;

function agree(signing: Hmac, bytes: Uint8Array, headers: Record<string, string>, what: string): void {
  const request: Signed = { header: (name) => headers[name.toLowerCase()], bytes };
  const old = oldVerify(signing, request);
  expect({ what, verdict: verify(signing, request, NOW) }).toEqual({ what, verdict: old });
  compared++;
  if (old.ok) accepted++;
}

const signingOf = (secret: string, encoding: 'hex' | 'base64'): Hmac => ({ scheme: 'hmac-sha256', secret, header: HEADER, encoding });
const digest = (secret: string, body: Uint8Array, encoding: 'hex' | 'base64') => createHmac('sha256', secret).update(body).digest(encoding);

/** Every way a sender's header may differ from the right signature, as text. */
function variants(right: string, encoding: 'hex' | 'base64'): Record<string, string> {
  const flipped = (text: string, at: number) => text.slice(0, at) + (text[at] === 'A' ? 'B' : 'A') + text.slice(at + 1);
  const bytes = Buffer.from(right, encoding);
  const flippedBytes = (at: number) => Buffer.from(bytes.map((byte, i) => (i === at ? byte ^ 1 : byte))).toString(encoding);
  const out: Record<string, string> = {
    right,
    prefixed: `sha256=${right}`,
    'prefixed, upper case': `SHA256=${right}`,
    'prefixed twice': `sha256=sha256=${right}`,
    'spaces around': `  ${right}\t`,
    'prefixed, spaces around': ` sha256=${right} `,
    'space after the prefix': `sha256= ${right}`,
    empty: '',
    'prefix only': 'sha256=',
    'one byte off, first': flippedBytes(0),
    'one byte off, last': flippedBytes(bytes.length - 1),
    'one character off': flipped(right, 3),
    'one byte short': bytes.subarray(0, 31).toString(encoding),
    'one byte long': Buffer.concat([bytes, Buffer.from([0])]).toString(encoding),
    'one character short': right.slice(0, -1),
    'one character long': `${right}a`,
    'two characters long': `${right}ab`,
    'upper case': right.toUpperCase(),
    'lower case': right.toLowerCase(),
    'swapped case': [...right].map((c) => (c === c.toUpperCase() ? c.toLowerCase() : c.toUpperCase())).join(''),
    'the other encoding': digest('x', bytes, encoding === 'hex' ? 'base64' : 'hex'),
    'hex digest': bytes.toString('hex'),
    'base64 digest': bytes.toString('base64'),
    'base64 without padding': bytes.toString('base64').replace(/=+$/, ''),
    'base64 url safe': bytes.toString('base64url'),
    'base64 url safe, padded': bytes.toString('base64url') + '=',
    'base64 with a line break': `${bytes.toString('base64').slice(0, 10)}\n${bytes.toString('base64').slice(10)}`,
    'base64 with spaces': bytes.toString('base64').replace(/(.{8})/g, '$1 '),
    'base64 with garbage after the padding': `${bytes.toString('base64')}garbage`,
    'base64 with an extra equals sign': `${bytes.toString('base64').slice(0, 20)}=${bytes.toString('base64').slice(20)}`,
    'base64 with characters above U+00FF': `${bytes.toString('base64').slice(0, 8)}Ł中${bytes.toString('base64').slice(8)}`,
    'a character above U+00FF that reads as a letter': right.slice(0, 5) + String.fromCharCode(0x100 + right.charCodeAt(5)) + right.slice(6),
    'hex with an odd digit': `${bytes.toString('hex')}a`,
    'hex with a bad pair': `${bytes.toString('hex').slice(0, 10)}zz${bytes.toString('hex').slice(10)}`,
    'hex with 0x': `0x${bytes.toString('hex')}`,
    'hex with a colon between pairs': bytes.toString('hex').replace(/(..)/g, '$1:').slice(0, -1),
    'one hex digit': 'a',
    'one character': 'A',
    'only equals signs': '====',
    'only whitespace': '   ',
    'a non ASCII letter': 'é',
  };
  return out;
}

describe('the hmac-sha256 check answers as it did on Node crypto and Buffer', () => {
  it.each(['hex', 'base64'] as const)('every scheme option, encoding %s, for every secret and body', (encoding) => {
    for (const secret of SECRETS) {
      for (const body of BODIES) {
        const signing = signingOf(secret, encoding);
        const right = digest(secret, body, encoding);
        for (const [what, header] of Object.entries(variants(right, encoding))) {
          const label = `${encoding} ${JSON.stringify(secret)} body of ${body.length} bytes: ${what}`;
          agree(signing, body, { [HEADER]: header }, label);
        }
        agree(signing, body, {}, `${label(encoding, secret, body)}: no header`);
        // A signature over another body, and over the same body with another secret, are refused alike.
        agree(signing, body, { [HEADER]: digest(secret, Buffer.from('other'), encoding) }, `${label(encoding, secret, body)}: another body`);
        agree(signing, body, { [HEADER]: digest(`${secret}x`, body, encoding) }, `${label(encoding, secret, body)}: another secret`);
      }
    }
  });

  it('a right signature is accepted and the header name is read in lower case', () => {
    for (const encoding of ['hex', 'base64'] as const) {
      const body = BODIES[0];
      const request: Signed = { header: (name) => ({ [HEADER]: digest('s3cret', body, encoding) })[name], bytes: body };
      expect(verify(signingOf('s3cret', encoding), request, NOW)).toEqual({ ok: true });
    }
  });

  it('seeded fuzz: 40,000 headers made by mutating the right signature, old and new answer alike', () => {
    const random = seeded(20261212);
    const pool = ['A', 'z', 'Q', '0', '9', '=', '-', '_', '+', '/', ' ', '\n', '\t', 'Ā', 'Ł', '中', '\ud83d', 'é', 'f', 'F', 'g', 'x'];
    const pick = <T>(items: readonly T[]) => items[Math.floor(random() * items.length)];
    for (let n = 0; n < 40_000; n++) {
      const encoding = n % 2 === 0 ? 'hex' : 'base64';
      const secret = pick(SECRETS);
      const body = pick(BODIES);
      let header = digest(secret, body, encoding);
      for (let step = Math.floor(random() * 4); step >= 0; step--) {
        const at = Math.floor(random() * (header.length + 1));
        switch (Math.floor(random() * 7)) {
          case 0: header = header.slice(0, at) + header.slice(at + 1); break;
          case 1: header = header.slice(0, at) + pick(pool) + header.slice(at); break;
          case 2: header = header.slice(0, at) + pick(pool) + header.slice(at + 1); break;
          case 3: header = header.slice(0, at); break;
          case 4: header += pick(pool); break;
          case 5: header = `sha256=${header}`; break;
          default: header = random() < 0.5 ? header.toUpperCase() : header.toLowerCase();
        }
      }
      agree(signingOf(secret, encoding), body, { [HEADER]: header }, `fuzz ${n}: ${encoding} ${JSON.stringify(header)}`);
    }
  });

  it('how many inputs were compared', () => {
    // Run last in this file: the other tests have added their inputs.
    console.log(`signing: ${compared} inputs compared, old against new (${accepted} accepted by both)`);
    expect(compared).toBeGreaterThan(40_000);
    // The reference accepted some of the lenient readings (no padding, URL safe, odd hex), so they are pinned too, not only the refusals.
    expect(accepted).toBeGreaterThan(200);
  });
});

function label(encoding: string, secret: string, body: Uint8Array): string {
  return `${encoding} ${JSON.stringify(secret)} body of ${body.length} bytes`;
}

describe('lenientBase64 reads text as Buffer.from(text, "base64") does', () => {
  it('on 60,000 seeded inputs: ASCII letters, =, -, _, white space, and characters above U+00FF', () => {
    const random = seeded(7);
    const alphabet = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=-_ \t\r\n.,!*ĀŁš中€😀￿éÿ\u0000';
    const valid = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
    for (let n = 0; n < 60_000; n++) {
      const length = Math.floor(random() * 48);
      // Two thirds of the inputs are mostly valid base64 with a few strange characters, the rest are anything.
      const source = n % 3 === 0 ? alphabet : valid;
      let text = '';
      for (let i = 0; i < length; i++) text += source[Math.floor(random() * source.length)];
      if (n % 3 !== 0) for (let strange = Math.floor(random() * 3); strange > 0; strange--) {
        const at = Math.floor(random() * (text.length + 1));
        text = text.slice(0, at) + alphabet[Math.floor(random() * alphabet.length)] + text.slice(at);
      }
      expect({ text, bytes: [...lenientBase64(text)] }).toEqual({ text, bytes: [...Buffer.from(text, 'base64')] });
    }
  });

  it('on every length of padded, unpadded and URL safe base64 of random bytes', () => {
    const random = seeded(11);
    for (let length = 0; length <= 70; length++) {
      const bytes = Buffer.from(Array.from({ length }, () => Math.floor(random() * 256)));
      for (const text of [bytes.toString('base64'), bytes.toString('base64').replace(/=+$/, ''), bytes.toString('base64url')]) {
        expect([...lenientBase64(text)]).toEqual([...Buffer.from(text, 'base64')]);
      }
      expect([...lenientBase64(bytes.toString('base64'))]).toEqual([...bytes]);
    }
  });
});
