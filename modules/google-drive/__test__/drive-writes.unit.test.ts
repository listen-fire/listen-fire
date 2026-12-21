// What a folder, a Google Doc or a copy that fails is reported as, through the
// adapter and the real client over a scripted Google. Each is one request: a
// 2xx is Google saying it made the item, even when its answer cannot be read.

import type { ModuleLog } from 'module-kit';
import type { WriteInput } from 'movement-engine/public/adapter';

import { refusingKv } from 'module-kit';
import { CredentialRefusedError } from 'module-kit/adapter_protocol';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';
import { GoogleDriveFilesAdapter } from '../drive/adapter';
import { GoogleDriveClient } from '../drive/drive_client';

const quiet: ModuleLog = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

interface Sent {
  method: string;
  url: string;
}

function harness(answers: Array<() => Response>) {
  const sent: Sent[] = [];
  const left = [...answers];
  const fetcher: typeof fetch = async (url, init) => {
    sent.push({ method: init?.method ?? 'GET', url: String(url) });
    const answer = left.shift();
    if (answer === undefined) throw new Error(`no answer scripted for ${init?.method ?? 'GET'} ${String(url)}`);
    return answer();
  };
  const client = new GoogleDriveClient({ accessToken: async () => 'tok', fetch: fetcher, baseUrl: 'https://drive.test', retry: { sleep: async () => {} } });
  const adapter = new GoogleDriveFilesAdapter({
    client: async () => client,
    kv: refusingKv('no grants in these tests'),
    files: { read: () => { throw new Error('nothing is read from the file store here'); } },
    readFile: async () => { throw new Error('nothing is fetched at a url'); },
    log: quiet,
  });
  return { adapter, sent };
}

const noFolderYet = (): Response => Response.json({ files: [] });

/** Each write, the requests that come before its one write request, and the name its failure gives it. */
const WRITES: Array<{ what: string; before: Array<() => Response>; write: WriteInput; names: RegExp }> = [
  {
    what: 'a folder',
    before: [noFolderYet],
    write: { recordType: 'Folder', fields: { name: 'Deals' }, mutationContext: {} as never, parentLinks: [{ recordType: 'Folder', externalId: 'fold-1', edgeName: 'Folders' }] } as WriteInput,
    names: /^Google Drive: creating the folder 'Deals' may have made the folder: .+\. Look in the folder before running again\.$/,
  },
  {
    what: 'a Google Doc',
    before: [],
    write: { recordType: 'File', fields: { name: 'Brief', content: 'Dear Acme' }, mutationContext: {} as never, parentLinks: [{ recordType: 'Folder', externalId: 'fold-1', edgeName: 'Files' }] } as WriteInput,
    names: /^Google Drive: creating the Doc 'Brief' may have made the Doc: .+\. Look in the folder before running again\.$/,
  },
  {
    what: 'a copy',
    before: [],
    write: {
      recordType: 'File',
      fields: { name: 'Brief copy' },
      mutationContext: {} as never,
      parentLinks: [
        { recordType: 'Folder', externalId: 'fold-1', edgeName: 'Files' },
        { recordType: 'File', externalId: 'doc-1', edgeName: 'Copies' },
      ],
    } as WriteInput,
    names: /^Google Drive: copying doc-1 may have made the copy: .+\. Look in the folder before running again\.$/,
  },
];

describe.each(WRITES)('$what that fails', ({ before, write, names }) => {
  it.each([
    ['400', 400],
    ['403', 403],
    ['404', 404],
    ['409', 409],
  ])('is not applied when Google refuses it with a %s, and is sent once', async (_what, status) => {
    const { adapter, sent } = harness([...before, () => Response.json({ error: { code: status, message: 'No' } }, { status })]);
    const failed = adapter.createRecord(write);
    await expect(failed).rejects.toBeInstanceOf(WriteNotAppliedError);
    await expect(failed).rejects.toMatchObject({ status });
    expect(sent.filter((r) => r.method === 'POST')).toHaveLength(1);
  });

  it('passes on a token Google refuses (401), for the host to sign in again, and is sent once', async () => {
    const { adapter, sent } = harness([...before, () => Response.json({ error: { code: 401, message: 'Invalid Credentials' } }, { status: 401 })]);
    const failed = adapter.createRecord(write);
    await expect(failed).rejects.toBeInstanceOf(CredentialRefusedError);
    expect(sent.filter((r) => r.method === 'POST')).toHaveLength(1);
  });

  it('is not applied after four sends when Google answers 429 every time: nothing was processed', async () => {
    const tooMany = (): Response => Response.json({ error: { code: 429, message: 'Rate Limit Exceeded' } }, { status: 429 });
    const { adapter, sent } = harness([...before, tooMany, tooMany, tooMany, tooMany]);
    const failed = adapter.createRecord(write);
    await expect(failed).rejects.toBeInstanceOf(WriteNotAppliedError);
    expect(sent.filter((r) => r.method === 'POST')).toHaveLength(4);
  });

  it.each([
    ['a 408', () => Response.json({ error: { code: 408, message: 'Request Timeout' } }, { status: 408 })],
    ['a 500', () => Response.json({ error: { code: 500, message: 'Backend Error' } }, { status: 500 })],
    [
      'a cut connection',
      (): Response => {
        throw new TypeError('fetch failed: the connection was reset');
      },
    ],
  ])('may have made it, by name, on %s; it is sent once', async (_what, failing) => {
    const { adapter, sent } = harness([...before, failing]);
    const failed = adapter.createRecord(write);
    await expect(failed).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(failed).rejects.toThrow(names);
    expect(sent.filter((r) => r.method === 'POST')).toHaveLength(1);
  });

  it.each([
    ['an answer that is not JSON', () => new Response('ok', { status: 200 })],
    ['an answer with no id', () => Response.json({})],
  ])('may have made it, by name, when Google accepts it with %s; it is sent once', async (_what, accepted) => {
    const { adapter, sent } = harness([...before, accepted]);
    const failed = adapter.createRecord(write);
    await expect(failed).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(failed).rejects.toThrow(names);
    expect(sent.filter((r) => r.method === 'POST')).toHaveLength(1);
  });
});

describe('a copy Google refuses', () => {
  it('is not applied, in words that say why, when Google does not find the source or the folder (404)', async () => {
    const notFound = (): Response => Response.json({ error: { code: 404, message: 'File not found: doc-1.' } }, { status: 404 });
    const copy = WRITES.find((w) => w.what === 'a copy');
    if (copy === undefined) throw new Error('no copy write');
    const { adapter, sent } = harness([notFound]);
    const failed = adapter.createRecord(copy.write);
    await expect(failed).rejects.toBeInstanceOf(WriteNotAppliedError);
    await expect(failed).rejects.toMatchObject({ status: 404, message: expect.stringMatching(/^Google Drive cannot copy doc-1: it was not found, or this connection was not granted it/) });
    expect(sent).toHaveLength(1);
  });
});

describe('a grant whose keeping fails', () => {
  it('may have been kept, by name, when the store fails while keeping it; nothing was asked of Google but a read', async () => {
    const shown = (): Response => Response.json({ id: 'fold-1', name: 'Deals', mimeType: 'application/vnd.google-apps.folder' });
    const { sent } = harness([]);
    const held: string[] = [];
    const fetcher: typeof fetch = async (url, init) => {
      held.push(`${init?.method ?? 'GET'} ${String(url)}`);
      return shown();
    };
    const client = new GoogleDriveClient({ accessToken: async () => 'tok', fetch: fetcher, baseUrl: 'https://drive.test', retry: { sleep: async () => {} } });
    const failingKv = { ...refusingKv('the store is down'), list: async () => [] };
    const adapter = new GoogleDriveFilesAdapter({
      client: async () => client,
      kv: failingKv,
      files: { read: () => { throw new Error('nothing is read from the file store here'); } },
      readFile: async () => { throw new Error('nothing is fetched at a url'); },
      log: quiet,
    });
    const failed = adapter.createRecord({ recordType: 'Grant', fields: { Id: 'fold-1' }, mutationContext: {} as never } as WriteInput);
    await expect(failed).rejects.toBeInstanceOf(WriteMayHaveAppliedError);
    await expect(failed).rejects.toThrow('Google Drive: granting fold-1 may have kept the grant: the store is down. Read the Grants before running again.');
    expect([sent, held.every((r) => r.startsWith('GET'))]).toEqual([[], true]);
  });
});
