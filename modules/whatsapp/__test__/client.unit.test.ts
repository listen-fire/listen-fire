// What the client sends again after a failure, and what it never does: a read
// (describing a media item) is sent again, a send to the number is not once it
// may have been applied. Each test counts the requests the stand-in for Meta
// received.

import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import { downloadMetaMedia, whatsappNumbers } from '../client';

afterEach(() => jest.useRealTimers());

type Answer = () => Response | Error;

/** A fetch that answers each request in turn with the next answer (the last one again and again), and counts them. */
function scripted(answers: Answer[]): { fetchImpl: typeof fetch; urls: string[] } {
  const urls: string[] = [];
  const fetchImpl = (async (input: Parameters<typeof fetch>[0]) => {
    urls.push(String(input));
    // Made fresh each time: a body is read once, and the kit lets the failed ones go.
    const next = answers[Math.min(urls.length, answers.length) - 1]();
    if (next instanceof Error) throw next;
    return next;
  }) as typeof fetch;
  return { fetchImpl, urls };
}

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const sent = (): Response => new Response(JSON.stringify({ messages: [{ id: 'wamid.OUT' }] }));
const uploaded = (): Response => new Response(JSON.stringify({ id: 'MEDIA-UP' }));
const described = (): Response => new Response(JSON.stringify({ url: 'https://lookaside.test/MEDIA-1' }));
const lostAnswer = (): Error => Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('read ECONNRESET'), { code: 'ECONNRESET' }) });
const status = (code: number, headers: Record<string, string> = {}) => (): Response => new Response('{"error":{"message":"no"}}', { status: code, headers });

function senderOver(fetchImpl: typeof fetch) {
  return whatsappNumbers({ accessToken: 'TOKEN', phoneNumberId: 'PN-1', graphBaseUrl: 'http://graph.test/v19.0', fetch: fetchImpl, log: silent })();
}

/** Runs the call to its end with the clock moved on, so the waits cost no time. */
async function settled<T>(call: Promise<T>): Promise<T | unknown> {
  const outcome = call.catch((error: unknown) => error);
  await jest.advanceTimersByTimeAsync(120_000);
  return outcome;
}

function messageOf(outcome: unknown): string {
  if (!(outcome instanceof Error)) throw new Error(`expected an error, got ${String(outcome)}`);
  return outcome.message;
}

const mediaConfig = (fetchImpl: typeof fetch) => ({ graphBaseUrl: 'http://graph.test/v19.0', accessToken: 'TOKEN', fetch: fetchImpl, log: silent });

describe('a read is sent again', () => {
  it('after a 429 that names a Retry-After', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([status(429, { 'Retry-After': '2' }), described, () => new Response('bytes')]);
    const outcome = await settled(downloadMetaMedia(mediaConfig(fetchImpl), 'MEDIA-1'));
    expect(outcome).toBeInstanceOf(Response);
    expect(urls).toEqual(['http://graph.test/v19.0/MEDIA-1', 'http://graph.test/v19.0/MEDIA-1', 'https://lookaside.test/MEDIA-1']);
  });

  it('after a 429 that names none', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([status(429), described, () => new Response('bytes')]);
    expect(await settled(downloadMetaMedia(mediaConfig(fetchImpl), 'MEDIA-1'))).toBeInstanceOf(Response);
    expect(urls).toHaveLength(3);
  });

  it('after a 500', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([status(500), described, () => new Response('bytes')]);
    expect(await settled(downloadMetaMedia(mediaConfig(fetchImpl), 'MEDIA-1'))).toBeInstanceOf(Response);
    expect(urls).toHaveLength(3);
  });

  it('after a lost answer', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([lostAnswer, described, () => new Response('bytes')]);
    expect(await settled(downloadMetaMedia(mediaConfig(fetchImpl), 'MEDIA-1'))).toBeInstanceOf(Response);
    expect(urls).toHaveLength(3);
  });

  it('gives up after four attempts, and the error still starts as it did', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([status(500)]);
    const outcome = await settled(downloadMetaMedia(mediaConfig(fetchImpl), 'MEDIA-1'));
    expect(messageOf(outcome)).toMatch(/^whatsapp: Meta media MEDIA-1 could not be described/);
    expect(messageOf(outcome)).toMatch(/HTTP 500 after 4 attempts/);
    expect(urls).toHaveLength(4);
  });

  it('keeps the old text for an answer that is not a passing failure', async () => {
    const { fetchImpl, urls } = scripted([status(404)]);
    await expect(downloadMetaMedia(mediaConfig(fetchImpl), 'MEDIA-1')).rejects.toThrow('whatsapp: Meta media MEDIA-1 could not be described (status 404).');
    expect(urls).toHaveLength(1);
  });
});

describe('a send is never sent again once it may have been applied', () => {
  const sends: Array<{ name: string; prefix: string; call: (fetchImpl: typeof fetch) => Promise<unknown> }> = [
    { name: 'a text message', prefix: 'Failed to send message', call: (f) => senderOver(f).sendTextMessage('+447700900001', 'hi') },
    { name: 'a reaction', prefix: 'Failed to send reaction', call: (f) => senderOver(f).sendReaction('+447700900001', 'wamid.IN', '👍') },
    { name: 'the typing indicator', prefix: 'Failed to send typing on', call: (f) => senderOver(f).sendTypingOn('wamid.IN') },
    { name: 'an interactive message', prefix: 'Failed to send interactive message', call: (f) => senderOver(f).sendInteractive('+447700900001', { type: 'button' }) },
  ];

  for (const send of sends) {
    for (const [what, answer] of [['a lost answer', lostAnswer], ['a 500', status(500)], ['a 408', status(408)]] as const) {
      it(`${send.name}, after ${what}: one request, reported as may have applied`, async () => {
        jest.useFakeTimers();
        const { fetchImpl, urls } = scripted([answer, sent]);
        const outcome = await settled(send.call(fetchImpl));
        expect(outcome).toBeInstanceOf(WriteMayHaveAppliedError);
        expect(messageOf(outcome)).toMatch(new RegExp(`^${send.prefix} — `));
        expect(messageOf(outcome)).toMatch(/may have been applied/);
        expect(urls).toEqual(['http://graph.test/v19.0/PN-1/messages']);
      });
    }

    it(`${send.name}, after a 429, is sent again: Meta refused it`, async () => {
      jest.useFakeTimers();
      const { fetchImpl, urls } = scripted([status(429, { 'Retry-After': '1' }), sent]);
      const outcome = await settled(send.call(fetchImpl));
      expect(outcome === true || outcome === 'wamid.OUT').toBe(true);
      expect(urls).toHaveLength(2);
    });
  }

  it('a media message whose upload is lost: the upload is not sent again and nothing is sent', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([lostAnswer, uploaded, sent]);
    const outcome = await settled(
      whatsappNumbers({
        accessToken: 'TOKEN',
        phoneNumberId: 'PN-1',
        graphBaseUrl: 'http://graph.test/v19.0',
        fetch: fetchImpl,
        log: silent,
        uploadBody: () => 'multipart',
      })().sendMediaMessage('+447700900001', { buffer: new Uint8Array([1]), filename: 'a.png', mimeType: 'image/png' }),
    );
    expect(outcome).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(urls).toEqual(['http://graph.test/v19.0/PN-1/media']);
  });

  it('a send Meta answers 200 without a message id may have been applied', async () => {
    const { fetchImpl } = scripted([() => new Response('{}')]);
    await expect(senderOver(fetchImpl).sendTextMessage('+447700900001', 'hi')).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
  });

  it('a send Meta refuses with a 400 is not sent again', async () => {
    const { fetchImpl, urls } = scripted([status(400), sent]);
    await expect(senderOver(fetchImpl).sendTextMessage('+447700900001', 'hi')).rejects.toThrow('Failed to send message');
    expect(urls).toHaveLength(1);
  });

  it('a send that never reached Meta is reported as not applied', async () => {
    jest.useFakeTimers();
    const refused = (): Error => Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('connect ECONNREFUSED'), { code: 'ECONNREFUSED' }) });
    const { fetchImpl, urls } = scripted([refused]);
    const outcome = await settled(senderOver(fetchImpl).sendTextMessage('+447700900001', 'hi'));
    expect(outcome).toBeInstanceOf(WriteNotAppliedError);
    expect(urls).toHaveLength(4);
  });
});
