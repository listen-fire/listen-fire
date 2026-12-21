// The server's tool list changed after the program was checked. A call is
// compared with the tool as the server lists it for that very call (names and
// required arguments only, never values), and fails by name before anything
// is sent when the tool is gone, a required argument is not sent, or an
// argument is no longer the tool's.

import { META_RECORD_TYPE, makeStablePosition } from 'engine-contracts';
import type { Expression } from 'engine-contracts/expression/expression';
import type { Tool } from '@modelcontextprotocol/sdk/types.js';
import { WriteNotAppliedError } from 'module-kit/write_outcome';

import { McpAdapter } from '../adapter';
import { McpConnection, TOKEN_CREDENTIAL, addressOf } from '../client';
import { startFakeMcpServer, type FakeMcpServer } from './fake_server';

const ROOT = makeStablePosition({ adapterType: 'mcp', recordType: META_RECORD_TYPE, recordId: 'root', data: {} });
const WRITE = { recordType: 'create_issue', fields: { title: 'Export breaks', team: 'ENG' } } as never;

const createIssue = (properties: Record<string, object>, required: string[]): Tool => ({
  name: 'create_issue',
  inputSchema: { type: 'object', properties, required },
});

describe('a tool list that changed since the program was checked', () => {
  let fake: FakeMcpServer;
  beforeAll(async () => {
    fake = await startFakeMcpServer({ kind: 'issues', token: 't0k' });
  });
  afterAll(() => fake.close());
  beforeEach(() => {
    fake.tools = undefined;
    fake.requests.length = 0;
    fake.calls.length = 0;
  });

  const adapter = (): McpAdapter => new McpAdapter(async () => new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: fake.url, token: 't0k' }), fetch));
  /** `check`: the program is checked against the tools as they are now. */
  const checked = async (a: McpAdapter): Promise<void> => void (await a.describe('create_issue'));
  const failureOf = (promise: Promise<unknown>): Promise<unknown> => promise.then(() => undefined, (error: unknown) => error);

  it('a tool that is gone fails by name, before anything is sent, as not applied', async () => {
    const a = adapter();
    await checked(a);
    fake.tools = [];
    const error = await failureOf(a.createRecord(WRITE));
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect((error as Error).message).toContain('no longer has a tool "create_issue"');
    expect((error as Error).message).toContain('changed since the program was checked; run listen-fire check again');
    expect(fake.calls).toEqual([]);
  });

  it('a required argument the program does not send fails by name', async () => {
    const a = adapter();
    await checked(a);
    fake.tools = [createIssue({ title: {}, team: {}, severity: {} }, ['title', 'team', 'severity'])];
    const error = await failureOf(a.createRecord(WRITE));
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect((error as Error).message).toContain('the tool "create_issue" changed since the program was checked (it now requires "severity"); run listen-fire check again');
    expect(fake.calls).toEqual([]);
  });

  it('an argument the tool no longer has fails by name, even though the server would have ignored it', async () => {
    const a = adapter();
    await checked(a);
    fake.tools = [createIssue({ title: {}, team_id: {} }, ['title'])];
    const error = await failureOf(a.createRecord(WRITE));
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect((error as Error).message).toContain('(it has no argument "team")');
    expect(fake.calls).toEqual([]);
  });

  it('a read whose pinned argument is gone fails by name too', async () => {
    const a = adapter();
    const where: Expression = { type: 'compare', op: 'eq', left: { type: 'edge_property', propertyTypeId: 'query' }, right: { type: 'static', value: 'slow' } };
    await a.describe('search_issues');
    fake.tools = [{ name: 'search_issues', inputSchema: { type: 'object', properties: { text: {} } }, annotations: { readOnlyHint: true } }];
    await expect(a.getRelated({ position: ROOT, fieldId: 'search_issues', direction: 'outgoing', where } as never)).rejects.toThrow('it has no argument "query"');
    expect(fake.calls).toEqual([]);
  });

  it('a tool that is read only now is refused as a write', async () => {
    const a = adapter();
    await checked(a);
    fake.tools = [{ ...createIssue({ title: {}, team: {} }, ['title', 'team']), annotations: { readOnlyHint: true } }];
    expect(await failureOf(a.createRecord(WRITE))).toBeInstanceOf(WriteNotAppliedError);
    expect(fake.calls).toEqual([]);
  });

  it('the listing is the server’s now, not the one kept from the check', async () => {
    const a = adapter();
    await checked(a);
    // Same names and requirements as the check: nothing to refuse, and the call goes.
    await a.createRecord(WRITE);
    expect(fake.calls).toEqual([{ tool: 'create_issue', args: { title: 'Export breaks', team: 'ENG' } }]);
  });

  it('costs one tools/list in the call’s own session, and no second session', async () => {
    await adapter().createRecord(WRITE);
    expect(fake.requests).toEqual(['initialize', 'notifications/initialized', 'tools/list', 'tools/call:create_issue']);
  });
});
