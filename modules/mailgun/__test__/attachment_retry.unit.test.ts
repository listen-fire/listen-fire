// A stored attachment's download is a read, so it is sent again after a slow down, a server error or a lost answer, as the module kit's
// `retryingFetch` does by default: 4 tries in all, waiting at most 8 s before one, and at most 20 s in all (a Retry-After past what is left of
// that fails at once). Any other answer returns to the module as it is. A 401 is the credential refused, not a failed download.

import type { FileRef } from 'engine-contracts';
import type { ModuleCredential } from 'module-kit';
import { CredentialRefusedError, refusingKv } from 'module-kit';
import { lentContext } from 'module-kit/in_process';

import { mailgunModule } from '../index';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const STORED = 'https://storage-eu.api.mailgun.net/v3/domains/example.com/messages/m/attachments/0';

/** Each answer is made when it is given: a body that is let go (cancelled) must not be one another answer shares. */
type Answer = () => Response | Error;

/** The module over a vendor that answers `answers` in turn, the last one for every request after. */
function over(answers: Answer[]) {
  let sent = 0;
  const fetch: typeof globalThis.fetch = async () => {
    const answer = answers[Math.min(sent, answers.length - 1)]!();
    sent += 1;
    if (answer instanceof Error) throw answer;
    return answer;
  };
  const credential: ModuleCredential = { name: 'mailgun', fields: async () => ({ apiKey: 'key-secret', sendingDomain: 'example.com' }), update: async () => {} };
  const adapter = mailgunModule.create(
    lentContext({ tenant: 'team-1', credential, fetch, log: silent, files: { put: async () => ({ __brand: 'FileRef' as const }), read: async function* () {} }, kv: refusingKv('no kv'), validateResults: false }),
  );
  return { adapter, sent: () => sent };
}

const attachment = { __brand: 'FileRef', name: 'f.txt', source: { kind: 'owned', adapterType: 'mailgun', handle: STORED } } as FileRef;

/** The seconds the module's retries waited, in the order they waited them: a wait is recorded and ends at once, so the test takes no time. */
const waits: number[] = [];

async function downloading(adapter: ReturnType<typeof over>['adapter']): Promise<{ outcome: { ok: true } | { ok: false; error: unknown }; waitedMs: number }> {
  waits.length = 0;
  const outcome = await Promise.resolve(adapter.resolveFileRef?.({ ref: attachment })).then(
    (): { ok: true } => ({ ok: true }),
    (error: unknown): { ok: false; error: unknown } => ({ ok: false, error }),
  );
  return { outcome, waitedMs: waits.reduce((all, ms) => all + ms, 0) };
}

const failing = (status: number, headers: Record<string, string> = {}): Answer => () => new Response('no', { status, headers });

describe('an attachment download that meets trouble', () => {
  beforeEach(() => {
    const real = setTimeout;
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

  it('is sent again after a server error and a slow down, and succeeds on the third try', async () => {
    const { adapter, sent } = over([failing(503), failing(429), () => new Response('hello')]);
    expect((await downloading(adapter)).outcome).toEqual({ ok: true });
    expect(sent()).toBe(3);
  });

  it('is sent again after a lost answer', async () => {
    const { adapter, sent } = over([() => new TypeError('fetch failed'), () => new Response('hello')]);
    expect((await downloading(adapter)).outcome).toEqual({ ok: true });
    expect(sent()).toBe(2);
  });

  it('gives up after 4 tries of a server error, having waited well under 20 seconds, and says what it was', async () => {
    const { adapter, sent } = over([failing(500)]);
    const { outcome, waitedMs } = await downloading(adapter);
    expect(sent()).toBe(4);
    expect(waitedMs).toBeLessThanOrEqual(20_000);
    expect(outcome.ok).toBe(false);
    expect(String(!outcome.ok && outcome.error)).toContain('the download of the attachment at storage-eu.api.mailgun.net/v3/domains/example.com/messages/m/attachments/0 failed — HTTP 500 after 4 attempts');
  });

  it('waits as long as a Retry-After asks while the 20 seconds last, and fails at once when it asks for more than is left', async () => {
    const { adapter, sent } = over([failing(503, { 'retry-after': '15' })]);
    const { outcome, waitedMs } = await downloading(adapter);
    // One wait of 15 s fits; the second would make 30 s, so there is no third try.
    expect(sent()).toBe(2);
    expect(waitedMs).toBe(15_000);
    expect(String(!outcome.ok && outcome.error)).toContain('over the retry budget of 20s');
  });

  it('does not send again after an answer that is not trouble: a missing file (404) and a server that does not do it (501)', async () => {
    for (const status of [404, 501]) {
      const { adapter, sent } = over([failing(status)]);
      const { outcome } = await downloading(adapter);
      expect(sent()).toBe(1);
      expect(String(!outcome.ok && outcome.error)).toContain(`failed (status ${status}).`);
    }
  });
});

describe('an attachment download that Mailgun refuses the key for', () => {
  it('is a refused credential saying to update the apiKey, sent once, and the key is not in the text', async () => {
    const { adapter, sent } = over([failing(401)]);
    const failure = await Promise.resolve(adapter.resolveFileRef?.({ ref: attachment })).catch((e: unknown) => e);
    expect(failure).toBeInstanceOf(CredentialRefusedError);
    expect((failure as Error).message).toBe(
      "mailgun: the download of the attachment at storage-eu.api.mailgun.net/v3/domains/example.com/messages/m/attachments/0 was refused (401): Mailgun refused the API key; update the credential's apiKey.",
    );
    expect(sent()).toBe(1);
  });
});
