// An adapter with one edge whose landing is typed by a node the write names
// (`answerShapeFrom`): a `Question` written with `Fields: <a node>` is answered
// on its `Answers`, each answer having that node's fields beside its `Id`.
// Its readable root `Notes` answers 17 MiB of records (seventeen of 1 MiB each)
// when a `big` file sits beside this one, and none otherwise.
// Nothing is served beyond what `listen-fire check` asks. Listens where
// listen-fire says (`MODULE_SOCKET`, else `PORT`).

import { createServer } from 'node:http';
import { existsSync, unlinkSync } from 'node:fs';

const manifest = {
  protocolVersion: 2,
  adapterType: 'questions',
  supportedTriggers: [],
  runtimeCapabilities: { traversal: { incoming: false, edgeProperties: false }, resources: false },
  methods: ['manifest', 'listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord'],
};

const entryPoints = [
  { typeId: 'Question', displayName: 'Question', writable: true, readable: false, collectionName: 'Questions' },
  { typeId: 'Answer', displayName: 'Answer', writable: false, readable: false },
  { typeId: 'Note', displayName: 'Note', writable: false, readable: true, collectionName: 'Notes' },
];

const types = {
  Question: {
    fields: [
      { fieldId: 'Title', displayName: 'Title', kind: 'string', writable: true, required: true },
      { fieldId: 'Fields', displayName: 'Fields', kind: 'json', writable: true, required: true, readable: false },
    ],
    references: [
      { fieldId: 'Answers', name: 'Answers', targetTypeId: 'Answer', cardinality: 'many', direction: 'outgoing', readable: false, listenable: true, identity: 'Id', answerShapeFrom: 'Fields' },
    ],
  },
  Note: {
    fields: [
      { fieldId: 'Id', displayName: 'Id', kind: 'string', writable: false, required: false },
      { fieldId: 'Body', displayName: 'Body', kind: 'string', writable: false, required: false },
    ],
    references: [],
  },
  Answer: { fields: [{ fieldId: 'Id', displayName: 'Id', kind: 'string', writable: false, required: false }], references: [] },
};

function notes() {
  const body = 'x'.repeat(1024 * 1024);
  return Array.from({ length: 17 }, (_, i) => ({
    position: { adapterType: 'questions', recordType: 'Note', identity: { kind: 'stable', recordId: `n${i}`, data: { Id: `n${i}`, Body: body } } },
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
      return existsSync(new URL('big', import.meta.url)) ? notes() : [];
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
