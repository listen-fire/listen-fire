// Reading addresses off a message.
//
// Shared: `@lf/resend` and `@lf/mailgun` each hold this file, byte for byte
// the same (scripts/check-email-shared.cjs).

import { inboxKeyOf, parseEmailAddress } from '../address';

describe('inboxKeyOf', () => {
  it('reads the plus-suffix, lowercased, from a bare, named or listed recipient, and the empty key for the box itself', () => {
    expect(inboxKeyOf('inbox+deals@acme.test')).toBe('deals');
    expect(inboxKeyOf('Inbox <inbox+INTROS@acme.test>')).toBe('intros');
    expect(inboxKeyOf('ada@acme.test, inbox+customer-support@acme.test')).toBe('customer-support');
    expect(inboxKeyOf('inbox@acme.test')).toBe('');
    expect(inboxKeyOf(undefined)).toBe('');
  });
});

describe('parseEmailAddress', () => {
  it('reads the bare address, lower case, from a named or bare field, and nothing from text with no @', () => {
    expect(parseEmailAddress('"Ada" <Ada@Example.com>')).toBe('ada@example.com');
    expect(parseEmailAddress(' ada@example.com ')).toBe('ada@example.com');
    expect(parseEmailAddress('Ada')).toBeNull();
    expect(parseEmailAddress(undefined)).toBeNull();
  });
});
