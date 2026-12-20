// Until the module moves file bytes: a read of a Drive file's bytes and an
// upload of a file listen-fire holds are refused by name, and nothing is sent;
// a file at a url is fetched and uploaded.

import type { ModuleLog } from 'module-kit';
import type { WriteInput } from 'movement-engine/public/adapter';

import { refusingKv } from 'module-kit';
import { moduleFileRef } from 'module-kit/files';
import { WriteNotAppliedError } from 'module-kit/write_outcome';
import { GoogleDriveFilesAdapter } from '../drive/adapter';
import { GoogleDriveClient } from '../drive/drive_client';
import { GOOGLE_DRIVE_FILES_UNSUPPORTED, readFileAtUrl } from '../files';

const quiet: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

function makeAdapter(fetcher: typeof fetch): { adapter: GoogleDriveFilesAdapter; uploads: Array<{ name: string; body: string }> } {
  const uploads: Array<{ name: string; body: string }> = [];
  const client = {
    uploadFile: async (args: { name: string; body: Uint8Array | string }) => {
      uploads.push({ name: args.name, body: typeof args.body === 'string' ? args.body : new TextDecoder().decode(args.body) });
      return { id: 'up-1', webViewLink: 'https://drive.google.com/file/d/up-1' };
    },
    downloadFile: async () => {
      throw new Error('a read of bytes must not reach Drive');
    },
  };
  const adapter = new GoogleDriveFilesAdapter({
    client: async () => client as unknown as GoogleDriveClient,
    kv: refusingKv('no grants in these tests'),
    readFile: (ref) => readFileAtUrl(fetcher, ref),
    log: quiet,
  });
  return { adapter, uploads };
}

const upload = (file: unknown): WriteInput =>
  ({
    recordType: 'File',
    fields: { name: 'report.pdf', file },
    mutationContext: {} as never,
    parentLinks: [{ recordType: 'Folder', externalId: 'fold-1', edgeName: 'Files' }],
  }) as WriteInput;

const refusingFetch: typeof fetch = async () => {
  throw new Error('nothing is fetched');
};

describe('file bytes, until the module moves them', () => {
  it("a read of a Drive file's bytes is refused by name", async () => {
    const { adapter } = makeAdapter(refusingFetch);
    await expect(adapter.resolveFileRef({ ref: moduleFileRef({ adapterType: 'google_drive', handle: 'f-1', name: 'report.pdf' }) })).rejects.toThrow(GOOGLE_DRIVE_FILES_UNSUPPORTED);
  });

  it('an upload of a file listen-fire holds is refused by name as not applied, and nothing is sent', async () => {
    const { adapter, uploads } = makeAdapter(refusingFetch);
    const write = adapter.createRecord(upload({ name: 'report.pdf', contentType: 'application/pdf', source: { adapterType: 'gmail', handle: 'att-1' } }));
    await expect(write).rejects.toThrow(GOOGLE_DRIVE_FILES_UNSUPPORTED);
    await expect(write).rejects.toBeInstanceOf(WriteNotAppliedError);
    expect(uploads).toEqual([]);
  });

  it('a file at a url is fetched and uploaded', async () => {
    const asked: string[] = [];
    const fetcher: typeof fetch = async (input) => {
      asked.push(String(input));
      return new Response('pdf bytes');
    };
    const { adapter, uploads } = makeAdapter(fetcher);
    await adapter.createRecord(upload({ name: 'report.pdf', contentType: 'application/pdf', url: 'https://files.example/report.pdf' }));
    expect(asked).toEqual(['https://files.example/report.pdf']);
    expect(uploads).toEqual([{ name: 'report.pdf', body: 'pdf bytes' }]);
  });
});
