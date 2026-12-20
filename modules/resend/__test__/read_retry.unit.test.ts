// Every request this module makes to Resend is a read, so it is sent again after a slow down, a server error or a lost answer, as the module kit's
// `retryingFetch` does: 4 tries of a request, waiting at most 8 s before one. The waiting of all the requests one call makes (the door reads the email,
// then lists its attachments) is held to the setting `read_retry_seconds`, 20 by default, so a vendor outage holds a notification up no longer than that
// before the door answers 500 and Resend sends it again. A 401 is the credential refused.

import type { ModuleCredential } from 'module-kit';
import { CredentialRefusedError, refusingKv } from 'module-kit';
import { lentContext } from 'module-kit/in_process';
import type { InboundCheckInput } from 'movement-engine/public/adapter';

import { resendModule } from '../index';
import { svixSignature } from '../svix';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const SECRET = `whsec_${Buffer.from('resend-secret').toString('base64')}`;
const RECEIVED = JSON.stringify({ type: 'email.received', data: { email_id: 'em_1' } });
const MESSAGE = { id: 'em_1', from: 'Ada <ada@example.com>', to: ['in+k@lf.test'], subject: 'Hello', text: 'Hi', message_id: '<m-1@example.com>' };

/** Each answer is made when it is given: a body that is let go (cancelled) must not be one another answer shares. */
type Answer = () => Response | Error;
const ok = (body: unknown): Answer => () => new Response(JSON.stringify(body));
const failing = (status: number, headers: Record<string, string> = {}): Answer => () => new Response('no', { status, headers });

/** The module over a vendor that answers each request from `answers[path]` in turn (the last for every request after). */
function over(answers: Record<'email' | 'attachments', Answer[]>, settings: Record<string, string> = {}) {
  const sent = { email: 0, attachments: 0 };
  const fetch: typeof globalThis.fetch = async (url) => {
    const which = String(url).includes('/attachments') ? 'attachments' : 'email';
    const given = answers[which];
    const answer = given[Math.min(sent[which], given.length - 1)]!();
    sent[which] += 1;
    if (answer instanceof Error) throw answer;
    return answer;
  };
  const credential: ModuleCredential = { name: 'resend', fields: async () => ({ apiKey: 're_1' }), update: async () => {} };
  const adapter = resendModule.create(
    lentContext({
      tenant: 'team-1',
      credential,
      fetch,
      log: silent,
      files: { put: async () => ({ __brand: 'FileRef' as const }), read: async function* () {} },
      kv: refusingKv('no kv'),
      constructionArgs: settings,
      validateResults: true,
    }),
  );
  return { adapter, sent };
}

function notification(): InboundCheckInput {
  const id = 'msg_1';
  const timestamp = String(Math.floor(Date.now() / 1000));
  const signature = `v1,${svixSignature({ secret: SECRET, id, timestamp, body: RECEIVED })}`;
  return {
    request: { method: 'POST', path: '/api/public/webhook-sync/resend/mail', query: '', headers: { 'svix-id': id, 'svix-timestamp': timestamp, 'svix-signature': signature }, body: Buffer.from(RECEIVED, 'utf-8').toString('base64') },
    secret: SECRET,
  };
}

/** The seconds the module's retries waited: a wait is recorded and ends at once, so the test takes no time. */
const waits: number[] = [];

beforeEach(() => {
  const real = setTimeout;
  waits.length = 0;
  jest.spyOn(Math, 'random').mockReturnValue(0.5);
  // The 2 second deadline on reading a failed answer's text stays real; a retry's wait (the only other timer here) is recorded.
  jest.spyOn(global, 'setTimeout').mockImplementation(((callback: () => void, ms?: number) => {
    if (ms === 2000) return real(callback, ms);
    waits.push(ms ?? 0);
    return real(callback, 0);
  }) as unknown as typeof setTimeout);
});
afterEach(() => {
  jest.restoreAllMocks();
});

const listing = ok({ data: [], has_more: false });
const waitedMs = (): number => waits.reduce((all, ms) => all + ms, 0);

describe('the door reading the email', () => {
  it('sends a read again after a server error and a slow down, and takes the notification on the third try', async () => {
    const { adapter, sent } = over({ email: [failing(503), failing(429), ok(MESSAGE)], attachments: [listing] });
    expect((await adapter.checkInbound!(notification())).outcome).toBe('accepted');
    expect(sent).toEqual({ email: 3, attachments: 1 });
  });

  it('sends a read again after a lost answer', async () => {
    const { adapter, sent } = over({ email: [() => new TypeError('fetch failed'), ok(MESSAGE)], attachments: [listing] });
    expect((await adapter.checkInbound!(notification())).outcome).toBe('accepted');
    expect(sent.email).toBe(2);
  });

  it('gives up after 4 tries of a server error, having waited under 20 seconds, and fails so the host answers 500', async () => {
    const { adapter, sent } = over({ email: [failing(500)], attachments: [listing] });
    await expect(adapter.checkInbound!(notification())).rejects.toThrow(/HTTP 500 after 4 attempts/);
    expect(sent.email).toBe(4);
    expect(waitedMs()).toBeLessThanOrEqual(20_000);
  });

  it('does not send again after an answer that is not trouble: a missing email (404)', async () => {
    const { adapter, sent } = over({ email: [failing(404)], attachments: [listing] });
    await expect(adapter.checkInbound!(notification())).rejects.toThrow('Resend /emails/receiving/em_1 failed (status 404).');
    expect(sent.email).toBe(1);
  });

  it('shares the waiting of its requests: two reads each told to wait 12 s are held to the 20 s, so the second fails at once', async () => {
    const { adapter, sent } = over({ email: [failing(503, { 'retry-after': '12' }), ok(MESSAGE)], attachments: [failing(503, { 'retry-after': '12' })] });
    await expect(adapter.checkInbound!(notification())).rejects.toThrow(/over the retry budget of 8s/);
    expect(sent).toEqual({ email: 2, attachments: 1 });
    expect(waitedMs()).toBe(12_000);
  });

  it('holds the waiting to the setting read_retry_seconds', async () => {
    const { adapter, sent } = over({ email: [failing(503, { 'retry-after': '6' }), ok(MESSAGE)], attachments: [listing] }, { read_retry_seconds: '5' });
    await expect(adapter.checkInbound!(notification())).rejects.toThrow(/over the retry budget of 5s/);
    expect(sent.email).toBe(1);
    expect(waitedMs()).toBe(0);
  });

  it.each([['0'], ['-1'], ['soon'], ['1.5'], ['']])('fails by name on the setting %j, and does not use the default', async (value) => {
    const { adapter } = over({ email: [ok(MESSAGE)], attachments: [listing] }, { read_retry_seconds: value });
    await expect(adapter.checkInbound!(notification())).rejects.toThrow(/read_retry_seconds/);
  });
});

describe('a 401 from Resend', () => {
  it('is a refused credential saying to update the apiKey, sent once, naming the path', async () => {
    const { adapter, sent } = over({ email: [failing(401)], attachments: [listing] });
    const failure = await adapter.checkInbound!(notification()).catch((e: unknown) => e);
    expect(failure).toBeInstanceOf(CredentialRefusedError);
    expect((failure as Error).message).toBe("Resend /emails/receiving/em_1 was refused (401): Resend refused the API key; update the credential's apiKey.");
    expect(sent.email).toBe(1);
  });
});
