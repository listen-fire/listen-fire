// `retryingFetch`: a fetch that sends a request again after a transient
// failure (429, 5xx, a network error) with exponential backoff and full
// jitter, honours Retry-After on 429/503, stops at its attempts or its waiting
// budget with an error naming both, and never retries what the caller's rule
// refuses or a status that is not transient.

import { LIMIT_REACHED_CODE, POLICY_REFUSAL_CODE, RetriesExhaustedError, declaredRequests, isRead, neverConnected, retryingFetch, networkErrorCode } from '../retry_fetch';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from '../write_outcome';
import { ComponentHeaders, ComponentResponse, FetchFailure } from '../component/web';

const URL_ = 'https://api.example.com/x';

type Step = { status: number; retryAfter?: string; body?: string } | { error: Error };

function script(steps: Step[]) {
  const sent: number[] = [];
  const impl: typeof fetch = async () => {
    sent.push(sent.length + 1);
    const step = steps.shift() ?? { status: 200 };
    if ('error' in step) throw step.error;
    return new Response(step.body ?? '{}', { status: step.status, headers: step.retryAfter === undefined ? {} : { 'retry-after': step.retryAfter } });
  };
  return { impl, sent };
}

function clock() {
  const waits: number[] = [];
  return { waits, sleep: async (ms: number) => void waits.push(ms), random: () => 1, now: () => Date.parse('2026-10-27T12:00:00Z') };
}

const connectionRefused = Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('connect ECONNREFUSED'), { code: 'ECONNREFUSED' }) });

test('a 503 then success: sent twice, one wait of up to the base delay', async () => {
  const { impl, sent } = script([{ status: 503 }, { status: 200 }]);
  const c = clock();
  const response = await retryingFetch(impl, { ...c, baseDelayMs: 100 })(URL_);
  expect(response.status).toBe(200);
  expect(sent).toHaveLength(2);
  expect(c.waits).toEqual([100]);
});

test('waits grow exponentially, capped, with jitter drawing below the ceiling', async () => {
  const { impl } = script([{ status: 500 }, { status: 500 }, { status: 500 }, { status: 200 }]);
  const c = clock();
  await retryingFetch(impl, { ...c, attempts: 4, baseDelayMs: 100, maxDelayMs: 300, random: () => 0.5 })(URL_);
  expect(c.waits).toEqual([50, 100, 150]);
});

test('429 with Retry-After in seconds is waited as asked', async () => {
  const { impl } = script([{ status: 429, retryAfter: '3' }, { status: 200 }]);
  const c = clock();
  await retryingFetch(impl, { ...c })(URL_);
  expect(c.waits).toEqual([3000]);
});

test('503 with Retry-After as an HTTP date is waited until then', async () => {
  const { impl } = script([{ status: 503, retryAfter: 'Tue, 27 Oct 2026 12:00:04 GMT' }, { status: 200 }]);
  const c = clock();
  await retryingFetch(impl, { ...c })(URL_);
  expect(c.waits).toEqual([4000]);
});

test('a 429 naming no Retry-After waits the vendor\'s documented penalty, and its own Retry-After still wins', async () => {
  const { impl } = script([{ status: 429 }, { status: 429, retryAfter: '2' }, { status: 503 }, { status: 200 }]);
  const c = clock();
  await retryingFetch(impl, { ...c, baseDelayMs: 100, rateLimitWaitMs: 30_000, budgetMs: 60_000 })(URL_);
  expect(c.waits).toEqual([30_000, 2000, 400]);
});

test('Retry-After on a 500 is not honoured: it is not a rate limit', async () => {
  const { impl } = script([{ status: 500, retryAfter: '9' }, { status: 200 }]);
  const c = clock();
  await retryingFetch(impl, { ...c, baseDelayMs: 100 })(URL_);
  expect(c.waits).toEqual([100]);
});

test('a Retry-After beyond the waiting budget stops at once, saying so', async () => {
  const { impl, sent } = script([{ status: 429, retryAfter: '60' }]);
  const c = clock();
  const error = await retryingFetch(impl, { ...c, budgetMs: 10_000 })(URL_).catch((e: unknown) => e);
  expect(error).toBeInstanceOf(RetriesExhaustedError);
  expect((error as Error).message).toMatch(/HTTP 429 .*asked to wait 60s.*budget of 10s/);
  expect(sent).toHaveLength(1);
  expect(c.waits).toEqual([]);
});

test('exhaustion after the attempts names the status, the attempts, the wait and the body', async () => {
  const { impl, sent } = script([{ status: 502, body: 'bad gateway' }, { status: 502 }, { status: 502 }, { status: 502, body: 'still bad' }]);
  const c = clock();
  const error = await retryingFetch(impl, { ...c, attempts: 4, baseDelayMs: 100 })(URL_).catch((e: unknown) => e);
  expect(error).toBeInstanceOf(RetriesExhaustedError);
  expect((error as RetriesExhaustedError).status).toBe(502);
  expect((error as RetriesExhaustedError).attempts).toBe(4);
  expect((error as Error).message).toBe('HTTP 502 after 4 attempts (waited 0.7s): still bad');
  expect(sent).toHaveLength(4);
});

test('a network error is retried, and exhausts naming its code', async () => {
  const { impl, sent } = script([{ error: connectionRefused }, { error: connectionRefused }, { error: connectionRefused }]);
  const c = clock();
  const error = await retryingFetch(impl, { ...c, attempts: 3, baseDelayMs: 10 })(URL_).catch((e: unknown) => e);
  expect((error as Error).message).toBe('network error (fetch failed, ECONNREFUSED) after 3 attempts (waited 0.0s)');
  expect(sent).toHaveLength(3);
  expect(networkErrorCode(connectionRefused)).toBe('ECONNREFUSED');
});

test('a status that is not transient comes back to the caller untouched, unretried', async () => {
  for (const status of [400, 401, 403, 404, 422, 501]) {
    const { impl, sent } = script([{ status }]);
    const response = await retryingFetch(impl, { ...clock() })(URL_);
    expect(response.status).toBe(status);
    expect(sent).toHaveLength(1);
  }
});

test('the caller’s rule can refuse a retry: the failed response returns as it is', async () => {
  const { impl, sent } = script([{ status: 500 }]);
  const response = await retryingFetch(impl, { ...clock(), mayRetry: () => false })(URL_);
  expect(response.status).toBe(500);
  expect(sent).toHaveLength(1);
});

test('the caller’s rule sees the failure and the request it failed', async () => {
  const seen: unknown[] = [];
  const { impl } = script([{ status: 429, retryAfter: '2' }, { status: 200 }]);
  await retryingFetch(impl, {
    ...clock(),
    mayRetry: (failure, init) => (seen.push(failure, init?.method), true),
  })(URL_, { method: 'POST' });
  expect(seen).toEqual([{ kind: 'status', status: 429, retryAfterMs: 2000 }, 'POST']);
});

test('each retry is reported before its wait', async () => {
  const { impl } = script([{ status: 503, retryAfter: '2' }, { status: 200 }]);
  const retries: unknown[] = [];
  await retryingFetch(impl, { ...clock(), onRetry: (r) => retries.push(r) })(URL_);
  expect(retries).toEqual([{ attempt: 1, of: 4, waitMs: 2000, because: 'HTTP 503' }]);
});

test('an aborted request is not retried', async () => {
  const aborted = Object.assign(new Error('aborted'), { name: 'AbortError' });
  const { impl, sent } = script([{ error: aborted }]);
  await expect(retryingFetch(impl, { ...clock() })(URL_)).rejects.toBe(aborted);
  expect(sent).toHaveLength(1);
});

test('a policy refusal is attempted once and its own message surfaces', async () => {
  const refusal = Object.assign(new Error('10.0.0.5 is not a public address, so it is not reached.'), { code: POLICY_REFUSAL_CODE });
  const { impl, sent } = script([{ error: refusal }]);
  const c = clock();
  await expect(retryingFetch(impl, { ...c })(URL_)).rejects.toBe(refusal);
  expect(sent).toHaveLength(1);
  expect(c.waits).toEqual([]);
});

test('a policy refusal under a wrapping error is not retried either', async () => {
  const refusal = Object.assign(new Error('not public'), { code: POLICY_REFUSAL_CODE });
  const { impl, sent } = script([{ error: Object.assign(new TypeError('fetch failed'), { cause: refusal }) }]);
  await expect(retryingFetch(impl, { ...clock() })(URL_)).rejects.toThrow('fetch failed');
  expect(sent).toHaveLength(1);
});

test('retryingFetch_does_not_retry_a_limit_reached_and_a_write_is_not_applied', async () => {
  const reached = new FetchFailure('the request to api.example.com was not sent: held at the limits', LIMIT_REACHED_CODE);
  const read = script([{ error: reached }]);
  const c = clock();
  await expect(retryingFetch(read.impl, { ...c })(URL_)).rejects.toBe(reached);
  expect(read.sent).toHaveLength(1);
  const write = script([{ error: reached }]);
  const error = await retryingFetch(write.impl, { ...c })(URL_, { method: 'POST' }).catch((e: unknown) => e);
  expect(error).toBeInstanceOf(WriteNotAppliedError);
  expect((error as Error).message).toContain('POST /x:');
  expect((error as Error).message).toContain('the write was not applied');
  expect(write.sent).toHaveLength(1);
  expect(c.waits).toEqual([]);
});

const connectionReset = Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('read ECONNRESET'), { code: 'ECONNRESET' }) });

test('a write answered 500 is not sent again and may have been applied', async () => {
  const { impl, sent } = script([{ status: 500 }]);
  const error = await retryingFetch(impl, { ...clock() })(URL_, { method: 'POST' }).catch((e: unknown) => e);
  expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
  expect((error as Error).message).toContain('POST /x: HTTP 500');
  expect(sent).toHaveLength(1);
});

test('a write answered 429 is sent again after the wait', async () => {
  const { impl, sent } = script([{ status: 429, retryAfter: '1' }, { status: 201 }]);
  const c = clock();
  const response = await retryingFetch(impl, { ...c })(URL_, { method: 'POST' });
  expect(response.status).toBe(201);
  expect(sent).toHaveLength(2);
  expect(c.waits).toEqual([1000]);
});

test('a write whose connection was never made is sent again', async () => {
  const { impl, sent } = script([{ error: connectionRefused }, { status: 201 }]);
  const response = await retryingFetch(impl, { ...clock() })(URL_, { method: 'POST' });
  expect(response.status).toBe(201);
  expect(sent).toHaveLength(2);
});

test('a write whose connection was lost may have been applied', async () => {
  const { impl, sent } = script([{ error: connectionReset }]);
  const error = await retryingFetch(impl, { ...clock() })(URL_, { method: 'POST' }).catch((e: unknown) => e);
  expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
  expect((error as Error).message).toContain('POST /x: network error (fetch failed, ECONNRESET)');
  expect(sent).toHaveLength(1);
});

test('a write carrying the declared repeat header is sent again after a 500', async () => {
  const { impl, sent } = script([{ status: 500 }, { status: 201 }]);
  const response = await retryingFetch(impl, { ...clock(), declared: { repeatHeader: 'Idempotency-Key' } })(URL_, { method: 'POST', headers: { 'idempotency-key': 'k1' } });
  expect(response.status).toBe(201);
  expect(sent).toHaveLength(2);
});

test('a component has no Headers global: a request is still sent, and the repeat header still found', async () => {
  const held = globalThis.Headers;
  Reflect.deleteProperty(globalThis, 'Headers');
  try {
    const declared = { repeatHeader: 'Idempotency-Key' };
    const read = script([{ status: 200 }]);
    expect((await retryingFetch(read.impl, { ...clock(), declared })(URL_)).status).toBe(200);
    for (const headers of [{ 'idempotency-key': 'k1' }, [['Idempotency-Key', 'k1']] satisfies Array<[string, string]>, new held({ 'Idempotency-Key': 'k1' })]) {
      const write = script([{ status: 500 }, { status: 201 }]);
      expect((await retryingFetch(write.impl, { ...clock(), declared })(URL_, { method: 'POST', headers })).status).toBe(201);
      expect(write.sent).toHaveLength(2);
    }
  } finally {
    globalThis.Headers = held;
  }
});

test('a write without the declared repeat header is not sent again after a 500', async () => {
  const { impl, sent } = script([{ status: 500 }, { status: 201 }]);
  await expect(retryingFetch(impl, { ...clock(), declared: { repeatHeader: 'Idempotency-Key' } })(URL_, { method: 'POST' })).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
  expect(sent).toHaveLength(1);
});

test('a declared read sent as POST is sent again after a 500', async () => {
  const { impl, sent } = script([{ status: 500 }, { status: 200 }]);
  const response = await retryingFetch(impl, { ...clock(), declared: { onlyReads: [{ method: 'POST', path: '/x' }] } })(URL_, { method: 'POST' });
  expect(response.status).toBe(200);
  expect(sent).toHaveLength(2);
});

test('a write refused 429 every time was not applied', async () => {
  const { impl, sent } = script([{ status: 429 }, { status: 429 }, { status: 429 }, { status: 429 }]);
  const error = await retryingFetch(impl, { ...clock(), baseDelayMs: 10 })(URL_, { method: 'POST' }).catch((e: unknown) => e);
  expect(error).toBeInstanceOf(WriteNotAppliedError);
  expect((error as Error).cause).toBeInstanceOf(RetriesExhaustedError);
  expect(sent).toHaveLength(4);
});

test('a write that kept failing with a repeat header may have been applied, the spent retries as its cause', async () => {
  const { impl } = script([{ status: 500 }, { status: 500 }]);
  const error = await retryingFetch(impl, { ...clock(), attempts: 2, baseDelayMs: 10, declared: { repeatHeader: 'Idempotency-Key' } })(URL_, { method: 'POST', headers: { 'Idempotency-Key': 'k' } }).catch((e: unknown) => e);
  expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
  expect((error as Error).cause).toBeInstanceOf(RetriesExhaustedError);
});

test('a read is still sent again on any passing failure', async () => {
  const { impl, sent } = script([{ status: 500 }, { status: 200 }]);
  const response = await retryingFetch(impl, { ...clock() })(URL_);
  expect(response.status).toBe(200);
  expect(sent).toHaveLength(2);
});

test('the caller’s own rule keeps today’s behaviour', async () => {
  const { impl, sent } = script([{ status: 500 }]);
  const response = await retryingFetch(impl, { ...clock(), mayRetry: () => false })(URL_, { method: 'POST' });
  expect(response.status).toBe(500);
  expect(sent).toHaveLength(1);
});

test('the caller’s own rule can send a write again after a 500, and spent retries stay a RetriesExhaustedError', async () => {
  const { impl, sent } = script([{ status: 500 }, { status: 500 }]);
  const error = await retryingFetch(impl, { ...clock(), attempts: 2, mayRetry: () => true })(URL_, { method: 'POST' }).catch((e: unknown) => e);
  expect(error).toBeInstanceOf(RetriesExhaustedError);
  expect(sent).toHaveLength(2);
});

test('declared requests are read from package.json', () => {
  expect(declaredRequests({ lf: { kit: { repeatHeader: 'X', onlyReads: [{ method: 'POST', path: '/q' }] } } })).toEqual({ repeatHeader: 'X', onlyReads: [{ method: 'POST', path: '/q' }] });
  expect(declaredRequests({})).toEqual({});
  expect(declaredRequests({ lf: { component: 'x.wasm' } })).toEqual({});
});

test('a pattern matches by method and path ending, as the kit does', () => {
  const declared = { onlyReads: [{ method: 'POST', path: '/records/{id}/query' }] };
  expect(isRead('post', 'https://api.example.com/v2/records/7/query', declared)).toBe(true);
  expect(isRead('POST', 'https://api.example.com/v2/records/7/query?page=2', declared)).toBe(true);
  expect(isRead('PUT', 'https://api.example.com/v2/records/7/query', declared)).toBe(false);
  expect(isRead('POST', 'https://api.example.com/v2/records/7/query/more', declared)).toBe(false);
  expect(isRead('GET', 'https://api.example.com/anything', {})).toBe(true);
  expect(isRead('head', 'https://api.example.com/anything', {})).toBe(true);
  expect(isRead('POST', 'https://api.example.com/anything', {})).toBe(false);
});

test('a write answered 429 and then 500 stops after two sends and may have been applied', async () => {
  const { impl, sent } = script([{ status: 429, retryAfter: '1' }, { status: 500 }, { status: 201 }]);
  const error = await retryingFetch(impl, { ...clock() })(URL_, { method: 'POST' }).catch((e: unknown) => e);
  expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
  expect(error).toMatchObject({ message: 'POST /x: HTTP 500: {}; the write may have been applied, so it was not sent again' });
  expect(sent).toHaveLength(2);
});

test.each(['ECONNREFUSED', 'ENOTFOUND', 'connection-refused', 'DNS-error', 'destination-not-found'])('a failure coded %s never reached the vendor', (code) => {
  expect(neverConnected(Object.assign(new Error('x'), { code }))).toBe(true);
  expect(neverConnected(new TypeError('fetch failed', { cause: Object.assign(new Error('x'), { code }) }))).toBe(true);
});

test.each(['UND_ERR_SOCKET', 'ECONNRESET', 'ETIMEDOUT'])('a failure coded %s may have reached the vendor', (code) => {
  expect(neverConnected(Object.assign(new Error('x'), { code }))).toBe(false);
});

test('a failure with no code may have reached the vendor', () => {
  expect(neverConnected(new Error('x'))).toBe(false);
  expect(neverConnected('x')).toBe(false);
});

test('a write with a repeat header answered 500 and then 429 until spent may have been applied: the 500 may have reached the vendor', async () => {
  const { impl, sent } = script([{ status: 500 }, { status: 429 }, { status: 429 }, { status: 429 }]);
  const error = await retryingFetch(impl, { ...clock(), baseDelayMs: 10, declared: { repeatHeader: 'Idempotency-Key' } })(URL_, { method: 'POST', headers: { 'Idempotency-Key': 'k' } }).catch((e: unknown) => e);
  expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
  expect(sent).toHaveLength(4);
});

test('a write with a repeat header whose connection was reset and then refused until spent may have been applied', async () => {
  const { impl, sent } = script([{ error: connectionReset }, { error: connectionRefused }, { error: connectionRefused }, { error: connectionRefused }]);
  const error = await retryingFetch(impl, { ...clock(), baseDelayMs: 10, declared: { repeatHeader: 'Idempotency-Key' } })(URL_, { method: 'POST', headers: { 'Idempotency-Key': 'k' } }).catch((e: unknown) => e);
  expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
  expect(sent).toHaveLength(4);
});

test('a write stopped after a server error keeps the vendor’s answer in its message, and its status as a field', async () => {
  const { impl } = script([{ status: 500, body: '{"message":"Server Error"}' }]);
  const error = await retryingFetch(impl, { ...clock() })(URL_, { method: 'POST' }).catch((e: unknown) => e);
  expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
  expect(error).toMatchObject({ status: 500, message: 'POST /x: HTTP 500: {"message":"Server Error"}; the write may have been applied, so it was not sent again' });
  const long = script([{ status: 502, body: 'x'.repeat(1000) }]);
  const cut = await retryingFetch(long.impl, { ...clock() })(URL_, { method: 'POST' }).catch((e: unknown) => e);
  expect(cut).toMatchObject({ status: 502, message: `POST /x: HTTP 502: ${'x'.repeat(300)}; the write may have been applied, so it was not sent again` });
});

test('a write stopped after a server error keeps the vendor’s answer when the response has no body stream, as a component’s does', async () => {
  const componentFetch = async () => new ComponentResponse(URL_, 500, new ComponentHeaders([]), new TextEncoder().encode('{"message":"Server Error"}'));
  // The component installs its fetch on the global by Reflect too: its response is the subset of Response it builds.
  const impl: typeof fetch = (...args) => Reflect.apply(componentFetch, undefined, args);
  const error = await retryingFetch(impl, { ...clock() })(URL_, { method: 'POST' }).catch((e: unknown) => e);
  expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
  expect(error).toMatchObject({ status: 500, message: 'POST /x: HTTP 500: {"message":"Server Error"}; the write may have been applied, so it was not sent again' });
});

test('a write stopped after a server error gives up on an answer body that never ends after 2 seconds, and says nothing of it', async () => {
  jest.useFakeTimers();
  try {
    let cancelled = false;
    const stalled = new ReadableStream<Uint8Array>({
      start(controller) {
        controller.enqueue(new TextEncoder().encode('partial'));
      },
      cancel() {
        cancelled = true;
      },
    });
    const impl: typeof fetch = async () => new Response(stalled, { status: 500 });
    let settled = false;
    const stopped = retryingFetch(impl, { ...clock() })(URL_, { method: 'POST' }).catch((e: unknown) => e).finally(() => (settled = true));
    await jest.advanceTimersByTimeAsync(1990);
    expect(settled).toBe(false);
    await jest.advanceTimersByTimeAsync(10);
    const error = await stopped;
    expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(error).toMatchObject({ status: 500, message: 'POST /x: HTTP 500; the write may have been applied, so it was not sent again' });
    expect(cancelled).toBe(true);
  } finally {
    jest.useRealTimers();
  }
});

test('a write stopped after a server error reads only the first 300 characters of an answer body that never ends', async () => {
  let cancelled = false;
  const endless = new ReadableStream<Uint8Array>({
    pull(controller) {
      controller.enqueue(new TextEncoder().encode('y'.repeat(100)));
    },
    cancel() {
      cancelled = true;
    },
  });
  const impl: typeof fetch = async () => new Response(endless, { status: 502 });
  const error = await retryingFetch(impl, { ...clock() })(URL_, { method: 'POST' }).catch((e: unknown) => e);
  expect(error).toMatchObject({ status: 502, message: `POST /x: HTTP 502: ${'y'.repeat(300)}; the write may have been applied, so it was not sent again` });
  expect(cancelled).toBe(true);
});

test('a write refused 429 until spent keeps its status as a field', async () => {
  const { impl } = script([{ status: 429 }, { status: 429 }]);
  const error = await retryingFetch(impl, { ...clock(), attempts: 2, baseDelayMs: 10 })(URL_, { method: 'POST' }).catch((e: unknown) => e);
  expect(error).toBeInstanceOf(WriteNotAppliedError);
  expect(error).toMatchObject({ status: 429 });
});

describe('a wait the vendor states in the answer, read by the module', () => {
  const statedInBody = async (answer: Response): Promise<number | undefined> => {
    const body: unknown = await answer.json();
    const value = typeof body === 'object' && body !== null ? Reflect.get(body, 'retryAfter') : undefined;
    return typeof value === 'number' ? value : undefined;
  };

  test('a 429 whose body states 5 seconds and has no header waits 5 seconds with the option, and the default without it', async () => {
    const withOption = clock();
    await retryingFetch(script([{ status: 429, body: '{"retryAfter":5}' }, { status: 200 }]).impl, { ...withOption, askedWaitSeconds: statedInBody })(URL_);
    expect(withOption.waits).toEqual([5000]);

    const without = clock();
    await retryingFetch(script([{ status: 429, body: '{"retryAfter":5}' }, { status: 200 }]).impl, { ...without, baseDelayMs: 100 })(URL_);
    expect(without.waits).toEqual([100]);

    const penalty = clock();
    await retryingFetch(script([{ status: 429, body: '{"retryAfter":5}' }, { status: 200 }]).impl, { ...penalty, rateLimitWaitMs: 2000 })(URL_);
    expect(penalty.waits).toEqual([2000]);
  });

  test('a Retry-After header wins, and the function is not asked', async () => {
    const asked: Response[] = [];
    const c = clock();
    await retryingFetch(script([{ status: 429, retryAfter: '3', body: '{"retryAfter":5}' }, { status: 200 }]).impl, { ...c, askedWaitSeconds: async (answer) => (asked.push(answer), 5) })(URL_);
    expect(c.waits).toEqual([3000]);
    expect(asked).toEqual([]);
  });

  test('the stated wait gets the header\'s clamps and its budget', async () => {
    const short = clock();
    await retryingFetch(script([{ status: 429, body: '{"retryAfter":0}' }, { status: 200 }]).impl, { ...short, askedWaitSeconds: statedInBody })(URL_);
    expect(short.waits).toEqual([1000]);

    const { impl, sent } = script([{ status: 429, body: '{"retryAfter":60}' }]);
    const error = await retryingFetch(impl, { ...clock(), budgetMs: 10_000, askedWaitSeconds: statedInBody })(URL_).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(RetriesExhaustedError);
    expect((error as Error).message).toMatch(/HTTP 429 .*asked to wait 60s.*budget of 10s/);
    expect(sent).toHaveLength(1);
  });

  test('a body the function cannot read answers nothing and does not fail the call', async () => {
    for (const ask of [statedInBody, async () => { throw new Error('unreadable'); }, () => undefined]) {
      const c = clock();
      const response = await retryingFetch(script([{ status: 429, body: 'not json' }, { status: 200 }]).impl, { ...c, baseDelayMs: 100, askedWaitSeconds: ask })(URL_);
      expect(response.status).toBe(200);
      expect(c.waits).toEqual([100]);
    }
  });

  test('a number the function answers that is not a wait is said and taken as the least wait', async () => {
    const warn = jest.spyOn(console, 'warn').mockImplementation(() => undefined);
    try {
      for (const ask of [() => Number.NaN, () => -1]) {
        warn.mockClear();
        const c = clock();
        const response = await retryingFetch(script([{ status: 429, body: 'x' }, { status: 200 }]).impl, { ...c, baseDelayMs: 100, askedWaitSeconds: ask })(URL_);
        expect(response.status).toBe(200);
        expect(c.waits).toEqual([1000]);
        expect(warn).toHaveBeenCalledTimes(1);
        expect(String(warn.mock.calls[0][0])).toMatch(/askedWaitSeconds: a wait that cannot be read/);
      }
    } finally {
      warn.mockRestore();
    }
  });

  test('the caller still reads the final answer\'s body, and a failed one names it', async () => {
    const c = clock();
    const ok = await retryingFetch(script([{ status: 429, body: '{"retryAfter":2}' }, { status: 200, body: 'the data' }]).impl, { ...c, askedWaitSeconds: statedInBody })(URL_);
    expect(await ok.text()).toBe('the data');

    const error = await retryingFetch(script([{ status: 429, body: '{"retryAfter":1}' }, { status: 429, body: '{"retryAfter":1,"error":"slow down"}' }]).impl, { ...clock(), attempts: 2, askedWaitSeconds: statedInBody })(URL_).catch((e: unknown) => e);
    expect((error as Error).message).toBe('HTTP 429 after 2 attempts (waited 1.0s): {"retryAfter":1,"error":"slow down"}');
  });

  test('a 503 is read too, a 500 is not', async () => {
    const c = clock();
    await retryingFetch(script([{ status: 503, body: '{"retryAfter":4}' }, { status: 500, body: '{"retryAfter":9}' }, { status: 200 }]).impl, { ...c, baseDelayMs: 100, askedWaitSeconds: statedInBody })(URL_);
    expect(c.waits).toEqual([4000, 200]);
  });
});

describe('a request the host cut or ended', () => {
  // The texts the host says (crates/module-component), which reach the module as an internal error's detail.
  const hostSaid = [
    'listen-fire refused this request: the call it was made for has ended',
    'listen-fire stopped this request: the call it was made for passed its deadline',
    'this call moved 1073741824 bytes of files, the most one call may',
    'a request to api.example.com was made by work that belongs to no call of "m"',
    // `crates/lf/src/files_lending.rs` and the kit's file lending refuse a file a vendor holds, in these words, whatever the store could read.
    `this file is held by "slack", not by this host's file store, so a call cannot read it here`,
  ];

  test.each(hostSaid)('a read cut by the host fails once with the host\'s text: %s', async (said) => {
    const failure = new FetchFailure(`the request to api.example.com failed: internal-error (${said})`, 'internal-error');
    const { impl, sent } = script([{ error: failure }, { status: 200 }]);
    await expect(retryingFetch(impl, clock())(URL_)).rejects.toBe(failure);
    expect(sent).toHaveLength(1);
  });

  test.each(hostSaid.filter((said) => said.startsWith('listen-fire refused this request:')))('a write the host refused before sending was not applied: %s', async (said) => {
    const failure = new FetchFailure(`the request to api.example.com failed: internal-error (${said})`, 'internal-error');
    const { impl, sent } = script([{ error: failure }, { status: 200 }]);
    const error = await retryingFetch(impl, clock())(URL_, { method: 'POST' }).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect(sent).toHaveLength(1);
  });

  test.each(hostSaid.filter((said) => !said.startsWith('listen-fire refused this request:')))('a write cut by the host may have been applied and is not sent again, even with a repeat header: %s', async (said) => {
    const failure = new FetchFailure(`the request to api.example.com failed: internal-error (${said})`, 'internal-error');
    const { impl, sent } = script([{ error: failure }, { status: 200 }]);
    const error = await retryingFetch(impl, { ...clock(), declared: { repeatHeader: 'idempotency-key' } })(URL_, { method: 'POST', headers: { 'idempotency-key': 'k' } }).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(sent).toHaveLength(1);
  });

  test.each(['this call moved to another floor', 'the vendor says this file is held by legal', 'a request to us was made by work that belongs to no call of ours'])('a failure that holds only a part of a host text is sent again for a read: %s', async (said) => {
    const failure = new FetchFailure(`the request to api.example.com failed: internal-error (${said})`, 'internal-error');
    const { impl, sent } = script([{ error: failure }, { status: 200 }]);
    expect((await retryingFetch(impl, clock())(URL_)).status).toBe(200);
    expect(sent).toHaveLength(2);
  });

  test('a lost answer that is not the host\'s own text is still sent again for a read', async () => {
    const lost = new FetchFailure('the request to api.example.com failed: connection-terminated', 'connection-terminated');
    const { impl, sent } = script([{ error: lost }, { status: 200 }]);
    expect((await retryingFetch(impl, clock())(URL_)).status).toBe(200);
    expect(sent).toHaveLength(2);
  });
});
