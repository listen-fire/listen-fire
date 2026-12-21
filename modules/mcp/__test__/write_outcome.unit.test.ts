// What a failed tool call is reported as. A call to a tool that changes things
// is "may have applied" the moment its request may have reached the server (a
// 5xx, a cut or dropped answer, a wait that ran out, an answer too large or
// not JSON), and "not applied" only when it provably did not: no connection,
// the host's refusal, a 4xx, the server's protocol refusal. A read keeps a plain error.

import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import { McpAdapter } from '../adapter';
import * as tools from '../tools';
import { McpConnection, TOKEN_CREDENTIAL, addressOf } from '../client';
import { writeOutcomeOf } from '../write_failure';
import { startFakeMcpServer, type FakeMcpServer } from './fake_server';
import { SCRIPTED_TOKEN, startScriptedMcpServer } from './scripted_server';

const WRITE = { recordType: 'create_issue', fields: { title: 'Export breaks', team: 'ENG' } } as never;

describe('a failed call to a tool that changes things', () => {
  let fake: FakeMcpServer;
  beforeAll(async () => {
    fake = await startFakeMcpServer({ kind: 'issues', token: 't0k' });
  });
  afterAll(() => fake.close());
  beforeEach(() => {
    fake.faults.length = 0;
    fake.requests.length = 0;
    fake.calls.length = 0;
  });

  const adapter = (options: { fetch?: typeof fetch; url?: string; token?: string; timeoutMs?: number; maxAnswerBytes?: number } = {}): McpAdapter =>
    new McpAdapter(
      async () =>
        new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: options.url ?? fake.url, token: options.token ?? 't0k' }), options.fetch ?? fetch, {
          retry: { sleep: async () => undefined, random: () => 0 },
          ...(options.timeoutMs === undefined ? {} : { timeoutMs: options.timeoutMs }),
          ...(options.maxAnswerBytes === undefined ? {} : { maxAnswerBytes: options.maxAnswerBytes }),
        }),
    );
  const failureOf = (promise: Promise<unknown>): Promise<unknown> => promise.then(() => undefined, (error: unknown) => error);

  it.each([
    ['a 500 after the server acted', { status: 500, afterActing: true as const }],
    ['a dropped connection after the server acted', { drop: true as const, afterActing: true as const }],
    ['an answer cut off mid body', { cut: true as const, afterActing: true as const }],
    ['an answer that is not JSON', { body: 'it worked, honest', afterActing: true as const }],
    ['an answer to another request', { body: '{"jsonrpc":"2.0","id":99,"result":{}}', afterActing: true as const }],
    ['a 408 request timeout', { status: 408 }],
  ])('%s may have applied', async (_name, fault) => {
    fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', ...fault });
    const error = await failureOf(adapter().createRecord(WRITE));
    expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
    expect((error as Error).message).toContain('the write may have been applied');
  });

  it.each([
    ['a 501', { status: 501 }],
    ['a 502', { status: 502 }],
    ['an event stream cut before the answer', { streamCut: true as const, afterActing: true as const }],
    ['a JSON-RPC -32603 (internal error) after the tool ran', { body: '{"jsonrpc":"2.0","id":3,"error":{"code":-32603,"message":"internal error"}}', afterActing: true as const }],
    ['a JSON-RPC error of a code of the server\'s own', { body: '{"jsonrpc":"2.0","id":3,"error":{"code":-32000,"message":"tool crashed"}}', afterActing: true as const }],
  ])('%s may have applied, sent once', async (_name, fault) => {
    fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', ...fault });
    expect(await failureOf(adapter().createRecord(WRITE))).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(fake.requests.filter((r) => r === 'tools/call:create_issue')).toHaveLength(1);
  });

  it.each([
    ['-32700 (parse error)', -32700],
    ['-32600 (invalid request)', -32600],
    ['-32601 (method not found)', -32601],
  ])('a JSON-RPC %s was not applied', async (_name, code) => {
    fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', body: `{"jsonrpc":"2.0","id":3,"error":{"code":${code},"message":"refused"}}` });
    expect(await failureOf(adapter().createRecord(WRITE))).toBeInstanceOf(WriteNotAppliedError);
  });

  it('a 429, then a 500 on the attempt sent again, may have applied: two requests carried the call', async () => {
    fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', status: 429, retryAfter: '1' }, { rpc: 'tools/call', tool: 'create_issue', status: 500 });
    expect(await failureOf(adapter().createRecord(WRITE))).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(fake.requests.filter((r) => r === 'tools/call:create_issue')).toHaveLength(2);
  });

  it.each([
    ['initialize answered 500 every time', 'initialize'],
    ['the tool list read failing before the call', 'tools/list'],
  ])('%s was not applied: the call was never sent', async (_name, rpc) => {
    fake.faults.push({ rpc, status: 500, times: 10 });
    expect(await failureOf(adapter().createRecord(WRITE))).toBeInstanceOf(WriteNotAppliedError);
    expect(fake.requests.filter((r) => r === 'tools/call:create_issue')).toHaveLength(0);
  });

  it('a wait that ran out may have applied', async () => {
    fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', hang: true, afterActing: true });
    const error = await failureOf(adapter({ timeoutMs: 300 }).createRecord(WRITE));
    expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
    expect((error as Error).message).toMatch(/did not answer tools\/call within 300 ms/);
  });

  it('an answer over answer_bytes may have applied, naming the setting', async () => {
    const error = await failureOf(adapter({ maxAnswerBytes: 1024 }).createRecord({ recordType: 'create_issue', fields: { title: 'x'.repeat(3000), team: 'ENG' } } as never));
    expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
    expect((error as Error).message).toContain('raise the setting answer_bytes');
    expect(fake.calls).toHaveLength(1);
  });

  it('a 503 asking for a wait, never answered otherwise, may have applied', async () => {
    fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', status: 503, retryAfter: '1', times: 10 });
    const error = await failureOf(adapter().createRecord(WRITE));
    expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
  });

  it('the host cutting the request mid call may have applied', async () => {
    const cut: typeof fetch = (input, init) => {
      if (typeof init?.body === 'string' && init.body.includes('"tools/call"')) return Promise.reject(new Error('listen-fire stopped this request: the call is over'));
      return fetch(input, init);
    };
    expect(await failureOf(adapter({ fetch: cut }).createRecord(WRITE))).toBeInstanceOf(WriteMayHaveAppliedError);
  });

  it('the host refusing the request before sending it was not applied', async () => {
    const refused: typeof fetch = (input, init) => {
      if (typeof init?.body === 'string' && init.body.includes('"tools/call"')) return Promise.reject(new Error('listen-fire refused this request: not a public address'));
      return fetch(input, init);
    };
    expect(await failureOf(adapter({ fetch: refused }).createRecord(WRITE))).toBeInstanceOf(WriteNotAppliedError);
  });

  // A fetch that lets everything through but the tools/call, which it answers as `onCall` says, and counts.
  const callsMeeting = (onCall: (sent: number) => Response | Error): { fetch: typeof fetch; sent: () => number } => {
    let sent = 0;
    const stub: typeof fetch = (input, init) => {
      if (typeof init?.body === 'string' && init.body.includes('"tools/call"')) {
        sent++;
        const met = onCall(sent);
        return met instanceof Error ? Promise.reject(met) : Promise.resolve(met);
      }
      return fetch(input, init);
    };
    return { fetch: stub, sent: () => sent };
  };
  const coded = (code: string, message: string): Error => Object.assign(new Error(message), { code });

  it('a connection never made on the call itself, on every attempt, was not applied: sent four times', async () => {
    const refusing = callsMeeting(() => coded('ECONNREFUSED', 'connect ECONNREFUSED'));
    expect(await failureOf(adapter({ fetch: refusing.fetch }).createRecord(WRITE))).toBeInstanceOf(WriteNotAppliedError);
    expect(refusing.sent()).toBe(4);
  });

  it.each([
    ['the host refusing the address by policy', 'LF_POLICY_REFUSAL', 'not a public address'],
    ['the host holding the request at its limits', 'LF_LIMIT_REACHED', 'no place opened'],
  ])('%s, sent once, was not applied', async (_name, code, message) => {
    const refusing = callsMeeting(() => coded(code, message));
    expect(await failureOf(adapter({ fetch: refusing.fetch }).createRecord(WRITE))).toBeInstanceOf(WriteNotAppliedError);
    expect(refusing.sent()).toBe(1);
  });

  it.each([
    ['cutting the resend in flight', 'listen-fire stopped this request: the call is over', WriteMayHaveAppliedError],
    ['refusing the resend unsent', 'listen-fire refused this request: the call ended', WriteNotAppliedError],
  ])('a 429, then the host %s, sent twice', async (_name, said, reported) => {
    const meeting = callsMeeting((sent) => (sent === 1 ? new Response('slow down', { status: 429, headers: { 'retry-after': '1' } }) : new Error(said)));
    expect(await failureOf(adapter({ fetch: meeting.fetch }).createRecord(WRITE))).toBeInstanceOf(reported);
    expect(meeting.sent()).toBe(2);
  });

  it('a redirect loop on a write may have applied: sent once per hop, six times', async () => {
    fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', status: 307, location: fake.url, times: 20 });
    expect(await failureOf(adapter().createRecord(WRITE))).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(fake.requests.filter((r) => r === 'tools/call:create_issue')).toHaveLength(6);
  });

  it.each([
    ['a 401', 401],
    ['a 404', 404],
    ['a 422', 422],
  ])('%s was not applied', async (_name, status) => {
    fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', status });
    const error = await failureOf(adapter().createRecord(WRITE));
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect(error).not.toBeInstanceOf(WriteMayHaveAppliedError);
    expect(fake.calls).toHaveLength(0);
  });

  it.each([301, 302, 303, 300, 304])('a %i that was not followed may have applied: the server may have handled the post first', async (status) => {
    fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', status });
    expect(await failureOf(adapter().createRecord(WRITE))).toBeInstanceOf(WriteMayHaveAppliedError);
  });

  it.each([307, 308])('a %i that was not followed was not applied: the server did not process it', async (status) => {
    fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', status });
    expect(await failureOf(adapter().createRecord(WRITE))).toBeInstanceOf(WriteNotAppliedError);
  });

  it('a 429, then a 503 on the one attempt sent again, may have applied: two requests carried the call', async () => {
    fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', status: 429, retryAfter: '1' }, { rpc: 'tools/call', tool: 'create_issue', status: 503, retryAfter: '1' });
    expect(await failureOf(adapter().createRecord(WRITE))).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(fake.requests.filter((r) => r === 'tools/call:create_issue')).toHaveLength(2);
  });

  it('a 429 that never cleared was not applied', async () => {
    fake.faults.push({ rpc: 'tools/call', tool: 'create_issue', status: 429, retryAfter: '1', times: 10 });
    expect(await failureOf(adapter().createRecord(WRITE))).toBeInstanceOf(WriteNotAppliedError);
  });

  it('a refused credential at the start was not applied', async () => {
    const error = await failureOf(adapter({ token: 'wrong' }).createRecord(WRITE));
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect((error as Error).message).toContain('refused the credential (HTTP 401)');
  });

  it('a credential that holds no usable url was not applied: nothing was sent', async () => {
    const write = new McpAdapter(async () => new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: '', token: 't0k' }), fetch)).createRecord(WRITE);
    const error = await failureOf(write);
    expect(error).toBeInstanceOf(WriteNotAppliedError);
    expect((error as Error).message).toContain('the credential holds no server url');
  });

  it('a connection never made was not applied', async () => {
    const gone = await startFakeMcpServer({ kind: 'issues', token: 't0k' });
    const url = gone.url;
    await gone.close();
    expect(await failureOf(adapter({ url }).createRecord(WRITE))).toBeInstanceOf(WriteNotAppliedError);
  });

  it('the server answering with a protocol error was not applied', async () => {
    const scripted = await startScriptedMcpServer();
    try {
      const error = await failureOf(adapter({ url: scripted.url, token: SCRIPTED_TOKEN }).createRecord({ recordType: 'rpc_error', fields: {} } as never));
      expect(error).toBeInstanceOf(WriteNotAppliedError);
      expect((error as Error).message).toContain('bad arguments from rpc_error');
    } finally {
      await scripted.close();
    }
  });

  it('the server saying the tool failed (isError) stays its own refusal, a plain error', async () => {
    const error = await failureOf(adapter().createRecord({ recordType: 'create_issue', fields: { title: 'fail', team: 'ENG' } } as never));
    expect(error).not.toBeInstanceOf(WriteMayHaveAppliedError);
    expect(error).not.toBeInstanceOf(WriteNotAppliedError);
  });

  it('a failure after the server answered, while the answer is made into the record, may have applied, and the write is not sent again', async () => {
    const made = jest.spyOn(tools, 'createdRecordId').mockImplementation(() => {
      throw new RangeError('hand made failure');
    });
    try {
      const error = await failureOf(adapter().createRecord(WRITE));
      expect(error).toBeInstanceOf(WriteMayHaveAppliedError);
      expect((error as Error).message).toContain('create_issue');
      expect((error as Error).message).toContain('hand made failure');
      expect((error as Error).message).toContain('the write may have been applied');
      expect(fake.calls.filter((call) => call.tool === 'create_issue')).toHaveLength(1);
    } finally {
      made.mockRestore();
    }
  });

  it('a read tool that fails keeps a plain error, whatever failed', async () => {
    fake.faults.push({ rpc: 'tools/call', tool: 'search_issues', status: 500, times: 10 });
    const connection = new McpConnection(addressOf(TOKEN_CREDENTIAL, { url: fake.url, token: 't0k' }), fetch, { retry: { sleep: async () => undefined } });
    const error = await failureOf(connection.call('search_issues', { query: 'slow' }));
    expect(error).toBeInstanceOf(Error);
    expect(error).not.toBeInstanceOf(WriteMayHaveAppliedError);
    expect(error).not.toBeInstanceOf(WriteNotAppliedError);
  });
});

describe('what a failed write is reported as, once an attempt may have reached the work', () => {
  it.each([
    ['the kit saying not applied (the host refused a later attempt)', new WriteNotAppliedError('POST /mcp: listen-fire refused this request: the call ended; the write was not applied')],
    ['a 4xx on a later attempt', new Error('HTTP 400 from the server')],
    ['a connection never made on a later attempt', Object.assign(new Error('connect ECONNREFUSED'), { code: 'ECONNREFUSED' })],
  ])('%s may have applied', (_name, error) => {
    expect(writeOutcomeOf(error, { reach: 'may have reached' })).toBe('may_have_applied');
  });

  it('the kit saying not applied, when no attempt reached the work, was not applied', () => {
    expect(writeOutcomeOf(new WriteNotAppliedError('refused; the write was not applied'), { reach: 'not processed' })).toBe('not_applied');
  });
});
