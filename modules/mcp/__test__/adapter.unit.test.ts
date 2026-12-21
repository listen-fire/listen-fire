// The adapter against a fake server built with the reference SDK: the tool
// list as types, a write as a call, a read with its WHERE's pins as arguments,
// a refused call, a refused credential, and a token sent under a header the
// credential names.

import { META_RECORD_TYPE, makeStablePosition } from 'engine-contracts';
import type { Expression } from 'engine-contracts/expression/expression';

import { WriteNotAppliedError } from 'module-kit/write_outcome';

import { McpAdapter } from '../adapter';
import { McpConnection, TOKEN_CREDENTIAL, addressOf } from '../client';
import { startFakeMcpServer, type FakeMcpServer } from './fake_server';

const ROOT = makeStablePosition({ adapterType: 'mcp', recordType: META_RECORD_TYPE, recordId: 'root', data: {} });

function adapterFor(fields: Record<string, string>): McpAdapter {
  return new McpAdapter(async () => new McpConnection(addressOf(TOKEN_CREDENTIAL, fields), fetch));
}

describe('the MCP adapter against a fake server', () => {
  let fake: FakeMcpServer;
  beforeAll(async () => {
    fake = await startFakeMcpServer({ kind: 'issues', token: 't0k' });
  });
  afterAll(() => fake.close());

  const adapter = (): McpAdapter => adapterFor({ url: fake.url, token: 't0k' });

  it('lists the tools as types, writes and reads', async () => {
    expect(await adapter().listEntryPoints()).toEqual([
      { typeId: 'search_issues', displayName: 'search_issues', writable: false, readable: true, description: 'Issues whose title contains the query.' },
      { typeId: 'create_issue', displayName: 'create_issue', writable: true, readable: false, description: 'Files an issue.' },
    ]);
    const create = await adapter().describe('create_issue');
    expect(create?.fields.map((f) => `${f.fieldId}:${f.kind}${f.required ? '!' : ''}`)).toEqual(['title:string!', 'team:enum!', 'priority:number', 'text:string', 'content:json']);
    expect(await adapter().describe('nothing')).toBeNull();
  });

  it('writes: one call with the fields, its text read back', async () => {
    const written = await adapter().createRecord({ recordType: 'create_issue', fields: { title: 'Export breaks', team: 'ENG', priority: null } } as never);
    expect(written.data).toMatchObject({ text: 'created ENG-2: Export breaks' });
    expect(fake.calls.at(-1)).toEqual({ tool: 'create_issue', args: { title: 'Export breaks', team: 'ENG' } });
  });

  it('gives a created record the same id whenever the server answers the same', async () => {
    // Fresh servers, since the fake numbers its issues and an earlier test has made some on the shared one.
    const [one, two] = await Promise.all([startFakeMcpServer({ kind: 'issues', token: 't0k' }), startFakeMcpServer({ kind: 'issues', token: 't0k' })]);
    try {
      const fields = { title: 'Same issue', team: 'ENG' };
      const first = await adapterFor({ url: one.url, token: 't0k' }).createRecord({ recordType: 'create_issue', fields } as never);
      const second = await adapterFor({ url: two.url, token: 't0k' }).createRecord({ recordType: 'create_issue', fields } as never);
      expect(second.externalId).toBe(first.externalId);
    } finally {
      await Promise.all([one.close(), two.close()]);
    }
  });

  it('reads: the WHERE pins are the arguments, copied onto the one record answered', async () => {
    const where: Expression = { type: 'compare', op: 'eq', left: { type: 'edge_property', propertyTypeId: 'query' }, right: { type: 'static', value: 'slow' } };
    const [record, ...rest] = await adapter().getRelated({ position: ROOT, fieldId: 'search_issues', direction: 'outgoing', where } as never);
    expect(rest).toEqual([]);
    expect(record?.position.identity).toMatchObject({ data: { query: 'slow', count: 1, titles: ['Login page is slow'], text: '1 issue(s)' } });
  });

  it('refuses a read missing a required argument, naming it', async () => {
    await expect(adapter().getRelated({ position: ROOT, fieldId: 'search_issues', direction: 'outgoing' } as never)).rejects.toThrow(
      'search_issues needs "query": pin it in the read\'s WHERE with ==',
    );
  });

  it('fails a refused call with the server’s text', async () => {
    await expect(adapter().createRecord({ recordType: 'create_issue', fields: { title: 'fail', team: 'OPS' } } as never)).rejects.toThrow(
      'create_issue: team OPS does not take issues titled "fail"',
    );
  });

  it('names the module in a write the server refused the credential for, as in a read', async () => {
    const error = await adapterFor({ url: fake.url, token: 'wrong' })
      .createRecord({ recordType: 'create_issue', fields: { title: 'x', team: 'ENG' } } as never)
      .then(() => undefined, (failed: unknown) => failed);
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect((error as Error).message).toContain('Reconnect the @lf/mcp credential.');
  });

  it('says the server refused the credential', async () => {
    await expect(adapterFor({ url: fake.url, token: 'wrong' }).listEntryPoints()).rejects.toThrow(`MCP server ${new URL(fake.url).origin} refused the credential (HTTP 401). Reconnect the @lf/mcp credential.`);
  });

  it('sends the token under the header the credential names', async () => {
    const keyed = await startFakeMcpServer({ kind: 'crm', token: 'k3y', header: 'X-Api-Key' });
    try {
      const types = await adapterFor({ url: keyed.url, token: 'k3y', header: 'X-Api-Key' }).listEntryPoints();
      expect(types.map((t) => t.typeId)).toEqual(['find_customer', 'add_note']);
      expect(keyed.presented.every((p) => p === 'k3y')).toBe(true);
    } finally {
      await keyed.close();
    }
  });

  it('sends every request through the fetch the host hands the call', async () => {
    const seen: string[] = [];
    const hostFetch: typeof fetch = (input, init) => {
      seen.push(String(input instanceof Request ? input.url : input));
      return fetch(input, init);
    };
    const adapter = new McpAdapter(async () => new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: fake.url, token: 't0k' }), hostFetch));
    await adapter.listEntryPoints();
    expect(seen.length).toBeGreaterThan(0);
    expect(seen.every((url) => url === fake.url)).toBe(true);
  });

  it('refuses a credential with no server url, or one not over http', () => {
    expect(() => addressOf(TOKEN_CREDENTIAL, { token: 'x' })).toThrow('MCP: the credential holds no server url');
    expect(() => addressOf(TOKEN_CREDENTIAL, { url: 'stdio:./server', token: 'x' })).toThrow('over streamable HTTP only');
  });
});
