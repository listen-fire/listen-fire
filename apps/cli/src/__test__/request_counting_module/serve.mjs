// An adapter whose answers state how many requests to its vendor each call made
// (`requests`), as the module kit stamps it. `stated.json` beside this file says
// what it states: `{ "requests": n }` puts n on each `createRecord` answer and 0
// on every other; `{}` puts no `requests` on any answer. Each method called is
// appended to `called.log`, and each record written to `written.log`, one a
// line. Listens where listen-fire says (`MODULE_SOCKET`, else `PORT`).

import { createServer } from 'node:http';
import { appendFileSync, readFileSync, unlinkSync } from 'node:fs';

const here = new URL('.', import.meta.url);

const manifest = {
  protocolVersion: 2,
  adapterType: 'counter',
  supportedTriggers: [],
  runtimeCapabilities: { traversal: { incoming: false, edgeProperties: false }, resources: false },
  methods: ['manifest', 'listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord'],
};

const entryPoints = [{ typeId: 'Item', displayName: 'Item', writable: true, readable: true, collectionName: 'Items' }];

const item = {
  typeId: 'Item',
  displayName: 'Item',
  fields: [{ fieldId: 'Name', displayName: 'Name', kind: 'string', writable: true, required: true }],
  references: [],
};

function stated(method) {
  const said = JSON.parse(readFileSync(new URL('stated.json', here), 'utf8'));
  if (said.requests === undefined) return {};
  return { requests: method === 'createRecord' ? said.requests : 0 };
}

function answer(method, params) {
  switch (method) {
    case 'manifest':
      return manifest;
    case 'listEntryPoints':
      return entryPoints;
    case 'describe':
      return item;
    case 'resolveEntity':
      return { candidates: [] };
    case 'getFieldValue':
      return null;
    case 'getRelated':
      return [];
    case 'createRecord': {
      const name = params.fields?.Name ?? '?';
      appendFileSync(new URL('written.log', here), `${name}\n`);
      return { externalId: `item-${name}`, adapterType: 'counter', data: { Name: name } };
    }
    default:
      throw new Error(`${method} is not served`);
  }
}

const server = createServer((req, res) => {
  let body = '';
  req.on('data', (chunk) => (body += chunk));
  req.on('end', () => {
    const request = JSON.parse(body);
    appendFileSync(new URL('called.log', here), `${request.method}\n`);
    let reply;
    try {
      reply = { ok: true, result: answer(request.method, request.params ?? {}), ...stated(request.method) };
    } catch (error) {
      reply = { ok: false, error: { code: 'adapter_error', message: error.message, retryable: false }, ...stated(request.method) };
    }
    res.writeHead(200, { 'content-type': 'application/json' });
    res.end(JSON.stringify(reply));
  });
});
const socket = process.env.MODULE_SOCKET || undefined;
if (socket !== undefined) {
  try {
    unlinkSync(socket);
  } catch {
    // No stale socket.
  }
  server.listen(socket, () => process.stdout.write(`listening unix:${socket}\n`));
} else {
  server.listen(Number(process.env.PORT ?? 0), '127.0.0.1', () => process.stdout.write(`listening ${server.address().port}\n`));
}
