// One reader of an address entry: it gives back a display name and a mailbox,
// or a reason it refuses. The header is written from those two parts only.

import { parseAddress, type AddressReading } from '../address';

const parts = (reading: AddressReading): unknown => (reading.kind === 'address' ? reading.address : reading);

describe('an address entry is read into a name and a mailbox', () => {
  it.each([
    ['a bare mailbox', 'rita@acme.example', { name: '', local: 'rita', domain: 'acme.example' }],
    ['a mailbox in angle brackets', '<rita@acme.example>', { name: '', local: 'rita', domain: 'acme.example' }],
    ['an unquoted name', 'Rita Okoye <rita@acme.example>', { name: 'Rita Okoye', local: 'rita', domain: 'acme.example' }],
    ['a quoted name with a comma and an @', '"Okoye, Rita @ home" <rita@acme.example>', { name: 'Okoye, Rita @ home', local: 'rita', domain: 'acme.example' }],
    ['a quoted name with an escaped quote and backslash', '"Rita \\"R\\" \\\\ O" <rita@acme.example>', { name: 'Rita "R" \\ O', local: 'rita', domain: 'acme.example' }],
    ['a quoted name holding angle brackets', '"a<b" <x@y.example>', { name: 'a<b', local: 'x', domain: 'y.example' }],
    ['an empty quoted name', '"" <rita@acme.example>', { name: '', local: 'rita', domain: 'acme.example' }],
    ['a name with no blank before the bracket', 'Rita<rita@acme.example>', { name: 'Rita', local: 'rita', domain: 'acme.example' }],
    ['a name outside ASCII', 'Ana Ruíz <ana@example.com>', { name: 'Ana Ruíz', local: 'ana', domain: 'example.com' }],
    ['a comment after a bare mailbox', 'jo@x.example (Jo Doe)', { name: 'Jo Doe', local: 'jo', domain: 'x.example' }],
    ['a comment with a comma', 'rita@acme.example (Acme, Inc.)', { name: 'Acme, Inc.', local: 'rita', domain: 'acme.example' }],
    ['a comment with no blank before it', 'jo@x.example(Jo)', { name: 'Jo', local: 'jo', domain: 'x.example' }],
    ['a name that is the mailbox itself', 'jo@x.example <jo@x.example>', { name: 'jo@x.example', local: 'jo', domain: 'x.example' }],
    ['an encoded word as the name', '=?UTF-8?B?QW5hIFJ1w616?= <ana@example.com>', { name: 'Ana Ruíz', local: 'ana', domain: 'example.com' }],
    ['a Q encoded word beside plain text', 'Dr =?utf-8?Q?J=C3=BCrgen_M?= <j@example.com>', { name: 'Dr Jürgen M', local: 'j', domain: 'example.com' }],
    ['two encoded words, the blank between them dropped', '=?UTF-8?Q?J=C3=BC?= =?UTF-8?Q?rgen?= <j@example.com>', { name: 'Jürgen', local: 'j', domain: 'example.com' }],
    ['an encoded word inside quotes, kept as written', '"=?UTF-8?B?QQ==?=" <a@b.example>', { name: '=?UTF-8?B?QQ==?=', local: 'a', domain: 'b.example' }],
    ['a word in an unknown charset, kept as written', '=?koi8-r?B?QQ==?= <a@b.example>', { name: '=?koi8-r?B?QQ==?=', local: 'a', domain: 'b.example' }],
    ['every atext character but % and ! in the local part', "a.b+c-d_e#$&'*/=?^`{|}~@b-c.example", { name: '', local: "a.b+c-d_e#$&'*/=?^`{|}~", domain: 'b-c.example' }],
    ['a domain of one label', 'a@localhost', { name: '', local: 'a', domain: 'localhost' }],
  ])('reads %s', (_label, entry, expected) => {
    expect(parts(parseAddress(entry))).toEqual(expected);
  });

  const refusals: Array<[string, string, RegExp]> = [
    ['an empty entry', '', /holds no address/],
    ['a name with no address', 'Rita', /holds no address/],
    ['two addresses with a comma', 'a@b.example, c@d.example', /more than one @/],
    ['two bare addresses with a blank', 'a@b.example c@d.example', /more than one @/],
    ['an address used as a name for another', 'a@b.example <c@d.example>', /name not in quotes/],
    ['two angle groups', 'Bob <x@evil.example> <a@b.example>', /text follows its address/],
    ['two angle groups with a comma', 'A <a@b.example>, C <c@d.example>', /text follows its address/],
    ['text after the angle address', 'Bob <a@b.example> Jr', /text follows its address/],
    ['an angle bracket not closed', 'Bob <a@b.example', /angle bracket is not closed/],
    ['a quote not closed', '"Rita <a@b.example>', /quote in it is not closed/],
    ['a quoted piece inside an unquoted name', 'Rita "Smith, Bob@evil.example" Okoye <a@b.example>', /name not in quotes/],
    ['text after a quoted name', '"Smith, John" Jr <a@b.example>', /text stands beside its quoted name/],
    ['text before a quoted name', 'Jr "Smith, John" <a@b.example>', /name not in quotes/],
    ['two quoted pieces', '"Smith" "John" <a@b.example>', /text stands beside its quoted name/],
    ['an empty quoted name with text beside it', '"" Bob <a@b.example>', /text stands beside its quoted name/],
    ['a backslash at the end of an unquoted name', 'Bob\\ <a@b.example>', /name not in quotes/],
    ['a comment in an unquoted name', 'Bob ("x@evil.example") <a@b.example>', /name not in quotes/],
    ['a colon in an unquoted name', 'Bob: <a@b.example>', /name not in quotes/],
    ['a group', 'friends: a@b.example, c@d.example;', /more than one @/],
    ['a group of one with no blank', 'name:a@b.example', /local part holds a character/],
    ['a group of one ended', 'name: a@b.example;', /local part holds a character/],
    ['a comment holding a quoted address', 'a@b.example("x@evil.example")', /comment holds/],
    ['a comment holding an address', 'a@b.example (x@evil.example)', /comment holds/],
    ['a comment inside a comment', 'a@b.example (a (b) c)', /comment holds/],
    ['text after a comment', 'a@b.example (Jo) x', /text follows its address/],
    ['a quoted local part', '"a b"@c.example', /local part is in quotes/],
    ['a quoted local part in brackets', 'A <"a b"@c.example>', /local part is in quotes/],
    ['a % route', 'a%evil.example@b.example', /route/],
    ['a ! route', 'a!b@c.example', /route/],
    ['an address literal', 'a@[192.0.2.1]', /address literal/],
    ['an empty local part', '@b.example', /local part holds a character/],
    ['an empty local part in brackets', '<@b.example>', /local part holds a character/],
    ['a local part starting with a dot', '.a@b.example', /local part holds a character/],
    ['a local part with two dots together', 'a..b@c.example', /local part holds a character/],
    ['a local part outside ASCII', 'zoë@b.example', /local part holds a character/],
    ['a trailing dot in the domain', 'a@b.example.', /domain is not labels/],
    ['an empty domain', 'a@', /domain is not labels/],
    ['an underscore in the domain', 'a@b_c.example', /domain is not labels/],
    ['a mailbox over 254 characters', `${'a'.repeat(64)}@${'b'.repeat(190)}.example`, /longer than 254 characters/],
    ['an encoded word that decodes to a line break', '=?UTF-8?Q?Bob=0D=0ABcc_x?= <a@b.example>', /decodes to a line break or control character/],
  ];

  it.each(refusals)('refuses %s, saying why without the entry', (_label, entry, reason) => {
    const reading = parseAddress(entry);
    expect(reading.kind).toBe('refused');
    const text = reading.kind === 'refused' ? reading.reason : '';
    expect(text).toMatch(reason);
    expect(text).not.toContain('example');
  });
});
