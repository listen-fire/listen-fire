// A grant can be removed by deleting it, and a grant Google no longer shows
// the connection fails a read of it by name. The Drive client is a fake; the
// kv is a map.

import type { ModuleKv, ModuleLog } from 'module-kit';
import type { GetRelatedInput } from 'movement-engine/public/adapter';

import { META_RECORD_TYPE, makeStablePosition } from 'movement-engine/public/catalog';
import { GoogleDriveAdapter } from '../adapter';
import { DRIVE_FOLDER_MIME, type DriveItem, type GoogleDriveClient } from '../drive/drive_client';
import { DRIVE_GRANT_TYPE, DRIVE_FOLDER_TYPE } from '../drive/schema_catalog';
import { GOOGLE_DRIVE_ADAPTER_TYPE } from '../drive/types';
import { SPREADSHEET_META_TYPE } from '../sheets/schema_catalog';

const quiet: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const SHEET_MIME = 'application/vnd.google-apps.spreadsheet';

const item = (id: string, name: string, mimeType: string, trashed = false): DriveItem => ({ id, name, mimeType, webViewLink: null, size: null, trashed });

function build(shown: Record<string, DriveItem>) {
  const held = new Map<string, unknown>([
    ['granted/fold-a', { mimeType: DRIVE_FOLDER_MIME, name: 'A' }],
    ['granted/fold-b', { mimeType: DRIVE_FOLDER_MIME, name: 'B' }],
    ['granted/sheet-1', { mimeType: SHEET_MIME, name: 'Pipeline' }],
  ]);
  const kv: ModuleKv = {
    get: async (key) => held.get(key),
    set: async (key, value) => void held.set(key, value),
    delete: async (key) => void held.delete(key),
    compareAndSet: async () => false,
    list: async (prefix) => [...held.entries()].filter(([key]) => key.startsWith(prefix)).map(([key, value]) => ({ key, value })),
  };
  const asked: string[] = [];
  const listed: string[] = [];
  const client = {
    getFile: async ({ fileId }: { fileId: string }) => {
      asked.push(fileId);
      return shown[fileId] ?? null;
    },
    listChildren: async ({ parentId }: { parentId: string }) => {
      listed.push(parentId);
      return [item('child-1', 'Sub', DRIVE_FOLDER_MIME)];
    },
  };
  const adapter = new GoogleDriveAdapter({
    driveClient: async () => client as unknown as GoogleDriveClient,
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
  return { adapter, held, asked, listed };
}

const root = (): GetRelatedInput['position'] =>
  makeStablePosition({ adapterType: GOOGLE_DRIVE_ADAPTER_TYPE, recordType: META_RECORD_TYPE, recordId: 'root', data: {} });
const folderAt = (id: string) =>
  makeStablePosition({ adapterType: GOOGLE_DRIVE_ADAPTER_TYPE, recordType: DRIVE_FOLDER_TYPE, recordId: id, data: item(id, id, DRIVE_FOLDER_MIME) });
const del = (recordType: string, externalId: string) => ({ recordType, externalId, mutationContext: {} as never });

describe('deleting a grant', () => {
  it('is declared by the Grant type', async () => {
    const { adapter } = build({});
    expect((await adapter.describe(DRIVE_GRANT_TYPE))?.deletable).toBe(true);
    expect((await adapter.describe(DRIVE_FOLDER_TYPE))?.deletable).toBeUndefined();
  });

  it('removes that id from what is kept, and no other', async () => {
    const { adapter, held } = build({});
    await adapter.deleteRecord(del(DRIVE_GRANT_TYPE, 'fold-a'));
    expect([...held.keys()].sort()).toEqual(['granted/fold-b', 'granted/sheet-1']);
    const folders = await adapter.getRelated({ direction: 'outgoing', position: root(), fieldId: 'Folders' });
    expect(folders.map((f) => f.position.identity.kind === 'stable' && f.position.identity.recordId)).toEqual(['fold-b']);
  });

  it('deleting it again is not an error', async () => {
    const { adapter, held } = build({});
    await adapter.deleteRecord(del(DRIVE_GRANT_TYPE, 'fold-a'));
    await adapter.deleteRecord(del(DRIVE_GRANT_TYPE, 'fold-a'));
    expect(held.has('granted/fold-a')).toBe(false);
  });

  it('refuses an id that is not a Drive id before touching what is kept', async () => {
    const { adapter, held } = build({});
    await expect(adapter.deleteRecord(del(DRIVE_GRANT_TYPE, '../x'))).rejects.toThrow(/a Grant's Id is a Drive file or folder id/);
    expect(held.size).toBe(3);
  });

  it('a read of a spreadsheet that was granted and is not any more fails by name', async () => {
    const { adapter } = build({});
    await adapter.deleteRecord(del(DRIVE_GRANT_TYPE, 'sheet-1'));
    const position = makeStablePosition({ adapterType: GOOGLE_DRIVE_ADAPTER_TYPE, recordType: SPREADSHEET_META_TYPE, recordId: 'sheet-1', data: { Title: 'Pipeline' } });
    await expect(adapter.getRelated({ direction: 'outgoing', position, fieldId: 'Companies (table)' })).rejects.toThrow(
      /Google Sheets: the spreadsheet "sheet-1" is not granted here/,
    );
  });

  it('a folder or a file still cannot be deleted, and the text says what can be', async () => {
    const { adapter } = build({});
    await expect(adapter.deleteRecord(del(DRIVE_FOLDER_TYPE, 'fold-a'))).rejects.toThrow(
      /Google Drive does not delete folders or files.*delete its Grant/s,
    );
  });
});

describe('a granted item Google no longer shows the connection', () => {
  const GONE = /Google Drive: fold-a is granted here, but Google no longer shows it to this connection \(deleted, trashed, or access revoked\)\. Nothing was read\./;

  it('a granted folder Google answers nothing for fails its read by name, without listing', async () => {
    const { adapter, listed } = build({});
    await expect(adapter.getRelated({ direction: 'outgoing', position: folderAt('fold-a'), fieldId: 'Files' })).rejects.toThrow(GONE);
    expect(listed).toEqual([]);
  });

  it('a granted folder in Google\'s trash fails its read by name', async () => {
    const { adapter, listed } = build({ 'fold-a': item('fold-a', 'A', DRIVE_FOLDER_MIME, true) });
    await expect(adapter.getRelated({ direction: 'outgoing', position: folderAt('fold-a'), fieldId: 'Folders' })).rejects.toThrow(GONE);
    expect(listed).toEqual([]);
  });

  it('a granted folder Google still shows lists its children, after one check of the folder', async () => {
    const { adapter, asked, listed } = build({ 'fold-a': item('fold-a', 'A', DRIVE_FOLDER_MIME) });
    const children = await adapter.getRelated({ direction: 'outgoing', position: folderAt('fold-a'), fieldId: 'Folders' });
    expect(children).toHaveLength(1);
    expect(asked).toEqual(['fold-a']);
    expect(listed).toEqual(['fold-a']);
  });

  it('a child folder, which is not a grant, is not checked', async () => {
    const { adapter, asked, listed } = build({});
    await adapter.getRelated({ direction: 'outgoing', position: folderAt('child-1'), fieldId: 'Files' });
    expect(asked).toEqual([]);
    expect(listed).toEqual(['child-1']);
  });

  it('a trashed item cannot be granted', async () => {
    const { adapter, held } = build({ 'old-doc': item('old-doc', 'Old', 'text/plain', true) });
    await expect(adapter.createRecord({ recordType: DRIVE_GRANT_TYPE, fields: { Id: 'old-doc' }, mutationContext: {} as never } as never)).rejects.toThrow(
      /Google Drive cannot grant old-doc: it is in Google's trash\. Nothing was granted\./,
    );
    expect(held.has('granted/old-doc')).toBe(false);
  });
});
