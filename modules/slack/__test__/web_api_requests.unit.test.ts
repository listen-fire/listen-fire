// What each Slack call sends. The table below was recorded from
// `@slack/web-api` 7.11.0 (the library this module used before 0.18) posting
// to a capture server: the path, the form body and the headers it kept
// (`modules/slack/bench/record_requests.cjs` records them again; its header says
// how to run it against commit d7d2363afa, the last one with the library). The
// module's own client must send the same, from both the ordinary client and
// the bounded one a delivery's lookups use.
//
// Not in the table, and why: the library sent `User-Agent`
// (`@slack:web-api/7.11.0 node/…`), `Accept-Encoding`, `Connection` and
// `Content-Length`. The host's fetch picks those now.

import type { AddressInfo } from 'node:net';

import { createServer, type IncomingHttpHeaders, type Server } from 'node:http';

import { HOST_CALL_ENDED, HOST_CALL_PAST_DEADLINE } from 'module-kit/retry_fetch';

import { SlackApiError, createSlackClient, type SlackWebApi } from '../api_client';

interface Expected {
  name: string;
  path: string;
  body: string;
  run: (api: SlackWebApi) => Promise<unknown>;
}

const BLOCKS = [
  { type: 'section', text: { type: 'mrkdwn', text: 'Hi *there* & <b>' } },
  { type: 'actions', block_id: 'lf:poll', elements: [{ type: 'button', text: { type: 'plain_text', text: 'Yes' }, value: 'yes' }] },
];

const EXPECTED: Expected[] = [
  { name: 'auth.test', path: '/auth.test', body: '', run: (api) => api.auth.test() },
  { name: 'users.list limit', path: '/users.list', body: 'limit=1000', run: (api) => api.users.list({ limit: 1000 }) },
  { name: 'users.list empty', path: '/users.list', body: '', run: (api) => api.users.list({}) },
  { name: 'users.info', path: '/users.info', body: 'user=U1', run: (api) => api.users.info({ user: 'U1' }) },
  {
    name: 'conversations.list',
    path: '/conversations.list',
    body: 'types=public_channel%2Cprivate_channel&limit=1000',
    run: (api) => api.conversations.list({ types: 'public_channel,private_channel', limit: 1000 }),
  },
  {
    name: 'conversations.list cursor',
    path: '/conversations.list',
    body: 'types=public_channel&limit=1000&cursor=dGVhbTpD%3D',
    run: (api) => api.conversations.list({ types: 'public_channel', limit: 1000, cursor: 'dGVhbTpD=' }),
  },
  { name: 'conversations.info', path: '/conversations.info', body: 'channel=C1', run: (api) => api.conversations.info({ channel: 'C1' }) },
  { name: 'conversations.members', path: '/conversations.members', body: 'channel=C1', run: (api) => api.conversations.members({ channel: 'C1' }) },
  {
    name: 'conversations.history window',
    path: '/conversations.history',
    body: 'channel=C1&limit=200&oldest=1700000000.000100&latest=1700000100.000100&cursor=abc',
    run: (api) => api.conversations.history({ channel: 'C1', limit: 200, oldest: '1700000000.000100', latest: '1700000100.000100', cursor: 'abc' }),
  },
  {
    name: 'conversations.history one',
    path: '/conversations.history',
    body: 'channel=C1&latest=1700.1&oldest=1700.1&inclusive=true&limit=1',
    run: (api) => api.conversations.history({ channel: 'C1', latest: '1700.1', oldest: '1700.1', inclusive: true, limit: 1 }),
  },
  {
    name: 'conversations.replies',
    path: '/conversations.replies',
    body: 'channel=C1&ts=1700.1&limit=200',
    run: (api) => api.conversations.replies({ channel: 'C1', ts: '1700.1', limit: 200 }),
  },
  { name: 'conversations.join', path: '/conversations.join', body: 'channel=C1', run: (api) => api.conversations.join({ channel: 'C1' }) },
  {
    name: 'chat.postMessage text',
    path: '/chat.postMessage',
    body: 'channel=C1&text=h%C3%A9llo%20w%C3%B6rld%20%26%20more%3D1%2B2%20%F0%9F%98%80%0Aline&unfurl_links=false&unfurl_media=false',
    run: (api) => api.chat.postMessage({ channel: 'C1', text: 'héllo wörld & more=1+2 \u{1F600}\nline', unfurl_links: false, unfurl_media: false }),
  },
  {
    name: 'chat.postMessage blocks thread',
    path: '/chat.postMessage',
    body:
      'channel=C1&thread_ts=1700.1&text=fallback&blocks=%5B%7B%22type%22%3A%22section%22%2C%22text%22%3A%7B%22type%22%3A%22mrkdwn%22%2C%22text%22%3A%22Hi%20*there*%20%26%20%3Cb%3E%22%7D%7D%2C%7B%22type%22%3A%22actions%22%2C%22block_id%22%3A%22lf%3Apoll%22%2C%22elements%22%3A%5B%7B%22type%22%3A%22button%22%2C%22text%22%3A%7B%22type%22%3A%22plain_text%22%2C%22text%22%3A%22Yes%22%7D%2C%22value%22%3A%22yes%22%7D%5D%7D%5D&unfurl_links=false&unfurl_media=false',
    run: (api) => api.chat.postMessage({ channel: 'C1', thread_ts: '1700.1', text: 'fallback', blocks: BLOCKS, unfurl_links: false, unfurl_media: false }),
  },
  {
    name: 'reactions.add',
    path: '/reactions.add',
    body: 'channel=C1&timestamp=1700.1&name=thumbsup',
    run: (api) => api.reactions.add({ channel: 'C1', timestamp: '1700.1', name: 'thumbsup' }),
  },
  { name: 'files.info', path: '/files.info', body: 'file=F1', run: (api) => api.files.info({ file: 'F1' }) },
  {
    name: 'files.getUploadURLExternal',
    path: '/files.getUploadURLExternal',
    body: 'filename=a%20b.csv&length=12',
    run: (api) => api.files.getUploadURLExternal({ filename: 'a b.csv', length: 12 }),
  },
  {
    name: 'files.completeUploadExternal',
    path: '/files.completeUploadExternal',
    body: 'channel_id=C1&thread_ts=1700.1&initial_comment=see%20attached&files=%5B%7B%22id%22%3A%22F9%22%2C%22title%22%3A%22a%20b.csv%22%7D%5D',
    run: (api) => api.files.completeUploadExternal({ channel_id: 'C1', thread_ts: '1700.1', initial_comment: 'see attached', files: [{ id: 'F9', title: 'a b.csv' }] }),
  },
];

interface Seen {
  method: string;
  path: string;
  headers: IncomingHttpHeaders;
  body: string;
}

type Behaviour = (request: Seen, attempt: number) => { status: number; headers?: Record<string, string>; body: string } | 'hang';

/** A server that records each request and answers as `behaviour` says (`{"ok":true}` by default). */
async function captureServer(behaviour: Behaviour = () => ({ status: 200, body: '{"ok":true}' })): Promise<{ baseUrl: string; seen: Seen[]; close(): Promise<void> }> {
  const seen: Seen[] = [];
  const server: Server = createServer((req, res) => {
    let body = '';
    req.on('data', (chunk) => (body += chunk));
    req.on('end', () => {
      const request = { method: req.method ?? '', path: req.url ?? '', headers: req.headers, body };
      seen.push(request);
      const answer = behaviour(request, seen.length);
      if (answer === 'hang') return;
      res.writeHead(answer.status, { 'content-type': 'application/json', ...answer.headers });
      res.end(answer.body);
    });
  });
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', () => listening()));
  const { port } = server.address() as AddressInfo;
  return {
    baseUrl: `http://127.0.0.1:${port}/`,
    seen,
    close: () => new Promise<void>((closed) => (server.closeAllConnections(), server.close(() => closed()))),
  };
}

let tokens = 0;
const freshToken = () => `xoxb-requests-${(tokens += 1)}`;

describe('the requests the Slack client sends', () => {
  describe.each([
    ['the ordinary client', (client: ReturnType<typeof createSlackClient>) => client.api],
    ['the bounded client', (client: ReturnType<typeof createSlackClient>) => client.lookups],
  ])('%s', (_name, pick) => {
    it.each(EXPECTED)('$name posts $path as it did through the library', async ({ path, body, run }) => {
      const api = await captureServer();
      try {
        const token = freshToken();
        await run(pick(createSlackClient({ token, baseUrl: api.baseUrl, fetch })));
        expect(api.seen).toHaveLength(1);
        const [request] = api.seen;
        expect({ method: request?.method, path: request?.path, body: request?.body }).toEqual({ method: 'POST', path, body });
        expect(request?.headers.authorization).toBe(`Bearer ${token}`);
        expect(request?.headers['content-type']).toBe('application/x-www-form-urlencoded');
        expect(request?.headers.accept).toBe('application/json, text/plain, */*');
      } finally {
        await api.close();
      }
    });

    it('throws the answer\'s own error code, with the whole answer under data', async () => {
      const api = await captureServer(() => ({ status: 200, body: '{"ok":false,"error":"channel_not_found","response_metadata":{"messages":["[ERROR] bad"]}}' }));
      try {
        const failure = await pick(createSlackClient({ token: freshToken(), baseUrl: api.baseUrl, fetch })).conversations.info({ channel: 'C9' }).catch((error: unknown) => error);
        expect(failure).toBeInstanceOf(SlackApiError);
        expect(failure).toMatchObject({
          message: 'An API error occurred: channel_not_found',
          code: 'slack_webapi_platform_error',
          data: { ok: false, error: 'channel_not_found', response_metadata: { messages: ['[ERROR] bad'] } },
        });
      } finally {
        await api.close();
      }
    });

    it('a status other than 200 is an HTTP error naming the status', async () => {
      const api = await captureServer(() => ({ status: 403, body: 'forbidden' }));
      try {
        const failure = await pick(createSlackClient({ token: freshToken(), baseUrl: api.baseUrl, fetch })).auth.test().catch((error: unknown) => error);
        expect(failure).toMatchObject({ message: 'An HTTP protocol error occurred: statusCode = 403', code: 'slack_webapi_http_error', statusCode: 403 });
      } finally {
        await api.close();
      }
    });

    it('a redirect is a failed answer that is not followed, so the token goes nowhere else', async () => {
      const api = await captureServer((request) => (request.path === '/auth.test' ? { status: 302, headers: { location: '/elsewhere' }, body: '' } : { status: 200, body: '{"ok":true}' }));
      try {
        const failure = await pick(createSlackClient({ token: freshToken(), baseUrl: api.baseUrl, fetch })).auth.test().catch((error: unknown) => error);
        expect(failure).toMatchObject({ code: 'slack_webapi_http_error', statusCode: 302 });
        expect(api.seen.map((request) => request.path)).toEqual(['/auth.test']);
      } finally {
        await api.close();
      }
    });
  });

  it('a write goes to the base URL whether or not it ends with a slash', async () => {
    const api = await captureServer();
    try {
      await createSlackClient({ token: freshToken(), baseUrl: api.baseUrl.replace(/\/$/, ''), fetch }).api.auth.test();
      expect(api.seen.map((request) => request.path)).toEqual(['/auth.test']);
    } finally {
      await api.close();
    }
  });
});

describe('a rate limit', () => {
  const limitedOnce: Behaviour = (_request, attempt) => (attempt === 1 ? { status: 429, headers: { 'retry-after': '2' }, body: '' } : { status: 200, body: '{"ok":true,"user_id":"UBOT"}' });

  it('makes the ordinary client wait the Retry-After and ask again', async () => {
    const api = await captureServer(limitedOnce);
    try {
      const waits: number[] = [];
      const client = createSlackClient({ token: freshToken(), baseUrl: api.baseUrl, fetch, retry: { sleep: async (ms) => void waits.push(ms) } });
      await expect(client.api.auth.test()).resolves.toMatchObject({ user_id: 'UBOT' });
      expect(waits).toEqual([2000]);
      expect(api.seen).toHaveLength(2);
    } finally {
      await api.close();
    }
  });

  it('is sent again by the ordinary client for a write too, because Slack refused it', async () => {
    const api = await captureServer(limitedOnce);
    try {
      const client = createSlackClient({ token: freshToken(), baseUrl: api.baseUrl, fetch, retry: { sleep: async () => {} } });
      await client.api.chat.postMessage({ channel: 'C1', text: 'hi' });
      expect(api.seen).toHaveLength(2);
    } finally {
      await api.close();
    }
  });

  it('makes the ordinary client wait a Retry-After of 60 seconds, as Slack asks of a read of history', async () => {
    const api = await captureServer((_request, attempt) => (attempt === 1 ? { status: 429, headers: { 'retry-after': '60' }, body: '' } : { status: 200, body: '{"ok":true,"messages":[]}' }));
    try {
      const waits: number[] = [];
      const client = createSlackClient({ token: freshToken(), baseUrl: api.baseUrl, fetch, retry: { sleep: async (ms) => void waits.push(ms) } });
      await expect(client.api.conversations.history({ channel: 'C1' })).resolves.toMatchObject({ ok: true });
      expect(waits).toEqual([60_000]);
      expect(api.seen).toHaveLength(2);
    } finally {
      await api.close();
    }
  });

  it('fails the ordinary client at once, naming the method and the wait, when Slack asks for more than 120 seconds', async () => {
    const api = await captureServer(() => ({ status: 429, headers: { 'retry-after': '600' }, body: '' }));
    try {
      const waits: number[] = [];
      const client = createSlackClient({ token: freshToken(), baseUrl: api.baseUrl, fetch, retry: { sleep: async (ms) => void waits.push(ms) } });
      const failure = await client.api.conversations.replies({ channel: 'C1', ts: '1.1' }).catch((error: unknown) => error);
      expect(failure).toBeInstanceOf(SlackApiError);
      expect(failure).toMatchObject({
        message: 'Slack rate-limited conversations.replies and asked to wait 600 seconds; this module waits at most 120 seconds (raise the setting rate_limit_wait_seconds)',
        code: 'slack_webapi_rate_limited_error',
        retryAfter: 600,
      });
      expect(waits).toEqual([]);
      expect(api.seen).toHaveLength(1);
    } finally {
      await api.close();
    }
  });

  it('waits three times in one call and fails the fourth rate limit, naming the method', async () => {
    const api = await captureServer(() => ({ status: 429, headers: { 'retry-after': '60' }, body: '' }));
    try {
      const waits: number[] = [];
      const client = createSlackClient({ token: freshToken(), baseUrl: api.baseUrl, fetch, retry: { sleep: async (ms) => void waits.push(ms) } });
      const failure = await client.api.conversations.history({ channel: 'C1' }).catch((error: unknown) => error);
      expect(failure).toMatchObject({
        message: 'Slack rate-limited conversations.history again after 3 waits (it now asked to wait 60 seconds); this module waits at most 3 times in one call (raise the setting rate_limit_waits)',
        code: 'slack_webapi_rate_limited_error',
        retryAfter: 60,
      });
      expect(waits).toEqual([60_000, 60_000, 60_000]);
      expect(api.seen).toHaveLength(4);
    } finally {
      await api.close();
    }
  });

  it('fails the bounded client at once, however many retries it is given', async () => {
    const api = await captureServer(() => ({ status: 429, headers: { 'retry-after': '30' }, body: '' }));
    try {
      const client = createSlackClient({ token: freshToken(), baseUrl: api.baseUrl, fetch, lookup: { timeoutMs: 2000, retries: 2, failureCacheMs: 0 } });
      const started = Date.now();
      const failure = await client.lookups.users.info({ user: 'U1' }).catch((error: unknown) => error);
      expect(Date.now() - started).toBeLessThan(1000);
      expect(failure).toMatchObject({
        message: 'A rate-limit has been reached, you may retry this request in 30 seconds',
        code: 'slack_webapi_rate_limited_error',
        retryAfter: 30,
      });
      expect(api.seen).toHaveLength(1);
    } finally {
      await api.close();
    }
  });

  it('fails the bounded client at once when Retry-After is missing', async () => {
    const api = await captureServer(() => ({ status: 429, body: '' }));
    try {
      const client = createSlackClient({ token: freshToken(), baseUrl: api.baseUrl, fetch });
      await expect(client.lookups.auth.test()).rejects.toThrow(/Retry header did not contain a valid timeout/);
      expect(api.seen).toHaveLength(1);
    } finally {
      await api.close();
    }
  });
});

describe('a timeout', () => {
  it('ends a bounded call that Slack does not answer, within the time given', async () => {
    const api = await captureServer(() => 'hang');
    try {
      const client = createSlackClient({ token: freshToken(), baseUrl: api.baseUrl, fetch, lookup: { timeoutMs: 100, retries: 0, failureCacheMs: 0 } });
      const started = Date.now();
      const failure = await client.lookups.conversations.info({ channel: 'C1' }).catch((error: unknown) => error);
      expect(Date.now() - started).toBeLessThan(1500);
      expect(failure).toMatchObject({ code: 'slack_webapi_request_error', message: 'A request error occurred: timeout of 100ms exceeded' });
      expect(api.seen).toHaveLength(1);
    } finally {
      await api.close();
    }
  });

  it('ends a bounded call whose fetch never settles and ignores its abort signal', async () => {
    const client = createSlackClient({ token: freshToken(), fetch: () => new Promise<Response>(() => {}), lookup: { timeoutMs: 50, retries: 0, failureCacheMs: 0 } });
    await expect(client.lookups.auth.test()).rejects.toMatchObject({ code: 'slack_webapi_request_error' });
  });

  it('asks a bounded call again only as often as its retries allow, waiting between', async () => {
    const api = await captureServer(() => ({ status: 500, body: 'outage' }));
    try {
      const waits: number[] = [];
      const client = createSlackClient({
        token: freshToken(),
        baseUrl: api.baseUrl,
        fetch,
        lookup: { timeoutMs: 2000, retries: 2, failureCacheMs: 0 },
        retry: { sleep: async (ms) => void waits.push(ms) },
      });
      await expect(client.lookups.auth.test()).rejects.toMatchObject({ code: 'slack_webapi_http_error', statusCode: 500 });
      expect(api.seen).toHaveLength(3);
      expect(waits).toEqual([1000, 2000]);
    } finally {
      await api.close();
    }
  });

  it.each([HOST_CALL_PAST_DEADLINE, HOST_CALL_ENDED])('does not ask a bounded call again when the host says its call is over: %s', async (hostSays) => {
    let calls = 0;
    const waits: number[] = [];
    const ended: typeof fetch = async () => {
      calls += 1;
      throw new Error(hostSays);
    };
    const client = createSlackClient({ token: freshToken(), fetch: ended, lookup: { timeoutMs: 2000, retries: 2, failureCacheMs: 0 }, retry: { sleep: async (ms) => void waits.push(ms) } });
    await expect(client.lookups.auth.test()).rejects.toThrow(hostSays);
    expect([calls, waits]).toEqual([1, []]);
  });

  it('asks an ordinary read again after the host\'s fetch timed out, and answers', async () => {
    let calls = 0;
    const timesOutTwice: typeof fetch = async () => {
      calls += 1;
      if (calls <= 2) throw Object.assign(new Error('The operation was aborted due to timeout'), { code: 'ETIMEDOUT' });
      return Response.json({ ok: true, user_id: 'UBOT' });
    };
    const client = createSlackClient({ token: freshToken(), fetch: timesOutTwice, retry: { sleep: async () => {} } });
    await expect(client.api.auth.test()).resolves.toMatchObject({ user_id: 'UBOT' });
    expect(calls).toBe(3);
  });

  it('does not send an ordinary write again after the host\'s fetch timed out: it may have been applied', async () => {
    let calls = 0;
    const timesOut: typeof fetch = async () => {
      calls += 1;
      throw Object.assign(new Error('The operation was aborted due to timeout'), { code: 'ETIMEDOUT' });
    };
    const client = createSlackClient({ token: freshToken(), fetch: timesOut, retry: { sleep: async () => {} } });
    await expect(client.api.chat.postMessage({ channel: 'C1', text: 'hi' })).rejects.toThrow(/the write may have been applied, so it was not sent again/);
    expect(calls).toBe(1);
  });
});

describe('the response cache', () => {
  it('answers a repeated read once, sharing it while it is in flight, and sends a write every time', async () => {
    const api = await captureServer();
    try {
      const client = createSlackClient({ token: freshToken(), baseUrl: api.baseUrl, fetch });
      await Promise.all([client.api.users.info({ user: 'U1' }), client.api.users.info({ user: 'U1' })]);
      await client.api.users.info({ user: 'U1' });
      await client.api.users.info({ user: 'U2' });
      await client.api.chat.postMessage({ channel: 'C1', text: 'hi' });
      await client.api.chat.postMessage({ channel: 'C1', text: 'hi' });
      expect(api.seen.map((request) => request.body)).toEqual(['user=U1', 'user=U2', 'channel=C1&text=hi', 'channel=C1&text=hi']);
    } finally {
      await api.close();
    }
  });

  it('keeps a bounded failure for the time given, so an outage is asked once', async () => {
    const api = await captureServer(() => ({ status: 500, body: 'outage' }));
    try {
      const client = createSlackClient({ token: freshToken(), baseUrl: api.baseUrl, fetch, lookup: { timeoutMs: 2000, retries: 0, failureCacheMs: 60_000 } });
      await expect(client.lookups.auth.test()).rejects.toMatchObject({ statusCode: 500 });
      await expect(client.lookups.auth.test()).rejects.toMatchObject({ statusCode: 500 });
      expect(api.seen).toHaveLength(1);
    } finally {
      await api.close();
    }
  });

  it('forgets an ordinary failure at once', async () => {
    const api = await captureServer((_request, attempt) => (attempt === 1 ? { status: 403, body: 'no' } : { status: 200, body: '{"ok":true}' }));
    try {
      const client = createSlackClient({ token: freshToken(), baseUrl: api.baseUrl, fetch });
      await expect(client.api.auth.test()).rejects.toMatchObject({ statusCode: 403 });
      await new Promise((later) => setTimeout(later, 20));
      await expect(client.api.auth.test()).resolves.toMatchObject({ ok: true });
    } finally {
      await api.close();
    }
  });
});
