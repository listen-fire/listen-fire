// An attachment read out of a message: the bytes come from Gmail's attachment
// endpoint, are answered as the file's source with their size and type, and
// every refusal names its cause and (past a limit) its setting.

import { GmailAdapter } from '../adapter';
import { GmailApiClient } from '../api_client';
import { GMAIL_ATTACHMENT_BYTES_DEFAULT, GMAIL_DEFAULT_SETTINGS, gmailSettingsFrom } from '../settings';
import { moduleFileRef } from 'module-kit/files';
import { GMAIL_ADAPTER_TYPE, encodeAttachmentId } from '../types';
import { silentLog } from './host';

type Answer = { status: number; body: unknown };

function adapterOver(input: { answers: Record<string, Answer>; settings?: Record<string, string> }): { adapter: GmailAdapter; requested: string[] } {
  const requested: string[] = [];
  const fetchStub: typeof fetch = async (url) => {
    const path = new URL(String(url)).pathname;
    requested.push(path);
    const answer = input.answers[path] ?? { status: 404, body: { error: { code: 404, message: 'Not Found' } } };
    return new Response(JSON.stringify(answer.body), { status: answer.status, headers: { 'content-type': 'application/json' } });
  };
  const client = new GmailApiClient({ mailbox: 'me@example.com', method: 'delegated' }, { accessToken: async () => 'tok', fetch: fetchStub, baseUrl: 'http://gmail.test' });
  const settings = input.settings === undefined ? GMAIL_DEFAULT_SETTINGS : gmailSettingsFrom(input.settings);
  return { adapter: new GmailAdapter({ client: async () => client, log: silentLog, settings, readFile: async () => new Uint8Array() }), requested };
}

const refOf = (input: { size?: number; contentType?: string } = {}) =>
  moduleFileRef({ adapterType: GMAIL_ADAPTER_TYPE, name: 'a.bin', handle: encodeAttachmentId({ messageId: 'm-1', attachmentId: 'att-1' }), ...input });
const PATH = '/gmail/v1/users/me/messages/m-1/attachments/att-1';

describe('an attachment read out of a message', () => {
  it('answers the decoded bytes with their size and the type the file value carries', async () => {
    const bytes = Uint8Array.from({ length: 1000 }, (_, i) => (i * 7) % 256);
    const { adapter } = adapterOver({ answers: { [PATH]: { status: 200, body: { size: 1000, data: Buffer.from(bytes).toString('base64url') } } } });
    const answer = await adapter.download({ ref: refOf({ contentType: 'application/pdf', size: 1000 }) });
    expect(answer.size).toBe(1000);
    expect(answer.contentType).toBe('application/pdf');
    expect(Buffer.from(answer.source as Uint8Array).equals(Buffer.from(bytes))).toBe(true);
  });

  it('refuses a listed size past max_attachment_bytes before any request, naming the setting', async () => {
    const { adapter, requested } = adapterOver({ answers: {}, settings: { max_attachment_bytes: '100' } });
    await expect(adapter.download({ ref: refOf({ size: 101 }) })).rejects.toThrow(/101 bytes, past the 100 bytes .*max_attachment_bytes/);
    expect(requested).toEqual([]);
  });

  it('refuses bytes Gmail sends past the limit although the listed size did not say so, and answers nothing', async () => {
    const { adapter } = adapterOver({ answers: { [PATH]: { status: 200, body: { size: 300, data: Buffer.alloc(300, 1).toString('base64url') } } }, settings: { max_attachment_bytes: '100' } });
    await expect(adapter.download({ ref: refOf() })).rejects.toThrow(/300 bytes, past the 100 bytes .*max_attachment_bytes.*not stored/);
  });

  it('accepts bytes exactly at the limit', async () => {
    const { adapter } = adapterOver({ answers: { [PATH]: { status: 200, body: { size: 100, data: Buffer.alloc(100, 1).toString('base64url') } } }, settings: { max_attachment_bytes: '100' } });
    expect((await adapter.download({ ref: refOf({ size: 100 }) })).size).toBe(100);
  });

  it('counts the bytes, not the line breaks, so bytes exactly at the limit are accepted when Gmail sends them in lines', async () => {
    const bytes = Buffer.alloc(100, 7);
    const lined = bytes.toString('base64').replace(/(.{76})/g, '$1\r\n');
    expect(lined.length).toBeGreaterThan(136);
    const { adapter } = adapterOver({ answers: { [PATH]: { status: 200, body: { size: 100, data: lined } } }, settings: { max_attachment_bytes: '100' } });
    expect((await adapter.download({ ref: refOf({ size: 100 }) })).size).toBe(100);
  });

  it('refuses one byte past the limit with the count of bytes, line breaks left out', async () => {
    const lined = Buffer.alloc(101, 7).toString('base64').replace(/(.{76})/g, '$1\r\n');
    const { adapter } = adapterOver({ answers: { [PATH]: { status: 200, body: { data: lined } } }, settings: { max_attachment_bytes: '100' } });
    await expect(adapter.download({ ref: refOf() })).rejects.toThrow(/is 101 bytes, past the 100 bytes/);
  });

  it('fails by name when Gmail no longer has the attachment', async () => {
    const { adapter } = adapterOver({ answers: {} });
    await expect(adapter.download({ ref: refOf() })).rejects.toThrow(/attachment "a\.bin" of message m-1 is not in the mailbox any more \(Gmail answered 404\)/);
  });

  it('refuses a handle this module did not issue, without a request', async () => {
    const { adapter, requested } = adapterOver({ answers: {} });
    const foreign = moduleFileRef({ adapterType: GMAIL_ADAPTER_TYPE, name: 'x', handle: 'no-separator' });
    await expect(adapter.download({ ref: foreign })).rejects.toThrow(/not one this module issued/);
    expect(requested).toEqual([]);
  });

  it('reads the setting: a bad value fails naming it, the default is Gmail\'s 25 MiB', () => {
    expect(GMAIL_DEFAULT_SETTINGS.maxAttachmentBytes).toBe(GMAIL_ATTACHMENT_BYTES_DEFAULT);
    expect(GMAIL_ATTACHMENT_BYTES_DEFAULT).toBe(25 * 1024 * 1024);
    expect(() => gmailSettingsFrom({ max_attachment_bytes: '0' })).toThrow(/max_attachment_bytes/);
    expect(() => gmailSettingsFrom({ max_attachment_bytes: String(100 * 1024 * 1024 + 1) })).toThrow(/max_attachment_bytes/);
  });
});

describe('an attachment Gmail answers wrongly is not stored as a whole file', () => {
  const answer = (body: unknown) => ({ [PATH]: { status: 200, body } });
  const bytes = Uint8Array.from({ length: 200 }, (_, i) => (i * 11) % 256);
  const good = Buffer.from(bytes).toString('base64url');

  it('refuses an answer with no data when a size above 0 is listed, giving that size', async () => {
    const { adapter } = adapterOver({ answers: answer({ size: 200 }) });
    await expect(adapter.download({ ref: refOf({ size: 200 }) })).rejects.toThrow(/attachment "a\.bin" of message m-1 could not be stored: Gmail answered with no bytes, and its size is 200/);
  });

  it('refuses an answer whose data is empty text and has no size anywhere, as one with no data', async () => {
    const { adapter } = adapterOver({ answers: answer({ data: '' }) });
    await expect(adapter.download({ ref: refOf() })).rejects.toThrow(/could not be stored: Gmail answered with no bytes and no size/);
  });

  it('refuses an answer with no data and no size at all, since an empty file cannot be told from a missing one', async () => {
    const { adapter } = adapterOver({ answers: answer({}) });
    await expect(adapter.download({ ref: refOf() })).rejects.toThrow(/could not be stored: Gmail answered with no bytes and no size/);
  });

  it('stores a true empty attachment as 0 bytes, whether data is absent or empty', async () => {
    for (const body of [{ size: 0 }, { size: 0, data: '' }]) {
      const { adapter } = adapterOver({ answers: answer(body) });
      const stored = await adapter.download({ ref: refOf({ size: 0 }) });
      expect(stored.size).toBe(0);
      expect(stored.source).toEqual(new Uint8Array());
    }
  });

  it('refuses data that holds a character outside the alphabet', async () => {
    const { adapter } = adapterOver({ answers: answer({ size: 200, data: `${good.slice(0, 50)}!${good.slice(51)}` }) });
    await expect(adapter.download({ ref: refOf({ size: 200 }) })).rejects.toThrow(/could not be stored: its bytes are not base64 \(U\+0021 at character 51 is not in the base64 alphabet\)\.$/);
  });

  it('refuses data with an = before the end', async () => {
    const { adapter } = adapterOver({ answers: answer({ size: 200, data: `${good.slice(0, 40)}=${good.slice(41)}` }) });
    await expect(adapter.download({ ref: refOf({ size: 200 }) })).rejects.toThrow(/its bytes are not base64 \(U\+003D at character 41 is not in the base64 alphabet\)/);
  });

  it('refuses bytes whose length is not the size in the answer, giving both numbers', async () => {
    const { adapter } = adapterOver({ answers: answer({ size: 300, data: good }) });
    await expect(adapter.download({ ref: refOf() })).rejects.toThrow(/could not be stored: 200 bytes arrived, but Gmail's answer for the attachment gives its size as 300/);
  });

  it('refuses bytes whose length is not the size the message lists, when the answer gives none', async () => {
    const { adapter } = adapterOver({ answers: answer({ data: good }) });
    await expect(adapter.download({ ref: refOf({ size: 250 }) })).rejects.toThrow(/could not be stored: 200 bytes arrived, but the message's list of parts gives the size as 250/);
  });

  it('refuses a listed size that disagrees even when the answer\'s own size matches the bytes', async () => {
    const { adapter } = adapterOver({ answers: answer({ size: 200, data: good }) });
    await expect(adapter.download({ ref: refOf({ size: 250 }) })).rejects.toThrow(/200 bytes arrived, but the message's list of parts gives the size as 250/);
  });

  it('stores bytes sent in lines of 76 and padded, as the size says', async () => {
    const lined = Buffer.from(bytes).toString('base64').replace(/(.{76})/g, '$1\r\n');
    const { adapter } = adapterOver({ answers: answer({ size: 200, data: lined }) });
    const stored = await adapter.download({ ref: refOf({ size: 200 }) });
    expect(Buffer.from(stored.source as Uint8Array).equals(Buffer.from(bytes))).toBe(true);
  });
});
