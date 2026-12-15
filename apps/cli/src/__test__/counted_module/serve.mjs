// An adapter whose manifest declares "one call at a time" (`limits`, scope module), so listen-fire
// asks its limiter for a place before each call and releases the place after. It writes notes
// and reads nothing. Listens where listen-fire says (`MODULE_SOCKET`, else `PORT`).

import { createServer } from 'node:http';
import { unlinkSync } from 'node:fs';

const manifest = {
  protocolVersion: 2,
  adapterType: 'notes',
  supportedTriggers: [],
  runtimeCapabilities: { traversal: { incoming: false, edgeProperties: false }, resources: false },
  methods: ['manifest', 'listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord', 'updateRecord', 'deleteRecord'],
  credentials: [{ name: 'workspace', kind: 'static', fields: [{ name: 'workspace', secret: false }] }],
  limits: [{ scope: 'module', concurrent: 1 }],
};

function answer(method, params) {
  switch (method) {
    case 'manifest':
      return manifest;
    case 'listEntryPoints':
      return [{ typeId: 'Note', displayName: 'Note', writable: true, readable: false }];
    case 'describe':
      return { typeId: 'Note', displayName: 'Note', fields: [{ fieldId: 'Title', displayName: 'Title', kind: 'string', writable: true, required: false }], references: [] };
    case 'resolveEntity':
      return { candidates: [] };
    case 'createRecord':
      return { adapterType: 'notes', externalId: 'note-1', recordType: 'Note', data: params.fields };
    case 'getFieldValue':
      return null;
    case 'getRelated':
      return [];
    default:
      throw new Error(`${method} is not served`);
  }
}

const server = createServer((request, response) => {
  let body = '';
  request.on('data', (chunk) => (body += chunk));
  request.on('end', () => {
    const envelope = JSON.parse(body);
    let reply;
    try {
      reply = { ok: true, result: answer(envelope.method, envelope.params ?? {}) };
    } catch (error) {
      reply = { ok: false, error: { code: 'adapter_error', message: error.message, retryable: false } };
    }
    response.writeHead(200, { 'content-type': 'application/json' });
    response.end(JSON.stringify(reply));
  });
});
const socket = process.env.MODULE_SOCKET || undefined;
if (socket !== undefined) {
  try {
    unlinkSync(socket);
  } catch {}
  server.listen(socket, () => process.stdout.write(`listening unix:${socket}\n`));
} else {
  server.listen(Number(process.env.PORT ?? 0), '127.0.0.1', () => process.stdout.write(`listening ${server.address().port}\n`));
}
