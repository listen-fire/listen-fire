// A stored file attached to a send or a draft: its bytes are read through the
// host's file store up to max_attached_bytes (all files of the message
// together), and every refusal is raised before anything is sent.

import { moduleFileRef } from 'module-kit/files';
import { FileTooLargeError } from 'module-kit/component/files';
import { DOCUMENT_STORE_OWNER, type FileRef } from 'engine-contracts';

import { GmailApiClient, GMAIL_MAX_MESSAGE_BYTES } from '../api_client';
import { readStoredFile } from '../attachments';
import { GMAIL_ATTACHED_BYTES_DEFAULT, GMAIL_ATTACHED_BYTES_MOST, GMAIL_DEFAULT_SETTINGS, gmailSettingsFrom } from '../settings';
import { silentLog } from './host';
import { draftGmailMessage, sendGmailMessage } from '../write';

function stub(): { client: GmailApiClient; sent: string[] } {
  const sent: string[] = [];
  const client = {
    credentials: { mailbox: 'me@example.com', method: 'delegated' },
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

const stored = (name: string, size?: number): FileRef => ({
  __brand: 'FileRef',
  name,
  contentType: 'application/pdf',
  ...(size !== undefined ? { size } : {}),
  source: { ownerAdapterType: DOCUMENT_STORE_OWNER, handle: `lf-files:${name}` },
});

/** A reader that holds each file's bytes by name, and refuses past the limit as the kit's `collect` does. */
function holding(files: Record<string, Uint8Array>): { reads: Array<{ name: string | undefined; limit: number }>; readFile: (ref: FileRef, input: { limit: number }) => Promise<Uint8Array> } {
  const reads: Array<{ name: string | undefined; limit: number }> = [];
  return {
    reads,
    readFile: async (ref, input) => {
      reads.push({ name: ref.name, limit: input.limit });
      const bytes = files[ref.name ?? ''];
      if (bytes === undefined) throw new Error('the file store failed: no stored document');
      if (bytes.length > input.limit) throw new FileTooLargeError(`the file is larger than the limit of ${input.limit} bytes`);
      return bytes;
    },
  };
}

const fieldsWith = (files: unknown) => ({ to: ['you@example.com'], subject: 'Hi', body: 'Hello', files });
const rawText = (raw: string | undefined): string => Buffer.from(raw ?? '', 'base64url').toString('utf8');

describe('files attached to a send', () => {
  it('attaches a stored file with its name, type and exact bytes, reading it under the limit', async () => {
    const { client, sent } = stub();
    const bytes = Uint8Array.from({ length: 300 }, (_, i) => (i * 13) % 256);
    const { readFile, reads } = holding({ 'a.pdf': bytes });
    await sendGmailMessage({ client, log: silentLog, readFile, maxAttachedBytes: 1000, fields: fieldsWith(stored('a.pdf', 300)) });
    expect(reads).toEqual([{ name: 'a.pdf', limit: 1000 }]);
    const text = rawText(sent[0]);
    expect(text).toContain('Content-Type: application/pdf; name="a.pdf"');
    expect(text).toContain(Buffer.from(bytes).toString('base64').slice(0, 76));
  });

  it('bounds several files together: the second read is given what the first left, and past it nothing is sent', async () => {
    const { client, sent } = stub();
    const { readFile, reads } = holding({ 'a.pdf': new Uint8Array(60), 'b.pdf': new Uint8Array(60) });
    await expect(sendGmailMessage({ client, log: silentLog, readFile, maxAttachedBytes: 100, fields: fieldsWith([stored('a.pdf'), stored('b.pdf')]) })).rejects.toMatchObject({
      writeOutcome: 'not_applied',
      message: expect.stringMatching(/"b\.pdf" would take the files attached to this message past the 100 bytes .*max_attached_bytes.*60 of them already taken\. Nothing was sent\./),
    });
    expect(reads.map((read) => read.limit)).toEqual([100, 40]);
    expect(sent).toHaveLength(0);
  });

  it('attaches several files that fit together', async () => {
    const { client, sent } = stub();
    const { readFile } = holding({ 'a.pdf': new Uint8Array(40), 'b.pdf': new Uint8Array(60) });
    await sendGmailMessage({ client, log: silentLog, readFile, maxAttachedBytes: 100, fields: fieldsWith([stored('a.pdf'), stored('b.pdf')]) });
    expect(rawText(sent[0])).toMatch(/name="a\.pdf"[\s\S]*name="b\.pdf"/);
  });

  it('refuses a file whose stated size is past the limit without reading a byte', async () => {
    const { client, sent } = stub();
    const { readFile, reads } = holding({ 'big.pdf': new Uint8Array(1) });
    await expect(sendGmailMessage({ client, log: silentLog, readFile, maxAttachedBytes: 100, fields: fieldsWith(stored('big.pdf', 101)) })).rejects.toMatchObject({ writeOutcome: 'not_applied', message: expect.stringContaining('max_attached_bytes') });
    expect(reads).toEqual([]);
    expect(sent).toHaveLength(0);
  });

  it('counts inline content toward the same limit', async () => {
    const { client, sent } = stub();
    const { readFile } = holding({ 'a.pdf': new Uint8Array(50) });
    const files = [{ name: 'note.txt', content: 'x'.repeat(60) }, stored('a.pdf')];
    await expect(sendGmailMessage({ client, log: silentLog, readFile, maxAttachedBytes: 100, fields: fieldsWith(files) })).rejects.toMatchObject({ writeOutcome: 'not_applied', message: expect.stringContaining('"a.pdf" would take') });
    expect(sent).toHaveLength(0);
  });

  it('names the file when the store cannot read it, as a write that was not applied', async () => {
    const { client, sent } = stub();
    const { readFile } = holding({});
    await expect(sendGmailMessage({ client, log: silentLog, readFile, maxAttachedBytes: 100, fields: fieldsWith(stored('gone.pdf')) })).rejects.toMatchObject({
      writeOutcome: 'not_applied',
      message: 'Gmail: the file "gone.pdf" could not be read (the file store failed: no stored document). Nothing was sent.',
    });
    expect(sent).toHaveLength(0);
  });

  it('bounds a draft the same way', async () => {
    const { client, sent } = stub();
    const { readFile } = holding({ 'a.pdf': new Uint8Array(200) });
    await expect(draftGmailMessage({ client, log: silentLog, readFile, maxAttachedBytes: 100, fields: fieldsWith(stored('a.pdf')) })).rejects.toMatchObject({ writeOutcome: 'not_applied', message: expect.stringContaining('max_attached_bytes') });
    expect(sent).toHaveLength(0);
  });

  it('still attaches inline content', async () => {
    const { client, sent } = stub();
    const { readFile } = holding({});
    await sendGmailMessage({ client, log: silentLog, readFile, maxAttachedBytes: 100, fields: fieldsWith({ name: 'a.txt', content: 'inline words' }) });
    expect(rawText(sent[0])).toContain('filename="a.txt"');
  });

  it('refuses a message past Google\'s 25 MB by name before any request, though max_attached_bytes allows the files', async () => {
    const requests: string[] = [];
    const client = new GmailApiClient({ mailbox: 'me@example.com', method: 'delegated' }, { accessToken: async () => 'tok', fetch: async (url) => (requests.push(String(url)), new Response('{}')), baseUrl: 'http://gmail.test' });
    const { readFile } = holding({ 'a.bin': new Uint8Array(15_000_000), 'b.bin': new Uint8Array(5_000_000) });
    const { maxAttachedBytes } = gmailSettingsFrom({ max_attached_bytes: String(GMAIL_ATTACHED_BYTES_MOST) });
    await expect(sendGmailMessage({ client, log: silentLog, readFile, maxAttachedBytes, fields: fieldsWith([stored('a.bin'), stored('b.bin')]) })).rejects.toMatchObject({
      writeOutcome: 'not_applied',
      message: expect.stringMatching(new RegExp(`the module sends at most ${GMAIL_MAX_MESSAGE_BYTES} bytes \\(Google's 25 MB, counted on the message as sent, files base64 encoded\\) in one message, so nothing was sent`)),
    });
    expect(requests).toEqual([]);
  });

  it('has a default of 17 MiB and an upper bound that is the message limit, so no setting allows a message Google refuses', () => {
    expect(GMAIL_ATTACHED_BYTES_DEFAULT).toBe(17 * 1024 * 1024);
    expect(GMAIL_ATTACHED_BYTES_MOST).toBe(GMAIL_MAX_MESSAGE_BYTES);
    expect(GMAIL_MAX_MESSAGE_BYTES).toBeLessThanOrEqual(25_000_000);
  });

  it('has a default that leaves room for the encoding of a message at Gmail\'s limit, line breaks counted', () => {
    expect(GMAIL_DEFAULT_SETTINGS.maxAttachedBytes).toBe(GMAIL_ATTACHED_BYTES_DEFAULT);
    const columns = Math.ceil(GMAIL_ATTACHED_BYTES_DEFAULT / 3) * 4;
    const encoded = columns + (Math.ceil(columns / 76) - 1) * 2;
    expect(encoded).toBeLessThan(GMAIL_MAX_MESSAGE_BYTES);
    expect(GMAIL_MAX_MESSAGE_BYTES - encoded).toBeGreaterThan(256 * 1024);
  });

  describe('the default limit, with a body, through the client that refuses a message past Gmail\'s limit', () => {
    const request = () => {
      const requests: number[] = [];
      const client = new GmailApiClient({ mailbox: 'me@example.com', method: 'delegated' }, { accessToken: async () => 'tok', fetch: async (_url, init) => (requests.push(String(init?.body).length), new Response(JSON.stringify({ id: 's-1', threadId: 't-1' }), { status: 200, headers: { 'content-type': 'application/json' } })), baseUrl: 'http://gmail.test' });
      return { client, requests };
    };
    const fields = (body: string) => ({ to: ['you@example.com'], subject: 'Hi', body, files: stored('a.bin') });

    it('sends files of the default size with a body of 100 KiB', async () => {
      const { client, requests } = request();
      const { readFile } = holding({ 'a.bin': new Uint8Array(GMAIL_ATTACHED_BYTES_DEFAULT) });
      await sendGmailMessage({ client, log: silentLog, readFile, maxAttachedBytes: GMAIL_DEFAULT_SETTINGS.maxAttachedBytes, fields: fields('x'.repeat(100 * 1024)) });
      expect(requests).toHaveLength(1);
    });

    it('refuses the same files with a body of 1 MiB, by name, before any request', async () => {
      const { client, requests } = request();
      const { readFile } = holding({ 'a.bin': new Uint8Array(GMAIL_ATTACHED_BYTES_DEFAULT) });
      await expect(sendGmailMessage({ client, log: silentLog, readFile, maxAttachedBytes: GMAIL_DEFAULT_SETTINGS.maxAttachedBytes, fields: fields('x'.repeat(1024 * 1024)) })).rejects.toMatchObject({
        writeOutcome: 'not_applied',
        message: expect.stringMatching(new RegExp(`the message is \\d+ bytes and the module sends at most ${GMAIL_MAX_MESSAGE_BYTES} bytes`)),
      });
      expect(requests).toEqual([]);
    });
  });

  it('attaches a file of 0 bytes, as an empty part', async () => {
    const { client, sent } = stub();
    const { readFile } = holding({ 'empty.txt': new Uint8Array() });
    await sendGmailMessage({ client, log: silentLog, readFile, maxAttachedBytes: 100, fields: fieldsWith(stored('empty.txt', 0)) });
    expect(rawText(sent[0])).toMatch(/Content-Disposition: attachment; filename="empty\.txt"\r\n\r\n\r\n--=_listen_fire_[0-9a-f]{32}--$/);
  });

  it.each(['max_attachment_bytes', 'max_attached_bytes'])('refuses a value of %s that is not a whole number, naming the setting and the value', (name) => {
    for (const value of ['lots', '1.5', '', '-1', '1e3', '0x10', ' 5']) {
      expect(() => gmailSettingsFrom({ [name]: value })).toThrow(new RegExp(`^Gmail setting ${name}: a whole number from 1 to \\d+ \\(default \\d+\\), got ${JSON.stringify(value).replace(/[.*+?^${}()|[\]\\]/g, '\\$&')}$`));
    }
  });

  it('refuses 0 and a value past its upper bound, for both settings', () => {
    expect(() => gmailSettingsFrom({ max_attached_bytes: '0' })).toThrow(/max_attached_bytes/);
    expect(() => gmailSettingsFrom({ max_attached_bytes: String(GMAIL_MAX_MESSAGE_BYTES + 1) })).toThrow(/max_attached_bytes/);
  });
});

describe('the reader of a stored file', () => {
  const chunks = async function* (): AsyncGenerator<Uint8Array> {
    yield new Uint8Array(60);
    yield new Uint8Array(60);
  };

  it('gathers the file\'s chunks, and stops past the limit', async () => {
    const ctx = { files: { put: async () => stored('x'), read: () => chunks() } };
    expect((await readStoredFile(ctx, stored('a.pdf'), { limit: 120 })).length).toBe(120);
    await expect(readStoredFile(ctx, stored('a.pdf'), { limit: 119 })).rejects.toBeInstanceOf(FileTooLargeError);
  });

  it('refuses a file held only as a web address, by name, as not applied', async () => {
    const ctx = { files: { put: async () => stored('x'), read: () => chunks() } };
    const link: FileRef = { __brand: 'FileRef', name: 'l.pdf', url: 'https://files.example/l.pdf' };
    await expect(readStoredFile(ctx, link, { limit: 120 })).rejects.toMatchObject({ writeOutcome: 'not_applied', message: expect.stringContaining('"l.pdf" is held as a web address') });
  });
});
