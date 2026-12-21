// Every header the composer writes from a value a program gave (or read off
// an email a stranger sent) goes through one check: a line break or control
// character is refused by the field's name, an address entry is one address,
// and a reply's reference is a message id. Each refusal comes before any file
// is read and before any request.

import { DOCUMENT_STORE_OWNER, type FileRef } from 'engine-contracts';

import { GmailApiClient } from '../api_client';
import { buildRfc2822 } from '../compose';
import { decodingMailboxes, foldingMailboxes, literalBackslashMailboxes, standardMailboxes } from './fixtures/header_readers';
import { silentLog } from './host';
import { draftGmailMessage, sendGmailMessage, type GmailReplyTarget } from '../write';

function stub(mailbox = 'me@example.com'): { client: GmailApiClient; sent: string[] } {
  const sent: string[] = [];
  const client = {
    credentials: { mailbox, method: 'delegated' },
    async sendMessage(input: { raw: string }) {
      sent.push(input.raw);
      return { id: 'sent-1', threadId: 't-1', labelIds: ['SENT'] };
    },
    async createDraft(input: { raw: string }) {
      sent.push(input.raw);
      return { id: 'd-1', message: { id: 'dm-1', threadId: 't-1' } };
    },
  } as unknown as GmailApiClient;
  return { client, sent };
}

const storedFile: FileRef = {
  __brand: 'FileRef',
  name: 'a.pdf',
  contentType: 'application/pdf',
  source: { ownerAdapterType: DOCUMENT_STORE_OWNER, handle: 'lf-files:a.pdf' },
};

const reply: GmailReplyTarget = { threadId: 't-1', rfcMessageId: '<parent@northwind.example>', subject: 'Question', from: 'Rita <rita@acme.example>' };

interface Attempt {
  fields?: Record<string, unknown>;
  replyTo?: GmailReplyTarget;
  mailbox?: string;
  draft?: boolean;
}

/** Sends with a stored file in the message, so a read shows up in `reads`. */
async function attempt(input: Attempt): Promise<{ text?: string; error?: Error; sent: number; reads: number }> {
  const { client, sent } = stub(input.mailbox);
  let reads = 0;
  try {
    await (input.draft ? draftGmailMessage : sendGmailMessage)({
      client,
      log: silentLog,
      readFile: async () => {
        reads += 1;
        return new Uint8Array(3);
      },
      maxAttachedBytes: 1000,
      fields: { to: ['you@example.com'], subject: 'Hi', body: 'Hello', files: storedFile, ...input.fields },
      ...(input.replyTo !== undefined ? { replyTo: input.replyTo } : {}),
    });
    return { text: Buffer.from(sent[0] ?? '', 'base64url').toString('utf8'), sent: sent.length, reads };
  } catch (error) {
    return { error: error instanceof Error ? error : new Error(String(error)), sent: sent.length, reads };
  }
}

async function refused(input: Attempt, field: string): Promise<void> {
  const result = await attempt(input);
  expect(result.error).toMatchObject({ writeOutcome: 'not_applied' });
  expect(result.error?.message).toContain(`"${field}"`);
  expect(result.error?.message).toMatch(/line break or control character/);
  expect(result.error?.message).not.toContain('evil');
  expect(result.sent).toBe(0);
  expect(result.reads).toBe(0);
}

const BREAKS: Array<[string, string]> = [
  ['a carriage return and a line feed', '\r\nBcc: evil@evil.example'],
  ['a bare line feed', '\nBcc: evil@evil.example'],
  ['a bare carriage return', '\rBcc: evil@evil.example'],
  ['U+2028', ' evil'],
  ['U+2029', ' evil'],
  ['U+0085', '\u0085evil'],
  ['a NUL', '\u0000evil'],
  ['a DEL', '\u007fevil'],
];

describe('a line break or control character in a header value', () => {
  describe.each(BREAKS)('%s', (_label, tail) => {
    it('is refused in To', async () => refused({ fields: { to: [`a@b.example${tail}`] } }, 'To'));
    it('is refused in Cc', async () => refused({ fields: { cc: [`a@b.example${tail}`] } }, 'Cc'));
    it('is refused in a display name', async () => refused({ fields: { to: [`"Rita${tail}" <a@b.example>`] } }, 'To'));
    it('is refused in Subject', async () => refused({ fields: { subject: `Hi${tail}` } }, 'Subject'));
    it('is refused in From (the connected mailbox)', async () => refused({ mailbox: `me@example.com${tail}` }, 'From'));
    it('is refused in In-Reply-To', async () =>
      refused({ replyTo: { ...reply, rfcMessageId: `<parent@northwind.example>${tail}` } }, 'In-Reply-To'));
    it('is refused in References', async () =>
      refused({ replyTo: { ...reply, rfcReferences: [`<old@northwind.example>${tail}`] } }, 'References'));
    it('is refused in the To a reply takes from the message it answers', async () =>
      refused({ fields: { to: undefined }, replyTo: { ...reply, from: `rita@acme.example${tail}` } }, 'To'));
  });

  it('is refused in a draft too, before a request', async () => {
    const result = await attempt({ draft: true, fields: { to: ['a@b.example\r\nBcc: evil@evil.example'] } });
    expect(result.error).toMatchObject({ writeOutcome: 'not_applied' });
    expect(result.sent).toBe(0);
    expect(result.reads).toBe(0);
  });

  it('is refused by the composer itself, not only by the write path', () => {
    expect(() => buildRfc2822({ from: 'me@example.com', to: ['a@b.example\r\nBcc: x'] })).toThrow(/"To"/);
  });
});

describe('an address list is one address per entry', () => {
  it.each([
    ['two addresses with a comma', 'a@b.example, c@d.example'],
    ['two bare addresses with a space', 'a@b.example c@d.example'],
    ['a name with an address in it and another', 'a@b.example <c@d.example>'],
    ['two bracketed addresses', 'A <a@b.example>, C <c@d.example>'],
    ['an unclosed quote', '"Rita <a@b.example>'],
    ['no address at all', 'Rita'],
  ])('refuses %s in one entry, by field name', async (_label, entry) => {
    const result = await attempt({ fields: { to: [entry] } });
    expect(result.error).toMatchObject({ writeOutcome: 'not_applied' });
    expect(result.error?.message).toContain('"To"');
    expect(result.error?.message).toMatch(/one address/);
    expect(result.sent).toBe(0);
    expect(result.reads).toBe(0);
  });

  it('names the field and the entry by its position, says why and which forms are accepted, and never prints the entry', async () => {
    const result = await attempt({ fields: { to: ['a@b.example', 'Rita "Smith, Bob@evil.example" Okoye <a@b.example>'] } });
    expect(result.error?.message).toBe(
      'Gmail: entry 2 of "To" is not one address: a name not in quotes holds one of " < > , ; : ( ) \\ or an @ (an @ only when the name is the address itself): put the name in quotes. ' +
        'An entry is one address, written as a@b.example, <a@b.example>, Name <a@b.example>, "Any Name" <a@b.example> or a@b.example (Name): give each address as its own entry. Nothing was sent.',
    );
    expect(result.sent + result.reads).toBe(0);
  });

  it('refuses the mailbox the message is sent from by the name From', async () => {
    const result = await attempt({ mailbox: 'a%b@example.com' });
    expect(result.error?.message).toContain('entry 1 of "From" is not one address: its local part holds % or !');
    expect(result.sent + result.reads).toBe(0);
  });

  it('refuses it in Cc by the name Cc', async () => {
    const result = await attempt({ fields: { cc: ['a@b.example, c@d.example'] } });
    expect(result.error?.message).toContain('"Cc"');
  });

  it.each([
    ['a bare address', 'a@b.example', 'a@b.example'],
    ['a name and an address, the name written in quotes', 'Rita Okoye <rita@acme.example>', '"Rita Okoye" <rita@acme.example>'],
    ['a comma inside a quoted name', '"Okoye, Rita" <rita@acme.example>', '"Okoye, Rita" <rita@acme.example>'],
    ['a name that is the address in another letter case, as the address alone', 'Rita@Acme.example <rita@acme.example>', 'rita@acme.example'],
  ])('sends %s', async (_label, entry, written) => {
    const result = await attempt({ fields: { to: [entry], files: undefined } });
    expect(result.error).toBeUndefined();
    expect(result.text).toContain(`To: ${written}\r\n`);
  });

  it('writes two entries as two recipients', async () => {
    const result = await attempt({ fields: { to: ['a@b.example', 'C <c@d.example>'], files: undefined } });
    expect(result.text).toContain('To: a@b.example, "C" <c@d.example>\r\n');
  });

  it('still splits the From header of the message a reply answers', async () => {
    const result = await attempt({ fields: { to: undefined, files: undefined }, replyTo: { ...reply, from: 'Rita <rita@acme.example>, sam@acme.example' } });
    expect(result.text).toContain('To: "Rita" <rita@acme.example>, sam@acme.example\r\n');
  });
});

describe('a reply reference is a message id', () => {
  it.each([
    ['text with no angle brackets', 'parent@northwind.example'],
    ['two ids with a comma', '<a@x.example>,<b@x.example>'],
    ['an id and other text', '<a@x.example> hello'],
    ['empty brackets', '<>'],
    ['an id with a space inside', '<a b@x.example>'],
    ['an id holding a quote and a parenthesis (review M-1)', '<a"b(c@d.example>'],
    ['an id holding a comma', '<a,b@d.example>'],
  ])('refuses %s in In-Reply-To and in References', async (_label, id) => {
    const inReplyTo = await attempt({ replyTo: { ...reply, rfcMessageId: id } });
    expect(inReplyTo.error).toMatchObject({ writeOutcome: 'not_applied' });
    expect(inReplyTo.error?.message).toContain('"In-Reply-To"');
    expect(inReplyTo.error?.message).toMatch(/message ids in angle brackets/);
    const references = await attempt({ replyTo: { ...reply, rfcReferences: [id] } });
    expect(references.error?.message).toContain('"References"');
    expect(inReplyTo.sent + references.sent).toBe(0);
    expect(inReplyTo.reads + references.reads).toBe(0);
  });

  it('passes ordinary ids unchanged', async () => {
    const result = await attempt({
      fields: { files: undefined },
      replyTo: { ...reply, rfcReferences: ['<one@x.example>', '<two+tag=3@mail.gmail.com> <three@x.example>'] },
    });
    expect(result.error).toBeUndefined();
    expect(result.text).toContain('In-Reply-To: <parent@northwind.example>\r\n');
    expect(result.text).toContain('References: <one@x.example> <two+tag=3@mail.gmail.com> <three@x.example> <parent@northwind.example>\r\n');
  });
});

describe('the checks of every file and field come before a file is read', () => {
  const stored = (name: string, contentType = 'application/pdf'): FileRef => ({ ...storedFile, name, contentType });

  it('refuses a bad name on the second file with no file read', async () => {
    const result = await attempt({ fields: { files: [stored('a.pdf'), stored('b.pdf\r\nBcc: evil@evil.example')] } });
    expect(result.error).toMatchObject({ writeOutcome: 'not_applied' });
    expect(result.error?.message).toBe('Gmail: the name of file 2 holds a line break or control character, so it was not attached. Nothing was sent.');
    expect(result.reads).toBe(0);
    expect(result.sent).toBe(0);
  });

  it('refuses a bad content type on the second file with no file read', async () => {
    const result = await attempt({ fields: { files: [stored('a.pdf'), stored('b.pdf', 'text/plain\nX: y')] } });
    expect(result.error?.message).toBe('Gmail: the content type of file 2 holds a line break or control character, so it was not attached. Nothing was sent.');
    expect(result.reads).toBe(0);
  });

  it('reads the files of a message whose names are all fine', async () => {
    const result = await attempt({ fields: { files: [stored('a.pdf'), stored('b.pdf')] } });
    expect(result.error).toBeUndefined();
    expect(result.reads).toBe(2);
  });
});

describe('a tab', () => {
  it('in a subject goes out as one space, each tab as one space and runs left as they are', async () => {
    const result = await attempt({ fields: { subject: 'Re:\tHi \t\tthere', files: undefined } });
    expect(result.error).toBeUndefined();
    expect(result.text).toContain('Subject: Re: Hi   there\r\n');
  });

  it('in the subject of the message a reply answers does not fail the reply', async () => {
    const result = await attempt({ fields: { subject: undefined, files: undefined }, replyTo: { ...reply, subject: 'Q3\tfigures' } });
    expect(result.error).toBeUndefined();
    expect(result.text).toContain('Subject: Re: Q3 figures\r\n');
  });

  it('with a line feed in a subject is still refused', async () => refused({ fields: { subject: 'Hi\tthere\nBcc: evil@evil.example' } }, 'Subject'));

  it.each(['To', 'Cc'])('in %s is still refused', async (field) => {
    await refused({ fields: { [field.toLowerCase()]: ['a@b.ex\tample'] } }, field);
  });
});

// Every example of the third re-read (C-1, I-1, I-2), each as the outcome it
// now has: refused naming the field and the entry, or written exactly so.
type Outcome = { refused: RegExp } | { written: string };

const REREAD_CASES: Array<[string, string, Outcome]> = [
  ['C-1 (a) a quoted piece inside an unquoted name', 'Rita "Smith, Bob@evil.example" Okoye <a@b.example>', { refused: /name not in quotes/ }],
  ['C-1 (b) text after a quoted name', '"Smith, John" Jr <a@b.example>', { refused: /text stands beside its quoted name/ }],
  ['C-1 (c) a backslash at the end of an unquoted name', 'Bob\\ <a@b.example>', { refused: /name not in quotes/ }],
  ['C-1 (d) a < inside a quoted name', '"a<b" <x@y.example>', { written: '"a<b" <x@y.example>' }],
  ['C-1 (d) a quoted name starting with <', '"<3 Bakery" <a@b.example>', { written: '"<3 Bakery" <a@b.example>' }],
  ['C-1 (e) a comment holding a quoted address in a name', 'Bob ("x@evil.example") <a@b.example>', { refused: /name not in quotes/ }],
  ['I-1 a name that is the address itself', 'jo@x.example <jo@x.example>', { written: 'jo@x.example' }],
  ['I-1 an old style comment name', 'jo@x.example (Jo Doe)', { written: '"Jo Doe" <jo@x.example>' }],
  ['I-2 an address in an unquoted name before another', 'Bob <x@evil.example> <a@b.example>', { refused: /text follows its address/ }],
  ['I-2 an unquoted name that is another address', 'x@evil.example <a@b.example>', { refused: /name not in quotes/ }],
  ['I-2 two angle groups', '<x@evil.example> <a@b.example>', { refused: /text follows its address/ }],
  ['I-2 an angle address then text', 'Bob <a@b.example> Jr', { refused: /text follows its address/ }],
  ['I-2 a quoted name with an escaped quote then a comma', '"Smith \\", b@evil.example" <a@b.example>', { refused: /its name holds a " or a \\/ }],
  // A reply splits the answered From at its commas first, so there the group's first entry is what is refused.
  ['I-2 group syntax', 'name: a@b.example, c@d.example;', { refused: /more than one @|local part holds a character/ }],
  ['I-2 a group with no blank and no end', 'name:a@b.example', { refused: /local part holds a character/ }],
  ['I-2 a colon at the end of an unquoted name', 'Bob: <a@b.example>', { refused: /name not in quotes/ }],
  ['I-2 a comment holding an address', 'a@b.example (x@evil.example)', { refused: /comment holds/ }],
  ['I-2 a comment holding a quoted address', 'a@b.example("x@evil.example")', { refused: /comment holds/ }],
  ['I-2 a % route', 'a%evil.example@b.example', { refused: /route/ }],
  ['I-2 a ! route', 'a!b@c.example', { refused: /route/ }],
  ['I-2 an empty local part', '@c.example', { refused: /local part holds a character/ }],
  ['I-2 an empty local part in brackets', '<@c.example>', { refused: /local part holds a character/ }],
  ['I-2 a domain with a trailing dot', 'a@b.example.', { refused: /domain is not labels/ }],
  ['I-2 <> inside a quoted name', '"<>" <a@b.example>', { written: '"<>" <a@b.example>' }],
  ['I-2 an address outside ASCII', 'zoë@b.example', { refused: /local part holds a character/ }],
  ['I-2 a quoted local part', '"a b"@c.example', { refused: /local part is in quotes/ }],
  ['I-2 an address literal', 'a@[192.0.2.1]', { refused: /address literal/ }],
  ['trial point 1 a comma in a quoted name', '"Okoye, Rita" <a@b.example>', { written: '"Okoye, Rita" <a@b.example>' }],
  ['trial point 1 a bare address in angle brackets', '<a@b.example>', { written: 'a@b.example' }],
];

describe('the cases of the third re-read', () => {
  describe.each(REREAD_CASES)('%s', (_label, entry, outcome) => {
    const check = async (result: Awaited<ReturnType<typeof attempt>>, field: string): Promise<void> => {
      if ('refused' in outcome) {
        expect(result.error).toMatchObject({ writeOutcome: 'not_applied' });
        expect(result.error?.message).toContain(`entry 1 of "${field}" is not one address: `);
        expect(result.error?.message).toMatch(outcome.refused);
        expect(result.error?.message).not.toContain(entry);
        expect(result.error?.message).not.toMatch(/evil|Smith|Bob|Rita/);
        expect(result.sent + result.reads).toBe(0);
      } else {
        expect(result.error).toBeUndefined();
        expect(result.text).toContain(`\r\n${field}: ${outcome.written}\r\n`);
      }
    };

    it('in To of a send', async () => check(await attempt({ fields: { to: [entry], files: undefined } }), 'To'));
    it('in Cc of a draft', async () => check(await attempt({ draft: true, fields: { cc: [entry], files: undefined } }), 'Cc'));
    it('as the From of the message a reply answers', async () =>
      check(await attempt({ fields: { to: undefined, files: undefined }, replyTo: { ...reply, from: entry } }), 'To'));
  });
});

// The fourth attack's I-1 and I-2, each input exactly as the review gives it,
// and the reason the refusal gives, word for word.
const NAME_QUOTE = 'its name holds a " or a \\, which mail programs read differently: send the address alone, or the name without them';
const NAME_WORD =
  'its name holds =?, the start of an encoded word this module did not write (one in quotes, in a charset other than UTF-8 or US-ASCII, or not well formed), which a mail program could decode: send the address alone, or the name as plain text';
const NAME_FULL_WIDTH =
  'its name holds a full width @ < or > (or the small forms of them), which a mail program that folds them to plain characters reads as a second address: send the address alone, or the name without them';
const NAME_AT = 'its name holds an @, which a mail program can read as a second address: send the address alone, or the name without it';
const LOCAL_WORD =
  'its local part holds =? or ?=, which a mail program can read as an encoded word, and an address can be written no other way: this module cannot write this address';

const REVIEW_CASES: Array<[string, string, string]> = [
  ['I-1 (a) a local part of encoded word text', '=?utf-8?q?x=40evil.example=3e=20?=@b.example', LOCAL_WORD],
  ['I-1 (b) a quoted name of encoded word text', '"=?utf-8?q?=22_=3Cx=40evil.example=3E=2C_?=" <a@b.example>', NAME_WORD],
  ['I-1 (b) the same name unquoted, in a charset the module does not read', '=?iso-8859-1?q?=22_=3Cx=40evil.example=3E=2C_?= <a@b.example>', NAME_WORD],
  ['I-1 (c) a name outside ASCII holding separators and an address', '"é, x@evil.example <x@evil.example>" <a@b.example>', NAME_AT],
  ['M-2 a name outside ASCII holding a full width @', '"x＠evil.example" <a@b.example>', NAME_FULL_WIDTH],
  ['M-2 a name holding the small @', 'x﹫evil.example <a@b.example>', NAME_FULL_WIDTH],
  ['M-2 a name holding a full width < and >', '"é ＜x＞" <a@b.example>', NAME_FULL_WIDTH],
  ['M-2 a name holding the small < and >', '"Rita﹤x﹥" <a@b.example>', NAME_FULL_WIDTH],
  ['I-2 a name holding escaped quotes', '"a\\", x@evil.example, \\"b" <a@b.example>', NAME_QUOTE],
  ['I-2 an unquoted encoded word decoding to quotes', '=?utf-8?q?a=22=2C_x=2C_=22b?= <a@b.example>', NAME_QUOTE],
];

describe('the cases of the fourth attack', () => {
  describe.each(REVIEW_CASES)('%s', (_label, entry, reason) => {
    const check = (result: Awaited<ReturnType<typeof attempt>>, field: string): void => {
      expect(result.error).toMatchObject({ writeOutcome: 'not_applied' });
      expect(result.error?.message).toBe(
        `Gmail: entry 1 of "${field}" is not one address: ${reason}. An entry is one address, written as a@b.example, <a@b.example>, Name <a@b.example>, "Any Name" <a@b.example> or a@b.example (Name): give each address as its own entry. Nothing was sent.`,
      );
      expect(result.sent + result.reads).toBe(0);
    };

    it('in To of a send', async () => check(await attempt({ fields: { to: [entry], files: undefined } }), 'To'));
    it('in Cc of a draft', async () => check(await attempt({ draft: true, fields: { cc: [entry], files: undefined } }), 'Cc'));
    it('as the From of the message a reply answers', async () =>
      check(await attempt({ fields: { to: undefined, files: undefined }, replyTo: { ...reply, from: entry } }), 'To'));
  });
});

describe('a name outside ASCII with a comma', () => {
  const entry = '"Müller, Hans" <a@b.example>';
  const written = '=?UTF-8?B?TcO8bGxlciwgSGFucw==?= <a@b.example>';
  const check = (result: Awaited<ReturnType<typeof attempt>>, field: string): void => {
    expect(result.error).toBeUndefined();
    expect(result.text).toContain(`\r\n${field}: ${written}\r\n`);
    for (const read of [standardMailboxes, decodingMailboxes, literalBackslashMailboxes, foldingMailboxes]) expect(read(written)).toEqual(['a@b.example']);
  };

  it('is sent as one encoded word', async () => check(await attempt({ fields: { to: [entry], files: undefined } }), 'To'));
  it('is drafted as one encoded word', async () => check(await attempt({ draft: true, fields: { cc: [entry], files: undefined } }), 'Cc'));
  it('is answered as one encoded word', async () => check(await attempt({ fields: { to: undefined, files: undefined }, replyTo: { ...reply, from: entry } }), 'To'));

  it('is refused when it also holds an @', async () => {
    const result = await attempt({ fields: { to: ['"Müller x@evil.example, Hans" <a@b.example>'], files: undefined } });
    expect(result.error?.message).toContain(`entry 1 of "To" is not one address: ${NAME_AT}.`);
    expect(result.sent).toBe(0);
  });

  it('is refused when it holds < or >', async () => {
    const result = await attempt({ fields: { to: ['"Müller <Hans>" <a@b.example>'], files: undefined } });
    expect(result.error?.message).toContain(
      'entry 1 of "To" is not one address: its name is outside ASCII and holds < or > (it goes out encoded, and a mail program that decodes it first reads those as an address): send the address alone, or the name without them.',
    );
    expect(result.sent).toBe(0);
  });
});
