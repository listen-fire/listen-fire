// The kit's hashing: the published test vectors, the same answers as Node's
// `crypto`, and the byte comparison.

import { createHash, createHmac, randomBytes } from 'node:crypto';

import { fromBase64, fromHex, hmacSha256, sameBytes, sha256, toBase64, toHex, utf8 } from '../hashing';

const bytes = (...values: number[]) => Uint8Array.from(values);
const repeated = (value: number, count: number) => new Uint8Array(count).fill(value);

describe('sha256', () => {
  it.each([
    ['the empty message', '', 'e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855'],
    ['abc', 'abc', 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad'],
    ['the two block message', 'abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq', '248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1'],
    ['a million a', 'a'.repeat(1_000_000), 'cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0'],
  ])('answers the FIPS 180 vector for %s', (_name, message, expected) => {
    expect(toHex(sha256(utf8(message)))).toBe(expected);
  });
});

describe('hmacSha256', () => {
  // RFC 4231, section 4 (test case 5 only checks a truncation, which this does not offer).
  it.each([
    ['test case 1', repeated(0x0b, 20), utf8('Hi There'), 'b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7'],
    ['test case 2', utf8('Jefe'), utf8('what do ya want for nothing?'), '5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843'],
    ['test case 3', repeated(0xaa, 20), repeated(0xdd, 50), '773ea91e36800e46854db8ebd09181a72959098b3ef8c122d9635514ced565fe'],
    ['test case 4', Uint8Array.from({ length: 25 }, (_, i) => i + 1), repeated(0xcd, 50), '82558a389a443c0ea4cc819899f2083a85f0faa3e578f8077a2e3ff46729665b'],
    ['test case 6', repeated(0xaa, 131), utf8('Test Using Larger Than Block-Size Key - Hash Key First'), '60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54'],
    [
      'test case 7',
      repeated(0xaa, 131),
      utf8('This is a test using a larger than block-size key and a larger than block-size data. The key needs to be hashed before being used by the HMAC algorithm.'),
      '9b09ffa71b942fcb27635fbcd5b0e944bfdc63644f0713938a7f51535c3a35e2',
    ],
  ])('answers RFC 4231 %s', (_name, key, data, expected) => {
    expect(toHex(hmacSha256(key, data))).toBe(expected);
  });
});

describe('the same answers as node:crypto', () => {
  const nodeSha = (data: Uint8Array) => createHash('sha256').update(data).digest('hex');
  const nodeHmac = (key: Uint8Array, data: Uint8Array) => createHmac('sha256', key).update(data).digest('hex');
  const message = utf8('Zoë 日本語 🔥 café — "quoted"');

  it('for an empty input and an empty key', () => {
    expect(toHex(sha256(new Uint8Array(0)))).toBe(nodeSha(new Uint8Array(0)));
    expect(toHex(hmacSha256(new Uint8Array(0), new Uint8Array(0)))).toBe(nodeHmac(new Uint8Array(0), new Uint8Array(0)));
  });

  it('for a message that is not ASCII', () => {
    expect(toHex(sha256(message))).toBe(nodeSha(message));
    expect(toHex(hmacSha256(utf8('clé secrète'), message))).toBe(nodeHmac(utf8('clé secrète'), message));
  });

  it('for a Buffer, which is a Uint8Array', () => {
    expect(toHex(hmacSha256(Buffer.from('k'), Buffer.from('m')))).toBe(nodeHmac(utf8('k'), utf8('m')));
  });

  it.each([63, 64, 65, 128, 1000])('for a key of %i bytes (one block is 64)', (length) => {
    const key = randomBytes(length);
    expect(toHex(hmacSha256(key, message))).toBe(nodeHmac(key, message));
  });

  it('for a body of 1 MB', () => {
    const body = randomBytes(1_000_000);
    const key = randomBytes(32);
    expect(toHex(sha256(body))).toBe(nodeSha(body));
    expect(toHex(hmacSha256(key, body))).toBe(nodeHmac(key, body));
  });
});

describe('sameBytes', () => {
  it('is true for equal bytes, empty ones included', () => {
    expect(sameBytes(bytes(1, 2, 3), bytes(1, 2, 3))).toBe(true);
    expect(sameBytes(new Uint8Array(0), new Uint8Array(0))).toBe(true);
  });

  it('is false for bytes that differ, wherever they differ', () => {
    expect(sameBytes(bytes(1, 2, 3), bytes(0, 2, 3))).toBe(false);
    expect(sameBytes(bytes(1, 2, 3), bytes(1, 2, 4))).toBe(false);
    expect(sameBytes(bytes(255), bytes(0))).toBe(false);
  });

  it('is false, not a throw, for different lengths', () => {
    expect(sameBytes(bytes(1, 2, 3), bytes(1, 2))).toBe(false);
    expect(sameBytes(bytes(1, 2), bytes(1, 2, 3))).toBe(false);
    expect(sameBytes(new Uint8Array(0), bytes(0))).toBe(false);
  });
});

describe('hex and base64', () => {
  const sample = Uint8Array.from({ length: 256 }, (_, i) => i);

  it('hex is lower case, and reads either case back', () => {
    expect(toHex(bytes(0, 15, 16, 255))).toBe('000f10ff');
    expect(fromHex('000F10fF')).toEqual(bytes(0, 15, 16, 255));
    expect(fromHex(toHex(sample))).toEqual(sample);
    expect(toHex(sample)).toBe(Buffer.from(sample).toString('hex'));
  });

  it('hex of odd length, or with another character, is undefined', () => {
    for (const text of ['0', 'abc', 'zz', '0g', ' 00', '00\n']) expect(fromHex(text)).toBeUndefined();
    expect(fromHex('')).toEqual(new Uint8Array(0));
  });

  it('base64 matches Buffer for every length from 0 to 6, and for 256 bytes', () => {
    for (let length = 0; length <= 6; length++) {
      const input = sample.slice(0, length);
      expect(toBase64(input)).toBe(Buffer.from(input).toString('base64'));
      expect(fromBase64(toBase64(input))).toEqual(input);
    }
    expect(toBase64(sample)).toBe(Buffer.from(sample).toString('base64'));
    expect(fromBase64(toBase64(sample))).toEqual(sample);
  });

  it('base64 that is not padded standard base64 is undefined', () => {
    for (const text of ['Zg', 'Zg=', 'Z===', 'Zg==Zg==', '@@@@', 'Zm9v\n', 'Zm9v-_8=']) expect(fromBase64(text)).toBeUndefined();
  });
});

describe('utf8', () => {
  it('is what Buffer makes of the text, a lone surrogate included', () => {
    for (const text of ['', 'abc', 'Zoë 日本語 🔥', 'lone \ud800 surrogate']) expect(utf8(text)).toEqual(new Uint8Array(Buffer.from(text, 'utf-8')));
  });
});
