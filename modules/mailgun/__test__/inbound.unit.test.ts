// Mailgun's check of a request at the module's door: a form post signed with
// the connection's secret, the webhook signing key.

import { createHmac } from 'node:crypto';

import type { ModuleCredential } from 'module-kit';
import type { InboundCheckInput } from 'movement-engine/public/adapter';
import { arrivalTriggerOf } from 'movement-engine/public/inbound';

import { adapterInProcess, refusingFiles, refusingKv } from 'module-kit';

import { mailgunModule } from '../index';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

function load() {
  const calls: string[] = [];
  const fetch: typeof globalThis.fetch = async (url) => {
    calls.push(String(url));
    return new Response('{}');
  };
  const credential: ModuleCredential = { name: 'mailgun', fields: async () => ({}), update: async () => {} };
  const loaded = adapterInProcess(mailgunModule, {
    tenant: 'team-1',
    credential,
    fetch,
    log: silent,
    files: refusingFiles('no files'),
    kv: refusingKv('no kv'),
    validateResults: true,
  });
  return { adapter: loaded.adapter, calls };
}

function request(input: { body: string; headers?: Record<string, string>; secret?: string; method?: string }): InboundCheckInput {
  return {
    request: {
      method: input.method ?? 'POST',
      path: '/api/public/webhook-sync/mailgun/mail',
      query: '',
      headers: input.headers ?? {},
      body: Buffer.from(input.body, 'utf-8').toString('base64'),
    },
    ...(input.secret !== undefined ? { secret: input.secret } : {}),
  };
}

const KEY = 'mailgun-signing-key';

function form(key = KEY, headers: Record<string, string> = {}): string {
  const timestamp = '1760000000';
  const token = 'tok-1';
  const signature = createHmac('sha256', key).update(timestamp + token).digest('hex');
  return new URLSearchParams({
    ...headers,
    sender: 'ada@example.com',
    recipient: 'in+k@lf.test',
    To: 'in+k@lf.test',
    subject: 'Hello',
    'body-plain': 'Hi there',
    'Message-Id': '<m-1@example.com>',
    attachments: JSON.stringify([{ url: 'https://storage.mailgun.net/v3/domains/lf.test/messages/m/attachments/0', name: 'deck.pdf', 'content-type': 'application/pdf', size: 3 }]),
    timestamp,
    token,
    signature,
  }).toString();
}

/** The fields of the one email an accepted post arrives as. */
async function landed(input: InboundCheckInput): Promise<Record<string, unknown>> {
  const answer = await load().adapter.checkInbound!(input);
  const arrival = answer.outcome === 'accepted' ? answer.arrivals?.[0] : undefined;
  if (arrival === undefined || 'gone' in arrival) throw new Error('no email arrived');
  return arrival.landing.fields;
}

describe('@lf/mailgun checks its own inbound', () => {
  it('accepts a post signed with the key, as one email arriving on Emails under its plus-suffix', async () => {
    const { adapter, calls } = load();
    const answer = await adapter.checkInbound!(request({ body: form(), secret: KEY }));
    expect(answer.outcome).toBe('accepted');
    if (answer.outcome !== 'accepted') return;
    expect(answer.events).toEqual([]);
    expect(answer.arrivals).toHaveLength(1);
    expect(answer.arrivals?.[0]).toMatchObject({
      edge: 'Emails',
      identity: '<m-1@example.com>',
      landing: { recordType: 'Email', fields: { bodyText: 'Hi there', content: 'Hi there', subject: 'Hello', sender: 'ada@example.com', Key: 'k' } },
    });
    expect(answer.arrivals?.[0]).not.toHaveProperty('key');
    expect(calls).toEqual([]);
  });

  it('reads the attachments Mailgun lists, each handle its storage URL', async () => {
    const fields = await landed(request({ body: form(), secret: KEY }));
    expect(fields['attachments']).toEqual([
      { key: 'https://storage.mailgun.net/v3/domains/lf.test/messages/m/attachments/0', url: 'https://storage.mailgun.net/v3/domains/lf.test/messages/m/attachments/0', filename: 'deck.pdf', contentType: 'application/pdf', size: 3 },
    ]);
  });

  it("carries only the email's own fields: the token, timestamp and signature prove the post and are never in the record", async () => {
    const { adapter } = load();
    const answer = await adapter.checkInbound!(request({ body: form(), secret: KEY }));
    expect(answer.outcome).toBe('accepted');
    if (answer.outcome !== 'accepted') return;
    const arrival = answer.arrivals?.[0];
    const fields = arrival !== undefined && 'landing' in arrival ? arrival.landing.fields : {};
    for (const signing of ['token', 'timestamp', 'signature']) expect(fields).not.toHaveProperty(signing);
    expect(fields).toMatchObject({ subject: 'Hello', sender: 'ada@example.com', recipient: 'in+k@lf.test' });
    expect(JSON.stringify(answer)).not.toContain('tok-1');
  });

  it('refuses a post signed with another key (406, never retried)', async () => {
    const { adapter } = load();
    expect(await adapter.checkInbound!(request({ body: form('wrong'), secret: KEY }))).toEqual({ outcome: 'refused', status: 406 });
  });

  it('refuses a post with no signature or no sender, and any post when no key is set', async () => {
    const { adapter } = load();
    const unsigned = new URLSearchParams({ sender: 'ada@example.com', subject: 'x' }).toString();
    expect(await adapter.checkInbound!(request({ body: unsigned, secret: KEY }))).toEqual({ outcome: 'refused', status: 406 });
    const senderless = new URLSearchParams([...new URLSearchParams(form())].filter(([name]) => name !== 'sender')).toString();
    expect(await adapter.checkInbound!(request({ body: senderless, secret: KEY }))).toEqual({ outcome: 'refused', status: 406 });
    expect(await adapter.checkInbound!(request({ body: form() }))).toEqual({ outcome: 'refused', status: 401 });
  });

  it('refuses a Resend notification: the door checks only its own scheme', async () => {
    const { adapter, calls } = load();
    const body = JSON.stringify({ type: 'email.received', data: { email_id: 'em_1', from: 'ada@example.com' } });
    const svix = { 'svix-id': 'msg_1', 'svix-timestamp': String(Math.floor(Date.now() / 1000)), 'svix-signature': 'v1,abc' };
    expect(await adapter.checkInbound!(request({ body, headers: svix, secret: KEY }))).toEqual({ outcome: 'refused', status: 406 });
    expect(calls).toEqual([]);
  });

  it("the door names an email's sender on its arrival, and claims nothing", async () => {
    const { adapter } = load();
    const answer = await adapter.checkInbound!(request({ body: form(KEY, { 'X-Forwarded-For': 'dealflow@fund.example' }), secret: KEY }));
    const arrival = answer.outcome === 'accepted' ? answer.arrivals?.[0] : undefined;
    if (arrival === undefined || 'gone' in arrival) throw new Error('no email arrived');
    const forwarded = arrivalTriggerOf({ pipelineInputId: 'inbox:triage', adapterType: 'mailgun', arrival, now: new Date() });
    expect(forwarded.arrival).not.toHaveProperty('actor');
    // Hosts no longer ask a module who acted (adapter protocol 2.10).
    expect('extractActor' in adapter).toBe(false);
    expect('getActorCandidates' in adapter).toBe(false);
  });

  it('a message says which inboxes forwarded it, as a list of addresses: none when no header names one', async () => {
    const forwarded = await landed(request({ body: form(KEY, { 'X-Forwarded-For': 'Dealflow@Portfolio.example', 'Delivered-To': 'dealflow@portfolio.example' }), secret: KEY }));
    expect(forwarded['forwardedThrough']).toEqual(['dealflow@portfolio.example']);
    expect(forwarded['sender']).toBe('ada@example.com');
    expect((await landed(request({ body: form(), secret: KEY })))['forwardedThrough']).toEqual([]);
    // Direct mail is delivered to the recipient, so a header naming the recipient forwards through nothing.
    const toRecipient = await landed(request({ body: form(KEY, { 'Delivered-To': 'IN+k@lf.test', 'X-Original-To': 'in+k@lf.test' }), secret: KEY }));
    expect(toRecipient['forwardedThrough']).toEqual([]);
    const both = await landed(request({ body: form(KEY, { 'X-Forwarded-For': 'dealflow@portfolio.example', 'Delivered-To': 'in+k@lf.test' }), secret: KEY }));
    expect(both['forwardedThrough']).toEqual(['dealflow@portfolio.example']);
  });

  it('describes Forwarded Through as a list of text', async () => {
    const { adapter } = load();
    const email = await adapter.describe('Email');
    expect(email?.fields.find((field) => field.displayName === 'Forwarded Through')).toMatchObject({ fieldId: 'forwardedThrough', kind: 'string', cardinality: 'many', writable: false });
  });

  it('accepts a post signed with another key when the host replays its own capture of it, and only then', async () => {
    const { adapter } = load();
    const replayed = await adapter.checkInbound!({ ...request({ body: form('wrong') }), replayed: true });
    expect(replayed).toMatchObject({ outcome: 'accepted', arrivals: [{ edge: 'Emails' }] });
    expect(await adapter.checkInbound!({ ...request({ body: form('wrong'), headers: { replayed: 'true' }, secret: KEY }), replayed: false })).toEqual({ outcome: 'refused', status: 406 });
  });

  it('takes no GET', async () => {
    const { adapter } = load();
    expect(await adapter.checkInbound!(request({ body: '', method: 'GET', secret: KEY }))).toEqual({ outcome: 'refused', status: 405 });
  });
});
