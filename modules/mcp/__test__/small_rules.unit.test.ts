// Rules that held and had no test, and the small ones the attack found: what
// the tool cache is kept apart by, what a tool's answer can make the module
// fetch (nothing), a write waiting out a long Retry-After past its time limit,
// a field named like an Object property, a server echoing the token, a
// never-made connection in a component's words, a listing the host cut, and
// an event too deep to read.

import { META_RECORD_TYPE, makeStablePosition } from 'engine-contracts';
import { writeFailureUnder } from 'engine-contracts/protocol';
import { WriteMayHaveAppliedError } from 'module-kit/write_outcome';

import { McpAdapter } from '../adapter';
import { McpConnection, TOKEN_CREDENTIAL, addressOf } from '../client';
import { forgetListings, rememberListing, rememberedListing } from '../listing_cache';
import { startFakeMcpServer, type FakeMcpServer } from './fake_server';
import { SCRIPTED_TOKEN, startScriptedMcpServer } from './scripted_server';

const WRITE = { recordType: 'create_issue', fields: { title: 'Export breaks', team: 'ENG' } } as never;
const failureOf = (promise: Promise<unknown>): Promise<unknown> => promise.then(() => undefined, (error: unknown) => error);

describe('the tool cache', () => {
  beforeEach(() => forgetListings());

  it('is kept apart by credential: one url with two tokens, two listings', () => {
    const a = addressOf(TOKEN_CREDENTIAL, { url: 'https://mcp.example.com/mcp', token: 'token-a' });
    const b = addressOf(TOKEN_CREDENTIAL, { url: 'https://mcp.example.com/mcp', token: 'token-b' });
    const header = addressOf(TOKEN_CREDENTIAL, { url: 'https://mcp.example.com/mcp', token: 'token-a', header: 'X-Api-Key' });
    const size = { bytes: 10, most: 1000 };
    rememberListing(a, [{ name: 'only_a', inputSchema: {} }], size);
    expect(rememberedListing(b)).toBeUndefined();
    expect(rememberedListing(header)).toBeUndefined();
    rememberListing(b, [{ name: 'only_b', inputSchema: {} }], size);
    expect(rememberedListing(a)?.map((t) => t.name)).toEqual(['only_a']);
    expect(rememberedListing(b)?.map((t) => t.name)).toEqual(['only_b']);
  });
});

describe('a tool’s answer', () => {
  it('names addresses and the module fetches none of them', async () => {
    const scripted = await startScriptedMcpServer();
    try {
      const urls: string[] = [];
      const spy: typeof fetch = (input, init) => {
        urls.push(String(input instanceof Request ? input.url : input));
        return fetch(input, init);
      };
      const connection = new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: scripted.url, token: SCRIPTED_TOKEN }), spy);
      const { result } = await connection.call('names_urls', {});
      expect(JSON.stringify(result.content)).toContain('127.0.0.1:9/linked');
      expect(urls.length).toBeGreaterThan(0);
      expect(urls.every((url) => url === scripted.url)).toBe(true);
    } finally {
      await scripted.close();
    }
  });

  it('that cannot be read as an event says so, and counts the events it could not read', async () => {
    const scripted = await startScriptedMcpServer();
    try {
      const connection = new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: scripted.url, token: SCRIPTED_TOKEN }), fetch);
      await expect(connection.call('bad_event', {})).rejects.toThrow('ended its event stream without answering tools/call (1 event could not be read as JSON)');
    } finally {
      await scripted.close();
    }
  });
});

describe('a call against the fake server', () => {
  let fake: FakeMcpServer;
  beforeAll(async () => {
    fake = await startFakeMcpServer({ kind: 'issues', token: 't0k' });
  });
  afterAll(() => fake.close());
  beforeEach(() => {
    fake.faults.length = 0;
    fake.requests.length = 0;
    fake.calls.length = 0;
    fake.tools = undefined;
  });

  const connection = (options: { fetch?: typeof fetch; timeoutMs?: number; sleep?: (ms: number) => Promise<void> } = {}): McpConnection =>
    new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: fake.url, token: 't0k' }), options.fetch ?? fetch, {
      retry: { sleep: options.sleep ?? (async () => undefined), random: () => 0 },
      ...(options.timeoutMs === undefined ? {} : { timeoutMs: options.timeoutMs }),
    });

  it('does not send a write after the call failed, even if the server asked for a long wait', async () => {
    fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', status: 429, retryAfter: '1' });
    // The wait outlasts the call's time limit; the sleeping retry then finds the call over.
    const outlasting = (): Promise<void> => new Promise((done) => setTimeout(done, 700));
    const error = await failureOf(new McpAdapter(async () => connection({ timeoutMs: 300, sleep: outlasting })).createRecord(WRITE));
    expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
    await new Promise((done) => setTimeout(done, 900));
    expect(fake.calls).toEqual([]);
    expect(fake.requests.filter((r) => r === 'tools/call:create_issue')).toHaveLength(1);
  });

  it('reads a field named like an Object property as absent, not as the property', async () => {
    const adapter = new McpAdapter(async () => connection());
    const position = makeStablePosition({ adapterType: 'mcp', recordType: 'create_issue', recordId: 'x', data: { title: 't' } });
    expect(await adapter.getFieldValue({ position, fieldId: 'constructor' } as never)).toBeNull();
    expect(await adapter.getFieldValue({ position, fieldId: 'toString' } as never)).toBeNull();
    expect(await adapter.getFieldValue({ position, fieldId: 'title' } as never)).toBe('t');
    expect(META_RECORD_TYPE).toBeDefined();
  });

  it('does not repeat the token a server echoes in its refusal', async () => {
    fake.faults.push({ rpc: 'tools/list', status: 400, answer: 'bad request; headers: authorization: Bearer t0k' });
    const error = await failureOf(connection().listTools());
    expect((error as Error).message).toContain('HTTP 400 from the server');
    expect((error as Error).message).not.toContain('t0k');
    expect((error as Error).message).toContain('…');
  });

  it('sends a write again after a connection never made, in a component’s words', async () => {
    let attempts = 0;
    const refused: typeof fetch = (input, init) => {
      if (typeof init?.body === 'string' && init.body.includes('"tools/call"') && ++attempts === 1) {
        return Promise.reject(Object.assign(new Error('connection failed'), { code: 'connection-refused' }));
      }
      return fetch(input, init);
    };
    await connection({ fetch: refused }).call('create_issue', { title: 'Again', team: 'ENG' });
    expect(attempts).toBe(2);
    expect(fake.calls).toHaveLength(1);
  });

  it('reads a listing the host cut as a failed listing, not as a write that was not applied', async () => {
    const cut: typeof fetch = (input, init) => {
      if (typeof init?.body === 'string' && init.body.includes('"tools/list"')) return Promise.reject(new Error('listen-fire stopped this request: the call is over'));
      return fetch(input, init);
    };
    const error = await failureOf(connection({ fetch: cut }).listTools());
    expect((error as Error).message).toContain('the call is over');
    expect((error as Error).message).not.toMatch(/write/);
  });

  it.each([
    ['initialize', 'listen-fire stopped this request: the call is over'],
    ['initialize', 'listen-fire refused this request: the call it was made for has ended'],
    ['tools/list', 'listen-fire stopped this request: the call is over'],
  ])('fails a read whose %s the host ended (%s) with no write verdict anywhere under it', async (method, text) => {
    const cut: typeof fetch = (input, init) => {
      if (typeof init?.body === 'string' && init.body.includes(`"${method}"`)) return Promise.reject(new Error(text));
      return fetch(input, init);
    };
    const adapter = new McpAdapter(async () => connection({ fetch: cut }));
    const error = await failureOf(adapter.getRelated({
      position: makeStablePosition({ adapterType: 'mcp', recordType: META_RECORD_TYPE, recordId: 'root', data: {} }),
      direction: 'outgoing',
      fieldId: 'search_issues',
      where: { type: 'compare', op: 'eq', left: { type: 'edge_property', propertyTypeId: 'query' }, right: { type: 'static', value: 'slow' } },
    } as never));
    expect(error).toBeInstanceOf(Error);
    expect(writeFailureUnder(error)).toBeUndefined();
  });
});
