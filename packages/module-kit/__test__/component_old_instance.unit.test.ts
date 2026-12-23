// After the host lets a call go (its deadline passed), that copy of the component takes no new call, as
// listen-fire's host does (`crates/module-component/src/lib.rs`): the next call is given a fresh copy, and the
// old copy is stopped once the last call running on it has ended, so the runtime's timers do not outlive it.
// The fixture counts, in memory, the calls its copy has begun: a fresh copy starts again at one.

import { readFileSync } from 'node:fs';
import { createServer, type IncomingMessage, type Server, type ServerResponse } from 'node:http';
import path from 'node:path';

import { loadRoleBytes } from '../component_role_host';

jest.setTimeout(60_000);

const ECHO = new Uint8Array(readFileSync(path.resolve(__dirname, 'fixtures/models-echo/models-echo.wasm')));

const opened: Server[] = [];
afterEach(async () => {
  for (const server of opened.splice(0)) {
    server.closeAllConnections();
    await new Promise((done) => server.close(done));
  }
});

async function listening(answer: (request: IncomingMessage, response: ServerResponse) => void): Promise<string> {
  const server = createServer((request, response) => {
    request.resume();
    request.on('end', () => answer(request, response));
  });
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  opened.push(server);
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the server is not listening on a port');
  return `http://127.0.0.1:${address.port}`;
}

const after = (ms: number) => new Promise<void>((done) => setTimeout(done, ms));
const timers = () => process.getActiveResourcesInfo().filter((kind) => kind === 'Timeout').length;

function loadEcho(vendor: string, options: { callDeadlineMs?: number; fetch?: typeof fetch } = {}) {
  return loadRoleBytes(ECHO, { role: 'models', name: 'models-echo', shown: 'models-echo.wasm', settings: {}, baseUrlOverride: vendor, fetch: options.fetch ?? fetch, ...(options.callDeadlineMs !== undefined ? { callDeadlineMs: options.callDeadlineMs } : {}) });
}

test('a module that never passes a deadline keeps one copy for all its calls', async () => {
  const vendor = await listening((_request, response) => response.end('ok'));
  const role = await loadEcho(vendor);
  const counts: unknown[] = [];
  for (let call = 0; call < 3; call++) counts.push(await role.call('probe.count', {}));
  expect(counts).toEqual([{ count: 1 }, { count: 2 }, { count: 3 }]);
});

test('after a call is let go, the next call runs on a new copy', async () => {
  const vendor = await listening((request, response) => {
    if (request.url !== '/silent') response.end('ok');
  });
  const role = await loadEcho(vendor, { callDeadlineMs: 300 });
  expect(await role.call('probe.count', {})).toEqual({ count: 1 });
  await expect(role.call('probe.count', { fetch: `${vendor}/silent` })).rejects.toThrow('did not answer "probe.count" within 0.3s');
  expect(await role.call('probe.count', {})).toEqual({ count: 1 });
  expect(await role.call('probe.count', {})).toEqual({ count: 2 });
});

test('a call running beside the one let go finishes on the old copy, and a call begun after it is on the new one', async () => {
  const vendor = await listening((request, response) => {
    if (request.url === '/slow') setTimeout(() => response.end('slow'), 600);
  });
  const role = await loadEcho(vendor, { callDeadlineMs: 1_000 });
  const letGo = role.call('probe.count', { fetch: `${vendor}/silent` }).catch((error: unknown) => error);
  await after(500);
  // Begun on the same copy as the first, whose deadline falls first.
  const beside = role.call('probe.count', { fetch: `${vendor}/slow` });
  expect(await letGo).toMatchObject({ message: 'module "models-echo" did not answer "probe.count" within 1s' });
  expect(await role.call('probe.count', {})).toEqual({ count: 1 });
  expect(await beside).toEqual({ count: 2 });
});

test('the old copy is stopped when its last call ends: its runtime leaves no timer behind', async () => {
  // An embedder's fetch that ignores the abort keeps the module's request, and its task, pending for good.
  const deaf: typeof fetch = () => new Promise<Response>(() => {});
  const vendor = await listening((_request, response) => response.end('ok'));
  const role = await loadEcho(vendor, { callDeadlineMs: 300, fetch: deaf });
  const before = timers();
  await expect(role.call('probe.count', { fetch: `${vendor}/silent` })).rejects.toThrow('did not answer');
  await after(300);
  expect(timers()).toBeLessThanOrEqual(before);
});
