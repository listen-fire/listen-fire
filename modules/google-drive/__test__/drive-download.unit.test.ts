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

// The host refuses a download that ends at another length than the one
// declared for it, so the module always declares one: Google's
// `Content-Length`, else the size Drive listed, else the size read from the
// file's metadata. A file with none of them is refused by name.
describe("a Drive file's length", () => {
  const bytes = new Uint8Array([1, 2, 3, 4, 5, 6, 7, 8]);
  const chunked = () => new Response(new ReadableStream({ start: (c) => (c.enqueue(bytes.subarray(0, 4)), c.close()) }));

  it('is the size Drive listed when the download states none, and nothing more is asked', async () => {
    const { adapter, asked } = adapterOver(chunked);
    const answered = await adapter.resolveFileRef({ ref: ref({ handle: 'f-1', name: 'cut.bin', contentType: 'application/x-test', size: 8 }) });
    expect(asked).toEqual(['/drive/v3/files/f-1?alt=media']);
    expect(answered.size).toBe(8);
  });

  it("is read from the file's metadata first when Drive listed none (one request more)", async () => {
    const { adapter, asked } = adapterOver((url) => (url.searchParams.get('alt') === 'media' ? chunked() : Response.json({ id: 'f-1', size: '8' })));
    const answered = await adapter.resolveFileRef({ ref: ref({ handle: 'f-1', name: 'direct.bin', contentType: 'application/x-test' }) });
    expect(asked).toEqual(['/drive/v3/files/f-1?fields=size', '/drive/v3/files/f-1?alt=media']);
    expect(answered.size).toBe(8);
  });

  it('refuses the file by name when neither its metadata nor the download states one', async () => {
    const { adapter } = adapterOver((url) => (url.searchParams.get('alt') === 'media' ? chunked() : Response.json({ id: 'f-1' })));
    await expect(adapter.resolveFileRef({ ref: ref({ handle: 'f-1', name: 'direct.bin', contentType: 'application/x-test' }) })).rejects.toThrow(
      "Google Drive cannot download 'direct.bin' (f-1): neither Drive's record of it nor the download states its length, so a download cut short could not be told from the whole file. Nothing was stored.",
    );
  });
});

it('of a shortcut are refused as a shortcut whose target is not followed, and nothing is asked of Google', async () => {
  const { adapter, asked } = adapterOver(() => new Response('never'));
  await expect(adapter.resolveFileRef({ ref: ref({ handle: 's-1', name: 'Deck link', contentType: 'application/vnd.google-apps.shortcut' }) })).rejects.toThrow(
    "Google Drive cannot download 'Deck link' (s-1): it is a shortcut, and the module does not follow a shortcut to its target. Move the target file instead.",
  );
  expect(asked).toEqual([]);
});
