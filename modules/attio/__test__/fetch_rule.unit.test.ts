// Every request the client sends goes through the host's fetch, and the one
// rule for what is sent again: a read is sent again after a 429, a server error
// or a lost answer; a write is sent once after a lost answer, a server error or
// a 408 and then said to be one that may have been applied; a 429 and a
// connection never made are the only failures a write is sent again after.
// Each test counts the requests the stand in for Attio received.

import { z } from 'zod';

import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import { AttioAPIClient } from '../api_client';
import { nodeFileBytes } from '../node_stream';

afterEach(() => {
  jest.useRealTimers();
  jest.restoreAllMocks();
});

type Answer = () => Response | Error;

/** A fetch that answers each request in turn with the next answer (the last one again and again), and counts them. */
function scripted(answers: Answer[]): { fetchImpl: typeof fetch; requests: { method: string; url: string }[] } {
  const requests: { method: string; url: string }[] = [];
  const fetchImpl: typeof fetch = async (input, init) => {
    requests.push({ method: init?.method ?? 'GET', url: String(input) });
    // Made fresh each time: a body is read once, and the kit lets the failed ones go.
    const next = answers[Math.min(requests.length, answers.length) - 1]();
    if (next instanceof Error) throw next;
    return next;
  };
  return { fetchImpl, requests };
}

const lostAnswer = (): Error => Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('read ECONNRESET'), { code: 'ECONNRESET' }) });
const neverConnected = (): Error => Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('connect ECONNREFUSED'), { code: 'ECONNREFUSED' }) });
const status = (code: number, headers: Record<string, string> = {}) => (): Response => new Response('{"message":"no"}', { status: code, headers });
const taken = (): Response => new Response(JSON.stringify({ data: [] }), { status: 200 });

const waits: number[] = [];
function clientOver(fetchImpl: typeof fetch): AttioAPIClient {
  return new AttioAPIClient(
    { accessToken: 'token', baseUrl: 'http://attio.test' },
    { fetch: fetchImpl, prepareUpload: nodeFileBytes.prepareUpload, retry: { sleep: async (ms) => void waits.push(ms), random: () => 1, baseDelayMs: 100 } },
  );
}

beforeEach(() => {
  waits.length = 0;
});

interface Call {
  name: string;
  route: string;
  method: string;
  body?: Record<string, unknown>;
}

const reads: Call[] = [
  { name: 'a list of lists (GET)', route: '/v2/lists', method: 'GET' },
  { name: 'a records query (POST, declared a read)', route: '/v2/objects/people/records/query', method: 'POST', body: { limit: 1 } },
  { name: 'an entries query (POST, declared a read)', route: '/v2/lists/sales/entries/query', method: 'POST', body: { limit: 1 } },
  { name: 'a search (POST, declared a read)', route: '/v2/objects/records/search', method: 'POST', body: { query: 'a' } },
];

const writes: Call[] = [
  { name: 'a record create (POST)', route: '/v2/objects/people/records', method: 'POST', body: { data: { values: {} } } },
  { name: 'a record update (PATCH)', route: '/v2/objects/people/records/r-1', method: 'PATCH', body: { data: { values: {} } } },
  { name: 'a record delete (DELETE)', route: '/v2/objects/people/records/r-1', method: 'DELETE' },
  { name: 'a list entry create (POST)', route: '/v2/lists/sales/entries', method: 'POST', body: { data: { parent_record_id: 'r-1', entry_values: {} } } },
  { name: 'a note create (POST)', route: '/v2/notes', method: 'POST', body: { data: {} } },
  { name: 'a webhook create (POST)', route: '/v2/webhooks', method: 'POST', body: { data: {} } },
];

const send = (client: AttioAPIClient, call: Call) => client.fetch({ route: call.route, method: call.method, ...(call.body === undefined ? {} : { body: call.body }) });

describe('the client reaches Attio through the host fetch', () => {
  it('sends a read and a write through the fetch it was given, not the global one', async () => {
    const global = jest.spyOn(globalThis, 'fetch').mockImplementation(async () => {
      throw new Error('the global fetch was used');
    });
    const { fetchImpl, requests } = scripted([taken]);
    const client = clientOver(fetchImpl);
    await send(client, reads[0]);
    await send(client, writes[0]);
    expect(requests.map((request) => `${request.method} ${new URL(request.url).pathname}`)).toEqual(['GET /v2/lists', 'POST /v2/objects/people/records']);
    expect(global).not.toHaveBeenCalled();
  });

  it('downloads a file through it, the redirect to the signed link included', async () => {
    const global = jest.spyOn(globalThis, 'fetch').mockImplementation(async () => {
      throw new Error('the global fetch was used');
    });
    const { fetchImpl, requests } = scripted([() => new Response('bytes', { status: 200, headers: { 'content-type': 'application/pdf' } })]);
    const { contentType } = await clientOver(fetchImpl).downloadFile({ fileId: 'file-1' });
    expect(contentType).toBe('application/pdf');
    expect(requests).toEqual([{ method: 'GET', url: 'http://attio.test/v2/files/file-1/download' }]);
    expect(global).not.toHaveBeenCalled();
  });
});

describe.each(reads)('a read: $name', (call) => {
  it('is sent again after a 429 with Retry-After, and waits as long as it said', async () => {
    const { fetchImpl, requests } = scripted([status(429, { 'Retry-After': '2' }), taken]);
    await send(clientOver(fetchImpl), call);
    expect(requests).toHaveLength(2);
    expect(waits).toEqual([2000]);
  });

  it('is sent again after a 429 without Retry-After', async () => {
    const { fetchImpl, requests } = scripted([status(429), taken]);
    await send(clientOver(fetchImpl), call);
    expect(requests).toHaveLength(2);
    expect(waits).toEqual([100]);
  });

  it('is sent again after a 500', async () => {
    const { fetchImpl, requests } = scripted([status(500), taken]);
    await send(clientOver(fetchImpl), call);
    expect(requests).toHaveLength(2);
  });

  it('is sent again after a lost answer', async () => {
    const { fetchImpl, requests } = scripted([lostAnswer, taken]);
    await send(clientOver(fetchImpl), call);
    expect(requests).toHaveLength(2);
  });

  it('gives up after four tries, with the vendor named', async () => {
    const { fetchImpl, requests } = scripted([status(500)]);
    await expect(send(clientOver(fetchImpl), call)).rejects.toThrow(/HTTP 500 after 4 attempts/);
    expect(requests).toHaveLength(4);
  });

  it('is not sent again after a 408 (a read changes nothing, and Attio does not say to try again)', async () => {
    const { fetchImpl, requests } = scripted([status(408)]);
    await expect(send(clientOver(fetchImpl), call)).rejects.toThrow(/Attio Error: 408/);
    expect(requests).toHaveLength(1);
  });
});

describe.each(writes)('a write: $name', (call) => {
  it('is sent once after a lost answer, and may have applied', async () => {
    const { fetchImpl, requests } = scripted([lostAnswer, taken]);
    const error = await send(clientOver(fetchImpl), call).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(requests).toHaveLength(1);
  });

  it('is sent once after a 500, and may have applied', async () => {
    const { fetchImpl, requests } = scripted([status(500), taken]);
    const error = await send(clientOver(fetchImpl), call).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(error).toHaveProperty('message', expect.stringContaining(`${call.method} ${call.route}: HTTP 500`));
    expect(requests).toHaveLength(1);
  });

  it('is sent once after a 408, and may have applied', async () => {
    const { fetchImpl, requests } = scripted([status(408), taken]);
    const error = await send(clientOver(fetchImpl), call).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(error).toHaveProperty('message', expect.stringContaining('Attio Error: 408'));
    expect(requests).toHaveLength(1);
  });

  it('is sent once after a 501, and may have applied', async () => {
    const { fetchImpl, requests } = scripted([status(501), taken]);
    const error = await send(clientOver(fetchImpl), call).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(requests).toHaveLength(1);
  });

  it('is sent again after a 429, which Attio sends before it acts', async () => {
    const { fetchImpl, requests } = scripted([status(429, { 'Retry-After': '1' }), taken]);
    await send(clientOver(fetchImpl), call);
    expect(requests).toHaveLength(2);
    expect(waits).toEqual([1000]);
  });

  it('is sent again after a connection that was never made, and then is not applied', async () => {
    const { fetchImpl, requests } = scripted([neverConnected]);
    const error = await send(clientOver(fetchImpl), call).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect(requests).toHaveLength(4);
  });

  it('is sent once after a 400, and was not applied', async () => {
    const { fetchImpl, requests } = scripted([status(400)]);
    const error = await send(clientOver(fetchImpl), call).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect(error).toHaveProperty('message', expect.stringContaining('Attio Error: 400'));
    expect(requests).toHaveLength(1);
  });

  it('is sent once when the connection drops while the body of its 200 answer is read, and may have applied', async () => {
    jest.useFakeTimers();
    const dropped = (): Response =>
      new Response(
        new ReadableStream({
          start(controller) {
            controller.enqueue(new TextEncoder().encode('{"data":'));
            controller.error(new Error('socket hang up'));
          },
        }),
        { status: 200 },
      );
    const { fetchImpl, requests } = scripted([dropped]);
    const pending = clientOver(fetchImpl)
      .fetch({ route: call.route, method: call.method, body: call.body ?? {}, responseValidator: z.object({ data: z.array(z.unknown()) }) })
      .catch((e: unknown) => e);
    await jest.advanceTimersByTimeAsync(300_000);
    expect(await pending).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(requests).toHaveLength(1);
  });

  it('is sent once when its answer cannot be read, and may have applied', async () => {
    jest.useFakeTimers();
    const { fetchImpl, requests } = scripted([() => new Response(JSON.stringify({ data: 1 }), { status: 200 })]);
    const pending = clientOver(fetchImpl)
      .fetch({ route: call.route, method: call.method, body: call.body ?? {}, responseValidator: z.object({ data: z.string() }) })
      .catch((e: unknown) => e);
    await jest.advanceTimersByTimeAsync(300_000);
    expect(await pending).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(requests).toHaveLength(1);
  });
});

describe('a file upload, which is a write with a form for its body', () => {
  const upload = (client: AttioAPIClient) => client.uploadFile({ file: new Blob(['bytes']), fileName: 'report.pdf', objectSlug: 'people', recordId: 'r-1' });
  const stored = (): Response =>
    new Response(JSON.stringify({ data: { id: { workspace_id: 'w', file_id: 'f-1' }, name: 'report.pdf', content_type: null, content_size: null } }), { status: 200 });

  it('is sent once after a lost answer, and may have applied', async () => {
    const { fetchImpl, requests } = scripted([lostAnswer, stored]);
    expect(await upload(clientOver(fetchImpl)).catch((e: unknown) => e)).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(requests).toHaveLength(1);
  });

  it('is sent once after a 500 and after a 408, and may have applied', async () => {
    for (const code of [500, 408]) {
      const { fetchImpl, requests } = scripted([status(code), stored]);
      expect(await upload(clientOver(fetchImpl)).catch((e: unknown) => e)).toBeInstanceOf(WriteMayHaveAppliedError);
      expect(requests).toHaveLength(1);
    }
  });

  it('is sent again under a new name after a name conflict, which Attio refuses before it acts', async () => {
    const conflict = (): Response =>
      new Response(JSON.stringify({ status_code: 409, type: 'invalid_request_error', code: 'uniqueness_conflict', message: 'There is already a file with name "report.pdf".' }), { status: 409 });
    const listing = (): Response => new Response(JSON.stringify({ data: [{ file_type: 'file', id: { workspace_id: 'w', file_id: 'e-1' }, name: 'report.pdf' }], pagination: { next_cursor: null } }), { status: 200 });
    const { fetchImpl, requests } = scripted([conflict, listing, stored]);
    await upload(clientOver(fetchImpl));
    expect(requests.map((request) => request.method)).toEqual(['POST', 'GET', 'POST']);
  });
});

describe('a file download, which is a read', () => {
  it('is sent again after a 500 and after a lost answer', async () => {
    for (const first of [status(500), lostAnswer]) {
      const { fetchImpl, requests } = scripted([first, () => new Response('bytes', { status: 200 })]);
      await clientOver(fetchImpl).downloadFile({ fileId: 'file-1' });
      expect(requests).toHaveLength(2);
    }
  });

  it('keeps its own words around the kit\'s when it gives up after a 500', async () => {
    const { fetchImpl } = scripted([status(500)]);
    await expect(clientOver(fetchImpl).downloadFile({ fileId: 'file-1' })).rejects.toThrow(/^Attio file download failed: GET \/v2\/files\/file-1\/download — .*HTTP 500 after 4 attempts/);
  });

  it('says so when Attio refuses it, with the old text', async () => {
    const { fetchImpl } = scripted([status(404)]);
    await expect(clientOver(fetchImpl).downloadFile({ fileId: 'file-1' })).rejects.toThrow('Attio file download failed: GET /v2/files/file-1/download → 404');
  });
});

describe('the client\'s own retry, for what the transport does not send again', () => {
  it('sends a read Attio answered with a 501 five times, waiting 1, 5, 25 and 125 seconds between', async () => {
    jest.useFakeTimers();
    const { fetchImpl, requests } = scripted([status(501)]);
    const pending = clientOver(fetchImpl)
      .fetch({ route: '/v2/lists', method: 'GET' })
      .catch((e: unknown) => e);
    const counts: number[] = [];
    for (const wait of [0, 999, 1, 4999, 1, 24_999, 1, 124_999, 1]) {
      await jest.advanceTimersByTimeAsync(wait);
      counts.push(requests.length);
    }
    expect(counts).toEqual([1, 1, 2, 2, 3, 3, 4, 4, 5]);
    expect(await pending).toHaveProperty('message', expect.stringContaining('Attio Error: 501'));
  });

  it('sends a write again with its refused field taken out, once the wait is over, and no other write', async () => {
    jest.useFakeTimers();
    const bodies: unknown[] = [];
    const fetchImpl: typeof fetch = async (_input, init) => {
      bodies.push(typeof init?.body === 'string' ? JSON.parse(init.body) : init?.body);
      return bodies.length === 1 ? status(400)() : taken();
    };
    const refused: { data: { values: Record<string, number> } } = { data: { values: { bad: 1, good: 2 } } };
    const pending = clientOver(fetchImpl).fetch({
      route: '/v2/objects/people/records',
      method: 'POST',
      body: refused,
      customRetryHandler: async () => ({ shouldRetry: true, newBody: { data: { values: { good: 2 } } } }),
    });
    await jest.advanceTimersByTimeAsync(1000);
    await pending;
    expect(bodies).toEqual([{ data: { values: { bad: 1, good: 2 } } }, { data: { values: { good: 2 } } }]);
  });
});
