// The run host's `system` unit in the embedder: what it declares is the file
// listen-fire's Rust version declares from (crates/lf/data/system_unit.json),
// the events `systemEvents` makes are the cases of facts in and events out
// both versions are held to (crates/lf/testdata/system_unit/poll_cases.json),
// and a program listens to it with no import and no connect.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { BASE_RUNTIME_CAPABILITIES, type Arrival } from 'engine-contracts';
import { RUN_HOST_UNITS } from '@listen-fire/movement-lang';
import { defineModule } from 'module-kit';
import type { Adapter } from 'movement-engine/public/adapter';
import { listenPipeline } from 'movement-engine/public/inbound';

import { createEmbeddedHost, memoryEmbeddedHostStore, systemEvents, type SettledRun, type StrandedWait, type SystemRecords, type UnjudgedArrival } from '..';
import { DEFAULT_KIND, EVENTS_ENTRY, EVENT_DESCRIPTOR, SYSTEM_EVENT_KINDS, SYSTEM_MANIFEST, SYSTEM_POLL_EVERY_SECONDS, systemAdapter } from '../system';

const CRATE = join(__dirname, '../../../crates/lf');
const readJson = (path: string): unknown => JSON.parse(readFileSync(join(CRATE, path), 'utf8'));

interface PollCase {
  name: string;
  records: { failed?: SettledRun[]; stranded?: StrandedWait[]; releases?: { version: string; at: string }[]; unjudged?: UnjudgedArrival[] };
  webBaseUrl?: string;
  cursor: unknown;
  filter: unknown;
  now: string;
  expect: { arrivals: unknown[]; cursor: unknown };
}
interface PollCases {
  settleSeconds: number;
  pageSize: number;
  cases: PollCase[];
}

/** A host's facts as a store reads them: each list oldest first, after the
 *  mark by (time, id), the first `limit`; failed runs also no later than `until`. */
function hostOf(facts: PollCase['records'], webBaseUrl: string | null): SystemRecords {
  const after = <T extends { at: string }>(rows: T[] | undefined, mark: { at: string }, id: (row: T) => string, markId: string) =>
    (rows ?? []).filter((row) => row.at > mark.at || (row.at === mark.at && id(row) > markId));
  return {
    failedRuns: async ({ after: mark, until, limit }) =>
      after(facts.failed, mark, (r) => r.runId, mark.runId)
        .filter((r) => r.at <= until)
        .slice(0, limit),
    pausedRuns: async () => [],
    strandedWaits: async ({ after: mark, limit }) => after(facts.stranded, mark, (w) => w.waitId, mark.waitId).slice(0, limit),
    releases: async ({ after: mark, limit }) => after(facts.releases, mark, (r) => r.version, mark.version).slice(0, limit),
    unjudgedArrivals: async ({ after: mark, limit }) => after(facts.unjudged, mark, (u) => `${u.listen} ${u.arrival} ${u.attempt}`, `${mark.listen} ${mark.arrival} ${mark.attempt ?? 0}`).slice(0, limit),
    webBaseUrl: async () => webBaseUrl,
  };
}

const NO_FACTS: SystemRecords = hostOf({}, null);

/** A module of adapter type `system`, standing in for the unit: it answers one root edge of its own. */
function ownSystemModule() {
  const create = (): Adapter => ({
    adapterType: 'system',
    supportedTriggers: ['webhook'],
    runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
    listEntryPoints: async () => [{ typeId: 'Note', displayName: 'Note', collectionName: 'Notes', readable: false, writable: false, listenable: true, delivery: 'connection' }],
    describe: async (typeId) =>
      typeId === 'Note' ? { typeId, displayName: 'Note', fields: [{ fieldId: 'Text', displayName: 'Text', kind: 'string', writable: false, required: false }], references: [] } : null,
    resolveEntity: async () => ({ candidates: [] }),
    getFieldValue: async () => null,
    getRelated: async () => [],
    createRecord: async () => {
      throw new Error('not used');
    },
    updateRecord: async () => {
      throw new Error('not used');
    },
    deleteRecord: async () => {
      throw new Error('not used');
    },
  });
  return defineModule({
    kind: 'adapter',
    name: '@test/system',
    manifest: { adapterType: 'system', displayName: 'Own system', description: 'A module that replaces the unit.', supportedTriggers: ['webhook'], methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated'], introspectedSchema: true },
    credentials: [],
    create,
  });
}

/** Two listens on `Events`, each firing its own function, which writes nothing a host would keep: the functions are told apart by their run's movement. */
const TWO_LISTENS = `function alert(e: <system-[:Events]->>) {
  return e.Reason
}

function notify(e: <system-[:Events]->>) {
  return e.Reason
}

listen to system-[e:Events WHERE e.Kind == "Run Failed"]-> fire alert
listen to system-[e:Events WHERE e.Kind == "Run Failed"]-> fire notify
`;

const failedEvent = async (input: { runId: string; notFor?: string }): Promise<Arrival> => {
  const answer = await systemEvents(
    hostOf({ failed: [{ runId: input.runId, automation: { id: 'ops:breaks', name: 'breaks' }, listen: input.notFor ?? null, rehearsal: false, reason: 'breaks broke', at: '2026-10-31T09:59:00.000Z' }] }, null),
    {
      cursor: { failed: { at: '2026-10-31T09:58:00.000Z', runId: '00000000-0000-0000-0000-000000000000' } },
      filter: { type: 'compare', op: 'eq', left: { type: 'property', propertyTypeId: 'Kind' }, right: { type: 'static', value: 'Run Failed' } },
    },
    undefined,
    Date.parse('2026-10-31T10:00:00.000Z'),
  );
  const [arrival] = answer.arrivals;
  if (arrival === undefined) throw new Error('the failed run was not reported');
  return arrival;
};

describe('the system unit', () => {
  it('the unit is the description file', async () => {
    const adapter = systemAdapter();
    const [entryPoint] = await adapter.listEntryPoints();
    expect(readJson('data/system_unit.json')).toEqual({
      description: expect.any(String),
      manifest: SYSTEM_MANIFEST,
      pollEverySeconds: SYSTEM_POLL_EVERY_SECONDS,
      entryPoint: EVENTS_ENTRY,
      eventType: EVENT_DESCRIPTOR,
      kinds: SYSTEM_EVENT_KINDS,
      defaultKind: DEFAULT_KIND.name,
    });
    expect(entryPoint).toEqual(EVENTS_ENTRY);
    expect(await adapter.describe('Event')).toEqual(EVENT_DESCRIPTOR);
  });

  it('systemEvents answers each shared poll case', async () => {
    const parsed: PollCases = JSON.parse(readFileSync(join(CRATE, 'testdata/system_unit/poll_cases.json'), 'utf8'));
    // The own-event skip warns; its text is not what a case pins.
    jest.spyOn(console, 'warn').mockImplementation(() => undefined);
    const answers: Record<string, unknown> = {};
    for (const c of parsed.cases) {
      const input = { ...(c.filter === null ? {} : { filter: c.filter }), ...(c.cursor === null ? {} : { cursor: c.cursor }) };
      answers[c.name] = await systemEvents(hostOf(c.records, c.webBaseUrl ?? null), input, { settleSeconds: parsed.settleSeconds, pageSize: parsed.pageSize }, Date.parse(c.now));
    }
    // Keyed by name, so a failing diff says which case.
    expect(answers).toEqual(Object.fromEntries(parsed.cases.map((c) => [c.name, c.expect])));
  });

  it('a host with no modules saves a program that listens to system', async () => {
    const host = createEmbeddedHost({ modules: [] });
    expect(await host.save('acme', { name: 'alerts', source: TWO_LISTENS })).toEqual({ saved: true, listens: 2 });
  });

  it('a dispatched Run Failed event runs the listen, not the listen it is notFor', async () => {
    const store = memoryEmbeddedHostStore();
    const host = createEmbeddedHost({ modules: [], store });
    await host.save('acme', { name: 'alerts', source: TWO_LISTENS });
    const [saved] = await store.programs.list('acme');
    const [first] = saved.listens;
    const arrival = await failedEvent({ runId: 'run-1', notFor: listenPipeline({ file: 'alerts', plan: first }) });

    const outcome = await host.dispatch('acme', { adapterType: 'system', arrivals: [arrival] });

    expect(outcome.runs.map(({ movement, outcome: ran }) => ({ movement, ok: ran.ok }))).toEqual([{ movement: 'notify', ok: true }]);
    // Reported with no listen it is not for, both run.
    expect((await host.dispatch('acme', { adapterType: 'system', arrivals: [await failedEvent({ runId: 'run-2' })] })).runs.map(({ movement }) => movement).sort()).toEqual(['alert', 'notify']);
  });

  it('a host that hands in nothing has a unit no event ever arrives on', async () => {
    const answer = await systemEvents(NO_FACTS, { cursor: null }, undefined, Date.parse('2026-10-31T10:00:00.000Z'));
    expect(answer.arrivals).toEqual([]);
    const host = createEmbeddedHost({ modules: [] });
    expect(await host.tick()).toEqual([]);
  });

  it('a module registered as system replaces the unit', async () => {
    const own = ownSystemModule();
    const host = createEmbeddedHost({ modules: [own] });
    // The unit's name is no longer in scope; the module is connected, as any module of the host's own is.
    expect((await host.save('acme', { name: 'alerts', source: TWO_LISTENS })).saved).toBe(false);
    await host.connect('acme', { name: '', module: own });
    const saved = await host.save('acme', { name: 'notes', source: 'function n(x: <system-[:Notes]->>) {\n  return 1\n}\n\nlisten to system-[:Notes]-> fire n\n' });
    expect(saved).toEqual({ saved: true, listens: 1 });
  });

  it('RUN_HOST_UNITS includes system', () => {
    expect(RUN_HOST_UNITS).toContain('system');
  });
});
