// A call to a module over the wire ends at the adapter's `callDeadlineMs`, and at no limit of fetch's own:
// these drive a real loopback server through `createRemoteAdapter`, as a Node product's call reaches one.

// Each agent keeps the options it was made with, for the dispatcher case to read.
jest.mock('undici', () => {
  const actual = jest.requireActual('undici');
  class Agent extends actual.Agent {
    readonly madeWith: unknown;
    constructor(options: unknown) {
      super(options);
      this.madeWith = options;
    }
  }
  return { ...actual, Agent };
});

import { createServer, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';

import { Agent } from 'undici';

import { createRemoteAdapter, type RemoteAdapterConfig, type RemoteManifest } from '..';
import { postRpc } from '../../../protocol/client';
import type { DocumentStore } from '../../../engine/files/document_store';
import type { WriteInput } from '../../../adapter';

const unused = (what: string) => async (): Promise<never> => {
  throw new Error(`the document store's ${what} was not expected here`);
};
const documents: DocumentStore = { put: unused('put'), owns: unused('owns'), open: unused('open'), expose: unused('expose') };

const manifest: RemoteManifest = {
  adapterType: 'remote-crm',
  supportedTriggers: ['snapshot'],
  runtimeCapabilities: { traversal: { incoming: false, edgeProperties: false }, resources: false },
  methods: ['manifest', 'createRecord'],
};

const write: WriteInput = {
  recordType: 'Contact',
  fields: { Email: 'a@x.com' },
  mutationContext: { source: { type: 'api', adapterType: 'kg' }, occurredAt: '2026-06-05T00:00:00Z' },
};

/** A module that answers every call after `delayMs`. */
async function slowModule(delayMs: number): Promise<{ baseUrl: string; server: Server }> {
  const server = createServer((req, res) => {
    req.resume();
    req.on('end', () => {
      setTimeout(() => {
        res.writeHead(200, { 'content-type': 'application/json' });
        res.end(JSON.stringify({ ok: true, result: { adapterType: 'remote-crm', externalId: 'c9', data: { Email: 'a@x.com' } } }));
      }, delayMs);
    });
  });
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const { port } = server.address() as AddressInfo;
  return { baseUrl: `http://127.0.0.1:${port}/rpc`, server };
}

const configAt = (baseUrl: string, more: Partial<RemoteAdapterConfig> = {}): RemoteAdapterConfig => ({
  adapterType: 'remote-crm',
  teamId: '00000000-0000-4000-8000-0000000000c1',
  baseUrl,
  authStrategy: { kind: 'bearer' },
  credentialsId: 'cred-1',
  ...more,
});

const adapterAt = (config: RemoteAdapterConfig) => createRemoteAdapter({ config, secret: 's3cr3t', cacheScopeId: 'scope', manifest, documents });

let server: Server | undefined;
afterEach(() => {
  server?.closeAllConnections();
  server?.close();
  server = undefined;
});

describe('a call to a module over the wire', () => {
  it('a call past its deadline fails naming the setting', async () => {
    const slow = await slowModule(400);
    server = slow.server;
    const adapter = adapterAt(configAt(slow.baseUrl, { callDeadlineMs: 100 }));
    const failed = adapter.createRecord(write);
    await expect(failed).rejects.toThrow(`Remote adapter at ${slow.baseUrl} did not answer "createRecord" within 0.1s (callDeadlineMs allows longer)`);
    await expect(failed).rejects.toBeInstanceOf(TypeError);
  });

  it('a call within its deadline is answered', async () => {
    const slow = await slowModule(400);
    server = slow.server;
    const adapter = adapterAt(configAt(slow.baseUrl, { callDeadlineMs: 2000 }));
    await expect(adapter.createRecord(write)).resolves.toEqual({ adapterType: 'remote-crm', externalId: 'c9', data: { Email: 'a@x.com' } });
  });

  it('an unreadable deadline is refused', () => {
    for (const callDeadlineMs of [0, -1, 1.5, 2_147_483_648, Number.NaN]) {
      expect(() => adapterAt(configAt('http://127.0.0.1:1/rpc', { callDeadlineMs }))).toThrow(
        `callDeadlineMs must be a whole number of milliseconds from 1 to 2147483647; this is ${String(callDeadlineMs)}`,
      );
    }
  });

  it('the dispatcher leaves the deadline to the signal', async () => {
    const slow = await slowModule(0);
    server = slow.server;
    const fetched = jest.spyOn(globalThis, 'fetch');
    try {
      await postRpc({ baseUrl: slow.baseUrl, auth: {}, teamId: 't', method: 'createRecord', cacheScopeId: 'scope', params: {} });
      const init = fetched.mock.calls[0]?.[1];
      expect(init?.signal).toBeInstanceOf(AbortSignal);
      const dispatcher: unknown = init && 'dispatcher' in init ? init.dispatcher : undefined;
      expect(dispatcher).toBeInstanceOf(Agent);
      expect(dispatcher).toHaveProperty('madeWith', expect.objectContaining({ headersTimeout: 0, bodyTimeout: 0 }));
    } finally {
      fetched.mockRestore();
    }
  });
});
