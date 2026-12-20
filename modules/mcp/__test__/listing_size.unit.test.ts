// How much memory a server's tool list may use: one listing's total size is a
// setting (listing_bytes), read as pages arrive so a server that pages without
// end stops at the bound; and what is kept between calls is bounded by a total
// size (listing_cache_bytes), the oldest forgotten first.

import type { Tool } from '@modelcontextprotocol/sdk/types.js';

import { McpConnection, TOKEN_CREDENTIAL, addressOf } from '../client';
import { forgetListings, keptListingBytes, keptListingKeys } from '../listing_cache';
import { startFakeMcpServer, type FakeMcpServer } from './fake_server';

const fat = (name: string, chars: number): Tool => ({ name, description: 'd'.repeat(chars), inputSchema: { type: 'object', properties: {} } });

describe('the memory a tool list can use', () => {
  let fake: FakeMcpServer;
  beforeAll(async () => {
    fake = await startFakeMcpServer({ kind: 'issues', token: 't0k' });
  });
  afterAll(() => fake.close());
  beforeEach(() => {
    fake.tools = undefined;
    fake.pageSize = undefined;
    fake.requests.length = 0;
    forgetListings();
  });

  const connection = (options: { maxListingBytes?: number; maxKeptListingBytes?: number; at?: string } = {}): McpConnection =>
    new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: `${fake.url}${options.at ?? ''}`, token: 't0k' }), fetch, {
      ...(options.maxListingBytes === undefined ? {} : { maxListingBytes: options.maxListingBytes }),
      ...(options.maxKeptListingBytes === undefined ? {} : { maxKeptListingBytes: options.maxKeptListingBytes }),
    });

  it('fails a listing past listing_bytes by name, and stops asking for pages there', async () => {
    fake.tools = Array.from({ length: 10 }, (_, i) => fat(`t${i}`, 4000));
    fake.pageSize = 1;
    const error = await connection({ maxListingBytes: 9000 }).listTools().catch((e: unknown) => e);
    expect((error as Error).message).toContain('the server’s tool list is larger than the 9000 bytes one listing may hold (raise the setting listing_bytes)');
    expect(fake.requests.filter((r) => r === 'tools/list')).toHaveLength(3);
  });

  it('counts the pages of one listing together, not each alone', async () => {
    fake.tools = Array.from({ length: 4 }, (_, i) => fat(`t${i}`, 4000));
    fake.pageSize = 2;
    await expect(connection({ maxListingBytes: 12_000 }).listTools()).rejects.toThrow('raise the setting listing_bytes');
    expect(await connection({ maxListingBytes: 20_000 }).listTools()).toHaveLength(4);
  });

  it('applies to the listing a call makes too', async () => {
    fake.tools = [fat('a', 5000), fat('create_issue', 10)];
    fake.pageSize = 1;
    await expect(connection({ maxListingBytes: 4000 }).call('create_issue', {})).rejects.toThrow('raise the setting listing_bytes');
    expect(fake.calls).toEqual([]);
  });

  it('keeps at most listing_cache_bytes of listings, the oldest forgotten first', async () => {
    fake.tools = [fat('a', 3000)];
    await connection({ at: '?n=1' }).listTools();
    const one = keptListingBytes();
    expect(one).toBeGreaterThan(3000);
    const options = { maxKeptListingBytes: Math.floor(one * 1.5) };
    await connection({ ...options, at: '?n=1' }).listTools();
    await connection({ ...options, at: '?n=2' }).listTools();
    expect(keptListingKeys()).toHaveLength(1);
    expect(keptListingBytes()).toBeLessThanOrEqual(options.maxKeptListingBytes);
  });

  it('keeps no listing that is larger than the whole cache, and still answers', async () => {
    fake.tools = [fat('a', 3000)];
    const tools = await connection({ maxKeptListingBytes: 1024, at: '?n=3' }).listTools();
    expect(tools.map((t) => t.name)).toEqual(['a']);
    expect(keptListingKeys()).toEqual([]);
    expect(keptListingBytes()).toBe(0);
  });
});
