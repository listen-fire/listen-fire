// Mailgun's signature check on the module kit's hashing gives the answers the
// check over Node's crypto gave (`@lf/email` 0.14.1): the signature below is
// computed the old way, with `createHmac`.

import { createHmac } from 'node:crypto';

import { mailgunSignatureVerifies } from '../form';

const sign = (key: string, timestamp: string, token: string) => createHmac('sha256', key).update(timestamp + token).digest('hex');

describe('mailgunSignatureVerifies', () => {
  it.each([
    ['an ASCII key', 'key-0123456789abcdef'],
    ['a key that is not ASCII', 'clé-ünïcode-🔑'],
    ['an empty key', ''],
  ])('accepts the signature Node computes with %s, and refuses one character off', (_name, key) => {
    const signature = sign(key, '1760000000', 'tok-1');
    expect(mailgunSignatureVerifies({ timestamp: '1760000000', token: 'tok-1', signature }, key)).toBe(true);
    const offByOne = `${signature[0] === 'a' ? 'b' : 'a'}${signature.slice(1)}`;
    expect(mailgunSignatureVerifies({ timestamp: '1760000000', token: 'tok-1', signature: offByOne }, key)).toBe(false);
  });

  it('refuses a signature of another length, in upper case, or over another token, and never throws', () => {
    const signature = sign('k', '1', 't');
    expect(mailgunSignatureVerifies({ timestamp: '1', token: 't', signature: signature.slice(2) }, 'k')).toBe(false);
    expect(mailgunSignatureVerifies({ timestamp: '1', token: 't', signature: signature.toUpperCase() }, 'k')).toBe(false);
    expect(mailgunSignatureVerifies({ timestamp: '1', token: 'u', signature }, 'k')).toBe(false);
    expect(mailgunSignatureVerifies({ timestamp: '1', token: 't', signature: '' }, 'k')).toBe(false);
  });
});
