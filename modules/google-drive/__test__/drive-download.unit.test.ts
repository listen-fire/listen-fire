// A Drive file's bytes are read out through `resolveFileRef`: the module
// answers the download's body for the kit to store, and holds none of it.
// A Google native file (a Doc, a Sheet, a Slides presentation) has no bytes,
// so it is refused by its kind before anything is asked of Google; a file
// Google will not let this connection download fails with Google's reason.

import type { ModuleLog } from 'module-kit';

import { refusingKv } from 'module-kit';
import { moduleFileRef } from 'module-kit/files';
import { GoogleDriveFilesAdapter } from '../drive/adapter';
import { GoogleDriveClient } from '../drive/drive_client';

const quiet: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

function adapterOver(answer: (url: URL) => Response): { adapter: GoogleDriveFilesAdapter; asked: string[] } {
  const asked: string[] = [];
  const fetcher: typeof fetch = async (input) => {
    const url = new URL(String(input));
    asked.push(`${url.pathname}${url.search}`);
    return answer(url);
  };
  const client = new GoogleDriveClient({ accessToken: async () => 'tok', fetch: fetcher, baseUrl: 'https://drive.test', retry: { attempts: 1 } });
  const adapter = new GoogleDriveFilesAdapter({
    client: async () => client,
    kv: refusingKv('no grants in these tests'),
    files: { read: () => { throw new Error('nothing is read from the file store here'); } },
    readFile: async () => { throw new Error('nothing is fetched at a url'); },
    log: quiet,
  });
  return { adapter, asked };
}

const ref = (input: { handle: string; name: string; contentType?: string; size?: number }) =>
  moduleFileRef({ adapterType: 'google_drive', ...input });

async function bytesOf(source: unknown): Promise<Uint8Array> {
  return new Uint8Array(await new Response(source as BodyInit).arrayBuffer());
}

describe("a Drive file's bytes", () => {
  it('are answered as the download body, with the length Google states and the type', async () => {
    const bytes = new Uint8Array([0x25, 0x50, 0x44, 0x46, 0x00, 0xff, 0x0d, 0x0a]);
    const { adapter, asked } = adapterOver(() => new Response(bytes, { headers: { 'content-type': 'application/pdf', 'content-length': String(bytes.length) } }));
    const answered = await adapter.resolveFileRef({ ref: ref({ handle: 'f-1', name: 'report.pdf', contentType: 'application/pdf', size: 8 }) });
    expect(asked).toEqual(['/drive/v3/files/f-1?alt=media']);
    expect(answered.size).toBe(8);
    expect(answered.contentType).toBe('application/pdf');
    expect(answered.source).not.toBeInstanceOf(Uint8Array);
    expect(await bytesOf(answered.source)).toEqual(bytes);
  });

  it.each([
    ['application/vnd.google-apps.document', 'a Google Doc'],
    ['application/vnd.google-apps.spreadsheet', 'a Google Sheet'],
    ['application/vnd.google-apps.presentation', 'a Google Slides presentation'],
    ['application/vnd.google-apps.form', 'a Google Workspace file of type application/vnd.google-apps.form'],
  ])('of a native file (%s) are refused by its kind, and nothing is asked of Google', async (contentType, kind) => {
    const { adapter, asked } = adapterOver(() => new Response('never'));
    await expect(adapter.resolveFileRef({ ref: ref({ handle: 'd-1', name: 'Brief', contentType }) })).rejects.toThrow(
      `Google Drive cannot download 'Brief' (d-1): it is ${kind}, which has no bytes to download, and exporting it to another format is not supported yet.`,
    );
    expect(asked).toEqual([]);
  });

  it("fail with Google's reason when Google will not let the connection download the file", async () => {
    const { adapter } = adapterOver(() =>
      Response.json(
        { error: { code: 403, message: 'This file has been identified as malware or spam and cannot be downloaded.', errors: [{ reason: 'cannotDownloadAbusiveFile' }] } },
        { status: 403 },
      ),
    );
    await expect(adapter.resolveFileRef({ ref: ref({ handle: 'f-2', name: 'setup.exe', contentType: 'application/octet-stream' }) })).rejects.toThrow(
      "Google Drive cannot download 'setup.exe' (f-2): Google answered HTTP 403, cannotDownloadAbusiveFile: This file has been identified as malware or spam and cannot be downloaded.",
    );
  });

  it('fail by name for a file value that names no Drive file', async () => {
    const { adapter, asked } = adapterOver(() => new Response('never'));
    await expect(adapter.resolveFileRef({ ref: { __brand: 'FileRef', name: 'loose.pdf' } })).rejects.toThrow(
      "Google Drive cannot download 'loose.pdf': the file value names no Drive file.",
    );
    expect(asked).toEqual([]);
  });
});
