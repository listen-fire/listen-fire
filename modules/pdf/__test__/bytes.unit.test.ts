import { base64Of, latin1Bytes } from '../bytes';

describe('bytes without Buffer', () => {
  it('turns Latin-1 text into the bytes Node does, for characters above ASCII', () => {
    const text = 'Zürich café ÿ \u0080ÿ end\n';
    expect(Array.from(latin1Bytes(text))).toEqual(Array.from(Buffer.from(text, 'latin1')));
  });

  it('turns every character 0 to 255 into the byte Node does', () => {
    const text = String.fromCharCode(...Array.from({ length: 256 }, (_, i) => i));
    expect(Array.from(latin1Bytes(text))).toEqual(Array.from(Buffer.from(text, 'latin1')));
  });

  it('keeps the low byte of a character above 255, as Node does', () => {
    const text = 'a\u0100b\u0141\u20ac\u4e2d\uffff';
    expect(Array.from(latin1Bytes(text))).toEqual(Array.from(Buffer.from(text, 'latin1')));
  });

  it('answers the base64 Node does for every byte value', () => {
    const all = new Uint8Array(256).map((_, i) => i);
    expect(base64Of(all)).toBe(Buffer.from(all).toString('base64'));
    expect(base64Of(new Uint8Array(0))).toBe('');
    expect(base64Of(latin1Bytes('Zürich café'))).toBe(Buffer.from('Zürich café', 'latin1').toString('base64'));
  });

  it('answers a 1 MB input the same as Node', () => {
    const text = Array.from({ length: 1 << 20 }, (_, i) => String.fromCharCode((i * 7) % 256)).join('');
    const answer = base64Of(latin1Bytes(text));
    expect(answer).toBe(Buffer.from(text, 'latin1').toString('base64'));
  });
});
