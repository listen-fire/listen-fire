// Resend's check of a request at the module's door: a Svix signed
// notification, its secret the connection's, then the message fetched from
// Resend's API with the credential's key.

import type { CredentialFields, ModuleCredential } from 'module-kit';
import type { FileRef, InboundCheckInput } from 'movement-engine/public/adapter';
import { arrivalTriggerOf } from 'movement-engine/public/inbound';

import { refusingKv } from 'module-kit';
import { lentContext } from 'module-kit/in_process';

import { resendModule } from '../index';
import { svixSignature } from '../svix';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

const MESSAGE = { id: 'em_1', from: 'Ada <ada@example.com>', to: ['in+k@lf.test'], subject: 'Hello', text: 'Hi', message_id: '<m-1@example.com>' };

function load(fields: CredentialFields = {}, message: Record<string, unknown> = MESSAGE, listing: unknown[] = []) {
  const calls: string[] = [];
  const fetch: typeof globalThis.fetch = async (url) => {
    calls.push(String(url));
    if (String(url).includes('/attachments')) return new Response(JSON.stringify({ data: listing, has_more: false }));
    return new Response(JSON.stringify(message));
  };
  const credential: ModuleCredential = { name: 'resend', fields: async () => fields, update: async () => {} };
  const adapter = resendModule.create(lentContext({
    tenant: 'team-1',
    credential,
    fetch,
    log: silent,
    files: { put: async () => ({ __brand: 'FileRef' as const }), read: async function* () {} },
    kv: refusingKv('no kv'),
    validateResults: true,
  }));
  return { adapter, calls };
}

function request(input: { body: string; headers?: Record<string, string>; secret?: string; method?: string }): InboundCheckInput {
  return {
    request: {
      method: input.method ?? 'POST',
      path: '/api/public/webhook-sync/resend/mail',
      query: '',
      headers: input.headers ?? {},
      body: Buffer.from(input.body, 'utf-8').toString('base64'),
    },
    ...(input.secret !== undefined ? { secret: input.secret } : {}),
  };
}

const SECRET = `whsec_${Buffer.from('resend-secret').toString('base64')}`;

function delivery(body: string, secret = SECRET): Record<string, string> {
  const id = 'msg_1';
  const timestamp = String(Math.floor(Date.now() / 1000));
  return { 'svix-id': id, 'svix-timestamp': timestamp, 'svix-signature': `v1,${svixSignature({ secret, id, timestamp, body })}` };
}

const RECEIVED = JSON.stringify({ type: 'email.received', data: { email_id: 'em_1', from: 'Ada <ada@example.com>', to: ['in+k@lf.test'] } });

describe('@lf/resend checks its own inbound', () => {
  it('accepts a notification signed with the secret, fetching the message, as one email arriving on Emails under its plus-suffix', async () => {
    const { adapter, calls } = load({ apiKey: 're_1' });
    const answer = await adapter.checkInbound!(request({ body: RECEIVED, headers: delivery(RECEIVED), secret: SECRET }));
    expect(answer.outcome).toBe('accepted');
    if (answer.outcome !== 'accepted') return;
    expect(answer.events).toEqual([]);
    expect(answer.arrivals).toHaveLength(1);
    expect(answer.arrivals?.[0]).toMatchObject({ edge: 'Emails', identity: 'em_1', landing: { recordType: 'Email', fields: { subject: 'Hello', bodyText: 'Hi', content: 'Hi', Key: 'k' } } });
    expect(answer.arrivals?.[0]).not.toHaveProperty('key');
    expect(calls[0]).toBe('https://api.resend.com/emails/receiving/em_1');
  });

  it("the door names an email's sender on its arrival, and claims nothing", async () => {
    const { adapter } = load({ apiKey: 're_1' });
    const answer = await adapter.checkInbound!(request({ body: RECEIVED, headers: delivery(RECEIVED), secret: SECRET }));
    const arrival = answer.outcome === 'accepted' ? answer.arrivals?.[0] : undefined;
    if (arrival === undefined || 'gone' in arrival) throw new Error('no email arrived');
    const sent = arrivalTriggerOf({ pipelineInputId: 'inbox:triage', adapterType: 'resend', arrival, now: new Date() });
    expect(sent.arrival).not.toHaveProperty('actor');
    expect(arrival.landing.fields['sender']).toBe('Ada <ada@example.com>');
    // Hosts no longer ask a module who acted (adapter protocol 2.10).
    expect('extractActor' in adapter).toBe(false);
    expect('getActorCandidates' in adapter).toBe(false);
  });

  it('a message says which inboxes forwarded it, from the headers Resend fetches: none when no header names one', async () => {
    const landed = async (message: Record<string, unknown>) => {
      const { adapter } = load({ apiKey: 're_1' }, message);
      const answer = await adapter.checkInbound!(request({ body: RECEIVED, headers: delivery(RECEIVED), secret: SECRET }));
      const arrival = answer.outcome === 'accepted' ? answer.arrivals?.[0] : undefined;
      if (arrival === undefined || 'gone' in arrival) throw new Error('no email arrived');
      return arrival.landing.fields;
    };
    expect((await landed(MESSAGE))['forwardedThrough']).toEqual([]);
    const forwarded = await landed({ ...MESSAGE, headers: { 'X-Forwarded-For': 'Dealflow@Portfolio.example', 'Delivered-To': 'in+k@lf.test' } });
    expect(forwarded['forwardedThrough']).toEqual(['dealflow@portfolio.example']);
    expect(forwarded['sender']).toBe('Ada <ada@example.com>');
  });

  it('describes Forwarded Through as a list of text', async () => {
    const { adapter } = load();
    const email = await adapter.describe('Email');
    expect(email?.fields.find((field) => field.displayName === 'Forwarded Through')).toMatchObject({ fieldId: 'forwardedThrough', kind: 'string', cardinality: 'many', writable: false });
  });

  it('refuses a notification with a bad or missing signature (406, never retried), and any when no secret is set (401)', async () => {
    const { adapter, calls } = load({ apiKey: 're_1' });
    const forged = delivery(RECEIVED, `whsec_${Buffer.from('other').toString('base64')}`);
    expect(await adapter.checkInbound!(request({ body: RECEIVED, headers: forged, secret: SECRET }))).toEqual({ outcome: 'refused', status: 406 });
    expect(await adapter.checkInbound!(request({ body: RECEIVED, headers: { 'svix-id': 'msg_1' }, secret: SECRET }))).toEqual({ outcome: 'refused', status: 406 });
    expect(await adapter.checkInbound!(request({ body: RECEIVED, headers: delivery(RECEIVED) }))).toEqual({ outcome: 'refused', status: 401 });
    // A secret that decodes to no bytes is no secret: a signature made with the empty key is refused as a missing secret is.
    expect(await adapter.checkInbound!(request({ body: RECEIVED, headers: delivery(RECEIVED, 'whsec_'), secret: 'whsec_' }))).toEqual({ outcome: 'refused', status: 401 });
    expect(calls).toEqual([]);
  });

  it('refuses a Mailgun form post: the door checks only its own scheme', async () => {
    const { adapter, calls } = load({ apiKey: 're_1' });
    const form = new URLSearchParams({ sender: 'ada@example.com', recipient: 'in+k@lf.test', subject: 'Hello', timestamp: '1760000000', token: 't', signature: 's' }).toString();
    expect(await adapter.checkInbound!(request({ body: form, secret: SECRET }))).toEqual({ outcome: 'refused', status: 406 });
    expect(calls).toEqual([]);
  });

  it('accepts a notification stale or unsigned when the host replays its own capture of it, and only then', async () => {
    const { adapter, calls } = load({ apiKey: 're_1' });
    const stale = { 'svix-id': 'msg_1', 'svix-timestamp': String(Math.floor(Date.now() / 1000) - 86_400), 'svix-signature': 'v1,not-the-signature' };
    const replayed = await adapter.checkInbound!({ ...request({ body: RECEIVED, headers: stale }), replayed: true });
    expect(replayed).toMatchObject({ outcome: 'accepted', arrivals: [{ edge: 'Emails', identity: 'em_1' }] });
    // The message is still fetched afresh: replay skips the check, not the lookup.
    expect(calls[0]).toBe('https://api.resend.com/emails/receiving/em_1');
    expect(await adapter.checkInbound!(request({ body: RECEIVED, headers: stale, secret: SECRET }))).toEqual({ outcome: 'refused', status: 406 });
    expect(await adapter.checkInbound!({ ...request({ body: RECEIVED, headers: { ...stale, replayed: 'true' }, secret: SECRET }), replayed: false })).toEqual({ outcome: 'refused', status: 406 });
  });

  describe('the age of a signature, signature_max_age_seconds', () => {
    function loadWith(settings: Record<string, string>) {
      const credential: ModuleCredential = { name: 'resend', fields: async () => ({ apiKey: 're_1' }), update: async () => {} };
      return resendModule.create(lentContext({
        tenant: 'team-1',
        credential,
        fetch: async () => new Response(JSON.stringify(MESSAGE)),
        log: silent,
        files: { put: async () => ({ __brand: 'FileRef' as const }), read: async function* () {} },
        kv: refusingKv('no kv'),
        validateResults: true,
        constructionArgs: settings,
      }));
    }
    const tenMinutesAgo = () => {
      const id = 'msg_1';
      const timestamp = String(Math.floor(Date.now() / 1000) - 600);
      return { 'svix-id': id, 'svix-timestamp': timestamp, 'svix-signature': `v1,${svixSignature({ secret: SECRET, id, timestamp, body: RECEIVED })}` };
    };

    it('refuses a delivery signed ten minutes ago by default, and takes it when the setting allows an hour', async () => {
      expect(await loadWith({}).checkInbound!(request({ body: RECEIVED, headers: tenMinutesAgo(), secret: SECRET }))).toEqual({ outcome: 'refused', status: 406 });
      expect(await loadWith({ signature_max_age_seconds: '3600' }).checkInbound!(request({ body: RECEIVED, headers: tenMinutesAgo(), secret: SECRET }))).toMatchObject({ outcome: 'accepted' });
    });

    it('fails the check naming the setting when it is not a whole number of at least 1', async () => {
      await expect(loadWith({ signature_max_age_seconds: '0' }).checkInbound!(request({ body: RECEIVED, headers: tenMinutesAgo(), secret: SECRET }))).rejects.toThrow(
        '@lf/resend: the setting signature_max_age_seconds must be a whole number of seconds, at least 1; it is "0".',
      );
    });
  });

  it('acknowledges an event that is not mail arriving, running nothing', async () => {
    const { adapter, calls } = load({ apiKey: 're_1' });
    const body = JSON.stringify({ type: 'email.delivered', data: {} });
    expect(await adapter.checkInbound!(request({ body, headers: delivery(body), secret: SECRET }))).toEqual({ outcome: 'accepted', events: [] });
    expect(calls).toEqual([]);
  });

  it.each([['no email id', {}], ['an empty email id', { email_id: '' }]])('refuses mail arriving with %s (406)', async (_name, data) => {
    const { adapter, calls } = load({ apiKey: 're_1' });
    const body = JSON.stringify({ type: 'email.received', data });
    expect(await adapter.checkInbound!(request({ body, headers: delivery(body), secret: SECRET }))).toEqual({ outcome: 'refused', status: 406 });
    expect(calls).toEqual([]);
  });

  it('fails a verified notification it cannot fetch for want of a key, so the host answers 500 and Resend retries', async () => {
    const { adapter, calls } = load({});
    await expect(adapter.checkInbound!(request({ body: RECEIVED, headers: delivery(RECEIVED), secret: SECRET }))).rejects.toThrow(/no Resend API key/);
    expect(calls).toEqual([]);
  });

  it('takes no GET', async () => {
    const { adapter } = load();
    expect(await adapter.checkInbound!(request({ body: '', method: 'GET', secret: SECRET }))).toEqual({ outcome: 'refused', status: 405 });
  });
});

describe('@lf/resend names an email by Resend\'s id of it, not by the header its sender writes', () => {
  const received = (emailId: string) => JSON.stringify({ type: 'email.received', data: { email_id: emailId, from: 'Ada <ada@example.com>', to: ['in+k@lf.test'] } });
  const arrived = async (emailId: string) => {
    const { adapter } = load({ apiKey: 're_1' });
    const body = received(emailId);
    const answer = await adapter.checkInbound!(request({ body, headers: delivery(body), secret: SECRET }));
    const arrival = answer.outcome === 'accepted' ? answer.arrivals?.[0] : undefined;
    if (arrival === undefined || 'gone' in arrival) throw new Error('no email arrived');
    expect(arrival.landing.recordId).toBe(arrival.identity);
    return arrival.identity;
  };

  it('two different emails whose Message-ID is the same are two arrivals', async () => {
    expect(await arrived('em_1')).not.toBe(await arrived('em_2'));
  });

  it('one email delivered twice is one arrival', async () => {
    expect(await arrived('em_1')).toBe(await arrived('em_1'));
  });
});

describe('@lf/resend keeps an attachment that has no file name', () => {
  it('names it attachment-<n>, n from 1 in the email\'s order, and keeps the named ones as they are', async () => {
    const listing = [
      { id: 'a1', content_type: 'image/png', size: 5 },
      { id: 'a2', filename: 'deck.pdf', content_type: 'application/pdf', size: 7 },
      { id: 'a3', filename: '', content_type: 'image/gif' },
    ];
    const { adapter } = load({ apiKey: 're_1' }, MESSAGE, listing);
    const answer = await adapter.checkInbound!(request({ body: RECEIVED, headers: delivery(RECEIVED), secret: SECRET }));
    const arrival = answer.outcome === 'accepted' ? answer.arrivals?.[0] : undefined;
    if (arrival === undefined || 'gone' in arrival) throw new Error('no email arrived');
    expect(arrival.landing.fields['attachments']).toEqual([
      { key: 'resend:em_1/a1', filename: 'attachment-1', contentType: 'image/png', size: 5 },
      { key: 'resend:em_1/a2', filename: 'deck.pdf', contentType: 'application/pdf', size: 7 },
      { key: 'resend:em_1/a3', filename: 'attachment-3', contentType: 'image/gif' },
    ]);
  });
});

describe('@lf/resend keeps an attachment entry it cannot read, in its place', () => {
  it('keeps one with no id, and one that is not an object, numbered by place, and a read of either fails by name with no request', async () => {
    const listing = [{ id: 'a1', filename: 'one.txt', content_type: 'text/plain', size: 3 }, { filename: 'noid.txt', size: 4 }, 'oops', { id: 'a4', content_type: 'image/gif' }];
    const { adapter, calls } = load({ apiKey: 're_1' }, MESSAGE, listing);
    const answer = await adapter.checkInbound!(request({ body: RECEIVED, headers: delivery(RECEIVED), secret: SECRET }));
    const arrival = answer.outcome === 'accepted' ? answer.arrivals?.[0] : undefined;
    if (arrival === undefined || 'gone' in arrival) throw new Error('no email arrived');
    const list = arrival.landing.fields['attachments'];
    if (!Array.isArray(list)) throw new Error('no attachments list');
    expect(list).toEqual([
      { key: 'resend:em_1/a1', filename: 'one.txt', contentType: 'text/plain', size: 3 },
      { key: 'resend-unreadable:email=em_1&place=2&kind=no-id', filename: 'noid.txt', contentType: 'application/octet-stream', size: 4 },
      { key: 'resend-unreadable:email=em_1&place=3&kind=not-an-object', filename: 'attachment-3', contentType: 'application/octet-stream' },
      { key: 'resend:em_1/a4', filename: 'attachment-4', contentType: 'image/gif' },
    ]);
    const before = calls.length;
    const read = (at: number) => adapter.resolveFileRef?.({ ref: { __brand: 'FileRef', name: 'f', source: { kind: 'owned', adapterType: 'resend', handle: list[at].key } } as FileRef });
    await expect(read(1)).rejects.toThrow('resend: attachment 2 of email em_1 was listed by Resend with no id, so there is no file to fetch and nothing was requested.');
    await expect(read(2)).rejects.toThrow('resend: attachment 3 of email em_1 was listed by Resend as something that is not an attachment entry, so there is no file to fetch and nothing was requested.');
    expect(calls).toHaveLength(before);
  });
});

describe('@lf/resend cuts the text of an HTML email at body_text_characters', () => {
  const HTML_MESSAGE = { ...MESSAGE, text: undefined, html: '<p>0123456789</p>'.repeat(10) };
  const bodyOf = async (settings: Record<string, string>): Promise<unknown> => {
    const credential: ModuleCredential = { name: 'resend', fields: async () => ({ apiKey: 're_1' }), update: async () => {} };
    const adapter = resendModule.create(lentContext({
      tenant: 'team-1',
      credential,
      fetch: async (url) => new Response(JSON.stringify(String(url).includes('/attachments') ? { data: [], has_more: false } : HTML_MESSAGE)),
      log: silent,
      files: { put: async () => ({ __brand: 'FileRef' as const }), read: async function* () {} },
      kv: refusingKv('no kv'),
      validateResults: true,
      constructionArgs: settings,
    }));
    const answer = await adapter.checkInbound!(request({ body: RECEIVED, headers: delivery(RECEIVED), secret: SECRET }));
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
    await expect(bodyOf({ body_text_characters: value })).rejects.toThrow(/@lf\/resend: the setting body_text_characters must be a whole number from 1 to 67108864/);
  });
});
