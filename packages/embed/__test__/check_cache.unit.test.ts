// The embedded host checks a program when it is saved and keeps the
// engine's answer as a cache: its runs and wakes are handed it and check
// nothing while it matches. Each connected system's description has an age
// limit that depends on what asks (a run, editing, now), on a fake clock,
// against a fake system whose description changes.

import type { Adapter } from 'movement-engine/public/adapter';
import { rustRunStats } from 'movement-engine/public/movement-engine';
import { BASE_RUNTIME_CAPABILITIES } from 'engine-contracts';
import { defineModule, type AdapterModuleMethods, type ModuleContext } from 'module-kit';

import { createEmbeddedHost, memoryEmbeddedHostStore, type EmbeddedHost } from '..';

/** A notes system: `Note` with the fields `fields` holds now; each
 *  description of it counted, answered after `slowMs`, and failing while
 *  `down` says so. A second one is the same module under another name
 *  (`type`). */
function notesSystem(type = 'notes') {
  const system = { fields: ['Title', 'Tag'], describes: 0, down: false, slowMs: 0 };
  const create = (_ctx: ModuleContext): AdapterModuleMethods => {
    const adapter: Adapter = {
      adapterType: type,
      supportedTriggers: ['webhook'],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      // A description starts here; a write asks `describe` too, as it runs.
      listEntryPoints: async () => {
        system.describes += 1;
        if (system.slowMs > 0) await new Promise((answered) => setTimeout(answered, system.slowMs));
        if (system.down) throw new Error('the notes service is down');
        return [{ typeId: 'Note', displayName: 'Note', readable: true, writable: true }];
      },
      describe: async (typeId) => {
        return typeId === 'Note'
          ? {
              typeId,
              displayName: 'Note',
              fields: system.fields.map((name) => ({ fieldId: name, displayName: name, kind: 'string' as const, writable: true, required: false })),
              references: [],
            }
          : null;
      },
      resolveEntity: async () => ({ candidates: [] }),
      getFieldValue: async () => null,
      getRelated: async () => [],
      createRecord: async ({ recordType, fields }) => ({ adapterType: type, externalId: 'n1', recordType, data: { ...fields } }),
      updateRecord: async () => {
        throw new Error('not used');
      },
      deleteRecord: async () => {
        throw new Error('not used');
      },
    };
    return adapter;
  };
  const module = defineModule({
    kind: 'adapter',
    name: `@test/${type}`,
    manifest: {
      adapterType: type,
      displayName: 'Notes',
      description: 'A notes service.',
      supportedTriggers: ['webhook'],
      methods: ['listEntryPoints', 'describe', 'resolveEntity', 'getFieldValue', 'getRelated', 'createRecord'],
      declaredCredentials: [type],
      introspectedSchema: true,
    },
    credentials: [{ name: type, kind: 'static', fields: [{ name: 'book' }] }],
    create,
  });
  return { system, module };
}

/** Writes a note with the field `field`, after waiting `wait` if given. */
function writer(field: string, wait = ''): string {
  return `import { notes } from adapters
import { north } from credentials

book = connect notes using north

function tag(run: <manual-[:Invocations]->>) {
  ${wait}write book-[:Note]-> { Title: "tagged", ${field}: "x" }
}

listen to manual-[:Invocations]-> fire tag
`;
}

async function setup() {
  const clock = { now: new Date('2026-12-27T10:00:00.000Z') };
  const { system, module } = notesSystem();
  const host = createEmbeddedHost({ modules: [module], now: () => clock.now });
  await host.connect('acme', { name: 'north', module, credential: { book: 'north' } });
  const later = (seconds: number) => {
    clock.now = new Date(clock.now.getTime() + seconds * 1000);
  };
  return { host, system, later, clock };
}

/** What `act` cost: describes asked, and how the engine came by each check.
 *  `checked` counts every check made: the run host's before a segment and
 *  each segment's own. */
async function counted<T>(system: { describes: number }, act: () => Promise<T>) {
  const before = { describes: system.describes, ...rustRunStats.engineChecks, kept: rustRunStats.keptChecks, checkedBefore: rustRunStats.checkedBefore };
  const result = await act();
  const checks = rustRunStats.engineChecks;
  return {
    result,
    describes: system.describes - before.describes,
    cached: checks.cached - before.cached,
    checked: checks.whole - before.whole + (checks.stillAhead - before.stillAhead) + (rustRunStats.checkedBefore - before.checkedBefore),
    keptBefore: rustRunStats.keptChecks - before.kept,
  };
}

async function runOk(host: EmbeddedHost, program: string): Promise<boolean> {
  const outcomes = await host.run('acme', { program });
  return outcomes.length === 1 && outcomes[0]?.outcome.ok === true;
}

/** `writer` for a second system, `jots`, connected as `east`. */
function jotter(field: string): string {
  return writer(field).replace('import { notes } from adapters', 'import { jots } from adapters').replace('{ north }', '{ east }').replace('connect notes using north', 'connect jots using east');
}

/** Two systems on one tenant: `north` (notes) and `east` (jots). */
async function twoSystems(options: { checksKept?: number } = {}) {
  const clock = { now: new Date('2026-12-27T10:00:00.000Z') };
  const notes = notesSystem();
  const jots = notesSystem('jots');
  const host = createEmbeddedHost({ modules: [notes.module, jots.module], now: () => clock.now, ...options });
  await host.connect('acme', { name: 'north', module: notes.module, credential: { book: 'north' } });
  await host.connect('acme', { name: 'east', module: jots.module, credential: { book: 'east' } });
  const later = (seconds: number) => {
    clock.now = new Date(clock.now.getTime() + seconds * 1000);
  };
  return { host, notes: notes.system, jots: jots.system, later };
}

describe('a run describes again only the systems its program uses', () => {
  it('after the run limit, a run of a program that uses one system asks only that one', async () => {
    const { host, notes, jots, later } = await twoSystems();
    expect((await host.save('acme', { name: 'a', source: writer('Tag') })).saved).toBe(true);
    later(3_601);
    const before = { notes: notes.describes, jots: jots.describes };
    expect(await runOk(host, 'a')).toBe(true);
    expect(notes.describes).toBeGreaterThan(before.notes);
    expect(jots.describes).toBe(before.jots);
  });

  it('a system the program does not use, described again and changed, costs its run no check', async () => {
    const { host, notes, jots, later } = await twoSystems();
    await host.save('acme', { name: 'a', source: writer('Tag') });
    await host.save('acme', { name: 'b', source: jotter('Tag') });
    jots.fields.push('Colour');
    later(3_601);
    // A run of the jots program describes jots again, and its description changed.
    const before = jots.describes;
    expect(await runOk(host, 'b')).toBe(true);
    expect(jots.describes).toBeGreaterThan(before);
    const notesRun = await counted(notes, () => runOk(host, 'a'));
    expect([notesRun.result, notesRun.checked, notesRun.keptBefore, notesRun.cached]).toEqual([true, 0, 1, 1]);
  });
});

describe('a save and a check in the background describe only the systems the program uses', () => {
  it('a save of a program that uses one system asks only that one, however old the other', async () => {
    const { host, notes, jots, later } = await twoSystems();
    expect((await host.save('acme', { name: 'a', source: writer('Tag') })).saved).toBe(true);
    later(3_601);
    const before = { notes: notes.describes, jots: jots.describes };
    expect((await host.save('acme', { name: 'again', source: writer('Tag') })).saved).toBe(true);
    expect(notes.describes).toBeGreaterThan(before.notes);
    expect(jots.describes).toBe(before.jots);
  });

  it('a save sees a field a system gained, though the descriptions held do not have it', async () => {
    const { host, notes, jots, later } = await twoSystems();
    expect((await host.save('acme', { name: 'a', source: writer('Tag') })).saved).toBe(true);
    notes.fields.push('Colour');
    jots.fields.push('Shade');
    later(6);
    // Refused on the descriptions held, so every system is asked, as a fresh check needs.
    expect((await host.save('acme', { name: 'colour', source: writer('Colour') })).saved).toBe(true);
    expect((await host.save('acme', { name: 'shade', source: jotter('Shade') })).saved).toBe(true);
  });

  it('a check in the background of a program with no kept check asks only the systems it uses', async () => {
    const { host, notes, jots, later } = await twoSystems({ checksKept: 1 });
    expect((await host.save('acme', { name: 'a', source: writer('Tag') })).saved).toBe(true);
    // Another program takes the one kept check's place.
    expect((await host.save('acme', { name: 'b', source: jotter('Tag') })).saved).toBe(true);
    later(10);
    const before = { notes: notes.describes, jots: jots.describes };
    expect(await host.recheck('acme', { name: 'a' })).toMatchObject({ checks: true });
    expect(notes.describes).toBeGreaterThan(before.notes);
    expect(jots.describes).toBe(before.jots);
  });
});

describe("one tenant's describe", () => {
  it("does not make another tenant's catalog be built again", async () => {
    const clock = { now: new Date('2026-12-27T10:00:00.000Z') };
    const { module, system } = notesSystem();
    const inner = memoryEmbeddedHostStore();
    const listed: string[] = [];
    const store = { ...inner, connections: { ...inner.connections, list: async (tenant: string) => (listed.push(tenant), inner.connections.list(tenant)) } };
    const host = createEmbeddedHost({ modules: [module], store, now: () => clock.now });
    await host.connect('acme', { name: 'north', module, credential: { book: 'north' } });
    await host.connect('beta', { name: 'north', module, credential: { book: 'north' } });
    await host.catalog('beta');
    clock.now = new Date(clock.now.getTime() + 10_000);
    const before = system.describes;
    await host.catalog('acme', { purpose: 'now' });
    expect(system.describes).toBeGreaterThan(before);
    listed.length = 0;
    await host.catalog('beta');
    expect(listed).toEqual([]);
  });
});

describe('a check in the background (`recheck`)', () => {
  it('names a field the system lost, and the next run is refused before it starts', async () => {
    const { host, system } = await setup();
    expect((await host.save('acme', { name: 'a', source: writer('Tag') })).saved).toBe(true);
    const clean = await counted(system, () => host.recheck('acme', { name: 'a' }));
    // Described again although the description was seconds old.
    expect(clean.describes).toBeGreaterThan(0);
    expect(clean.result).toMatchObject({ checks: true });
    // A check in the background starts no run.
    expect(await host.unfinishedRuns('acme', 'a')).toEqual([]);
    system.fields = ['Title'];
    const lost = await host.recheck('acme', { name: 'a' });
    expect(lost?.checks).toBe(false);
    expect(lost?.diagnostics.some((d) => (d.severity ?? 'error') === 'error' && d.message.includes('Tag'))).toBe(true);
    // The run is refused before it starts, as a fresh check refuses it.
    const runs = await host.run('acme', { program: 'a' });
    expect(runs).toHaveLength(1);
    expect(runs[0]?.outcome.ok).toBe(false);
    expect(JSON.stringify(runs[0]?.outcome)).toContain('Tag');
    expect(await host.recheck('acme', { name: 'no such program' })).toBeNull();
  });
});

describe('the check cache of the embedded host', () => {
  it('checks at save: two runs and a wake then check nothing', async () => {
    const { host, system, later, clock } = await setup();
    expect((await host.save('acme', { name: 'a', source: writer('Tag', 'await sleep(1h)\n  ') })).saved).toBe(true);
    const first = await counted(system, () => runOk(host, 'a'));
    const second = await counted(system, () => runOk(host, 'a'));
    later(3_601);
    const woken = await counted(system, () => host.tick(clock.now));
    expect([first.result, second.result]).toEqual([true, true]);
    // Each run's check before its segment was the kept one; the segment and the wake were handed it.
    expect([first, second].map(({ cached, checked, keptBefore }) => ({ cached, checked, keptBefore }))).toEqual([
      { cached: 1, checked: 0, keptBefore: 1 },
      { cached: 1, checked: 0, keptBefore: 1 },
    ]);
    expect(woken.result).toHaveLength(2);
    expect(woken.cached).toBe(2);
    expect(woken.checked).toBe(0);
  });

  it('a run asks nothing of a system before the run limit, and describes it once after', async () => {
    const { host, system, later } = await setup();
    await host.save('acme', { name: 'a', source: writer('Tag') });
    const early = await counted(system, () => runOk(host, 'a'));
    expect(early.describes).toBe(0);
    later(3_601);
    const after = await counted(system, () => runOk(host, 'a'));
    expect(after.describes).toBeGreaterThan(0);
    // The description came back the same: the kept answer still matches.
    expect([after.result, after.cached, after.checked, after.keptBefore]).toEqual([true, 1, 0, 1]);
    const next = await counted(system, () => runOk(host, 'a'));
    expect(next.describes).toBe(0);
  });

  it('a catalog read with no purpose asks no system again, however old its description', async () => {
    const { host, system, later } = await setup();
    await host.catalog('acme');
    later(7_200);
    const read = await counted(system, () => host.catalog('acme'));
    expect(read.describes).toBe(0);
  });

  it('a changed description misses the cache once, and a field it lost is refused as by a fresh check', async () => {
    const { host, system, later } = await setup();
    await host.save('acme', { name: 'a', source: writer('Tag') });
    system.fields.push('Colour');
    later(3_601);
    const changed = await counted(system, () => runOk(host, 'a'));
    // The run host's check before the segment checks the text afresh; the segment is handed its answer.
    expect([changed.result, changed.keptBefore, changed.cached, changed.checked]).toEqual([true, 0, 1, 1]);
    expect((await counted(system, () => runOk(host, 'a'))).keptBefore).toBe(1);
    system.fields = ['Title'];
    later(3_601);
    expect(await runOk(host, 'a')).toBe(false);
  });

  it('a describe that fails leaves the run on the description it has, and the next run asks again', async () => {
    const { host, system, later } = await setup();
    await host.save('acme', { name: 'a', source: writer('Tag') });
    system.down = true;
    later(3_601);
    const down = await counted(system, () => runOk(host, 'a'));
    expect([down.result, down.cached]).toEqual([true, 1]);
    expect(down.describes).toBeGreaterThan(0);
    system.down = false;
    later(61);
    const back = await counted(system, () => runOk(host, 'a'));
    expect(back.describes).toBeGreaterThan(0);
  });

  it('after a failed describe, a run asks once, a run 30 seconds on asks nothing, one 61 seconds on asks again, and a save asks at once', async () => {
    const { host, system, later } = await setup();
    await host.save('acme', { name: 'a', source: writer('Tag') });
    system.down = true;
    later(3_601);
    const first = await counted(system, () => runOk(host, 'a'));
    later(30);
    const soon = await counted(system, () => runOk(host, 'a'));
    later(31);
    const past = await counted(system, () => runOk(host, 'a'));
    // Past the short reuse a just failed describe counts for, a save asks again at once.
    later(6);
    const saved = await counted(system, () => host.save('acme', { name: 'b', source: writer('Tag') }));
    expect([first, soon, past].map(({ result, describes }) => [result, describes])).toEqual([
      [true, 1],
      [true, 0],
      [true, 1],
    ]);
    expect(saved.describes).toBe(1);
  });

  it('runs started together after the run limit ask the system once', async () => {
    const { host, system, later } = await setup();
    await host.save('acme', { name: 'a', source: writer('Tag') });
    later(3_601);
    system.slowMs = 20;
    const together = await counted(system, () => Promise.all([runOk(host, 'a'), runOk(host, 'a'), runOk(host, 'a')]));
    expect(together.result).toEqual([true, true, true]);
    expect(together.describes).toBe(1);
  });

  it('two saves at once ask the system once', async () => {
    const { host, system, later } = await setup();
    later(6);
    system.slowMs = 20;
    const both = await counted(system, () => Promise.all([host.save('acme', { name: 'a', source: writer('Tag') }), host.save('acme', { name: 'b', source: writer('Tag') })]));
    expect(both.result.map(({ saved }) => saved)).toEqual([true, true]);
    expect(both.describes).toBe(1);
  });

  it('a save always describes, and two saves inside the short limit describe once', async () => {
    const { host, system, later } = await setup();
    later(6);
    const one = await counted(system, () => host.save('acme', { name: 'a', source: writer('Tag') }));
    const two = await counted(system, () => host.save('acme', { name: 'b', source: writer('Tag') }));
    expect(one.describes).toBeGreaterThan(0);
    expect(two.describes).toBe(0);
  });

  it('a field added in the system is seen by the next editor load and the next save', async () => {
    const { host, system, later } = await setup();
    system.fields.push('Colour');
    later(6);
    const loaded = await host.catalog('acme', { purpose: 'now' });
    expect(JSON.stringify(loaded)).toContain('Colour');
    system.fields.push('Size');
    later(6);
    expect((await host.save('acme', { name: 'a', source: writer('Size') })).saved).toBe(true);
  });

  it('while editing, a change is seen within the editing limit, the system asked once per limit', async () => {
    const { host, system, later } = await setup();
    await host.catalog('acme', { purpose: 'now' });
    system.fields.push('Colour');
    const editing = await counted(system, async () => {
      const seen: boolean[] = [];
      for (let i = 0; i < 10; i++) {
        later(20);
        seen.push(JSON.stringify(await host.catalog('acme', { purpose: 'editing' })).includes('Colour'));
      }
      return seen;
    });
    // 200 seconds in: still the description of the load.
    expect(editing.result.every((seen) => !seen)).toBe(true);
    expect(editing.describes).toBe(0);
    const past = await counted(system, async () => {
      later(120);
      const first = JSON.stringify(await host.catalog('acme', { purpose: 'editing' })).includes('Colour');
      later(20);
      await host.catalog('acme', { purpose: 'editing' });
      return first;
    });
    expect(past.result).toBe(true);
    // One type, one describe: asked once in the limit, however many reads.
    expect(past.describes).toBe(1);
  });
});
