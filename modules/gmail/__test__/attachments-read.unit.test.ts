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
