// The smaller faults the attack found: a Grant id refused with its whole value
// echoed, a tab named with a quote, Google's answer copied whole into an
// error, the Grants list's order, and the read paths touching what is kept.

import type { ModuleKv, ModuleLog } from 'module-kit';
import type { GetRelatedInput } from 'movement-engine/public/adapter';

import { META_RECORD_TYPE, makeStablePosition } from 'movement-engine/public/catalog';
import { GoogleDriveAdapter } from '../adapter';
import { DRIVE_FOLDER_MIME, type GoogleDriveClient } from '../drive/drive_client';
import { DRIVE_GRANT_TYPE, DRIVE_GRANTS_COLLECTION } from '../drive/schema_catalog';
import { GOOGLE_DRIVE_ADAPTER_TYPE } from '../drive/types';
import { parseA1Cell } from '../sheets/cells';
import { GoogleSheetsApiClient } from '../sheets/api_client';

const quiet: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

function adapterOver(kv: ModuleKv, client: unknown = {}): GoogleDriveAdapter {
  return new GoogleDriveAdapter({
    driveClient: async () => client as GoogleDriveClient,
    sheetsClient: async () => {
      throw new Error('no Sheets request here');
    },
    kv,
    files: { read: () => { throw new Error('nothing is read from the file store here'); } },
    readFile: async () => {
      throw new Error('no files');
    },
    log: quiet,
    tenant: 't',
  });
}

const heldKv = (entries: Record<string, unknown>): ModuleKv => ({
  get: async (key) => entries[key],
  set: async () => undefined,
  delete: async () => undefined,
  compareAndSet: async () => false,
  list: async (prefix) => Object.entries(entries).filter(([key]) => key.startsWith(prefix)).map(([key, value]) => ({ key, value })),
});

const grantOf = (id: unknown) => ({ recordType: DRIVE_GRANT_TYPE, fields: { Id: id }, mutationContext: {} as never }) as never;

describe('a Grant id that is refused', () => {
  it('a pasted Drive link is refused with the hint to take the id out of it', async () => {
    const link = 'https://drive.google.com/drive/folders/1AbCdEfGhIjKlMnOpQrStUvWxYz0123456789?usp=sharing';
    await expect(adapterOver(heldKv({})).createRecord(grantOf(link))).rejects.toThrow(
      /got "https:\/\/drive\.google\.com\/drive\/folders\/1AbCdEfGhIjKlMnOpQrSt"… \(88 characters\)\. Take the id out of a Drive link: it is the part after \/d\/ or \/folders\/\./,
    );
  });

  it('a very long value is not repeated whole', async () => {
    const message = await adapterOver(heldKv({})).createRecord(grantOf('x'.repeat(5000) + '!')).then(
      () => '',
      (error: Error) => error.message,
    );
    expect(message.length).toBeLessThan(300);
    expect(message).toContain('(5001 characters)');
  });
});

describe('a tab whose name has a quote in it', () => {
  const sent: string[] = [];
  const answer = (payload: unknown) => new Response(JSON.stringify(payload), { status: 200, headers: { 'content-type': 'application/json' } });
  const fetchStub: typeof fetch = async (input) => {
    const url = new URL(String(input));
    sent.push(decodeURIComponent(url.pathname) + url.search);
    if (url.pathname.includes('/values/')) return answer({ values: [['Name']] });
    if (url.search.includes('tables')) {
      return answer({ sheets: [{ properties: { sheetId: 7, title: "Bob's leads" }, tables: [{ tableId: 't1', name: 'Companies', range: { startRowIndex: 0, endRowIndex: 3, startColumnIndex: 0, endColumnIndex: 1 }, columnProperties: [{ columnIndex: 0, columnName: 'Name', columnType: 'TEXT' }] }] }] });
    }
    return answer({ sheets: [{ properties: { sheetId: 7, title: "Bob's leads", gridProperties: { columnCount: 2 } } }], updatedRange: 'x' });
  };
  const client = new GoogleSheetsApiClient({ accessToken: async () => 't', fetch: fetchStub, baseUrl: 'https://sheets.test' });
  beforeEach(() => void (sent.length = 0));

  it('writes the quote twice in the header read, the append and the rows read', async () => {
    await client.getSheetLayout({ spreadsheetId: 'ss', sheetId: 7 });
    await client.addRow({ spreadsheetId: 'ss', sheetId: 7, row: { Name: 'Acme' } });
    await client.getTableRows({ spreadsheetId: 'ss', tableId: 't1' });
    const ranges = sent.filter((s) => s.includes('/values/')).map((s) => s.replace(/^.*\/values\//, '').replace(/\?.*$/, ''));
    expect(ranges).toEqual(["'Bob''s leads'!1:1", "'Bob''s leads'!1:1", "'Bob''s leads':append", "'Bob''s leads'!A2:A3"]);
  });

  it('a cell reference that names such a tab reads the quote back as one', () => {
    expect(parseA1Cell("'Bob''s leads'!B2")).toEqual({ sheetTitle: "Bob's leads", rowIndex: 1, columnIndex: 1 });
  });
});

describe('what Google answered, in an error', () => {
  it('is cut at 300 characters, with how long it was', async () => {
    const long = 'x'.repeat(5000);
    const client = new GoogleSheetsApiClient({ accessToken: async () => 't', fetch: async () => new Response(long, { status: 400 }), baseUrl: 'https://sheets.test' });
    const error = await client.listTables({ spreadsheetId: 'ss' }).then(
      () => new Error('no error'),
      (e: Error) => e,
    );
    expect(error.message).toBe(`Failed to fetch spreadsheet: ${'x'.repeat(300)}… [cut: the answer was 5000 characters]`);
  });
});

describe('the Grants edge', () => {
  const root = (): GetRelatedInput['position'] => makeStablePosition({ adapterType: GOOGLE_DRIVE_ADAPTER_TYPE, recordType: META_RECORD_TYPE, recordId: 'root', data: {} });

  it('declares arrival order, as Folders and Files do', async () => {
    const edges = await adapterOver(heldKv({})).edgesFrom(root());
    expect(edges?.descriptor.references.filter((r) => r.name !== undefined && ['Folders', 'Files', DRIVE_GRANTS_COLLECTION].includes(r.name)).map((r) => [r.name, r.sequenced])).toEqual([
      ['Folders', 'arrival'],
      ['Files', 'arrival'],
      ['Grants', 'arrival'],
    ]);
  });
});

describe('the read paths, over state that refuses every write', () => {
  const refusing: ModuleKv = {
    ...heldKv({
      'granted/fold-a': { mimeType: DRIVE_FOLDER_MIME, name: 'A' },
      'granted/sheet-1': { mimeType: 'application/vnd.google-apps.spreadsheet', name: 'Pipeline' },
    }),
    set: async () => {
      throw new Error('a read wrote state');
    },
    delete: async () => {
      throw new Error('a read deleted state');
    },
    compareAndSet: async () => {
      throw new Error('a read swapped state');
    },
  };

  it('the entry points, the root, its edges and every grant collection read without writing', async () => {
    const adapter = adapterOver(refusing, { getFile: async () => ({ id: 'fold-a', name: 'A', mimeType: DRIVE_FOLDER_MIME, webViewLink: null, size: null }), listChildren: async () => [] });
    await adapter.listEntryPoints();
    await adapter.edgesFrom(root());
    await adapter.describe(DRIVE_GRANT_TYPE);
    for (const fieldId of ['Folders', 'Files', 'Grants', 'Spreadsheet']) {
      await adapter.getRelated({ direction: 'outgoing', position: root(), fieldId });
    }
  });

  function root(): GetRelatedInput['position'] {
    return makeStablePosition({ adapterType: GOOGLE_DRIVE_ADAPTER_TYPE, recordType: META_RECORD_TYPE, recordId: 'root', data: {} });
  }
});
