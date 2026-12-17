// Until files can move through the component, an attachment read out of Gmail
// and a file attached to a send are refused by name; inline content is sent.

import type { GmailApiClient } from '../api_client';

import { GmailAdapter } from '../adapter';
import { GMAIL_ATTACHMENTS_UNSUPPORTED, refuseAttachedFile } from '../attachments';
import { moduleFileRef } from 'module-kit/files';
import { GMAIL_ADAPTER_TYPE, encodeAttachmentId } from '../types';
import { silentLog } from './host';
import { sendGmailMessage } from '../write';

const sent: string[] = [];
const client = {
  credentials: { mailbox: 'me@example.com', method: 'delegated' },
  async sendMessage(input: { raw: string }) {
    sent.push(input.raw);
    return { id: 'sent-1', threadId: 't-1', labelIds: ['SENT'] };
  },
} as unknown as GmailApiClient;

const adapter = new GmailAdapter({ client: async () => client, readFile: refuseAttachedFile, log: silentLog });

describe('attachments, until files move through the component', () => {
  it('reading an attachment out of a message is refused by name', async () => {
    const ref = moduleFileRef({ adapterType: GMAIL_ADAPTER_TYPE, name: 'a.pdf', handle: encodeAttachmentId({ messageId: 'm-1', attachmentId: 'att-1' }) });
    await expect(adapter.resolveFileRef({ ref })).rejects.toThrow(GMAIL_ATTACHMENTS_UNSUPPORTED);
  });

  it('a file attached to a send is refused by name, as a write that was not applied, and nothing is sent', async () => {
    const fields = { to: ['you@example.com'], subject: 'Hi', body: 'Hello', files: { name: 'a.pdf', url: 'https://files.example/a.pdf' } };
    await expect(sendGmailMessage({ client, log: silentLog, readFile: refuseAttachedFile, fields })).rejects.toMatchObject({ writeOutcome: 'not_applied', message: GMAIL_ATTACHMENTS_UNSUPPORTED });
    expect(sent).toHaveLength(0);
  });

  it('inline content is attached', async () => {
    const fields = { to: ['you@example.com'], subject: 'Hi', body: 'Hello', files: { name: 'a.txt', content: 'inline words' } };
    await sendGmailMessage({ client, log: silentLog, readFile: refuseAttachedFile, fields });
    expect(Buffer.from(sent[0] ?? '', 'base64url').toString('utf8')).toContain('filename="a.txt"');
  });
});
