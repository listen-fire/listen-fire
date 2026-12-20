// An MCP server written by hand, for the answers the reference SDK's server will not give: a JSON-RPC
// error, a request from the server to the client, and an event stream that stays open after the result.
// Each is a tool of its own; `tools/list` names them all and `initialize` accepts anything.
//
//   rpc_error     answers a JSON-RPC error: "bad arguments from rpc_error"
//   asks_client   answers an event stream that opens with a request from the server (sampling/createMessage)
//   holds_open    answers an event stream with the result, then leaves the stream open until the server closes
//   names_urls    answers a result that names addresses (a resource link, an image, text), none of which the client may fetch
//   bad_event     answers an event stream of one event that is not JSON, then ends it

import { createServer, type IncomingMessage, type Server as HttpServer, type ServerResponse } from 'node:http';

export const SCRIPTED_TOKEN = 'scripted-token';

export interface ScriptedMcpServer {
  url: string;
  /** Every JSON-RPC request that reached the server, as `method` or `tools/call:<tool>`. */
  requests: string[];
  close(): Promise<void>;
}

const TOOLS = ['rpc_error', 'asks_client', 'holds_open', 'names_urls', 'bad_event'].map((name) => ({
  name,
  description: `Scripted: ${name}.`,
  inputSchema: { type: 'object', properties: { note: { type: 'string' } } },
}));

async function bodyOf(req: IncomingMessage): Promise<Record<string, unknown>> {
  let raw = '';
  for await (const chunk of req) raw += chunk;
  const parsed: unknown = raw === '' ? {} : JSON.parse(raw);
  return typeof parsed === 'object' && parsed !== null ? Object.fromEntries(Object.entries(parsed)) : {};
}

function json(res: ServerResponse, body: unknown): void {
  res.writeHead(200, { 'content-type': 'application/json' });
  res.end(JSON.stringify(body));
}

function event(message: unknown): string {
  return `event: message\ndata: ${JSON.stringify(message)}\n\n`;
}

function callOf(body: Record<string, unknown>): string {
  const params = body.params;
  const name = typeof params === 'object' && params !== null ? Reflect.get(params, 'name') : undefined;
  return typeof name === 'string' ? name : '';
}

function answerCall(res: ServerResponse, id: unknown, tool: string): void {
  const result = { jsonrpc: '2.0', id, result: { content: [{ type: 'text', text: `${tool} answered` }] } };
  switch (tool) {
    case 'rpc_error':
      return json(res, { jsonrpc: '2.0', id, error: { code: -32602, message: 'bad arguments from rpc_error' } });
    case 'asks_client':
      res.writeHead(200, { 'content-type': 'text/event-stream' });
      res.write(event({ jsonrpc: '2.0', id: 'ask-1', method: 'sampling/createMessage', params: { messages: [], maxTokens: 1 } }));
      return void res.end(event(result));
    case 'names_urls':
      return json(res, {
        jsonrpc: '2.0',
        id,
        result: {
          content: [
            { type: 'resource_link', uri: 'http://127.0.0.1:9/linked', name: 'linked' },
            { type: 'image', data: 'AAAA', mimeType: 'image/png' },
            { type: 'text', text: 'see http://127.0.0.1:9/in-text' },
          ],
        },
      });
    case 'bad_event':
      res.writeHead(200, { 'content-type': 'text/event-stream' });
      return void res.end('event: message\ndata: {"jsonrpc":"2.0","id":\n\n');
    case 'holds_open':
      res.writeHead(200, { 'content-type': 'text/event-stream' });
      return void res.write(event(result));
    default:
      return json(res, { jsonrpc: '2.0', id, error: { code: -32601, message: `no tool ${tool}` } });
  }
}

export async function startScriptedMcpServer(): Promise<ScriptedMcpServer> {
  const fake: ScriptedMcpServer = { url: '', requests: [], close: async () => undefined };
  const http: HttpServer = createServer((req, res) => {
    void (async () => {
      if (req.headers.authorization !== `Bearer ${SCRIPTED_TOKEN}`) {
        res.writeHead(401);
        return void res.end();
      }
      const body = await bodyOf(req);
      const method = String(body.method);
      fake.requests.push(method === 'tools/call' ? `tools/call:${callOf(body)}` : method);
      switch (method) {
        case 'initialize':
          return json(res, { jsonrpc: '2.0', id: body.id, result: { protocolVersion: '2025-03-26', capabilities: { tools: {} }, serverInfo: { name: 'scripted', version: '1.0.0' } } });
        case 'tools/list':
          return json(res, { jsonrpc: '2.0', id: body.id, result: { tools: TOOLS } });
        case 'tools/call':
          return answerCall(res, body.id, callOf(body));
        default:
          res.writeHead(202);
          return void res.end();
      }
    })().catch((error: unknown) => {
      if (!res.headersSent) res.writeHead(500);
      res.end(String(error));
    });
  });
  await new Promise<void>((done) => http.listen(0, '127.0.0.1', done));
  const address = http.address();
  if (address === null || typeof address === 'string') throw new Error('the scripted MCP server has no port');
  fake.url = `http://127.0.0.1:${address.port}/mcp`;
  fake.close = () =>
    new Promise((done) => {
      http.close(() => done());
      http.closeAllConnections();
    });
  return fake;
}
