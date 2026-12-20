// The base64 the module sends is pinned against Node's Buffer: the same text for
// the same bytes, at every length from 0 to 200 and at 1 MiB, in the standard
// and the url safe alphabet, with and without lines of 76 columns.

import { toBase64 } from 'module-kit/hashing';

import { decodeBase64, decodeBase64Exactly, encodeBase64Lines, encodeBase64Url } from '../base64';

/** The same bytes every run: a linear congruential generator, not a clock. */
function bytesOfLength(length: number, seed: number): Uint8Array {
  const bytes = new Uint8Array(length);
  let state = seed;
  for (let i = 0; i < length; i++) {
    state = (Math.imul(state, 1664525) + 1013904223) >>> 0;
    bytes[i] = state >>> 24;
  }
  return bytes;
}

const lengths = [...Array.from({ length: 201 }, (_, i) => i), 1024 * 1024];

describe('encoding gives what Buffer gives', () => {
  it.each(lengths)('standard, url safe and in lines, for %i bytes', (length) => {
    const bytes = bytesOfLength(length, length + 1);
    const buffer = Buffer.from(bytes);
    expect(toBase64(bytes)).toBe(buffer.toString('base64'));
    expect(encodeBase64Url(bytes)).toBe(buffer.toString('base64url'));
    expect(encodeBase64Lines(bytes)).toBe((buffer.toString('base64').match(/.{1,76}/g) ?? []).join('\r\n'));
  });

  it('every byte value, so both alphabets use every character', () => {
    const bytes = Uint8Array.from({ length: 256 }, (_, i) => i);
    expect(toBase64(bytes)).toBe(Buffer.from(bytes).toString('base64'));
    expect(encodeBase64Url(bytes)).toBe(Buffer.from(bytes).toString('base64url'));
  });

  it.each(['', 'a', 'Ünïcödé', 'Réunion € 😀'])('the text of a header (%j), as its UTF-8 bytes', (text) => {
    const bytes = new TextEncoder().encode(text);
    expect(toBase64(bytes)).toBe(Buffer.from(text, 'utf8').toString('base64'));
  });

  it('a view onto part of a larger buffer is encoded from its own start', () => {
    const whole = bytesOfLength(100, 7);
    expect(toBase64(whole.subarray(13, 50))).toBe(Buffer.from(whole.subarray(13, 50)).toString('base64'));
  });
});

describe('decoding gives what Buffer gives', () => {
  it.each(lengths)('either alphabet, padded or not, for %i bytes', (length) => {
    const bytes = bytesOfLength(length, length + 3);
    const buffer = Buffer.from(bytes);
    for (const text of [buffer.toString('base64'), buffer.toString('base64url'), buffer.toString('base64').replace(/=+$/, '')]) {
      expect(Buffer.from(decodeBase64(text)).equals(buffer)).toBe(true);
    }
  });

  it('lines are read as one text, whitespace ignored, as Buffer reads them', () => {
    const bytes = bytesOfLength(500, 11);
    const lined = encodeBase64Lines(bytes);
    expect(lined).toContain('\r\n');
    expect(Buffer.from(decodeBase64(lined))).toEqual(Buffer.from(lined, 'base64'));
    expect(Buffer.from(decodeBase64(lined))).toEqual(Buffer.from(bytes));
  });

  it('text with a character that is in neither alphabet reads as Buffer reads it', () => {
    for (const text of ['SGVs*bG8', 'SGVsbG8=trailing', 'SGVs bG8', '', '=', 'S']) {
      expect(Buffer.from(decodeBase64(text))).toEqual(Buffer.from(text, 'base64'));
    }
  });
});

describe('lines', () => {
  it('break every 76 columns, which is every 57 bytes, with no break at the end', () => {
    const lines = encodeBase64Lines(bytesOfLength(57 * 3 + 1, 5)).split('\r\n');
    expect(lines.map((line) => line.length)).toEqual([76, 76, 76, 4]);
    expect(encodeBase64Lines(new Uint8Array(57)).includes('\r\n')).toBe(false);
  });
});

describe('decoding that refuses what it cannot read exactly', () => {
  it.each(lengths)('gives the bytes of either alphabet, padded or not, with or without lines, for %i bytes', (length) => {
    const bytes = bytesOfLength(length, length + 5);
    const buffer = Buffer.from(bytes);
    for (const text of [buffer.toString('base64'), buffer.toString('base64url'), buffer.toString('base64').replace(/=+$/, ''), encodeBase64Lines(bytes), `${encodeBase64Lines(bytes)}\r\n`]) {
      expect(Buffer.from(decodeBase64Exactly(text)).equals(buffer)).toBe(true);
    }
  });

  it.each([
    ['a character in neither alphabet', 'SGVs*bG8=', /U\+002A at character 5/],
    ['a space', 'SGVs bG8=', /U\+0020 at character 5/],
    ['a tab', 'SGVs\tbG8=', /U\+0009 at character 5/],
    ['a character past Latin 1', 'SGVsbG8\u00e9', /U\+00E9 at character 8/],
    ['an = in the middle', 'SGVs=bG8=', /U\+003D at character 5/],
    ['text after the padding', 'SGVsbG8=trailing', /U\+003D at character 8/],
    ['three = at the end', 'SGVsb===', /more than 2/],
    ['padding that does not complete the group', 'SGVsbG8==', /padding/],
    ['padding after a full group', 'SGVs=', /padding/],
    ['a last group of one character', 'SGVsb', /last group of 1 character/],
    ['one character alone', 'S', /last group of 1 character/],
    ['only padding', '=', /padding/],
  ])('refuses %s, saying where', (_label, text, message) => {
    expect(() => decodeBase64Exactly(text)).toThrow(message);
  });

  it('gives no bytes for no text, even with line breaks', () => {
    expect(decodeBase64Exactly('')).toEqual(new Uint8Array());
    expect(decodeBase64Exactly('\r\n')).toEqual(new Uint8Array());
  });
});
