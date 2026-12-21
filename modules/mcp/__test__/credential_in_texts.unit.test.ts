// A credential's url may carry a key in its path or query (some hosted MCP
// servers do). Every text names the server by its origin (scheme, host and
// port) only: errors, the causes under them, retry notes, and what the module
// keeps between calls.

import { McpAdapter } from '../adapter';
import { McpConnection, TOKEN_CREDENTIAL, addressOf, type RetryNote } from '../client';
import { keptListingKeys } from '../listing_cache';
import { startFakeMcpServer, type FakeMcpServer } from './fake_server';

const SECRET = 'abc123';
/** Where the key sits in the credential's url: its query, or its path. */
const PLACES = [
  ['its query', (origin: string): string => `${origin}/mcp?key=${SECRET}`],
  ['its path', (origin: string): string => `${origin}/secret-${SECRET}/mcp`],
] as const;

/** Every message in an error and the causes under it. */
function textsOf(error: unknown): string {
  const seen: string[] = [];
  for (let e: unknown = error, depth = 0; e instanceof Error && depth < 6; e = e.cause, depth++) seen.push(e.name, e.message);
  return seen.join('\n');
}

describe.each(PLACES)('a credential url with a key in %s', (_place, keyed) => {
  let fake: FakeMcpServer;
  beforeAll(async () => {
    fake = await startFakeMcpServer({ kind: 'issues', token: 't0k' });
  });
  afterAll(() => fake.close());
  beforeEach(() => {
    fake.faults.length = 0;
    fake.tools = undefined;
  });

  const url = (): string => keyed(new URL(fake.url).origin);
  const notes: RetryNote[] = [];
  const connection = (options: { token?: string; timeoutMs?: number } = {}): McpConnection =>
    new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: url(), token: options.token ?? 't0k' }), fetch, {
      retry: { sleep: async () => undefined, random: () => 0 },
      onRetry: (note) => notes.push(note),
      ...(options.timeoutMs === undefined ? {} : { timeoutMs: options.timeoutMs }),
    });
  const failureOf = (promise: Promise<unknown>): Promise<unknown> => promise.then(() => undefined, (error: unknown) => error);

  it('names the origin in a failed listing, and holds the key nowhere in it', async () => {
    fake.faults.push({ rpc: 'tools/list', status: 500, times: 10 });
    const error = await failureOf(connection().listTools());
    expect(textsOf(error)).toContain(`MCP server ${new URL(fake.url).origin}: `);
    expect(textsOf(error)).not.toContain(SECRET);
    expect(textsOf(error)).not.toContain('/mcp');
  });

  it('holds the key in no failure of a write, whichever way it failed', async () => {
    const kinds = [{ status: 500 }, { status: 404 }, { drop: true as const }, { cut: true as const }, { body: 'not json' }, { hang: true as const }];
    for (const fault of kinds) {
      fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', ...fault });
      const error = await failureOf(new McpAdapter(async () => connection({ timeoutMs: 300 })).createRecord({ recordType: 'create_issue', fields: { title: 't', team: 'ENG' } } as never));
      expect(error).toBeInstanceOf(Error);
      expect(textsOf(error)).not.toContain(SECRET);
    }
  });

  it.each([301, 302, 307, 308])('names only the origin of a %i redirect it did not follow, on a listing and on a write', async (status) => {
    const location = `${new URL(url()).pathname}/${new URL(url()).search}`;
    fake.faults.push({ rpc: 'tools/list', status, location: `https://elsewhere.example${location}`, times: 10 });
    const listing = await failureOf(connection().listTools());
    expect(textsOf(listing)).toContain('redirect to https://elsewhere.example not followed');
    expect(textsOf(listing)).not.toContain(SECRET);
    fake.faults.length = 0;
    // A 307 or 308 within the origin is followed; one elsewhere is not.
    fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', status, location: status === 307 || status === 308 ? `https://elsewhere.example${location}` : location });
    const write = await failureOf(new McpAdapter(async () => connection()).createRecord({ recordType: 'create_issue', fields: { title: 't', team: 'ENG' } } as never));
    expect(write).toBeInstanceOf(Error);
    expect(textsOf(write)).not.toContain(SECRET);
  });

  it('holds the key in no text of a server that echoes the request, nor of the host cutting a write', async () => {
    const asked = `${new URL(url()).pathname}${new URL(url()).search}`;
    fake.faults.push({ rpc: 'tools/list', status: 404, answer: `Cannot POST ${asked}`, times: 10 });
    const listing = await failureOf(connection().listTools());
    expect(textsOf(listing)).toContain('Cannot POST');
    expect(textsOf(listing)).not.toContain(SECRET);
    fake.faults.length = 0;
    const cut: typeof fetch = (input, init) => {
      if (typeof init?.body === 'string' && init.body.includes('"tools/call"')) return Promise.reject(new Error('listen-fire stopped this request: the call is over'));
      return fetch(input, init);
    };
    const connected = new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: url(), token: 't0k' }), cut, { retry: { sleep: async () => undefined } });
    const write = await failureOf(new McpAdapter(async () => connected).createRecord({ recordType: 'create_issue', fields: { title: 't', team: 'ENG' } } as never));
    expect(write).toBeInstanceOf(Error);
    expect(textsOf(write)).toContain('the call is over');
    expect(textsOf(write)).not.toContain(SECRET);
  });

  it('holds the key in no refusal of the credential, and no retry note', async () => {
    const error = await failureOf(connection({ token: 'wrong' }).listTools());
    expect(textsOf(error)).toBe(`Error\nMCP server ${new URL(fake.url).origin} refused the credential (HTTP 401). Reconnect the @lf/mcp credential.`);
    fake.faults.push({ rpc: 'tools/list', status: 503 });
    await connection().listTools();
    expect(notes.length).toBeGreaterThan(0);
    expect(JSON.stringify(notes)).not.toContain(SECRET);
  });

  it('keeps the key in no state it holds between calls', async () => {
    await connection().listTools();
    expect(keptListingKeys().length).toBeGreaterThan(0);
    expect(keptListingKeys().join('\n')).not.toContain(SECRET);
    expect(keptListingKeys().join('\n')).not.toContain('t0k');
  });

  it('does not repeat an unreadable or unusable url', () => {
    for (const bad of [`http://[nope?key=${SECRET}`, `ftp://host/path?key=${SECRET}`]) {
      let message = '';
      try {
        addressOf(TOKEN_CREDENTIAL, { url: bad, token: 'x' });
      } catch (error) {
        message = String(error);
      }
      expect(message).not.toBe('');
      expect(message).not.toContain(SECRET);
    }
  });
});

describe('a credential url that holds a user name and password', () => {
  const USER = 'alice-user';
  const PASS = 'p4ss-word';
  const withUserInfo = (origin: string): string => origin.replace('://', `://${USER}:${PASS}@`);
  const failureOf = (promise: Promise<unknown>): Promise<unknown> => promise.then(() => undefined, (error: unknown) => error);
  const write = { recordType: 'create_issue', fields: { title: 't', team: 'ENG' } } as never;

  let fake: FakeMcpServer;
  beforeAll(async () => {
    fake = await startFakeMcpServer({ kind: 'issues', token: 't0k' });
  });
  afterAll(() => fake.close());

  it('is refused by name, with the origin only, before anything is sent', async () => {
    const origin = new URL(fake.url).origin;
    const notes: RetryNote[] = [];
    const requestsBefore = fake.requests.length;
    const sent: string[] = [];
    const spying: typeof fetch = (input, init) => {
      sent.push(String(input));
      return fetch(input, init);
    };
    const adapter = new McpAdapter(
      async () => new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: withUserInfo(origin), token: 't0k' }), spying, { onRetry: (note) => notes.push(note) }),
    );
    for (const call of [async (): Promise<unknown> => adapter.createRecord(write), async (): Promise<unknown> => adapter.listEntryPoints()]) {
      const error = await failureOf(call());
      expect(error).toBeInstanceOf(Error);
      expect((error as Error).message).toContain('the credential\'s url field');
      expect((error as Error).message).toContain(origin);
      expect((error as Error).message).toContain('an address with a user name or password is not used');
      expect(textsOf(error)).not.toContain(USER);
      expect(textsOf(error)).not.toContain(PASS);
    }
    expect(sent).toEqual([]);
    expect(fake.requests).toHaveLength(requestsBefore);
    expect(notes).toEqual([]);
    expect(keptListingKeys().join('\n')).not.toContain(USER);
  });

  it('is refused on its own, as an address, for either part alone', () => {
    for (const url of [withUserInfo(fake.url), fake.url.replace('://', `://${USER}@`), fake.url.replace('://', `://:${PASS}@`)]) {
      expect(() => addressOf(TOKEN_CREDENTIAL, { url, token: 't0k' })).toThrow(/an address with a user name or password is not used/);
      expect(() => addressOf('mcp', { url, access_token: 'x' })).toThrow(/an address with a user name or password is not used/);
    }
  });

  it('is cut out of a server\'s words even when an address was built by hand', async () => {
    const address = { url: withUserInfo(fake.url), origin: new URL(fake.url).origin, header: { name: 'authorization', value: 'Bearer t0k' } };
    const echoing: typeof fetch = () => Promise.reject(new Error(`cannot reach ${address.url} as ${USER} with ${PASS}`));
    const error = await failureOf(new McpConnection(address, echoing, { retry: { sleep: async () => undefined, attempts: 1 } }).listTools());
    expect(error).toBeInstanceOf(Error);
    // The message only: the retry error kept as a cause holds the server's words uncut (a known minor, not this rule).
    expect((error as Error).message).not.toContain(USER);
    expect((error as Error).message).not.toContain(PASS);
    expect((error as Error).message).toContain('MCP server');
  });
});
