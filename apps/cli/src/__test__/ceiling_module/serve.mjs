// An adapter whose readable root `Deals` answers three small records on one
// page that says `more`: the module stopped at its own ceiling. It pages in
// its declared natural order, `N` ascending; any other ORDER BY is the
// engine's. Nothing is served beyond what
// `listen-fire check` asks. Listens where listen-fire says (`MODULE_SOCKET`,
// else `PORT`).

import { createServer } from 'node:http';
import { unlinkSync } from 'node:fs';

const manifest = {
  protocolVersion: 2,
  adapterType: 'deals',
  supportedTriggers: [],
  runtimeCapabilities: { traversal: { incoming: false, edgeProperties: false }, resources: false },
  methods: ['manifest', 'listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'iterateRelatedPage'],
};

const entryPoints = [{ typeId: 'Deal', displayName: 'Deal', writable: false, readable: true, collectionName: 'Deals', capability: { filter: 'bounded', order: 'bounded', supportsLimit: true, ceiling: 3, naturalOrder: { field: 'N', direction: 'asc' } } }];

const types = {
  Deal: {
    fields: [
      { fieldId: 'Id', displayName: 'Id', kind: 'string', writable: false, required: false },
      { fieldId: 'N', displayName: 'N', kind: 'number', writable: false, required: true },
    ],
    references: [],
  },
};

function deals() {
  return Array.from({ length: 3 }, (_, i) => ({
    position: { adapterType: 'deals', recordType: 'Deal', identity: { kind: 'stable', recordId: `d${i}`, data: { Id: `d${i}`, N: i } } },
  }));
}

function answer(method, params) {
  switch (method) {
    case 'manifest':
      return manifest;
    case 'listEntryPoints':
      return entryPoints;
    case 'describe':
      return { typeId: params.typeId, displayName: params.typeId, ...types[params.typeId] };
    case 'resolveEntity':
      return { candidates: [] };
    case 'getFieldValue':
      return null;
    case 'getRelated':
      return deals();
    case 'iterateRelatedPage':
      return { items: deals(), more: true };
    default:
      throw new Error(`${method} is not served`);
  }
}

const server = createServer((req, res) => {
  let body = '';
  req.on('data', (chunk) => (body += chunk));
  req.on('end', () => {
    const request = JSON.parse(body);
    let reply;
    try {
      reply = { ok: true, result: answer(request.method, request.params ?? {}) };
    } catch (error) {
      reply = { ok: false, error: { code: 'adapter_error', message: error.message, retryable: false } };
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
