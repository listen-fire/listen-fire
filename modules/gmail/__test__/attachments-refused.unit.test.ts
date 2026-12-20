// Until a send moves a file's bytes, a file attached to a send is refused by name; inline content is sent.

import type { GmailApiClient } from '../api_client';

import { GMAIL_ATTACHMENTS_UNSUPPORTED, refuseAttachedFile } from '../attachments';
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

describe('attachments, until files move through the component', () => {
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
