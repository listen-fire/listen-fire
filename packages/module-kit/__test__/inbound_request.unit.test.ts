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

  it('are the same as Node reads for 20,000 random bodies, malformed ones included', () => {
    const next = seeded(7);
    const pool = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/-_=  \n\r\t!.\u00e9\u0100\u{1F525}\ud83d\ude00\0';
    const symbols = Array.from(pool);
    for (let n = 0; n < 20_000; n++) {
      const length = Math.floor(next() * 24);
      const body = Array.from({ length }, () => symbols[Math.floor(next() * symbols.length)]).join('');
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
