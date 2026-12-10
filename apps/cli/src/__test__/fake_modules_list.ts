// The modules list in memory, for `listen-fire add` by name: one JSON file per
// module at `<base>/<name>.json`, as GitHub serves the list's repository. Entries
// are put in with `put`, and their versions with `listVersion` or `follow`; any
// other path answers 404. Nothing is downloaded.

import { createHash } from 'node:crypto';
import { createServer, type IncomingMessage, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';

import type { FakeRegistry, PushedEntry } from './fake_registry';

export interface FakeAnswer {
  status: number;
  headers?: Record<string, string>;
  body?: string;
}

export interface FakeModulesList {
  /** `http://127.0.0.1:<port>/list`: what `LF_MODULES_LIST` is set to. */
  base: string;
  /** Serves `entry` as the module's file; a string is served as the raw body. An object without
   *  `versions` is served with the versions `listVersion` lists from now on, none at first. */
  put(name: string, entry: object | string): void;
  /** Lists `version` of the entry put for `name`, with the checksum of `file`, the module's file as pushed. */
  listVersion(name: string, version: string, file: Buffer): void;
  /** Puts the entry for `name` at `registry` (as `entryFor`), listing every version the registry holds
   *  when the entry is read, each with its file's checksum: for tests that are not about the list. */
  follow(name: string, registry: FakeRegistry, hosts: string[]): void;
  remove(name: string): void;
  /** Answers the module's file with exactly this, whatever was put. */
  answerWith(name: string, answer: FakeAnswer): void;
  /** The paths asked for, in order. */
  requests: string[];
  close(): Promise<void>;
}

const PREFIX = '/list/';

export const checksumOf = (file: Buffer): string => `sha256:${createHash('sha256').update(file).digest('hex')}`;

const VERSION = /^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$/;

/** Every tag of `repository` that is a version, with the checksum of the file its entry names. An entry with no file is listed with the checksum of nothing. */
function versionsHeld(registry: FakeRegistry, repository: string): Record<string, string> {
  const held = [...registry.pushed(repository)].filter(([tag]) => VERSION.test(tag));
  return Object.fromEntries(held.map(([tag, entry]: [string, PushedEntry]) => [tag, checksumOf(entry.wasm ?? Buffer.alloc(0))]));
}

type Held =
  | { kind: 'answer'; answer: FakeAnswer }
  | { kind: 'entry'; entry: object; listed: Record<string, string> }
  | { kind: 'follows'; entry: object; registry: FakeRegistry; repository: string };

export async function startFakeModulesList(): Promise<FakeModulesList> {
  const held = new Map<string, Held>();
  const requests: string[] = [];
  const answerFor = (name: string): FakeAnswer | undefined => {
    const holding = held.get(name);
    if (holding === undefined) return undefined;
    if (holding.kind === 'answer') return holding.answer;
    const versions = holding.kind === 'entry' ? holding.listed : versionsHeld(holding.registry, holding.repository);
    const body = 'versions' in holding.entry ? holding.entry : { ...holding.entry, versions };
    return { status: 200, body: JSON.stringify(body) };
  };
  const server = createServer((request: IncomingMessage, response: ServerResponse) => {
    const path = request.url ?? '';
    requests.push(path);
    const name = path.startsWith(PREFIX) && path.endsWith('.json') ? path.slice(PREFIX.length, -'.json'.length) : undefined;
    const answer = (request.method === 'GET' && name !== undefined ? answerFor(name) : undefined) ?? { status: 404, body: '404: Not Found' };
    response.writeHead(answer.status, { 'content-type': 'text/plain; charset=utf-8', ...answer.headers });
    response.end(answer.body ?? '');
  });
  await new Promise<void>((done) => server.listen(0, '127.0.0.1', done));
  const address: AddressInfo | string | null = server.address();
  if (address === null || typeof address === 'string') throw new Error('the fake modules list has no port');
  return {
    base: `http://127.0.0.1:${address.port}/list`,
    put(name, entry) {
      if (typeof entry === 'string') return void held.set(name, { kind: 'answer', answer: { status: 200, body: entry } });
      held.set(name, { kind: 'entry', entry, listed: {} });
    },
    listVersion(name, version, file) {
      const holding = held.get(name);
      if (holding?.kind !== 'entry') throw new Error(`the fake modules list holds no entry for ${name} to list ${version} in`);
      holding.listed[version] = checksumOf(file);
    },
    follow(name, registry, hosts) {
      held.set(name, { kind: 'follows', entry: entryFor(registry, name, hosts), registry, repository: repositoryOf(name) });
    },
    remove(name) {
      held.delete(name);
    },
    answerWith(name, answer) {
      held.set(name, { kind: 'answer', answer });
    },
    requests,
    close: () =>
      new Promise<void>((done) => {
        server.closeAllConnections();
        server.close(() => done());
      }),
  };
}

const repositoryOf = (name: string): string => `listen-fire/modules/${name.split('/')[1] ?? ''}`;

/** The entry the list would hold for `name` published to the fake registry under `listen-fire/modules/`, without its versions. */
export function entryFor(registry: FakeRegistry, name: string, hosts: string[]): object {
  return { name, address: `${registry.address}/${repositoryOf(name)}`, hosts };
}
