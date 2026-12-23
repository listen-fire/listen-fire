// A served module's call to the host's models door names the team the call is for,
// and the cost the door answers is charged to the call's spend.

import { createServer, type IncomingHttpHeaders } from 'node:http';

import type { ModuleSpend } from '../define';
import { hostModels } from '../host_models';

async function withDoor<T>(use: (door: { url: string; headers: IncomingHttpHeaders[] }) => Promise<T>): Promise<T> {
  const headers: IncomingHttpHeaders[] = [];
  const server = createServer((request, response) => {
    headers.push(request.headers);
    request.resume();
    request.on('end', () => {
      response.setHeader('content-type', 'application/json');
      response.end(JSON.stringify({ text: 'ok', cost: [{ microdollars: 5, label: 'fake/model' }] }));
    });
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const address = server.address();
  if (typeof address !== 'object' || address === null) throw new Error('the test server has no port');
  try {
    return await use({ url: `http://127.0.0.1:${address.port}/models`, headers });
  } finally {
    await new Promise((resolve) => server.close(resolve));
  }
}

test('the door call names the calling team', async () => {
  await withDoor(async ({ url, headers }) => {
    const charged: unknown[] = [];
    const spend: ModuleSpend = { charge: (line) => void charged.push(line) };
    const asked = { label: 'l', system: 's', userMessage: 'u' };

    expect(await hostModels({ url, headers: {} })(spend, { tenant: 'team-7' }).chat(asked)).toBe('ok');
    expect(headers[0]['x-listen-fire-team']).toBe('team-7');
    expect(charged).toEqual([{ microdollars: 5, label: 'fake/model' }]);

    await hostModels({ url, headers: {} })(spend, { tenant: '' }).chat(asked);
    expect(headers[1]['x-listen-fire-team']).toBeUndefined();
  });
});
