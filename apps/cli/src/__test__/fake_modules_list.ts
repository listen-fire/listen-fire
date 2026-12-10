// The modules list in memory, for `listen-fire add` by name: one JSON file per
// module at `<base>/<name>.json`, as GitHub serves the list's repository. Entries
// are put in with `put`; any other path answers 404. Nothing is downloaded.

import { createServer, type IncomingMessage, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';

import type { FakeRegistry } from './fake_registry';

export interface FakeAnswer {
  status: number;
  headers?: Record<string, string>;
  body?: string;
}

export interface FakeModulesList {
  /** `http://127.0.0.1:<port>/list`: what `LF_MODULES_LIST` is set to. */
  base: string;
  /** Serves `entry` as the module's file; a string is served as the raw body. */
  put(name: string, entry: object | string): void;
  remove(name: string): void;
  /** Answers the module's file with exactly this, whatever was put. */
  answerWith(name: string, answer: FakeAnswer): void;
  /** The paths asked for, in order. */
  requests: string[];
  close(): Promise<void>;
}

const PREFIX = '/list/';

export async function startFakeModulesList(): Promise<FakeModulesList> {
  const answers = new Map<string, FakeAnswer>();
  const requests: string[] = [];
  const server = createServer((request: IncomingMessage, response: ServerResponse) => {
    const path = request.url ?? '';
    requests.push(path);
    const name = path.startsWith(PREFIX) && path.endsWith('.json') ? path.slice(PREFIX.length, -'.json'.length) : undefined;
    const answer = (request.method === 'GET' && name !== undefined ? answers.get(name) : undefined) ?? { status: 404, body: '404: Not Found' };
    response.writeHead(answer.status, { 'content-type': 'text/plain; charset=utf-8', ...answer.headers });
    response.end(answer.body ?? '');
  });
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  const address: AddressInfo | string | null = server.address();
  if (address === null || typeof address === 'string') throw new Error('the fake modules list has no port');
  return {
    base: `http://127.0.0.1:${address.port}/list`,
    put(name, entry) {
      answers.set(name, { status: 200, body: typeof entry === 'string' ? entry : JSON.stringify(entry) });
    },
    remove(name) {
      answers.delete(name);
    },
    answerWith(name, answer) {
      answers.set(name, answer);
    },
    requests,
    close: () =>
      new Promise<void>((done) => {
        server.closeAllConnections();
        server.close(() => done());
      }),
  };
}

/** The entry the list would hold for `name` published to the fake registry under `listen-fire/modules/`. */
export function entryFor(registry: FakeRegistry, name: string, hosts: string[]): object {
  return { name, address: `${registry.address}/listen-fire/modules/${name.split('/')[1] ?? ''}`, hosts };
}
