// A credential's url may carry a key in its path or query (some hosted MCP
// servers do). Every text names the server by its origin (scheme, host and
// port) only: errors, the causes under them, retry notes, and what the module
// keeps between calls.

import { McpAdapter } from '../adapter';
import { McpConnection, TOKEN_CREDENTIAL, addressOf, type RetryNote } from '../client';
import { keptListingKeys } from '../listing_cache';
import { startFakeMcpServer, type FakeMcpServer } from './fake_server';

const SECRET = 'abc123';

/** Every message in an error and the causes under it. */
function textsOf(error: unknown): string {
  const seen: string[] = [];
  for (let e: unknown = error, depth = 0; e instanceof Error && depth < 6; e = e.cause, depth++) seen.push(e.name, e.message);
  return seen.join('\n');
}

describe('a credential url with a key in it', () => {
  let fake: FakeMcpServer;
  beforeAll(async () => {
    fake = await startFakeMcpServer({ kind: 'issues', token: 't0k' });
  });
  afterAll(() => fake.close());
  beforeEach(() => {
    fake.faults.length = 0;
    fake.tools = undefined;
  });

  const url = (): string => `${fake.url}?key=${SECRET}`;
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

  it('holds the key in no refusal of the credential, and no retry note', async () => {
    const error = await failureOf(connection({ token: 'wrong' }).listTools());
    expect(textsOf(error)).toBe(`Error\nMCP server ${new URL(fake.url).origin} refused the credential (HTTP 401).`);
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
