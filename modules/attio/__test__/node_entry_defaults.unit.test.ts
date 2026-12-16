// What the Node entry exports works for a caller that builds it the way it did
// before file bytes moved out of the client and the adapter: no option for the
// Node pieces, and still a file goes up as a form and a download comes back as a
// Node stream. The stand in for Attio is a server on loopback. The same pieces
// built without the Node file bytes (what a component gets) say what is missing.

import { createServer, type IncomingMessage, type Server } from 'node:http';
import type { AddressInfo } from 'node:net';

import { AttioAdapter as ComponentAdapter } from '../adapter';
import { AttioAPIClient as ComponentClient } from '../api_client';
import { AttioAdapter, AttioAPIClient, getAttioClient } from '../index';

interface Received {
  method: string;
  url: string;
  type: string;
  authorization: string;
  body: Buffer;
}

let server: Server;
let base: string;
let received: Received[];

const PDF = Buffer.from('%PDF-1.7 the bytes of a file');

function bodyOf(request: IncomingMessage): Promise<Buffer> {
  return new Promise((done, failed) => {
    const chunks: Buffer[] = [];
    request.on('data', (chunk: Buffer) => chunks.push(chunk));
    request.on('end', () => done(Buffer.concat(chunks)));
    request.on('error', failed);
  });
}

beforeAll(async () => {
  server = createServer(async (request, response) => {
    const body = await bodyOf(request);
    received.push({ method: request.method ?? '', url: request.url ?? '', type: request.headers['content-type'] ?? '', authorization: request.headers.authorization ?? '', body });
    if (request.method === 'POST' && request.url === '/v2/files/upload') {
      response.writeHead(200, { 'content-type': 'application/json' });
      response.end(JSON.stringify({ data: { id: { workspace_id: 'w', file_id: 'f-1' }, name: 'report.pdf', content_type: 'application/pdf', content_size: PDF.length } }));
    } else if (request.url === '/v2/files/f-1/download') {
      response.writeHead(302, { location: `${base}/signed/f-1` });
      response.end();
    } else if (request.url === '/signed/f-1') {
      response.writeHead(200, { 'content-type': 'application/pdf' });
      response.end(PDF);
    } else {
      response.writeHead(404);
      response.end('{}');
    }
  });
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  const address: AddressInfo | string | null = server.address();
  if (address === null || typeof address === 'string') throw new Error('the stand in did not listen');
  base = `http://127.0.0.1:${address.port}`;
});

afterAll(async () => {
  await new Promise<void>((closed) => server.close(() => closed()));
});

beforeEach(() => {
  received = [];
});

const upload = (client: ComponentClient) => client.uploadFile({ file: new Blob([PDF], { type: 'application/pdf' }), fileName: 'report.pdf', objectSlug: 'people', recordId: 'r-1' });

async function textOf(stream: AsyncIterable<unknown>): Promise<Buffer> {
  const chunks: Buffer[] = [];
  for await (const chunk of stream) {
    if (!(chunk instanceof Uint8Array)) throw new Error('a chunk that is not bytes');
    chunks.push(Buffer.from(chunk));
  }
  return Buffer.concat(chunks);
}

describe('the Node entry, built the old way', () => {
  it('a client with only its credential uploads a file as a form', async () => {
    const stored = await upload(new AttioAPIClient({ accessToken: 'token', baseUrl: base }));
    expect(stored.fileId).toBe('f-1');
    const [request] = received;
    expect(request.type).toMatch(/^multipart\/form-data; boundary=/);
    expect(request.authorization).toBe('Bearer token');
    const form = request.body.toString('latin1');
    expect(form).toContain('name="file"; filename="report.pdf"');
    expect(form).toContain('name="object"');
    expect(form).toContain('name="record_id"');
    expect(request.body.includes(PDF)).toBe(true);
  });

  it('a client from getAttioClient uploads and downloads', async () => {
    const client = getAttioClient('token-from-cache', base);
    expect((await upload(client)).name).toBe('report.pdf');
    const { stream, contentType } = await client.downloadFile({ fileId: 'f-1' });
    expect(contentType).toBe('application/pdf');
    expect(Buffer.from(await new Response(stream).arrayBuffer())).toEqual(PDF);
  });

  it('an adapter built with no Node file bytes hands a download over as a Node stream', async () => {
    const client = new AttioAPIClient({ accessToken: 'token', baseUrl: base });
    const adapter = new AttioAdapter({
      tenant: 'team',
      client: async () => client,
      files: {
        put: async () => {
          throw new Error('no put here');
        },
        read: async () => {
          throw new Error('no read here');
        },
        expose: async () => {
          throw new Error('no expose here');
        },
      },
      fetch,
    });
    const resolved = await adapter.resolveFileRef({ ref: { __brand: 'FileRef', name: 'report.pdf', source: { adapterType: 'attio', handle: 'f-1' } } });
    expect(await textOf(resolved.stream)).toEqual(PDF);
    expect(resolved.contentType).toBe('application/pdf');
  });
});

describe('the same pieces built without the Node file bytes, as a component builds them', () => {
  it('a client says that it cannot upload, and sends nothing', async () => {
    const error = await upload(new ComponentClient({ accessToken: 'token', baseUrl: base })).catch((e: unknown) => e);
    expect(error).toHaveProperty('message', expect.stringContaining('this module cannot move file bytes when it runs as a component yet'));
    expect(received).toEqual([]);
  });

  it('an adapter says that it cannot hand a download over, and sends nothing', async () => {
    const client = new ComponentClient({ accessToken: 'token', baseUrl: base });
    const adapter = new ComponentAdapter({
      tenant: 'team',
      client: async () => client,
      files: {
        put: async () => {
          throw new Error('no put here');
        },
        read: async () => {
          throw new Error('no read here');
        },
        expose: async () => {
          throw new Error('no expose here');
        },
      },
      fetch,
    });
    const error = await adapter.resolveFileRef({ ref: { __brand: 'FileRef', name: 'report.pdf', source: { adapterType: 'attio', handle: 'f-1' } } }).catch((e: unknown) => e);
    expect(error).toHaveProperty('message', expect.stringContaining('this module cannot move file bytes when it runs as a component yet'));
    expect(received).toEqual([]);
  });
});
