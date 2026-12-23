// What a module loaded in process spends during a step (`ctx.spend`: a model ask's
// cost, as the kit charges it) is charged to the run that made the call, on the
// call's own answer, as listen-fire charges it.

import type { Adapter } from 'movement-engine/public/adapter';
import { BASE_RUNTIME_CAPABILITIES, type Arrival } from 'engine-contracts';
import { defineModule, type AdapterModuleMethods, type ModuleContext } from 'module-kit';

import { createEmbeddedHost } from '..';

function spendingNotes() {
  const create = (ctx: ModuleContext): AdapterModuleMethods => {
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
      getFieldValue: async ({ position, fieldId }) => {
        const data = position.identity.kind === 'stable' ? position.identity.data : undefined;
        return data !== null && typeof data === 'object' ? (Reflect.get(data, fieldId) ?? null) : null;
      },
      getRelated: async () => [],
      createRecord: async ({ recordType, fields }) => {
        ctx.spend.charge({ microdollars: 7, label: 'fake/model' });
        return { adapterType: 'notes', externalId: 'note-2', recordType, data: { ...fields } };
      },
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
    name: '@spending/notes',
    manifest: {
      adapterType: 'notes',
      displayName: 'Notes',
      description: 'A notes service whose writes ask a model.',
      supportedTriggers: ['webhook'],
      methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord'],
      declaredCredentials: ['notes'],
      introspectedSchema: true,
    },
    credentials: [{ name: 'notes', kind: 'static', fields: [{ name: 'book' }] }],
    create,
  });
}

const COPIER = `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function copy(note: <book-[:Note]->>) {
  write book-[:Note]-> { Title: "Copy \${note.Title}" }
}

listen to book-[:Note]-> fire copy
`;

const arrived: Arrival = { edge: 'Note', identity: 'n1', version: 'one', landing: { recordId: 'n1', recordType: 'Note', fields: { Title: 'one' } } };

test("a module's spend during a step is charged to the run", async () => {
  const notes = spendingNotes();
  const host = createEmbeddedHost({ modules: [notes], moduleHost: () => ({ validateResults: true }) });
  await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
  expect(await host.save('acme', { name: 'copy', source: COPIER })).toEqual({ saved: true, listens: 1 });
  const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [arrived] })).runs;
  expect(fired?.outcome).toMatchObject({ ok: true, spentMicrodollars: 7 });
});
