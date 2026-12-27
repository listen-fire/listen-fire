// The embedded host end to end over a module loaded in process: an arrival
// runs only the listens it fires (its tenant's, on the connection it came
// for), a run that sleeps is stepped on by the tick past its wake, a run that
// awaits a comment is woken by its arrival, and a tenant's catalog is rebuilt
// when its connection or its schema changes.

import type { Adapter } from 'movement-engine/public/adapter';
import { BASE_RUNTIME_CAPABILITIES, type Arrival } from 'engine-contracts';
import { defineModule, type AdapterModuleMethods, type ModuleContext } from 'module-kit';

import { appendingInto } from 'movement-engine/public/host';
import type { MovementTraceEntry } from 'movement-engine/public/trace';
import { useEngineBuild } from '@listen-fire/movement-lang';

import { createEmbeddedHost, memoryEmbeddedHostStore, type EmbeddedHostOptions } from '..';

interface Written {
  tenant: string;
  book: string;
  Title: string;
}

/** A notes service: each tenant's fields on `Note` from `schemas`, every
 *  write recorded with the tenant and the book its credential names, every
 *  update with the record's id (`updated`). `keying`, when given, is awaited
 *  before each `awaitKeys` answers. */
function notesModule(
  written: Written[],
  schemas: Map<string, string[]>,
  options: { updated?: Array<{ externalId: string; Title: string }>; keying?: () => Promise<void>; warnings?: string[] } = {},
) {
  const updated = options.updated ?? [];
  const create = (ctx: ModuleContext): AdapterModuleMethods => {
    const tenant = ctx.config.tenant;
    const adapter: Adapter = {
      adapterType: 'notes',
      supportedTriggers: ['webhook'],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => [
        // Each new note is announced as it is made.
        { typeId: 'Note', displayName: 'Note', readable: true, writable: true, listenable: true, delivery: 'connection' },
        { typeId: 'Comment', displayName: 'Comment', readable: false, writable: false },
      ],
      describe: async (typeId) => {
        if (typeId === 'Comment') {
          const fields = ['Id', 'Body'].map((name) => ({ fieldId: name, displayName: name, kind: 'string' as const, writable: false, required: false }));
          return { typeId, displayName: 'Comment', fields, references: [] };
        }
        if (typeId !== 'Note') return null;
        return {
          typeId: 'Note',
          displayName: 'Note',
          fields: ['Title', ...(schemas.get(tenant) ?? [])].map((name) => ({ fieldId: name, displayName: name, kind: 'string' as const, writable: true, required: false })),
          // What people say about a note, announced as it is said.
          references: [{ fieldId: 'Comments', name: 'Comments', targetTypeId: 'Comment', cardinality: 'many' as const, direction: 'outgoing' as const, readable: false, listenable: true, identity: 'Id' }],
        };
      },
      resolveEntity: async () => ({ candidates: [] }),
      getFieldValue: async ({ position, fieldId }) => {
        const data = position.identity.kind === 'stable' ? position.identity.data : undefined;
        return data !== null && typeof data === 'object' ? (Reflect.get(data, fieldId) ?? null) : null;
      },
      getRelated: async () => [],
      createRecord: async ({ recordType, fields }) => {
        const book = (await ctx.credential.fields()).book ?? '';
        written.push({ tenant, book, Title: String(fields.Title) });
        return { adapterType: 'notes', externalId: `note-${written.length}`, recordType, data: { ...fields }, ...(options.warnings === undefined ? {} : { warnings: options.warnings }) };
      },
      updateRecord: async ({ externalId, recordType, fields }) => {
        updated.push({ externalId, Title: String(fields.Title) });
        return { adapterType: 'notes', externalId, recordType, data: { ...fields }, association: 'none' as const };
      },
      deleteRecord: async () => {
        throw new Error('not used');
      },
      arrivals: {
        awaitKeys: async ({ heads }) => {
          await options.keying?.();
          // Each head names its record type, as a module keying waits by it needs.
          return heads.map((head) => {
            if (head.recordType !== 'Note') throw new Error(`notes: a head of record type ${String(head.recordType)} has no Comments`);
            return { key: `note:${head.recordId}` };
          });
        },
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
      methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord', 'updateRecord', 'awaitKeys'],
      declaredCredentials: ['notes'],
      introspectedSchema: true,
    },
    credentials: [{ name: 'notes', kind: 'static', fields: [{ name: 'book' }] }],
    create,
  });
}

/** A program that copies each new note on `connection`, prefixed. */
function copier(connection: string, prefix: string, body = ''): string {
  return `import { notes } from adapters
import { ${connection} } from credentials

book = connect notes using ${connection}

function copy(note: <book-[:Note]->>) {
  ${body}write book-[:Note]-> { Title: "${prefix} \${note.Title}" }
}

listen to book-[:Note]-> fire copy
`;
}

/** The note n1, announced on the notes' root edge, its title its version. */
function noteArrived(title: string): Arrival {
  return { edge: 'Note', identity: 'n1', version: title, landing: { recordId: 'n1', recordType: 'Note', fields: { Title: title } } };
}

/** `Number.random(max)` as the first draw of a function's first statement
 *  (`s0`) reads it: SplitMix64 from the seed mixed with the FNV-1a hash of
 *  the address, its output for the draw's order (0), then that output's own
 *  first output, as a fraction of 53 bits, times `max`, rounded down. */
function firstDraw(seed: number, max: number): number {
  const mask = (1n << 64n) - 1n;
  const splitmix = (start: bigint, n: bigint): bigint => {
    let z = (start + (n + 1n) * 0x9e3779b97f4a7c15n) & mask;
    z = ((z ^ (z >> 30n)) * 0xbf58476d1ce4e5b9n) & mask;
    z = ((z ^ (z >> 27n)) * 0x94d049bb133111ebn) & mask;
    return z ^ (z >> 31n);
  };
  let hash = 0xcbf29ce484222325n;
  for (const byte of new TextEncoder().encode('s0')) hash = ((hash ^ BigInt(byte)) * 0x100000001b3n) & mask;
  return Math.floor((Number(splitmix(splitmix(BigInt(seed) ^ hash, 0n), 0n) >> 11n) / 2 ** 53) * max);
}

/** The numbers the tool's test of the same program and seeds reads
 *  (apps/cli/src/__test__/random_builtins.test.ts). */
const ROLLED: Record<number, number> = { 42: 236571, 7: 199351 };

function setup({ warnings, ...options }: Pick<EmbeddedHostOptions, 'now' | 'engineBuild' | 'engine'> & { warnings?: string[] } = {}) {
  const written: Written[] = [];
  const updated: Array<{ externalId: string; Title: string }> = [];
  const schemas = new Map<string, string[]>();
  const notes = notesModule(written, schemas, { updated, ...(warnings === undefined ? {} : { warnings }) });
  const host = createEmbeddedHost({ modules: [notes], ...options, moduleHost: () => ({ validateResults: true }) });
  return { host, notes, written, updated, schemas };
}

describe('the embedded host', () => {
  it("runs only the listens an arrival fires: its tenant's, on the connection it came for", async () => {
    const { host, notes, written } = setup();
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    await host.connect('acme', { name: 'south', module: notes, credential: { book: 'acme-south' } });
    await host.connect('globex', { name: 'north', module: notes, credential: { book: 'globex-north' } });
    expect(await host.save('acme', { name: 'n', source: copier('north', 'N') })).toEqual({ saved: true, listens: 1 });
    expect(await host.save('acme', { name: 's', source: copier('south', 'S') })).toEqual({ saved: true, listens: 1 });
    expect(await host.save('globex', { name: 'n', source: copier('north', 'G') })).toEqual({ saved: true, listens: 1 });

    // For one connection: only its listen, writing through its own credential.
    const north = (await host.dispatch('acme', { adapterType: 'notes', connection: 'north', arrivals: [noteArrived('one')] })).runs;
    expect(north.map(({ program, outcome }) => ({ program, ok: outcome.ok }))).toEqual([{ program: 'n', ok: true }]);
    expect(written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: 'N one' }]);

    // For the module's install: every connection's listens, the tenant's only.
    written.length = 0;
    await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('two')] });
    expect(written).toEqual([
      { tenant: 'acme', book: 'acme-north', Title: 'N two' },
      { tenant: 'acme', book: 'acme-south', Title: 'S two' },
    ]);

    // An arrival on an edge no listen is on, or from another module, runs nothing.
    expect((await host.dispatch('acme', { adapterType: 'notes', arrivals: [{ ...noteArrived('x'), edge: 'Comments', key: 'note:n1' }] })).runs).toEqual([]);
    await expect(host.dispatch('acme', { adapterType: 'crm', arrivals: [noteArrived('x')] })).rejects.toThrow('no module for adapter type "crm": add it to the host\'s modules');
  });

  it('a run draws at random from the seed its run entry gives it, as every host draws, and keeps it in its facts', async () => {
    const store = memoryEmbeddedHostStore();
    const host = createEmbeddedHost({ modules: [], store, moduleHost: () => ({ validateResults: true }) });
    const source = `function roll(run: <manual-[:Invocations]->>) {
  return Number.random(1000000)
}

listen to manual-[:Invocations]-> fire roll
`;
    expect(await host.save('acme', { name: 'roll', source })).toEqual({ saved: true, listens: 1 });
    for (const seed of [42, 7]) {
      const [ran] = await host.run('acme', { program: 'roll', readsReturned: true, seed });
      expect(firstDraw(seed, 1000000)).toBe(ROLLED[seed]);
      expect(ran?.outcome).toMatchObject({ ok: true, returned: ROLLED[seed] });
      expect((await store.runs.get(ran?.runId ?? ''))?.input.seed).toBe(seed);
    }
    // Given none, each run gets a fresh one, kept as given.
    const [fresh] = await host.run('acme', { program: 'roll', readsReturned: true });
    const kept = (await store.runs.get(fresh?.runId ?? ''))?.input.seed;
    expect(Number.isSafeInteger(kept)).toBe(true);
    expect(fresh?.outcome).toMatchObject({ ok: true, returned: firstDraw(Number(kept), 1000000) });
    await expect(host.run('acme', { program: 'roll', seed: 1.5 })).rejects.toThrow('seed 1.5: a whole number from 0 to 9007199254740991');
  });

  it('a write to the fired parameter updates the record that arrived, through updateRecord', async () => {
    const { host, notes, written, updated } = setup();
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    const source = `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function seen(note: <book-[:Note]->>) {
  write note { Title: "Seen \${note.Title}" }
}

listen to book-[:Note]-> fire seen
`;
    expect(await host.save('acme', { name: 'seen', source })).toEqual({ saved: true, listens: 1 });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
    expect(fired?.outcome).toMatchObject({ ok: true });
    expect(updated).toEqual([{ externalId: 'n1', Title: 'Seen one' }]);
    expect(written).toEqual([]);
  });

  it('hands a function and a closure whose parameter a record type the file declares types the record they are called with', async () => {
    const { host, notes, written } = setup();
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    const source = `import { notes } from adapters
import { north } from credentials

book = connect notes using north

type Deal = <{ name: text, heat: number }>

function hot(d: <Deal>): <number> {
  return d.heat * 2
}

function copy(note: <book-[:Note]->>) {
  r = { name: "a", heat: 1 }
  warm = (d: <Deal>) => d.heat * 3
  write book-[:Note]-> { Title: "\${hot(r)} \${warm(r)}" }
}

listen to book-[:Note]-> fire copy
`;
    expect(await host.save('acme', { name: 'deal', source })).toEqual({ saved: true, listens: 1 });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
    expect(fired?.outcome).toMatchObject({ ok: true });
    expect(written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: '2 3' }]);
  });

  it("runs the number built ins modelled on Gleam's, absent where Gleam answers an error", async () => {
    const { host, notes, written } = setup();
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    const source = `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function powered(note: <book-[:Note]->>) {
  write book-[:Note]-> { Title: "\${Number.pow(2, 10) ?? 0} \${Number.toBaseText(255, 16) ?? ""} \${Number.sqrt(-4) ?? -1}" }
}

listen to book-[:Note]-> fire powered
`;
    expect(await host.save('acme', { name: 'powered', source })).toEqual({ saved: true, listens: 1 });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
    expect(fired?.outcome).toMatchObject({ ok: true });
    expect(written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: '1024 FF -1' }]);
  });

  it("runs the list built ins modelled on Gleam's, absent where Gleam answers an error", async () => {
    const { host, notes, written } = setup();
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    const source = `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function listed(note: <book-[:Note]->>) {
  xs = ["a", "b", "c", "d"]
  write book-[:Note]-> { Title: "\${Text.join(List.take(List.reverse(xs), 2), ",")} \${count(List.permutations(xs))} \${count(List.rest(List.take(xs, 0)) ?? ["none"])} \${List.keyFind([["a", 1]], "a") ?? 0}" }
}

listen to book-[:Note]-> fire listed
`;
    expect(await host.save('acme', { name: 'listed', source })).toEqual({ saved: true, listens: 1 });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
    expect(fired?.outcome).toMatchObject({ ok: true });
    expect(written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: 'd,c 24 1 1' }]);
  });

  it("runs the text built ins modelled on Gleam's, counting a flag and an accent written as two code points as one character each", async () => {
    const { host, notes, written } = setup();
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    const source = `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function texted(note: <book-[:Note]->>) {
  cafe = "Café"
  write book-[:Note]-> { Title: "\${Text.length("🇩🇪")} \${Text.length(cafe)} \${Text.reverse(cafe)} \${Text.padStart("🇩🇪", 3, "-")} \${Text.slice(cafe, -1)} \${Text.endsWith(cafe, "e") ? "cut" : "whole"} \${"a" < "b" ? "before" : "after"}" }
}

listen to book-[:Note]-> fire texted
`;
    expect(await host.save('acme', { name: 'texted', source })).toEqual({ saved: true, listens: 1 });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
    expect(fired?.outcome).toMatchObject({ ok: true });
    expect(written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: '1 4 éfaC --🇩🇪 é whole before' }]);
  });

  it("runs the URL built ins modelled on Gleam's, absent where Gleam answers an error", async () => {
    const { host, notes, written } = setup();
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    const source = `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function linked(note: <book-[:Note]->>) {
  write book-[:Note]-> { Title: "\${Url.merge("https://acme.com/a/b", "../c") ?? ""} \${Url.percentEncode("a b&c")} \${Url.percentDecode("%zz") ?? "broken"} \${count(Url.parseQuery("x=1&y=2") ?? [])}" }
}

listen to book-[:Note]-> fire linked
`;
    expect(await host.save('acme', { name: 'linked', source })).toEqual({ saved: true, listens: 1 });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
    expect(fired?.outcome).toMatchObject({ ok: true });
    expect(written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: 'https://acme.com/c a%20b%26c broken 2' }]);
  });

  it('runs List.indexMap, handing its function each member and its position', async () => {
    const { host, notes, written } = setup();
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    const source = `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function listed(note: <book-[:Note]->>) {
  numbered = List.indexMap(["a", "b", "c"], (x, i) => "\${i}\${x}")
  write book-[:Note]-> { Title: Text.join(numbered, " ") }
}

listen to book-[:Note]-> fire listed
`;
    expect(await host.save('acme', { name: 'listed', source })).toEqual({ saved: true, listens: 1 });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
    expect(fired?.outcome).toMatchObject({ ok: true });
    expect(written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: '0a 1b 2c' }]);
  });

  describe('engineBuild', () => {
    afterAll(() => {
      useEngineBuild('speed');
    });

    /** One run of a program that computes before it writes, with the trace it left. */
    async function runOn(engineBuild: 'speed' | 'small') {
      const trace: MovementTraceEntry[] = [];
      const { host, notes, written } = setup({ engineBuild, engine: { trace: appendingInto(trace) }, warnings: ['the title was shortened'] });
      await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
      const source = `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function listed(note: <book-[:Note]->>) {
  numbered = List.indexMap(["a", "b", "c"], (x, i) => "\${i}\${x}")
  write book-[:Note]-> { Title: Text.join(numbered, " ") }
}

listen to book-[:Note]-> fire listed
`;
      expect(await host.save('acme', { name: 'listed', source })).toEqual({ saved: true, listens: 1 });
      const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
      return { outcome: fired?.outcome, written, trace };
    }

    it('runs a program on the size build with the same result and the same trace as on the default', async () => {
      const speed = await runOn('speed');
      const small = await runOn('small');
      expect(small.outcome).toMatchObject({ ok: true });
      expect(small.written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: '0a 1b 2c' }]);
      expect(small.written).toEqual(speed.written);
      expect(small.trace.length).toBeGreaterThan(0);
      expect(small.trace).toEqual(speed.trace);
    });
  });

  it('parks a run that sleeps, and the tick past its wake steps it on to its write', async () => {
    let now = new Date('2026-10-27T09:00:00.000Z');
    const { host, notes, written } = setup({ now: () => now });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    await host.save('acme', { name: 'later', source: copier('north', 'Later', 'await sleep(1h)\n  ') });

    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
    expect(fired.outcome).toEqual({ ok: true, writes: [], spentMicrodollars: 0, parked: true });

    now = new Date('2026-10-27T09:30:00.000Z');
    expect(await host.tick()).toEqual([]);
    expect(written).toEqual([]);

    const [stepped, ...more] = await host.tick(new Date('2026-10-27T10:00:01.000Z'));
    expect(more).toEqual([]);
    expect(stepped).toMatchObject({ runId: fired.runId, tenant: 'acme', program: 'later', movement: 'copy', outcome: { ok: true, parked: false } });
    expect(written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: 'Later one' }]);
    expect(await host.tick(new Date('2026-10-28T00:00:00.000Z'))).toEqual([]);
  });

  it('parks a run that awaits a comment, and the comment arriving steps it on to its write, binding what arrived', async () => {
    const { host, notes, written } = setup();
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    expect(await host.save('acme', { name: 'reply', source: copier('north', 'Re', 'said = await note-[:Comments]->\n  ').replace('${note.Title}', '${said.Body}') })).toEqual({
      saved: true,
      listens: 1,
    });

    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
    expect(fired.outcome).toEqual({ ok: true, writes: [], spentMicrodollars: 0, parked: true });
    // Nothing arrived on another note, or for another tenant.
    const comment = { edge: 'Comments', identity: 'c1', landing: { recordId: 'c1', recordType: 'Comment', fields: { Id: 'c1', Body: 'lunch?' } } };
    expect((await host.dispatch('acme', { adapterType: 'notes', arrivals: [{ ...comment, key: 'note:n2' }] })).runs).toEqual([]);
    await expect(host.dispatch('globex', { adapterType: 'notes', arrivals: [{ ...comment, key: 'note:n1' }] })).rejects.toThrow('tenant globex has no "notes" connection: its delivery runs nothing');
    expect(await host.tick()).toEqual([]);
    expect(written).toEqual([]);

    const [stepped, ...more] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [{ ...comment, key: 'note:n1' }] })).runs;
    expect(more).toEqual([]);
    expect(stepped).toMatchObject({ runId: fired.runId, program: 'reply', outcome: { ok: true, parked: false } });
    expect(written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: 'Re lunch?' }]);
    // A sender's retry of the same comment wakes nothing.
    expect((await host.dispatch('acme', { adapterType: 'notes', arrivals: [{ ...comment, key: 'note:n1' }] })).runs).toEqual([]);
  });

  it('a tick forgets the arrivals no run awaits; a re-send within the hour is still a repeat', async () => {
    let now = new Date('2026-10-27T09:00:00.000Z');
    const store = memoryEmbeddedHostStore({ now: () => now.getTime() });
    const notes = notesModule([], new Map());
    const host = createEmbeddedHost({ modules: [notes], store, now: () => now, moduleHost: () => ({ validateResults: true }) });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    const comment = (identity: string) => ({ edge: 'Comments', key: 'note:n9', identity, landing: { recordId: identity, recordType: 'Comment', fields: { Id: identity, Body: 'hi' } } });
    await host.dispatch('acme', { adapterType: 'notes', arrivals: [comment('old')] });
    now = new Date('2026-10-27T09:30:00.000Z');
    await host.dispatch('acme', { adapterType: 'notes', arrivals: [comment('recent')] });

    expect(await host.tick()).toEqual([]);
    expect(await store.runHost.waits.sweep({ limit: 100 })).toEqual({ swept: 0 });
    // The entries went; their identities stay for the hour, so a retry logs nothing.
    await host.dispatch('acme', { adapterType: 'notes', arrivals: [comment('recent')] });
    expect(await store.runHost.waits.mark()).toBe(2);
  });

  it("a tick between a starting run's mark and the wait it opens from there forgets no arrival logged in between", async () => {
    const written: Written[] = [];
    // The delivery asks first, for the wait it opens as it is kept; then the
    // run, from the delivery's mark, asks for its wait's key.
    let keying: () => void = () => {};
    const asked = new Promise<void>((resolve) => (keying = resolve));
    let answer: () => void = () => {};
    const answered = new Promise<void>((resolve) => (answer = resolve));
    let asks = 0;
    const notes = notesModule(written, new Map(), {
      keying: async () => {
        asks += 1;
        if (asks < 2) return;
        keying();
        await answered;
      },
    });
    const host = createEmbeddedHost({ modules: [notes], moduleHost: () => ({ validateResults: true }) });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    await host.save('acme', { name: 'reply', source: copier('north', 'Re', 'said = await new note-[:Comments]->\n  ').replace('${note.Title}', '${said.Body}') });

    const firing = host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] });
    await asked;
    const comment = { edge: 'Comments', key: 'note:n1', identity: 'c1', landing: { recordId: 'c1', recordType: 'Comment', fields: { Id: 'c1', Body: 'lunch?' } } };
    expect((await host.dispatch('acme', { adapterType: 'notes', arrivals: [comment] })).runs).toEqual([]);
    expect(await host.tick()).toEqual([]);
    answer();

    const [fired] = (await firing).runs;
    expect(fired.outcome).toMatchObject({ ok: true, parked: false });
    expect(written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: 'Re lunch?' }]);
  });

  it("steps only the arriving tenant's woken runs: another tenant's wake stays due for its own step", async () => {
    const store = memoryEmbeddedHostStore();
    const written: Written[] = [];
    const notes = notesModule(written, new Map());
    const host = createEmbeddedHost({ modules: [notes], store, moduleHost: () => ({ validateResults: true }) });
    const reply = copier('north', 'Re', 'said = await note-[:Comments]->\n  ').replace('${note.Title}', '${said.Body}');
    for (const tenant of ['acme', 'globex']) {
      await host.connect(tenant, { name: 'north', module: notes, credential: { book: `${tenant}-north` } });
      await host.save(tenant, { name: 'reply', source: reply });
    }
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
    const comment = { edge: 'Comments', key: 'note:n1', identity: 'c1', landing: { recordId: 'c1', recordType: 'Comment', fields: { Id: 'c1', Body: 'lunch?' } } };

    // Another process holds acme's run: its wake goes back, due.
    const held = await store.runHost.leases.claim({ runId: fired.runId, ttlMs: 60_000 });
    expect(held).not.toBeNull();
    expect((await host.dispatch('acme', { adapterType: 'notes', arrivals: [comment] })).runs).toEqual([]);
    if (held !== null) await store.runHost.leases.release({ runId: fired.runId, token: held.token });

    expect((await host.dispatch('globex', { adapterType: 'notes', arrivals: [{ ...comment, identity: 'c2' }] })).runs).toEqual([]);
    expect(written).toEqual([]);
    const [stepped, ...more] = await host.tick();
    expect(more).toEqual([]);
    expect(stepped).toMatchObject({ runId: fired.runId, tenant: 'acme', outcome: { ok: true, parked: false } });
    expect(written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: 'Re lunch?' }]);
  });

  it('settles a race whose arm won before its drain died: the race is owed, and the tick settles it', async () => {
    const store = memoryEmbeddedHostStore();
    const owedRaces = store.runHost.parks.owedRaces;
    let dies = false;
    store.runHost.parks.owedRaces = async (input) => {
      if (!dies) return owedRaces(input);
      dies = false;
      throw new Error('the drain died');
    };
    const written: Written[] = [];
    const notes = notesModule(written, new Map());
    const host = createEmbeddedHost({ modules: [notes], store, moduleHost: () => ({ validateResults: true }) });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    const raced = `r = race(
    () => {
      said = await note-[:Comments]->
      return said.Body
    },
    () => {
      await sleep(1h)
      return "slept"
    },
  )
  `;
    const source = copier('north', 'Re', raced).replace('${note.Title}', '${coalesce(r[0], "-")}/${coalesce(r[1], "-")}');
    expect(await host.save('acme', { name: 'raced', source })).toEqual({ saved: true, listens: 1 });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
    expect(fired.outcome).toMatchObject({ ok: true, parked: true });

    const comment = { edge: 'Comments', key: 'note:n1', identity: 'c1', landing: { recordId: 'c1', recordType: 'Comment', fields: { Id: 'c1', Body: 'lunch?' } } };
    dies = true;
    await expect(host.dispatch('acme', { adapterType: 'notes', arrivals: [comment] })).rejects.toThrow('the drain died');
    expect(written).toEqual([]);
    expect((await owedRaces({ runId: fired.runId })).length).toBe(1);

    const [settled, ...more] = await host.tick();
    expect(more).toEqual([]);
    expect(settled).toMatchObject({ runId: fired.runId, outcome: { ok: true, parked: false } });
    expect(written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: 'Re lunch?/-' }]);
    expect(await owedRaces({ runId: fired.runId })).toEqual([]);
    expect(await store.runHost.runStatus({ runId: fired.runId })).toBe('completed');
    // The losing arm's sleep went with the race: its wake steps nothing.
    expect(await host.tick(new Date(Date.now() + 2 * 3_600_000))).toEqual([]);
  });

  it("leaves a run parked when its step's last write finds the lease lost: the wake retries, and the run completes under its next holder", async () => {
    const store = memoryEmbeddedHostStore();
    const { leases, parks } = store.runHost;
    const commitSegment = parks.commitSegment;
    // Another process takes the run over just before the step's end is
    // written: the write, fenced by the lease the step lost, writes nothing.
    let takeOver = false;
    let theirs: string | undefined;
    parks.commitSegment = async (input) => {
      if (takeOver && input.resumed !== null && input.fence !== undefined) {
        takeOver = false;
        await leases.release({ runId: input.runId, token: input.fence });
        theirs = (await leases.claim({ runId: input.runId, ttlMs: 60_000 }))?.token;
      }
      return commitSegment(input);
    };
    const written: Written[] = [];
    const notes = notesModule(written, new Map());
    const host = createEmbeddedHost({ modules: [notes], store, moduleHost: () => ({ validateResults: true }) });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    await host.save('acme', { name: 'reply', source: copier('north', 'Re', 'said = await note-[:Comments]->\n  ').replace('${note.Title}', '${said.Body}') });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
    const comment = { edge: 'Comments', key: 'note:n1', identity: 'c1', landing: { recordId: 'c1', recordType: 'Comment', fields: { Id: 'c1', Body: 'lunch?' } } };

    takeOver = true;
    await host.dispatch('acme', { adapterType: 'notes', arrivals: [comment] });
    expect(theirs).toBeDefined();
    expect(await store.runHost.runStatus({ runId: fired.runId })).toBe('parked');
    expect((await parks.leaves({ runId: fired.runId, parkedOnly: true })).length).toBe(1);
    // Its wake went back due: held by the other process, it is busy again.
    expect(await host.tick()).toEqual([]);
    if (theirs !== undefined) await leases.release({ runId: fired.runId, token: theirs });

    // The segment whose end was never written runs again under the next
    // holder, and that end completes the run.
    const [stepped, ...more] = await host.tick();
    expect(more).toEqual([]);
    expect(stepped).toMatchObject({ runId: fired.runId, outcome: { ok: true, parked: false } });
    expect(written).toEqual([
      { tenant: 'acme', book: 'acme-north', Title: 'Re lunch?' },
      { tenant: 'acme', book: 'acme-north', Title: 'Re lunch?' },
    ]);
    expect(await store.runHost.runStatus({ runId: fired.runId })).toBe('completed');
    expect(await parks.leaves({ runId: fired.runId })).toEqual([]);
  });

  it('steps no run that is no longer parked: its row goes, and the run is left as it is', async () => {
    const store = memoryEmbeddedHostStore();
    const written: Written[] = [];
    const notes = notesModule(written, new Map());
    const host = createEmbeddedHost({ modules: [notes], store, moduleHost: () => ({ validateResults: true }) });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    await host.save('acme', { name: 'reply', source: copier('north', 'Re', 'said = await note-[:Comments]->\n  ').replace('${note.Title}', '${said.Body}') });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
    // The run failed meanwhile, before its leaves were torn down.
    await store.runHost.parks.commitSegment({ runId: fired.runId, teamId: 'acme', resumed: null, joins: [], parks: [], settle: { status: 'failed', outcome: null, at: new Date().toISOString() } });

    const comment = { edge: 'Comments', key: 'note:n1', identity: 'c1', landing: { recordId: 'c1', recordType: 'Comment', fields: { Id: 'c1', Body: 'lunch?' } } };
    expect((await host.dispatch('acme', { adapterType: 'notes', arrivals: [comment] })).runs).toEqual([]);
    expect(written).toEqual([]);
    expect(await store.runHost.runStatus({ runId: fired.runId })).toBe('failed');
    expect((await store.runHost.parks.leaves({ runId: fired.runId, parkedOnly: true })).length).toBe(1);
    expect(await store.runHost.work.claimDue({ limit: 10, leaseMs: 60_000 })).toEqual([]);
  });

  it("settles a run in its step's end: a process that dies right after that write leaves the run completed, not parked with nothing to wake it", async () => {
    const store = memoryEmbeddedHostStore();
    const { parks } = store.runHost;
    const commitSegment = parks.commitSegment;
    let dies = false;
    parks.commitSegment = async (input) => {
      const wakes = await commitSegment(input);
      if (dies && input.resumed !== null) {
        dies = false;
        throw new Error('the process died');
      }
      return wakes;
    };
    const written: Written[] = [];
    const notes = notesModule(written, new Map());
    const host = createEmbeddedHost({ modules: [notes], store, moduleHost: () => ({ validateResults: true }) });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    await host.save('acme', { name: 'reply', source: copier('north', 'Re', 'said = await note-[:Comments]->\n  ').replace('${note.Title}', '${said.Body}') });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
    expect(await store.runHost.runStatus({ runId: fired.runId })).toBe('parked');

    const comment = { edge: 'Comments', key: 'note:n1', identity: 'c1', landing: { recordId: 'c1', recordType: 'Comment', fields: { Id: 'c1', Body: 'lunch?' } } };
    dies = true;
    await expect(host.dispatch('acme', { adapterType: 'notes', arrivals: [comment] })).rejects.toThrow('the process died');
    expect(written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: 'Re lunch?' }]);
    expect(await store.runHost.runStatus({ runId: fired.runId })).toBe('completed');
    expect(await parks.leaves({ runId: fired.runId })).toEqual([]);
  });

  it('steps nothing for a timer row of a run that ended, and never arms it again', async () => {
    let now = new Date('2026-10-27T09:00:00.000Z');
    const store = memoryEmbeddedHostStore({ now: () => now.getTime() });
    const written: Written[] = [];
    const notes = notesModule(written, new Map());
    const host = createEmbeddedHost({ modules: [notes], store, now: () => now, moduleHost: () => ({ validateResults: true }) });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    await host.save('acme', { name: 'later', source: copier('north', 'Later', 'await sleep(1h)\n  ') });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] })).runs;
    // The run failed meanwhile, before its timer leaf was torn down.
    await store.runHost.parks.commitSegment({ runId: fired.runId, teamId: 'acme', resumed: null, joins: [], parks: [], settle: { status: 'failed', outcome: null, at: now.toISOString() } });

    now = new Date('2026-10-27T10:00:01.000Z');
    expect(await host.tick()).toEqual([]);
    expect(written).toEqual([]);
    expect(await store.runHost.runStatus({ runId: fired.runId })).toBe('failed');
    expect((await store.runHost.parks.leaves({ runId: fired.runId, parkedOnly: true })).length).toBe(1);
    expect(await store.runHost.work.claimDue({ limit: 10, leaseMs: 60_000, dueBy: '2026-10-30T00:00:00.000Z' })).toEqual([]);
  });

  it('a row that throws is the error thrown, though a release after it fails; the rows after it go back as never attempted', async () => {
    let now = new Date('2026-10-27T09:00:00.000Z');
    const store = memoryEmbeddedHostStore({ now: () => now.getTime() });
    const released: Array<{ kind: string; why: string | undefined }> = [];
    store.runHost.work.release = async (work) => {
      released.push({ kind: work.kind, why: work.why });
      throw new Error('the store is down');
    };
    const notes = notesModule([], new Map());
    const host = createEmbeddedHost({ modules: [notes], store, now: () => now, moduleHost: () => ({ validateResults: true }) });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    await host.save('acme', { name: 'later', source: copier('north', 'Later', 'await sleep(1h)\n  ') });
    await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] });
    await store.runHost.work.enqueue({ kind: 'wake_await', key: 'wake_await:malformed', payload: {}, dueAt: '2026-10-27T09:30:00.000Z' });

    now = new Date('2026-10-27T10:00:01.000Z');
    await expect(host.tick()).rejects.toThrow('names no wait');
    expect(released).toEqual([{ kind: 'resume_timer', why: 'busy' }]);
  });

  it('a row that throws stays leased; the rows claimed after it go back due at once', async () => {
    let now = new Date('2026-10-27T09:00:00.000Z');
    const store = memoryEmbeddedHostStore({ now: () => now.getTime() });
    const written: Written[] = [];
    const notes = notesModule(written, new Map());
    const host = createEmbeddedHost({ modules: [notes], store, now: () => now, moduleHost: () => ({ validateResults: true }) });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    await host.save('acme', { name: 'later', source: copier('north', 'Later', 'await sleep(1h)\n  ') });
    await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('one')] });
    // A wake whose payload names no wait, due before the run's timer.
    await store.runHost.work.enqueue({ kind: 'wake_await', key: 'wake_await:malformed', payload: {}, dueAt: '2026-10-27T09:30:00.000Z' });

    now = new Date('2026-10-27T10:00:01.000Z');
    await expect(host.tick()).rejects.toThrow('names no wait');
    expect(written).toEqual([]);
    const due = await store.runHost.work.claimDue({ limit: 10, leaseMs: 60_000 });
    expect(due.map((row) => row.kind)).toEqual(['resume_timer']);
  });

  it("rebuilds a tenant's catalog when it reconnects, or when its schema changes", async () => {
    const { host, notes, schemas } = setup();
    const tagged = (connection: string) => copier(connection, 'T').replace('{ Title:', '{ Tag: "x", Title:');
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    expect(await host.save('acme', { name: 'tagged', source: tagged('north') })).toMatchObject({ saved: false });

    // The schema changed underneath: the cached catalog holds until told.
    schemas.set('acme', ['Tag']);
    expect(await host.save('acme', { name: 'tagged', source: tagged('north') })).toMatchObject({ saved: false });
    host.schemaChanged('acme');
    expect(await host.save('acme', { name: 'tagged', source: tagged('north') })).toEqual({ saved: true, listens: 1 });

    // Reconnecting rebuilds it too: Tag dropped meanwhile, the program no longer checks.
    schemas.delete('acme');
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north-2' } });
    expect(await host.save('acme', { name: 'tagged2', source: tagged('north') })).toMatchObject({ saved: false });

    // A new connection is in the catalog at once; a dropped one is gone.
    expect(await host.save('acme', { name: 'east', source: copier('east', 'E') })).toMatchObject({ saved: false });
    await host.connect('acme', { name: 'east', module: notes, credential: { book: 'acme-east' } });
    expect(await host.save('acme', { name: 'east', source: copier('east', 'E') })).toEqual({ saved: true, listens: 1 });
    await host.disconnect('acme', 'east');
    const refused = await host.save('acme', { name: 'east2', source: copier('east', 'E') });
    expect(refused.saved ? '' : refused.problems.join('\n')).toMatch(/MOV_IMPORT_UNKNOWN/);
  });

  it("runs one program now through the run host's manual unit, its text the Invocation's Text", async () => {
    const { host, notes, written } = setup();
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    const source = `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function file(run: <manual-[:Invocations]->>) {
  write book-[:Note]-> { Title: "Filed \${run.Text}" }
}

listen to manual-[:Invocations]-> fire file
`;
    expect(await host.save('acme', { name: 'file', source })).toEqual({ saved: true, listens: 1 });
    expect(await host.save('acme', { name: 'copy', source: copier('north', 'C') })).toEqual({ saved: true, listens: 1 });

    const [ran, ...more] = await host.run('acme', { program: 'file', text: 'by hand' });
    expect(more).toEqual([]);
    expect(ran).toMatchObject({ tenant: 'acme', program: 'file', movement: 'file', outcome: { ok: true, parked: false } });
    expect(written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: 'Filed by hand' }]);

    // A program with no manual listen, or none saved by that name, runs nothing.
    expect(await host.run('acme', { program: 'copy' })).toEqual([]);
    expect(await host.run('globex', { program: 'file' })).toEqual([]);
  });

  it("hands a manual run that asks what its function returned, and keeps it in no store", async () => {
    const store = memoryEmbeddedHostStore();
    const committed: unknown[] = [];
    const commit = store.runHost.parks.commitSegment.bind(store.runHost.parks);
    jest.spyOn(store.runHost.parks, 'commitSegment').mockImplementation(async (segment) => {
      committed.push(segment.settle);
      return commit(segment);
    });
    const written: Written[] = [];
    const notes = notesModule(written, new Map());
    const host = createEmbeddedHost({ modules: [notes], store, moduleHost: () => ({ validateResults: true }) });
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    const program = (body: string) => `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function go(run: <manual-[:Invocations]->>) {
  ${body}
}

listen to manual-[:Invocations]-> fire go
`;
    await host.save('acme', { name: 'done', source: program('return "done"') });
    await host.save('acme', { name: 'later', source: program('await sleep(1h)\n  return "late"') });

    const [done] = await host.run('acme', { program: 'done', readsReturned: true });
    expect(done?.outcome).toMatchObject({ ok: true, parked: false, returned: 'done' });
    // The same run's end, as the store was handed it and as it reads back, holds no value.
    expect(committed).toHaveLength(1);
    expect(JSON.stringify(committed)).not.toContain('returned');
    expect(committed[0]).toMatchObject({ status: 'completed', outcome: { ok: true, parked: false } });
    expect(JSON.stringify(await store.runs.get(done?.runId ?? ''))).not.toContain('returned');

    // Not asked: nothing of it.
    const [unasked] = await host.run('acme', { program: 'done' });
    expect(unasked?.outcome).toMatchObject({ ok: true, parked: false });
    expect(unasked !== undefined && unasked.outcome.ok && 'returned' in unasked.outcome).toBe(false);

    const [later] = await host.run('acme', { program: 'later', readsReturned: true });
    expect(later?.outcome).toMatchObject({ ok: true, parked: true });
    expect(later !== undefined && later.outcome.ok && 'returned' in later.outcome).toBe(false);
  });

  it('refuses a readsReturned that is neither true nor false, by name', async () => {
    const { host } = setup();
    await expect(host.run('acme', { program: 'done', readsReturned: 1 as unknown as boolean })).rejects.toThrow(/readsReturned must be true or false/);
  });

  it('hands back nothing a run fired by a listen returned', async () => {
    const { host, notes, written } = setup();
    await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
    await host.save('acme', { name: 'n', source: copier('north', 'N').replace('}\n\nlisten to', '  return "copied"\n}\n\nlisten to') });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', connection: 'north', arrivals: [noteArrived('one')] })).runs;
    expect(written).toEqual([{ tenant: 'acme', book: 'acme-north', Title: 'N one' }]);
    expect(fired?.outcome).toMatchObject({ ok: true, parked: false });
    expect(fired !== undefined && fired.outcome.ok && 'returned' in fired.outcome).toBe(false);
  });

  it('refuses to start with MOVEMENT_MAX_RETURNED_DEPTH set to nonsense, naming it', () => {
    const before = process.env.MOVEMENT_MAX_RETURNED_DEPTH;
    process.env.MOVEMENT_MAX_RETURNED_DEPTH = '501';
    try {
      expect(() => setup()).toThrow('MOVEMENT_MAX_RETURNED_DEPTH="501" is more than 500');
    } finally {
      if (before === undefined) delete process.env.MOVEMENT_MAX_RETURNED_DEPTH;
      else process.env.MOVEMENT_MAX_RETURNED_DEPTH = before;
    }
  });

  it('refuses a module that is not among its modules', async () => {
    const { host } = setup();
    const other = notesModule([], new Map());
    await expect(host.connect('acme', { name: 'north', module: other, credential: { book: 'b' } })).rejects.toThrow(/not among the host's modules/);
  });

  it('two modules of one adapter type are refused, naming both', () => {
    const bare = notesModule([], new Map());
    const packaged = notesModule([], new Map());
    expect(() => createEmbeddedHost({ modules: [{ module: packaged, package: '@acme/notes' }, bare] })).toThrow(
      'two modules have the adapter type "notes": @acme/notes and notes. Keep one of them.',
    );
    expect(() => createEmbeddedHost({ modules: [bare, bare] })).toThrow('two modules have the adapter type "notes": notes and notes. Keep one of them.');
  });

  it('the adapter type two modules share is escaped in the refusal', () => {
    const bare = notesModule([], new Map());
    const forged = { ...bare, manifest: { ...bare.manifest, adapterType: 'a\nb' } };
    expect(() => createEmbeddedHost({ modules: [forged, { module: forged, package: '@acme/notes' }] })).toThrow(
      'two modules have the adapter type "a\\u{a}b": a\\u{a}b and @acme/notes. Keep one of them.',
    );
  });
});
