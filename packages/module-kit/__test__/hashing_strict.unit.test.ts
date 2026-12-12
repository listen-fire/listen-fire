// `fromBase64` and `fromHex` are strict where Node's `Buffer.from(text,
// 'base64' | 'hex')` is lenient. A caller porting a `Buffer.from` call must
// check its text first, or it is refused where Node read something.

import { fromBase64, fromHex } from '../hashing';

const nodeBase64 = (text: string) => Array.from(Buffer.from(text, 'base64'));
const nodeHex = (text: string) => Array.from(Buffer.from(text, 'hex'));

describe('fromBase64 is strict where Node is lenient', () => {
  it.each([
    ['no padding', 'YQ'],
    ['padding that is short', 'YQ='],
    ['padding that is long', 'YQ==='],
    ['the URL safe alphabet', '-_-_'],
    ['whitespace inside', 'YW Jj'],
    ['a newline at the end', 'YWJj\n'],
    ['a character outside the alphabet', 'YW!Jj'],
    ['text after the padding', 'YQ==YQ=='],
    ['one character, which spells no byte', 'Y'],
  ])('refuses %s, which Node reads', (_name, text) => {
    expect(fromBase64(text)).toBeUndefined();
  });

  it('is Node that reads these as bytes', () => {
    expect(nodeBase64('YQ')).toEqual([0x61]);
    expect(nodeBase64('-_-_')).toEqual([0xfb, 0xff, 0xbf]);
    expect(nodeBase64('YW Jj')).toEqual([0x61, 0x62, 0x63]);
    expect(nodeBase64('YQ==YQ==')).toEqual([0x61]);
  });

  it('reads what is padded and standard exactly as Node does', () => {
    for (const text of ['', 'YQ==', 'YWI=', 'YWJj', '+/+/', 'AAAA', 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/']) {
      expect(Array.from(fromBase64(text) ?? [-1])).toEqual(nodeBase64(text));
    }
  });
});

describe('fromHex is strict where Node is lenient', () => {
  it.each([
    ['an odd length', 'abc', [0xab]],
    ['a bad pair after good ones', 'abzz12', [0xab]],
    ['whitespace', 'ab cd', [0xab]],
    ['a trailing newline', 'abcd\n', [0xab, 0xcd]],
    ['a 0x prefix', '0xab', []],
  ])('refuses %s, which Node reads up to the fault', (_name, text, node) => {
    expect(fromHex(text)).toBeUndefined();
    expect(nodeHex(text)).toEqual(node);
  });

  it('reads what is whole hex in either letter case exactly as Node does', () => {
    for (const text of ['', 'ab', 'AB', 'aB09', '00ff']) expect(Array.from(fromHex(text) ?? [-1])).toEqual(nodeHex(text));
  });
});
