// A file's bytes are read from the host. A failure of that read falls back to
// the file's inline text; the host ending the call does not.

jest.mock('movement-engine/public/log', () => ({
  logger: { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() },
}));

import type { ModuleContext } from 'module-kit';

import { AffinityAPIClient } from '../api_client';
import { createFile } from '../note_file';
import { AffinityOperations } from '../operations';

function setup(failure: Error) {
  const uploads: string[] = [];
  const fetch: typeof globalThis.fetch = async (input) => {
    uploads.push(String(input));
    return new Response(JSON.stringify({ id: 1, name: 'f', size: 1, created_at: '2026-01-01T00:00:00Z' }), { status: 200, headers: { 'content-type': 'application/json' } });
  };
  const client = new AffinityAPIClient({ apiKey: 'k', baseUrl: 'https://affinity.test', fetch, retry: { sleep: async () => undefined } });
  const host = {
    files: {
      read: async () => {
        throw failure;
      },
    },
    fetch,
  } as unknown as Pick<ModuleContext, 'files' | 'fetch'>;
  const write = {
    recordType: 'File',
    fields: { file: { name: 'a.txt', source: { adapterType: 'x', handle: 'h' }, content: 'inline text' } },
    parentLinks: [{ recordType: 'Organization', externalId: '3', edgeName: 'Files' }],
    mutationContext: {} as never,
  };
  return { operations: new AffinityOperations(client), host, write, uploads };
}

describe('retrieving the bytes of a file to upload', () => {
  it('a failed read falls back to the inline text and uploads', async () => {
    const { operations, host, write, uploads } = setup(new Error('no such file'));
    await createFile({ operations, host, write });
    expect(uploads).toHaveLength(1);
  });

  it('the host ending the call reaches the caller and nothing is uploaded', async () => {
    const { operations, host, write, uploads } = setup(new Error('listen-fire stopped this request: the call is over'));
    await expect(createFile({ operations, host, write })).rejects.toThrow('listen-fire stopped this request');
    expect(uploads).toHaveLength(0);
  });
});
