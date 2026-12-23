// A call made for a step of a run carries the run's budget; each model ask the
// module makes carries it less what the call's earlier asks cost, and the host's
// refusal past it ends the ask by a thrown error the call answers as `budget_spent`.

import { createServer } from 'node:http';

import { BUDGET_SPENT_CODE, PROTOCOL_VERSION, type HostModelRequestShape } from 'engine-contracts';
import type { Adapter } from 'module-runtime/adapter';
import { BASE_RUNTIME_CAPABILITIES } from 'engine-contracts';

import { answerEnvelope, type EnvelopeHost } from '../answer_envelope';
import type { ModuleSpend } from '../define';
import { defineModule } from '../define';
import { noCredential, refusingFiles, refusingKv } from '../in_process';
import { adapterInProcess } from '../in_process_adapter';
import { WriteMayHaveAppliedError } from '../write_outcome';
import { ModelBudgetSpentError, modelsAsking } from '../host_models';

const TEXT = "this run's cost budget is spent: the priced call was refused before it started";
const ASKED = { label: 'l', system: 's', userMessage: 'u' };
const quietLog = { debug: () => undefined, info: () => undefined, warn: () => undefined, error: () => undefined };

function answering(answers: unknown[]): { ask: (request: HostModelRequestShape) => Promise<unknown>; requests: HostModelRequestShape[] } {
  const requests: HostModelRequestShape[] = [];
  return {
    requests,
    ask: async (request) => {
      requests.push(request);
      return answers[Math.min(requests.length - 1, answers.length - 1)];
    },
  };
}

const OK = { text: 'ok', cost: [{ microdollars: 30, label: 'fake/model' }] };
const REFUSED = { error: { kind: 'budget', message: TEXT }, cost: [{ microdollars: 2, label: 'fake/model' }] };

function spending(): { spend: ModuleSpend; charged: unknown[] } {
  const charged: unknown[] = [];
  return { charged, spend: { charge: (line) => void charged.push(line) } };
}

test('each ask carries the call\'s budget less what its earlier asks cost', async () => {
  const { ask, requests } = answering([OK]);
  const { spend, charged } = spending();
  const models = modelsAsking(ask)(spend, { remainingMicrodollars: 100 });
  await models.chat(ASKED);
  await models.chat(ASKED);
  expect(requests.map((request) => request.budget)).toEqual([{ remainingMicrodollars: 100 }, { remainingMicrodollars: 70 }]);
  expect(charged).toHaveLength(2);

  const unbounded = answering([OK]);
  const uncapped = modelsAsking(unbounded.ask)(spending().spend, { remainingMicrodollars: null });
  await uncapped.chat(ASKED);
  await uncapped.chat(ASKED);
  expect(unbounded.requests.map((request) => request.budget)).toEqual([{ remainingMicrodollars: null }, { remainingMicrodollars: null }]);
});

test('an ask made with no budget carries none', async () => {
  const { ask, requests } = answering([OK]);
  await modelsAsking(ask)(spending().spend).chat(ASKED);
  expect(requests[0]).not.toHaveProperty('budget');
});

test('a budget refusal throws the door\'s text and charges what it spent', async () => {
  const { ask } = answering([REFUSED]);
  const { spend, charged } = spending();
  const error: unknown = await modelsAsking(ask)(spend, { remainingMicrodollars: 0 }).chat(ASKED).catch((e: unknown) => e);
  expect(error).toBeInstanceOf(ModelBudgetSpentError);
  expect(error).toMatchObject({ message: TEXT });
  expect(charged).toEqual([{ microdollars: 2, label: 'fake/model' }]);
});

function envelope(method: string, params: Record<string, unknown>, extra: Record<string, unknown> = {}) {
  return { protocolVersion: PROTOCOL_VERSION, cacheScopeId: 's', method, params, ...extra };
}

const pluginAsking = defineModule({
  kind: 'plugin',
  name: '@acme/asking',
  credentials: [],
  plugins: [],
  create: (ctx) => ({
    async invokePlugin() {
      await ctx.models.chat(ASKED);
      return { data: { value: 'x' } };
    },
  }),
});

function hostAsking(ask: (request: HostModelRequestShape) => Promise<unknown>): EnvelopeHost {
  return {
    fetch,
    log: quietLog,
    files: refusingFiles('no files'),
    kv: refusingKv('no kv'),
    models: (spend, call) => modelsAsking(ask)(spend, call.budget),
  };
}

test('an envelope\'s budget reaches the call, and a refusal that escapes answers budget_spent', async () => {
  const { ask, requests } = answering([REFUSED]);
  const sent = envelope('invokePlugin', { name: 'x', config: {}, extractedContext: {} }, { budget: { remainingMicrodollars: 0 } });
  const answer = await answerEnvelope(pluginAsking, { tenant: 't', envelope: sent }, hostAsking(ask));
  expect(requests[0].budget).toEqual({ remainingMicrodollars: 0 });
  expect(answer.body).toMatchObject({ ok: false, error: { code: BUDGET_SPENT_CODE, message: TEXT, retryable: false } });
});

async function withVendor<T>(use: (url: string) => Promise<T>): Promise<T> {
  const server = createServer((request, response) => {
    request.resume();
    request.on('end', () => response.end('{}'));
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const address = server.address();
  if (typeof address !== 'object' || address === null) throw new Error('the test server has no port');
  try {
    return await use(`http://127.0.0.1:${address.port}/`);
  } finally {
    await new Promise((resolve) => server.close(resolve));
  }
}

function writing(order: 'request first' | 'ask first' | 'request when told') {
  return defineModule({
    kind: 'adapter',
    name: '@lf/writing',
    manifest: { adapterType: 'writing', displayName: 'Writing', supportedTriggers: [], methods: [] },
    credentials: [],
    create: (ctx): Adapter => ({
      adapterType: 'writing',
      supportedTriggers: [],
      runtimeCapabilities: () => BASE_RUNTIME_CAPABILITIES,
      listEntryPoints: async () => [],
      describe: async () => null,
      resolveEntity: async () => ({ candidates: [] }),
      getFieldValue: async () => null,
      getRelated: async () => [],
      createRecord: async ({ fields }) => {
        if (order === 'request first' || (order === 'request when told' && fields['sends'] === true)) await (await ctx.fetch(String(ctx.config.baseUrlOverride))).text();
        await ctx.models.chat(ASKED);
        return { adapterType: 'writing', externalId: 'r', data: {} };
      },
      updateRecord: async () => {
        throw new Error('read-only');
      },
      deleteRecord: async () => {
        throw new Error('read-only');
      },
    }),
  });
}

test('after a request to the vendor, a write whose ask was refused answers write_may_have_applied', async () => {
  await withVendor(async (url) => {
    const sent = envelope('createRecord', { recordType: 'T', fields: {}, mutationContext: { source: {}, occurredAt: '2026-10-11T00:00:00.000Z' } }, { budget: { remainingMicrodollars: 0 } });
    const host = { ...hostAsking(answering([REFUSED]).ask), baseUrlOverride: url };
    const after = await answerEnvelope(writing('request first'), { tenant: 't', envelope: sent }, host);
    expect(after.body).toMatchObject({ ok: false, error: { code: 'write_may_have_applied', message: TEXT }, requests: 1 });
    const before = await answerEnvelope(writing('ask first'), { tenant: 't', envelope: sent }, host);
    expect(before.body).toMatchObject({ ok: false, error: { code: BUDGET_SPENT_CODE, message: TEXT }, requests: 0 });
  });
});

test('in process, the same decision: a write that sent a request and then had its ask refused throws as one that may have applied, counted for its own call', async () => {
  await withVendor(async (url) => {
    const inProcess = (order: 'request first' | 'ask first') => {
      const host = {
        tenant: 't',
        credential: noCredential('none'),
        fetch,
        log: quietLog,
        files: refusingFiles('no files'),
        kv: refusingKv('no kv'),
        models: modelsAsking(answering([REFUSED]).ask)(spending().spend, { remainingMicrodollars: 0 }),
        baseUrlOverride: url,
        validateResults: false,
      };
      return adapterInProcess(writing(order), host).adapter;
    };
    const input = { recordType: 'T', fields: {}, mutationContext: { source: { type: 'api' as const }, occurredAt: '2026-10-11T00:00:00.000Z' } };
    const after: unknown = await inProcess('request first').createRecord(input).catch((e: unknown) => e);
    expect(after).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(after).toMatchObject({ message: TEXT });
    const before: unknown = await inProcess('ask first').createRecord(input).catch((e: unknown) => e);
    expect(before).toBeInstanceOf(ModelBudgetSpentError);
    // One instance, two calls at once: each call's count is its own.
    const { adapter } = adapterInProcess(writing('request when told'), {
      tenant: 't',
      credential: noCredential('none'),
      fetch,
      log: quietLog,
      files: refusingFiles('no files'),
      kv: refusingKv('no kv'),
      models: modelsAsking(answering([REFUSED]).ask)(spending().spend, { remainingMicrodollars: 0 }),
      baseUrlOverride: url,
      validateResults: false,
    });
    const [sending, asking] = await Promise.all([
      adapter.createRecord({ ...input, fields: { sends: true } }).catch((e: unknown) => e),
      adapter.createRecord(input).catch((e: unknown) => e),
    ]);
    expect(sending).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(asking).toBeInstanceOf(ModelBudgetSpentError);
  });
});
