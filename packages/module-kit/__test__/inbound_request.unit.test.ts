// What a module reads of the request its host hands `checkInbound`. Whether
// the host is replaying its own capture is the host's call alone: it is read
// from the call's `replayed`, never from the request a sender controls.

import { WireCheckInboundInput } from 'engine-contracts';

import { inboundRequest } from '../inbound';

const request = (extra: Record<string, unknown> = {}) =>
  WireCheckInboundInput.parse({
    request: {
      method: 'post',
      path: '/hooks/stripe/acme',
      query: 'replayed=true',
      headers: { replayed: 'true', 'X-Replayed': 'true' },
      body: Buffer.from('{"replayed":true}').toString('base64'),
    },
    ...extra,
  });

describe('inboundRequest', () => {
  it('is a replay only when the host says so', () => {
    expect(inboundRequest(request({ replayed: true })).replayed).toBe(true);
    expect(inboundRequest(request({ replayed: false })).replayed).toBe(false);
    expect(inboundRequest(request()).replayed).toBe(false);
  });

  it('is not a replay for anything the sender put in the request', () => {
    const read = inboundRequest(request());
    expect(read.query['replayed']).toBe('true');
    expect(read.header('replayed')).toBe('true');
    expect(read.json()).toEqual({ replayed: true });
    expect(read.replayed).toBe(false);
  });

  it('is not a replay for a field of the call that is not `replayed`', () => {
    expect(inboundRequest(request({ replay: true, request_replayed: true })).replayed).toBe(false);
    expect(WireCheckInboundInput.safeParse({ ...request(), replayed: 'yes' }).success).toBe(false);
  });
});

// The envelope's body was read with Node's `Buffer.from(body, 'base64')` and
// `toString('utf-8')`. The kit now reads it with no Node type; these run the
// old reading beside the new over many bodies, including malformed ones.
const bodyOf = (body: string) => inboundRequest(WireCheckInboundInput.parse({ request: { method: 'POST', path: '/', query: '', headers: {}, body } }));
const oldBytes = (body: string) => Buffer.from(body, 'base64');

function seeded(seed: number): () => number {
  let state = seed;
  return () => {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    return state / 2 ** 32;
  };
}

describe('inboundRequest reads the body as Node did', () => {
  const lenient = ['', 'YQ==', 'YQ', 'YQ=', 'Y', '=YQ', 'YQ==YQ==', 'YQ=Q', 'Y Q\n==', 'Y!Q=', '-_-_', '+/+/', 'YWJj=YWJj', 'YWJjZ', 'YWJjZA', '====', 'YW=Jj', 'YWJj\u00e9YWJj', ' YWJj\r\n', 'YWJj\u{1F525}ZA==', 'YWJj\ud83dZA==', 'YWJj\ude00ZA==', 'YWJj\u2603ZA==', 'ab\u0100cd', '\u0000YQ'];

  it.each(lenient)('the bytes of %j are the same as Node reads', (body) => {
    expect(Array.from(bodyOf(body).bytes)).toEqual(Array.from(oldBytes(body)));
  });

  // Node reads each UTF-16 code unit of the text by its low byte, so a
  // character above U+00FF acts as the character its low byte is: U+0141 as
  // `A`, U+013D as `=` (the end), U+0100 as a skipped one. Each row is a text
  // whose reading was run on Node 24 and differs from reading whole units.
  const lowByte = [
    '\u0141QUJ', 'QU\u0141J', '\u2b41QUJD', 'QU\ud800JD', 'QU\ud841JD', 'QUJD\ud800QUJD', 'QUJ\u013dQUJD', '\uff41\uff42', 'Q\u0100UJD', 'QUJD\ud83dQUJD',
    '\ud800QUJD', '\udc00QUJD', '\udc41QUJ', 'QU\udc41JD', 'QU\ud83d\ude00JD', '\ud83d\ude00QUJD', 'QUJD\ud83d\ude00', 'QUJD\ud800', 'QUJD\udc00', 'QUJD\udc41',
    'QU\u0f2bJD', 'Q\u012bUJ', '\u0130QUJ', '\u0161QUJ', '\u012bUJD', 'QU\u012dJD', 'QU\u012fJD', 'QU\u0120JD', 'QU\u0109JD', 'QU\u0300JD',
    'QU\u0361JD', '\u0141\u0141\u0141\u0141', '\u012b\u012b', 'QUJD\u013dQUJD', 'QUJD\u1d3dQUJD', 'a\u0100b', 'QU\u012bJD\u013d', '\u0120\u0120QUJD', 'QU\u0f20JD', 'QU\u012eJD',
  ];

  it.each(lowByte)('the bytes of %j, a character above U+00FF read by its low byte, are the same as Node reads', (body) => {
    expect(Array.from(bodyOf(body).bytes)).toEqual(Array.from(oldBytes(body)));
  });

  it('are the same as Node reads for a character of every low byte class above U+00FF, a lone surrogate included, at the start, middle and end', () => {
    const lowBytes = [0x41, 0x5a, 0x61, 0x7a, 0x30, 0x39, 0x2b, 0x2f, 0x2d, 0x5f, 0x3d, 0x20, 0x0a, 0x21, 0x00, 0xe9, 0xff];
    for (const high of [0x01, 0x20, 0xd8, 0xdb, 0xdc, 0xdf, 0xff]) {
      for (const low of lowBytes) {
        const unit = String.fromCharCode((high << 8) | low);
        for (const body of [`QU${unit}JD`, `${unit}QUJD`, `QUJD${unit}`, unit.repeat(4), `${unit}${unit}QU`, `QUJD${unit}QUJD`]) {
          expect(Array.from(bodyOf(body).bytes)).toEqual(Array.from(oldBytes(body)));
        }
      }
    }
  });

  // Each class draws from its own pool; the counts are what one run makes.
  const base = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/-_=  \n\r\t!.\u00e9\0';
  const wide = ['\u0100', '\u0141', '\u0161', '\u012b', '\u0130', '\u0120', '\u0f2b', '\u2b41', '\u013d', '\u1d3d', '\u012d', '\u012f', '\u0109', '\u0125', '\u0300', '\u0361', '\uff41', '\u2603', '\u{1F525}'];
  const surrogates = ['\ud800', '\ud83d', '\ud841', '\udbff', '\udc00', '\udc41', '\ude00', '\udfff', '\ud83d\ude00', '\ud800\udc41'];
  const classes: Array<{ name: string; count: number; pool: string[]; lengths: [number, number] }> = [
    { name: 'ascii and Latin-1, 0 to 23 characters', count: 20_000, pool: Array.from(base), lengths: [0, 24] },
    { name: 'characters above U+00FF, 0 to 23 characters', count: 20_000, pool: [...Array.from(base), ...wide], lengths: [0, 24] },
    { name: 'lone and paired surrogates, 0 to 23 characters', count: 10_000, pool: [...Array.from(base), ...surrogates], lengths: [0, 24] },
    { name: 'everything, 24 to 199 characters', count: 3_000, pool: [...Array.from(base), ...wide, ...surrogates], lengths: [24, 200] },
    { name: 'everything, 4090 to 4109 characters', count: 300, pool: [...Array.from(base), ...wide, ...surrogates], lengths: [4090, 4110] },
    { name: 'everything, 100000 characters', count: 5, pool: [...Array.from(base), ...wide, ...surrogates], lengths: [100_000, 100_001] },
  ];

  it.each(classes)('are the same as Node reads for $count random bodies of $name', ({ count, pool, lengths: [from, to] }) => {
    const next = seeded(7 + from + count);
    for (let n = 0; n < count; n++) {
      const length = from + Math.floor(next() * (to - from));
      const body = Array.from({ length }, () => pool[Math.floor(next() * pool.length)]).join('');
      expect(Array.from(bodyOf(body).bytes)).toEqual(Array.from(oldBytes(body)));
    }
  });

  it('text, json and form are the same as Node read them for any bytes, a byte order mark and invalid UTF-8 included', () => {
    const next = seeded(11);
    const interesting = [0x00, 0x41, 0x7f, 0x80, 0xbf, 0xc0, 0xc2, 0xe0, 0xe2, 0x82, 0xac, 0xed, 0xa0, 0xef, 0xbb, 0xf0, 0x9f, 0x94, 0xf4, 0xf5, 0xff, 0x22, 0x3d, 0x26, 0x7b, 0x7d];
    for (let n = 0; n < 5_000; n++) {
      const bytes = Buffer.from(Array.from({ length: Math.floor(next() * 12) }, () => interesting[Math.floor(next() * interesting.length)]));
      const read = bodyOf(bytes.toString('base64'));
      expect(read.text()).toBe(bytes.toString('utf-8'));
      expect(read.form()).toEqual(Object.fromEntries(new Map(Array.from(new URLSearchParams(bytes.toString('utf-8'))).reverse())));
    }
  });

  it('keeps a leading byte order mark in the text, so a body that starts with one is not valid JSON, as before', () => {
    const body = Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from('{"a":1}')]).toString('base64');
    expect(bodyOf(body).text().charCodeAt(0)).toBe(0xfeff);
    expect(bodyOf(body).json()).toBeUndefined();
  });

  it('answers a body that is not JSON with undefined and an empty body with empty bytes', () => {
    expect(bodyOf(Buffer.from('not json').toString('base64')).json()).toBeUndefined();
    expect(bodyOf('').bytes.length).toBe(0);
    expect(bodyOf('').text()).toBe('');
  });
});
