// Until the module moves file bytes: a read of a Drive file's bytes and an
// upload of a file listen-fire holds are refused by name, and nothing is sent;
// a file at a url on a host the module reaches is fetched and uploaded; on any
// other host it is refused by name. The fetch in these tests applies the rule
// the host applies (crates/module-component), since the real host is not here.

import type { ModuleLog } from 'module-kit';
import type { WriteInput } from 'movement-engine/public/adapter';

import { refusingKv } from 'module-kit';
import { moduleFileRef } from 'module-kit/files';
import { WriteNotAppliedError } from 'module-kit/write_outcome';
import { FetchFailure } from 'module-kit/component/web';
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

  /** The rule the host applies to a request (`crates/module-component/src/lib.rs`
   *  `allow`): a declared host (`lf.reaches`) only over https on the default
   *  port; the host of a base URL by host name alone, any scheme or port. Any
   *  other host is refused before it is sent, as the module's fetch words it. */
  const hostRule = (rule: { declared: string[]; baseHost: string }, asked: string[]): typeof fetch => async (input) => {
    const url = new URL(String(input));
    const allowed = (rule.declared.includes(url.hostname) && url.protocol === 'https:' && url.port === '') || url.hostname === rule.baseHost;
    if (!allowed) throw new FetchFailure(`this module may not reach ${url.host}: the host refused the request`, 'HTTP-request-denied');
    asked.push(String(input));
    return new Response('pdf bytes');
  };
  const RULE = { declared: ['www.googleapis.com', 'sheets.googleapis.com'], baseHost: '127.0.0.1' };

  it('a file at a url on a host the module reaches is fetched and uploaded', async () => {
    const asked: string[] = [];
    const { adapter, uploads } = makeAdapter(hostRule(RULE, asked));
    await adapter.createRecord(upload({ name: 'report.pdf', contentType: 'application/pdf', url: 'https://www.googleapis.com/drive/v3/files/x?alt=media' }));
    expect(asked).toEqual(['https://www.googleapis.com/drive/v3/files/x?alt=media']);
    expect(uploads).toEqual([{ name: 'report.pdf', body: 'pdf bytes' }]);
  });

  it('a file at a url on any other host is refused by name as not applied, and nothing is sent to Drive', async () => {
    const asked: string[] = [];
    const { adapter, uploads } = makeAdapter(hostRule(RULE, asked));
    const write = adapter.createRecord(upload({ name: 'report.pdf', contentType: 'application/pdf', url: 'https://files.example/report.pdf' }));
    await expect(write).rejects.toThrow(
      "the file 'report.pdf' could not be fetched from its url: this module may not reach files.example: the host refused the request. This module asks for www.googleapis.com, sheets.googleapis.com and the host of a base URL given to it.",
    );
    await expect(write).rejects.toBeInstanceOf(WriteNotAppliedError);
    expect(asked).toEqual([]);
    expect(uploads).toEqual([]);
  });

  it.each(['http://www.googleapis.com/drive/v3/files/x', 'https://www.googleapis.com:8443/drive/v3/files/x'])('a declared host over the wrong scheme or port is refused as the host refuses it: %s', async (url) => {
    const asked: string[] = [];
    const { adapter, uploads } = makeAdapter(hostRule(RULE, asked));
    await expect(adapter.createRecord(upload({ name: 'report.pdf', contentType: 'application/pdf', url }))).rejects.toThrow(/this module may not reach www\.googleapis\.com/);
    expect(asked).toEqual([]);
    expect(uploads).toEqual([]);
  });
});
