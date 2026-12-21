// The kit RPC vendor, by hand: node's http server, no framework.
//   node --require tsx/cjs fake.ts [port] [things a page]
// Every request is one JSON-RPC 2.0 POST to /rpc, as an MCP server's are. Prints `listening http://127.0.0.1:<port>/rpc`
// once it answers: the module's credential holds that whole address, which the kit types for it (`{baseUrl}`).
//   initialize                                -> { server }
//   tools/call list_things  { cursor? }       -> { things, next }, two a page unless the second argument says how many
//   tools/call create_thing { name }          -> { id, name }
//   tools/call get_labels   { thing, codes }  -> { labels }: only the labels whose code is asked for, as a vendor's lookup by key answers

import { createServer, type ServerResponse } from 'node:http';

const TOKEN = 'kit-rpc-token';
const PAGE = Number(process.argv[3] ?? 2);
const things = [
  { id: 't1', name: 'Anvil' },
  { id: 't2', name: 'Bellows' },
  { id: 't3', name: 'Chisel' },
];
let nextId = 1;
const LABELS = [
  { code: 'red', text: 'Urgent' },
  { code: 'blue', text: 'Later' },
];

function answer(res: ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, { 'Content-Type': 'application/json' });
  res.end(JSON.stringify(body));
}

type Call = { id: unknown; method: unknown; params: unknown };

function field(value: unknown, key: string): unknown {
  return typeof value === 'object' && value !== null ? Reflect.get(value, key) : undefined;
}

function result(call: Call): { result: unknown } | { error: { code: number; message: string } } {
  if (call.method === 'initialize') return { result: { server: 'kit-rpc' } };
  if (call.method !== 'tools/call') return { error: { code: -32601, message: `no method ${String(call.method)}` } };
  const name = field(call.params, 'name');
  const args = field(call.params, 'arguments');
  if (name === 'list_things') {
    const cursor = field(args, 'cursor');
    const from = typeof cursor === 'string' ? Number(cursor) : 0;
    const next = from + PAGE < things.length ? String(from + PAGE) : null;
    return { result: { things: things.slice(from, from + PAGE), next } };
  }
  if (name === 'create_thing') {
    const thingName = field(args, 'name');
    if (typeof thingName !== 'string' || thingName === '') return { error: { code: -32602, message: 'name is required' } };
    const made = { id: `made-${nextId++}`, name: thingName };
    things.push(made);
    return { result: made };
  }
  if (name === 'get_labels') {
    const codes = field(args, 'codes');
    const asked = Array.isArray(codes) ? codes : [];
    return { result: { labels: LABELS.filter((label) => asked.includes(label.code)) } };
  }
  return { error: { code: -32602, message: `no tool ${String(name)}` } };
}

const server = createServer(async (req, res) => {
  const chunks: Buffer[] = [];
  for await (const chunk of req) chunks.push(chunk);
  if (req.headers.authorization !== `Bearer ${TOKEN}`) return answer(res, 401, { error: 'not signed in' });
  const path = new URL(req.url ?? '/', 'http://fake.invalid').pathname;
  if (req.method !== 'POST' || path !== '/rpc') return answer(res, 404, { error: 'every call is a POST to /rpc' });
  let call: Call;
  try {
    call = JSON.parse(Buffer.concat(chunks).toString('utf8'));
  } catch {
    return answer(res, 400, { error: 'the body is not JSON' });
  }
  return answer(res, 200, { jsonrpc: '2.0', id: call.id, ...result(call) });
});

server.listen(Number(process.argv[2] ?? 0), '127.0.0.1', () => {
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the fake has no port');
  console.log(`listening http://127.0.0.1:${address.port}/rpc`);
});
