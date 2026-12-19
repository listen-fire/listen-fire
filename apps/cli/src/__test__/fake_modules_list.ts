// The modules list in memory, for `listen-fire add` by name: one JSON file per
// module at `<base>/<name>.json`, as GitHub serves the list's repository. Entries
// are put in with `put`, and their versions with `listVersion` or `follow`; any
// other path answers 404. Nothing is downloaded.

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
  /** Serves `entry` as the module's file; a string is served as the raw body. An object without
   *  `versions` is served with the versions `listVersion` lists from now on, none at first. */
  put(name: string, entry: object | string): void;
  /** Lists `version` of the entry put for `name` with the checksum of the release: the digest of its registry
   *  entry, as `FakeRegistry.push` returns it and `listen-fire modules publish` prints it. */
  listVersion(name: string, version: string, digest: string): void;
  /** Puts the entry for `name` at `registry` (as `entryFor`), listing every version the registry holds
   *  when the entry is read, each with its entry's digest: for tests that are not about the list. */
  follow(name: string, registry: FakeRegistry, hosts: string[], options?: { reachesAnyHost?: string }): void;
  remove(name: string): void;
  /** Answers the module's file with exactly this, whatever was put. */
  answerWith(name: string, answer: FakeAnswer): void;
  /** The paths asked for, in order. */
  requests: string[];
  close(): Promise<void>;
}

const PREFIX = '/list/';

const VERSION = /^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$/;

/** Every tag of `repository` that is a version, with the digest of the entry it points at. */
function versionsHeld(registry: FakeRegistry, repository: string): Record<string, string> {
  return Object.fromEntries([...registry.tagged(repository)].filter(([tag]) => VERSION.test(tag)));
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
    listVersion(name, version, digest) {
      const holding = held.get(name);
      if (holding?.kind !== 'entry') throw new Error(`the fake modules list holds no entry for ${name} to list ${version} in`);
      holding.listed[version] = digest;
    },
    follow(name, registry, hosts, options = {}) {
      const { role, plain } = splitWritten(name);
      const { reachesAnyHost } = options;
      const entry = { ...entryFor(registry, plain, hosts, { role }), ...(reachesAnyHost === undefined ? {} : { reachesAnyHost }) };
      held.set(name, { kind: 'follows', entry, registry, repository: repositoryOf(name) });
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

/** `limiter=@lf/postgres` is the role `limiter` and the name `@lf/postgres`; a name alone has no role. */
function splitWritten(written: string): { role: string | undefined; plain: string } {
  const at = written.indexOf('=');
  return at < 0 ? { role: undefined, plain: written } : { role: written.slice(0, at), plain: written.slice(at + 1) };
}

/** Where `written` is published in the fake registry: a role module under its own repository, so it never shares one with the adapter of its name. */
export const repositoryOf = (written: string): string => {
  const { role, plain } = splitWritten(written);
  return `listen-fire/modules/${role === undefined ? '' : `${role}-`}${plain.split('/')[1] ?? ''}`;
};

/** The entry the list would hold for `name` published to the fake registry under `listen-fire/modules/`, without its versions; `role` is for a module that fills one. */
export function entryFor(registry: FakeRegistry, name: string, hosts: string[], options: { role?: string } = {}): object {
  const { role } = options;
  const written = role === undefined ? name : `${role}=${name}`;
  return { name, ...(role === undefined ? {} : { role }), address: `${registry.address}/${repositoryOf(written)}`, hosts };
}
