// The retry rule, per kind of call and per way of failing. Every Slack call is a
// POST, so the rule is told by the method's name: the reads are declared in
// package.json (`lf.kit.onlyReads`), every other method changes something.
// A read is sent again; a write is never sent again once it may have been
// applied (a lost answer, a server error, a 408), and is sent again only when
// Slack said it did not act (a 429) or the connection was never made.

import { writeFailureUnder } from 'engine-contracts';

import { createSlackClient, type SlackWebApi } from '../api_client';

const READS = [
  'auth.test',
  'users.list',
  'users.info',
  'conversations.list',
  'conversations.info',
  'conversations.members',
  'conversations.history',
  'conversations.replies',
  'files.info',
  'files.getUploadURLExternal',
];
const WRITES = ['conversations.join', 'chat.postMessage', 'reactions.add', 'files.completeUploadExternal'];

const OK = () => Response.json({ ok: true });
let tokens = 0;

/** A client whose host fetch answers as `answer` says for each call, counting the calls. */
function clientOver(answer: (call: number) => Response | Error): { api: SlackWebApi; calls: () => number; waits: number[] } {
  let calls = 0;
  const waits: number[] = [];
  const hostFetch: typeof fetch = async () => {
    calls += 1;
    const next = answer(calls);
    if (next instanceof Error) throw next;
    return next;
  };
  const client = createSlackClient({ token: `xoxb-retry-${(tokens += 1)}`, fetch: hostFetch, retry: { sleep: async (ms) => void waits.push(ms), random: () => 0 } });
  return { api: client.api, calls: () => calls, waits };
}

const lost = () => Object.assign(new Error('socket hang up'), { code: 'ECONNRESET' });
const neverConnected = () => Object.assign(new Error('connect ECONNREFUSED'), { code: 'ECONNREFUSED' });
const failure = (promise: Promise<unknown>) => promise.then(() => undefined, (error: unknown) => error);

describe.each(READS)('the read %s', (method) => {
  it('is sent again after a server error', async () => {
    const { api, calls } = clientOver((call) => (call === 1 ? new Response('down', { status: 503 }) : OK()));
    await expect(api.call(method)).resolves.toMatchObject({ ok: true });
    expect(calls()).toBe(2);
  });

  it('is sent again after a lost answer', async () => {
    const { api, calls } = clientOver((call) => (call === 1 ? lost() : OK()));
    await expect(api.call(method)).resolves.toMatchObject({ ok: true });
    expect(calls()).toBe(2);
  });

  it('waits what Retry-After asks after a 429, then is sent again', async () => {
    const { api, calls, waits } = clientOver((call) => (call === 1 ? new Response('', { status: 429, headers: { 'retry-after': '3' } }) : OK()));
    await expect(api.call(method)).resolves.toMatchObject({ ok: true });
    expect(calls()).toBe(2);
    expect(waits).toEqual([3000]);
  });

  it('gives up with a plain error, not a write verdict, when it keeps failing', async () => {
    const { api } = clientOver(() => new Response('down', { status: 500 }));
    const error = await failure(api.call(method));
    expect(error).toBeInstanceOf(Error);
    expect(writeFailureUnder(error)).toBeUndefined();
  });
});

describe.each(WRITES)('the write %s', (method) => {
  it('is never sent again after a server error: it may have been applied', async () => {
    const { api, calls } = clientOver(() => new Response('down', { status: 500 }));
    const error = await failure(api.call(method));
    expect(calls()).toBe(1);
    expect(writeFailureUnder(error)).toEqual({ code: 'write_may_have_applied' });
  });

  it('is never sent again after a lost answer', async () => {
    const { api, calls } = clientOver(() => lost());
    const error = await failure(api.call(method));
    expect(calls()).toBe(1);
    expect(writeFailureUnder(error)).toEqual({ code: 'write_may_have_applied' });
  });

  it('is never sent again after a 408: the request may have arrived', async () => {
    const { api, calls } = clientOver(() => new Response('', { status: 408 }));
    const error = await failure(api.call(method));
    expect(calls()).toBe(1);
    expect(writeFailureUnder(error)).toEqual({ code: 'write_may_have_applied' });
  });

  it('is sent again after a 429, because Slack documents that it did not act', async () => {
    const { api, calls, waits } = clientOver((call) => (call === 1 ? new Response('', { status: 429, headers: { 'retry-after': '2' } }) : OK()));
    await expect(api.call(method)).resolves.toMatchObject({ ok: true });
    expect(calls()).toBe(2);
    expect(waits).toEqual([2000]);
  });

  it('is sent again when the connection was never made', async () => {
    const { api, calls } = clientOver((call) => (call === 1 ? neverConnected() : OK()));
    await expect(api.call(method)).resolves.toMatchObject({ ok: true });
    expect(calls()).toBe(2);
  });

  it('is reported as not applied when Slack refuses it with an error code', async () => {
    const { api, calls } = clientOver(() => Response.json({ ok: false, error: 'channel_not_found' }));
    const error = await failure(api.call(method));
    expect(calls()).toBe(1);
    expect(error).toMatchObject({ message: 'An API error occurred: channel_not_found', data: { error: 'channel_not_found' } });
    expect(writeFailureUnder(error)).toEqual({ code: 'write_not_applied' });
  });

  it('is reported as not applied when a rate limit asks for more than the module waits', async () => {
    const { api, calls } = clientOver(() => new Response('', { status: 429, headers: { 'retry-after': '500' } }));
    const error = await failure(api.call(method));
    expect(calls()).toBe(1);
    expect(writeFailureUnder(error)).toEqual({ code: 'write_not_applied' });
  });
});

describe('what Slack says with a 200 and ok false', () => {
  it.each(['invalid_auth', 'not_authed', 'token_revoked', 'token_expired', 'account_inactive'])('%s on a write is a refused credential, not applied, naming the connection', async (code) => {
    const { api, calls } = clientOver(() => Response.json({ ok: false, error: code }));
    const error = await failure(api.chat.postMessage({ channel: 'C1', text: 'hi' }));
    expect(calls()).toBe(1);
    expect(error).toMatchObject({ code: 'slack_webapi_platform_error', data: { error: code }, message: expect.stringContaining('@lf/slack') });
    expect(writeFailureUnder(error)).toEqual({ code: 'write_not_applied' });
  });

  it.each(['invalid_auth', 'token_revoked'])('%s on a read names the connection and is not a write verdict', async (code) => {
    const { api } = clientOver(() => Response.json({ ok: false, error: code }));
    const error = await failure(api.users.list({}));
    expect(error).toMatchObject({ data: { error: code }, message: expect.stringContaining('@lf/slack') });
    expect(writeFailureUnder(error)).toBeUndefined();
  });

  it.each(['internal_error', 'fatal_error', 'service_unavailable', 'request_timeout'])('%s on a write may have been applied: Slack does not say it did not act', async (code) => {
    const { api, calls } = clientOver(() => Response.json({ ok: false, error: code }));
    const error = await failure(api.reactions.add({ channel: 'C1', timestamp: '1.1', name: 'eyes' }));
    expect(calls()).toBe(1);
    expect(writeFailureUnder(error)).toEqual({ code: 'write_may_have_applied' });
  });

  it('an answer that is not JSON, to a write, may have been applied', async () => {
    const { api } = clientOver(() => new Response('<html>gateway</html>', { status: 200 }));
    const error = await failure(api.chat.postMessage({ channel: 'C1', text: 'hi' }));
    expect(writeFailureUnder(error)).toEqual({ code: 'write_may_have_applied' });
  });

  it('keeps the error code on the answer a caller reads, whatever the verdict', async () => {
    const { api } = clientOver(() => Response.json({ ok: false, error: 'already_reacted' }));
    const error = await failure(api.reactions.add({ channel: 'C1', timestamp: '1.1', name: 'eyes' }));
    expect(error).toMatchObject({ code: 'slack_webapi_platform_error', data: { error: 'already_reacted' } });
  });
});

describe('a 401', () => {
  it('on a write is not applied and names the connection', async () => {
    const { api, calls } = clientOver(() => new Response('', { status: 401 }));
    const error = await failure(api.chat.postMessage({ channel: 'C1', text: 'hi' }));
    expect(calls()).toBe(1);
    expect(error).toMatchObject({ code: 'slack_webapi_http_error', statusCode: 401, message: expect.stringContaining('@lf/slack') });
    expect(writeFailureUnder(error)).toEqual({ code: 'write_not_applied' });
  });

  it('on a read names the connection, is asked once, and is not a write verdict', async () => {
    const { api, calls } = clientOver(() => new Response('', { status: 401 }));
    const error = await failure(api.auth.test());
    expect(calls()).toBe(1);
    expect(error).toMatchObject({ statusCode: 401, message: expect.stringContaining('@lf/slack') });
    expect(writeFailureUnder(error)).toBeUndefined();
  });

  it('on a write other than 401 and 408 that Slack answers with a 4xx is not applied', async () => {
    const { api } = clientOver(() => new Response('', { status: 403 }));
    const error = await failure(api.chat.postMessage({ channel: 'C1', text: 'hi' }));
    expect(error).toMatchObject({ statusCode: 403, message: 'An HTTP protocol error occurred: statusCode = 403' });
    expect(writeFailureUnder(error)).toEqual({ code: 'write_not_applied' });
  });
});
