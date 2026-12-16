// The inbox vendor, by hand: node's http server, no framework.
//   node --require tsx/cjs fake.ts [port]
// Prints `listening http://127.0.0.1:<port>/v1` once it answers. It takes a
// reply to any note and answers its id.

import { createServer, type ServerResponse } from 'node:http';

const TOKEN = 'kit-inbox-token';
let nextId = 1;

function answer(res: ServerResponse, status: number, body: unknown): void {
  res.writeHead(status, { 'Content-Type': 'application/json' });
  res.end(JSON.stringify(body));
}

const server = createServer(async (req, res) => {
  for await (const _chunk of req) {
    // The body is read only so the request ends; its text is not checked.
  }
  if (req.headers.authorization !== `Bearer ${TOKEN}`) return answer(res, 401, { error: 'not signed in' });
  const path = new URL(req.url ?? '/', 'http://fake.invalid').pathname;
  if (req.method === 'POST' && /^\/v1\/notes\/[^/]+\/replies$/.test(path)) return answer(res, 201, { id: `reply-${nextId++}` });
  return answer(res, 404, { error: 'no such route' });
});

server.listen(Number(process.argv[2] ?? 0), '127.0.0.1', () => {
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the fake has no port');
  console.log(`listening http://127.0.0.1:${address.port}/v1`);
});
