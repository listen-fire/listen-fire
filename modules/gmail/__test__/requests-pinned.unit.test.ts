// Each of the nine requests the client sends is pinned against what the client
// sent when it was built on googleapis. That client was run once, with every
// call, against the fake in packages/fake-channels; what it sent is kept in
// fixtures/old_requests.json. This test runs the same calls in the same order
// against the same fake and compares every request: its method, its path, its
// query (in the order sent, and as it goes on the wire), its content type, its
// token and its body.

import { spawn, type ChildProcess } from 'node:child_process';
import { mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { createInterface } from 'node:readline';

import { GmailApiClient } from '../api_client';

interface Pinned {
  call: string;
  method: string;
  path: string;
  search: string;
  query: Array<[string, string]>;
  contentType: string | null;
  authorization: string | null;
  body?: string;
}

const FIXTURE = JSON.parse(readFileSync(join(__dirname, 'fixtures/old_requests.json'), 'utf8')) as { requests: Pinned[] };
const FAKE = require.resolve('@listen-fire/fake-channels/bin/fake-channels.cjs');
const SEND = 'https://www.googleapis.com/auth/gmail.send';
const COMPOSE = 'https://www.googleapis.com/auth/gmail.compose';

let fake: ChildProcess;
let base: string;

beforeAll(async () => {
  fake = spawn(process.execPath, [FAKE], { cwd: mkdtempSync(join(tmpdir(), 'gmail-pinned-')), env: { ...process.env, FAKE_CHANNELS_PORT: '0' }, stdio: ['ignore', 'pipe', 'inherit'] });
  base = await new Promise<string>((found) => {
    createInterface({ input: fake.stdout! }).on('line', (line) => {
      const port = /running on http:\/\/127\.0\.0\.1:(\d+)/.exec(line)?.[1];
      if (port !== undefined) found(`http://127.0.0.1:${port}`);
    });
  });
}, 30_000);

afterAll(() => {
  fake.kill('SIGTERM');
});

it('sends what the googleapis client sent, request for request', async () => {
  await fetch(`${base}/fake-gmail/messages`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ id: 'msg-1', subject: 'Q3 figures', from: 'rita@acme.com', bodyText: 'Figures attached.', attachments: [{ filename: 'figures.csv', contentType: 'text/csv', content: 'a,b\n1,2\n' }] }),
  });
  const sent: Pinned[] = [];
  let call = '';
  const recorder: typeof fetch = async (input, init) => {
    const request = new Request(input as RequestInfo, init);
    const bytes = request.body === null ? null : Buffer.from(await request.clone().arrayBuffer());
    const url = new URL(request.url);
    sent.push({
      call,
      method: request.method,
      path: url.pathname,
      search: url.search,
      query: [...url.searchParams.entries()],
      contentType: request.headers.get('content-type'),
      authorization: request.headers.get('authorization'),
      ...(bytes === null ? {} : { body: bytes.toString('utf8') }),
    });
    return fetch(request);
  };
  const client = new GmailApiClient({ mailbox: 'me@example.com', method: 'oauth', grantedScopes: [SEND, COMPOSE] }, { accessToken: async (scope) => `tok-${scope}`, fetch: recorder, baseUrl: base });
  const raw = Buffer.from('From: me@example.com\r\nTo: a@example.com\r\nSubject: Hi\r\n\r\nbody', 'utf8').toString('base64url');
  const steps: Array<[string, () => Promise<unknown>]> = [
    ['getProfile', () => client.getProfile()],
    ['listLabels', () => client.listLabels()],
    ['listMessages all options', () => client.listMessages({ query: 'from:a b "c d"', labelIds: ['INBOX', 'UNREAD'], maxResults: 700, pageToken: 'tok/1+2=', includeSpamTrash: true })],
    ['listMessages no options', () => client.listMessages({})],
    ['listMessages spam false', () => client.listMessages({ includeSpamTrash: false, maxResults: 5 })],
    ['getMessage', () => client.getMessage('msg-1')],
    ['getMessage awkward id', () => client.getMessage('a/b?c d')],
    ['getRawMessage', () => client.getRawMessage('msg-1')],
    ['listHistory defaults', () => client.listHistory({ startHistoryId: '1' })],
    ['listHistory all options', () => client.listHistory({ startHistoryId: '1', labelId: 'INBOX', pageToken: 'p/1+2=', types: ['messageAdded', 'labelAdded'] })],
    ['sendMessage', () => client.sendMessage({ raw })],
    ['sendMessage in thread', () => client.sendMessage({ raw, threadId: 'thread-9' })],
    ['createDraft', () => client.createDraft({ raw })],
    ['createDraft in thread', () => client.createDraft({ raw, threadId: 'thread-9' })],
    ['getAttachment', async () => new TextDecoder().decode(await client.getAttachment({ messageId: 'msg-1', attachmentId: 'msg-1-att-1', maxBytes: 1_000_000 }))],
    ['getAttachment awkward ids', () => client.getAttachment({ messageId: 'a/b', attachmentId: 'c d', maxBytes: 1_000_000 })],
  ];
  const answers: Record<string, unknown> = {};
  for (const [name, step] of steps) {
    call = name;
    try {
      answers[name] = await step();
    } catch (error) {
      answers[name] = error;
    }
  }

  expect(sent).toEqual(FIXTURE.requests);
  expect(answers['getProfile']).toMatchObject({ emailAddress: 'dev-loop@listen-fire.local' });
  expect(answers['listMessages no options']).toEqual({ messages: [{ id: 'msg-1', threadId: 'msg-1' }] });
  expect(answers['getAttachment']).toBe('a,b\n1,2\n');
  expect(answers['sendMessage in thread']).toMatchObject({ threadId: 'thread-9', labelIds: ['SENT'] });
  expect(answers['createDraft']).toMatchObject({ message: { id: expect.stringMatching(/^draftmsg-/) } });
  // The two awkward ids reach the fake as the ids they are, so it answers not found.
  expect(answers['getMessage awkward id']).toMatchObject({ failure: 'no_such_mailbox', status: 404 });
  expect(answers['getAttachment awkward ids']).toMatchObject({ failure: 'no_such_mailbox', status: 404 });
});
