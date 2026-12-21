// The grant as an ordinary write: `write drive-[:Grants]-> { Id: "…" }` asks
// Drive for the file with the connection's token, and keeps `{ mimeType, name }`
// under `granted/<id>` only if Drive answers. The root's `Grants` collection
// reads the same store. The Drive client is a fake; the kv is a map.

import type { ModuleKv, ModuleLog } from 'module-kit';
import type { GetRelatedInput, WriteInput } from 'movement-engine/public/adapter';

import { META_RECORD_TYPE, makeStablePosition } from 'movement-engine/public/catalog';
import { GoogleDriveAdapter } from '../adapter';
import { DRIVE_FOLDER_MIME, type DriveItem, type GoogleDriveClient } from '../drive/drive_client';
import { DRIVE_GRANTS_COLLECTION, DRIVE_GRANT_TYPE } from '../drive/schema_catalog';
import { GOOGLE_DRIVE_ADAPTER_TYPE } from '../drive/types';

const quiet: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

function mapKv(): { kv: ModuleKv; held: Map<string, unknown> } {
  const held = new Map<string, unknown>();
  const kv: ModuleKv = {
    get: async (key) => held.get(key),
    set: async (key, value) => void held.set(key, value),
    delete: async (key) => void held.delete(key),
    compareAndSet: async () => false,
    list: async (prefix) => [...held.entries()].filter(([key]) => key.startsWith(prefix)).map(([key, value]) => ({ key, value })),
  };
  return { kv, held };
}

const DRIVE: Record<string, DriveItem> = {
  'fold-briefs': { id: 'fold-briefs', name: 'Briefs', mimeType: DRIVE_FOLDER_MIME, webViewLink: null, size: null },
  'doc_Template-1': { id: 'doc_Template-1', name: 'Brief template', mimeType: 'application/vnd.google-apps.document', webViewLink: null, size: null },
};

function makeAdapter(spreadsheet?: string): { adapter: GoogleDriveAdapter; held: Map<string, unknown>; asked: string[] } {
  const { kv, held } = mapKv();
  const asked: string[] = [];
  const client = {
    getFile: async ({ fileId }: { fileId: string }) => {
      asked.push(fileId);
      return DRIVE[fileId] ?? null;
    },
  };
  const adapter = new GoogleDriveAdapter({
    driveClient: async () => client as unknown as GoogleDriveClient,
    sheetsClient: async () => {
      throw new Error('no spreadsheet in these tests');
    },
    kv,
    files: { read: () => { throw new Error('nothing is read from the file store here'); } },
    readFile: async () => {
      throw new Error('no files in these tests');
    },
    log: quiet,
    tenant: 't',
    ...(spreadsheet !== undefined ? { spreadsheet } : {}),
  });
  return { adapter, held, asked };
}

function grantWrite(id: unknown): WriteInput {
  return { recordType: DRIVE_GRANT_TYPE, fields: { Id: id }, mutationContext: {} as never } as WriteInput;
}

const root = (): GetRelatedInput['position'] =>
  makeStablePosition({ adapterType: GOOGLE_DRIVE_ADAPTER_TYPE, recordType: META_RECORD_TYPE, recordId: 'root', data: {} });

describe('the grant write', () => {
  it('the root offers Grants, readable and writable, and Grant is described with a writable Id', async () => {
    const { adapter } = makeAdapter();
    const entry = (await adapter.listEntryPoints()).find((e) => e.typeId === DRIVE_GRANT_TYPE);
    expect(entry).toMatchObject({ collectionName: DRIVE_GRANTS_COLLECTION, readable: true, writable: true });
    const edges = await adapter.edgesFrom(root());
    expect(edges?.descriptor.references.find((r) => r.name === DRIVE_GRANTS_COLLECTION)).toMatchObject({ targetTypeId: DRIVE_GRANT_TYPE, writable: true });
    const described = await adapter.describe(DRIVE_GRANT_TYPE);
    expect(described?.fields.map((f) => [f.displayName, f.writable, f.required])).toEqual([
      ['Id', true, true],
      ['Name', false, false],
      ['Mime Type', false, false],
    ]);
  });

  it('keeps what Drive answers for the id, and the folder then reads at the root', async () => {
    const { adapter, held, asked } = makeAdapter();
    const result = await adapter.createRecord(grantWrite('fold-briefs'));
    expect(asked).toEqual(['fold-briefs']);
    expect(held.get('granted/fold-briefs')).toEqual({ mimeType: DRIVE_FOLDER_MIME, name: 'Briefs' });
    expect(result).toMatchObject({ externalId: 'fold-briefs', data: { Id: 'fold-briefs', Name: 'Briefs', 'Mime Type': DRIVE_FOLDER_MIME } });

    const folders = await adapter.getRelated({ direction: 'outgoing', position: root(), fieldId: 'Folders' });
    expect(folders.map((f) => f.position.identity.kind === 'stable' && f.position.identity.recordId)).toEqual(['fold-briefs']);
  });

  it('a grant Drive does not answer for keeps nothing and says so', async () => {
    const { adapter, held } = makeAdapter();
    await expect(adapter.createRecord(grantWrite('not-there'))).rejects.toThrow(
      'Google Drive cannot grant not-there: '+
        'Drive does not show this connection that file or folder, or it is on a shared drive (shared drives are not read in this release). Nothing was granted. ' +
        "A run can grant only an item this app created or one a person picked with Google's picker: create it in a run, or pick it where your host offers the picker.",
    );
    expect([...held.keys()]).toEqual([]);
  });

  it.each([[''], ['a/b'], ["x' or name != '"], ['../files'], [42], [null]])('an id that is not letters, digits, - and _ (%p) is refused before Drive is asked', async (id) => {
    const { adapter, held, asked } = makeAdapter();
    await expect(adapter.createRecord(grantWrite(id))).rejects.toThrow(/^Google Drive: a Grant's Id is a Drive file or folder id: letters, digits, - and _ only; got /);
    expect(asked).toEqual([]);
    expect([...held.keys()]).toEqual([]);
  });

  it('Grants reads every grant, each with its Id, Name and Mime Type', async () => {
    const { adapter } = makeAdapter();
    await adapter.createRecord(grantWrite('fold-briefs'));
    await adapter.createRecord(grantWrite('doc_Template-1'));
    const grants = await adapter.getRelated({ direction: 'outgoing', position: root(), fieldId: DRIVE_GRANTS_COLLECTION });
    const read = await Promise.all(
      grants.map(async (g) => {
        expect(g.position.recordType).toBe(DRIVE_GRANT_TYPE);
        const value = (fieldId: string) => adapter.getFieldValue({ position: g.position, fieldId });
        return [await value('Id'), await value('Name'), await value('Mime Type')];
      }),
    );
    expect(read).toEqual([
      ['fold-briefs', 'Briefs', DRIVE_FOLDER_MIME],
      ['doc_Template-1', 'Brief template', 'application/vnd.google-apps.document'],
    ]);
  });
});
