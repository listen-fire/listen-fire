// The role's answers, through the slot envelope rules the component answers by,
// against a fake Messages API: the request fields the host sends (E2's
// widened contract), the prices and cost lines of fixtures/cost_cases.json
// (the cases the built in client bills by), and no part of the key in any
// failure.

import { PROTOCOL_VERSION } from 'engine-contracts';
import { ModelsCallAnswer, ModelsPricesAnswer } from 'engine-contracts/slots';
import { answerSlotRequest } from 'module-runtime/module_wire/slot_answer';

import behaviour from '../../../modules/anthropic/behaviour.json';
import costCases from '../../../modules/anthropic/fixtures/cost_cases.json';
import pricing from '../../../modules/anthropic/prices.json';
import { BEHAVIOUR_BACKOFF } from '../anthropic';
import { MANIFEST, costMicrodollars, modelsAnswer, type Reaching } from '../models';
import { fakeAnthropic, streamOf, type Fake, type Scripted } from './fake_messages_api';

const fakes: Fake[] = [];
afterEach(async () => {
  await Promise.all(fakes.splice(0).map((fake) => fake.close()));
});

async function fake(script: Scripted[]): Promise<Fake> {
  const made = await fakeAnthropic(script);
  fakes.push(made);
  return made;
}

function reachingTo(url: string, more: Partial<Reaching> = {}): Reaching {
  return { fetch: (to, init) => fetch(to, init), baseUrl: url, backoff: BEHAVIOUR_BACKOFF, sleep: async () => undefined, requestTimeoutMs: 10_000, now: () => Date.now(), ...more };
}

async function ask(reaching: Reaching, method: string, params: Record<string, unknown>, settings: Record<string, unknown> = { api_key: 'test-key' }) {
  const answered = await answerSlotRequest(MANIFEST, modelsAnswer(() => reaching), { protocolVersion: PROTOCOL_VERSION, method, params, settings });
  expect(answered.status).toBe(200);
  return answered.body;
}

function resultOf(body: unknown): unknown {
  expect(body).toMatchObject({ ok: true });
  return typeof body === 'object' && body !== null ? Reflect.get(body, 'result') : undefined;
}

const call = { label: 'extract', system: 'sys', userMessage: 'hi', model: 'claude-sonnet-5', maxTokens: 100, maxContinuations: 5 };

test('the manifest names the role and its methods, and declares the key secret and eight requests at once for each key', async () => {
  const manifest = resultOf(await ask(reachingTo('http://127.0.0.1:9'), 'manifest', {}));
  expect(manifest).toMatchObject({ protocolVersion: 2, kind: 'core', slot: 'models', methods: ['models.call', 'models.prices'] });
  expect(manifest).toMatchObject({ settings: [{ name: 'api_key', secret: true }], limits: [{ scope: 'credential', concurrent: 8 }] });
  expect(behaviour.concurrentRequests).toBe(8);
});

test('models.prices publishes every name a call may write at its wire model\'s price, reaching no vendor', async () => {
  let asked = 0;
  const reaching = reachingTo('http://127.0.0.1:9', { fetch: async () => { asked += 1; throw new Error('no vendor'); } });
  const table = ModelsPricesAnswer.parse(resultOf(await ask(reaching, 'models.prices', {}))).prices;
  expect(table.sonnet).toEqual(pricing.prices['anthropic/claude-sonnet-5']);
  expect(table.opus).toEqual(pricing.prices['anthropic/claude-opus-4-7']);
  expect(table.haiku).toEqual(pricing.prices['anthropic/claude-haiku-4-5-20251001']);
  expect(table['claude-fable-5-1']).toEqual(pricing.prices['anthropic/claude-fable-5-1']);
  expect(Object.keys(table).sort()).toEqual(
    ['opus', 'opus5', 'haiku', 'sonnet', 'claude-fable-5-1', 'claude-opus-5', 'claude-opus-4-8', 'claude-opus-4-7', 'claude-opus-4-6', 'claude-sonnet-5', 'claude-haiku-4-5', 'claude-haiku-4-5-20251001'].sort(),
  );
  expect(asked).toBe(0);
});

describe('each cost case bills to the microdollar the built in client bills', () => {
  for (const { key, tokens, microdollars } of costCases.cases) {
    const [inputTokens, outputTokens, cacheReadTokens, cacheCreationTokens] = tokens;
    const counts = { inputTokens, outputTokens, cacheReadTokens, cacheCreationTokens };

    test(`${key} ${tokens.join(' ')}`, async () => {
      expect(costMicrodollars(key, counts) ?? null).toBe(microdollars);
      const model = key.replace(/^anthropic\//, '');
      const api = await fake([{ stream: streamOf([['text', 'ok']], 'end_turn', { input: inputTokens, output: outputTokens, cacheRead: cacheReadTokens, cacheCreation: cacheCreationTokens }) }]);
      const body = await ask(reachingTo(api.url), 'models.call', { ...call, model });
      if (microdollars === null) {
        expect(body).toMatchObject({ ok: false, error: { code: 'bad_request' } });
        expect(api.seen.length).toBe(0);
        return;
      }
      const answer = ModelsCallAnswer.parse(resultOf(body));
      expect(answer.cost).toEqual([{ label: `model:${model}`, microdollars }]);
      expect(answer.usage).toEqual(counts);
    });
  }
});

test('a tier name is sent as its wire model, and a call naming no model is sonnet', async () => {
  const api = await fake([{ stream: streamOf([['text', 'ok']], 'end_turn', { input: 1, output: 1 }) }]);
  await ask(reachingTo(api.url), 'models.call', { ...call, model: 'haiku' });
  const { model: _model, ...unnamed } = call;
  await ask(reachingTo(api.url), 'models.call', unnamed);
  expect(api.seen.map(({ body }) => (typeof body === 'object' && body !== null ? Reflect.get(body, 'model') : undefined))).toEqual(['claude-haiku-4-5-20251001', 'claude-sonnet-5']);
});

test('the blocks are sent with their cache marks rather than the user message, and maxTokens is the ceiling of each request', async () => {
  const api = await fake([{ stream: streamOf([['text', 'ok']], 'end_turn', { input: 1, output: 1 }) }]);
  await ask(reachingTo(api.url), 'models.call', { ...call, maxTokens: 321, userMessage: 'from the user message', blocks: [{ text: 'from ', cacheBreakpoint: true }, { text: 'the blocks' }] });
  expect(api.seen[0].body).toMatchObject({
    max_tokens: 321,
    messages: [{ role: 'user', content: [{ type: 'text', text: 'from ', cache_control: { type: 'ephemeral' } }, { type: 'text', text: 'the blocks' }] }],
  });
  expect(JSON.stringify(api.seen[0].body)).not.toContain('from the user message');
});

test('a reply still cut off after maxContinuations answers truncated, its continuations and what it spent', async () => {
  const api = await fake([{ stream: streamOf([['text', 'part']], 'max_tokens', { input: 10, output: 100 }) }]);
  const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', { ...call, maxContinuations: 2 })));
  expect(answer).toMatchObject({ text: 'partpartpart', truncated: true, continuations: 2, usage: { inputTokens: 30, outputTokens: 300 } });
  expect(answer.cost).toEqual([{ label: 'model:claude-sonnet-5', microdollars: costMicrodollars('anthropic/claude-sonnet-5', { inputTokens: 30, outputTokens: 300, cacheReadTokens: 0, cacheCreationTokens: 0 }) }]);
  expect(api.seen.length).toBe(3);

  const none = await fake([{ stream: streamOf([['text', 'part']], 'max_tokens', { input: 1, output: 100 }) }]);
  const once = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(none.url), 'models.call', { ...call, maxContinuations: 0 })));
  expect(once).toMatchObject({ truncated: true, continuations: 0 });
  expect(none.seen.length).toBe(1);
});

test('a continued reply says how many continuations, and a lowered effort what it was lowered to', async () => {
  const api = await fake([
    { stream: streamOf([['thinking', 'hmm']], 'max_tokens', { input: 1, output: 100 }) },
    { stream: streamOf([['text', 'a']], 'max_tokens', { input: 1, output: 100 }) },
    { stream: streamOf([['text', 'b']], 'end_turn', { input: 1, output: 1 }) },
  ]);
  const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', { ...call, effort: 'high' })));
  expect(answer).toMatchObject({ text: 'ab', continuations: 1, effortSteppedDown: { from: 'high', to: 'medium' } });
  expect(answer).not.toHaveProperty('truncated');
});

test('usage is always answered, with every count', async () => {
  const api = await fake([{ stream: streamOf([['text', 'ok']], 'end_turn', { input: 0, output: 0 }) }]);
  const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', call)));
  expect(answer.usage).toEqual({ inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0 });
  expect(answer).not.toHaveProperty('continuations');
});

test('a schema is asked for in words and the reply read as JSON', async () => {
  const api = await fake([{ stream: streamOf([['text', '```json\n{"a":1}\n```']], 'end_turn', { input: 1, output: 1 }) }]);
  const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', { ...call, schema: { type: 'object' } })));
  expect(answer.data).toEqual({ a: 1 });
  expect(api.seen[0].body).toMatchObject({ system: [{ text: 'sys\n\nAnswer with one JSON value matching this JSON schema, and nothing else:\n{"type":"object"}' }] });
});

test('a call with no key is refused before any request', async () => {
  const api = await fake([{ stream: streamOf([['text', 'ok']], 'end_turn', { input: 1, output: 1 }) }]);
  expect(await ask(reachingTo(api.url), 'models.call', call, {})).toMatchObject({ ok: false, error: { code: 'missing_setting' } });
  expect(await ask(reachingTo(api.url), 'models.call', call, { api_key: '' })).toMatchObject({ ok: false, error: { code: 'missing_setting' } });
  expect(await ask(reachingTo(api.url), 'models.call', call, { api_key: 7 })).toMatchObject({ ok: false, error: { code: 'bad_setting' } });
  expect(api.seen.length).toBe(0);
});

describe('no part of the key is in what any failure answers', () => {
  const key = 'sk-ant-madeup-7Qx9ZpL2vR4mN8kT';
  const parts = [key, 'madeup-7Qx9', '7Qx9ZpL2vR4mN8kT', 'ZpL2vR4m'];
  const echoing = (status: number, body: string, contentType = 'application/json'): Scripted => ({ status, body, contentType });
  const cases: Array<[string, Scripted[]]> = [
    ['a refusal whose raw body repeats the key', [echoing(401, `bad key x-api-key: ${key}`, 'text/plain')]],
    ['a refusal whose message repeats the key', [echoing(401, JSON.stringify({ type: 'error', error: { type: 'authentication_error', message: `invalid x-api-key ${key}` } }))]],
    ['a refusal whose top level message repeats the key', [echoing(403, JSON.stringify({ message: `forbidden for ${key}` }))]],
    ['a server error repeating the key, retried to the end', [echoing(500, `upstream saw x-api-key: ${key}`, 'text/html')]],
    ['an error event repeating the key', [{ stream: `event: message_start\ndata: {"type":"message_start","message":{}}\n\nevent: error\ndata: {"type":"error","error":{"type":"invalid_request_error","message":"key ${key}"}}\n\n` }]],
    ['an error event with no message', [{ stream: `event: error\ndata: {"type":"error","error":{"type":"invalid_request_error"},"echo":"${key}"}\n\n` }]],
    ['a stream event that is not JSON', [{ stream: `event: message_start\ndata: not json ${key}\n\n` }]],
    ['a JSON answer that is not JSON', [echoing(200, `{"echo": "${key}"`)]],
  ];
  for (const [name, script] of cases) {
    test(name, async () => {
      const api = await fake(script);
      const body = await ask(reachingTo(api.url), 'models.call', call, { api_key: key });
      expect(body).toMatchObject({ ok: false });
      const said = JSON.stringify(body);
      for (const part of parts) expect(said).not.toContain(part);
      expect(api.seen[0].headers['x-api-key']).toBe(key);
    });
  }

  test('a connection that fails, and one that hangs', async () => {
    for (const reaching of [
      reachingTo('http://127.0.0.1:9'),
      reachingTo('http://127.0.0.1:9', { requestTimeoutMs: 20, fetch: () => new Promise(() => undefined) }),
      reachingTo('http://127.0.0.1:9', { fetch: async () => { throw new Error(`refused, x-api-key: ${key}`); } }),
    ]) {
      const said = JSON.stringify(await ask(reaching, 'models.call', call, { api_key: key }));
      expect(said).toContain('"ok":false');
      for (const part of parts) expect(said).not.toContain(part);
    }
  });

  test('a request that is not the contract\'s', async () => {
    const said = JSON.stringify(await ask(reachingTo('http://127.0.0.1:9'), 'models.call', { label: 'x' }, { api_key: key }));
    expect(said).toContain('bad_request');
    for (const part of parts) expect(said).not.toContain(part);
  });
});
