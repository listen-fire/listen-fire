// The module's own client of the streamable HTTP transport, against servers
// written here to answer in each way a server may: JSON or an event stream, with
// or without a session, and badly. The SDK-built fake (fake_server.ts) covers
// the well-behaved server in adapter.unit.test.ts and backoff.unit.test.ts.

import { createServer, type IncomingMessage, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';

import { MAX_TOOL_PAGES, MAX_TOOLS, McpConnection, TOKEN_CREDENTIAL, addressOf } from '../client';
import { MCP_MAX_ANSWER_BYTES, MCP_MAX_EVENT_BYTES, McpHttpClient, McpHttpError } from '../mcp_http';
import { ComponentHeaders, ComponentResponse, ComponentTextDecoder, type LiveRest } from '@listen-fire/module-kit/component/web';

import { startFakeMcpServer } from './fake_server';

interface Seen {
  method: string;
  headers: IncomingMessage['headers'];
  body: { id?: number; method?: string; params?: Record<string, unknown> } | undefined;
}

type Reply = (res: ServerResponse, seen: Seen) => void;

interface Scripted {
  url: string;
  seen: Seen[];
  /** What each JSON-RPC method gets; `*` answers any other. */
  replies: Record<string, Reply>;
  close(): Promise<void>;
}

const PROTOCOL = '2025-11-25';

function json(res: ServerResponse, body: unknown, headers: Record<string, string> = {}): void {
  res.writeHead(200, { 'content-type': 'application/json', ...headers });
  res.end(JSON.stringify(body));
}

function result(seen: Seen, value: unknown): { jsonrpc: '2.0'; id: number | undefined; result: unknown } {
  return { jsonrpc: '2.0', id: seen.body?.id, result: value };
}

const INITIALIZED = { protocolVersion: PROTOCOL, capabilities: {}, serverInfo: { name: 'raw', version: '1' } };
const TOOLS = [{ name: 'one', inputSchema: { type: 'object' } }];

async function scripted(): Promise<Scripted> {
  const fake: Scripted = {
    url: '',
    seen: [],
    replies: {
      initialize: (res, seen) => json(res, result(seen, INITIALIZED)),
      'notifications/initialized': (res) => void res.writeHead(202).end(),
      'tools/list': (res, seen) => json(res, result(seen, { tools: TOOLS })),
      'tools/call': (res, seen) => json(res, result(seen, { content: [{ type: 'text', text: 'done' }] })),
    },
    close: () => new Promise((done) => (http.closeAllConnections(), http.close(() => done()))),
  };
  const http = createServer((req, res) => {
    void (async () => {
      let raw = '';
      for await (const chunk of req) raw += chunk;
      const seen: Seen = { method: req.method ?? '', headers: req.headers, body: raw === '' ? undefined : JSON.parse(raw) };
      fake.seen.push(seen);
      const reply = fake.replies[seen.body?.method ?? ''] ?? fake.replies['*'];
      if (reply === undefined) return void res.writeHead(500).end('no reply scripted');
      reply(res, seen);
    })();
  });
  await new Promise<void>((done) => http.listen(0, '127.0.0.1', done));
  fake.url = `http://127.0.0.1:${(http.address() as AddressInfo).port}/mcp`;
  return fake;
}

function stream(res: ServerResponse, chunks: Array<string | Buffer>, options: { end?: boolean; headers?: Record<string, string> } = {}): void {
  res.writeHead(200, { 'content-type': 'text/event-stream', ...options.headers });
  for (const chunk of chunks) res.write(chunk);
  if (options.end !== false) res.end();
}

const event = (message: unknown): string => `event: message\ndata: ${JSON.stringify(message)}\n\n`;

describe('the MCP client over fetch', () => {
  let server: Scripted;
  beforeEach(async () => {
    server = await scripted();
  });
  afterEach(() => server.close());

  const client = (options: { timeoutMs?: number; maxAnswerBytes?: number; fetch?: typeof fetch } = {}): McpHttpClient =>
    new McpHttpClient({ url: server.url, headers: { authorization: 'Bearer t0k' }, fetch: options.fetch ?? fetch, ...options });

  const sent = (method: string): Seen[] => server.seen.filter((s) => s.body?.method === method);

  describe('what it sends', () => {
    it('opens with initialize, then the initialized notification, then the request, each with the sign-in', async () => {
      const connected = client();
      await connected.connect();
      await connected.listTools();
      expect(server.seen.map((s) => s.body?.method)).toEqual(['initialize', 'notifications/initialized', 'tools/list']);
      const [init, notified, list] = server.seen;
      expect(init?.method).toBe('POST');
      expect(init?.body).toMatchObject({ jsonrpc: '2.0', id: expect.any(Number), params: { protocolVersion: PROTOCOL, capabilities: {}, clientInfo: { name: 'listen-fire', version: '1' } } });
      expect(init?.headers['content-type']).toBe('application/json');
      expect(init?.headers.accept).toBe('application/json, text/event-stream');
      expect(init?.headers['mcp-protocol-version']).toBeUndefined();
      expect(notified?.body).toEqual({ jsonrpc: '2.0', method: 'notifications/initialized' });
      expect(notified?.headers['mcp-protocol-version']).toBe(PROTOCOL);
      expect(list?.headers['mcp-protocol-version']).toBe(PROTOCOL);
      for (const s of server.seen) expect(s.headers.authorization).toBe('Bearer t0k');
    });

    it('sends the connection’s sign-in under the header it names, as written', async () => {
      const connected = new McpHttpClient({ url: server.url, headers: { 'x-api-key': 'k-1' }, fetch });
      await connected.connect();
      expect(server.seen.map((s) => s.headers['x-api-key'])).toEqual(['k-1', 'k-1']);
    });

    it('asks for each page of the tool list with the cursor the last one gave', async () => {
      server.replies['tools/list'] = (res, seen) => {
        const cursor = seen.body?.params?.cursor;
        json(res, result(seen, cursor === undefined ? { tools: TOOLS, nextCursor: 'p2' } : { tools: [{ name: 'two', inputSchema: {} }] }));
      };
      const connected = client();
      await connected.connect();
      const first = await connected.listTools();
      expect(first.nextCursor).toBe('p2');
      const second = await connected.listTools('p2');
      expect(second.tools.map((t) => t.name)).toEqual(['two']);
      expect(second.nextCursor).toBeUndefined();
      expect(sent('tools/list').map((s) => s.body?.params)).toEqual([{}, { cursor: 'p2' }]);
    });

    it('calls a tool with its name and arguments, and answers what the server sent', async () => {
      const connected = client();
      await connected.connect();
      const answer = await connected.callTool('one', { a: 1 });
      expect(answer).toEqual({ content: [{ type: 'text', text: 'done' }] });
      expect(sent('tools/call')[0]?.body?.params).toEqual({ name: 'one', arguments: { a: 1 } });
    });

    it('sends a header name as one entry whatever its case; the caller’s beats the session and the protocol version, the client’s own content type and accept beat the caller’s', async () => {
      const sentHeaders: Array<Record<string, string>> = [];
      const given: typeof fetch = async (_input, init) => {
        const raw: Record<string, string> = {};
        if (init?.headers !== undefined && !Array.isArray(init.headers) && !(init.headers instanceof Headers)) Object.assign(raw, init.headers);
        sentHeaders.push(raw);
        const names = Object.keys(raw).map((n) => n.toLowerCase());
        expect(new Set(names).size).toBe(names.length);
        const message: { id?: number; method: string } = JSON.parse(String(init?.body));
        if (message.id === undefined) return new Response(null, { status: 202 });
        return new Response(JSON.stringify({ jsonrpc: '2.0', id: message.id, result: INITIALIZED }), { headers: { 'content-type': 'application/json', 'mcp-session-id': 'sess-1' } });
      };
      const connected = new McpHttpClient({
        url: server.url,
        headers: { 'Mcp-Session-Id': 'mine', 'MCP-Protocol-Version': 'old', Accept: 'text/plain', 'Content-Type': 'text/plain', Authorization: 'Bearer t0k' },
        fetch: given,
      });
      await connected.connect();
      const later = sentHeaders[1];
      expect(later).toMatchObject({ 'mcp-session-id': 'mine', 'mcp-protocol-version': 'old', accept: 'application/json, text/event-stream', 'content-type': 'application/json', authorization: 'Bearer t0k' });
    });

    it('sends every request through the fetch it is given, never the global one', async () => {
      const methods: string[] = [];
      const given: typeof fetch = async (_input, init) => {
        const message: { id?: number; method: string } = JSON.parse(String(init?.body));
        methods.push(message.method);
        if (message.id === undefined) return new Response(null, { status: 202 });
        const answer = message.method === 'initialize' ? INITIALIZED : { content: [] };
        return new Response(JSON.stringify({ jsonrpc: '2.0', id: message.id, result: answer }), { headers: { 'content-type': 'application/json' } });
      };
      const global = jest.spyOn(globalThis, 'fetch');
      try {
        const connected = client({ fetch: given });
        await connected.connect();
        await connected.callTool('one', {});
        expect(methods).toEqual(['initialize', 'notifications/initialized', 'tools/call']);
        expect(global).not.toHaveBeenCalled();
        expect(server.seen).toEqual([]);
      } finally {
        global.mockRestore();
      }
    });
  });

  describe('a session', () => {
    it('sends the id the server set on every later request, and sends no DELETE when it closes, as the SDK did not', async () => {
      server.replies.initialize = (res, seen) => json(res, result(seen, INITIALIZED), { 'mcp-session-id': 'sess-1' });
      const connected = client();
      await connected.connect();
      await connected.listTools();
      await connected.callTool('one', {});
      await connected.close();
      expect(server.seen[0]?.headers['mcp-session-id']).toBeUndefined();
      for (const s of server.seen.slice(1)) expect(s.headers['mcp-session-id']).toBe('sess-1');
      expect(server.seen.map((s) => s.method)).toEqual(['POST', 'POST', 'POST', 'POST']);
    });

    it('fails a request the server answers 404 for a known session, once, saying the session is gone', async () => {
      server.replies.initialize = (res, seen) => json(res, result(seen, INITIALIZED), { 'mcp-session-id': 'sess-1' });
      server.replies['tools/list'] = (res) => void res.writeHead(404, { 'content-type': 'text/plain' }).end('Session not found');
      const connected = client();
      await connected.connect();
      const error = await connected.listTools().catch((e: unknown) => e);
      expect(error).toBeInstanceOf(McpHttpError);
      expect((error as McpHttpError).status).toBe(404);
      expect((error as Error).message).toBe('HTTP 404 from the server (the session sess-1 is unknown to it): Session not found');
      expect(sent('initialize')).toHaveLength(1);
      expect(sent('tools/list')).toHaveLength(1);
    });
  });

  describe('an answer as an event stream', () => {
    it('reads one event', async () => {
      server.replies['tools/list'] = (res, seen) => stream(res, [event(result(seen, { tools: TOOLS }))]);
      const connected = client();
      await connected.connect();
      expect((await connected.listTools()).tools.map((t) => t.name)).toEqual(['one']);
    });

    it('reads several events, taking the answer that comes last and leaving the notifications before it', async () => {
      server.replies['tools/call'] = (res, seen) =>
        stream(res, [
          event({ jsonrpc: '2.0', method: 'notifications/progress', params: { progress: 1 } }),
          event({ jsonrpc: '2.0', id: 99, method: 'ping' }),
          event(result(seen, { content: [{ type: 'text', text: 'last' }] })),
        ]);
      const connected = client();
      await connected.connect();
      expect(await connected.callTool('one', {})).toEqual({ content: [{ type: 'text', text: 'last' }] });
    });

    it('reads a comment line, a data field over several lines, CRLF line ends and a field with no space after the colon', async () => {
      server.replies['tools/list'] = (res, seen) => {
        const text = JSON.stringify(result(seen, { tools: TOOLS }), null, 1).split('\n');
        stream(res, [': keep-alive\r\n\r\n', 'id: 7\r\nretry: 100\r\n', ...text.map((line, i) => `${i === 0 ? 'data:' : 'data: '}${i === 0 ? line : line}\r\n`), '\r\n']);
      };
      const connected = client();
      await connected.connect();
      expect((await connected.listTools()).tools.map((t) => t.name)).toEqual(['one']);
    });

    it('reads an answer split across the chunks the server wrote', async () => {
      server.replies['tools/list'] = (res, seen) => {
        const whole = event(result(seen, { tools: TOOLS }));
        stream(res, [whole.slice(0, 11), whole.slice(11, 30), whole.slice(30)]);
      };
      const connected = client();
      await connected.connect();
      expect((await connected.listTools()).tools).toHaveLength(1);
    });

    it('skips an event with no data (a priming event, a keep-alive) and reads on to the answer', async () => {
      server.replies['tools/list'] = (res, seen) =>
        stream(res, ['id: 0\ndata:\n\n', ': hello\n\n', 'event: message\nid: 1\ndata:\n\n', event(result(seen, { tools: TOOLS }))]);
      const connected = client();
      await connected.connect();
      expect((await connected.listTools()).tools.map((t) => t.name)).toEqual(['one']);
    });

    it('reads a lone CR as a line end, also when it is the last character of a chunk', async () => {
      server.replies['tools/list'] = (res, seen) => {
        const data = JSON.stringify(result(seen, { tools: TOOLS }));
        stream(res, [`data: ${data}\r`, '\r: done\n']);
      };
      const connected = client();
      await connected.connect();
      expect((await connected.listTools()).tools).toHaveLength(1);
    });

    it('reads a character whose bytes are split across two chunks', async () => {
      server.replies['tools/list'] = (res, seen) => {
        const bytes = Buffer.from(event(result(seen, { tools: [{ name: 'caf\u00e9\u20ac', inputSchema: {} }] })));
        const cut = bytes.indexOf(0xe2) + 1;
        stream(res, [bytes.subarray(0, cut), bytes.subarray(cut)]);
      };
      const connected = client();
      await connected.connect();
      expect((await connected.listTools()).tools.map((t) => t.name)).toEqual(['caf\u00e9\u20ac']);
    });

    it('never takes a request from the server for the answer: one it does not speak fails the request by name at once, even with the id of the request it answers', async () => {
      server.replies['tools/list'] = (res, seen) =>
        stream(res, [event({ jsonrpc: '2.0', id: seen.body?.id, method: 'sampling/createMessage', params: {} }), event(result(seen, { tools: TOOLS }))], { end: false });
      const connected = client({ timeoutMs: 5000 });
      await connected.connect();
      await expect(connected.listTools()).rejects.toThrow('the server asked this client for sampling/createMessage while answering tools/list, which this module does not speak');
    });

    it('fails by name on a request from the server inside a JSON answer too', async () => {
      server.replies['tools/list'] = (res, seen) => json(res, [{ jsonrpc: '2.0', id: 'e1', method: 'elicitation/create', params: {} }, result(seen, { tools: TOOLS })]);
      const connected = client();
      await connected.connect();
      await expect(connected.listTools()).rejects.toThrow('the server asked this client for elicitation/create while answering tools/list, which this module does not speak');
    });

    it('reads one very long line sent a byte at a time without rescanning it for every byte', async () => {
      const text = `: ${'x'.repeat(100_000)}\n\n${event({ jsonrpc: '2.0', id: 2, result: { tools: TOOLS } })}`;
      const bytes = new TextEncoder().encode(text);
      let at = 0;
      const slow: typeof fetch = async (_input, init) => {
        const message: { id?: number; method: string } = JSON.parse(String(init?.body));
        if (message.id === undefined) return new Response(null, { status: 202 });
        if (message.method === 'initialize') return new Response(JSON.stringify({ jsonrpc: '2.0', id: message.id, result: INITIALIZED }), { headers: { 'content-type': 'application/json' } });
        const body = new ReadableStream<Uint8Array>({
          pull(controller) {
            if (at >= bytes.length) return controller.close();
            controller.enqueue(bytes.subarray(at, at + 1));
            at += 1;
          },
        });
        return new Response(body, { headers: { 'content-type': 'text/event-stream' } });
      };
      const connected = client({ fetch: slow });
      await connected.connect();
      const started = Date.now();
      expect((await connected.listTools()).tools).toHaveLength(1);
      // A rescan of the whole buffer per byte takes about ten seconds here; a scan from where the last one stopped, well under one.
      expect(Date.now() - started).toBeLessThan(3000);
    });

    it('stops reading once the answer is in, though the server keeps the stream open', async () => {
      server.replies['tools/list'] = (res, seen) => stream(res, [event(result(seen, { tools: TOOLS }))], { end: false });
      const connected = client({ timeoutMs: 5000 });
      await connected.connect();
      expect((await connected.listTools()).tools).toHaveLength(1);
    });

    it('reads a stream from the reference SDK server, through a connection', async () => {
      const fake = await startFakeMcpServer({ kind: 'issues', token: 't0k', stream: true });
      try {
        const connection = new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: fake.url, token: 't0k' }), fetch);
        expect((await connection.listTools()).map((t) => t.name)).toEqual(['search_issues', 'create_issue']);
        const { result } = await connection.call('search_issues', { query: 'slow' });
        expect(result.structuredContent).toMatchObject({ count: 1 });
      } finally {
        await fake.close();
      }
    });
  });

  describe('bounds on what a server may send', () => {
    it('refuses an answer larger than the most it holds, saying so and how large it was allowed to be', async () => {
      server.replies['tools/list'] = (res, seen) => json(res, result(seen, { tools: [{ name: 'x'.repeat(5000), inputSchema: {} }] }));
      const connected = client({ maxAnswerBytes: 1000 });
      await connected.connect();
      await expect(connected.listTools()).rejects.toThrow('the server’s answer is larger than the 1000 bytes this client reads');
    });

    it('refuses an event stream that grows past the most it holds, though no answer has come', async () => {
      server.replies['tools/list'] = (res) => stream(res, [`: ${'x'.repeat(600)}\n\n`, `: ${'x'.repeat(600)}\n\n`], { end: false });
      const connected = client({ maxAnswerBytes: 1000 });
      await connected.connect();
      await expect(connected.listTools()).rejects.toThrow('the server’s answer is larger than the 1000 bytes this client reads');
    });

    it('stops an event stream that never ends at the time limit, saying it was the time', async () => {
      server.replies['tools/list'] = (res) => stream(res, [': still working\n\n'], { end: false });
      const connected = client({ timeoutMs: 80 });
      await connected.connect();
      await expect(connected.listTools()).rejects.toThrow('the server did not answer tools/list within 80 ms');
    });

    it('says that a stream must end after the result when no answer had come by the time limit, as a fetch that answers only a whole body leaves it', async () => {
      const deaf: typeof fetch = () => new Promise<Response>(() => undefined);
      const connected = client({ timeoutMs: 80, fetch: deaf });
      await expect(connected.connect()).rejects.toThrow('the server did not answer initialize within 80 ms; a server that answers with an event stream must end the stream after the result');
    });

    it('does not say so when the answer had come and only its stream stayed open', async () => {
      server.replies['tools/list'] = (res) => stream(res, [': still working\n\n'], { end: false });
      const connected = client({ timeoutMs: 80 });
      await connected.connect();
      await expect(connected.listTools()).rejects.not.toThrow('must end the stream');
    });

    it('stops a server that sends nothing at all at the time limit', async () => {
      server.replies['tools/list'] = () => undefined;
      const connected = client({ timeoutMs: 80 });
      await connected.connect();
      await expect(connected.listTools()).rejects.toThrow('the server did not answer tools/list within 80 ms');
    });

    it('stops at the time limit even when the fetch it is given ignores the abort signal', async () => {
      const deaf: typeof fetch = () => new Promise<Response>(() => undefined);
      const connected = client({ timeoutMs: 80, fetch: deaf });
      await expect(connected.connect()).rejects.toThrow('the server did not answer initialize within 80 ms');
    });
  });

  describe('a server that does not behave', () => {
    it('turns a JSON-RPC error into an error with the server’s code and words', async () => {
      server.replies['tools/call'] = (res, seen) => json(res, { jsonrpc: '2.0', id: seen.body?.id, error: { code: -32602, message: 'Unknown tool: one' } });
      const connected = client();
      await connected.connect();
      await expect(connected.callTool('one', {})).rejects.toThrow('MCP error -32602: Unknown tool: one');
    });

    it('refuses an answer to another request', async () => {
      server.replies['tools/list'] = (res) => json(res, { jsonrpc: '2.0', id: 12345, result: { tools: TOOLS } });
      const connected = client();
      await connected.connect();
      await expect(connected.listTools()).rejects.toThrow(/the server answered request 12345, not tools\/list \(request \d+\)/);
    });

    it('refuses an event stream that ends with no answer', async () => {
      server.replies['tools/list'] = (res) => stream(res, [event({ jsonrpc: '2.0', method: 'notifications/progress', params: {} })]);
      const connected = client();
      await connected.connect();
      await expect(connected.listTools()).rejects.toThrow('the server ended its event stream without answering tools/list');
    });

    it('skips an event whose data is not JSON and reads on to the answer', async () => {
      server.replies['tools/list'] = (res, seen) => stream(res, ['data: not json\n\n', event(result(seen, { tools: TOOLS }))]);
      const connected = client();
      await connected.connect();
      expect((await connected.listTools()).tools).toHaveLength(1);
    });

    it('says the stream ended with no answer when all it sent was events that are not JSON', async () => {
      server.replies['tools/list'] = (res) => stream(res, ['data: not json\n\n']);
      const connected = client();
      await connected.connect();
      await expect(connected.listTools()).rejects.toThrow('the server ended its event stream without answering tools/list');
    });

    it('drops a final event that has no blank line after it, saying the stream ended with no answer', async () => {
      server.replies['tools/list'] = (res, seen) => stream(res, [`event: message\ndata: ${JSON.stringify(result(seen, { tools: TOOLS }))}\n`]);
      const connected = client();
      await connected.connect();
      await expect(connected.listTools()).rejects.toThrow('the server ended its event stream without answering tools/list');
    });

    it('refuses a status that is not a success, with the first of what the server said', async () => {
      server.replies['tools/list'] = (res) => void res.writeHead(500, { 'content-type': 'text/plain' }).end('boom '.repeat(200));
      const connected = client();
      await connected.connect();
      const error = (await connected.listTools().catch((e: unknown) => e)) as McpHttpError;
      expect(error).toBeInstanceOf(McpHttpError);
      expect(error.status).toBe(500);
      expect(error.message).toMatch(/^HTTP 500 from the server: boom boom/);
      expect(error.message.length).toBeLessThan(400);
    });

    it('refuses a 200 whose body is not JSON', async () => {
      server.replies['tools/list'] = (res) => void res.writeHead(200, { 'content-type': 'application/json' }).end('<html>login</html>');
      const connected = client();
      await connected.connect();
      await expect(connected.listTools()).rejects.toThrow('the server’s answer is not JSON: <html>login</html>');
    });

    it('refuses a 200 of a kind it does not read', async () => {
      server.replies['tools/list'] = (res) => void res.writeHead(200, { 'content-type': 'text/html' }).end('<html>login</html>');
      const connected = client();
      await connected.connect();
      await expect(connected.listTools()).rejects.toThrow('the server answered with text/html, not JSON or an event stream');
    });

    it('refuses an answer that is not a JSON-RPC response', async () => {
      server.replies['tools/list'] = (res) => json(res, { hello: 'there' });
      const connected = client();
      await connected.connect();
      await expect(connected.listTools()).rejects.toThrow('the server’s answer is not a JSON-RPC response');
    });

    it('refuses a tool list that is not a list of tools', async () => {
      server.replies['tools/list'] = (res, seen) => json(res, result(seen, { tools: 'many' }));
      const connected = client();
      await connected.connect();
      await expect(connected.listTools()).rejects.toThrow('the server’s tools/list answer has no list of tools');
    });

    it('refuses an initialize answer naming a protocol version it does not speak', async () => {
      server.replies.initialize = (res, seen) => json(res, result(seen, { ...INITIALIZED, protocolVersion: '1999-01-01' }));
      await expect(client().connect()).rejects.toThrow('the server’s protocol version is not supported: 1999-01-01');
    });

    it('refuses an initialize answer with no protocol version', async () => {
      server.replies.initialize = (res, seen) => json(res, result(seen, { capabilities: {} }));
      await expect(client().connect()).rejects.toThrow('the server’s initialize answer names no protocol version');
    });

    it('refuses a tool call answer whose content is not a list of parts', async () => {
      server.replies['tools/call'] = (res, seen) => json(res, result(seen, { content: 'done' }));
      const connected = client();
      await connected.connect();
      await expect(connected.callTool('one', {})).rejects.toThrow('the server’s tools/call answer has a content that is not a list of parts');
    });

    it('refuses a tool call answer whose content holds something that is not a part', async () => {
      server.replies['tools/call'] = (res, seen) => json(res, result(seen, { content: [{ type: 'text', text: 'a' }, 'b'] }));
      const connected = client();
      await connected.connect();
      await expect(connected.callTool('one', {})).rejects.toThrow('the server’s tools/call answer has a content that is not a list of parts');
    });

    it('refuses a tool call answer whose isError is not true or false', async () => {
      server.replies['tools/call'] = (res, seen) => json(res, result(seen, { content: [], isError: 'yes' }));
      const connected = client();
      await connected.connect();
      await expect(connected.callTool('one', {})).rejects.toThrow('the server’s tools/call answer has an isError that is not true or false');
    });

    it('keeps the structured content and isError of a well formed tool call answer', async () => {
      server.replies['tools/call'] = (res, seen) => json(res, result(seen, { content: [], structuredContent: { n: 1 }, isError: false }));
      const connected = client();
      await connected.connect();
      expect(await connected.callTool('one', {})).toEqual({ content: [], structuredContent: { n: 1 }, isError: false });
    });

    it('refuses a tool call answer that is not an object', async () => {
      server.replies['tools/call'] = (res, seen) => json(res, result(seen, 'ok'));
      const connected = client();
      await connected.connect();
      await expect(connected.callTool('one', {})).rejects.toThrow('the server’s tools/call answer is not an object');
    });
  });

  describe('a redirect', () => {
    it('is followed within the origin, with the request kept (307), and not otherwise', async () => {
      server.replies['tools/list'] = (res, seen) => (server.seen.filter((s) => s.body?.method === 'tools/list').length === 1 ? void res.writeHead(307, { location: '/moved' }).end() : json(res, result(seen, { tools: TOOLS })));
      const connected = client();
      await connected.connect();
      expect((await connected.listTools()).tools).toHaveLength(1);
      expect(server.seen.filter((s) => s.body?.method === 'tools/list')).toHaveLength(2);
    });

    it('is refused when it leaves the origin, naming where, so the sign-in is not sent there', async () => {
      server.replies['tools/list'] = (res) => void res.writeHead(307, { location: 'http://127.0.0.2:1/mcp?x=secret' }).end();
      const connected = client();
      await connected.connect();
      await expect(connected.listTools()).rejects.toThrow('HTTP 307 from the server (redirect to http://127.0.0.2:1/mcp not followed)');
    });
  });

  it('keeps a refused sign-in distinct, with the status', async () => {
    server.replies.initialize = (res) => void res.writeHead(401, { 'content-type': 'application/json' }).end('{"error":"invalid_token"}');
    const error = (await client().connect().catch((e: unknown) => e)) as McpHttpError;
    expect(error).toBeInstanceOf(McpHttpError);
    expect(error.status).toBe(401);
  });
});

describe('a connection over a server that streams', () => {
  it('passes its limits to the client', async () => {
    const server = await scripted();
    try {
      server.replies['tools/list'] = (res) => stream(res, [': still working\n\n'], { end: false });
      const connection = new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: server.url, token: 't' }), fetch, { timeoutMs: 80 });
      await expect(connection.listTools()).rejects.toThrow(`MCP server ${new URL(server.url).origin}: the server did not answer tools/list within 80 ms`);
    } finally {
      await server.close();
    }
  });
});

describe('a connection listing the tools of a server that pages without end', () => {
  const connectionOf = (url: string): McpConnection => new McpConnection(addressOf(TOKEN_CREDENTIAL, { url, token: 't' }), fetch);

  it('fails after the most pages it reads', async () => {
    const server = await scripted();
    try {
      server.replies['tools/list'] = (res, seen) => json(res, result(seen, { tools: [{ name: `t${seen.body?.id}`, inputSchema: {} }], nextCursor: `c${seen.body?.id}` }));
      await expect(connectionOf(server.url).listTools()).rejects.toThrow(`the server listed more than ${MAX_TOOL_PAGES} pages of tools`);
      expect(server.seen.filter((s) => s.body?.method === 'tools/list')).toHaveLength(MAX_TOOL_PAGES);
    } finally {
      await server.close();
    }
  });

  it('fails when the pages together hold more tools than it keeps', async () => {
    const server = await scripted();
    try {
      const page = (from: number): unknown[] => Array.from({ length: MAX_TOOLS / 2 + 1 }, (_, i) => ({ name: `t${from + i}`, inputSchema: {} }));
      server.replies['tools/list'] = (res, seen) =>
        json(res, result(seen, seen.body?.params?.cursor === undefined ? { tools: page(0), nextCursor: 'two' } : { tools: page(MAX_TOOLS), nextCursor: undefined }));
      await expect(connectionOf(server.url).listTools()).rejects.toThrow(`the server listed more than ${MAX_TOOLS} tools`);
    } finally {
      await server.close();
    }
  });

  it('fails at once when the server gives a page cursor it already gave', async () => {
    const server = await scripted();
    try {
      server.replies['tools/list'] = (res, seen) => json(res, result(seen, { tools: TOOLS, nextCursor: 'same' }));
      await expect(connectionOf(server.url).listTools()).rejects.toThrow('the server repeated a page cursor');
      expect(server.seen.filter((s) => s.body?.method === 'tools/list')).toHaveLength(2);
    } finally {
      await server.close();
    }
  });
});

describe('the MCP client in a component, over the fetch a component has', () => {
  // A component's globals: its TextDecoder decodes a whole input only, and it
  // has no Headers and no AbortController. Its fetch answers a body as an async
  // iterable of chunks with no reader, the part past the first chunk arriving
  // as the client reads it.
  const saved = { TextDecoder: globalThis.TextDecoder, Headers: globalThis.Headers, AbortController: globalThis.AbortController };
  beforeEach(() => {
    Reflect.set(globalThis, 'TextDecoder', ComponentTextDecoder);
    Reflect.deleteProperty(globalThis, 'Headers');
    Reflect.deleteProperty(globalThis, 'AbortController');
  });
  afterEach(() => {
    for (const [name, value] of Object.entries(saved)) Reflect.set(globalThis, name, value);
  });

  const encode = (text: string): Uint8Array => new Uint8Array(Buffer.from(text));

  function answered(url: string, contentType: string, chunks: Uint8Array[], headers: Array<[string, string]> = []): ComponentResponse {
    const [first, ...rest] = chunks;
    const live: LiveRest = { pull: async () => rest.shift(), finish: () => undefined, abandon: () => undefined };
    return new ComponentResponse(url, 200, new ComponentHeaders([['content-type', contentType], ...headers]), first ?? new Uint8Array(), live);
  }

  function componentServer(reply: (message: { id: number; method: string }) => ComponentResponse | undefined): { fetch: typeof fetch; sent: Array<Record<string, string>> } {
    const sent: Array<Record<string, string>> = [];
    const componentFetch = async (input: string, init: { headers?: Record<string, string>; body?: string }): Promise<ComponentResponse> => {
      sent.push({ ...init.headers });
      const message: { id?: number; method: string } = JSON.parse(String(init.body));
      if (message.id === undefined) return new ComponentResponse(input, 202, new ComponentHeaders([]), new Uint8Array());
      const given = reply({ id: message.id, method: message.method });
      if (given !== undefined) return given;
      return answered(input, 'application/json', [encode(JSON.stringify({ jsonrpc: '2.0', id: message.id, result: INITIALIZED }))], [['mcp-session-id', 'sess-c']]);
    };
    return { fetch: (...args) => Reflect.apply(componentFetch, undefined, args), sent };
  }

  it('reads an event stream whose chunks split an event and a character, and a JSON answer in chunks', async () => {
    const url = 'https://mcp.example/mcp';
    const { fetch: given, sent } = componentServer(({ id, method }) => {
      if (method === 'tools/list') {
        const bytes = encode(`: hi\n\nevent: message\ndata: ${JSON.stringify({ jsonrpc: '2.0', method: 'notifications/progress', params: {} })}\n\n${event({ jsonrpc: '2.0', id, result: { tools: [{ name: 'caf\u00e9\u20ac', inputSchema: {} }] } })}`);
        const cut = bytes.indexOf(0xe2) + 1;
        return answered(url, 'text/event-stream', [bytes.subarray(0, 9), bytes.subarray(9, cut), bytes.subarray(cut)]);
      }
      if (method === 'tools/call') {
        const bytes = encode(JSON.stringify({ jsonrpc: '2.0', id, result: { content: [{ type: 'text', text: 'na\u00efve' }] } }));
        const cut = bytes.indexOf(0xc3) + 1;
        return answered(url, 'application/json; charset=utf-8', [bytes.subarray(0, cut), bytes.subarray(cut)]);
      }
      return undefined;
    });
    const connected = new McpHttpClient({ url, headers: { Authorization: 'Bearer t0k' }, fetch: given });
    await connected.connect();
    expect((await connected.listTools()).tools.map((t) => t.name)).toEqual(['caf\u00e9\u20ac']);
    expect(await connected.callTool('one', {})).toEqual({ content: [{ type: 'text', text: 'na\u00efve' }] });
    expect(sent[2]).toMatchObject({ authorization: 'Bearer t0k', 'mcp-session-id': 'sess-c', 'mcp-protocol-version': PROTOCOL });
  });
});

describe('the bound on one event of a stream', () => {
  let server: Scripted;
  beforeEach(async () => {
    server = await scripted();
  });
  afterEach(() => server.close());

  it('refuses one event larger than the most it holds, though the stream as a whole is within its bound', async () => {
    server.replies['tools/list'] = (res, seen) => stream(res, [event(result(seen, { tools: [{ name: 'x'.repeat(2000), inputSchema: {} }] }))]);
    const connected = new McpHttpClient({ url: server.url, headers: {}, fetch, maxAnswerBytes: 100_000, maxEventBytes: 1000 });
    await connected.connect();
    await expect(connected.listTools()).rejects.toThrow('an event in the server’s event stream is larger than the 1000 bytes this client reads in one event');
  });

  it('refuses a line that grows past it before it ends, without waiting for the time limit', async () => {
    server.replies['tools/list'] = (res) => stream(res, [`data: ${'x'.repeat(700)}`, 'x'.repeat(700)], { end: false });
    const connected = new McpHttpClient({ url: server.url, headers: {}, fetch, maxAnswerBytes: 100_000, maxEventBytes: 1000, timeoutMs: 5000 });
    await connected.connect();
    await expect(connected.listTools()).rejects.toThrow('an event in the server’s event stream is larger than the 1000 bytes this client reads in one event');
  });

  it('counts each event on its own: many events each within it pass', async () => {
    server.replies['tools/list'] = (res, seen) =>
      stream(res, [...Array.from({ length: 5 }, () => event({ jsonrpc: '2.0', method: 'notifications/message', params: { data: 'y'.repeat(600) } })), event(result(seen, { tools: TOOLS }))]);
    const connected = new McpHttpClient({ url: server.url, headers: {}, fetch, maxAnswerBytes: 100_000, maxEventBytes: 1000 });
    await connected.connect();
    expect((await connected.listTools()).tools).toHaveLength(1);
  });

  it('is by default the bound on a whole answer, so an answer may be as large in an event as in a JSON body', () => {
    expect(MCP_MAX_EVENT_BYTES).toBe(MCP_MAX_ANSWER_BYTES);
  });
});

describe('an answer cut off before it is whole', () => {
  let server: Scripted;
  beforeEach(async () => {
    server = await scripted();
  });
  afterEach(() => server.close());

  it('fails an event stream the server breaks off before the answer, naming the request', async () => {
    server.replies['tools/list'] = (res) => {
      stream(res, [event({ jsonrpc: '2.0', method: 'notifications/progress', params: {} })], { end: false });
      setTimeout(() => res.socket?.destroy(), 20);
    };
    const connected = new McpHttpClient({ url: server.url, headers: {}, fetch, timeoutMs: 5000 });
    await connected.connect();
    await expect(connected.listTools()).rejects.toThrow(/^the server’s event stream broke off before it answered tools\/list: /);
  });

  it('fails a JSON answer the server breaks off, naming the request', async () => {
    server.replies['tools/list'] = (res) => {
      res.writeHead(200, { 'content-type': 'application/json', 'content-length': '1000' });
      res.write('{"jsonrpc":"2.0",');
      setTimeout(() => res.socket?.destroy(), 20);
    };
    const connected = new McpHttpClient({ url: server.url, headers: {}, fetch, timeoutMs: 5000 });
    await connected.connect();
    await expect(connected.listTools()).rejects.toThrow(/^the server’s answer to tools\/list broke off: /);
  });
});


describe('the numbers an install may set name their setting when a call reaches them', () => {
  let server: Scripted;
  beforeEach(async () => {
    server = await scripted();
  });
  afterEach(() => server.close());

  const tools = (seen: Seen): unknown => result(seen, { tools: TOOLS });
  const toolListRequests = (): number => server.seen.filter((s) => s.body?.method === 'tools/list').length;

  it('redirects: five are followed, the sixth fails naming the setting', async () => {
    server.replies['tools/list'] = (res, seen) => (toolListRequests() <= 5 ? void res.writeHead(307, { location: '/moved' }).end() : json(res, tools(seen)));
    const connected = new McpHttpClient({ url: server.url, headers: {}, fetch });
    await connected.connect();
    await expect(connected.listTools()).resolves.toMatchObject({ tools: [{ name: 'one' }] });

    server.seen.length = 0;
    server.replies['tools/list'] = (res) => void res.writeHead(307, { location: '/moved' }).end();
    await expect(connected.listTools()).rejects.toThrow('the server redirected the request 6 times; this client follows 5 (raise the setting redirects)');
    expect(toolListRequests()).toBe(6);
  });

  it('redirects: a raised number follows further, and 0 follows none', async () => {
    server.replies['tools/list'] = (res, seen) => (toolListRequests() <= 7 ? void res.writeHead(307, { location: '/moved' }).end() : json(res, tools(seen)));
    const raised = new McpHttpClient({ url: server.url, headers: {}, fetch, maxRedirects: 8 });
    await raised.connect();
    await expect(raised.listTools()).resolves.toMatchObject({ tools: [{ name: 'one' }] });

    server.seen.length = 0;
    const none = new McpHttpClient({ url: server.url, headers: {}, fetch, maxRedirects: 0 });
    await none.connect();
    await expect(none.listTools()).rejects.toThrow('this client follows 0 (raise the setting redirects)');
  });

  it('answer_bytes: the text names the setting, and a raised number reads the same answer', async () => {
    server.replies['tools/list'] = (res, seen) => json(res, result(seen, { tools: [{ name: 'x'.repeat(5000), inputSchema: {} }] }));
    const small = new McpHttpClient({ url: server.url, headers: {}, fetch, maxAnswerBytes: 1000 });
    await small.connect();
    await expect(small.listTools()).rejects.toThrow('this client reads (raise the setting answer_bytes)');
    const raised = new McpHttpClient({ url: server.url, headers: {}, fetch, maxAnswerBytes: 10_000 });
    await raised.connect();
    await expect(raised.listTools()).resolves.toMatchObject({ tools: [{ inputSchema: {} }] });
  });

  it('event_bytes: the text names the setting, and a raised number reads the same event', async () => {
    server.replies['tools/list'] = (res, seen) => stream(res, [event(result(seen, { tools: [{ name: 'x'.repeat(2000), inputSchema: {} }] }))]);
    const small = new McpHttpClient({ url: server.url, headers: {}, fetch, maxAnswerBytes: 100_000, maxEventBytes: 1000 });
    await small.connect();
    await expect(small.listTools()).rejects.toThrow('in one event (raise the setting event_bytes)');
    const raised = new McpHttpClient({ url: server.url, headers: {}, fetch, maxAnswerBytes: 100_000, maxEventBytes: 5000 });
    await raised.connect();
    await expect(raised.listTools()).resolves.toMatchObject({ tools: [{ inputSchema: {} }] });
  });

  it('request_timeout_ms: the text names the setting', async () => {
    server.replies['tools/list'] = (res) => stream(res, [': still working\n\n'], { end: false });
    const connected = new McpHttpClient({ url: server.url, headers: {}, fetch, timeoutMs: 80 });
    await connected.connect();
    await expect(connected.listTools()).rejects.toThrow('within 80 ms (raise the setting request_timeout_ms)');
  });

  it('tool_pages: a connection reads that many pages, then fails naming the setting; a raised number reads on', async () => {
    const connectionOf = (options: { maxToolPages: number }): McpConnection => new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: server.url, token: 't' }), fetch, options);
    server.replies['tools/list'] = (res, seen) => {
      const page = Number(seen.body?.params?.cursor ?? 0);
      json(res, result(seen, { tools: [{ name: `t${page}`, inputSchema: {} }], ...(page < 3 ? { nextCursor: String(page + 1) } : {}) }));
    };
    await expect(connectionOf({ maxToolPages: 3 }).listTools()).rejects.toThrow('the server listed more than 3 pages of tools (raise the setting tool_pages)');
    expect(toolListRequests()).toBe(3);
    await expect(connectionOf({ maxToolPages: 4 }).listTools()).resolves.toHaveLength(4);
  });

  it('tools_listed: a connection keeps that many tools, then fails naming the setting; a raised number keeps more', async () => {
    const connectionOf = (options: { maxTools: number }): McpConnection => new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: server.url, token: 't' }), fetch, options);
    server.replies['tools/list'] = (res, seen) => json(res, result(seen, { tools: Array.from({ length: 6 }, (_, i) => ({ name: `t${i}`, inputSchema: {} })) }));
    await expect(connectionOf({ maxTools: 5 }).listTools()).rejects.toThrow('the server listed more than 5 tools (raise the setting tools_listed)');
    await expect(connectionOf({ maxTools: 6 }).listTools()).resolves.toHaveLength(6);
  });
});
