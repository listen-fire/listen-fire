// How the client reaches Google beyond the requests pinned elsewhere: what each
// answer from Google becomes, each source of a wait honoured the kit's way, and
// the size a message may have to be sent.

import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit';

import { GMAIL_MAX_MESSAGE_BYTES, GmailApiClient, GmailApiError } from '../api_client';

interface Sent {
  method: string;
  url: URL;
  body: string | null;
}

/** A fetch that answers each request from `answers` in turn (the last one repeats), keeping what was sent. */
function scripted(answers: Array<Answer | Error>): { sent: Sent[]; fetch: typeof fetch } {
  const sent: Sent[] = [];
  let at = 0;
  return {
    sent,
    fetch: async (input, init) => {
      const request = new Request(input as RequestInfo, init);
      sent.push({ method: request.method, url: new URL(request.url), body: request.body === null ? null : await request.text() });
      const next = answers[Math.min(at++, answers.length - 1)];
      if (next instanceof Error) throw next;
      return next();
    },
  };
}

/** An answer is made afresh for each request, so a retry that lets one go does not wait on another. */
type Answer = () => Response;

const json = (status: number, payload: unknown, headers: Record<string, string> = {}): Answer => () =>
  new Response(JSON.stringify(payload), { status, headers: { 'content-type': 'application/json', ...headers } });
const profile = () => json(200, { emailAddress: 'me@example.com', historyId: '7' });
const refused = (status: number, message = `scripted ${status}`) => json(status, { error: { code: status, message } });
const sentOk = () => json(200, { id: 'sent-1', threadId: 't-1', labelIds: ['SENT'] });

/** Waits recorded instead of slept; the jitter pinned at its ceiling. */
function noWaiting(): { waits: number[]; retry: { sleep: (ms: number) => Promise<void>; random: () => number } } {
  const waits: number[] = [];
  return { waits, retry: { sleep: async (ms) => void waits.push(ms), random: () => 1 } };
}

const lostConnection = () => Object.assign(new TypeError('fetch failed'), { cause: { code: 'ECONNRESET' } });
const refusedConnection = () => Object.assign(new TypeError('fetch failed'), { cause: { code: 'ECONNREFUSED' } });

const SEND = 'https://www.googleapis.com/auth/gmail.send';
const COMPOSE = 'https://www.googleapis.com/auth/gmail.compose';

function clientOver(answers: Array<Answer | Error>) {
  const { sent, fetch } = scripted(answers);
  const { waits, retry } = noWaiting();
  const client = new GmailApiClient({ mailbox: 'me@example.com', method: 'oauth', grantedScopes: [SEND, COMPOSE] }, { accessToken: async (scope) => `tok-${scope}`, fetch, baseUrl: 'https://gmail.test', retry });
  return { client, sent, waits };
}

describe('what Google answers becomes', () => {
  it('a failure that names what was asked, the status and what Google said', async () => {
    const { client } = clientOver([refused(404, 'Requested entity was not found.')]);
    await expect(client.getMessage('x')).rejects.toMatchObject({
      failure: 'no_such_mailbox',
      status: 404,
      message: 'Gmail users.messages.get failed (no_such_mailbox 404): Requested entity was not found.',
    });
  });

  it('history_expired, for a history marker Google dropped', async () => {
    const { client } = clientOver([refused(404)]);
    await expect(client.listHistory({ startHistoryId: '1' })).rejects.toMatchObject({ failure: 'history_expired', status: 404 });
  });

  it('a refused token: delegation for a read, the scope named for a send and a draft', async () => {
    const read = clientOver([refused(403)]);
    await expect(read.client.getProfile()).rejects.toMatchObject({ failure: 'delegation', status: 403 });
    const send = clientOver([refused(403)]);
    await expect(send.client.sendMessage({ raw: 'AAAA' })).rejects.toMatchObject({ failure: 'missing_send_scope', status: 403 });
    const draft = clientOver([refused(403)]);
    await expect(draft.client.createDraft({ raw: 'AAAA' })).rejects.toMatchObject({ failure: 'missing_compose_scope', status: 403 });
  });

  it('delegation, when the host could not mint a token and says the grant is refused', async () => {
    const { fetch } = scripted([profile()]);
    const client = new GmailApiClient({ mailbox: 'm@example.com', method: 'delegated' }, { accessToken: async () => Promise.reject(new Error('unauthorized_client: Client is unauthorized to retrieve access tokens using this method.')), fetch, baseUrl: 'https://gmail.test' });
    await expect(client.getProfile()).rejects.toMatchObject({ failure: 'delegation', message: expect.stringContaining('Client is unauthorized') });
  });

  it('what Google said in plain text, when it was not JSON', async () => {
    const { client } = clientOver([() => new Response('oops', { status: 400, headers: { 'content-type': 'text/plain' } })]);
    await expect(client.getProfile()).rejects.toMatchObject({ failure: 'no_such_mailbox', message: expect.stringMatching(/\(no_such_mailbox 400\): oops$/) });
  });

  it('the status alone, when the answer had no body', async () => {
    const { client } = clientOver([() => new Response(null, { status: 400 })]);
    await expect(client.getProfile()).rejects.toMatchObject({ failure: 'no_such_mailbox', message: expect.stringMatching(/\(no_such_mailbox 400\): HTTP 400$/) });
  });

  it('a token that cannot be had stays the failure its caller named', async () => {
    const { fetch } = scripted([profile()]);
    const refusal = new GmailApiError('missing_send_scope', undefined, 'users.messages.send', 'no send token');
    const client = new GmailApiClient({ mailbox: 'm@example.com', method: 'delegated' }, { accessToken: async () => Promise.reject(refusal), fetch, baseUrl: 'https://gmail.test' });
    await expect(client.sendMessage({ raw: 'AAAA' })).rejects.toMatchObject({ failure: 'missing_send_scope', message: refusal.message, writeOutcome: 'not_applied' });
  });

  it('an answer that is not what Gmail sends fails at the boundary', async () => {
    const { client } = clientOver([json(200, { emailAddress: 'me@example.com' })]);
    await expect(client.getProfile()).rejects.toThrow(/historyId/);
  });
});

describe('a read is sent again the kit way', () => {
  it('after a 503, then answers', async () => {
    const { client, sent, waits } = clientOver([refused(503), profile()]);
    await expect(client.getProfile()).resolves.toMatchObject({ historyId: '7' });
    expect(sent).toHaveLength(2);
    expect(waits).toEqual([500]);
  });

  it('four tries in all, with waits that add up to at most 20 seconds, then fails saying so', async () => {
    const { client, sent, waits } = clientOver([refused(503)]);
    const failed = client.getProfile();
    await expect(failed).rejects.toBeInstanceOf(GmailApiError);
    await expect(failed).rejects.toMatchObject({ failure: 'other', status: 503, message: expect.stringMatching(/HTTP 503 after 4 attempts \(waited 3\.5s\)/) });
    expect(sent).toHaveLength(4);
    expect(waits).toEqual([500, 1000, 2000]);
  });

  it('waits what Retry-After states on a 429', async () => {
    const { client, waits } = clientOver([json(429, { error: { message: 'slow down' } }, { 'retry-after': '3' }), profile()]);
    await client.getProfile();
    expect(waits).toEqual([3000]);
  });

  it('fails at once when Retry-After is more than the 20 seconds it allows', async () => {
    const { client, sent, waits } = clientOver([json(429, { error: { message: 'slow down' } }, { 'retry-after': '3000' })]);
    await expect(client.getProfile()).rejects.toMatchObject({ failure: 'other', status: 429, message: expect.stringMatching(/over the retry budget of 20s/) });
    expect(sent).toHaveLength(1);
    expect(waits).toEqual([]);
  });

  it('not after a 501, nor a 408', async () => {
    for (const status of [501, 408]) {
      const { client, sent } = clientOver([refused(status), profile()]);
      await expect(client.getProfile()).rejects.toMatchObject({ status });
      expect(sent).toHaveLength(1);
    }
  });

  it('after a lost connection, four tries in all', async () => {
    const { client, sent } = clientOver([lostConnection()]);
    await expect(client.getProfile()).rejects.toMatchObject({ failure: 'other', message: expect.stringMatching(/network error \(fetch failed, ECONNRESET\) after 4 attempts/) });
    expect(sent).toHaveLength(4);
  });
});

describe('a send and a draft are sent again only where it cannot send twice', () => {
  it('after a 429, which means Google refused it', async () => {
    const { client, sent } = clientOver([refused(429), sentOk()]);
    await expect(client.sendMessage({ raw: 'AAAA' })).resolves.toMatchObject({ id: 'sent-1' });
    expect(sent).toHaveLength(2);
  });

  it('after a connection that was never made', async () => {
    const { client, sent } = clientOver([refusedConnection(), json(200, { id: 'd-1', message: { id: 'm-1' } })]);
    await expect(client.createDraft({ raw: 'AAAA' })).resolves.toMatchObject({ id: 'd-1' });
    expect(sent).toHaveLength(2);
  });

  it('not after a 503: the send may have been applied, and it says so', async () => {
    const { client, sent } = clientOver([refused(503), sentOk()]);
    const failed = client.sendMessage({ raw: 'AAAA' });
    await expect(failed).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(failed).rejects.toMatchObject({ status: 503, message: expect.stringMatching(/POST \/gmail\/v1\/users\/me\/messages\/send: HTTP 503.*may have been applied/) });
    expect(sent).toHaveLength(1);
  });

  it('not after a connection lost once it was sent', async () => {
    const { client, sent } = clientOver([lostConnection(), sentOk()]);
    await expect(client.createDraft({ raw: 'AAAA' })).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    expect(sent).toHaveLength(1);
  });

  it('a 429 that never ends says the write was not applied', async () => {
    const { client, sent } = clientOver([refused(429)]);
    await expect(client.sendMessage({ raw: 'AAAA' })).rejects.toBeInstanceOf(WriteNotAppliedError);
    expect(sent).toHaveLength(4);
  });

  it('a 403 is Google refusing the token: the scope is named, nothing is sent again', async () => {
    const { client, sent } = clientOver([refused(403), sentOk()]);
    await expect(client.sendMessage({ raw: 'AAAA' })).rejects.toMatchObject({ failure: 'missing_send_scope' });
    expect(sent).toHaveLength(1);
  });
});

// A 403 is Google refusing the token, except when its reason says the call went
// over a rate or a quota: that is not a scope the grant lacks.
describe('a 403 that is a rate limit', () => {
  const overRate = (reason: string, where: 'errors' | 'details' = 'errors') =>
    json(403, { error: { code: 403, message: 'Rate Limit Exceeded', [where]: [{ reason, domain: 'usageLimits' }] } });

  it.each(['rateLimitExceeded', 'userRateLimitExceeded'])('is sent again for a read, after a wait (%s)', async (reason) => {
    const { client, sent, waits } = clientOver([overRate(reason), profile()]);
    await expect(client.getProfile()).resolves.toMatchObject({ historyId: '7' });
    expect(sent).toHaveLength(2);
    expect(waits).toHaveLength(1);
  });

  it('is read from the details of an answer too', async () => {
    const { client, sent } = clientOver([overRate('RATE_LIMIT_EXCEEDED', 'details'), profile()]);
    await client.getProfile();
    expect(sent).toHaveLength(2);
  });

  it('ends a read after four tries when it never lifts, and not as a missing scope', async () => {
    const { client, sent } = clientOver([overRate('rateLimitExceeded')]);
    const failed = await client.getProfile().then(
      () => undefined,
      (error: unknown) => error,
    );
    expect(sent).toHaveLength(4);
    expect(failed).toMatchObject({ failure: 'other', status: 429 });
    expect(String(failed)).not.toMatch(/delegation|scope/);
  });

  it('is not sent again for a read when it is the day\'s quota, and says so', async () => {
    const { client, sent } = clientOver([overRate('dailyLimitExceeded'), profile()]);
    await expect(client.getProfile()).rejects.toMatchObject({
      failure: 'rate_limited',
      status: 403,
      message: expect.stringMatching(/rate limit was reached \(dailyLimitExceeded\)/),
    });
    expect(sent).toHaveLength(1);
  });

  it('is a write that was not applied, with the rate limit as the reason and not a scope', async () => {
    const { client, sent } = clientOver([overRate('userRateLimitExceeded'), sentOk()]);
    const failed = await client.sendMessage({ raw: 'AAAA' }).then(
      () => undefined,
      (error: unknown) => error,
    );
    expect(failed).toBeInstanceOf(GmailApiError);
    expect(failed).toMatchObject({ failure: 'rate_limited', status: 403, writeOutcome: 'not_applied' });
    expect(String(failed)).toMatch(/rate limit was reached \(userRateLimitExceeded\)/);
    expect(String(failed)).not.toMatch(/missing_send_scope|does not hold/);
    expect(sent).toHaveLength(1);
  });

  it('is the same for a draft', async () => {
    const { client } = clientOver([overRate('rateLimitExceeded')]);
    await expect(client.createDraft({ raw: 'AAAA' })).rejects.toMatchObject({ failure: 'rate_limited', writeOutcome: 'not_applied' });
  });

  it('is told apart from a 403 with another reason, which keeps the scope text', async () => {
    const { client } = clientOver([json(403, { error: { message: 'Insufficient Permission', errors: [{ reason: 'insufficientPermissions' }] } })]);
    await expect(client.sendMessage({ raw: 'AAAA' })).rejects.toMatchObject({ failure: 'missing_send_scope' });
    const read = clientOver([json(403, { error: { message: 'Insufficient Permission', errors: [{ reason: 'insufficientPermissions' }] } })]);
    await expect(read.client.getProfile()).rejects.toMatchObject({ failure: 'delegation' });
    expect(read.sent).toHaveLength(1);
  });
});

describe('the size of a message', () => {
  /** A base64url text that decodes to exactly this many bytes. */
  const rawOf = (bytes: number) => 'A'.repeat(Math.ceil((bytes * 4) / 3));

  it('a message of exactly the limit is sent, the whole of it as the raw field', async () => {
    const { client, sent } = clientOver([sentOk(), json(200, { id: 'd-1', message: { id: 'm-1' } })]);
    const raw = rawOf(GMAIL_MAX_MESSAGE_BYTES);
    await client.sendMessage({ raw });
    await client.createDraft({ raw });
    expect(sent).toHaveLength(2);
    expect(JSON.parse(sent[0].body ?? '').raw).toHaveLength(raw.length);
    expect(JSON.parse(sent[1].body ?? '').message.raw).toHaveLength(raw.length);
  });

  it('a message one byte over is refused by name, and nothing is sent', async () => {
    const { client, sent } = clientOver([sentOk()]);
    const raw = rawOf(GMAIL_MAX_MESSAGE_BYTES + 1);
    const failed = client.sendMessage({ raw });
    await expect(failed).rejects.toBeInstanceOf(WriteNotAppliedError);
    await expect(failed).rejects.toMatchObject({ message: expect.stringContaining(`${GMAIL_MAX_MESSAGE_BYTES + 1} bytes`) });
    await expect(client.createDraft({ raw })).rejects.toBeInstanceOf(WriteNotAppliedError);
    expect(sent).toHaveLength(0);
  });

  it('the limit is 25,000,000 bytes of the message as sent, so it is never past Google\'s 25 MB', () => {
    expect(GMAIL_MAX_MESSAGE_BYTES).toBe(25_000_000);
  });

  it('says the figure in the refusal', async () => {
    const { client } = clientOver([sentOk()]);
    await expect(client.sendMessage({ raw: rawOf(GMAIL_MAX_MESSAGE_BYTES + 1) })).rejects.toMatchObject({
      message: 'Gmail users.messages.send: the message is 25000001 bytes and the module sends at most 25000000 bytes (Google\'s 25 MB, counted on the message as sent, files base64 encoded) in one message, so nothing was sent',
    });
  });
});

// An attachment is read with the same retry rules as any other read: the kit's
// (four tries, a wait before each repeat), with a 403 that is a rate limit
// counted as a 429. Nothing is stored by a read that failed.
describe('an attachment read', () => {
  const attachment = () => json(200, { size: 3, data: 'AQID' });
  const ask = (client: GmailApiClient) => client.getAttachment({ messageId: 'm-1', attachmentId: 'a-1', maxBytes: 100 });
  const overRate = (reason: string) => json(403, { error: { code: 403, message: 'Rate Limit Exceeded', errors: [{ reason, domain: 'usageLimits' }] } });
  const refusedGrant = () => json(403, { error: { code: 403, message: 'Insufficient Permission', errors: [{ reason: 'insufficientPermissions' }] } });

  it('is sent again after a 429, after a wait', async () => {
    const { client, sent, waits } = clientOver([refused(429, 'Too Many Requests'), attachment()]);
    await expect(ask(client)).resolves.toEqual(Uint8Array.from([1, 2, 3]));
    expect(sent).toHaveLength(2);
    expect(waits).toHaveLength(1);
  });

  it('ends after four tries when a 429 never lifts, naming the operation and the status', async () => {
    const { client, sent } = clientOver([refused(429, 'Too Many Requests')]);
    await expect(ask(client)).rejects.toMatchObject({ failure: 'other', status: 429, message: expect.stringMatching(/^Gmail users\.messages\.attachments\.get failed \(other 429\)/) });
    expect(sent).toHaveLength(4);
  });

  it.each([500, 502, 503, 504])('is sent again after a %i, after a wait', async (status) => {
    const { client, sent, waits } = clientOver([refused(status), attachment()]);
    await expect(ask(client)).resolves.toEqual(Uint8Array.from([1, 2, 3]));
    expect(sent).toHaveLength(2);
    expect(waits).toHaveLength(1);
  });

  it('ends after four tries when a 503 never lifts, naming the operation and the status', async () => {
    const { client, sent } = clientOver([refused(503, 'Service Unavailable')]);
    await expect(ask(client)).rejects.toMatchObject({ failure: 'other', status: 503, message: expect.stringMatching(/^Gmail users\.messages\.attachments\.get failed \(other 503\).*HTTP 503 after 4 attempts/) });
    expect(sent).toHaveLength(4);
  });

  it('is not sent again after a 501', async () => {
    const { client, sent } = clientOver([refused(501, 'Not Implemented')]);
    await expect(ask(client)).rejects.toMatchObject({ status: 501 });
    expect(sent).toHaveLength(1);
  });

  it.each(['rateLimitExceeded', 'userRateLimitExceeded'])('is sent again after a 403 that is a rate limit (%s)', async (reason) => {
    const { client, sent } = clientOver([overRate(reason), attachment()]);
    await expect(ask(client)).resolves.toEqual(Uint8Array.from([1, 2, 3]));
    expect(sent).toHaveLength(2);
  });

  it('is not sent again after a 403 that is the day\'s quota, and says so', async () => {
    const { client, sent } = clientOver([overRate('dailyLimitExceeded'), attachment()]);
    await expect(ask(client)).rejects.toMatchObject({ failure: 'rate_limited', status: 403, message: expect.stringMatching(/^Gmail users\.messages\.attachments\.get failed \(rate_limited 403\).*dailyLimitExceeded/) });
    expect(sent).toHaveLength(1);
  });

  it('is not sent again after a 403 that is a grant Gmail refuses, which is reported as the delegation', async () => {
    const { client, sent } = clientOver([refusedGrant(), attachment()]);
    await expect(ask(client)).rejects.toMatchObject({ failure: 'delegation', status: 403, message: expect.stringMatching(/^Gmail users\.messages\.attachments\.get failed \(delegation 403\)/) });
    expect(sent).toHaveLength(1);
  });
});
