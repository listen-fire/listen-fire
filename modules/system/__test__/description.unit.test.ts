// The two files `crates/lf/` keeps for the host-native version of this
// module (the Rust one in the command line tool, the Node one in the
// embedder): the description it declares, and the cases of facts in and
// events out. Today's module is what they are pinned to; each native
// version is held to the same files.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { z } from 'zod';

import { DEFAULT_POLL_SETTINGS, DEFAULT_KIND, SYSTEM_EVENT_KINDS, SYSTEM_MANIFEST, SYSTEM_POLL_EVERY_SECONDS, SystemAdapter, pollSystemEvents, type SystemRecords } from '..';

const CRATE = join(__dirname, '../../../crates/lf');
const readJson = (path: string): unknown => JSON.parse(readFileSync(join(CRATE, path), 'utf8'));

describe('the system unit files', () => {
  it('the description file is what the module declares', async () => {
    const adapter = new SystemAdapter();
    const [entryPoint] = await adapter.listEntryPoints();
    const eventType = await adapter.describe('Event');
    expect(readJson('data/system_unit.json')).toEqual({
      description: expect.any(String),
      manifest: SYSTEM_MANIFEST,
      pollEverySeconds: SYSTEM_POLL_EVERY_SECONDS,
      entryPoint,
      eventType,
      kinds: SYSTEM_EVENT_KINDS,
      defaultKind: DEFAULT_KIND.name,
    });
  });

  const Automation = z.object({ id: z.string(), name: z.string() });
  const Run = z.object({ runId: z.string(), automation: Automation.nullable(), listen: z.string().nullable(), rehearsal: z.boolean(), reason: z.string(), at: z.string(), url: z.string().optional() });
  const Wait = z.object({ waitId: z.string(), runId: z.string(), automation: Automation.nullable(), listen: z.string().nullable(), adapter: z.string(), edge: z.string(), recordId: z.string().nullable(), at: z.string() });
  const Release = z.object({ version: z.string(), at: z.string() });
  const Unjudged = z.object({
    listen: z.string(),
    arrival: z.string(),
    automation: Automation,
    deliveryId: z.string().nullable(),
    edge: z.string(),
    adapter: z.string().nullable(),
    recordId: z.string().nullable(),
    landing: z.object({ recordId: z.string().optional(), recordType: z.string().optional(), fields: z.record(z.string(), z.unknown()) }).nullable(),
    reason: z.string(),
    cause: z.string().nullable(),
    at: z.string(),
    attempt: z.number(),
  });
  const Cases = z.object({
    settleSeconds: z.number(),
    pageSize: z.number(),
    cases: z.array(
      z.object({
        name: z.string(),
        records: z.object({ failed: z.array(Run).default([]), stranded: z.array(Wait).default([]), releases: z.array(Release).default([]), unjudged: z.array(Unjudged).default([]) }),
        webBaseUrl: z.string().optional(),
        cursor: z.unknown(),
        filter: z.unknown(),
        now: z.string(),
        expect: z.object({ arrivals: z.array(z.unknown()), cursor: z.unknown() }),
      }),
    ),
  });
  const parsed = Cases.parse(readJson('testdata/system_unit/poll_cases.json'));

  /** A host's facts as a store reads them: each list oldest first, after the
   *  mark by (time, id), the first `limit`; failed runs also no later than `until`. */
  function hostOf(facts: z.infer<typeof Cases>['cases'][number]['records'], webBaseUrl: string | null): SystemRecords {
    const after = <T extends { at: string }>(rows: T[], mark: { at: string }, id: (row: T) => string, markId: string) => rows.filter((row) => row.at > mark.at || (row.at === mark.at && id(row) > markId));
    return {
      failedRuns: async ({ after: mark, until, limit }) => after(facts.failed, mark, (r) => r.runId, mark.runId).filter((r) => r.at <= until).slice(0, limit),
      pausedRuns: async () => [],
      strandedWaits: async ({ after: mark, limit }) => after(facts.stranded, mark, (w) => w.waitId, mark.waitId).slice(0, limit),
      releases: async ({ after: mark, limit }) => after(facts.releases, mark, (r) => r.version, mark.version).slice(0, limit),
      unjudgedArrivals: async ({ after: mark, limit }) => after(facts.unjudged, mark, (u) => `${u.listen} ${u.arrival} ${u.attempt}`, `${mark.listen} ${mark.arrival} ${mark.attempt ?? 0}`).slice(0, limit),
      webBaseUrl: async () => webBaseUrl,
    };
  }

  it('the cases run with the module defaults', () => {
    expect({ settleSeconds: parsed.settleSeconds, pageSize: parsed.pageSize }).toEqual(DEFAULT_POLL_SETTINGS);
  });

  it('each poll case is what pollSystemEvents answers', async () => {
    // The own-event skip logs; its text is not what a case pins.
    jest.spyOn(console, 'warn').mockImplementation(() => undefined);
    const answers: Record<string, unknown> = {};
    for (const c of parsed.cases) {
      const input = { edge: 'Events', ...(c.filter === null ? {} : { filter: c.filter }), ...(c.cursor === null ? {} : { cursor: c.cursor }) };
      answers[c.name] = await pollSystemEvents(hostOf(c.records, c.webBaseUrl ?? null), input, DEFAULT_POLL_SETTINGS, Date.parse(c.now));
    }
    // Keyed by name, so a failing diff says which case.
    expect(answers).toEqual(Object.fromEntries(parsed.cases.map((c) => [c.name, c.expect])));
  });
});
