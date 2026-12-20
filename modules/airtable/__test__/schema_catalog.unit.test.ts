// How often the module reads a base's tables again on the evidence of a
// delivery: a field deleted since still appears in change payloads, so an
// unknown field id must not make every delivery read the base.

import { cachedTables, doorTables, fieldsForRows } from '../schema_catalog';
import { DEFAULT_AIRTABLE_SETTINGS } from '../settings';
import type { AirtableAPIClient } from '../api_client';

const field = (id: string, name: string) => ({ id, name, type: 'singleLineText' });
const table = (fields: ReturnType<typeof field>[]) => ({ id: 'tblA', name: 'Deals', fields });

function client(reads: () => ReturnType<typeof table>[]): { client: AirtableAPIClient; listTables: jest.Mock } {
  const listTables = jest.fn(async () => reads());
  return { client: { listTables, settings: DEFAULT_AIRTABLE_SETTINGS } as unknown as AirtableAPIClient, listTables };
}

const base = (n: number) => ({ teamId: 'team-sc', baseId: `app${n}` });
const NOW = Date.parse('2026-12-10T09:00:00Z');

beforeEach(() => jest.useFakeTimers({ now: NOW, doNotFake: ['nextTick', 'setImmediate', 'queueMicrotask'] }));
afterEach(() => jest.useRealTimers());

describe('doorTables', () => {
  it('ten deliveries naming a field id that never resolves make one listTables call', async () => {
    const { client: c, listTables } = client(() => [table([field('fld1', 'Name')])]);
    await cachedTables({ ...base(1), client: c });
    listTables.mockClear();
    for (let i = 0; i < 10; i += 1) {
      await doorTables({ ...base(1), client: c, tableIds: new Set(['tblA']), fieldIds: new Set(['fld1', 'fldDeleted']) });
      jest.setSystemTime(NOW + (i + 1) * 1000);
    }
    expect(listTables).toHaveBeenCalledTimes(1);
  });

  it('reads again once the window has passed, and fills a field the read resolves', async () => {
    let schema = [table([field('fld1', 'Name')])];
    const { client: c, listTables } = client(() => schema);
    const ask = () => doorTables({ ...base(2), client: c, tableIds: new Set(['tblA']), fieldIds: new Set(['fld1', 'fld2']) });
    await cachedTables({ ...base(2), client: c });
    listTables.mockClear();
    await ask();
    expect(listTables).toHaveBeenCalledTimes(1);
    schema = [table([field('fld1', 'Name'), field('fld2', 'Tags')])];
    jest.setSystemTime(NOW + 10_000);
    expect((await ask())[0].fields.map((f) => f.id)).toEqual(['fld1']);
    expect(listTables).toHaveBeenCalledTimes(1);
    jest.setSystemTime(NOW + 31_000);
    expect((await ask())[0].fields.map((f) => f.id)).toEqual(['fld1', 'fld2']);
    expect(listTables).toHaveBeenCalledTimes(2);
  });

  it('two concurrent reads of one base make one call', async () => {
    const { client: c, listTables } = client(() => [table([field('fld1', 'Name')])]);
    const ask = () => doorTables({ ...base(3), client: c, tableIds: new Set(['tblA']), fieldIds: new Set(['fld1']) });
    await Promise.all([ask(), ask()]);
    expect(listTables).toHaveBeenCalledTimes(1);
  });
});

describe('fieldsForRows', () => {
  it('rows holding a name that never resolves make one call across many answers', async () => {
    const { client: c, listTables } = client(() => [table([field('fld1', 'Name')])]);
    await cachedTables({ ...base(4), client: c });
    listTables.mockClear();
    for (let i = 0; i < 10; i += 1) {
      const fields = await fieldsForRows({ ...base(4), client: c, tableId: 'tblA', rows: [{ Name: 'x', Gone: 'y' }] });
      expect(fields.map((f) => f.name)).toEqual(['Name']);
      jest.setSystemTime(NOW + (i + 1) * 1000);
    }
    expect(listTables).toHaveBeenCalledTimes(1);
  });

  it('a new field the re-read resolves is filled once the window has passed', async () => {
    let schema = [table([field('fld1', 'Name')])];
    const { client: c, listTables } = client(() => schema);
    await cachedTables({ ...base(5), client: c });
    listTables.mockClear();
    schema = [table([field('fld1', 'Name'), field('fld2', 'Tags')])];
    jest.setSystemTime(NOW + 31_000);
    const fields = await fieldsForRows({ ...base(5), client: c, tableId: 'tblA', rows: [{ Name: 'x', Tags: ['a'] }] });
    expect(fields.map((f) => f.name)).toEqual(['Name', 'Tags']);
    expect(listTables).toHaveBeenCalledTimes(1);
  });

  it('concurrent answers over one base make one call', async () => {
    const { client: c, listTables } = client(() => [table([field('fld1', 'Name')])]);
    const ask = () => fieldsForRows({ ...base(6), client: c, tableId: 'tblA', rows: [{ Name: 'x' }] });
    await Promise.all([ask(), ask()]);
    expect(listTables).toHaveBeenCalledTimes(1);
  });
});
