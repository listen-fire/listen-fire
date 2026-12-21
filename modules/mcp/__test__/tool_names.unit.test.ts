// A server names its tools, and a name becomes a type in the catalog and a
// word in printed text. An empty name, a name with a control character and a
// name over 128 characters (MCP's own recommended longest) are left out of the
// catalog with a warning; two tools of one name fail the listing, since a
// program could call the wrong one.

import type { Tool } from '@modelcontextprotocol/sdk/types.js';

import { McpAdapter } from '../adapter';
import { McpConnection, TOKEN_CREDENTIAL, addressOf } from '../client';
import { startFakeMcpServer, type FakeMcpServer } from './fake_server';

const tool = (name: string, readOnly = false): Tool => ({ name, inputSchema: { type: 'object', properties: {} }, ...(readOnly ? { annotations: { readOnlyHint: true } } : {}) });

describe('tool names', () => {
  let fake: FakeMcpServer;
  const warnings: string[] = [];
  beforeAll(async () => {
    fake = await startFakeMcpServer({ kind: 'issues', token: 't0k' });
  });
  afterAll(() => fake.close());
  beforeEach(() => {
    warnings.length = 0;
    fake.tools = undefined;
  });

  const adapter = (): McpAdapter =>
    new McpAdapter(async () => new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: fake.url, token: 't0k' }), fetch, { onWarn: (text) => warnings.push(text) }));

  it('leaves out an empty name, a name with a control character and a name past 128 characters, saying so', async () => {
    fake.tools = [tool('fine'), tool(''), tool('esc\u001b[2J'), tool('x'.repeat(129)), tool('y'.repeat(128))];
    const a = adapter();
    expect((await a.listEntryPoints()).map((t) => t.typeId)).toEqual(['fine', 'y'.repeat(128)]);
    expect(warnings).toHaveLength(1);
    expect(warnings[0]).toContain('left out 3 tools whose names cannot be used');
    expect(warnings[0]).toContain('"" (empty)');
    expect(warnings[0]).toContain('"esc\\u001b[2J" (has a control character)');
    expect(warnings[0]).toContain('(longer than 128 characters)');
    expect(warnings[0]).not.toContain('\u001b');
    expect(await a.describe('')).toBeNull();
  });

  it('prints DEL and the C1 controls escaped in the warning, as JSON leaves them raw', async () => {
    fake.tools = [tool('fine'), tool('csi\u009b2J'), tool('del\u007f')];
    await adapter().listEntryPoints();
    expect(warnings[0]).toContain('"csi\\u009b2J" (has a control character)');
    expect(warnings[0]).toContain('"del\\u007f" (has a control character)');
    expect(warnings[0]).not.toMatch(/[\u007f-\u009f]/);
  });

  it('fails the listing by name when two tools have one name', async () => {
    fake.tools = [tool('search', true), tool('other'), tool('search')];
    await expect(adapter().listEntryPoints()).rejects.toThrow('lists two tools named "search": a program could call the wrong one');
  });

  it('fails a call by name when two tools have one name, rather than taking the first', async () => {
    fake.tools = [tool('search', true), tool('search')];
    await expect(adapter().createRecord({ recordType: 'search', fields: {} } as never)).rejects.toThrow('lists two tools named "search"');
    expect(fake.calls).toEqual([]);
  });

  it('keeps no warning when every name is usable', async () => {
    await adapter().listEntryPoints();
    expect(warnings).toEqual([]);
  });
});
