import { signatureMaxAgeFrom } from '../settings';

describe('the setting signature_max_age_seconds', () => {
  it('is 300 when absent, and a whole number of at least 1 otherwise', () => {
    expect(signatureMaxAgeFrom({})).toBe(300);
    expect(signatureMaxAgeFrom({ signature_max_age_seconds: '3600' })).toBe(3600);
  });

  it.each(['0', '-5', '1.5', 'soon', ''])('fails naming the setting for %j, and never falls back to the default', (value) => {
    expect(() => signatureMaxAgeFrom({ signature_max_age_seconds: value })).toThrow(
      `@lf/webhook: the setting signature_max_age_seconds must be a whole number of seconds, at least 1; it is ${JSON.stringify(value)}.`,
    );
  });
});
