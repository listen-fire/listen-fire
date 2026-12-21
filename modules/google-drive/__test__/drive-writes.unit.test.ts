// What a folder, a Google Doc or a copy that fails is reported as, through the
// adapter and the real client over a scripted Google. Each is one request: a
// 2xx is Google saying it made the item, even when its answer cannot be read.

import type { ModuleLog } from 'module-kit';
import type { WriteInput } from 'movement-engine/public/adapter';

import { refusingKv } from 'module-kit';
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
