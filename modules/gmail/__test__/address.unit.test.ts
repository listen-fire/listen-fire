// One reader of an address entry: it gives back a display name and a mailbox,
// or a reason it refuses. The header is written from those two parts only.

import { parseAddress, writeAddress, type Address, type AddressReading } from '../address';
import { buildRfc2822 } from '../compose';

const parts = (reading: AddressReading): unknown => (reading.kind === 'address' ? reading.address : reading);

/** Kept apart from the parser on purpose: a test that read quotes with the
 *  module's own reader would agree with it by construction. Counts the
 *  characters that stand outside every quoted string, a `\` inside quotes
 *  escaping the next character. */
function outsideQuotes(header: string): { angleOpen: number; angleClose: number; commas: number; ats: number; quoteOpenAtEnd: boolean } {
  const counts = { angleOpen: 0, angleClose: 0, commas: 0, ats: 0, quoteOpenAtEnd: false };
  let inQuotes = false;
  for (let i = 0; i < header.length; i++) {
    const character = header[i];
    if (inQuotes) {
      if (character === '\\') i += 1;
      else if (character === '"') inQuotes = false;
      continue;
    }
    if (character === '"') inQuotes = true;
    else if (character === '<') counts.angleOpen += 1;
    else if (character === '>') counts.angleClose += 1;
    else if (character === ',') counts.commas += 1;
    else if (character === '@') counts.ats += 1;
  }
  counts.quoteOpenAtEnd = inQuotes;
  return counts;
}

/** A small fixed generator, so a failure names an entry that can be run again. */
function generator(seed: number): () => number {
  let state = seed;
  return () => {
    state = (state * 1103515245 + 12345) % 2147483648;
    return state / 2147483648;
  };
}

const NAME_CHARACTERS = ['a', 'Z', '7', ' ', ' ', '"', '\\', ',', ';', ':', '<', '>', '@', '(', ')', '.', "'", '=', '?', '_', 'é', 'ü', '日', '😀', '!', '#'];

function randomName(next: () => number): string {
  const length = Math.floor(next() * 12);
  return Array.from({ length }, () => NAME_CHARACTERS[Math.floor(next() * NAME_CHARACTERS.length)] ?? 'a').join('');
}

/** Every form the parser is meant to accept, made from one name and mailbox. */
function entriesOf(name: string, mailbox: string): string[] {
  const quotedName = `"${name.replace(/[\\"]/g, '\\$&')}"`;
  return [mailbox, `<${mailbox}>`, `${quotedName} <${mailbox}>`, `${name} <${mailbox}>`, `${mailbox} (${name})`, `${quotedName}<${mailbox}>`];
}

describe('an address is written from its parts', () => {
  it.each<[string, Address, string]>([
    ['no name', { name: '', local: 'rita', domain: 'acme.example' }, 'rita@acme.example'],
    ['a plain name, in quotes', { name: 'Rita Okoye', local: 'rita', domain: 'acme.example' }, '"Rita Okoye" <rita@acme.example>'],
    ['a name with a comma and an @', { name: 'Okoye, Rita @ home', local: 'rita', domain: 'acme.example' }, '"Okoye, Rita @ home" <rita@acme.example>'],
    ['a name with a quote and a backslash, escaped', { name: 'Rita "R" \\ O', local: 'rita', domain: 'acme.example' }, '"Rita \\"R\\" \\\\ O" <rita@acme.example>'],
    ['a name outside ASCII, as one encoded word not in quotes', { name: 'Ana Ruíz', local: 'ana', domain: 'example.com' }, '=?UTF-8?B?QW5hIFJ1w616?= <ana@example.com>'],
  ])('writes %s', (_label, address, written) => {
    expect(writeAddress(address)).toBe(written);
  });

  it('gives back the same parts when what it wrote is read again, with one address outside quotes, for every accepted entry', () => {
    const next = generator(20261221);
    const mailboxes = ['rita@acme.example', 'a.b+c@x-y.example', "o'neil@z.example", 'jo@x.example'];
    let accepted = 0;
    for (let round = 0; round < 400; round++) {
      const mailbox = mailboxes[round % mailboxes.length] ?? 'a@b.example';
      const name = round % 50 === 0 ? mailbox : randomName(next);
      for (const entry of entriesOf(name, mailbox)) {
        const reading = parseAddress(entry);
        if (reading.kind === 'refused') continue;
        accepted += 1;
        const written = writeAddress(reading.address);
        const again = parseAddress(written);
        expect({ entry, again: parts(again) }).toEqual({ entry, again: reading.address });
        const outside = outsideQuotes(written);
        const named = reading.address.name !== '';
        expect({ entry, written, outside }).toEqual({
          entry,
          written,
          outside: { angleOpen: named ? 1 : 0, angleClose: named ? 1 : 0, commas: 0, ats: 1, quoteOpenAtEnd: false },
        });
        if (/[^\x20-\x7e]/.test(reading.address.name)) expect(written.startsWith('=?UTF-8?B?')).toBe(true);
      }
    }
    // The run means something only if most forms were accepted.
    expect(accepted).toBeGreaterThan(1000);
  });

  it('writes a To of several entries that a reader splits into exactly those entries', () => {
    const entries = ['"Okoye, Rita" <rita@acme.example>', 'jo@x.example (Doe, Jo)', '"a<b" <x@y.example>', 'Ana Ruíz <ana@example.com>', 'b@example.com'];
    const raw = buildRfc2822({ from: 'me@example.com', to: entries, bodyText: 'x' });
    const to = /\r\nTo: ((?:[^\r]|\r\n )*)\r\n/.exec(raw)?.[1]?.replace(/\r\n /g, ' ') ?? '';
    const outside = outsideQuotes(to);
    expect(outside.commas).toBe(entries.length - 1);
    expect(outside.angleOpen).toBe(4);
    expect(outside.ats).toBe(entries.length);
    expect(to).toBe('"Okoye, Rita" <rita@acme.example>, "Doe, Jo" <jo@x.example>, "a<b" <x@y.example>, =?UTF-8?B?QW5hIFJ1w616?= <ana@example.com>, b@example.com');
  });
});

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
