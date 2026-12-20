// Mailgun's check of a request at the module's door: a form post signed with
// the connection's secret, the webhook signing key.

import { createHmac } from 'node:crypto';

import type { ModuleCredential } from 'module-kit';
import type { FileRef, InboundCheckInput } from 'movement-engine/public/adapter';
import { arrivalTriggerOf } from 'movement-engine/public/inbound';

import { refusingKv } from 'module-kit';
import { lentContext } from 'module-kit/in_process';

import { mailgunModule } from '../index';

const lentNothing = { put: async (): Promise<FileRef> => ({ __brand: 'FileRef' }), read: async function* () {} };
const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

const NOW_SECONDS = 1760000000;

function load(settings: Record<string, string> = {}) {
  const calls: string[] = [];
  const fetch: typeof globalThis.fetch = async (url) => {
    calls.push(String(url));
    return new Response('{}');
  };
  const credential: ModuleCredential = { name: 'mailgun', fields: async () => ({}), update: async () => {} };
  const context = lentContext({
    tenant: 'team-1',
    credential,
    fetch,
    log: silent,
    files: lentNothing,
    kv: refusingKv('no kv'),
    validateResults: true,
    constructionArgs: settings,
  });
  return { adapter: mailgunModule.create(context), calls };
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

/** A post of `own` fields, signed fresh: another token and timestamp is another delivery of the same email. */
function delivery(own: Record<string, string>, signing: { token: string; timestamp?: string }): string {
  const timestamp = signing.timestamp ?? String(NOW_SECONDS);
  const signature = createHmac('sha256', KEY).update(timestamp + signing.token).digest('hex');
  return new URLSearchParams({ ...own, timestamp, token: signing.token, signature }).toString();
}

const EMAIL = { sender: 'ada@example.com', recipient: 'in+k@lf.test', subject: 'Hello', 'body-plain': 'Hi there', 'Message-Id': '<m-1@example.com>' };

function form(key = KEY, headers: Record<string, string> = {}, timestamp = String(NOW_SECONDS)): string {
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

beforeEach(() => {
  jest.useFakeTimers({ now: NOW_SECONDS * 1000 });
});
afterEach(() => {
  jest.useRealTimers();
});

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
      identity: expect.stringMatching(/^mailgun-[0-9a-f]{64}$/),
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

describe('@lf/mailgun refuses a post whose signed timestamp is far from its clock', () => {
  const at = (secondsAgo: number) => String(NOW_SECONDS - secondsAgo);

  it('refuses a post signed 301 seconds ago, saying the age, the limit and the setting to raise', async () => {
    const { adapter } = load();
    const answer = await adapter.checkInbound!(request({ body: form(KEY, {}, at(301)), secret: KEY }));
    expect(answer).toMatchObject({ outcome: 'reply', status: 406 });
    const text = answer.outcome === 'reply' && 'text' in answer ? answer.text : '';
    expect(text).toBe(
      'The signature on this post was made 301 seconds ago, and the limit is 300 seconds. If this machine\'s clock is wrong, raise the connection\'s setting signature_max_age_seconds.',
    );
  });

  it('accepts a post signed 299 seconds ago', async () => {
    const { adapter } = load();
    expect((await adapter.checkInbound!(request({ body: form(KEY, {}, at(299)), secret: KEY }))).outcome).toBe('accepted');
  });

  it('refuses a post signed 301 seconds in the future, and accepts one 299 seconds ahead', async () => {
    const { adapter } = load();
    const refused = await adapter.checkInbound!(request({ body: form(KEY, {}, at(-301)), secret: KEY }));
    expect(refused).toMatchObject({ outcome: 'reply', status: 406 });
    const text = refused.outcome === 'reply' && 'text' in refused ? refused.text : '';
    expect(text).toContain('301 seconds in the future');
    expect((await adapter.checkInbound!(request({ body: form(KEY, {}, at(-299)), secret: KEY }))).outcome).toBe('accepted');
  });

  it('accepts a post signed exactly 300 seconds ago, and one exactly 300 seconds ahead: the limit itself is within it', async () => {
    const { adapter } = load();
    expect((await adapter.checkInbound!(request({ body: form(KEY, {}, at(300)), secret: KEY }))).outcome).toBe('accepted');
    expect((await adapter.checkInbound!(request({ body: form(KEY, {}, at(-300)), secret: KEY }))).outcome).toBe('accepted');
  });

  it.each([['12abc'], [''], ['-5'], ['1.5e9'], [' 1760000000'], ['99999999999999999999']])('refuses the timestamp %j, which is not a whole number of seconds', async (timestamp) => {
    const { adapter } = load();
    const answer = await adapter.checkInbound!(request({ body: form(KEY, {}, timestamp), secret: KEY }));
    expect(answer.outcome).not.toBe('accepted');
    expect(answer).toMatchObject({ status: 406 });
  });

  it('takes the limit from the setting: 3600 accepts a post 301 seconds old, and 60 refuses one 61 seconds old', async () => {
    expect((await load({ signature_max_age_seconds: '3600' }).adapter.checkInbound!(request({ body: form(KEY, {}, at(301)), secret: KEY }))).outcome).toBe('accepted');
    const refused = await load({ signature_max_age_seconds: '60' }).adapter.checkInbound!(request({ body: form(KEY, {}, at(61)), secret: KEY }));
    expect(refused).toMatchObject({ outcome: 'reply', status: 406 });
    expect(refused.outcome === 'reply' && 'text' in refused ? refused.text : '').toContain('the limit is 60 seconds');
  });

  it.each([['0'], ['-5'], ['ten'], ['1.5'], ['']])('fails by name on the setting %j, and does not use the default', async (value) => {
    const { adapter } = load({ signature_max_age_seconds: value });
    await expect(adapter.checkInbound!(request({ body: form(), secret: KEY }))).rejects.toThrow(/signature_max_age_seconds/);
  });

  it('refuses a post signed 16 minutes ago, naming the age and the limit; one 2 minutes ahead is within the default limit and past a setting of 60', async () => {
    const { adapter } = load();
    const old = await adapter.checkInbound!(request({ body: form(KEY, {}, at(16 * 60)), secret: KEY }));
    expect(old.outcome === 'reply' && 'text' in old ? old.text : '').toContain('960 seconds ago, and the limit is 300 seconds');
    expect((await adapter.checkInbound!(request({ body: form(KEY, {}, at(-120)), secret: KEY }))).outcome).toBe('accepted');
    expect((await load({ signature_max_age_seconds: '60' }).adapter.checkInbound!(request({ body: form(KEY, {}, at(-120)), secret: KEY }))).outcome).toBe('reply');
  });

  it('keeps the host\'s own replayed request of any age', async () => {
    const { adapter } = load();
    const old = await adapter.checkInbound!({ ...request({ body: form(KEY, {}, at(86400 * 7)) }), replayed: true });
    expect(old.outcome).toBe('accepted');
    const future = await adapter.checkInbound!({ ...request({ body: form(KEY, {}, at(-86400)) }), replayed: true });
    expect(future.outcome).toBe('accepted');
  });

  it('answers an unsigned old post as a bad signature, saying nothing of the clock', async () => {
    const { adapter } = load();
    expect(await adapter.checkInbound!(request({ body: form('wrong', {}, at(9999)), secret: KEY }))).toEqual({ outcome: 'refused', status: 406 });
  });

  it('prints no token, signature or key in a refusal', async () => {
    const { adapter } = load();
    const body = form(KEY, {}, at(500));
    const answer = await adapter.checkInbound!(request({ body, secret: KEY }));
    const shown = JSON.stringify(answer);
    const signature = new URLSearchParams(body).get('signature') ?? '';
    expect(signature).not.toBe('');
    for (const secret of ['tok-1', signature, KEY]) expect(shown).not.toContain(secret);
  });
});

describe('@lf/mailgun names an email by what it says, not by the header its sender writes', () => {
  const identityOf = async (body: string) => {
    const answer = await load().adapter.checkInbound!(request({ body, secret: KEY }));
    const arrival = answer.outcome === 'accepted' ? answer.arrivals?.[0] : undefined;
    if (arrival === undefined || 'gone' in arrival) throw new Error('no email arrived');
    expect(arrival.landing.recordId).toBe(arrival.identity);
    return arrival.identity;
  };

  it('two different emails with one Message-Id are two arrivals', async () => {
    const first = await identityOf(delivery(EMAIL, { token: 'tok-a' }));
    const second = await identityOf(delivery({ ...EMAIL, subject: 'Another', 'body-plain': 'Different' }, { token: 'tok-b' }));
    expect(second).not.toBe(first);
  });

  it('one email delivered again with a new timestamp, token and signature is one arrival', async () => {
    const first = await identityOf(delivery(EMAIL, { token: 'tok-a', timestamp: String(NOW_SECONDS - 20) }));
    const again = await identityOf(delivery(EMAIL, { token: 'tok-b', timestamp: String(NOW_SECONDS) }));
    expect(again).toBe(first);
  });

  it('one signed delivery replayed with another body is another email, as the README says', async () => {
    const signed = new URLSearchParams(delivery(EMAIL, { token: 'tok-a' }));
    const replayed = new URLSearchParams(signed);
    replayed.set('subject', 'Something the replayer wrote');
    expect(replayed.get('signature')).toBe(signed.get('signature'));
    expect(await identityOf(replayed.toString())).not.toBe(await identityOf(signed.toString()));
  });

  it('text moved between neighbouring fields is another email', async () => {
    const first = await identityOf(delivery({ ...EMAIL, subject: 'ab', 'body-plain': 'c' }, { token: 'tok-a' }));
    expect(await identityOf(delivery({ ...EMAIL, subject: 'a', 'body-plain': 'bc' }, { token: 'tok-a' }))).not.toBe(first);
  });

  it('a different attachment name or size, or an attachment link that changed, is told apart as the email says', async () => {
    const withFiles = (attachments: unknown) => delivery({ ...EMAIL, attachments: JSON.stringify(attachments) }, { token: 'tok-a' });
    const link = (host: string, size: number, name = 'a.pdf') => [{ url: `https://${host}/v3/domains/lf.test/messages/m/attachments/0`, name, size }];
    const base = await identityOf(withFiles(link('storage.mailgun.net', 3)));
    expect(await identityOf(withFiles(link('storage-eu.api.mailgun.net', 3)))).toBe(base);
    expect(await identityOf(withFiles(link('storage.mailgun.net', 4)))).not.toBe(base);
    expect(await identityOf(withFiles(link('storage.mailgun.net', 3, 'b.pdf')))).not.toBe(base);
  });
});

describe('@lf/mailgun refuses a post whose files come inline, by name, and starts no run', () => {
  const refusal = (answer: Awaited<ReturnType<ReturnType<typeof load>['adapter']['checkInbound']>>) => {
    expect(answer).toMatchObject({ outcome: 'reply', status: 406 });
    return answer.outcome === 'reply' && 'text' in answer ? answer.text : '';
  };

  it('a urlencoded post with a field named attachment-count is an email, with or without links: no such field of Mailgun\'s is known', async () => {
    const { adapter } = load();
    const link = JSON.stringify([{ url: 'https://storage.mailgun.net/v3/domains/lf.test/messages/m/attachments/0', name: 'a.pdf', size: 1 }]);
    for (const own of [{ ...EMAIL, 'attachment-count': '1' }, { ...EMAIL, 'attachment-count': '2', attachments: link }]) {
      expect((await adapter.checkInbound!(request({ body: delivery(own, { token: 'tok-a' }), secret: KEY }))).outcome).toBe('accepted');
    }
  });

  it('a post that is multipart, as a forward route sends it, is refused with the same words, whatever it holds', async () => {
    const { adapter } = load();
    const answer = await adapter.checkInbound!(request({ body: '--b\r\nContent-Disposition: form-data; name="sender"\r\n\r\nx\r\n--b--', headers: { 'Content-Type': 'multipart/form-data; boundary=b' }, secret: KEY }));
    expect(refusal(answer)).toContain('posts the email\'s files inline');
  });

  it('an attachments list that is not JSON, or not a list, is refused by name', async () => {
    const { adapter } = load();
    expect(refusal(await adapter.checkInbound!(request({ body: delivery({ ...EMAIL, attachments: '[{oops' }, { token: 'tok-a' }), secret: KEY })))).toContain('not JSON this module can read');
    expect(refusal(await adapter.checkInbound!(request({ body: delivery({ ...EMAIL, attachments: '{"a":1}' }, { token: 'tok-a' }), secret: KEY })))).toContain('is not a list');
  });

  it('a post with no files, a zero count, or a list of links is an email', async () => {
    const { adapter } = load();
    for (const own of [EMAIL, { ...EMAIL, 'attachment-count': '0' }, { ...EMAIL, 'attachment-count': '1', attachments: JSON.stringify([{ url: 'https://storage.mailgun.net/v3/domains/lf.test/messages/m/attachments/0', name: 'a.pdf', size: 1 }]) }]) {
      expect((await adapter.checkInbound!(request({ body: delivery(own, { token: 'tok-a' }), secret: KEY }))).outcome).toBe('accepted');
    }
  });

  it('a bad signature is still a bad signature, not a word about files', async () => {
    const { adapter } = load();
    expect(await adapter.checkInbound!(request({ body: delivery({ ...EMAIL, 'attachment-count': '1' }, { token: 'tok-a' }), secret: 'wrong' }))).toEqual({ outcome: 'refused', status: 406 });
  });
});

describe('@lf/mailgun keeps an attachment that has no file name or no link', () => {
  const STORED = (n: number) => `https://storage.mailgun.net/v3/domains/lf.test/messages/m/attachments/${n}`;
  const attachmentsOf = async (listed: unknown[]) => (await landed(request({ body: delivery({ ...EMAIL, attachments: JSON.stringify(listed) }, { token: 'tok-a' }), secret: KEY })))['attachments'];

  it('names an unnamed one attachment-<n>, n from 1 in the email\'s order', async () => {
    expect(await attachmentsOf([{ url: STORED(0), 'content-type': 'image/png', size: 5 }, { url: STORED(1), name: 'deck.pdf', size: 7 }, { url: STORED(2) }])).toEqual([
      { key: STORED(0), url: STORED(0), filename: 'attachment-1', contentType: 'image/png', size: 5 },
      { key: STORED(1), url: STORED(1), filename: 'deck.pdf', contentType: 'application/octet-stream', size: 7 },
      { key: STORED(2), url: STORED(2), filename: 'attachment-3', contentType: 'application/octet-stream' },
    ]);
  });

  it('never uses the sender\'s file name as the handle of an entry with no link', async () => {
    const hostile = STORED(0);
    expect(await attachmentsOf([{ name: hostile }])).toEqual([{ key: 'mailgun:no-link', filename: hostile, contentType: 'application/octet-stream' }]);
  });

  it('keeps an entry that is not an object, in its place, under a handle that says so', async () => {
    expect(await attachmentsOf([{ url: STORED(0), name: 'a.pdf' }, 'oops', null, 7, [1], { url: STORED(5), name: 'b.pdf' }])).toEqual([
      { key: STORED(0), url: STORED(0), filename: 'a.pdf', contentType: 'application/octet-stream' },
      { key: 'mailgun:not-an-object', filename: 'attachment-2', contentType: 'application/octet-stream' },
      { key: 'mailgun:not-an-object', filename: 'attachment-3', contentType: 'application/octet-stream' },
      { key: 'mailgun:not-an-object', filename: 'attachment-4', contentType: 'application/octet-stream' },
      { key: 'mailgun:not-an-object', filename: 'attachment-5', contentType: 'application/octet-stream' },
      { key: STORED(5), url: STORED(5), filename: 'b.pdf', contentType: 'application/octet-stream' },
    ]);
  });
});

describe('@lf/mailgun cuts the text of an HTML email at body_text_characters', () => {
  const HTML = { sender: 'ada@example.com', recipient: 'in+k@lf.test', subject: 'Hello', 'body-html': '<p>0123456789</p>'.repeat(10), 'Message-Id': '<m-2@example.com>' };
  const bodyOf = async (settings: Record<string, string>): Promise<unknown> => {
    const answer = await load(settings).adapter.checkInbound!(request({ body: delivery(HTML, { token: 'tok-2' }), secret: KEY }));
    const arrival = answer.outcome === 'accepted' ? answer.arrivals?.[0] : undefined;
    if (arrival === undefined || 'gone' in arrival) throw new Error('no email arrived');
    return arrival.landing.fields['content'];
  };

  it('ends the Body with a line that says the rest is not shown, when the text is longer than the setting', async () => {
    const body = String(await bodyOf({ body_text_characters: '50' }));
    expect(body.endsWith('\n\n[The rest of this message is not shown: it is longer than 50 characters. The setting body_text_characters sets this limit.]')).toBe(true);
    expect(body.indexOf('\n\n[The rest')).toBe(50);
  });

  it('leaves the same email whole with the setting left out', async () => {
    expect(String(await bodyOf({}))).not.toContain('[The rest');
  });

  it.each([['0'], ['-1'], ['many'], ['1.5'], [''], [String(2 ** 26 + 1)]])('fails by name on the setting %j, and does not use the default', async (value) => {
    await expect(bodyOf({ body_text_characters: value })).rejects.toThrow(/@lf\/mailgun: the setting body_text_characters must be a whole number from 1 to 67108864/);
  });
});
