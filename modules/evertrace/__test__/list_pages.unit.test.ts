// The List Entries poll when a list has more new entries than one poll reads,
// or changes while it is read: no entry is lost, none is delivered twice, and
// the checkpoint never moves past an entry not yet delivered.

import { EvertraceApiError, type EvertraceApiClient, type EvertraceListEntry } from '../api_client';
import { pollEvertrace } from '../poll';
import { evertraceSettingsFrom } from '../settings';

const MARK = Date.UTC(2026, 7, 16, 9, 0, 0);
const log = { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() };
/** The fake answers this many requests and then fails the test, so a broken walk ends in seconds. */
const REQUESTS_ANSWERED = 600;
/** Of 1,100 entries at one time, how many the next polls hand over a second time once the checkpoint keeps only the newest 1,000 ids. */
/** What one run of the fake that reshuffles equal times loses: recorded, not promised. */
const RESHUFFLED_TIES_OUTCOME = { lost: 197, twice: 0 };
const ARRIVING_TWICE_WHEN_NOTHING_IS_REMOVED = 0;
const ARRIVING_TWICE_WHEN_THE_KEPT_IDS_ARE_REMOVED = 200;

function entry(n: number, options: { listId?: string; at?: number } = {}): EvertraceListEntry {
  const createdAt = options.at ?? MARK + n;
  return { id: `e${n}`, workspaceId: 'ws', listId: options.listId ?? 'lst-1', signalId: `sig-${n}`, addedBy: null, createdAt, updatedAt: createdAt };
}

interface Store {
  entries: EvertraceListEntry[];
  lists: Array<{ id: string; name: string }>;
  /** Lists left out of the answer of `/lists`, though they exist. */
  unlisted: Set<string>;
  /** Lists Evertrace answers 403 for, asked by id or for their entries. */
  refused: Set<string>;
  requests: number;
  /** When set, entries made at the same time are answered in an order that changes with every request. */
  reshuffleTies?: boolean;
  /** The page size of every entries request. */
  limits: number[];
  failAtRequest?: number;
  /** Runs after each entries request is answered: the list changing between two requests. */
  afterRequest?: (request: number) => void;
}

/**
 * Evertrace's lists as the fake keeps them. Entries are sorted afresh on every
 * request; entries made at the same time keep the order they were added in.
 */
function listOf(entries: EvertraceListEntry[], options: { failAtRequest?: number; lists?: Array<{ id: string; name: string }> } = {}) {
  const store: Store = { entries, lists: options.lists ?? [{ id: 'lst-1', name: 'Pipeline' }], unlisted: new Set(), refused: new Set(), requests: 0, limits: [], failAtRequest: options.failAtRequest };
  const listed = (list: { id: string; name: string }) => ({
    id: list.id, workspaceId: 'ws', createdBy: null, name: list.name, createdAt: MARK, updatedAt: MARK,
    entriesCount: store.entries.filter((e) => e.listId === list.id).length,
  });
  const client = {
    listLists: async () => store.lists.filter((list) => !store.unlisted.has(list.id)).map(listed),
    getList: async (listId: string) => {
      if (store.refused.has(listId)) throw new EvertraceApiError(403, 'GET', `/lists/${listId}`, '{"error":"forbidden"}');
      const list = store.lists.find((l) => l.id === listId);
      if (list === undefined) throw new EvertraceApiError(404, 'GET', `/lists/${listId}`, '{"error":"not found"}');
      const { entriesCount: _count, ...bare } = listed(list);
      return bare;
    },
    listListEntries: async (listId: string, input: { page?: number; limit?: number; sortOrder?: 'asc' | 'desc' }) => {
      if (store.refused.has(listId)) throw new EvertraceApiError(403, 'GET', `/lists/${listId}/entries`, '{"error":"forbidden"}');
      store.requests += 1;
      store.limits.push(input.limit ?? 100);
      if (store.requests > REQUESTS_ANSWERED) throw new Error('the fake answers no more requests');
      if (store.failAtRequest !== undefined && store.requests === store.failAtRequest) throw new Error('Evertrace answered 500');
      const page = input.page ?? 1;
      const limit = input.limit ?? 100;
      const order = input.sortOrder === 'asc' ? 1 : -1;
      const tie = (e: EvertraceListEntry) => (store.reshuffleTies ? ((Number(e.id.slice(1)) * 2654435761 + store.requests * 40503) >>> 0) % 9973 : 0);
      const sorted = store.entries.filter((e) => e.listId === listId).sort((a, b) => order * (a.createdAt - b.createdAt) || tie(a) - tie(b));
      const data = sorted.slice((page - 1) * limit, page * limit);
      store.afterRequest?.(store.requests);
      return { data, meta: { page, limit } };
    },
  } as unknown as EvertraceApiClient;
  return { store, client };
}

async function poll(client: EvertraceApiClient, cursor: unknown, listPages?: number) {
  const settings = evertraceSettingsFrom(listPages === undefined ? {} : { list_pages: String(listPages) });
  const answer = await pollEvertrace(client, { edge: 'List Entries', cursor }, { log, settings });
  const delivered = answer.arrivals.map((a) => ('identity' in a ? a.identity : ''));
  return { delivered, cursor: answer.cursor };
}

/** Polls until one delivers nothing (at most `most` polls), and every delivery in order. */
async function pollUntilQuiet(client: EvertraceApiClient, cursor: unknown, options: { listPages?: number; most?: number } = {}) {
  const all: string[] = [];
  let at = cursor;
  for (let polls = 0; polls < (options.most ?? 10); polls++) {
    const next = await poll(client, at, options.listPages);
    at = next.cursor;
    if (next.delivered.length === 0) return { all, cursor: at };
    all.push(...next.delivered);
  }
  throw new Error(`still delivering after ${options.most ?? 10} polls`);
}

const range = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => entry(from + i));
const named = (entries: EvertraceListEntry[]) => entries.map((e) => `${e.listId}:${e.id}`).sort();
/** Entries made before the mark: never delivered. */
const older = (count: number) => Array.from({ length: count }, (_, i) => entry(10_000 + i, { at: MARK - 1 - i }));

/** Each entry delivered once, and every one of `expected` among them. */
function expectEachOnce(all: string[], expected: EvertraceListEntry[]) {
  expect(new Set(all).size).toBe(all.length);
  expect([...all].sort()).toEqual(named(expected));
}

describe('the List Entries poll with more new entries than one poll reads', () => {
  it('25 pages at once: every entry arrives, none twice, and the poll after has nothing', async () => {
    const { client } = listOf(range(1, 2500));
    const first = await poll(client, { createdAfter: MARK });
    expect(first.delivered.length).toBeGreaterThan(1500);
    const { all } = await pollUntilQuiet(client, first.cursor);
    expectEachOnce([...first.delivered, ...all], range(1, 2500));
  });

  it('10,000 new entries: every one arrives once, in the number of requests the README states', async () => {
    const { client, store } = listOf(range(1, 10_000));
    store.requests = -100_000;
    const { all } = await pollUntilQuiet(client, { createdAfter: MARK }, { most: 12 });
    expectEachOnce(all, range(1, 10_000));
    // The last poll, which finds nothing, costs one request; the README says about 200.
    expect(store.requests + 100_000).toBeGreaterThan(150);
    expect(store.requests + 100_000).toBeLessThan(260);
  });

  it('entries added between the two polls arrive once and the older ones are not skipped', async () => {
    const { client, store } = listOf(range(1, 2500));
    const first = await poll(client, { createdAfter: MARK });
    store.entries.push(...range(2501, 2650));
    const { all } = await pollUntilQuiet(client, first.cursor);
    expectEachOnce([...first.delivered, ...all], range(1, 2650));
  });

  it('entries removed between the two polls do not make the next poll skip an older one', async () => {
    const { client, store } = listOf(range(1, 2500));
    const first = await poll(client, { createdAfter: MARK });
    store.entries = store.entries.filter((e) => e.createdAt - MARK < 2300 || e.createdAt - MARK >= 2450);
    const { all } = await pollUntilQuiet(client, first.cursor);
    const both = [...first.delivered, ...all];
    for (const e of store.entries) expect(both).toContain(`lst-1:${e.id}`);
    expect(new Set(both).size).toBe(both.length);
  });

  it('a page that fails midway leaves the checkpoint where it was, and the next poll reads everything', async () => {
    const { client, store } = listOf(range(1, 2500), { failAtRequest: 15 });
    const cursor = { createdAfter: MARK };
    await expect(poll(client, cursor)).rejects.toThrow(/500/);
    expect(cursor).toEqual({ createdAfter: MARK });
    store.failAtRequest = undefined;
    const { all } = await pollUntilQuiet(client, cursor);
    expectEachOnce(all, range(1, 2500));
  });

  it('a page that fails while the rest is being read keeps the rest to be read', async () => {
    const { client, store } = listOf(range(1, 2500));
    const first = await poll(client, { createdAfter: MARK });
    store.requests = 0;
    store.failAtRequest = 3;
    await expect(poll(client, first.cursor)).rejects.toThrow(/500/);
    store.failAtRequest = undefined;
    const { all } = await pollUntilQuiet(client, first.cursor);
    expectEachOnce([...first.delivered, ...all], range(1, 2500));
  });

  it('list_pages sets how many pages one poll reads', async () => {
    const { client, store } = listOf(range(1, 450));
    const first = await poll(client, { createdAfter: MARK }, 2);
    expect(first.delivered.length).toBeGreaterThan(100);
    expect(first.delivered.length).toBeLessThanOrEqual(200);
    store.requests = 0;
    const { all } = await pollUntilQuiet(client, first.cursor, { listPages: 2 });
    expectEachOnce([...first.delivered, ...all], range(1, 450));
  });

  it('a ceiling of one page still moves on at every poll', async () => {
    const { client } = listOf(range(1, 350));
    const { all } = await pollUntilQuiet(client, { createdAfter: MARK }, { listPages: 1, most: 8 });
    expectEachOnce(all, range(1, 350));
  });

  it('a list that fits in one page costs one request and keeps a small checkpoint', async () => {
    const { client, store } = listOf([...range(1, 50), ...older(60)]);
    const first = await poll(client, { createdAfter: MARK });
    expect(first.delivered).toHaveLength(50);
    expect(store.requests).toBe(1);
    expect(first.cursor).toEqual({ createdAfter: MARK, lists: { 'lst-1': { after: MARK + 50, seen: ['e50'] } } });
  });
});

describe('a list that changes between polls or while it is read (LIMITS-A review)', () => {
  it.each([600, 1600])('E1: %i delivered entries removed before the rest is read: the rest still arrives', async (removed) => {
    const { client, store } = listOf([...range(1, 2500), ...older(300)]);
    const first = await poll(client, { createdAfter: MARK });
    // The newest delivered entries go, as a run that moves processed entries off the list does.
    const newest = first.delivered.map((id) => Number(id.slice('lst-1:e'.length))).sort((a, b) => b - a).slice(0, removed);
    store.entries = store.entries.filter((e) => !newest.includes(Number(e.id.slice(1))));
    const { all } = await pollUntilQuiet(client, first.cursor);
    expectEachOnce([...first.delivered, ...all], range(1, 2500));
  });

  it('E2: 350 entries made in one millisecond, 150 of the delivered ones removed: every one arrives once', async () => {
    const T = MARK + 1;
    const group = Array.from({ length: 350 }, (_, i) => entry(i + 1, { at: T }));
    const { client, store } = listOf([...group, ...older(20)]);
    const first = await poll(client, { createdAfter: MARK }, 2);
    expect(first.delivered.length).toBeGreaterThan(0);
    const delivered = new Set(first.delivered);
    const gone = group.filter((e) => delivered.has(`lst-1:${e.id}`)).slice(0, 150).map((e) => e.id);
    store.entries = store.entries.filter((e) => !gone.includes(e.id));
    const { all } = await pollUntilQuiet(client, first.cursor, { listPages: 2 });
    expectEachOnce([...first.delivered, ...all], group);
  });

  it('C1: 1,100 entries made in one millisecond are all delivered, the poll goes on, and the checkpoint keeps 1,000 ids', async () => {
    const T = MARK + 1;
    const group = Array.from({ length: 1100 }, (_, i) => entry(i + 1, { at: T }));
    const { client } = listOf([...older(10), ...group]);
    const first = await poll(client, { createdAfter: MARK });
    expect(first.delivered.sort()).toEqual(named(group));
    const kept = (first.cursor as { lists: { 'lst-1': { seen: string[] } } }).lists['lst-1'].seen;
    expect(kept).toHaveLength(1000);
    expect(log.warn).toHaveBeenCalledWith(expect.stringMatching(/list "Pipeline" \(lst-1\).*1000 ids/));
    const rest = await pollUntilQuiet(client, first.cursor);
    expect(rest.all).toHaveLength(ARRIVING_TWICE_WHEN_NOTHING_IS_REMOVED);
  });

  it('C1: the same 1,100 read 3 pages at a poll: none lost, and the number that arrive a second time is the one stated', async () => {
    const T = MARK + 1;
    const group = Array.from({ length: 1100 }, (_, i) => entry(i + 1, { at: T }));
    const { client } = listOf([...older(10), ...group]);
    const { all } = await pollUntilQuiet(client, { createdAfter: MARK }, { listPages: 3, most: 30 });
    expect(new Set(all)).toEqual(new Set(named(group)));
    expect(all.length - 1100).toBe(ARRIVING_TWICE_WHEN_NOTHING_IS_REMOVED);
  });

  it('C1: when the delivered ones that the checkpoint kept are removed, the ones whose ids it dropped arrive a second time (200 here), and nothing is lost', async () => {
    const T = MARK + 1;
    const group = Array.from({ length: 1100 }, (_, i) => entry(i + 1, { at: T }));
    const { client, store } = listOf([...older(10), ...group]);
    const first = await poll(client, { createdAfter: MARK });
    // Entries 101 to 1,100 are the ones the checkpoint kept; processed entries leaving the list is ordinary.
    store.entries = store.entries.filter((e) => e.createdAt < T || Number(e.id.slice(1)) <= 200);
    const { all } = await pollUntilQuiet(client, first.cursor);
    // Going back to the start of the list puts the delivered 1 to 100 first among the kept ids, so the next 101 to 200 fall out of them and come again.
    expect(all.sort()).toEqual(named(group.slice(0, 200)));
    expect(all).toHaveLength(ARRIVING_TWICE_WHEN_THE_KEPT_IDS_ARE_REMOVED);
  });

  it('E4: an entry removed between two page requests does not let the next one slip between them', async () => {
    const { client, store } = listOf([...range(1, 250), ...older(300)]);
    // After the first request, the newest entry goes: every later entry moves up one place.
    store.afterRequest = (request) => {
      if (request === 1) store.entries = store.entries.filter((e) => e.id !== 'e250');
    };
    const { all } = await pollUntilQuiet(client, { createdAfter: MARK });
    const left = range(1, 249);
    for (const e of left) expect(all).toContain(`lst-1:${e.id}`);
    expect(new Set(all).size).toBe(all.length);
  });

  it('E4: older entries removed while a list that is behind is read oldest first: none of the new ones slips', async () => {
    const { client, store } = listOf([...range(1, 1200), ...older(300)]);
    let removed = 0;
    store.afterRequest = () => {
      // 30 older entries go after each request, so every page starts 30 places earlier than the last request said.
      const old = store.entries.filter((e) => e.createdAt < MARK).slice(0, 30).map((e) => e.id);
      removed += old.length;
      store.entries = store.entries.filter((e) => !old.includes(e.id));
    };
    const { all } = await pollUntilQuiet(client, { createdAfter: MARK }, { listPages: 5 });
    expect(removed).toBeGreaterThan(0);
    expectEachOnce(all, range(1, 1200));
  });

  it('I3: an entry added while a list that is behind is read arrives, once, at a later poll', async () => {
    const { client, store } = listOf([...range(1, 1200), ...older(300)]);
    let next = 1201;
    store.afterRequest = (request) => {
      if (request === 3 || request === 6) store.entries.push(...range(next, next + 4)), (next += 5);
    };
    const { all } = await pollUntilQuiet(client, { createdAfter: MARK }, { listPages: 3, most: 30 });
    expect(next).toBe(1211);
    expectEachOnce(all, range(1, 1210));
  });

  it('I3: entries removed from the middle of the unread stretch are gone, and every other one arrives once', async () => {
    const { client, store } = listOf([...range(1, 1200), ...older(300)]);
    const first = await poll(client, { createdAfter: MARK }, 3);
    const undelivered = range(1, 1200).filter((e) => !first.delivered.includes(`lst-1:${e.id}`));
    const middle = undelivered.slice(200, 700).map((e) => e.id);
    expect(middle).toHaveLength(500);
    store.entries = store.entries.filter((e) => !middle.includes(e.id));
    const { all } = await pollUntilQuiet(client, first.cursor, { listPages: 3, most: 30 });
    expectEachOnce([...first.delivered, ...all], range(1, 1200).filter((e) => !middle.includes(e.id)));
  });

  it('UNTRIED CONDITION, not a guarantee: entries made at one time answered in a different order each request may be lost or arrive twice', async () => {
    const T = MARK + 1;
    const group = Array.from({ length: 450 }, (_, i) => entry(i + 1, { at: T }));
    const { client, store } = listOf([...older(10), ...group]);
    store.reshuffleTies = true;
    const { all } = await pollUntilQuiet(client, { createdAfter: MARK }, { listPages: 2, most: 30 });
    const lost = group.filter((e) => !all.includes(`lst-1:${e.id}`)).length;
    // What happens under it is recorded, not promised: this run loses entries (see the README's one condition).
    expect({ lost, twice: all.length - new Set(all).size }).toEqual(RESHUFFLED_TIES_OUTCOME);
  });

  it('E3: new entries arriving as fast as one poll reads: the checkpoint does not grow, and everything arrives once they stop', async () => {
    const { client, store } = listOf([...range(1, 150), ...older(50)]);
    let cursor: unknown = { createdAfter: MARK };
    const all: string[] = [];
    const sizes: number[] = [];
    let next = 151;
    for (let polls = 0; polls < 10; polls++) {
      store.entries.push(...range(next, next + 149));
      next += 150;
      store.requests = 0;
      const answer = await poll(client, cursor, 1);
      all.push(...answer.delivered);
      cursor = answer.cursor;
      sizes.push(JSON.stringify(cursor).length);
      // A poll's requests stay bounded however far behind the list is.
      expect(store.requests).toBeLessThanOrEqual(1 + 1 + 40);
    }
    expect(Math.max(...sizes)).toBeLessThanOrEqual(sizes[0]! + 40);
    const rest = await pollUntilQuiet(client, cursor, { listPages: 5, most: 30 });
    expectEachOnce([...all, ...rest.all], range(1, next - 1));
  });

  it('C2: every request for entries asks for pages of 100, wherever the read starts', async () => {
    const { client, store } = listOf([...range(1, 1234), ...older(300)]);
    const first = await poll(client, { createdAfter: MARK }, 4);
    const done = new Set(first.delivered);
    store.entries = store.entries.filter((e) => !done.has(`lst-1:${e.id}`) || Number(e.id.slice(1)) % 7 !== 0);
    const { all } = await pollUntilQuiet(client, first.cursor, { listPages: 4 });
    expectEachOnce([...first.delivered, ...all], range(1, 1234));
    expect(store.limits.length).toBeGreaterThan(10);
    expect(new Set(store.limits)).toEqual(new Set([100]));
  });

  it('E3: a place inside delivered ties of the list start, with one page allowed: the page that finds the place again does not use up the poll', async () => {
    const T = MARK + 5;
    const group = Array.from({ length: 400 }, (_, i) => entry(i + 1, { at: T }));
    const { client } = listOf([...older(20), ...group]);
    // The first 300 of the group were delivered, and the last read stopped at the list's start.
    const cursor = { createdAfter: MARK, lists: { 'lst-1': { after: T, seen: group.slice(0, 300).map((e) => e.id), from: 0 } } };
    const before = JSON.stringify(cursor);
    const answer = await poll(client, cursor, 1);
    expect(answer.delivered.length).toBeGreaterThan(0);
    expect(JSON.stringify(cursor)).toBe(before);
    const { all } = await pollUntilQuiet(client, answer.cursor, { listPages: 1 });
    expectEachOnce([...answer.delivered, ...all], group.slice(300));
  });

  it('E5: a list left out of one answer of the list of lists loses nothing', async () => {
    const lists = [{ id: 'lst-1', name: 'Pipeline' }, { id: 'lst-2', name: 'Watchlist' }];
    const a = range(1, 50);
    // Older than the newest entry of the other list, so a mark shared by both lists would pass them.
    const b = Array.from({ length: 40 }, (_, i) => entry(100 + i, { listId: 'lst-2', at: MARK + 1 + i }));
    const { client, store } = listOf([...a, ...b], { lists });
    store.unlisted.add('lst-2');
    const first = await poll(client, { createdAfter: MARK });
    store.unlisted.clear();
    const { all } = await pollUntilQuiet(client, first.cursor);
    expectEachOnce([...first.delivered, ...all], [...a, ...b]);
  });

  it('E5: a list that is behind and left out of one answer carries on where it stopped', async () => {
    const lists = [{ id: 'lst-1', name: 'Pipeline' }, { id: 'lst-2', name: 'Watchlist' }];
    const b = Array.from({ length: 450 }, (_, i) => entry(100 + i, { listId: 'lst-2' }));
    const { client, store } = listOf([...b, ...range(1, 10)], { lists });
    const first = await poll(client, { createdAfter: MARK }, 2);
    store.unlisted.add('lst-2');
    store.entries.push(...range(11, 20));
    const second = await poll(client, first.cursor, 2);
    store.unlisted.clear();
    const { all } = await pollUntilQuiet(client, second.cursor, { listPages: 2 });
    expectEachOnce([...first.delivered, ...second.delivered, ...all], [...b, ...range(1, 20)]);
  });

  it('E5: a list that is gone (not found) gives up its part of the checkpoint, and the poll carries on', async () => {
    const lists = [{ id: 'lst-1', name: 'Pipeline' }, { id: 'lst-2', name: 'Watchlist' }];
    const b = Array.from({ length: 5 }, (_, i) => entry(100 + i, { listId: 'lst-2' }));
    const { client, store } = listOf([...b, ...range(1, 5)], { lists });
    const first = await poll(client, { createdAfter: MARK });
    expect(Object.keys((first.cursor as { lists: object }).lists).sort()).toEqual(['lst-1', 'lst-2']);
    store.lists = store.lists.filter((l) => l.id !== 'lst-2');
    store.entries.push(...range(6, 8));
    const second = await poll(client, first.cursor);
    expect(second.delivered.sort()).toEqual(named(range(6, 8)));
    expect(Object.keys((second.cursor as { lists: object }).lists)).toEqual(['lst-1']);
  });
});

describe('a list that Evertrace refuses (I1)', () => {
  const lists = [{ id: 'lst-1', name: 'Pipeline' }, { id: 'lst-2', name: 'Watchlist' }];
  const b = (n: number) => Array.from({ length: n }, (_, i) => entry(100 + i, { listId: 'lst-2' }));

  it('a list that is left out of the lists and answers 403 keeps its place, and the other lists are delivered at every poll', async () => {
    const { client, store } = listOf([...b(5), ...range(1, 5)], { lists });
    const first = await poll(client, { createdAfter: MARK });
    const place = JSON.stringify((first.cursor as { lists: Record<string, unknown> }).lists['lst-2']);
    store.unlisted.add('lst-2');
    store.refused.add('lst-2');
    for (const at of [6, 11]) {
      store.entries.push(...range(at, at + 4));
      log.error.mockClear();
      const next = await poll(client, first.cursor);
      expect(next.delivered.sort()).toEqual(named(range(at, at + 4)));
      expect(JSON.stringify((next.cursor as { lists: Record<string, unknown> }).lists['lst-2'])).toBe(place);
      expect(log.error).toHaveBeenCalledWith(expect.stringMatching(/list lst-2.*403.*place is kept/));
      first.cursor = next.cursor;
    }
    store.refused.clear();
    store.unlisted.clear();
    store.entries.push(...b(3).map((e, i) => entry(200 + i, { listId: 'lst-2' })));
    const back = await poll(client, first.cursor);
    expect(back.delivered.sort()).toEqual(named([200, 201, 202].map((n) => entry(n, { listId: 'lst-2' }))));
  });

  it('a listed list whose entries answer 403 keeps its place, and the other lists are delivered', async () => {
    const { client, store } = listOf([...b(5), ...range(1, 5)], { lists });
    const first = await poll(client, { createdAfter: MARK });
    store.refused.add('lst-2');
    store.entries.push(...range(6, 8), ...b(2).map((e, i) => entry(300 + i, { listId: 'lst-2' })));
    log.error.mockClear();
    const next = await poll(client, first.cursor);
    expect(next.delivered.sort()).toEqual(named(range(6, 8)));
    expect(log.error).toHaveBeenCalledWith(expect.stringMatching(/list "Watchlist" \(lst-2\).*403/));
    store.refused.clear();
    const back = await poll(client, next.cursor);
    expect(back.delivered.sort()).toEqual(named([300, 301].map((n) => entry(n, { listId: 'lst-2' }))));
  });
});

describe('a checkpoint written by an earlier version', () => {
  it('the stretches the round before kept are each read, and none of their entries is lost', async () => {
    const { client } = listOf([...range(1, 2500), ...older(10)]);
    // As the earlier version left it after reading the newest 2,000.
    const cursor = { createdAfter: MARK + 2500, gaps: [{ listId: 'lst-1', after: MARK, before: MARK + 501, page: 21, seenAtBefore: ['e501'] }] };
    const { all } = await pollUntilQuiet(client, cursor);
    for (const e of range(1, 500)) expect(all).toContain(`lst-1:${e.id}`);
    expect(new Set(all).size).toBe(all.length);
  });

  it('a stretch it cannot read fails the poll by name', async () => {
    const { client } = listOf(range(1, 5));
    await expect(poll(client, { createdAfter: MARK, gaps: [{ listId: 'lst-1', after: 'soon' }] })).rejects.toThrow(/checkpoint/);
    await expect(poll(client, { createdAfter: MARK, lists: { 'lst-1': { after: MARK, seen: [3] } } })).rejects.toThrow(/checkpoint/);
  });
});

describe('evertraceSettingsFrom', () => {
  it('defaults list_pages to 20', () => {
    expect(evertraceSettingsFrom({})).toMatchObject({ listPages: 20 });
  });

  it.each(['0', '-1', 'ten', '1.5', ''])('refuses list_pages %j naming the setting', (raw) => {
    expect(() => evertraceSettingsFrom({ list_pages: raw })).toThrow(/Evertrace setting list_pages/);
  });
});
