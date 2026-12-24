// A write a module loaded in process answers with `warnings` has landed; each text is a warning on the
// run's trace, as the embedded host's engine appends it.

import { BASE_RUNTIME_CAPABILITIES } from 'engine-contracts';
import type { Adapter } from 'movement-engine/public/adapter';
import { defineModule, type AdapterModuleMethods, type ModuleContext, type ModuleLog } from 'module-kit';

import { createEmbeddedHost, memoryEmbeddedHostStore } from '..';

const SILENT: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

const WRITE = `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function putNote(run: <manual-[:Invocations]->>) {
  write book-[:Note]-> { Title: "one" }
}

listen to manual-[:Invocations]-> fire putNote
`;

/** A notes module whose write lands and answers `warnings`, as given. */
function notesAnswering(warnings: string[] | undefined) {
  const create = (_ctx: ModuleContext): AdapterModuleMethods => {
    const adapter: Adapter = {
      adapterType: 'notes',
      supportedTriggers: ['webhook'],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => [{ typeId: 'Note', displayName: 'Note', readable: true, writable: true, listenable: true, delivery: 'connection' }],
      describe: async (typeId) =>
        typeId === 'Note'
          ? { typeId, displayName: 'Note', fields: [{ fieldId: 'Title', displayName: 'Title', kind: 'string' as const, writable: true, required: false }], references: [] }
          : null,
      resolveEntity: async () => ({ candidates: [] }),
      getFieldValue: async () => null,
      getRelated: async () => [],
      createRecord: async ({ recordType, fields }) => ({ adapterType: 'notes', externalId: 'n1', recordType, data: { ...fields }, ...(warnings === undefined ? {} : { warnings }) }),
      updateRecord: async () => {
        throw new Error('not used');
      },
      deleteRecord: async () => {
        throw new Error('not used');
      },
    };
    return adapter;
  };
  return defineModule({
    kind: 'adapter',
    name: '@warning/notes',
    manifest: {
      adapterType: 'notes',
      displayName: 'Notes',
      description: 'A notes service whose writes answer warnings.',
      supportedTriggers: ['webhook'],
      methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord'],
      declaredCredentials: ['notes'],
      introspectedSchema: true,
    },
    credentials: [{ name: 'notes', kind: 'static', fields: [{ name: 'book' }] }],
    create,
  });
}

interface Entry {
  kind: string;
  code?: string;
  message?: string;
}

async function runWrite(warnings: string[] | undefined) {
  const notes = notesAnswering(warnings);
  const entries: Entry[] = [];
  const host = createEmbeddedHost({
    modules: [notes],
    store: memoryEmbeddedHostStore(),
    moduleHost: () => ({ log: SILENT }),
    engine: { trace: { append: async ({ entries: added }) => void entries.push(...(added as Entry[])) } },
  });
  await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
  expect(await host.save('acme', { name: 'putNote', source: WRITE })).toEqual({ saved: true, listens: 1 });
  const [ran, ...more] = await host.run('acme', { program: 'putNote' });
  expect(more).toEqual([]);
  expect(ran?.outcome).toMatchObject({ ok: true, parked: false });
  return entries;
}

test('a write answering a warning succeeds, and the run traces it with the record named', async () => {
  const entries = await runWrite(['w']);
  expect(entries.filter((entry) => entry.kind === 'warning')).toEqual([{ kind: 'warning', code: 'MOVENG_WRITE_WARNING', message: 'notes Note n1: w' }]);
});

test('the same write answering no warnings traces none', async () => {
  const entries = await runWrite(undefined);
  expect(entries.filter((entry) => entry.kind === 'warning')).toEqual([]);
});
