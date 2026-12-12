import { base64Of, latin1Bytes } from '../bytes';

describe('bytes without Buffer', () => {
  it('turns Latin-1 text into the bytes Node does, for characters above ASCII', () => {
    const text = 'Zürich café ÿ \u0080ÿ end\n';
    expect(Array.from(latin1Bytes(text))).toEqual(Array.from(Buffer.from(text, 'latin1')));
  });

  it('answers the base64 Node does for every byte value', () => {
    const all = new Uint8Array(256).map((_, i) => i);
    expect(base64Of(all)).toBe(Buffer.from(all).toString('base64'));
    expect(base64Of(new Uint8Array(0))).toBe('');
    expect(base64Of(latin1Bytes('Zürich café'))).toBe(Buffer.from('Zürich café', 'latin1').toString('base64'));
  });

  it('answers a 1 MB input the same as Node, and quickly', () => {
    const text = Array.from({ length: 1 << 20 }, (_, i) => String.fromCharCode((i * 7) % 256)).join('');
    const started = Date.now();
    const answer = base64Of(latin1Bytes(text));
    const took = Date.now() - started;
    expect(answer).toBe(Buffer.from(text, 'latin1').toString('base64'));
    expect(took).toBeLessThan(1000);
  });
});
