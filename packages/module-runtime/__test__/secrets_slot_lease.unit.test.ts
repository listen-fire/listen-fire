// The lease the secrets module client asks for follows the token call's time limit: a call longer than the
// default's 30 second lease would otherwise outlast it, and a second process would make a token at the same time.

import { createServer } from 'node:http';

import { PROTOCOL_VERSION } from 'engine-contracts';

import { SecretsSlotBackend } from '../module_wire/secrets';

async function leasesAskedFor(options: { leaseMs?: number }): Promise<number[]> {
  const asked: number[] = [];
  const server = createServer((request, response) => {
    let body = '';
    request.on('data', (chunk: Buffer) => (body += chunk.toString()));
    request.on('end', () => {
      const parsed: { method: string; params: { ttlMs?: number } } = JSON.parse(body);
      const { method, params } = parsed;
      if (method === 'secrets.lock' && params.ttlMs !== undefined) asked.push(params.ttlMs);
      response.setHeader('content-type', 'application/json');
      response.end(JSON.stringify({ protocolVersion: PROTOCOL_VERSION, ok: true, result: method === 'secrets.lock' ? { token: 't' } : null }));
    });
  });
  await new Promise<void>((listening) => server.listen(0, '127.0.0.1', listening));
  try {
    const address = server.address();
    if (address === null || typeof address === 'string') throw new Error('the test server has no port');
    const { port } = address;
    await new SecretsSlotBackend({ baseUrl: `http://127.0.0.1:${port}/` }, {}, options).exclusive('entry', async () => undefined);
    return asked;
  } finally {
    server.close();
  }
}

describe('the lease the secrets module client holds a credential for', () => {
  it('is 30 seconds unless it is told another', async () => {
    expect(await leasesAskedFor({})).toEqual([30_000]);
  });

  it('is the one it is given, and leaseFor makes one a token call of that time limit ends well inside', async () => {
    expect(await leasesAskedFor({ leaseMs: SecretsSlotBackend.leaseFor(120_000) })).toEqual([130_000]);
    expect(SecretsSlotBackend.leaseFor(10_000)).toBe(30_000);
    expect(SecretsSlotBackend.leaseFor(25_000)).toBe(35_000);
  });
});
