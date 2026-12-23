// A write a module loaded in process makes sends its vendor a request and then asks a model, and the ask is
// refused because the run's budget is spent: the write may have landed, so the run fails and says so, as it does
// for the same module served as a component or a process (the kit's `answerCheckedRequest`). A resumed run would
// send the write again. A write refused before it sent any request is known not to have landed: the run parks at
// its cap, and when it is resumed the vendor holds one request in all.

import { BASE_RUNTIME_CAPABILITIES, BUDGET_SPENT_MESSAGE } from 'engine-contracts';
import type { Adapter } from 'movement-engine/public/adapter';
import { defineModule, ModelBudgetSpentError, type AdapterModuleMethods, type ModuleContext, type ModuleLog, type ModuleModels } from 'module-kit';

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

/** A vendor that counts the requests sent to it, and the product's models, which refuse every ask while `spent` holds. */
function fakes() {
  const state = { vendorRequests: 0, spent: true };
  const vendor: typeof fetch = async () => {
    state.vendorRequests += 1;
    return new Response('{}', { status: 200 });
  };
  const models: ModuleModels = {
    chat: async () => {
      if (state.spent) throw new ModelBudgetSpentError(BUDGET_SPENT_MESSAGE);
      return 'named';
    },
    chatStructured: async () => {
      throw new Error('not used');
    },
  };
  return { state, vendor, models };
}

/** A notes module whose write sends its vendor a request and asks a model, in the order `order` says. */
function notesWriting(order: 'request first' | 'ask first') {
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
      getFieldValue: async () => null,
      getRelated: async () => [],
      createRecord: async ({ recordType, fields }) => {
        const send = () => ctx.fetch('https://notes.test/notes', { method: 'POST', body: '{}' });
        const ask = () => ctx.models.chat({ label: 'notes/name', system: 'name it', userMessage: 'one' });
        if (order === 'request first') {
          await send();
          await ask();
        } else {
          await ask();
          await send();
        }
        return { adapterType: 'notes', externalId: 'n1', recordType, data: { ...fields } };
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

async function runWrite(order: 'request first' | 'ask first') {
  const { state, vendor, models } = fakes();
  const notes = notesWriting(order);
  const store = memoryEmbeddedHostStore();
  const host = createEmbeddedHost({
    modules: [notes],
    store,
    moduleHost: () => ({ log: SILENT, fetch: vendor, models }),
    limits: { costCapMicrodollars: 7 },
  });
  await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
  expect(await host.save('acme', { name: 'putNote', source: WRITE })).toEqual({ saved: true, listens: 1 });
  const [ran, ...more] = await host.run('acme', { program: 'putNote' });
  expect(more).toEqual([]);
  return { state, host, store, runId: ran?.runId, outcome: ran?.outcome };
}

test('a write that sent its vendor a request and then had a model ask refused fails the run as one that may have applied, and the vendor holds one request', async () => {
  const { state, host, store, runId, outcome } = await runWrite('request first');
  expect(outcome).toEqual({ ok: false, error: expect.stringContaining(BUDGET_SPENT_MESSAGE) });
  expect(state.vendorRequests).toBe(1);
  // Nothing is parked: the run has no step to resume.
  expect(await store.runHost.parks.leaves({ runId: runId ?? '' })).toEqual([]);
  state.spent = false;
  expect(await host.tick(new Date(Date.now() + 3_600_000))).toEqual([]);
  expect(state.vendorRequests).toBe(1);
});

test('a write whose model ask was refused before it sent any request parks at its cap, and resumed it sends the vendor one request in all', async () => {
  const { state, host, store, runId, outcome } = await runWrite('ask first');
  expect(outcome).toMatchObject({ ok: true, parked: true });
  expect(state.vendorRequests).toBe(0);
  state.spent = false;
  if (runId === undefined) throw new Error('nothing ran');
  // The host has no call that lifts a cap pause (an operator does): the parked leaf is made a due timer that re-enters its statement.
  const [leaf, ...others] = await store.runHost.parks.leaves({ runId, parkedOnly: true, reason: 'limit' });
  expect(others).toEqual([]);
  const address = leaf?.address ?? '';
  const claimed = await store.runHost.parks.claimLeaf({ runId, address });
  const parkedState: object = typeof claimed?.state === 'object' && claimed.state !== null ? claimed.state : {};
  await store.runHost.parks.commit({ runId, teamId: 'acme', address, state: { ...parkedState, until: true }, park: { kind: 'timer', wakeAt: new Date(0).toISOString() } });
  const stepped = await host.tick(new Date(Date.now() + 3_600_000));
  expect(stepped).toHaveLength(1);
  expect(stepped[0]?.outcome).toMatchObject({ ok: true, parked: false });
  expect(state.vendorRequests).toBe(1);
});
