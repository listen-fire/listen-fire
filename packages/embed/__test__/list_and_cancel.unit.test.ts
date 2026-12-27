// The embedded host's two entries over a run's life: `unfinishedRuns` lists a
// program's runs that have not finished, from the store alone, and `cancel`
// stops one by its id. A waiting run is cancelled by a change in the store
// that parses nothing; a run in a step is stamped, and the engine's cancel
// question reads the stamp. A cancel and a wake of one run race for the run's
// lease in the store: exactly one wins.

import { createHash } from 'node:crypto';

import type { Adapter } from 'movement-engine/public/adapter';
import { BASE_RUNTIME_CAPABILITIES, type Arrival } from 'engine-contracts';
import { defineModule, type AdapterModuleMethods, type ModuleContext } from 'module-kit';

import { createEmbeddedHost, memoryEmbeddedHostStore, type EmbeddedHostOptions, type EmbeddedHostStore } from '..';

/** Notes: `Note` on the root edge, its `Comments` heard as they are said.
 *  Every write is kept in `written`; `beforeWrite`, when given, is awaited
 *  before each write lands. */
function notesModule(written: string[], hooks: { beforeWrite?: () => Promise<void> } = {}) {
  const create = (_ctx: ModuleContext): AdapterModuleMethods => {
    const adapter: Adapter = {
      adapterType: 'notes',
      supportedTriggers: ['webhook'],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => [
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
          fields: [{ fieldId: 'Title', displayName: 'Title', kind: 'string' as const, writable: true, required: false }],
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
        await hooks.beforeWrite?.();
        written.push(String(fields.Title));
        return { adapterType: 'notes', externalId: `note-${written.length}`, recordType, data: { ...fields } };
      },
      updateRecord: async () => {
        throw new Error('not used');
      },
      deleteRecord: async () => {
        throw new Error('not used');
      },
      arrivals: {
        awaitKeys: async ({ heads }) => heads.map((head) => ({ key: `note:${head.recordId}` })),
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
      methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord', 'awaitKeys'],
      declaredCredentials: ['notes'],
      introspectedSchema: true,
    },
    credentials: [{ name: 'notes', kind: 'static', fields: [{ name: 'book' }] }],
    create,
  });
}

/** A program that copies each new note, prefixed, after `body`. */
function copier(prefix: string, body = ''): string {
  return `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function copy(note: <book-[:Note]->>) {
  ${body}write book-[:Note]-> { Title: "${prefix} \${note.Title}" }
}

listen to book-[:Note]-> fire copy
`;
}

const SLEEPS = 'await sleep(1h)\n  ';
const AWAITS = 'said = await note-[:Comments]->\n  ';

function noteArrived(identity: string): Arrival {
  return { edge: 'Note', identity, version: identity, landing: { recordId: identity, recordType: 'Note', fields: { Title: identity } } };
}

function commentOn(note: string, identity: string): Arrival {
  return { edge: 'Comments', key: `note:${note}`, identity, landing: { recordId: identity, recordType: 'Comment', fields: { Id: identity, Body: 'hi' } } };
}

function sha256(text: string): string {
  return `sha256:${createHash('sha256').update(text, 'utf8').digest('hex')}`;
}

const NINE = new Date('2026-12-27T09:00:00.000Z');
const LATER = new Date('2026-12-27T11:00:00.000Z');

/** A store whose run ends are kept as written (`ends`), so a test reads the
 *  record a run's end leaves. */
function recordingStore(): { store: EmbeddedHostStore; ends: Map<string, unknown> } {
  const store = memoryEmbeddedHostStore({ now: () => NINE.getTime() });
  const ends = new Map<string, unknown>();
  const commitSegment = store.runHost.parks.commitSegment;
  store.runHost.parks.commitSegment = async (input) => {
    if (input.settle !== null) ends.set(input.runId, { status: input.settle.status, outcome: input.settle.outcome });
    return commitSegment(input);
  };
  return { store, ends };
}

async function connected(options: Partial<EmbeddedHostOptions> & { written?: string[]; beforeWrite?: () => Promise<void> } = {}) {
  const written = options.written ?? [];
  const notes = notesModule(written, options.beforeWrite !== undefined ? { beforeWrite: options.beforeWrite } : {});
  const host = createEmbeddedHost({ now: () => NINE, ...options, modules: [notes], moduleHost: () => ({ validateResults: true }) });
  await host.connect('acme', { name: 'north', module: notes, credential: { book: 'acme-north' } });
  return { host, written, notes };
}

/** Which sets of the process hold `runId` right now, found by watching every
 *  set it is added to: the host keeps the ids it stamped in memory and shows
 *  no view of them, and what it must not keep is exactly that. */
function whereAnIdIsRemembered(runId: string): { holding: () => Set<unknown>[]; seen: () => number; stop: () => void } {
  const add = Set.prototype.add;
  const sets = new Set<Set<unknown>>();
  Set.prototype.add = function (this: Set<unknown>, value: unknown) {
    if (value === runId) add.call(sets, this);
    return add.call(this, value);
  };
  return { holding: () => [...sets].filter((set) => set.has(runId)), seen: () => sets.size, stop: () => void (Set.prototype.add = add) };
}

const CANCELLED = { status: 'failed', outcome: { ok: false, error: 'Cancelled by an operator' } };

describe('the embedded host lists and cancels runs', () => {
  const storeOf = recordingStore;
  it("lists a program's unfinished runs, of the old text and the new, and no finished run or another program's", async () => {
    const { store } = storeOf();
    const { host } = await connected({ store });
    const oldText = copier('Old', SLEEPS);
    const newText = copier('New', SLEEPS);
    await host.save('acme', { name: 'later', source: oldText });
    await host.save('acme', { name: 'quick', source: copier('Quick') });
    await host.save('acme', { name: 'other', source: copier('Other', SLEEPS) });
    const first = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('n1')] })).runs;
    expect(await host.save('acme', { name: 'later', source: newText })).toEqual({ saved: true, listens: 1 });
    const second = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('n2')] })).runs;
    const ofLater = (runs: typeof first) => runs.find((run) => run.program === 'later')?.runId;

    const listed = await host.unfinishedRuns('acme', 'later');
    const waiting = { program: 'later', movement: 'copy', state: 'waiting', languageVersion: expect.any(String), startedAt: NINE.toISOString(), waitsFor: [{ reason: 'timer', wakeAt: '2026-12-27T10:00:00.000Z' }] };
    expect(listed).toHaveLength(2);
    expect(listed.find((run) => run.runId === ofLater(first))).toEqual({ ...waiting, runId: ofLater(first), sourceHash: sha256(oldText) });
    expect(listed.find((run) => run.runId === ofLater(second))).toEqual({ ...waiting, runId: ofLater(second), sourceHash: sha256(newText) });
    expect(await host.unfinishedRuns('acme', 'quick')).toEqual([]);
    expect(await host.unfinishedRuns('globex', 'later')).toEqual([]);
  });

  it('cancels a run that sleeps: it leaves the record the tool leaves, is no longer listed, and its time wakes nothing', async () => {
    const { store, ends } = storeOf();
    const { host, written } = await connected({ store });
    await host.save('acme', { name: 'later', source: copier('Later', SLEEPS) });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('n1')] })).runs;

    expect(await host.cancel('acme', fired.runId)).toBe('cancelled');
    expect(ends.get(fired.runId)).toEqual(CANCELLED);
    expect(await host.unfinishedRuns('acme', 'later')).toEqual([]);
    expect(await host.tick(LATER)).toEqual([]);
    expect(written).toEqual([]);
    expect(await store.runHost.runStatus({ runId: fired.runId })).toBe('failed');
  });

  it('cancels a run that awaits a comment: neither the comment it waited for nor a late one wakes it', async () => {
    const { store, ends } = storeOf();
    const { host, written } = await connected({ store });
    await host.save('acme', { name: 'reply', source: copier('Re', AWAITS) });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('n1')] })).runs;
    expect(await host.unfinishedRuns('acme', 'reply')).toMatchObject([{ runId: fired.runId, state: 'waiting', waitsFor: [{ reason: 'await' }] }]);

    expect(await host.cancel('acme', fired.runId)).toBe('cancelled');
    expect(ends.get(fired.runId)).toEqual(CANCELLED);
    expect((await host.dispatch('acme', { adapterType: 'notes', arrivals: [commentOn('n1', 'c1')] })).runs).toEqual([]);
    expect((await host.dispatch('acme', { adapterType: 'notes', arrivals: [commentOn('n1', 'c2')] })).runs).toEqual([]);
    expect(await host.tick(LATER)).toEqual([]);
    expect(written).toEqual([]);
  });

  it('cancels a waiting run whose stored text this release cannot read: a cancel parses nothing', async () => {
    const { store, ends } = storeOf();
    const { host } = await connected({ store });
    await host.save('acme', { name: 'later', source: copier('Later', SLEEPS) });
    const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('n1')] })).runs;
    const kept = await store.runs.get(fired.runId);
    if (kept === null) throw new Error('the run was not kept');
    await store.runs.put({ ...kept, input: { ...kept.input, source: 'function ((( not a program', languageVersion: '0.1.0' } });

    expect(await host.cancel('acme', fired.runId)).toBe('cancelled');
    expect(ends.get(fired.runId)).toEqual(CANCELLED);
  });

  it('stamps a run in a step: it makes no write after the stamp, and stops with the record of a cancelled run', async () => {
    const { store, ends } = storeOf();
    let release: () => void = () => undefined;
    let reached: () => void = () => undefined;
    const atFirstWrite = new Promise<void>((resolve) => (reached = resolve));
    let writes = 0;
    const { host, written } = await connected({
      store,
      beforeWrite: async () => {
        writes += 1;
        if (writes > 1) return;
        reached();
        await new Promise<void>((resolve) => (release = resolve));
      },
    });
    await host.save('acme', { name: 'twice', source: copier('Second', 'write book-[:Note]-> { Title: "First" }\n  ') });
    const dispatched = host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('n1')] });
    await atFirstWrite;
    const [inStep] = await host.unfinishedRuns('acme', 'twice');
    expect(inStep).toMatchObject({ state: 'running', waitsFor: [] });

    expect(await host.cancel('acme', inStep.runId)).toBe('cancelRequested');
    release();
    const [outcome] = (await dispatched).runs;
    expect(outcome.outcome).toEqual({ ok: false, error: 'Cancelled by an operator' });
    expect(written).toEqual(['First']);
    expect(ends.get(inStep.runId)).toEqual(CANCELLED);
    expect(await host.unfinishedRuns('acme', 'twice')).toEqual([]);
  });

  it('forgets the id of a run it stamped once the run has ended, and at once for a run no step of its own is running', async () => {
    const { store, ends } = storeOf();
    // The store keeps its stamps where this test does not look for the host's memory.
    const stamps: Record<string, true> = {};
    store.runs.requestCancel = async ({ runId }) => void (stamps[runId] = true);
    store.runs.cancelRequested = async ({ runId }) => stamps[runId] === true;
    let release: () => void = () => undefined;
    let reached: () => void = () => undefined;
    const atFirstWrite = new Promise<void>((resolve) => (reached = resolve));
    let writes = 0;
    const a = await connected({
      store,
      beforeWrite: async () => {
        writes += 1;
        if (writes > 1) return;
        reached();
        await new Promise<void>((resolve) => (release = resolve));
      },
    });
    const b = await connected({ store });
    await a.host.save('acme', { name: 'twice', source: copier('Second', 'write book-[:Note]-> { Title: "First" }\n  ') });
    const dispatched = a.host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('n1')] });
    await atFirstWrite;
    const [inStep] = await a.host.unfinishedRuns('acme', 'twice');

    const remembered = whereAnIdIsRemembered(inStep.runId);
    try {
      // The host whose step this is remembers it while the step runs; the other has no step to wait for.
      expect(await b.host.cancel('acme', inStep.runId)).toBe('cancelRequested');
      expect(remembered.holding()).toEqual([]);
      expect(await a.host.cancel('acme', inStep.runId)).toBe('cancelRequested');
      expect(remembered.holding()).toHaveLength(1);

      release();
      const [outcome] = (await dispatched).runs;
      expect(outcome.outcome).toEqual({ ok: false, error: 'Cancelled by an operator' });
      expect(ends.get(inStep.runId)).toEqual(CANCELLED);
      expect(remembered.seen()).toBeGreaterThan(0);
      expect(remembered.holding()).toEqual([]);
    } finally {
      remembered.stop();
    }
  });

  it('passes cancelCheckEvery to the engine, so a stretch that makes no request is asked within it and stops at the next ask', async () => {
    const pure = `xs = [${Array.from({ length: 40 }, (_, i) => i + 1).join(', ')}]
  ys = map(xs, (a) => map(xs, (b) => a * b))
  `;
    const asksWith = async (limits: { cancelCheckEvery?: number }, cancelAt?: number) => {
      const { store } = storeOf();
      const gate = { asked: 0 };
      // Asked after the host's own gate: once the host's answers yes, it is not asked again.
      const counting = {
        cancelled: async () => {
          gate.asked += 1;
          if (gate.asked === cancelAt) {
            const [run] = await host.unfinishedRuns('acme', 'pure');
            expect(await host.cancel('acme', run.runId)).toBe('cancelRequested');
          }
          return false;
        },
        cancelledNow: async () => false,
      };
      const { host, written } = await connected({ store, limits, engine: { control: { cancel: counting } } });
      await host.save('acme', { name: 'pure', source: copier('Done', pure) });
      const [outcome] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('n1')] })).runs;
      return { asked: gate.asked, outcome: outcome.outcome, written };
    };

    const byDefault = await asksWith({});
    expect(byDefault.outcome).toMatchObject({ ok: true });
    const everyEight = await asksWith({ cancelCheckEvery: 8 });
    expect(everyEight.asked).toBeGreaterThan(100);
    expect(byDefault.asked).toBeLessThan(30);

    const stopped = await asksWith({ cancelCheckEvery: 8 }, 3);
    expect(stopped.asked).toBe(3);
    expect(stopped.outcome).toEqual({ ok: false, error: 'Cancelled by an operator' });
    expect(stopped.written).toEqual([]);

    const refused = await asksWith({ cancelCheckEvery: 0 });
    expect(refused.outcome).toMatchObject({ ok: false, error: expect.stringContaining('cancel_check_every_zero') });
  });

  it('reads the stamp from the store at most once per cancelReadEverySeconds, three by default, and a smaller setting is honoured', async () => {
    const pure = `xs = [${Array.from({ length: 40 }, (_, i) => i + 1).join(', ')}]
  ys = map(xs, (a) => map(xs, (b) => a * b))
  `;
    const readsWith = async (limits: { cancelCheckEvery?: number; cancelReadEverySeconds?: number }) => {
      const { store } = storeOf();
      const read = store.runs.cancelRequested;
      if (read === undefined) throw new Error('the memory store keeps stamps');
      let reads = 0;
      store.runs.cancelRequested = async (input) => {
        reads += 1;
        return read(input);
      };
      const { host } = await connected({ store, limits });
      await host.save('acme', { name: 'pure', source: copier('Done', pure) });
      const [outcome] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('n1')] })).runs;
      expect(outcome.outcome).toMatchObject({ ok: true, parked: false });
      return reads;
    };

    // The step is shorter than three seconds: its first ask reads the store, later ones do not.
    const byDefault = await readsWith({ cancelCheckEvery: 8 });
    expect(byDefault).toBeLessThan(5);
    const everyAsk = await readsWith({ cancelCheckEvery: 8, cancelReadEverySeconds: 0 });
    expect(everyAsk).toBeGreaterThan(100);
  });

  describe('a cancel and a wake of one waiting run, started together', () => {
    /** A store whose first run lease taken while `holding` is held, taken,
     *  until `let()`: whoever takes it first wins it. */
    function racingStore() {
      const { store, ends } = storeOf();
      const claim = store.runHost.leases.claim;
      const race = { holding: false, claims: 0, let: () => undefined as void, onClaim: () => undefined as void };
      store.runHost.leases.claim = async (input) => {
        const taken = await claim(input);
        if (!race.holding) return taken;
        race.claims += 1;
        const first = race.claims === 1;
        race.onClaim();
        if (first) await new Promise<void>((resolve) => (race.let = resolve));
        return taken;
      };
      const claimsReach = (count: number) =>
        new Promise<void>((resolve) => {
          if (race.claims >= count) resolve();
          else race.onClaim = () => race.claims >= count && resolve();
        });
      return { store, ends, race, claimsReach };
    }

    it('the cancel wins: the run is cancelled, and the wake finds it cancelled and steps nothing', async () => {
      const { store, ends, race, claimsReach } = racingStore();
      const { host, written } = await connected({ store });
      await host.save('acme', { name: 'later', source: copier('Later', SLEEPS) });
      const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('n1')] })).runs;

      race.holding = true;
      const cancelled = host.cancel('acme', fired.runId);
      await claimsReach(1);
      const woken = host.tick(LATER);
      await claimsReach(2);
      race.let();
      expect(await cancelled).toBe('cancelled');
      expect(await woken).toEqual([]);
      race.holding = false;
      expect(await host.tick(LATER)).toEqual([]);
      expect(written).toEqual([]);
      expect(ends.get(fired.runId)).toEqual(CANCELLED);
    });

    it('the wake wins: the cancel stamps the run in its step, which stops before its write', async () => {
      const { store, ends, race, claimsReach } = racingStore();
      const { host, written } = await connected({ store });
      await host.save('acme', { name: 'later', source: copier('Later', SLEEPS) });
      const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('n1')] })).runs;

      race.holding = true;
      const woken = host.tick(LATER);
      await claimsReach(1);
      const cancelled = host.cancel('acme', fired.runId);
      await claimsReach(2);
      expect(await cancelled).toBe('cancelRequested');
      race.let();
      await woken;
      race.holding = false;
      expect(written).toEqual([]);
      expect(ends.get(fired.runId)).toEqual(CANCELLED);
      expect(await host.tick(LATER)).toEqual([]);
    });
  });

  it('lets one host list and cancel a run another host on the same store started', async () => {
    const { store, ends } = storeOf();
    const written: string[] = [];
    const b = await connected({ store, written });
    const a = await connected({ store, written });
    await b.host.save('acme', { name: 'later', source: copier('Later', SLEEPS) });
    const [fired] = (await b.host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('n1')] })).runs;

    expect((await a.host.unfinishedRuns('acme', 'later')).map((run) => run.runId)).toEqual([fired.runId]);
    expect(await a.host.cancel('acme', fired.runId)).toBe('cancelled');
    expect(await b.host.tick(LATER)).toEqual([]);
    expect(written).toEqual([]);
    expect(ends.get(fired.runId)).toEqual(CANCELLED);
  });

  it('answers that nothing was done for a finished run, an unknown id and another tenant\'s run', async () => {
    const { store } = storeOf();
    const { host } = await connected({ store });
    await host.save('acme', { name: 'quick', source: copier('Quick') });
    await host.save('acme', { name: 'later', source: copier('Later', SLEEPS) });
    const runs = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('n1')] })).runs;
    const quick = runs.find((run) => run.program === 'quick');
    const later = runs.find((run) => run.program === 'later');
    if (quick === undefined || later === undefined) throw new Error('both programs ran');

    expect(await host.cancel('acme', quick.runId)).toBe('alreadyFinished');
    expect(await host.cancel('acme', 'no-such-run')).toBe('noSuchRun');
    expect(await host.cancel('globex', later.runId)).toBe('noSuchRun');
    expect(await host.cancel('acme', later.runId)).toBe('cancelled');
    expect(await host.cancel('acme', later.runId)).toBe('alreadyFinished');
  });
});

it("fails the two entries, naming the method, over an embedder's store without them, and runs and ticks as before", async () => {
  const memory = memoryEmbeddedHostStore({ now: () => NINE.getTime() });
  const store: EmbeddedHostStore = { ...memory, runs: { put: memory.runs.put, get: memory.runs.get } };
  const { host, written } = await connected({ store });
  await host.save('acme', { name: 'later', source: copier('Later', SLEEPS) });
  const [fired] = (await host.dispatch('acme', { adapterType: 'notes', arrivals: [noteArrived('n1')] })).runs;
  expect(fired.outcome).toMatchObject({ ok: true, parked: true });

  await expect(host.unfinishedRuns('acme', 'later')).rejects.toThrow('runs.list');
  await expect(host.cancel('acme', fired.runId)).rejects.toThrow('runs.requestCancel');
  const [stepped] = await host.tick(LATER);
  expect(stepped).toMatchObject({ runId: fired.runId, outcome: { ok: true, parked: false } });
  expect(written).toEqual(['Later n1']);
});
