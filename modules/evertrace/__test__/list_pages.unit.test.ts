// The List Entries poll when a list has more new entries than one poll reads:
// no entry is dropped, none is delivered twice, and the checkpoint never moves
// past what was read.

import type { EvertraceApiClient, EvertraceListEntry } from '../api_client';
import { pollEvertrace } from '../poll';
import { evertraceSettingsFrom } from '../settings';

const MARK = Date.UTC(2026, 7, 16, 9, 0, 0);
const log = { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() };
/** The fake answers this many requests and then fails the test, so a broken walk ends in seconds. */
const REQUESTS_ANSWERED = 400;

function entry(n: number): EvertraceListEntry {
  return {
    id: `e${n}`, workspaceId: 'ws', listId: 'lst-1', signalId: `sig-${n}`, addedBy: null,
    createdAt: MARK + n, updatedAt: MARK + n,
  };
}

/** A list the fake keeps newest first; `entries` may change between polls. */
function listOf(entries: EvertraceListEntry[], options: { failAtRequest?: number } = {}) {
  const store = { entries, requests: 0, failAtRequest: options.failAtRequest };
  const client = {
    listLists: async () => [{ id: 'lst-1', workspaceId: 'ws', createdBy: null, name: 'Pipeline', createdAt: MARK, updatedAt: MARK, entriesCount: store.entries.length }],
    listListEntries: async (_listId: string, input: { page?: number; limit?: number }) => {
      store.requests += 1;
      if (store.requests > REQUESTS_ANSWERED) throw new Error('the fake answers no more requests');
      if (store.failAtRequest !== undefined && store.requests === store.failAtRequest) throw new Error('Evertrace answered 500');
      const page = input.page ?? 1;
      const limit = input.limit ?? 100;
      const sorted = [...store.entries].sort((a, b) => b.createdAt - a.createdAt);
      return { data: sorted.slice((page - 1) * limit, page * limit), meta: { page, limit } };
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

const range = (from: number, to: number) => Array.from({ length: to - from + 1 }, (_, i) => entry(from + i));
const named = (numbers: number[]) => numbers.map((n) => `lst-1:e${n}`).sort();

describe('the List Entries poll with more new entries than one poll reads', () => {
  it('25 pages at once: two polls deliver every entry, none twice', async () => {
    const { client } = listOf(range(1, 2500));
    const first = await poll(client, { createdAfter: MARK });
    expect(first.delivered).toHaveLength(2000);
    const second = await poll(client, first.cursor);
    const all = [...first.delivered, ...second.delivered];
    expect(new Set(all).size).toBe(all.length);
    expect([...all].sort()).toEqual(named(range(1, 2500).map((e) => Number(e.id.slice(1)))));
    const third = await poll(client, second.cursor);
    expect(third.delivered).toEqual([]);
  });

  it('entries added between the two polls arrive once and the older ones are not skipped', async () => {
    const { client, store } = listOf(range(1, 2500));
    const first = await poll(client, { createdAfter: MARK });
    store.entries.push(...range(2501, 2650));
    const second = await poll(client, first.cursor);
    const third = await poll(client, second.cursor);
    const all = [...first.delivered, ...second.delivered, ...third.delivered];
    expect(new Set(all).size).toBe(all.length);
    expect(all).toHaveLength(2650);
  });

  it('entries removed between the two polls do not make the next poll skip an older one', async () => {
    const { client, store } = listOf(range(1, 2500));
    const first = await poll(client, { createdAfter: MARK });
    // 150 of the entries already read go, so every page number below them shifts up by one and a half pages.
    store.entries = store.entries.filter((e) => e.createdAt - MARK < 2300 || e.createdAt - MARK >= 2450);
    const second = await poll(client, first.cursor);
    const all = [...first.delivered, ...second.delivered];
    for (const e of store.entries) expect(all).toContain(`lst-1:${e.id}`);
    expect(new Set(all).size).toBe(all.length);
  });

  it('a page that fails midway leaves the checkpoint where it was, and the next poll reads everything', async () => {
    const { client, store } = listOf(range(1, 2500), { failAtRequest: 15 });
    const cursor = { createdAfter: MARK };
    await expect(poll(client, cursor)).rejects.toThrow(/500/);
    expect(cursor).toEqual({ createdAfter: MARK });
    store.failAtRequest = undefined;
    const first = await poll(client, cursor);
    const second = await poll(client, first.cursor);
    expect(new Set([...first.delivered, ...second.delivered]).size).toBe(2500);
  });

  it('a page that fails while the rest is being read keeps the rest to be read', async () => {
    const { client, store } = listOf(range(1, 2500));
    const first = await poll(client, { createdAfter: MARK });
    store.requests = 0;
    store.failAtRequest = 3;
    await expect(poll(client, first.cursor)).rejects.toThrow(/500/);
    store.failAtRequest = undefined;
    const second = await poll(client, first.cursor);
    expect(new Set([...first.delivered, ...second.delivered]).size).toBe(2500);
  });

  it('list_pages sets how many pages one poll reads', async () => {
    const { client } = listOf(range(1, 450));
    const first = await poll(client, { createdAfter: MARK }, 2);
    expect(first.delivered).toHaveLength(200);
    const second = await poll(client, first.cursor, 2);
    const third = await poll(client, second.cursor, 2);
    // A poll that starts a page back to prove nothing was skipped has two pages for one new page.
    const fourth = await poll(client, third.cursor, 2);
    const all = [...first.delivered, ...second.delivered, ...third.delivered, ...fourth.delivered];
    expect(new Set(all).size).toBe(450);
    expect(all).toHaveLength(450);
  });

  it('a ceiling of one page still moves on at every poll', async () => {
    const { client } = listOf(range(1, 350));
    const all: string[] = [];
    let cursor: unknown = { createdAfter: MARK };
    for (let polls = 0; polls < 8; polls++) {
      const next = await poll(client, cursor, 1);
      all.push(...next.delivered);
      cursor = next.cursor;
    }
    expect(new Set(all).size).toBe(350);
    expect(all).toHaveLength(350);
  });

  it('a list that fits in the pages read keeps a plain checkpoint', async () => {
    const { client } = listOf(range(1, 150));
    const first = await poll(client, { createdAfter: MARK });
    expect(first.delivered).toHaveLength(150);
    expect(first.cursor).toEqual({ createdAfter: MARK + 150 });
  });
});

describe('evertraceSettingsFrom', () => {
  it('defaults list_pages to 20', () => {
    expect(evertraceSettingsFrom({})).toEqual({ listPages: 20 });
  });

  it.each(['0', '-1', 'ten', '1.5', ''])('refuses list_pages %j naming the setting', (raw) => {
    expect(() => evertraceSettingsFrom({ list_pages: raw })).toThrow(/Evertrace setting list_pages/);
  });
});
