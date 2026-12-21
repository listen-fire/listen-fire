// A small MCP server for tests, over streamable HTTP (stateless: one server
// and transport per request), behind a bearer check. Two kinds, each with two
// tools: one read-only with an output schema, one that changes things and
// answers plain text. Each refuses (`isError`) on one input.
//
//   issues:  search_issues { query, limit? } -> { count, titles[] }
//            create_issue  { title, team, priority? } -> text; title "fail" refused
//   crm:     find_customer { email } -> { name, plan }
//            add_note      { customer, body } -> text; body "fail" refused
//
// A third kind, `billing`, is the site demo's CRM, with one read-only tool
// over the fixed customers in BILLING_CUSTOMERS (`@lf/stripe`'s end-to-end
// test looks a failed payment's customer up in it):
//
//   billing: find_customer_by_email { email } -> { found, name?, company?, plan?, account_manager? }
//
// A fourth kind, `kit`, is what the module test kit runs against: the issues'
// `create_issue` and a read that takes no argument, since the kit's read
// program cannot pin one:
//
//   kit:     list_issues {} -> { count, titles[] }
//            create_issue  { title, team, priority? } -> text; title "fail" refused
//
// The bearer is checked against a fixed token, or (`introspect`) by asking an
// OAuth provider's protected endpoint whether it accepts it.

import { createServer, type IncomingMessage, type Server as HttpServer } from 'node:http';
import type { AddressInfo } from 'node:net';
import { Server } from '@modelcontextprotocol/sdk/server/index.js';
import { StreamableHTTPServerTransport } from '@modelcontextprotocol/sdk/server/streamableHttp.js';
import { CallToolRequestSchema, ListToolsRequestSchema, type CallToolResult, type Tool } from '@modelcontextprotocol/sdk/types.js';

export type FakeKind = 'issues' | 'crm' | 'billing' | 'kit';

/** The `billing` kind's customers, by email. */
export const BILLING_CUSTOMERS: Record<string, { name: string; company: string; plan: 'monthly' | 'yearly'; account_manager: string }> = {
  'diego@alvareztiles.es': { name: 'Diego Alvarez', company: 'Alvarez Tiles', plan: 'monthly', account_manager: 'Marcus Lind' },
  'amara@okonkwolegal.com': { name: 'Amara Okonkwo', company: 'Okonkwo Legal', plan: 'yearly', account_manager: 'Priya Shah' },
  'kenji@hoshinotea.jp': { name: 'Kenji Hoshino', company: 'Hoshino Tea', plan: 'monthly', account_manager: 'Marcus Lind' },
};

/** A fault the next matching requests meet before the server reads them. */
export interface Fault {
  /** The JSON-RPC method it hits (any if absent) and, for tools/call, the tool. */
  rpc?: string;
  tool?: string;
  /** How many matching requests it hits; default 1. */
  times?: number;
  /** Answer this status (with the Retry-After, if given)... */
  status?: number;
  retryAfter?: string;
  /** The Location a `status` fault answers with: a redirect. */
  location?: string;
  /** ...or drop the connection without an answer. */
  drop?: true;
  /** ...or start a 200 JSON answer that promises more bytes than it sends, then cut the connection. */
  cut?: true;
  /** The text a `status` fault answers with (default `fault <status>`). */
  answer?: string;
  /** ...or answer 200 with this as the JSON body, whatever it is. */
  body?: string;
  /** ...or start a 200 event stream, send one event that is not the answer, then cut the connection. */
  streamCut?: true;
  /** ...or take the request and never answer it. */
  hang?: true;
  /** A tools/call the server acted on before the fault hit: the call is recorded, as a server that did the work and then failed to say so. */
  afterActing?: true;
}

export interface FakeMcpServer {
  url: string;
  /** Faults to inject, in order; the first that matches a request hits it. */
  faults: Fault[];
  /** Every JSON-RPC request that reached the server, as `method` or `tools/call:<tool>`, faulted ones included. */
  requests: string[];
  /** Every tool call, with the arguments it was sent. */
  calls: Array<{ tool: string; args: Record<string, unknown> }>;
  /** Every request's Authorization (or the configured header's) value. */
  presented: string[];
  /** The issues created, in order. */
  issues: string[];
  /** The tools the server lists now, in place of its kind's: change it between a check and a run. */
  tools: Tool[] | undefined;
  /** Tools to a page: the listing is paged with cursors when set. */
  pageSize: number | undefined;
  close(): Promise<void>;
}

export interface FakeMcpOptions {
  kind: FakeKind;
  /** A fixed token the bearer (or `header`) must carry. */
  token?: string;
  /** Read the token from this header, as written, instead of a bearer. */
  header?: string;
  /** A URL answering 200 for a bearer it accepts (an OAuth provider's protected endpoint). */
  introspect?: string;
  /** Answer each request as an event stream (the transport's other form) instead of one JSON body. */
  stream?: true;
}

const TOOLS: Record<FakeKind, Tool[]> = {
  kit: [
    {
      name: 'list_issues',
      description: 'Every issue.',
      inputSchema: { type: 'object', properties: {} },
      outputSchema: { type: 'object', properties: { count: { type: 'integer' }, titles: { type: 'array', items: { type: 'string' } } }, required: ['count', 'titles'] },
      annotations: { readOnlyHint: true },
    },
    {
      name: 'create_issue',
      description: 'Files an issue.',
      inputSchema: {
        type: 'object',
        properties: { title: { type: 'string' }, team: { type: 'string', enum: ['ENG', 'OPS'] }, priority: { type: 'integer' } },
        required: ['title', 'team'],
      },
    },
  ],
  issues: [
    {
      name: 'search_issues',
      description: 'Issues whose title contains the query.',
      inputSchema: { type: 'object', properties: { query: { type: 'string', description: 'What to look for.' }, limit: { type: 'integer' } }, required: ['query'] },
      outputSchema: { type: 'object', properties: { count: { type: 'integer' }, titles: { type: 'array', items: { type: 'string' } } }, required: ['count', 'titles'] },
      annotations: { readOnlyHint: true },
    },
    {
      name: 'create_issue',
      description: 'Files an issue.',
      inputSchema: {
        type: 'object',
        properties: { title: { type: 'string' }, team: { type: 'string', enum: ['ENG', 'OPS'] }, priority: { type: 'integer' } },
        required: ['title', 'team'],
      },
    },
  ],
  crm: [
    {
      name: 'find_customer',
      description: 'The customer with this email.',
      inputSchema: { type: 'object', properties: { email: { type: 'string' } }, required: ['email'] },
      outputSchema: { type: 'object', properties: { name: { type: 'string' }, plan: { type: 'string' } }, required: ['name', 'plan'] },
      annotations: { readOnlyHint: true },
    },
    {
      name: 'add_note',
      description: 'Adds a note to a customer.',
      inputSchema: { type: 'object', properties: { customer: { type: 'string' }, body: { type: 'string' } }, required: ['customer', 'body'] },
      annotations: { destructiveHint: false },
    },
  ],
  billing: [
    {
      name: 'find_customer_by_email',
      description: 'The customer with this email, and whether there is one.',
      inputSchema: { type: 'object', properties: { email: { type: 'string' } }, required: ['email'] },
      outputSchema: {
        type: 'object',
        properties: { found: { type: 'boolean' }, name: { type: 'string' }, company: { type: 'string' }, plan: { type: 'string' }, account_manager: { type: 'string' } },
        required: ['found'],
      },
      annotations: { readOnlyHint: true },
    },
  ],
};

function text(value: string, isError = false): CallToolResult {
  return { content: [{ type: 'text', text: value }], ...(isError ? { isError: true } : {}) };
}

function answer(fake: FakeMcpServer, kind: FakeKind, tool: string, args: Record<string, unknown>): CallToolResult {
  const s = (key: string): string => String(args[key] ?? '');
  switch (`${kind === 'kit' && tool === 'create_issue' ? 'issues' : kind}.${tool}`) {
    case 'kit.list_issues': {
      const structured = { count: fake.issues.length, titles: fake.issues };
      return { content: [{ type: 'text', text: `${fake.issues.length} issue(s)` }], structuredContent: structured };
    }
    case 'issues.search_issues': {
      const titles = fake.issues.filter((t) => t.includes(s('query'))).slice(0, typeof args.limit === 'number' ? args.limit : undefined);
      const structured = { count: titles.length, titles };
      return { content: [{ type: 'text', text: `${titles.length} issue(s)` }], structuredContent: structured };
    }
    case 'issues.create_issue':
      if (s('title') === 'fail') return text(`team ${s('team')} does not take issues titled "fail"`, true);
      fake.issues.push(s('title'));
      return text(`created ${s('team')}-${fake.issues.length}: ${s('title')}`);
    case 'crm.find_customer':
      return { content: [{ type: 'text', text: `found ${s('email')}` }], structuredContent: { name: s('email').split('@')[0] ?? '', plan: 'pro' } };
    case 'crm.add_note':
      if (s('body') === 'fail') return text(`notes for ${s('customer')} are closed`, true);
      return text(`noted on ${s('customer')}`);
    case 'billing.find_customer_by_email': {
      const customer = BILLING_CUSTOMERS[s('email')];
      return { content: [{ type: 'text', text: customer === undefined ? `no customer ${s('email')}` : `found ${s('email')}` }], structuredContent: { found: customer !== undefined, ...customer } };
    }
    default:
      return text(`no tool ${tool}`, true);
  }
}

function mcpServer(fake: FakeMcpServer, kind: FakeKind): Server {
  const server = new Server({ name: `fake-${kind}`, version: '1.0.0' }, { capabilities: { tools: {} } });
  server.setRequestHandler(ListToolsRequestSchema, async (request) => {
    const all = fake.tools ?? TOOLS[kind];
    if (fake.pageSize === undefined) return { tools: all };
    const from = Number(request.params?.cursor ?? 0);
    const next = from + fake.pageSize;
    return { tools: all.slice(from, next), ...(next < all.length ? { nextCursor: String(next) } : {}) };
  });
  server.setRequestHandler(CallToolRequestSchema, async (request) => {
    const args = (request.params.arguments ?? {}) as Record<string, unknown>;
    fake.calls.push({ tool: request.params.name, args });
    return answer(fake, kind, request.params.name, args);
  });
  return server;
}

async function bodyOf(req: IncomingMessage): Promise<unknown> {
  let raw = '';
  for await (const chunk of req) raw += chunk;
  return raw === '' ? undefined : JSON.parse(raw);
}

async function accepted(options: FakeMcpOptions, presented: string): Promise<boolean> {
  if (options.introspect !== undefined) {
    const answer = await fetch(options.introspect, { headers: { authorization: presented } });
    return answer.ok;
  }
  const expected = options.header === undefined ? `Bearer ${options.token}` : options.token;
  return presented === expected;
}

export async function startFakeMcpServer(options: FakeMcpOptions): Promise<FakeMcpServer> {
  let http: HttpServer | undefined;
  const fake: FakeMcpServer = {
    url: '',
    faults: [],
    requests: [],
    calls: [],
    presented: [],
    issues: ['Login page is slow'],
    tools: undefined,
    pageSize: undefined,
    close: () =>
      new Promise((done) => {
        if (http === undefined) return done();
        http.close(() => done());
        http.closeAllConnections();
      }),
  };
  http = createServer((req, res) => {
    void (async () => {
      const presented = String(req.headers[(options.header ?? 'authorization').toLowerCase()] ?? '');
      fake.presented.push(presented);
      if (!(await accepted(options, presented))) {
        res.writeHead(401, { 'content-type': 'application/json', 'www-authenticate': 'Bearer' });
        res.end(JSON.stringify({ error: 'invalid_token' }));
        return;
      }
      const body = await bodyOf(req);
      const rpc = typeof body === 'object' && body !== null ? (body as { method?: string; params?: { name?: string; arguments?: unknown } }) : {};
      fake.requests.push(rpc.method === 'tools/call' ? `tools/call:${rpc.params?.name}` : String(rpc.method));
      const fault = fake.faults.find((f) => (f.rpc === undefined || f.rpc === rpc.method) && (f.tool === undefined || f.tool === rpc.params?.name));
      if (fault !== undefined) {
        fault.times = (fault.times ?? 1) - 1;
        if (fault.times <= 0) fake.faults.splice(fake.faults.indexOf(fault), 1);
        if (fault.afterActing && rpc.method === 'tools/call') {
          const args = (rpc.params?.arguments ?? {}) as Record<string, unknown>;
          fake.calls.push({ tool: String(rpc.params?.name), args });
        }
        if (fault.hang) return;
        if (fault.body !== undefined) {
          res.writeHead(200, { 'content-type': 'application/json' });
          return void res.end(fault.body);
        }
        if (fault.drop) return void req.socket.destroy();
        if (fault.streamCut) {
          res.writeHead(200, { 'content-type': 'text/event-stream' });
          res.write(': working on it\n\n');
          return void setTimeout(() => req.socket.destroy(), 20);
        }
        if (fault.cut) {
          res.writeHead(200, { 'content-type': 'application/json', 'content-length': '5000' });
          res.write('{"jsonrpc":"2.0","id":3,"res');
          return void setTimeout(() => req.socket.destroy(), 20);
        }
        res.writeHead(fault.status ?? 500, {
          'content-type': 'text/plain',
          ...(fault.retryAfter === undefined ? {} : { 'retry-after': fault.retryAfter }),
          ...(fault.location === undefined ? {} : { location: fault.location }),
        });
        return void res.end(fault.answer ?? `fault ${fault.status ?? 500}`);
      }
      const transport = new StreamableHTTPServerTransport({ sessionIdGenerator: undefined, enableJsonResponse: options.stream !== true });
      const server = mcpServer(fake, options.kind);
      res.on('close', () => {
        void transport.close();
        void server.close();
      });
      await server.connect(transport);
      await transport.handleRequest(req, res, body);
    })().catch((error: unknown) => {
      if (!res.headersSent) res.writeHead(500);
      res.end(String(error));
    });
  });
  await new Promise<void>((done) => http!.listen(0, '127.0.0.1', done));
  fake.url = `http://127.0.0.1:${(http.address() as AddressInfo).port}/mcp`;
  return fake;
}
