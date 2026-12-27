// The embedded host keeps a program's passed check, made when it is saved:
// the same program on the same catalog is not checked again before its next
// run, and anything the check reads changing (the catalog, by a connect, a
// disconnect or a schema change) checks it again. A refusal is never kept.

import type { Adapter } from 'movement-engine/public/adapter';
import { rustRunStats } from 'movement-engine/public/movement-engine';
import { BASE_RUNTIME_CAPABILITIES } from 'engine-contracts';
import { defineModule, type AdapterModuleMethods, type ModuleContext } from 'module-kit';

import { createEmbeddedHost, type EmbeddedHost } from '..';

/** Notes: `Note` with a title and the fields `extra` names, every write kept. */
function notesModule(extra: string[]) {
  const create = (_ctx: ModuleContext): AdapterModuleMethods => {
    const adapter: Adapter = {
      adapterType: 'notes',
      supportedTriggers: ['webhook'],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => [{ typeId: 'Note', displayName: 'Note', readable: true, writable: true }],
      describe: async (typeId) =>
        typeId === 'Note'
          ? {
              typeId,
              displayName: 'Note',
              fields: ['Title', ...extra].map((name) => ({ fieldId: name, displayName: name, kind: 'string' as const, writable: true, required: false })),
              references: [],
            }
          : null,
      resolveEntity: async () => ({ candidates: [] }),
      getFieldValue: async () => null,
      getRelated: async () => [],
      createRecord: async ({ recordType, fields }) => ({ adapterType: 'notes', externalId: 'n1', recordType, data: { ...fields } }),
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
    name: '@test/notes',
    manifest: {
      adapterType: 'notes',
      displayName: 'Notes',
      description: 'A notes service.',
      supportedTriggers: ['webhook'],
      methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord'],
      declaredCredentials: ['notes'],
      introspectedSchema: true,
    },
    credentials: [{ name: 'notes', kind: 'static', fields: [{ name: 'book' }] }],
    create,
  });
}

/** A program that writes a note with a tag on `north`. */
function tagger(tag: string): string {
  return `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function tag(run: <manual-[:Invocations]->>) {
  write book-[:Note]-> { Title: "tagged", Tag: "${tag}" }
}

listen to manual-[:Invocations]-> fire tag
`;
}

async function setup(options: { checksKept?: number } = {}) {
  const extra = ['Tag'];
  const notes = notesModule(extra);
  const host = createEmbeddedHost({ modules: [notes], ...options });
  await host.connect('acme', { name: 'north', module: notes, credential: { book: 'north' } });
  return { host, notes, extra };
}

/** Each run of `program` now: whether it ran, and whether a kept pass answered its check. */
async function ran(host: EmbeddedHost, program: string): Promise<{ ok: boolean; kept: boolean }> {
  const before = rustRunStats.keptChecks;
  const outcomes = await host.run('acme', { program });
  expect(outcomes).toHaveLength(1);
  return { ok: outcomes[0]?.outcome.ok === true, kept: rustRunStats.keptChecks > before };
}

describe('the checks the embedded host keeps', () => {
  it('does not check a program run again on the same catalog', async () => {
    const { host } = await setup();
    await host.save('acme', { name: 'a', source: tagger('a') });
    expect(await ran(host, 'a')).toEqual({ ok: true, kept: true });
    expect(await ran(host, 'a')).toEqual({ ok: true, kept: true });
    expect(await ran(host, 'a')).toEqual({ ok: true, kept: true });
  });

  it('checks again once a connect changes the catalog', async () => {
    const { host, notes } = await setup();
    await host.save('acme', { name: 'a', source: tagger('a') });
    expect(await ran(host, 'a')).toEqual({ ok: true, kept: true });
    await host.connect('acme', { name: 'south', module: notes, credential: { book: 'south' } });
    expect(await ran(host, 'a')).toEqual({ ok: true, kept: false });
    expect(await ran(host, 'a')).toEqual({ ok: true, kept: true });
  });

  it('checks again after a disconnect, and refuses every time what no longer checks', async () => {
    const { host } = await setup();
    await host.save('acme', { name: 'a', source: tagger('a') });
    expect(await ran(host, 'a')).toEqual({ ok: true, kept: true });
    await host.disconnect('acme', 'north');
    const refusedBefore = rustRunStats.endedAtCheck;
    expect(await ran(host, 'a')).toEqual({ ok: false, kept: false });
    expect(await ran(host, 'a')).toEqual({ ok: false, kept: false });
    expect(rustRunStats.endedAtCheck - refusedBefore).toBe(2);
  });

  it('checks again after a schema change, and refuses what the new schema does not hold', async () => {
    const { host, extra } = await setup();
    await host.save('acme', { name: 'a', source: tagger('a') });
    expect(await ran(host, 'a')).toEqual({ ok: true, kept: true });
    expect(await ran(host, 'a')).toEqual({ ok: true, kept: true });
    extra.length = 0;
    host.schemaChanged('acme');
    expect(await ran(host, 'a')).toEqual({ ok: false, kept: false });
    extra.push('Tag');
    host.schemaChanged('acme');
    // The catalog it passed on before, so its kept pass answers.
    expect(await ran(host, 'a')).toEqual({ ok: true, kept: true });
  });

  it('keeps as many as its option says, the oldest going first', async () => {
    const { host } = await setup({ checksKept: 2 });
    for (const name of ['a', 'b', 'c']) await host.save('acme', { name, source: tagger(name) });
    expect(await ran(host, 'a')).toEqual({ ok: true, kept: false });
    expect(await ran(host, 'b')).toEqual({ ok: true, kept: false });
    expect(await ran(host, 'a')).toEqual({ ok: true, kept: true });
    expect(await ran(host, 'c')).toEqual({ ok: true, kept: false });
    expect(await ran(host, 'b')).toEqual({ ok: true, kept: true });
    // `a` was the oldest kept when `c` was kept.
    expect(await ran(host, 'a')).toEqual({ ok: true, kept: false });
  });

  it('refuses a limit that is not a whole number of at least 1', () => {
    for (const checksKept of [0, -1, 1.5, Number.NaN]) {
      expect(() => createEmbeddedHost({ modules: [], checksKept })).toThrow(`a kept check limit is a whole number of at least 1, not ${String(checksKept)}`);
    }
  });
});
