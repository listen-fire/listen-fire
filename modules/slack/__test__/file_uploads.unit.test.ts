// A file a write posts moves through the host as a stream. The upload is
// `files.getUploadURLExternal` with the stored file's size as `length`, one
// POST of the bytes (opened again for each attempt, with no Authorization
// header), then `files.completeUploadExternal`, which is the call that puts
// the file in the channel. The success tests run over the Slack stand-in on
// loopback; the refusal tests give the module a scripted fetch.

import type { StreamingFetch } from 'module-kit/request_body';
import { retryingFetch } from 'module-kit/retry_fetch';
import { fileValue, ownedFileSource } from 'movement-engine/public/adapter';

import { expectNoSecrets, hostFiles, LINK_SECRET, logging, moduleOver, pattern, sha256Of, slackStandIn, textsOf, TOKEN, UPLOAD_SECRET, type Slack } from './stand_in';

jest.setTimeout(60_000);

const TEN_MB = 10 * 1024 * 1024;

let slack: Slack;
beforeEach(async () => {
  slack = await slackStandIn();
});
afterEach(async () => slack.stop());

const post = (fields: Record<string, unknown>) =>
  ({
    mutationContext: { source: {}, occurredAt: '2026-10-19T00:00:00.000Z' },
    recordType: 'Message',
    fields,
    parentLinks: [{ recordType: 'Channel', externalId: 'C1', edgeName: 'Messages', data: { id: 'C1' } }],
  }) as never;

const stored = (size: number | undefined) =>
  fileValue({ __brand: 'FileRef', name: 'deck.pdf', contentType: 'application/pdf', ...(size === undefined ? {} : { size }), source: ownedFileSource({ adapterType: 'host', handle: 'stored-1' }) });

/** What the write rule says of a failure: the kit's two classes, or the outcome a Slack refusal carries. */
function outcomeOf(error: unknown): string | undefined {
  if (!(error instanceof Error)) return undefined;
  if (error.name === 'WriteNotAppliedError' || error.name === 'WriteMayHaveAppliedError') return error.name;
  const outcome: unknown = Reflect.get(error, 'writeOutcome');
  if (outcome === 'not_applied') return 'WriteNotAppliedError';
  return outcome === 'may_have_applied' ? 'WriteMayHaveAppliedError' : undefined;
}

describe('a stored file posted to a channel', () => {
  it('of 10 MB is declared with its length, posted whole with no Authorization, and then completed; Slack holds the same bytes', async () => {
    const host = hostFiles({ reads: { total: TEN_MB } });
    const adapter = moduleOver({ base: slack.api, files: host.files, logged: logging() });

    const result = await adapter.createRecord(post({ Message: 'the deck', File: stored(TEN_MB) }));

    expect(slack.uploadRequests).toEqual([{ filename: 'deck.pdf', length: String(TEN_MB) }]);
    expect(slack.uploads).toHaveLength(1);
    const [upload] = slack.uploads;
    expect(upload?.received).toBe(TEN_MB);
    expect(upload?.sha256).toBe(sha256Of(pattern(TEN_MB)));
    expect(upload?.contentLength).toBe(String(TEN_MB));
    expect(upload?.contentType).toBe('application/pdf');
    expect(upload?.authorization).toBeUndefined();
    expect(slack.completions).toEqual([expect.objectContaining({ channel_id: 'C1', initial_comment: 'the deck', files: JSON.stringify([{ id: 'FUP1', title: 'deck.pdf' }]) })]);
    expect(result.externalId).toBe('FUP1');
    // Slack's three calls, in order, and the bytes' own request between them.
    expect(slack.requests.filter((request) => !request.url.includes('conversations.')).map((request) => request.url.split('/').slice(0, 3).join('/'))).toEqual(['/api/files.getUploadURLExternal', '/upload/v1', '/api/files.completeUploadExternal']);
  });

  it('after a 429 on the POST opens the file again and sends all of it, with the full length each time', async () => {
    slack.slowDownUploads = 1;
    const host = hostFiles({ reads: { total: TEN_MB } });
    const adapter = moduleOver({ base: slack.api, files: host.files, logged: logging() });

    await adapter.createRecord(post({ File: stored(TEN_MB) }));

    expect(slack.requests.filter((request) => request.method === 'POST' && request.url.startsWith('/upload/'))).toHaveLength(2);
    expect(host.opened).toHaveLength(2);
    expect(slack.uploads.map((upload) => [upload.received, upload.sha256, upload.authorization])).toEqual([[TEN_MB, sha256Of(pattern(TEN_MB)), undefined]]);
    expect(slack.completions).toHaveLength(1);
  });

  it('hands fetch a function that opens the file, so a body is opened again for each attempt', async () => {
    const bodies: unknown[] = [];
    const fetchImpl: typeof fetch = async (input, init) => {
      const url = String(input);
      if (url.startsWith(slack.api)) return fetch(input, init);
      bodies.push(Reflect.get(init ?? {}, 'body'));
      return new Response('OK');
    };
    const host = hostFiles({ reads: { total: 100 } });
    const adapter = moduleOver({ base: slack.api, files: host.files, logged: logging(), fetchImpl });
    await adapter.createRecord(post({ File: stored(100) }));
    expect(bodies.map((body) => typeof body)).toEqual(['function']);
  });

  it('with no length is refused as not applied before any request, and says what to pass instead', async () => {
    const host = hostFiles({ reads: { total: 10 } });
    const adapter = moduleOver({ base: slack.api, files: host.files, logged: logging() });
    const outcome = await adapter.createRecord(post({ Message: 'the deck', File: stored(undefined) })).catch((error: unknown) => error);
    expect(outcome).toBeInstanceOf(Error);
    expect(outcome instanceof Error ? outcome.message : '').toContain('file value "deck.pdf" carries no length');
    expect(outcome instanceof Error ? outcome.message : '').toContain('pass a file that came from a module or was stored instead');
    expect(outcomeOf(outcome)).toBe('WriteNotAppliedError');
    expect(slack.requests).toEqual([]);
    expect(host.opened).toEqual([]);
  });
});

describe('the upload address Slack gives', () => {
  const FILE_SIZE = 5;

  function scripted(uploadUrl: string): { fetchImpl: typeof fetch; requests: string[] } {
    const requests: string[] = [];
    const fetchImpl: typeof fetch = async (input) => {
      const url = String(input);
      requests.push(url);
      if (url.endsWith('/conversations.info')) return Response.json({ ok: true, channel: { is_member: true } });
      if (url.endsWith('/files.getUploadURLExternal')) return Response.json({ ok: true, upload_url: uploadUrl, file_id: 'F9' });
      return Response.json({ ok: true });
    };
    return { fetchImpl, requests };
  }

  it.each([
    ['http on the declared host', 'http://files.slack.com/upload/v1/', 'files.slack.com'],
    ['another port on the declared host', 'https://files.slack.com:8443/upload/v1/', 'files.slack.com:8443'],
    ['user info on the declared host', 'https://user:pw@files.slack.com/upload/v1/', 'files.slack.com'],
    ['user info before another host', 'https://files.slack.com@other.example/upload/v1/', 'other.example'],
    ['a host that only starts with the declared one', 'https://files.slack.com.other.example/upload/v1/', 'files.slack.com.other.example'],
    ['a host that only ends with the declared one', 'https://evilfiles.slack.com/upload/v1/', 'evilfiles.slack.com'],
    ['another host', 'https://elsewhere.example/upload/v1/', 'elsewhere.example'],
  ])('is refused when it is %s: nothing is posted, the file is not read, and no text names the address beyond its host', async (_name, prefix, named) => {
    const { fetchImpl, requests } = scripted(`${prefix}${UPLOAD_SECRET}?t=${LINK_SECRET}`);
    const host = hostFiles({ reads: { total: FILE_SIZE } });
    const logged = logging();
    const adapter = moduleOver({ base: 'https://slack.com/api/', files: host.files, logged, fetchImpl });
    const outcome = await adapter.createRecord(post({ File: stored(FILE_SIZE) })).catch((error: unknown) => error);
    // The channel lookup is kept for a minute per token, so only the upload address is asked for here, and nothing after it.
    expect(requests.filter((url) => !url.endsWith('/conversations.info'))).toEqual(['https://slack.com/api/files.getUploadURLExternal']);
    expect(host.opened).toEqual([]);
    expect(outcomeOf(outcome)).toBe('WriteNotAppliedError');
    const message = outcome instanceof Error ? outcome.message : '';
    expect(message).toContain(named);
    expect(message).toContain('does not post a file to');
    expectNoSecrets([...textsOf(outcome), ...logged.lines]);
  });

  it('on a host that is exactly files.slack.com is posted to with no Authorization header', async () => {
    const seen: Array<{ url: string; authorization: string | null; method: string | undefined }> = [];
    const fetchImpl: typeof fetch = async (input, init) => {
      const url = String(input);
      seen.push({ url, authorization: new Headers(init?.headers).get('authorization'), method: init?.method });
      if (url.endsWith('/conversations.info')) return Response.json({ ok: true, channel: { is_member: true } });
      if (url.endsWith('/files.getUploadURLExternal')) return Response.json({ ok: true, upload_url: `https://files.slack.com/upload/v1/${UPLOAD_SECRET}`, file_id: 'F9' });
      if (url.startsWith('https://files.slack.com/')) return new Response('OK - 5');
      return Response.json({ ok: true });
    };
    const host = hostFiles({ reads: { total: FILE_SIZE } });
    await moduleOver({ base: 'https://slack.com/api/', files: host.files, logged: logging(), fetchImpl }).createRecord(post({ File: stored(FILE_SIZE) }));
    const posted = seen.filter((request) => request.url.startsWith('https://files.slack.com/'));
    expect(posted.map((request) => [request.method, request.authorization])).toEqual([['POST', null]]);
    expect(seen.filter((request) => request.url.startsWith('https://slack.com/api/')).every((request) => request.authorization === `Bearer ${TOKEN}`)).toBe(true);
  });
});

describe('the POST of the bytes, answered by a scripted host', () => {
  const FILE_SIZE = 1024;

  interface Attempt {
    redirect: RequestInit['redirect'];
    length: string | null;
    received: number;
    sha256: string;
  }

  /** Reads each attempt's body (opened fresh, as the kit does), keeps what arrived, and answers as `answer` says for that attempt. */
  function scriptedUpload(options: { answer: (attempt: number) => Response; readOnly?: number }): { fetchImpl: typeof fetch; attempts: Attempt[]; uploadPosts: () => number } {
    const attempts: Attempt[] = [];
    let posts = 0;
    const fetchImpl: typeof fetch = async (input, init) => {
      const url = String(input);
      if (url.endsWith('/conversations.info')) return Response.json({ ok: true, channel: { is_member: true } });
      if (url.endsWith('/files.getUploadURLExternal')) return Response.json({ ok: true, upload_url: 'https://files.slack.com/upload/v1/X', file_id: 'F9' });
      if (!url.startsWith('https://files.slack.com/')) return Response.json({ ok: true });
      posts += 1;
      const body: unknown = Reflect.get(init ?? {}, 'body');
      const chunks: Uint8Array[] = [];
      if (typeof body === 'function') {
        const bytes: AsyncIterable<Uint8Array> = body();
        for await (const chunk of bytes) {
          chunks.push(chunk);
          if (options.readOnly !== undefined && chunks.reduce((sum, c) => sum + c.length, 0) >= options.readOnly) break;
        }
      }
      attempts.push({ redirect: init?.redirect, length: new Headers(init?.headers).get('content-length'), received: chunks.reduce((sum, c) => sum + c.length, 0), sha256: sha256Of(chunks) });
      return options.answer(posts);
    };
    return { fetchImpl, attempts, uploadPosts: () => posts };
  }

  it.each([301, 302, 307, 308])('a %i answer is not applied, and is not followed', async (status) => {
    const { fetchImpl, attempts } = scriptedUpload({ answer: () => new Response(null, { status, headers: { location: 'https://elsewhere.example/steal' } }) });
    const host = hostFiles({ reads: { total: FILE_SIZE } });
    const outcome = await moduleOver({ base: 'https://slack.com/api/', files: host.files, logged: logging(), fetchImpl }).createRecord(post({ File: stored(FILE_SIZE) })).catch((error: unknown) => error);
    expect(outcomeOf(outcome)).toBe('WriteNotAppliedError');
    expect(outcome instanceof Error ? outcome.message : '').toContain(`answered ${status}`);
    expect(attempts.map((attempt) => attempt.redirect)).toEqual(['manual']);
  });

  it.each([
    ['after the whole body', undefined],
    ['in the middle of the body', 300],
  ])('a 500 %s is sent again with the same bytes and the full length', async (_when, readOnly) => {
    const { fetchImpl, attempts } = scriptedUpload({ ...(readOnly !== undefined ? { readOnly } : {}), answer: (attempt) => (attempt === 1 ? new Response('down', { status: 500 }) : new Response('OK')) });
    const host = hostFiles({ reads: { total: FILE_SIZE } });
    await moduleOver({ base: 'https://slack.com/api/', files: host.files, logged: logging(), fetchImpl }).createRecord(post({ File: stored(FILE_SIZE) }));
    expect(attempts).toHaveLength(2);
    const second = attempts[1];
    expect(second?.received).toBe(FILE_SIZE);
    expect(second?.sha256).toBe(sha256Of(pattern(FILE_SIZE)));
    expect(attempts.map((attempt) => attempt.length)).toEqual([String(FILE_SIZE), String(FILE_SIZE)]);
    expect(host.opened).toHaveLength(2);
  });
});

describe('what each step of an upload says of the write', () => {
  it('a refusal to give an upload address was not applied, whatever Slack says', async () => {
    const fetchImpl: typeof fetch = async (input) => {
      const url = String(input);
      if (url.endsWith('/conversations.info')) return Response.json({ ok: true, channel: { is_member: true } });
      if (url.endsWith('/files.getUploadURLExternal')) return Response.json({ ok: false, error: 'internal_error' });
      return Response.json({ ok: true });
    };
    const host = hostFiles({ reads: { total: 5 } });
    const outcome = await moduleOver({ base: 'https://slack.com/api/', files: host.files, logged: logging(), fetchImpl }).createRecord(post({ File: stored(5) })).catch((error: unknown) => error);
    expect(outcomeOf(outcome)).toBe('WriteNotAppliedError');
    expect(outcome instanceof Error ? outcome.message : '').toContain('Slack did not give an upload address for "deck.pdf"');
    expect(host.opened).toEqual([]);
  });

  it.each([
    [400, 'answered 400'],
    [500, 'after 4 attempts'],
  ])('a POST of the bytes that fails with %s was not applied: nothing is in a channel until the file is completed', async (status, said) => {
    slack.uploadStatus = status;
    const host = hostFiles({ reads: { total: 5 } });
    const logged = logging();
    const outcome = await moduleOver({ base: slack.api, files: host.files, logged }).createRecord(post({ File: stored(5) })).catch((error: unknown) => error);
    expect(outcomeOf(outcome)).toBe('WriteNotAppliedError');
    expect(textsOf(outcome).join('\n')).toContain(said);
    expect(slack.completions).toEqual([]);
    expectNoSecrets([...textsOf(outcome), ...logged.lines]);
  });

  it('a completion Slack refuses is not applied, and one that fails with a 500 may have been applied', async () => {
    const host = hostFiles({ reads: { total: 5 } });
    slack.completeStatus = 500;
    const failed = await moduleOver({ base: slack.api, files: host.files, logged: logging() }).createRecord(post({ File: stored(5) })).catch((error: unknown) => error);
    expect(outcomeOf(failed)).toBe('WriteMayHaveAppliedError');
    slack.completeStatus = 403;
    const refused = await moduleOver({ base: slack.api, files: host.files, logged: logging() }).createRecord(post({ File: stored(5) })).catch((error: unknown) => error);
    expect(outcomeOf(refused)).toBe('WriteNotAppliedError');
  });
});

describe('a body that can be read once', () => {
  it('is refused by the kit, after the first send, and is not sent again', async () => {
    const urls: string[] = [];
    const fetchImpl: typeof fetch = async (input) => {
      urls.push(String(input));
      return new Response('{}', { status: 429, headers: { 'retry-after': '0' } });
    };
    async function* once(): AsyncGenerator<Uint8Array> {
      yield new Uint8Array([1, 2, 3]);
    }
    const streaming: StreamingFetch = fetchImpl;
    const outcome = await retryingFetch(streaming)('https://files.slack.com/upload/v1/x', { method: 'POST', body: once() }).catch((error: unknown) => error);
    expect(textsOf(outcome).join('\n')).toContain('the request body can be read only once, so it could not be sent again');
    expect(urls).toHaveLength(1);
  });
});
