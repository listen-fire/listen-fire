// One adapter, two halves: each call reaches the half whose record type it
// names, over the one grants store.

import type { ModuleKv } from 'module-kit';
import type { WriteInput } from 'movement-engine/public/adapter';

import { makeMetaPosition, makeStablePosition } from 'movement-engine/public/catalog';
import { GoogleDriveAdapter } from '../adapter';

const FOLDER_MIME = 'application/vnd.google-apps.folder';
const SPREADSHEET_MIME = 'application/vnd.google-apps.spreadsheet';
const quiet = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

function adapter(options?: { spreadsheet?: string }) {
  const kept = new Map<string, unknown>([
    ['granted/fold-1', { mimeType: FOLDER_MIME, name: 'Briefs' }],
    ['granted/ss-1', { mimeType: SPREADSHEET_MIME, name: 'Pipeline Sheet' }],
  ]);
  const kv: ModuleKv = {
    get: async (key) => kept.get(key),
    set: async (key, value) => void kept.set(key, value),
    delete: async (key) => void kept.delete(key),
    compareAndSet: async () => false,
    list: async (prefix) => [...kept].filter(([key]) => key.startsWith(prefix)).map(([key, value]) => ({ key, value })),
  };
  const calls: string[] = [];
  const driveClient = {
    findFolder: async () => (calls.push('drive.findFolder'), null),
    createFolder: async () => (calls.push('drive.createFolder'), { id: 'fold-new', webViewLink: '' }),
  };
  const sheetsClient = {
    createSpreadsheet: async () => (calls.push('sheets.createSpreadsheet'), { spreadsheetId: 'ss-new' }),
    listTables: async () => (calls.push('sheets.listTables'), []),
  };
  return {
    kept,
    calls,
    adapter: new GoogleDriveAdapter({
      driveClient: async () => driveClient as never,
      sheetsClient: async () => sheetsClient as never,
      kv,
      files: { read: () => { throw new Error('nothing is read from the file store here'); } },
      readFile: async () => new Uint8Array(),
      log: quiet,
      tenant: 't',
      ...options,
    }),
  };
}

const write = (input: Partial<WriteInput>): WriteInput =>
  ({ fields: {}, mutationContext: { source: { type: 'api' }, occurredAt: '2026-12-13T00:00:00.000Z' }, ...input }) as WriteInput;

describe('GoogleDriveAdapter routes by record type', () => {
  it('reads each root collection from its own half of the one grants store', async () => {
    const { adapter: a } = adapter();
    const root = makeMetaPosition('google_drive');
    const folders = await a.getRelated({ position: root, fieldId: 'Folders', direction: 'outgoing' });
    const spreadsheets = await a.getRelated({ position: root, fieldId: 'Spreadsheet', direction: 'outgoing' });
    expect(folders.map((r) => [r.position.adapterType, r.position.recordType])).toEqual([['google_drive', 'Folder']]);
    expect(spreadsheets.map((r) => [r.position.adapterType, r.position.recordType])).toEqual([['google_drive', 'Spreadsheet']]);
  });

  it('positioned at a spreadsheet, offers no Drive collection', async () => {
    const { adapter: a, calls } = adapter({ spreadsheet: 'Pipeline Sheet' });
    expect(await a.getRelated({ position: makeMetaPosition('google_drive'), fieldId: 'Folders', direction: 'outgoing' })).toEqual([]);
    expect(calls).toEqual(['sheets.listTables']);
  });

  it('writes a folder through Drive and a spreadsheet through Sheets, which grants it', async () => {
    const { adapter: a, calls, kept } = adapter();
    const folder = await a.createRecord(write({ recordType: 'Folder', fields: { Name: 'Clients' }, parentLinks: [{ recordType: 'Folder', externalId: 'fold-1', edgeName: 'Folders' }] }));
    const sheet = await a.createRecord(write({ recordType: 'Spreadsheet', fields: { Title: 'Report' } }));
    expect(calls).toEqual(['drive.findFolder', 'drive.createFolder', 'sheets.createSpreadsheet']);
    expect([folder.adapterType, folder.externalId, sheet.adapterType, sheet.externalId]).toEqual(['google_drive', 'fold-new', 'google_drive', 'ss-new']);
    expect(kept.get('granted/ss-new')).toEqual({ mimeType: SPREADSHEET_MIME, name: 'Report' });
  });

  it('refuses to update a Drive folder, as Drive always has', async () => {
    const { adapter: a } = adapter();
    await expect(a.updateRecord({ recordType: 'Folder', externalId: 'fold-1', fields: {}, mutationContext: {} as never })).rejects.toThrow(/create-only/);
    expect(await a.readRecord({ recordType: 'File', externalId: 'f-1' })).toBeNull();
  });

  it('reads a field of a Drive file and of a spreadsheet', async () => {
    const { adapter: a } = adapter();
    const file = makeStablePosition({ adapterType: 'google_drive', recordType: 'File', recordId: 'f-1', data: { id: 'f-1', name: 'Notes', mimeType: 'text/plain', webViewLink: null, size: 3 } });
    const sheet = makeStablePosition({ adapterType: 'google_drive', recordType: 'Spreadsheet', recordId: 'ss-1', data: { Title: 'Pipeline Sheet' } });
    expect(await a.getFieldValue({ position: file, fieldId: 'Name' })).toBe('Notes');
    expect(await a.getFieldValue({ position: sheet, fieldId: 'Title' })).toBe('Pipeline Sheet');
  });
});
