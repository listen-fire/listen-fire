// An adapter that pages its root `Items`: forty items, five a page, in
// ascending `N`, the order its entry point declares. It lists
// `iterateRelatedPage` among its methods, so the engine reads it a page at a
// time, and it logs each page it serves to pages.jsonl in its working folder.
// Listens where listen-fire says (`MODULE_SOCKET`, else `PORT`).

import { createServer } from 'node:http';
import { appendFileSync, unlinkSync } from 'node:fs';

const PAGE = 5;
const manifest = {
  protocolVersion: 2,
  adapterType: 'paged',
  supportedTriggers: [],
  runtimeCapabilities: { traversal: { incoming: false, edgeProperties: false }, resources: false },
  methods: ['manifest', 'listEntryPoints', 'describe', 'getFieldValue', 'getRelated', 'iterateRelatedPage'],
};

const ITEM = {
  typeId: 'Item',
  displayName: 'Item',
  fields: [
    { fieldId: 'N', displayName: 'N', kind: 'number', writable: false, required: true },
    { fieldId: 'Name', displayName: 'Name', kind: 'string', writable: false, required: true },
  ],
  references: [],
};

const items = Array.from({ length: 40 }, (_, i) => ({
  position: { adapterType: 'paged', recordType: 'Item', identity: { kind: 'stable', recordId: `i${i}`, data: { N: i, Name: `Item ${i}` } } },
}));

function answer(method, params) {
  switch (method) {
    case 'manifest':
      return manifest;
    case 'listEntryPoints':
      return [
        {
          typeId: 'Item',
          displayName: 'Item',
          collectionName: 'Items',
          writable: false,
          readable: true,
          capability: { filter: 'native', order: 'native', supportsLimit: true, naturalOrder: { field: 'N', direction: 'asc' } },
        },
      ];
    case 'describe':
      return params.typeId === 'Item' ? ITEM : null;
    case 'getFieldValue':
      return params.position.identity.data[params.fieldId] ?? null;
    case 'getRelated':
      return items;
    case 'iterateRelatedPage': {
      const at = params.cursor ?? 0;
      appendFileSync('pages.jsonl', `${JSON.stringify({ cursor: at })}\n`);
      return { items: items.slice(at, at + PAGE), ...(at + PAGE < items.length ? { nextCursor: at + PAGE } : {}) };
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
