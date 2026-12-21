// One reader of an address entry: it gives back a display name and a mailbox,
// or a reason it refuses. The header is written from those two parts only.

import { parseAddress, writeAddress, type Address, type AddressReading } from '../address';
import { buildRfc2822 } from '../compose';
import { decodingMailboxes, foldingMailboxes, literalBackslashMailboxes, standardMailboxes } from './fixtures/header_readers';

const parts = (reading: AddressReading): unknown => (reading.kind === 'address' ? reading.address : reading);

/** A small fixed generator, so a failure names an entry that can be run again. */
function generator(seed: number): () => number {
  let state = seed;
  return () => {
    state = (state * 1103515245 + 12345) % 2147483648;
    return state / 2147483648;
  };
}

const base64 = (text: string): string => Buffer.from(text, 'utf8').toString('base64');

/** Pieces a name is made of: plain text, every separator, characters outside
 *  ASCII, control, C1, direction and full width characters, and encoded words
 *  whose payload is a separator or a second address. */
const NAME_PIECES = [
  'a', 'Z', '7', ' ', ' ', ' ', 'Rita', 'Okoye', 'Jo', '.', "'", '-', '!', '#', '_',
  '"', '\\', ',', ';', ':', '<', '>', '@', '(', ')', '=', '?', '[', ']',
  'é', 'ü', '日', '😀', 'Müller',
  '\t', '\u0001', '\u0085', '\u0090', '‮', '⁦', '​', '﻿', '＠', '＜', '，', '＞', '＂', '﹫', '﹤', '﹥',
  '=?utf-8?q?=40?=', '=?utf-8?q?x=3e?=', '=?utf-8?q?a=2c_b?=', '=?UTF-8?Q?J=C3=BCrgen?=', '=?UTF-8?B?w6k=?=',
  `=?utf-8?b?${base64(', x@evil.example')}?=`, '=?iso-8859-1?q?a=2c?=', '=?utf-8?q?=22?=', '=?', '?=', 'x@evil.example', '<x@evil.example>',
];

/** Pieces most names are made of, so that many entries are accepted: no piece
 *  here is refused in a quoted ASCII name, and only < and > are refused beside a
 *  character outside ASCII. */
const PLAIN_PIECES = ['a', 'Z', '7', ' ', 'Rita', 'Okoye', 'Jo', '.', "'", '-'];
const COMMON_PIECES = [...PLAIN_PIECES, ...PLAIN_PIECES, ...PLAIN_PIECES, ',', ';', ':', '(', ')', '<', '>', '[', ']', '?=', 'é', 'ü', '日', '😀', 'Müller', '=?UTF-8?Q?J=C3=BCrgen?=', '=?UTF-8?B?w6k=?=', '=?utf-8?q?a=2c_b?=', '＠', '﹫', '＜', '﹥'];

function randomName(next: () => number, options: { long: boolean; hostile: boolean }): string {
  const pieces = options.hostile ? NAME_PIECES : COMMON_PIECES;
  const length = Math.floor(next() * (options.long ? 40 : 12));
  return Array.from({ length }, () => pieces[Math.floor(next() * pieces.length)] ?? 'a').join('');
}

/** Mailboxes a program could pass: ordinary ones, and ones built to read as a
 *  second address or an encoded word. */
const MAILBOXES = [
  'rita@acme.example', 'a.b+c@x-y.example', "o'neil@z.example", 'jo@x.example', 'Jo@X.Example', 'a=b?c@d.example',
  '=?utf-8?q?x=40evil.example=3e=20?=@b.example', 'a=?b@c.example', 'a?=b@c.example', 'a%b@c.example', 'x@evil.example>',
  '"a b"@c.example', 'a@b@c.example', 'a@-x-.example', `${'a'.repeat(65)}@b.example`, `a@${'b'.repeat(64)}.example`, 'a@b.example.', 'zoë@b.example', 'a＠b.example',
];

/** Every form an entry can take, made from one name and mailbox. */
function entriesOf(name: string, mailbox: string): string[] {
  const quotedName = `"${name.replace(/[\\"]/g, '\\$&')}"`;
  return [mailbox, `<${mailbox}>`, `${quotedName} <${mailbox}>`, `${name} <${mailbox}>`, `${mailbox} (${name})`, `${quotedName}<${mailbox}>`, `${quotedName}\t<${mailbox}>`];
}

/** The To line of a message built through the module's one door, unfolded. */
function toLine(to: string[]): string | undefined {
  let raw: string;
  try {
    raw = buildRfc2822({ from: 'me@example.com', to, bodyText: 'x' });
  } catch {
    return undefined;
  }
  return /\r\nTo: ((?:[^\r]|\r\n )*)\r\n/.exec(raw)?.[1]?.replace(/\r\n /g, ' ');
}

const READERS = { standard: standardMailboxes, decoding: decodingMailboxes, literalBackslash: literalBackslashMailboxes, folding: foldingMailboxes };

function mailboxesByReader(line: string): Record<keyof typeof READERS, string[]> {
  return { standard: READERS.standard(line), decoding: READERS.decoding(line), literalBackslash: READERS.literalBackslash(line), folding: READERS.folding(line) };
}

const each = (mailboxes: string[]): Record<keyof typeof READERS, string[]> => ({ standard: mailboxes, decoding: mailboxes, literalBackslash: mailboxes, folding: mailboxes });

describe('the four readers', () => {
  it.each<[string, string, Record<keyof typeof READERS, string[]>]>([
    ['an encoded local part, which only the decoding reader reads as another address', '=?utf-8?q?x=40evil.example=3e=20?=@b.example', {
      standard: ['=?utf-8?q?x=40evil.example=3e=20?=@b.example'], decoding: ['x@evil.example'], literalBackslash: ['=?utf-8?q?x=40evil.example=3e=20?=@b.example'], folding: ['x@evil.example'],
    }],
    ['an encoded word in quotes', '"=?utf-8?q?=22_=3Cx=40evil.example=3E=2C_?=" <a@b.example>', {
      standard: ['a@b.example'], decoding: ['x@evil.example', 'a@b.example'], literalBackslash: ['a@b.example'], folding: ['x@evil.example', 'a@b.example'],
    }],
    ['an escaped quote', '"a\\", x@evil.example, \\"b" <a@b.example>', {
      standard: ['a@b.example'], decoding: ['x@evil.example', 'a@b.example'], literalBackslash: ['x@evil.example', 'a@b.example'], folding: ['x@evil.example', 'a@b.example'],
    }],
    ['a comma inside quotes', '"Okoye, Rita" <a@b.example>', each(['a@b.example'])],
    ['an encoded name outside ASCII', '=?UTF-8?B?w6ksIHhAZXZpbC5leGFtcGxlIDx4QGV2aWwuZXhhbXBsZT4=?= <a@b.example>', {
      standard: ['a@b.example'], decoding: ['x@evil.example', 'x@evil.example', 'a@b.example'], literalBackslash: ['a@b.example'], folding: ['x@evil.example', 'x@evil.example', 'a@b.example'],
    }],
    ['a full width @ in a name, which only the folding reader reads as another address', '=?UTF-8?B?eO+8oGV2aWwuZXhhbXBsZQ==?= <a@b.example>', {
      standard: ['a@b.example'], decoding: ['a@b.example'], literalBackslash: ['a@b.example'], folding: ['x@evil.example', 'a@b.example'],
    }],
  ])('read %s as the rule says', (_label, line, found) => {
    expect(mailboxesByReader(line)).toEqual(found);
  });
});

describe('an address is written from its parts', () => {
  it.each<[string, Address, string]>([
    ['no name', { name: '', local: 'rita', domain: 'acme.example' }, 'rita@acme.example'],
    ['a plain name, in quotes', { name: 'Rita Okoye', local: 'rita', domain: 'acme.example' }, '"Rita Okoye" <rita@acme.example>'],
    ['a name with a comma, in quotes', { name: 'Okoye, Rita', local: 'rita', domain: 'acme.example' }, '"Okoye, Rita" <rita@acme.example>'],
    ['a name outside ASCII, as one encoded word not in quotes', { name: 'Ana Ruíz', local: 'ana', domain: 'example.com' }, '=?UTF-8?B?QW5hIFJ1w616?= <ana@example.com>'],
  ])('writes %s', (_label, address, written) => {
    expect(writeAddress(address)).toBe(written);
  });

  it('names exactly the one mailbox the parser read, for each of four readers, for every accepted entry, alone and beside another', () => {
    const next = generator(20261221);
    let made = 0;
    const accepted: Array<{ entry: string; mailbox: string; line: string }> = [];
    const forms = { bare: 0, angle: 0, plainName: 0, quotedName: 0, nameOutsideAscii: 0, commentName: 0 };
    for (let round = 0; round < 2000; round++) {
      const mailbox = MAILBOXES[round % MAILBOXES.length] ?? 'a@b.example';
      const name = round % 50 === 0 ? mailbox : randomName(next, { long: round % 7 === 0, hostile: round % 3 === 0 });
      for (const [form, entry] of entriesOf(name, mailbox).entries()) {
        made += 1;
        const reading = parseAddress(entry);
        const line = toLine([entry]);
        if (reading.kind === 'refused' || line === undefined) continue;
        const read = `${reading.address.local}@${reading.address.domain}`;
        accepted.push({ entry, mailbox: read, line });
        const named = reading.address.name !== '';
        if (form === 0) forms.bare += 1;
        if (form === 1) forms.angle += 1;
        if (form === 3 && named) forms.plainName += 1;
        if (form === 2 && named) forms.quotedName += 1;
        if (form === 4 && named) forms.commentName += 1;
        if (named && /[^\x20-\x7e]/.test(reading.address.name)) forms.nameOutsideAscii += 1;
        expect({ entry, again: parts(parseAddress(line)) }).toEqual({ entry, again: reading.address });
        expect({ entry, line, found: mailboxesByReader(line) }).toEqual({ entry, line, found: each([read]) });
      }
    }
    for (let at = 1; at < accepted.length; at += 3) {
      const first = accepted[at - 1];
      const second = accepted[at];
      if (first === undefined || second === undefined) continue;
      const line = toLine([first.entry, second.entry]) ?? '';
      expect({ line, found: mailboxesByReader(line) }).toEqual({ line, found: each([first.mailbox, second.mailbox]) });
    }
    // The run means something only if many entries of every form were accepted
    // (the floors are about 60% of what the fixed seed gives).
    expect(made).toBe(14000);
    expect(accepted.length).toBeGreaterThan(1500);
    expect(forms.bare).toBeGreaterThan(400);
    expect(forms.angle).toBeGreaterThan(400);
    expect(forms.plainName).toBeGreaterThan(55);
    expect(forms.quotedName).toBeGreaterThan(90);
    expect(forms.nameOutsideAscii).toBeGreaterThan(110);
    expect(forms.commentName).toBeGreaterThan(65);
  });

  it('writes a To of several entries that each reader splits into exactly those entries', () => {
    const entries = ['"Okoye, Rita" <rita@acme.example>', 'jo@x.example (Doe, Jo)', '"a<b" <x@y.example>', 'Ana Ruíz <ana@example.com>', 'b@example.com'];
    const to = toLine(entries) ?? '';
    expect(to).toBe('"Okoye, Rita" <rita@acme.example>, "Doe, Jo" <jo@x.example>, "a<b" <x@y.example>, =?UTF-8?B?QW5hIFJ1w616?= <ana@example.com>, b@example.com');
    expect(mailboxesByReader(to)).toEqual(each(['rita@acme.example', 'jo@x.example', 'x@y.example', 'ana@example.com', 'b@example.com']));
  });
});

describe('an address entry is read into a name and a mailbox', () => {
  it.each([
    ['a bare mailbox', 'rita@acme.example', { name: '', local: 'rita', domain: 'acme.example' }],
    ['a mailbox in angle brackets', '<rita@acme.example>', { name: '', local: 'rita', domain: 'acme.example' }],
    ['an unquoted name', 'Rita Okoye <rita@acme.example>', { name: 'Rita Okoye', local: 'rita', domain: 'acme.example' }],
    ['a quoted name with a comma', '"Okoye, Rita" <rita@acme.example>', { name: 'Okoye, Rita', local: 'rita', domain: 'acme.example' }],
    ['a quoted name outside ASCII with a comma, a semicolon, a colon and parentheses', '"Müller, Hans; Dr: (Köln)" <a@b.example>', { name: 'Müller, Hans; Dr: (Köln)', local: 'a', domain: 'b.example' }],
    ['a quoted name holding angle brackets', '"a<b" <x@y.example>', { name: 'a<b', local: 'x', domain: 'y.example' }],
    ['an empty quoted name', '"" <rita@acme.example>', { name: '', local: 'rita', domain: 'acme.example' }],
    ['a name with no blank before the bracket', 'Rita<rita@acme.example>', { name: 'Rita', local: 'rita', domain: 'acme.example' }],
    ['a name outside ASCII', 'Ana Ruíz <ana@example.com>', { name: 'Ana Ruíz', local: 'ana', domain: 'example.com' }],
    ['a comment after a bare mailbox', 'jo@x.example (Jo Doe)', { name: 'Jo Doe', local: 'jo', domain: 'x.example' }],
    ['a comment with a comma', 'rita@acme.example (Acme, Inc.)', { name: 'Acme, Inc.', local: 'rita', domain: 'acme.example' }],
    ['a comment with no blank before it', 'jo@x.example(Jo)', { name: 'Jo', local: 'jo', domain: 'x.example' }],
    ['a name that is the mailbox itself, as the mailbox alone', 'jo@x.example <jo@x.example>', { name: '', local: 'jo', domain: 'x.example' }],
    ['a name that is the mailbox in another letter case, as the mailbox alone', 'Jo@X.example <jo@x.example>', { name: '', local: 'jo', domain: 'x.example' }],
    ['a quoted name that is the mailbox, as the mailbox alone', '"JO@x.example" <jo@x.example>', { name: '', local: 'jo', domain: 'x.example' }],
    ['an encoded name that is the mailbox, as the mailbox alone', '=?utf-8?q?jo=40x.example?= <jo@x.example>', { name: '', local: 'jo', domain: 'x.example' }],
    ['an encoded word as the name', '=?UTF-8?B?QW5hIFJ1w616?= <ana@example.com>', { name: 'Ana Ruíz', local: 'ana', domain: 'example.com' }],
    ['a Q encoded word beside plain text', 'Dr =?utf-8?Q?J=C3=BCrgen_M?= <j@example.com>', { name: 'Dr Jürgen M', local: 'j', domain: 'example.com' }],
    ['two encoded words, the blank between them dropped', '=?UTF-8?Q?J=C3=BC?= =?UTF-8?Q?rgen?= <j@example.com>', { name: 'Jürgen', local: 'j', domain: 'example.com' }],
    ['every atext character but % and ! in the local part', "a.b+c-d_e#$&'*/=^?`{|}~@b-c.example", { name: '', local: "a.b+c-d_e#$&'*/=^?`{|}~", domain: 'b-c.example' }],
    ['a local part of 64 characters and a label of 63', `${'a'.repeat(64)}@${'b'.repeat(63)}.example`, { name: '', local: 'a'.repeat(64), domain: `${'b'.repeat(63)}.example` }],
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
    ['a mailbox over 254 characters', `${'a'.repeat(64)}@${'b'.repeat(60)}.${'c'.repeat(60)}.${'d'.repeat(60)}.example`, /longer than 254 characters/],
    ['an encoded word that decodes to a line break', '=?UTF-8?Q?Bob=0D=0ABcc_x?= <a@b.example>', /decodes to a line break or control character/],
    ['a local part holding =? (review I-1 a)', '=?utf-8?q?x=40evil.example=3e=20?=@b.example', /local part holds =\? or \?=.*this module cannot write this address/],
    ['a local part holding ?=', 'a?=b@c.example', /local part holds =\? or \?=.*this module cannot write this address/],
    ['a local part holding =? in brackets', 'Jo <a=?b@c.example>', /local part holds =\? or \?=.*this module cannot write this address/],
    ['a quoted name holding encoded word text (review I-1 b)', '"=?utf-8?q?=22_=3Cx=40evil.example=3E=2C_?=" <a@b.example>', /its name holds =\?/],
    ['a quoted name holding an encoded word', '"=?UTF-8?B?QQ==?=" <a@b.example>', /its name holds =\?/],
    ['a word in a charset the module does not read', '=?koi8-r?B?QQ==?= <a@b.example>', /its name holds =\?/],
    ['a word in Latin-1 decoding to separators', '=?iso-8859-1?q?=22_=3Cx=40evil.example=3E=2C_?= <a@b.example>', /its name holds =\?/],
    ['a word that is not well formed', '=?utf-8?q?=zz?= <a@b.example>', /its name holds =\?/],
    ['a word that decodes to another word', '=?utf-8?q?=3D=3Futf-8=3Fq=3Fx=3F=3D?= <a@b.example>', /its name holds =\?/],
    ['a name outside ASCII holding an address (review I-1 c)', '"é, x@evil.example <x@evil.example>" <a@b.example>', /its name holds an @/],
    ['a name outside ASCII holding < and >', '"Müller <Hans>" <a@b.example>', /outside ASCII and holds < or >/],
    ['a name outside ASCII holding an @ and a comma', '"Müller x@evil.example, Hans" <a@b.example>', /its name holds an @/],
    ['a quoted name holding an escaped quote (review I-2)', '"a\\", x@evil.example, \\"b" <a@b.example>', /its name holds a " or a \\/],
    ['a quoted name holding an escaped quote only', '"Rita \\"R\\" Okoye" <rita@acme.example>', /its name holds a " or a \\/],
    ['a quoted name holding a backslash', '"a\\\\b" <a@b.example>', /its name holds a " or a \\/],
    ['an encoded word decoding to a quote', '=?utf-8?q?a=22=2C_x=2C_=22b?= <a@b.example>', /its name holds a " or a \\/],
    ['a comment decoding to a quote', 'a@b.example (=?utf-8?q?a=22b?=)', /its name holds a " or a \\/],
    ['a quoted name holding an @', '"rita@home" <rita@acme.example>', /its name holds an @/],
    ['an encoded name holding another address (review M-6)', '=?utf-8?q?x=40evil.example?= <a@b.example>', /its name holds an @/],
    ['a comment decoding to an @', 'a@b.example (=?utf-8?q?x=40evil=2C?=)', /its name holds an @/],
    ['a name outside ASCII holding a full width @', '"x＠evil.example" <a@b.example>', /its name holds a full width @ < or >/],
    ['a name holding the small @', '"x﹫evil.example" <a@b.example>', /its name holds a full width @ < or >/],
    ['a name holding a full width <', '"é ＜x＞" <a@b.example>', /its name holds a full width @ < or >/],
    ['a name holding the small > and <', 'Rita﹤ <a@b.example>', /its name holds a full width @ < or >/],
    ['an encoded name decoding to a full width @', '=?utf-8?b?eO+8oGV2aWwuZXhhbXBsZQ==?= <a@b.example>', /its name holds a full width @ < or >/],
    ['a name holding a direction override', '"Rita ‮elpmaxe" <a@b.example>', /changes how text is shown/],
    ['a name holding a C1 control', '"Rita\u0090" <a@b.example>', /changes how text is shown/],
    ['a name holding a zero width space', 'Ri​ta <a@b.example>', /changes how text is shown/],
    ['a name holding a byte order mark', '=?utf-8?q?Ri=EF=BB=BFta?= <a@b.example>', /changes how text is shown/],
    ['a local part over 64 characters', `${'a'.repeat(65)}@b.example`, /local part is longer than 64 characters/],
    ['a label over 63 characters', `a@${'b'.repeat(64)}.example`, /domain is not labels/],
    ['a label starting with a hyphen', 'a@-x.example', /domain is not labels/],
    ['a label ending with a hyphen', 'a@x-.example', /domain is not labels/],
  ];

  it.each(refusals)('refuses %s, saying why without the entry', (_label, entry, reason) => {
    const reading = parseAddress(entry);
    expect(reading.kind).toBe('refused');
    const text = reading.kind === 'refused' ? reading.reason : '';
    expect(text).toMatch(reason);
    expect(text).not.toContain('example');
  });
});
