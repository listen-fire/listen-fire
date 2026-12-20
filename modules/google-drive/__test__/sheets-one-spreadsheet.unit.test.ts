// A connection positioned at a spreadsheet writes to that one only. When the
// stored name stops matching (a rename and a new grant), the write fails by
// name; it never lands in another granted spreadsheet that has a table of the
// same name.

import type { ModuleKv } from 'module-kit';
import type { ResolveEntityInput, WriteInput } from 'movement-engine/public/adapter';

import { CredentialRefusedError } from 'module-kit/adapter_protocol';

import { GoogleSheetsAdapter } from '../sheets/adapter';
import { SPREADSHEET_META_TYPE } from '../sheets/schema_catalog';

const SPREADSHEET_MIME = 'application/vnd.google-apps.spreadsheet';
const TABLE_TYPE = 'Companies (table)';
const quiet = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

interface Calls {
  /** Every Sheets request the fake saw, as `<method> <spreadsheet id>`. */
  requests: string[];
  addTableRow: { spreadsheetId: string; tableId: string }[];
  updateTableRow: { spreadsheetId: string; tableId: string; rowNumber: number }[];
}

/** Spreadsheets `A` and `B` each hold a table called Companies; `granted` is
 *  the state the host lends: id → the name stored when it was granted. */
function build(input: {
  granted: Record<string, string>;
  spreadsheet?: string;
  tablesIn?: string[];
  /** Spreadsheets whose table list the fake fails (a 5xx, a revoked share). */
  unreadable?: string[];
}) {
  const kv: ModuleKv = {
    get: async () => undefined,
    set: async () => undefined,
    delete: async () => undefined,
    compareAndSet: async () => false,
    list: async (prefix) =>
      Object.entries(input.granted)
        .map(([id, name]) => ({ key: `granted/${id}`, value: { mimeType: SPREADSHEET_MIME, name } }))
        .filter((entry) => entry.key.startsWith(prefix)),
  };
  const adapter = new GoogleSheetsAdapter({
    client: async () => {
      throw new Error('no client: the test swaps getApiClient');
    },
    kv,
    log: quiet,
    tenant: 'team',
    ...(input.spreadsheet !== undefined ? { spreadsheet: input.spreadsheet } : {}),
  });
  const calls: Calls = { requests: [], addTableRow: [], updateTableRow: [] };
  const tablesIn = input.tablesIn ?? Object.keys(input.granted);
  const columns = [{ columnIndex: 0, columnName: 'Name', columnType: 'TEXT' }];
  const client = {
    listTables: async ({ spreadsheetId }: { spreadsheetId: string }) => {
      calls.requests.push(`listTables ${spreadsheetId}`);
      if (input.unreadable?.includes(spreadsheetId)) throw new Error('Google answered HTTP 503');
      return tablesIn.includes(spreadsheetId)
        ? [{ tableId: `tbl-${spreadsheetId}`, name: 'Companies', sheetId: 1, sheetName: 'Leads', range: {}, columns }]
        : [];
    },
    listSheets: async ({ spreadsheetId }: { spreadsheetId: string }) => {
      calls.requests.push(`listSheets ${spreadsheetId}`);
      return [{ sheetId: 1, title: 'Leads' }];
    },
    listNamedRanges: async ({ spreadsheetId }: { spreadsheetId: string }) => {
      calls.requests.push(`listNamedRanges ${spreadsheetId}`);
      return [];
    },
    getTableColumns: async () => {
      calls.requests.push('getTableColumns');
      return columns;
    },
    getTableRows: async ({ spreadsheetId }: { spreadsheetId: string }) => {
      calls.requests.push(`getTableRows ${spreadsheetId}`);
      return [{ rowNumber: 2, values: ['Acme'] }];
    },
    addTableRow: async (args: { spreadsheetId: string; tableId: string }) => {
      calls.requests.push(`addTableRow ${args.spreadsheetId}`);
      calls.addTableRow.push(args);
    },
    updateTableRow: async (args: { spreadsheetId: string; tableId: string; rowNumber: number }) => {
      calls.requests.push(`updateTableRow ${args.spreadsheetId}`);
      calls.updateTableRow.push(args);
    },
  };
  (adapter as unknown as { getApiClient: () => Promise<typeof client> }).getApiClient = async () => client;
  return { adapter, calls };
}

const write = (parent?: string): WriteInput =>
  ({
    recordType: TABLE_TYPE,
    fields: { Name: 'Acme' },
    parentLinks: parent ? [{ recordType: SPREADSHEET_META_TYPE, externalId: parent, edgeName: TABLE_TYPE }] : [],
  }) as unknown as WriteInput;

const uniqueByName = (): ResolveEntityInput =>
  ({
    recordType: TABLE_TYPE,
    record: { Name: 'Acme' },
    candidates: [],
    constraints: { any: [{ all: [{ field: 'Name' }] }] },
  }) as unknown as ResolveEntityInput;

describe('a connection positioned at a spreadsheet', () => {
  it('after a rename and a new grant, a table write fails by name and lands nowhere', async () => {
    // A is "Pipeline 2025", B was "Pipeline 2026" and was renamed in Drive,
    // then granted again: the stored name is now "Pipeline 2026 (final)".
    const { adapter, calls } = build({
      granted: { A: 'Pipeline 2025', B: 'Pipeline 2026 (final)' },
      spreadsheet: 'Pipeline 2026',
    });
    await expect(adapter.createRecord(write())).rejects.toThrow(
      /"Pipeline 2026".*no granted spreadsheet has that name.*Pipeline 2025.*Pipeline 2026 \(final\)/s,
    );
    expect(calls.addTableRow).toEqual([]);
    expect(calls.updateTableRow).toEqual([]);
  });

  it('a unique by write fails by name too: it never reads or overwrites a row of the other spreadsheet', async () => {
    const { adapter, calls } = build({
      granted: { A: 'Pipeline 2025', B: 'Pipeline 2026 (final)' },
      spreadsheet: 'Pipeline 2026',
    });
    await expect(adapter.resolveEntity(uniqueByName())).rejects.toThrow(/no granted spreadsheet has that name/);
    expect(calls.requests.filter((r) => r.startsWith('getTableRows'))).toEqual([]);
  });

  it('two granted spreadsheets with the name asked for: the write fails by name', async () => {
    const { adapter, calls } = build({
      granted: { A: 'Pipeline', B: 'Pipeline' },
      spreadsheet: 'Pipeline',
    });
    await expect(adapter.createRecord(write())).rejects.toThrow(/2 granted spreadsheets are named "Pipeline"/);
    expect(calls.addTableRow).toEqual([]);
  });

  it('the name is compared exactly: a different case is a different name', async () => {
    const { adapter, calls } = build({ granted: { A: 'Pipeline' }, spreadsheet: 'pipeline' });
    await expect(adapter.createRecord(write())).rejects.toThrow(/no granted spreadsheet has that name/);
    expect(calls.addTableRow).toEqual([]);
  });

  it('a read of the connection fails by name as well', async () => {
    const { adapter } = build({ granted: { A: 'Pipeline 2025' }, spreadsheet: 'Gone' });
    await expect(adapter.listEntryPoints()).rejects.toThrow(/"Gone".*no granted spreadsheet has that name/s);
  });

  it('with exactly one match it writes there, even when another spreadsheet has the same table', async () => {
    const { adapter, calls } = build({ granted: { A: 'Pipeline 2025', B: 'Pipeline 2026' }, spreadsheet: 'Pipeline 2026' });
    await adapter.createRecord(write());
    expect(calls.addTableRow.map((c) => c.spreadsheetId)).toEqual(['B']);
  });

  it('a write with a parent link goes to that spreadsheet only, and reads only that one first (one append: 3 reads + the append)', async () => {
    const { adapter, calls } = build({ granted: { A: 'One', B: 'Two', C: 'Three' } });
    await adapter.createRecord(write('B'));
    expect(calls.addTableRow.map((c) => c.spreadsheetId)).toEqual(['B']);
    expect(calls.requests.filter((r) => r.endsWith(' A') || r.endsWith(' C'))).toEqual([]);
  });

  it('a parent link to a spreadsheet that is not granted fails by name before any request', async () => {
    const { adapter, calls } = build({ granted: { A: 'One' } });
    await expect(adapter.createRecord(write('Z'))).rejects.toThrow(/"Z" is not granted/);
    expect(calls.requests).toEqual([]);
  });

  it('with no spreadsheet named and the table in two granted spreadsheets, the write fails by name', async () => {
    const { adapter, calls } = build({ granted: { A: 'One', B: 'Two' } });
    await expect(adapter.createRecord(write())).rejects.toThrow(/"Companies \(table\)" is in 2 granted spreadsheets/);
    expect(calls.addTableRow).toEqual([]);
    await expect(adapter.resolveEntity(uniqueByName())).rejects.toThrow(/is in 2 granted spreadsheets/);
  });

  it('with no spreadsheet named, a granted spreadsheet that cannot be read fails the write by name: nothing lands in the other one', async () => {
    const { adapter, calls } = build({ granted: { A: 'One', B: 'Two' }, unreadable: ['A'] });
    await expect(adapter.createRecord(write())).rejects.toThrow(/spreadsheet A is granted here, but could not be read.*503/s);
    expect(calls.addTableRow).toEqual([]);
    await expect(adapter.resolveEntity(uniqueByName())).rejects.toThrow(/spreadsheet A is granted here, but could not be read/);
    expect(calls.requests.filter((r) => r.startsWith('getTableRows') || r.startsWith('updateTableRow'))).toEqual([]);
  });

  it('with no spreadsheet named and the table in one granted spreadsheet only, the write goes there', async () => {
    const { adapter, calls } = build({ granted: { A: 'One', B: 'Two' }, tablesIn: ['B'] });
    await adapter.createRecord(write());
    expect(calls.addTableRow.map((c) => c.spreadsheetId)).toEqual(['B']);
  });
});

describe('a token Google refuses (401) while the Sheets write looks up its table', () => {
  const refused = () => new CredentialRefusedError('Google refused the access token (HTTP 401): sign in to the @lf/google-drive credential again. Signing in again forgets every grant kept for it, so grant each item again in a run (write drive-[:Grants]-> { Id: "…" }).');

  it.each([
    ['with a parent link', write('A'), {}],
    ['with no spreadsheet named', write(), {}],
    ['on a connection set to a spreadsheet', write(), { spreadsheet: 'One' }],
  ])('reaches the host as the credential refused, %s', async (_case, input, options) => {
    const { adapter } = build({ granted: { A: 'One', B: 'Two' }, ...options });
    (adapter as unknown as { getApiClient: () => Promise<unknown> }).getApiClient = async () => ({
      listTables: async () => {
        throw refused();
      },
    });
    await expect(adapter.createRecord(input)).rejects.toBeInstanceOf(CredentialRefusedError);
  });
});
