// A CRM whose readable root `Deals` answers four deals, each with a `Name`,
// a `Stage` (text, the one field a program may write), an `Amount` and a
// `Weight`, in one getRelated, and each deal's `Peers`: the one deal after
// it, the last's the first. It applies no WHERE and no ORDER BY itself,
// so the engine does. Nothing is served beyond what a check and a run of a
// walk over it ask. Listens where listen-fire says (`MODULE_SOCKET`, else
// `PORT`).

import { createServer } from 'node:http';
import { unlinkSync } from 'node:fs';

const manifest = {
  protocolVersion: 2,
  adapterType: 'crm',
  supportedTriggers: [],
  runtimeCapabilities: { traversal: { incoming: false, edgeProperties: false }, resources: false },
  methods: ['manifest', 'listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated'],
};

const entryPoints = [{ typeId: 'Deal', displayName: 'Deal', writable: true, readable: true, collectionName: 'Deals' }];

const types = {
  Deal: {
    fields: [
      { fieldId: 'Name', displayName: 'Name', kind: 'string', writable: false, required: false },
      { fieldId: 'Stage', displayName: 'Stage', kind: 'string', writable: true, required: false },
      { fieldId: 'Amount', displayName: 'Amount', kind: 'number', writable: false, required: false },
      { fieldId: 'Weight', displayName: 'Weight', kind: 'number', writable: false, required: false },
    ],
    references: [{ fieldId: 'Peers', name: 'Peers', targetTypeId: 'Deal', cardinality: 'many', readable: true, writable: true }],
  },
};

const DEALS = [
  { Name: 'alpha', Stage: 'Won', Amount: 100, Weight: 1 },
  { Name: 'beta', Stage: 'Open', Amount: 40, Weight: 5 },
  { Name: 'gamma', Stage: 'Open', Amount: 60, Weight: 2 },
  { Name: 'delta', Stage: 'Lost', Amount: 10, Weight: 9 },
];

function deals() {
  return DEALS.map((deal, i) => ({
    position: { adapterType: 'crm', recordType: 'Deal', identity: { kind: 'stable', recordId: `d${i}`, data: deal } },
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
      return params.position?.identity?.data?.[params.fieldId] ?? null;
    case 'getRelated': {
      if (params.fieldId !== 'Peers') return deals();
      const at = Number(params.position?.identity?.recordId?.slice(1));
      return [deals()[(at + 1) % DEALS.length]];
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
