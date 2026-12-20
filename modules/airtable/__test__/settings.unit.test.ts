// The numbers an install may change: webhook pages drained per ping, the retry
// of a request, and how long the base and table names are kept. Each has
// today's number as its default; a value outside its range fails by name.

import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';

import { AirtableAdapter } from '../adapter';
import { AirtableAPIClient } from '../api_client';
import { cachedTables, doorTables } from '../schema_catalog';
import { DEFAULT_AIRTABLE_SETTINGS, airtableSettingsFrom, type AirtableSettings } from '../settings';
import type { AirtableTableMeta } from '../types';

describe('airtableSettingsFrom', () => {
  it('gives today\'s numbers when nothing is set', () => {
    expect(airtableSettingsFrom({})).toEqual({
      webhookPages: 1000,
      retryAttempts: 5,
      retryBudgetSeconds: 45,
      schemaCacheSeconds: 600,
      schemaRereadSeconds: 60,
      schemaEvidenceRereadSeconds: 30,
    });
  });

  it('reads each setting', () => {
    expect(
      airtableSettingsFrom({ webhook_pages: '5', retry_attempts: '2', retry_budget_seconds: '10', schema_cache_seconds: '30', schema_reread_seconds: '7', schema_evidence_reread_seconds: '3' }),
    ).toEqual({ webhookPages: 5, retryAttempts: 2, retryBudgetSeconds: 10, schemaCacheSeconds: 30, schemaRereadSeconds: 7, schemaEvidenceRereadSeconds: 3 });
  });

  it.each([
    ['webhook_pages', '0'],
    ['webhook_pages', '100001'],
    ['retry_attempts', '21'],
    ['retry_budget_seconds', '601'],
    ['schema_cache_seconds', '0'],
    ['schema_cache_seconds', '86401'],
    ['schema_reread_seconds', '3601'],
    ['schema_evidence_reread_seconds', '2.5'],
    ['schema_evidence_reread_seconds', 'soon'],
  ])('refuses %s of %j by name', (name, value) => {
    expect(() => airtableSettingsFrom({ [name]: value })).toThrow(`Airtable setting ${name}: a whole number from`);
  });
});

async function failingAirtable(): Promise<{ baseUrl: string; requests: () => number; close: () => Promise<void> }> {
  let requests = 0;
  const server: Server = createServer((_req, res) => {
    requests += 1;
    res.writeHead(500, { 'content-type': 'application/json' });
    res.end('{}');
  });
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const { port } = server.address() as AddressInfo;
  return { baseUrl: `http://127.0.0.1:${port}`, requests: () => requests, close: () => new Promise<void>((closed) => server.close(() => closed())) };
}

describe('retry_attempts', () => {
  const tries = async (settings: AirtableSettings | undefined) => {
    const airtable = await failingAirtable();
    try {
      const client = new AirtableAPIClient({
        baseUrl: airtable.baseUrl,
        tokens: { accessToken: async () => 'fake', refresh: async () => undefined },
        retry: { sleep: async () => undefined, random: () => 0 },
        ...(settings !== undefined ? { settings } : {}),
      });
      await client.listBases().catch(() => undefined);
      return airtable.requests();
    } finally {
      await airtable.close();
    }
  };

  it('stays 5 tries with no setting', async () => {
    expect(await tries(undefined)).toBe(5);
  });

  it('is the setting when given', async () => {
    expect(await tries({ ...DEFAULT_AIRTABLE_SETTINGS, retryAttempts: 2 })).toBe(2);
  });
});

describe('a request that runs out of tries', () => {
  it('says the settings that raise them', async () => {
    const airtable = await failingAirtable();
    try {
      const client = new AirtableAPIClient({ baseUrl: airtable.baseUrl, tokens: { accessToken: async () => 'fake', refresh: async () => undefined }, retry: { sleep: async () => undefined, random: () => 0 } });
      await expect(client.listBases()).rejects.toThrow('(raise the settings retry_attempts and retry_budget_seconds)');
    } finally {
      await airtable.close();
    }
  });
});

describe('retry_budget_seconds', () => {
  it('ends the tries when the waits would pass it', async () => {
    const airtable = await failingAirtable();
    try {
      const waits: number[] = [];
      const client = new AirtableAPIClient({
        baseUrl: airtable.baseUrl,
        tokens: { accessToken: async () => 'fake', refresh: async () => undefined },
        retry: { sleep: async (ms) => void waits.push(ms), random: () => 1 },
        settings: { ...DEFAULT_AIRTABLE_SETTINGS, retryAttempts: 20, retryBudgetSeconds: 3 },
      });
      await client.listBases().catch(() => undefined);
      expect(waits.reduce((a, b) => a + b, 0)).toBeLessThanOrEqual(3000);
      expect(airtable.requests()).toBeLessThan(20);
    } finally {
      await airtable.close();
    }
  });
});

describe('webhook_pages', () => {
  const ping = { base: { id: 'appA' }, webhook: { id: 'achA' } };
  const drained = async (settings: AirtableSettings) => {
    let asked = 0;
    const client = {
      settings,
      listBases: async () => [{ id: 'appA', name: 'A' }],
      listTables: async () => [],
      listPayloads: async () => {
        asked += 1;
        return { payloads: [], cursor: asked + 1, mightHaveMore: true };
      },
    };
    const adapter = new AirtableAdapter({ tenant: 'team-webhook-pages', client: async () => client as never, files: {} as never });
    const result = await adapter.preprocessInbound({ raw: ping });
    return { asked, checkpoint: result.checkpoint };
  };

  it('stays 1000 pages a ping', async () => {
    expect(await drained(DEFAULT_AIRTABLE_SETTINGS)).toEqual({ asked: 1000, checkpoint: 1001 });
  });

  it('is the setting when given: the cursor is kept for the next ping', async () => {
    expect(await drained({ ...DEFAULT_AIRTABLE_SETTINGS, webhookPages: 3 })).toEqual({ asked: 3, checkpoint: 4 });
  });
});

describe('the schema settings', () => {
  const table = (id: string): AirtableTableMeta => ({ id, name: id, fields: [] }) as unknown as AirtableTableMeta;
  const clientWith = (settings: Partial<AirtableSettings>) => {
    const listTables = jest.fn(async () => [table('tblA')]);
    return { client: { listTables, settings: { ...DEFAULT_AIRTABLE_SETTINGS, ...settings } } as never, listTables };
  };

  // The cache's own clock is not the one the fake timers move, so these two wait for real.
  const later = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));

  it('schema_cache_seconds stays 600: the tables are still kept after 1.2 seconds', async () => {
    const { client, listTables } = clientWith({});
    await cachedTables({ client, teamId: 'team-cache-default', baseId: 'appA' });
    await later(1200);
    await cachedTables({ client, teamId: 'team-cache-default', baseId: 'appA' });
    expect(listTables).toHaveBeenCalledTimes(1);
  });

  it('schema_cache_seconds given as 1: the tables are read again after 1.2 seconds', async () => {
    const { client, listTables } = clientWith({ schemaCacheSeconds: 1 });
    await cachedTables({ client, teamId: 'team-cache-short', baseId: 'appA' });
    await later(1200);
    await cachedTables({ client, teamId: 'team-cache-short', baseId: 'appA' });
    expect(listTables).toHaveBeenCalledTimes(2);
  });

  describe('the windows', () => {
    beforeEach(() => jest.useFakeTimers({ now: 5_000_000 }));
    afterEach(() => jest.useRealTimers());

    it('schema_reread_seconds and schema_evidence_reread_seconds: a change naming a table the kept ones lack reads again once per window', async () => {
      const ask = (client: never, team: string) => doorTables({ client, teamId: team, baseId: 'appA', tableIds: new Set(['tblGone']), fieldIds: new Set() });
      const short = clientWith({ schemaRereadSeconds: 100, schemaEvidenceRereadSeconds: 5 });
      await ask(short.client, 'team-evidence-short');
      short.listTables.mockClear();
      await ask(short.client, 'team-evidence-short');
      expect(short.listTables).toHaveBeenCalledTimes(1);
      await ask(short.client, 'team-evidence-short');
      expect(short.listTables).toHaveBeenCalledTimes(1);
      jest.advanceTimersByTime(6_000);
      await ask(short.client, 'team-evidence-short');
      expect(short.listTables).toHaveBeenCalledTimes(2);

      const long = clientWith({ schemaRereadSeconds: 100, schemaEvidenceRereadSeconds: 60 });
      await ask(long.client, 'team-evidence-long');
      await ask(long.client, 'team-evidence-long');
      long.listTables.mockClear();
      jest.advanceTimersByTime(31_000);
      await ask(long.client, 'team-evidence-long');
      expect(long.listTables).not.toHaveBeenCalled();
    });

    it('schema_reread_seconds: names read longer ago than it are read again, younger ones are kept', async () => {
      const ask = (client: never, team: string) => doorTables({ client, teamId: team, baseId: 'appA', tableIds: new Set(['tblA']), fieldIds: new Set() });
      const kept = clientWith({ schemaRereadSeconds: 100 });
      await cachedTables({ client: kept.client, teamId: 'team-reread-kept', baseId: 'appA' });
      jest.advanceTimersByTime(50_000);
      await ask(kept.client, 'team-reread-kept');
      expect(kept.listTables).toHaveBeenCalledTimes(1);

      const stale = clientWith({ schemaRereadSeconds: 10 });
      await cachedTables({ client: stale.client, teamId: 'team-reread-stale', baseId: 'appA' });
      jest.advanceTimersByTime(11_000);
      await ask(stale.client, 'team-reread-stale');
      expect(stale.listTables).toHaveBeenCalledTimes(2);
    });
  });
});
