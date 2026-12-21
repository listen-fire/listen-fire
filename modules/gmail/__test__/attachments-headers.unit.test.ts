// A file's name and content type can come from a stranger (an attachment of an
// email a program sends on), so they are text to distrust: a control character
// in either is refused before a file is read, a quote cannot end a parameter,
// a path keeps its last segment, a name outside ASCII is encoded as RFC 2231
// says, and a content type that is not `type/subtype` is replaced.

import { DOCUMENT_STORE_OWNER, type FileRef } from 'engine-contracts';

import { GmailApiClient } from '../api_client';
import { buildRfc2822 } from '../compose';
import { silentLog } from './host';
import { sendGmailMessage } from '../write';

function stub(): { client: GmailApiClient; sent: string[] } {
  const sent: string[] = [];
  const client = {
    credentials: { mailbox: 'me@example.com', method: 'delegated' },
    async sendMessage(input: { raw: string }) {
      sent.push(input.raw);
      return { id: 'sent-1', threadId: 't-1', labelIds: ['SENT'] };
    },
  } as unknown as GmailApiClient;
  return { client, sent };
}

const rawText = (raw: string | undefined): string => Buffer.from(raw ?? '', 'base64url').toString('utf8');

/** Sends one inline file and answers the message text, or the refusal. */
async function sendInline(file: { name?: string; contentType?: string }): Promise<{ text?: string; error?: Error; sent: number }> {
  const { client, sent } = stub();
  try {
    await sendGmailMessage({
      client,
      log: silentLog,
      readFile: async () => new Uint8Array(),
      maxAttachedBytes: 1000,
      fields: { to: ['you@example.com'], subject: 'Hi', body: 'Hello', files: { content: 'hi', ...file } },
    });
    return { text: rawText(sent[0]), sent: sent.length };
  } catch (error) {
    return { error: error instanceof Error ? error : new Error(String(error)), sent: sent.length };
  }
}

/** The header lines of the attachment part, which is the last part of the message. */
function attachmentHeaders(text: string): string[] {
  const parts = text.split(/\r\n--=_listen_fire_[0-9a-f]{32}(?:--)?/);
  const part = parts.filter((p) => p.includes('Content-Disposition: attachment')).at(-1) ?? '';
  return part.split('\r\n\r\n')[0].split('\r\n').filter((line) => line !== '');
}

describe('a control character in a file name or a content type', () => {
  it.each([
    ['a carriage return and a line feed', 'a.pdf\r\nBcc: x@evil.example'],
    ['a bare line feed', 'a.pdf\nBcc: x@evil.example'],
    ['a bare carriage return', 'a.pdf\rBcc: x@evil.example'],
    ['a tab', 'a\t.pdf'],
    ['a NUL', 'a\u0000.pdf'],
    ['a DEL', 'a\u007f.pdf'],
    ['U+2028', 'a\u2028.pdf'],
    ['U+2029', 'a\u2029.pdf'],
    ['U+0085', 'a\u0085.pdf'],
  ])('refuses a name with %s by its position, without printing the name', async (_label, name) => {
    const result = await sendInline({ name });
    expect(result.sent).toBe(0);
    expect(result.error).toMatchObject({ writeOutcome: 'not_applied' });
    expect(result.error?.message).toMatch(/^Gmail: the name of file 1 holds a line break or control character, so it was not attached\. Nothing was sent\.$/);
    // eslint-disable-next-line no-control-regex
    expect(result.error?.message).not.toMatch(/[\u0000-\u001f\u007f\u0085\u2028\u2029]/);
  });

  it('refuses a content type with a carriage return and a line feed', async () => {
    const result = await sendInline({ name: 'a.pdf', contentType: 'application/pdf\r\nBcc: x@evil.example' });
    expect(result.sent).toBe(0);
    expect(result.error).toMatchObject({ writeOutcome: 'not_applied' });
    expect(result.error?.message).toMatch(/^Gmail: the content type of file 1 holds a line break or control character, so it was not attached\. Nothing was sent\.$/);
    // eslint-disable-next-line no-control-regex
    expect(result.error?.message).not.toMatch(/[\u0000-\u001f\u007f\u0085\u2028\u2029]/);
  });

  it('refuses before any file is read', async () => {
    const { client, sent } = stub();
    const reads: string[] = [];
    const file: FileRef = {
      __brand: 'FileRef',
      name: 'a.pdf\r\nBcc: x@evil.example',
      contentType: 'application/pdf',
      size: 3,
      source: { ownerAdapterType: DOCUMENT_STORE_OWNER, handle: 'lf-files:a' },
    };
    await expect(
      sendGmailMessage({
        client,
        log: silentLog,
        readFile: async (ref) => {
          reads.push(ref.name ?? '');
          return new Uint8Array(3);
        },
        maxAttachedBytes: 1000,
        fields: { to: ['you@example.com'], subject: 'Hi', body: 'Hello', files: file },
      }),
    ).rejects.toThrow(/control character/);
    expect(reads).toEqual([]);
    expect(sent).toEqual([]);
  });

  it('is refused by the builder too, should one reach it', () => {
    expect(() =>
      buildRfc2822({ from: 'me@example.com', to: ['a@example.com'], bodyText: 'x', attachments: [{ filename: 'a\r\nBcc: x', contentType: 'text/plain', content: new Uint8Array() }] }),
    ).toThrow(/control character/);
    expect(() =>
      buildRfc2822({ from: 'me@example.com', to: ['a@example.com'], bodyText: 'x', attachments: [{ filename: 'a', contentType: 'text/plain\r\nBcc: x', content: new Uint8Array() }] }),
    ).toThrow(/control character/);
  });
});

describe('a quote or a backslash in a file name', () => {
  // A reader that ignores a backslash inside quotes would end an escaped name
  // early and read what follows as a second parameter, so neither is escaped.
  it('goes out as _, so the parameter ends where the name ends whatever the reader does with a backslash', async () => {
    const result = await sendInline({ name: 'a"; filename="evil.exe', contentType: 'text/plain' });
    const headers = attachmentHeaders(result.text ?? '');
    expect(headers).toContain('Content-Type: text/plain; charset=utf-8; name="a_; filename=_evil.exe"');
    expect(headers).toContain('Content-Disposition: attachment; filename="a_; filename=_evil.exe"');
  });

  it('turns a backslash into _, not a path separator here', async () => {
    const result = await sendInline({ name: 'C:\\temp\\a.txt', contentType: 'text/plain' });
    expect(attachmentHeaders(result.text ?? '')).toContain('Content-Disposition: attachment; filename="C:_temp_a.txt"');
  });
});

describe('a file name that is a path', () => {
  it.each([
    ['../x', 'x'],
    ['a/b.txt', 'b.txt'],
    ['/etc/passwd', 'passwd'],
    ['dir/', 'attachment'],
  ])('%s is sent as %s', async (name, sentAs) => {
    const result = await sendInline({ name, contentType: 'text/plain' });
    expect(attachmentHeaders(result.text ?? '')).toContain(`Content-Disposition: attachment; filename="${sentAs}"`);
  });
});

describe('a content type that is not type/subtype', () => {
  it.each(['text', 'text/', '/plain', 'text/plain/extra', 'text /plain', 'text/pl"ain', '"text/plain"', 'text/plain\u00e9', ''])('%j is replaced by application/octet-stream', async (contentType) => {
    const result = await sendInline({ name: 'a.txt', contentType });
    expect(attachmentHeaders(result.text ?? '')).toContain('Content-Type: application/octet-stream; name="a.txt"');
  });

  it('keeps the type and a text type\'s charset, and drops every other parameter', async () => {
    const result = await sendInline({ name: 'a.txt', contentType: 'text/plain; charset="x"; boundary=y' });
    expect(attachmentHeaders(result.text ?? '')).toContain('Content-Type: text/plain; charset=x; name="a.txt"');
    const other = await sendInline({ name: 'a.json', contentType: 'application/json; charset=utf-8; boundary=y' });
    expect(attachmentHeaders(other.text ?? '')).toContain('Content-Type: application/json; name="a.json"');
  });

  it.each(['multipart/mixed', 'multipart/mixed; boundary=x', 'Message/rfc822'])('%s goes out as application/octet-stream, since a file is not a body of parts', async (contentType) => {
    const result = await sendInline({ name: 'a.eml', contentType });
    expect(attachmentHeaders(result.text ?? '')).toContain('Content-Type: application/octet-stream; name="a.eml"');
  });

  it('says UTF-8 for a file made from text, whose bytes are UTF-8', async () => {
    const plain = await sendInline({ name: 'a.txt' });
    expect(attachmentHeaders(plain.text ?? '')).toContain('Content-Type: text/plain; charset=utf-8; name="a.txt"');
    const csv = await sendInline({ name: 'a.csv', contentType: 'text/csv' });
    expect(attachmentHeaders(csv.text ?? '')).toContain('Content-Type: text/csv; charset=utf-8; name="a.csv"');
    const given = await sendInline({ name: 'a.csv', contentType: 'text/csv; charset=iso-8859-1' });
    expect(attachmentHeaders(given.text ?? '')).toContain('Content-Type: text/csv; charset=iso-8859-1; name="a.csv"');
  });
});

describe('an honest name', () => {
  it('with spaces and dots goes through unchanged', async () => {
    const result = await sendInline({ name: 'Q3 report v1.2 (final).pdf', contentType: 'application/pdf' });
    expect(attachmentHeaders(result.text ?? '')).toEqual([
      'Content-Type: application/pdf; name="Q3 report v1.2 (final).pdf"',
      'Content-Transfer-Encoding: base64',
      'Content-Disposition: attachment; filename="Q3 report v1.2 (final).pdf"',
    ]);
  });
});

describe('a file name outside ASCII', () => {
  it.each([
    ['an accented name', 'Rechnung März.pdf', 'Rechnung M_rz.pdf', 'Rechnung%20M%C3%A4rz.pdf'],
    ['a name in a script outside Latin', '請求書.pdf', '___.pdf', '%E8%AB%8B%E6%B1%82%E6%9B%B8.pdf'],
    ['a name with an emoji, a percent sign and an apostrophe', "100% 😀 it's.txt", "100% _ it's.txt", '100%25%20%F0%9F%98%80%20it%27s.txt'],
  ])('%s goes out as RFC 2231 with a plain ASCII fallback beside it, the headers all 7 bit', async (_label, name, fallback, encoded) => {
    const result = await sendInline({ name, contentType: 'application/pdf' });
    const text = result.text ?? '';
    expect(attachmentHeaders(text)).toEqual([
      `Content-Type: application/pdf; name="${fallback}"; name*=UTF-8''${encoded}`,
      'Content-Transfer-Encoding: base64',
      `Content-Disposition: attachment; filename="${fallback}"; filename*=UTF-8''${encoded}`,
    ]);
    expect(decodeURIComponent(encoded)).toBe(name);
    // eslint-disable-next-line no-control-regex
    expect(text).toMatch(/^[\u0000-\u007f]*$/);
  });

  it('writes a quote and a backslash as _ in the fallback and percent encoded in the full name', async () => {
    const result = await sendInline({ name: 'ä"\\.txt', contentType: 'text/plain' });
    expect(attachmentHeaders(result.text ?? '')).toContain(`Content-Disposition: attachment; filename="___.txt"; filename*=UTF-8''%C3%A4%22%5C.txt`);
  });

  it('is cut to its last segment before it is encoded', async () => {
    const result = await sendInline({ name: 'Ordner/März.txt', contentType: 'text/plain' });
    expect(attachmentHeaders(result.text ?? '')).toContain(`Content-Disposition: attachment; filename="M_rz.txt"; filename*=UTF-8''M%C3%A4rz.txt`);
  });
});

describe('a name with nothing usable left', () => {
  it.each(['', '.', '..', 'dir/..', 'dir/.', '   ', 'dir/'])('%j goes out as attachment', async (name) => {
    const result = await sendInline({ name });
    expect(attachmentHeaders(result.text ?? '')).toContain('Content-Disposition: attachment; filename="attachment"');
  });
});

describe('a very long name', () => {
  it('of 200 bytes goes out with every header line under 998 bytes', async () => {
    const result = await sendInline({ name: `${'請'.repeat(66)}ab` });
    expect(result.error).toBeUndefined();
    for (const line of attachmentHeaders(result.text ?? '')) expect(line.length).toBeLessThan(998);
  });

  it.each([
    ['201 ASCII characters', 'a'.repeat(201)],
    ['67 characters of 3 bytes each', '請'.repeat(67)],
    ['a path whose last segment is long', `dir/${'a'.repeat(201)}`],
  ])('of %s is refused by its position, without printing it', async (_label, name) => {
    const result = await sendInline({ name });
    expect(result.sent).toBe(0);
    expect(result.error).toMatchObject({ writeOutcome: 'not_applied' });
    expect(result.error?.message).toBe('Gmail: the name of file 1 is longer than 200 bytes, so it was not attached. Nothing was sent.');
  });
});
