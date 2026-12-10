// The module's seams with its host: how the context's credential becomes a
// client, and what the module declares.

import { emptyOcrSlot, keepingNoAnswers, refusingRecords, type CredentialFields, type ModuleContext } from 'module-kit';
import { emptyBrowserSlot } from 'movement-engine/public/browser';

import { pipedriveClientFrom, pipedriveModule } from '../index';

interface Seen {
  url: string;
  headers: Record<string, string>;
}

function contextOver(fields: () => CredentialFields, config: { baseUrlOverride?: string } = {}): { ctx: ModuleContext; seen: Seen[] } {
  const refuse = (): never => {
    throw new Error('not used');
  };
  const seen: Seen[] = [];
  const ctx: ModuleContext = {
    credential: { name: 'pipedrive', fields: async () => fields(), update: async () => refuse() },
    spend: { charge: () => undefined },
    fetch: (async (url: string | URL | Request, init?: RequestInit) => {
      seen.push({ url: String(url), headers: Object.fromEntries(Object.entries((init?.headers ?? {}) as Record<string, string>)) });
      return new Response(JSON.stringify({ success: true, data: [], additional_data: { next_cursor: null } }), { status: 200 });
    }) as typeof fetch,
    log: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
    files: { put: refuse, read: refuse, expose: refuse },
    kv: { get: refuse, set: refuse, delete: refuse, list: refuse, compareAndSet: refuse },
    models: { chat: refuse, chatStructured: refuse },
    identities: { list: refuse, find: refuse },
    browser: emptyBrowserSlot('none'),
    ocr: emptyOcrSlot('none'),
    records: refusingRecords('none'),
    host: keepingNoAnswers,
    config: { tenant: 'team-1', constructionArgs: {}, ...config },
  };
  return { ctx, seen };
}

describe('pipedriveClientFrom', () => {
  it('says how to add a token when the credential holds none', async () => {
    await expect(pipedriveClientFrom(contextOver(() => ({})).ctx)()).rejects.toThrow(/holds no API token\. Add one: listen-fire credential add --module pipedrive/);
  });

  it('reaches api.pipedrive.com’s v2 through the host fetch, with the token in x-api-token', async () => {
    const { ctx, seen } = contextOver(() => ({ apiToken: 'tok' }));
    await (await pipedriveClientFrom(ctx)()).listDeals(1);
    expect(seen).toEqual([
      {
        url: 'https://api.pipedrive.com/api/v2/deals?limit=1',
        headers: { 'x-api-token': 'tok', Accept: 'application/json', 'User-Agent': 'listen-fire' },
      },
    ]);
  });

  it('reaches the host base URL override (the dev loop fake) instead', async () => {
    const { ctx, seen } = contextOver(() => ({ apiToken: 'k' }), { baseUrlOverride: 'http://127.0.0.1:1/pipedrive/' });
    await (await pipedriveClientFrom(ctx)()).listPersons(1);
    expect(seen.map((s) => s.url)).toEqual(['http://127.0.0.1:1/pipedrive/api/v2/persons?limit=1']);
  });

  it('reads the credential per call, so an edit between calls is seen by the next', async () => {
    let fields: CredentialFields = { apiToken: 'one' };
    const { ctx, seen } = contextOver(() => fields);
    const source = pipedriveClientFrom(ctx);
    const first = await source();
    expect(await source()).toBe(first);
    fields = { apiToken: 'two' };
    await (await source()).listDeals(1);
    expect(seen.map((s) => s.headers['x-api-token'])).toEqual(['two']);
  });
});

describe('pipedriveModule', () => {
  it('declares one required API token field', () => {
    expect(pipedriveModule.credentials[0]?.fields.map((f) => f.name)).toEqual(['apiToken']);
  });

  it('is a read graph with one write, no listens and no door', () => {
    const { manifest } = pipedriveModule;
    expect(manifest.supportedTriggers).toEqual([]);
    expect(manifest.methods).toEqual(expect.arrayContaining(['getRelated', 'createRecord']));
    for (const absent of ['updateRecord', 'deleteRecord', 'checkInbound']) expect(manifest.methods).not.toContain(absent);
    expect(pipedriveModule).not.toHaveProperty('inbound');
  });
});
