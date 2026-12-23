// A module whose organisations sit on lists, each list a member of the type
// `Organization List Entry`, labelled with its name and id in the walk, as
// the Affinity module labels its lists. Unlike that module, it stamps every
// entry as the general type, never as its list's own type. The Deals list's
// entries declare `Company`, exactly one record; a Portfolio entry has no
// company, which is true of that list. Organisation `Veltha` is on both lists,
// the Portfolio entry answered first. Every call is logged to calls.jsonl in
// its working folder. Listens where listen-fire says (`MODULE_SOCKET`, else
// `PORT`).

import { createServer } from 'node:http';
import { appendFileSync, unlinkSync } from 'node:fs';

const ENTRY = 'Organization List Entry';
const LISTS = [
  { id: '1', name: 'Portfolio', type: 'List Entry — Portfolio' },
  { id: '2', name: 'Master Deals List', type: 'List Entry — Master Deals List' },
];

const manifest = {
  protocolVersion: 2,
  adapterType: 'lists',
  supportedTriggers: [],
  runtimeCapabilities: { traversal: { incoming: false, edgeProperties: false }, resources: false },
  methods: ['manifest', 'listEntryPoints', 'describe', 'edgesFrom', 'resolveEntity', 'getFieldValue', 'getRelated'],
  credentials: [],
};

const field = (name) => ({ fieldId: name, displayName: name, kind: 'string', writable: false, required: false });
const position = (recordType, recordId, data) => ({ adapterType: 'lists', recordType, identity: { kind: 'stable', recordId, data } });

const DESCRIPTORS = {
  Organization: {
    typeId: 'Organization',
    displayName: 'Organization',
    fields: [field('Name')],
    references: [{ fieldId: 'List Entries', name: 'List Entries', targetTypeId: ENTRY, cardinality: 'many', readable: true, writable: false }],
  },
  [ENTRY]: { typeId: ENTRY, displayName: ENTRY, fields: [field('listName'), field('Id')], references: [] },
  'List Entry — Master Deals List': {
    typeId: 'List Entry — Master Deals List',
    displayName: 'List Entry — Master Deals List',
    fields: [field('listName'), field('Id'), field('Status')],
    references: [{ fieldId: 'Company', name: 'Company', targetTypeId: 'Organization', cardinality: 'one', neverEmpty: true, readable: true, writable: false }],
  },
  'List Entry — Portfolio': { typeId: 'List Entry — Portfolio', displayName: 'List Entry — Portfolio', fields: [field('listName'), field('Id')], references: [] },
};

const VELTHA = position('Organization', 'org-1', { Name: 'Veltha' });

function edgesFrom(at) {
  if (at.recordType === 'meta') {
    return {
      descriptor: { typeId: 'meta', displayName: 'meta', fields: [], references: [{ fieldId: 'Organization', name: 'Organization', targetTypeId: 'Organization', cardinality: 'many', readable: true, writable: false }] },
      targetPositions: {
        Organization: position('Organization', 'Organization', { Name: 'Organization' }),
        ...Object.fromEntries(LISTS.map((list) => [`list:${list.id}`, position(ENTRY, list.id, { Name: list.name, Id: list.id, listName: list.name })])),
      },
    };
  }
  const list = at.recordType === ENTRY ? LISTS.find((l) => l.id === at.identity?.recordId) : undefined;
  const descriptor = DESCRIPTORS[list?.type ?? at.recordType];
  if (descriptor === undefined) return null;
  const onward = Object.fromEntries(descriptor.references.map((r) => [r.fieldId, { adapterType: 'lists', recordType: r.targetTypeId, identity: { kind: 'unstable', data: {} } }]));
  return descriptor.references.length === 0 ? { descriptor } : { descriptor, targetPositions: onward };
}

function related(params) {
  const from = params.position ?? {};
  switch (params.fieldId) {
    case 'Organization':
      return [{ position: VELTHA }];
    case 'List Entries':
      return LISTS.map((list) => ({ position: position(ENTRY, `entry-${list.id}`, { listName: list.name, Id: list.id, Status: 'Open' }) }));
    case 'Company':
      return from.identity?.recordId === 'entry-2' ? [{ position: VELTHA }] : [];
    default:
      return [];
  }
}

function answer(method, params) {
  appendFileSync('calls.jsonl', `${JSON.stringify({ method, record: params.position?.identity?.recordId, field: params.fieldId })}\n`);
  switch (method) {
    case 'manifest':
      return manifest;
    case 'listEntryPoints':
      return [
        { typeId: 'Organization', displayName: 'Organization', readable: true, writable: false },
        { typeId: ENTRY, displayName: ENTRY, readable: false, writable: false },
      ];
    case 'describe':
      return DESCRIPTORS[params.typeId ?? params.recordType] ?? null;
    case 'edgesFrom':
      return edgesFrom(params.position ?? {});
    case 'resolveEntity':
      return { candidates: [] };
    case 'getFieldValue':
      return params.position?.identity?.data?.[params.fieldId] ?? null;
    case 'getRelated':
      return related(params);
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
