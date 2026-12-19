// The role's answers, through the slot envelope rules the component answers by,
// against a fake Chat Completions API: the request fields the host sends (E2's
// widened contract), the prices and cost lines the shared client bills by
// (packages/anthropic/pricing.ts), the install's model settings, and no part of
// the key in any failure.

import { PROTOCOL_VERSION } from 'engine-contracts';
import { ModelsCallAnswer, ModelsPricesAnswer } from 'engine-contracts/slots';
import { answerSlotRequest } from 'module-runtime/module_wire/slot_answer';

import behaviour from '../../../packages/anthropic/behaviour.json';
import pricing from '../../../packages/anthropic/prices.json';
import { costMicrodollars as sharedCost } from '../../../packages/anthropic/pricing';
import { BEHAVIOUR_BACKOFF } from '../openai';
import { MANIFEST, costMicrodollars, modelsAnswer, type Reaching } from '../models';
import { fakeChatApi, streamOf, type Chunks, type Fake, type Scripted } from './fake_chat_api';

const fakes: Fake[] = [];
afterEach(async () => {
  await Promise.all(fakes.splice(0).map((fake) => fake.close()));
});

async function fake(script: Scripted[]): Promise<Fake> {
  const made = await fakeChatApi(script);
  fakes.push(made);
  return made;
}

const answering = (chunks: Chunks): Scripted => ({ stream: streamOf(chunks) });
const ok = (more: Partial<Chunks> = {}): Scripted => answering({ text: 'ok', finish: 'stop', usage: { prompt: 1, completion: 1 }, ...more });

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

function sent(api: Fake, at = 0): Record<string, unknown> {
  const body = api.seen[at].body;
  if (typeof body !== 'object' || body === null) throw new Error('the request had no JSON body');
  return Object.fromEntries(Object.entries(body));
}

test('the manifest names the role and its methods, declares its settings and eight requests at once for each key', async () => {
  const manifest = resultOf(await ask(reachingTo('http://127.0.0.1:9'), 'manifest', {}));
  expect(manifest).toMatchObject({ protocolVersion: 2, name: '@lf/openai', kind: 'core', slot: 'models', methods: ['models.call', 'models.prices'] });
  expect(manifest).toMatchObject({
    settings: [{ name: 'api_key', secret: true }, { name: 'model', optional: true }, { name: 'model_map', optional: true }],
    limits: [{ scope: 'credential', concurrent: 8 }],
  });
  expect(behaviour.concurrentRequests).toBe(8);
});

describe('models.prices', () => {
  const names = ['opus', 'opus5', 'haiku', 'sonnet', 'claude-fable-5-1', 'claude-opus-5', 'claude-opus-4-8', 'claude-opus-4-7', 'claude-opus-4-6', 'claude-sonnet-5', 'claude-haiku-4-5', 'claude-haiku-4-5-20251001'];

  test('publishes every name a call may write at the default model\'s price, reaching no vendor', async () => {
    let asked = 0;
    const reaching = reachingTo('http://127.0.0.1:9', { fetch: async () => { asked += 1; throw new Error('no vendor'); } });
    const table = ModelsPricesAnswer.parse(resultOf(await ask(reaching, 'models.prices', {}, {}))).prices;
    expect(Object.keys(table).sort()).toEqual([...names].sort());
    for (const name of names) expect(table[name]).toEqual(pricing.prices['openai/gpt-5-mini']);
    expect(asked).toBe(0);
  });

  test('follows the install\'s model, and its model_map line for one name (a tier follows its registry name)', async () => {
    const settings = { model: 'gpt-5-nano', model_map: JSON.stringify({ 'claude-sonnet-5': 'openai/gpt-5', 'claude-opus-4-7': 'openai/o3' }) };
    const table = ModelsPricesAnswer.parse(resultOf(await ask(reachingTo('http://127.0.0.1:9'), 'models.prices', {}, settings))).prices;
    expect(table.sonnet).toEqual(pricing.prices['openai/gpt-5']);
    expect(table['claude-sonnet-5']).toEqual(pricing.prices['openai/gpt-5']);
    expect(table.opus).toEqual(pricing.prices['openai/o3']);
    expect(table.haiku).toEqual(pricing.prices['openai/gpt-5-nano']);
  });
});

describe('the install\'s settings', () => {
  const refused = async (settings: Record<string, unknown>) => {
    const api = await fake([ok()]);
    const body = await ask(reachingTo(api.url), 'models.call', call, { api_key: 'test-key', ...settings });
    expect(api.seen.length).toBe(0);
    return JSON.stringify(body);
  };

  test('a call goes to the model setting, else to its map line, else to gpt-5-mini', async () => {
    const api = await fake([ok()]);
    const reaching = reachingTo(api.url);
    await ask(reaching, 'models.call', call);
    await ask(reaching, 'models.call', call, { api_key: 'test-key', model: 'gpt-5' });
    await ask(reaching, 'models.call', call, { api_key: 'test-key', model: 'gpt-5', model_map: JSON.stringify({ 'claude-sonnet-5': 'openai/o3' }) });
    await ask(reaching, 'models.call', { ...call, model: 'sonnet' }, { api_key: 'test-key', model_map: JSON.stringify({ 'claude-sonnet-5': 'openai/gpt-4.1' }) });
    expect([0, 1, 2, 3].map((at) => sent(api, at).model)).toEqual(['gpt-5-mini', 'gpt-5', 'o3', 'gpt-4.1']);
  });

  test('a model with no price, a map that is not JSON, a name that is no chat model, or a line for another vendor is refused before any request', async () => {
    expect(await refused({ model: 'gpt-nonesuch' })).toContain('bad_setting');
    expect(await refused({ model_map: '{not json' })).toContain('bad_setting');
    expect(await refused({ model_map: '[]' })).toContain('bad_setting');
    expect(await refused({ model_map: JSON.stringify({ 'whisper-1': 'openai/gpt-5' }) })).toContain('bad_setting');
    expect(await refused({ model_map: JSON.stringify({ 'claude-sonnet-5': 'gemini/gemini-3.8-flash' }) })).toContain('bad_setting');
    expect(await refused({ model_map: JSON.stringify({ 'claude-sonnet-5': 'OpenAI/gpt-5' }) })).toContain('bad_setting');
  });

  test('a call with no key is refused before any request', async () => {
    const api = await fake([ok()]);
    expect(await ask(reachingTo(api.url), 'models.call', call, {})).toMatchObject({ ok: false, error: { code: 'missing_setting' } });
    expect(await ask(reachingTo(api.url), 'models.call', call, { api_key: '' })).toMatchObject({ ok: false, error: { code: 'missing_setting' } });
    expect(await ask(reachingTo(api.url), 'models.call', call, { api_key: 7 })).toMatchObject({ ok: false, error: { code: 'bad_setting' } });
    expect(api.seen.length).toBe(0);
  });

  test('a name that is no model name is refused before any request', async () => {
    const api = await fake([ok()]);
    expect(await ask(reachingTo(api.url), 'models.call', { ...call, model: 'gpt-5' })).toMatchObject({ ok: false, error: { code: 'bad_request' } });
    expect(api.seen.length).toBe(0);
  });
});

describe('each cost is the shared client\'s, to the microdollar', () => {
  const cases: Array<[string, [number, number, number, number]]> = [
    ['openai/gpt-5-mini', [1000, 500, 0, 0]],
    ['openai/gpt-5-mini', [3, 0, 0, 0]],
    ['openai/gpt-5', [12345, 6789, 4321, 0]],
    ['openai/o3', [777777, 3, 123456, 0]],
    ['openai/gpt-4.1-nano', [33, 7, 5, 0]],
    ['openai/not-a-model', [1000, 500, 0, 0]],
  ];
  for (const [key, tokens] of cases) {
    test(`${key} ${tokens.join(' ')}`, async () => {
      const [inputTokens, outputTokens, cacheReadTokens, cacheCreationTokens] = tokens;
      const counts = { inputTokens, outputTokens, cacheReadTokens, cacheCreationTokens };
      expect(costMicrodollars(key, counts) ?? null).toBe(sharedCost(key, counts) ?? null);
      const wire = key.replace(/^openai\//, '');
      if (!Object.hasOwn(pricing.prices, key)) return;
      // A call's usage comes from the vendor's counts: prompt includes the cached tokens.
      const api = await fake([answering({ text: 'ok', finish: 'stop', usage: { prompt: inputTokens + cacheReadTokens, completion: outputTokens, cached: cacheReadTokens } })]);
      const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', call, { api_key: 'test-key', model: wire })));
      expect(answer.cost).toEqual([{ label: `model:${wire}`, microdollars: sharedCost(key, counts) }]);
      expect(answer.usage).toEqual(counts);
    });
  }

  test('pinned: a call to gpt-5-mini of 1000 in and 500 out is 1250 microdollars, a cached token billed at the input rate', async () => {
    expect(costMicrodollars('openai/gpt-5-mini', { inputTokens: 1000, outputTokens: 500, cacheReadTokens: 0, cacheCreationTokens: 0 })).toBe(1250);
    expect(costMicrodollars('openai/gpt-5-mini', { inputTokens: 0, outputTokens: 0, cacheReadTokens: 1000, cacheCreationTokens: 0 })).toBe(250);
  });
});

test('a call naming no model is sonnet, and a tier is its registry model\'s line', async () => {
  const api = await fake([ok()]);
  const { model: _model, ...unnamed } = call;
  const settings = { api_key: 'test-key', model_map: JSON.stringify({ 'claude-sonnet-5': 'openai/gpt-5', 'claude-haiku-4-5-20251001': 'openai/gpt-5-nano' }) };
  await ask(reachingTo(api.url), 'models.call', unnamed, settings);
  await ask(reachingTo(api.url), 'models.call', { ...call, model: 'haiku' }, settings);
  expect([sent(api, 0).model, sent(api, 1).model]).toEqual(['gpt-5', 'gpt-5-nano']);
});

test('the blocks are sent in place of the user message, their cache marks dropped, and maxTokens is the ceiling of each request', async () => {
  const api = await fake([ok()]);
  await ask(reachingTo(api.url), 'models.call', { ...call, maxTokens: 321, userMessage: 'from the user message', blocks: [{ text: 'from ', cacheBreakpoint: true }, { text: 'the blocks' }] });
  expect(sent(api)).toMatchObject({ max_completion_tokens: 321, messages: [{ role: 'system', content: 'sys' }, { role: 'user', content: 'from the blocks' }] });
  expect(JSON.stringify(sent(api))).not.toContain('from the user message');
  expect(JSON.stringify(sent(api))).not.toContain('cache');
});

test('a reply still cut off after maxContinuations answers truncated, its continuations and what it spent', async () => {
  const api = await fake([answering({ text: 'part', finish: 'length', usage: { prompt: 10, completion: 100 } })]);
  const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', { ...call, maxContinuations: 2 })));
  expect(answer).toMatchObject({ text: 'partpartpart', truncated: true, continuations: 2, usage: { inputTokens: 30, outputTokens: 300 } });
  expect(answer.cost).toEqual([{ label: 'model:gpt-5-mini', microdollars: costMicrodollars('openai/gpt-5-mini', { inputTokens: 30, outputTokens: 300, cacheReadTokens: 0, cacheCreationTokens: 0 }) }]);
  expect(api.seen.length).toBe(3);

  const none = await fake([answering({ text: 'part', finish: 'length', usage: { prompt: 1, completion: 100 } })]);
  const once = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(none.url), 'models.call', { ...call, maxContinuations: 0 })));
  expect(once).toMatchObject({ truncated: true, continuations: 0 });
  expect(none.seen.length).toBe(1);
});

test('a continued reply says how many continuations, and is not truncated', async () => {
  const api = await fake([answering({ text: 'a', finish: 'length' }), ok({ text: 'b' })]);
  const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', call)));
  expect(answer).toMatchObject({ text: 'ab', continuations: 1 });
  expect(answer).not.toHaveProperty('truncated');
});

test('a host that names no maxContinuations gets the shared client\'s own rule', async () => {
  const api = await fake([answering({ text: 'part', finish: 'length' })]);
  const { maxContinuations: _named, ...older } = call;
  const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', older)));
  expect([answer.continuations, api.seen.length]).toEqual([behaviour.maxChatContinuations, behaviour.maxChatContinuations + 1]);
});

test('usage is always answered, with every count, and no continuations are named for none', async () => {
  const api = await fake([ok({ usage: { prompt: 0, completion: 0 } })]);
  const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', call)));
  expect(answer.usage).toEqual({ inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0 });
  expect(answer).not.toHaveProperty('continuations');
  expect(answer).not.toHaveProperty('effortSteppedDown');
});

describe('effort', () => {
  test('is sent as OpenAI\'s ladder to the models the platform sends it to, xhigh as high', async () => {
    const api = await fake([ok()]);
    for (const effort of ['low', 'medium', 'high', 'xhigh']) await ask(reachingTo(api.url), 'models.call', { ...call, effort });
    expect([0, 1, 2, 3].map((at) => sent(api, at).reasoning_effort)).toEqual(['low', 'medium', 'high', 'high']);
  });

  test('is left out for a model the platform sends none to, and when none is asked', async () => {
    const api = await fake([ok()]);
    await ask(reachingTo(api.url), 'models.call', { ...call, model: 'claude-haiku-4-5', effort: 'high' });
    await ask(reachingTo(api.url), 'models.call', call);
    expect(sent(api, 0)).not.toHaveProperty('reasoning_effort');
    expect(sent(api, 1)).not.toHaveProperty('reasoning_effort');
  });
});

describe('a model that takes no reasoning effort (a map line sends a Claude name to it)', () => {
  const refusal: Scripted = { status: 400, body: JSON.stringify({ error: { message: 'Unsupported parameter', type: 'invalid_request_error', param: 'reasoning_effort' } }) };
  const settings = { api_key: 'test-key', model_map: JSON.stringify({ 'claude-sonnet-5': 'openai/gpt-4.1' }) };

  async function asking(api: Fake) {
    const answer = modelsAnswer(() => reachingTo(api.url));
    return async (params: Record<string, unknown>, own: Record<string, unknown> = settings) => {
      const answered = await answerSlotRequest(MANIFEST, answer, { protocolVersion: PROTOCOL_VERSION, method: 'models.call', params, settings: own });
      return ModelsCallAnswer.parse(resultOf(answered.body));
    };
  }

  test('is asked again without the effort, and the answer says the effort was dropped', async () => {
    const api = await fake([refusal, ok({ text: 'answered' })]);
    const answer = await (await asking(api))({ ...call, effort: 'high' });
    expect(answer).toMatchObject({ text: 'answered', effortSteppedDown: { from: 'high', to: 'none' } });
    expect(api.seen.length).toBe(2);
    expect(sent(api, 0).reasoning_effort).toBe('high');
    expect(sent(api, 1)).not.toHaveProperty('reasoning_effort');
  });

  test('is remembered by the loaded copy for that model: the next call sends no effort, and a call to another model still does', async () => {
    const api = await fake([refusal, ok(), ok(), ok()]);
    const call_ = await asking(api);
    await call_({ ...call, effort: 'high' });
    const next = await call_({ ...call, effort: 'medium' });
    expect(api.seen.length).toBe(3);
    expect(sent(api, 2)).not.toHaveProperty('reasoning_effort');
    expect(next).toMatchObject({ effortSteppedDown: { from: 'medium', to: 'none' } });
    await call_({ ...call, effort: 'low' }, { api_key: 'test-key', model_map: JSON.stringify({ 'claude-sonnet-5': 'openai/gpt-5' }) });
    expect(sent(api, 3).reasoning_effort).toBe('low');
  });

  test('is remembered for the base address that refused it: another install of the same model at another address still sends its effort', async () => {
    const refusing = await fake([refusal, ok()]);
    const taking = await fake([ok()]);
    let reached = refusing.url;
    const answer = modelsAnswer(() => reachingTo(reached));
    const call_ = async (params: Record<string, unknown>) =>
      ModelsCallAnswer.parse(resultOf((await answerSlotRequest(MANIFEST, answer, { protocolVersion: PROTOCOL_VERSION, method: 'models.call', params, settings })).body));
    await call_({ ...call, effort: 'high' });
    reached = taking.url;
    const other = await call_({ ...call, effort: 'high' });
    expect(sent(taking, 0).reasoning_effort).toBe('high');
    expect(other).not.toHaveProperty('effortSteppedDown');
  });

  test('a call that asked for no effort has nothing to say about one', async () => {
    const api = await fake([ok()]);
    expect(await (await asking(api))(call)).not.toHaveProperty('effortSteppedDown');
  });

  test('a 400 for another field fails the call at once', async () => {
    const api = await fake([{ status: 400, body: JSON.stringify({ error: { message: 'bad reasoning_effort?', type: 'invalid_request_error', param: 'messages' } }) }]);
    const answered = await answerSlotRequest(MANIFEST, modelsAnswer(() => reachingTo(api.url)), { protocolVersion: PROTOCOL_VERSION, method: 'models.call', params: { ...call, effort: 'high' }, settings });
    expect(answered.body).toMatchObject({ ok: false, error: { code: 'model_failed' } });
    expect(api.seen.length).toBe(1);
  });
});

describe('a schema', () => {
  const schema = { type: 'object', properties: { greeting: { type: 'string' } } };

  test('is asked for as one forced function, and the answer is its arguments, as text and as data', async () => {
    const api = await fake([answering({ calls: [{ name: 'greet', arguments: '{"greeting":"hello"}' }], finish: 'stop', usage: { prompt: 5, completion: 3 } })]);
    const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', { ...call, schema, toolName: 'greet', toolDescription: 'Say hello.' })));
    expect(answer).toMatchObject({ text: '{"greeting":"hello"}', data: { greeting: 'hello' }, usage: { inputTokens: 5, outputTokens: 3 } });
    expect(sent(api)).toMatchObject({
      tools: [{ type: 'function', function: { name: 'greet', description: 'Say hello.', parameters: schema } }],
      tool_choice: { type: 'function', function: { name: 'greet' } },
    });
    expect(sent(api)).not.toHaveProperty('reasoning_effort');
  });

  test('names its function "answer" when the request names none, and makes one request however the ceiling falls', async () => {
    const api = await fake([answering({ calls: [{ name: 'answer', arguments: '{"greeting":"hi"}' }], finish: 'stop' })]);
    const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', { ...call, schema })));
    expect(answer.data).toEqual({ greeting: 'hi' });
    expect(api.seen.length).toBe(1);
    expect(sent(api)).toMatchObject({ tool_choice: { function: { name: 'answer' } } });
  });

  test('a severed call is the call\'s failure, never data', async () => {
    const api = await fake([answering({ calls: [{ name: 'answer', arguments: '{"greeting":' }], finish: 'length' })]);
    expect(await ask(reachingTo(api.url), 'models.call', { ...call, schema })).toMatchObject({ ok: false, error: { code: 'model_failed' } });
  });
});

test('a reply with an answer and no token counts is answered with its text, counting zero, and is not asked again', async () => {
  const api = await fake([answering({ text: 'the answer', finish: 'stop', usage: null }), ok()]);
  const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', call)));
  expect([answer.text, answer.usage, api.seen.length]).toEqual(['the answer', { inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0 }, 1]);
  expect(answer.cost).toEqual([{ label: 'model:gpt-5-mini', microdollars: 0 }]);
});

describe('no part of the key is in what any failure answers', () => {
  const key = 'sk-proj-madeup-7Qx9ZpL2vR4mN8kT';
  const parts = [key, 'madeup-7Qx9', '7Qx9ZpL2vR4mN8kT', 'ZpL2vR4m'];
  const echoing = (status: number, body: string, contentType = 'application/json'): Scripted => ({ status, body, contentType });
  const cases: Array<[string, Scripted[]]> = [
    ['a refusal whose raw body repeats the key', [echoing(401, `bad key Authorization: Bearer ${key}`, 'text/plain')]],
    ['a refusal whose message repeats the key', [echoing(401, JSON.stringify({ error: { type: 'invalid_request_error', message: `Incorrect API key provided: ${key}` } }))]],
    ['a refusal whose top level message repeats the key', [echoing(403, JSON.stringify({ message: `forbidden for ${key}` }))]],
    ['a server error repeating the key, retried to the end', [echoing(500, `upstream saw authorization: Bearer ${key}`, 'text/html')]],
    ['a rate limit whose message repeats the key', [echoing(429, JSON.stringify({ error: { message: `${key} is slow` } }))]],
    ['an error event repeating the key', [{ stream: `data: {"error":{"type":"invalid_request_error","message":"key ${key}"}}\n\n` }]],
    ['an error event with no message', [{ stream: `data: {"error":{"type":"invalid_request_error"},"echo":"${key}"}\n\n` }]],
    ['a stream event that is not JSON', [{ stream: `data: not json ${key}\n\n` }]],
    ['a JSON answer that is not JSON', [echoing(200, `{"echo": "${key}"`)]],
    ['a refusal from the model that repeats the key', [answering({ refusal: `I will not repeat ${key}`, finish: 'stop' })]],
    ['a finish reason that repeats the key', [answering({ text: key, finish: key })]],
    ['a stream cut short whose text repeats the key', [answering({ text: key, finish: null })]],
    ['a function call that is not JSON and repeats the key', [answering({ calls: [{ name: 'answer', arguments: `${key} not json` }], finish: 'stop' })]],
  ];
  for (const [name, script] of cases) {
    for (const schema of [undefined, { type: 'object' }]) {
      test(`${name}${schema === undefined ? '' : ' (a schema call)'}`, async () => {
        const api = await fake(script);
        const body = await ask(reachingTo(api.url), 'models.call', { ...call, ...(schema === undefined ? {} : { schema }) }, { api_key: key });
        const said = JSON.stringify(body);
        for (const part of parts) expect(said).not.toContain(part);
        expect(api.seen[0].headers.authorization).toBe(`Bearer ${key}`);
        // A plain call has no function to read, so a function call in its reply is ignored, not read.
        if (!name.startsWith('a function call') || schema !== undefined) expect(body).toMatchObject({ ok: false });
      });
    }
  }

  test('a connection that fails, one that hangs, and one whose error repeats the key', async () => {
    for (const reaching of [
      reachingTo('http://127.0.0.1:9'),
      reachingTo('http://127.0.0.1:9', { requestTimeoutMs: 20, fetch: () => new Promise(() => undefined) }),
      reachingTo('http://127.0.0.1:9', { fetch: async () => { throw new Error(`refused, authorization: Bearer ${key}`); } }),
    ]) {
      const said = JSON.stringify(await ask(reaching, 'models.call', call, { api_key: key }));
      expect(said).toContain('"ok":false');
      for (const part of parts) expect(said).not.toContain(part);
    }
  });

  test('a request that is not the contract\'s, and a setting that is not the install\'s', async () => {
    const bad = JSON.stringify(await ask(reachingTo('http://127.0.0.1:9'), 'models.call', { label: 'x' }, { api_key: key }));
    expect(bad).toContain('bad_request');
    const settings = JSON.stringify(await ask(reachingTo('http://127.0.0.1:9'), 'models.call', call, { api_key: key, model: 'gpt-nonesuch' }));
    expect(settings).toContain('bad_setting');
    for (const said of [bad, settings]) for (const part of parts) expect(said).not.toContain(part);
  });
});
