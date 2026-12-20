// A record's interactions are read in windows of 364 days (Affinity takes at
// most a year in one request), back from now, until a window holds none. A
// walk that is still finding interactions when it reaches `interaction_windows`
// fails by name instead of ending at the year it happened to read.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import { positionRecordId, makeStablePosition } from 'movement-engine/public/catalog';

import { AffinityAdapter } from '../adapter';
import { AffinityAPIClient } from '../api_client';
import { interactionPagesFrom, interactionWindowsFrom } from '../settings';
import { makeAdapter } from '../testing';
import { globalFetch } from './global_fetch';

const DAY = 24 * 60 * 60 * 1000;

const orgPosition = makeStablePosition({ adapterType: 'affinity', recordType: 'Organization', recordId: '7101', data: { name: 'Acme', domain: 'acme.com' } });

/** An Affinity that holds one email for each age in days and answers each request for the window it names. A broken walk fails in seconds: it answers at most `mostRequests`. */
function affinityHolding(daysAgo: number[], mostRequests = 60) {
  const now = Date.now();
  const held = daysAgo.map((days, n) => ({ id: 1000 + n, type: 3, date: new Date(now - days * DAY).toISOString(), subject: `Mail ${n}` }));
  const requests: { startTime: Date; endTime: Date; type: number }[] = [];
  const { adapter } = makeAdapter();
  const getApiClient = Reflect.get(adapter, 'getApiClient') as () => Promise<Record<string, unknown>>;
  Reflect.set(adapter, 'getApiClient', async () => ({
    ...(await getApiClient.call(adapter)),
    listInteractions: async (args: { type: number; startTime: Date; endTime: Date }) => {
      requests.push({ startTime: args.startTime, endTime: args.endTime, type: args.type });
      if (requests.length > mostRequests) throw new Error('the fake answers no more requests');
      return held.filter((i) => i.type === args.type && Date.parse(i.date) >= args.startTime.getTime() && Date.parse(i.date) <= args.endTime.getTime());
    },
  }));
  return { adapter, requests };
}

function withWindows(adapter: AffinityAdapter, windows: number): AffinityAdapter {
  const host = Reflect.get(adapter, 'host');
  Reflect.set(host, 'interactionWindows', () => windows);
  return adapter;
}

const read = (adapter: AffinityAdapter) => adapter.getRelated({ position: orgPosition, fieldId: 'Interactions', direction: 'outgoing' });

describe('the interactions of a record, read back in windows', () => {
  it('reads past the first year: an interaction 400 days old is returned beside one 10 days old', async () => {
    const { adapter, requests } = affinityHolding([10, 400]);
    const related = await read(adapter);
    expect(related.map((r) => positionRecordId(r.position)).sort()).toEqual(['3:1000', '3:1001']);
    // Window one and two hold something; window three holds nothing and ends the walk: 4 requests each.
    expect(requests).toHaveLength(12);
    for (const request of requests) expect(request.endTime.getTime() - request.startTime.getTime()).toBeLessThanOrEqual(365 * DAY);
  });

  it('stops after the first empty window when the record has nothing older', async () => {
    const { adapter, requests } = affinityHolding([10]);
    expect(await read(adapter)).toHaveLength(1);
    expect(requests).toHaveLength(8);
  });

  it('fails by name when it is still finding interactions after interaction_windows windows', async () => {
    const { adapter, requests } = affinityHolding([10, 400, 800]);
    await expect(read(withWindows(adapter, 2))).rejects.toThrow(
      /AffinityAdapter: reading the interactions of organization 7101 read back 2 windows of 364 days \(to .*\), and there are older ones\. Raise the setting interaction_windows \(now 2\) to read further back\./,
    );
    expect(requests).toHaveLength(12);
  });

  it('reads an exact number of windows without failing, when the window past them is empty', async () => {
    const { adapter } = affinityHolding([10, 400]);
    expect(await read(withWindows(adapter, 2))).toHaveLength(2);
  });

  it('reads the settings as whole numbers of at least 1, naming the setting otherwise', () => {
    expect(interactionWindowsFrom({})).toBe(5);
    expect(interactionPagesFrom({})).toBe(20);
    expect(interactionWindowsFrom({ interaction_windows: '9' })).toBe(9);
    expect(() => interactionWindowsFrom({ interaction_windows: '0' })).toThrow('the setting interaction_windows must be a whole number, at least 1; it is "0"');
    expect(() => interactionPagesFrom({ interaction_pages: 'x' })).toThrow('the setting interaction_pages must be a whole number, at least 1; it is "x"');
  });
});

describe('the pages of one request for interactions', () => {
  function serve(pages: number, repeat = false) {
    const tokens: (string | null)[] = [];
    global.fetch = jest.fn(async (url: URL | RequestInfo) => {
      const parsed = new URL(String(url));
      const token = parsed.searchParams.get('page_token');
      tokens.push(token);
      if (tokens.length > 20) throw new Error('the fake answers no more requests');
      const index = token === null ? 0 : Number(token);
      const next = repeat ? '1' : index + 1 < pages ? String(index + 1) : null;
      return new Response(JSON.stringify({ emails: [{ id: 100 + index, type: 3, date: '2026-07-05T00:00:00.000Z' }], next_page_token: next }), { status: 200, headers: { 'content-type': 'application/json' } });
    }) as unknown as typeof fetch;
    return tokens;
  }
  const client = (pages?: number) => new AffinityAPIClient({ apiKey: 'k', baseUrl: 'https://affinity.test', fetch: globalFetch, ...(pages !== undefined ? { interactionPages: () => pages } : {}) });
  const ask = (c: AffinityAPIClient) => c.listInteractions({ type: 3, organizationId: 7101, startTime: new Date('2026-01-01'), endTime: new Date('2026-12-01') });

  it('follows next_page_token to the end', async () => {
    const tokens = serve(3);
    const rows = await ask(client());
    expect(rows.map((r) => r.id)).toEqual([100, 101, 102]);
    expect(tokens).toEqual([null, '1', '2']);
  });

  it('fails by name past interaction_pages, and when a token comes twice', async () => {
    serve(5);
    await expect(ask(client(2))).rejects.toThrow('stopped after 2 pages (2 interactions) with more still to read. Raise the setting interaction_pages (now 2) to read more.');
    serve(5, true);
    await expect(ask(client())).rejects.toThrow('was given the same page token twice, after 2 pages and 2 interactions');
  });
});
