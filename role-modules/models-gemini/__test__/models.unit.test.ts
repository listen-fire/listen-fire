// The role's answers, through the slot envelope rules the component answers by,
// against a fake Gemini API: the request fields the host sends (E2's widened
// contract), the prices and cost lines the shared client bills by
// (modules/anthropic/pricing.ts), the install's model settings, the answers
// the repository's own models module gives for the same calls, and no part of
// the key in any failure.

import { PROTOCOL_VERSION } from 'engine-contracts';
import { MODELS_METHODS, ModelsCallAnswer, ModelsCallRequest, ModelsPricesAnswer, type ModelsCallAnswerShape } from 'engine-contracts/slots';
import { SlotClient, commonSlotCases, modelsSlotCases, serveSlot, type ServedSlot } from 'module-runtime/module-wire';
import { answerSlotRequest } from 'module-runtime/module_wire/slot_answer';

import behaviour from '../../../modules/anthropic/behaviour.json';
import pricing from '../../../modules/anthropic/prices.json';
import { costMicrodollars as sharedCost } from '../../../modules/anthropic/pricing';
import { fakeGemini } from '../../../modules/models/__test__/fake_vendors';
import { callModel as referenceCall, readInstall as referenceInstall } from '../../../modules/models/models';
import { chatProviderOf } from '../../../packages/model-providers/chat';
import { BEHAVIOUR_BACKOFF } from '../gemini';
import { MANIFEST, costMicrodollars, modelsAnswer, type Reaching } from '../models';
import { fakeGeminiApi, streamOf, type Chunks, type Fake, type Scripted } from './fake_gemini_api';

const fakes: Fake[] = [];
afterEach(async () => {
  await Promise.all(fakes.splice(0).map((fake) => fake.close()));
});

async function fake(script: Scripted[]): Promise<Fake> {
  const made = await fakeGeminiApi(script);
  fakes.push(made);
  return made;
}

const answering = (chunks: Chunks): Scripted => ({ stream: streamOf(chunks) });
const ok = (more: Partial<Chunks> = {}): Scripted => answering({ text: 'ok', usage: { prompt: 1, candidates: 1 }, ...more });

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

/** The model a request was addressed to, read from its path. */
function modelOf(api: Fake, at = 0): string | undefined {
  return /^\/v1beta\/models\/([^:]+):streamGenerateContent\?alt=sse$/.exec(api.seen[at].path)?.[1];
}

test('the manifest names the role and its methods, declares its settings and eight requests at once for each key', async () => {
  const manifest = resultOf(await ask(reachingTo('http://127.0.0.1:9'), 'manifest', {}));
  expect(manifest).toMatchObject({ protocolVersion: 2, name: '@lf/gemini', kind: 'core', slot: 'models', methods: ['models.call', 'models.prices'] });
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
    for (const name of names) expect(table[name]).toEqual(pricing.prices['gemini/gemini-3.8-flash']);
    expect(asked).toBe(0);
  });

  test('follows the install\'s model, and its model_map line for one name (a tier follows its registry name)', async () => {
    const settings = { model: 'gemini-3.1-pro-preview', model_map: JSON.stringify({ 'claude-sonnet-5': 'gemini/gemini-3.8-flash' }) };
    const table = ModelsPricesAnswer.parse(resultOf(await ask(reachingTo('http://127.0.0.1:9'), 'models.prices', {}, settings))).prices;
    expect(table.sonnet).toEqual(pricing.prices['gemini/gemini-3.8-flash']);
    expect(table['claude-sonnet-5']).toEqual(pricing.prices['gemini/gemini-3.8-flash']);
    expect(table.opus).toEqual(pricing.prices['gemini/gemini-3.1-pro-preview']);
    expect(table.haiku).toEqual(pricing.prices['gemini/gemini-3.1-pro-preview']);
  });
});

describe('the install\'s settings', () => {
  const refused = async (settings: Record<string, unknown>) => {
    const api = await fake([ok()]);
    const body = await ask(reachingTo(api.url), 'models.call', call, { api_key: 'test-key', ...settings });
    expect(api.seen.length).toBe(0);
    return JSON.stringify(body);
  };

  test('a call goes to the model setting, else to its map line, else to gemini-3.8-flash', async () => {
    const api = await fake([ok()]);
    const reaching = reachingTo(api.url);
    await ask(reaching, 'models.call', call);
    await ask(reaching, 'models.call', call, { api_key: 'test-key', model: 'gemini-3.1-pro-preview' });
    await ask(reaching, 'models.call', call, { api_key: 'test-key', model: 'gemini-3.1-pro-preview', model_map: JSON.stringify({ 'claude-sonnet-5': 'gemini/gemini-3.8-flash' }) });
    await ask(reaching, 'models.call', { ...call, model: 'sonnet' }, { api_key: 'test-key', model_map: JSON.stringify({ 'claude-sonnet-5': 'gemini/gemini-3.1-pro-preview' }) });
    expect([0, 1, 2, 3].map((at) => modelOf(api, at))).toEqual(['gemini-3.8-flash', 'gemini-3.1-pro-preview', 'gemini-3.8-flash', 'gemini-3.1-pro-preview']);
  });

  test('a model with no price, a map that is not JSON, a name that is no chat model, or a line for another vendor is refused before any request', async () => {
    expect(await refused({ model: 'gemini-nonesuch' })).toContain('bad_setting');
    expect(await refused({ model_map: '{not json' })).toContain('bad_setting');
    expect(await refused({ model_map: '[]' })).toContain('bad_setting');
    expect(await refused({ model_map: JSON.stringify({ 'whisper-1': 'gemini/gemini-3.8-flash' }) })).toContain('bad_setting');
    expect(await refused({ model_map: JSON.stringify({ 'claude-sonnet-5': 'openai/gpt-5' }) })).toContain('bad_setting');
    expect(await refused({ model_map: JSON.stringify({ 'claude-sonnet-5': 'Gemini/gemini-3.8-flash' }) })).toContain('bad_setting');
  });

  test('a call with no key is refused before any request, saying the Google Cloud mode comes later', async () => {
    const api = await fake([ok()]);
    for (const settings of [{}, { api_key: '' }, { google_project: 'a-project', google_client_email: 'robot@example.com', google_private_key: 'pk' }]) {
      const body = await ask(reachingTo(api.url), 'models.call', call, settings);
      expect(body).toMatchObject({ ok: false, error: { code: 'missing_setting' } });
      expect(JSON.stringify(body)).toContain('Google Cloud mode');
      expect(JSON.stringify(body)).toContain('later release');
      expect(JSON.stringify(body)).toContain('an API key is needed today');
    }
    expect(await ask(reachingTo(api.url), 'models.call', call, { api_key: 7 })).toMatchObject({ ok: false, error: { code: 'bad_setting' } });
    expect(api.seen.length).toBe(0);
  });

  test('a name that is no model name is refused before any request', async () => {
    const api = await fake([ok()]);
    expect(await ask(reachingTo(api.url), 'models.call', { ...call, model: 'gemini-3.8-flash' })).toMatchObject({ ok: false, error: { code: 'bad_request' } });
    expect(api.seen.length).toBe(0);
  });
});

describe('each cost is the shared client\'s, to the microdollar', () => {
  const cases: Array<[string, [number, number, number, number]]> = [
    ['gemini/gemini-3.8-flash', [1000, 500, 0, 0]],
    ['gemini/gemini-3.8-flash', [3, 0, 0, 0]],
    ['gemini/gemini-3.1-pro-preview', [12345, 6789, 4321, 0]],
    ['gemini/gemini-3.1-pro-preview', [777777, 3, 123456, 0]],
    ['gemini/gemini-3.8-flash', [33, 7, 5, 0]],
    ['gemini/not-a-model', [1000, 500, 0, 0]],
  ];
  for (const [key, tokens] of cases) {
    test(`${key} ${tokens.join(' ')}`, async () => {
      const [inputTokens, outputTokens, cacheReadTokens, cacheCreationTokens] = tokens;
      const counts = { inputTokens, outputTokens, cacheReadTokens, cacheCreationTokens };
      expect(costMicrodollars(key, counts) ?? null).toBe(sharedCost(key, counts) ?? null);
      const wire = key.replace(/^gemini\//, '');
      if (!Object.hasOwn(pricing.prices, key)) return;
      // A call's usage comes from the vendor's counts: the prompt includes the cached tokens.
      const api = await fake([answering({ text: 'ok', usage: { prompt: inputTokens + cacheReadTokens, candidates: outputTokens, cached: cacheReadTokens } })]);
      const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', call, { api_key: 'test-key', model: wire })));
      expect(answer.cost).toEqual([{ label: `model:${wire}`, microdollars: sharedCost(key, counts) }]);
      expect(answer.usage).toEqual(counts);
    });
  }

  test('pinned: a call to gemini-3.8-flash of 1000 in and 500 out is 5250 microdollars, a cached token billed at the cache rate', async () => {
    expect(costMicrodollars('gemini/gemini-3.8-flash', { inputTokens: 1000, outputTokens: 500, cacheReadTokens: 0, cacheCreationTokens: 0 })).toBe(5250);
    expect(costMicrodollars('gemini/gemini-3.8-flash', { inputTokens: 0, outputTokens: 0, cacheReadTokens: 1000, cacheCreationTokens: 0 })).toBe(150);
  });

  test('thought tokens are billed as output', async () => {
    const api = await fake([answering({ text: 'ok', usage: { prompt: 10, candidates: 4, thoughts: 100 } })]);
    const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', call)));
    expect(answer.usage.outputTokens).toBe(104);
  });
});

test('a call naming no model is sonnet, and a tier is its registry model\'s line', async () => {
  const api = await fake([ok()]);
  const { model: _model, ...unnamed } = call;
  const settings = { api_key: 'test-key', model_map: JSON.stringify({ 'claude-sonnet-5': 'gemini/gemini-3.1-pro-preview', 'claude-haiku-4-5-20251001': 'gemini/gemini-3.8-flash' }) };
  await ask(reachingTo(api.url), 'models.call', unnamed, settings);
  await ask(reachingTo(api.url), 'models.call', { ...call, model: 'haiku' }, settings);
  expect([modelOf(api, 0), modelOf(api, 1)]).toEqual(['gemini-3.1-pro-preview', 'gemini-3.8-flash']);
});

test('the blocks are sent in place of the user message, their cache marks dropped, and maxTokens is the ceiling of each request', async () => {
  const api = await fake([ok()]);
  await ask(reachingTo(api.url), 'models.call', { ...call, maxTokens: 321, userMessage: 'from the user message', blocks: [{ text: 'from ', cacheBreakpoint: true }, { text: 'the blocks' }] });
  expect(sent(api)).toMatchObject({ generationConfig: { maxOutputTokens: 321 }, systemInstruction: { parts: [{ text: 'sys' }] }, contents: [{ role: 'user', parts: [{ text: 'from the blocks' }] }] });
  expect(JSON.stringify(sent(api))).not.toContain('from the user message');
  expect(JSON.stringify(sent(api))).not.toContain('cache');
});

test('a reply still cut off after maxContinuations answers truncated, its continuations and what it spent', async () => {
  const api = await fake([answering({ text: 'part', finish: 'MAX_TOKENS', usage: { prompt: 10, candidates: 100 } })]);
  const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', { ...call, maxContinuations: 2 })));
  expect(answer).toMatchObject({ text: 'partpartpart', truncated: true, continuations: 2, usage: { inputTokens: 30, outputTokens: 300 } });
  expect(answer.cost).toEqual([{ label: 'model:gemini-3.8-flash', microdollars: costMicrodollars('gemini/gemini-3.8-flash', { inputTokens: 30, outputTokens: 300, cacheReadTokens: 0, cacheCreationTokens: 0 }) }]);
  expect(api.seen.length).toBe(3);

  const none = await fake([answering({ text: 'part', finish: 'MAX_TOKENS', usage: { prompt: 1, candidates: 100 } })]);
  const once = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(none.url), 'models.call', { ...call, maxContinuations: 0 })));
  expect(once).toMatchObject({ truncated: true, continuations: 0 });
  expect(none.seen.length).toBe(1);
});

test('a continued reply says how many continuations, and is not truncated', async () => {
  const api = await fake([answering({ text: 'a', finish: 'MAX_TOKENS' }), ok({ text: 'b' })]);
  const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', call)));
  expect(answer).toMatchObject({ text: 'ab', continuations: 1 });
  expect(answer).not.toHaveProperty('truncated');
});

test('a host that names no maxContinuations gets the shared client\'s own rule', async () => {
  const api = await fake([answering({ text: 'part', finish: 'MAX_TOKENS' })]);
  const { maxContinuations: _named, ...older } = call;
  const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', older)));
  expect([answer.continuations, api.seen.length]).toEqual([behaviour.maxChatContinuations, behaviour.maxChatContinuations + 1]);
});

test('usage is always answered, with every count, and no continuations are named for none', async () => {
  const api = await fake([ok({ usage: { prompt: 0, candidates: 0 } })]);
  const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', call)));
  expect(answer.usage).toEqual({ inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0 });
  expect(answer).not.toHaveProperty('continuations');
  expect(answer).not.toHaveProperty('effortSteppedDown');
});

describe('effort', () => {
  const thinking = (at: number, api: Fake) => {
    const config = sent(api, at).generationConfig;
    return typeof config === 'object' && config !== null ? Reflect.get(config, 'thinkingConfig') : undefined;
  };

  test('is sent as Gemini\'s thinking level to the models the platform sends it to, xhigh as high', async () => {
    const api = await fake([ok()]);
    for (const effort of ['low', 'medium', 'high', 'xhigh']) await ask(reachingTo(api.url), 'models.call', { ...call, effort });
    expect([0, 1, 2, 3].map((at) => thinking(at, api))).toEqual([
      { thinkingLevel: 'LOW', includeThoughts: true },
      { thinkingLevel: 'MEDIUM', includeThoughts: true },
      { thinkingLevel: 'HIGH', includeThoughts: true },
      { thinkingLevel: 'HIGH', includeThoughts: true },
    ]);
  });

  test('is left out for a model the platform sends none to, and when none is asked: a Flash model then thinks with no budget', async () => {
    const api = await fake([ok()]);
    await ask(reachingTo(api.url), 'models.call', { ...call, model: 'claude-haiku-4-5', effort: 'high' });
    await ask(reachingTo(api.url), 'models.call', call);
    expect(thinking(0, api)).toEqual({ thinkingBudget: 0 });
    expect(thinking(1, api)).toEqual({ thinkingBudget: 0 });
  });

  test('a call that spent its whole ceiling thinking is asked again one effort lower, and the answer says so', async () => {
    const api = await fake([answering({ thought: 'hmm', finish: 'MAX_TOKENS', usage: { prompt: 5, candidates: 0, thoughts: 100 } }), ok({ text: 'answer' })]);
    const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', { ...call, effort: 'high' })));
    expect(answer).toMatchObject({ text: 'answer', effortSteppedDown: { from: 'high', to: 'medium' } });
    expect(answer).not.toHaveProperty('truncated');
    expect([thinking(0, api), thinking(1, api)]).toEqual([{ thinkingLevel: 'HIGH', includeThoughts: true }, { thinkingLevel: 'MEDIUM', includeThoughts: true }]);
  });
});

describe('a schema', () => {
  const schema = { type: 'object', properties: { greeting: { type: 'string' } } };

  test('is asked for as one forced function, and the answer is its arguments, as text and as data', async () => {
    const api = await fake([answering({ calls: [{ name: 'greet', args: { greeting: 'hello' } }], usage: { prompt: 5, candidates: 3 } })]);
    const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', { ...call, schema, toolName: 'greet', toolDescription: 'Say hello.' })));
    expect(answer).toMatchObject({ text: '{"greeting":"hello"}', data: { greeting: 'hello' }, usage: { inputTokens: 5, outputTokens: 3 } });
    expect(sent(api)).toMatchObject({
      tools: [{ functionDeclarations: [{ name: 'greet', description: 'Say hello.', parametersJsonSchema: schema }] }],
      toolConfig: { functionCallingConfig: { mode: 'ANY', allowedFunctionNames: ['greet'] } },
    });
    expect(JSON.stringify(sent(api))).not.toContain('thinkingLevel');
  });

  test('names its function "answer" when the request names none, and makes one request however the ceiling falls', async () => {
    const api = await fake([answering({ calls: [{ name: 'answer', args: { greeting: 'hi' } }] })]);
    const answer = ModelsCallAnswer.parse(resultOf(await ask(reachingTo(api.url), 'models.call', { ...call, schema })));
    expect(answer.data).toEqual({ greeting: 'hi' });
    expect(api.seen.length).toBe(1);
    expect(sent(api)).toMatchObject({ toolConfig: { functionCallingConfig: { allowedFunctionNames: ['answer'] } } });
  });

  test('a reply severed at the ceiling is the call\'s failure, never data', async () => {
    const api = await fake([answering({ text: '{"greeting":', finish: 'MAX_TOKENS' })]);
    expect(await ask(reachingTo(api.url), 'models.call', { ...call, schema })).toMatchObject({ ok: false, error: { code: 'model_failed' } });
  });
});

describe('the answers are the repository\'s own models module\'s, for the same calls against the same fake', () => {
  /** The same call through the TypeScript module built on the Google SDK and through this one. */
  async function bothAnswer(script: Scripted[], request: Record<string, unknown>, settings: Record<string, unknown> = {}) {
    const mine = await fake(script);
    const theirs = await fake(script);
    const body = await ask(reachingTo(mine.url), 'models.call', request, { api_key: 'test-key', ...settings });
    const install = referenceInstall({ vendor: 'gemini', api_key: 'test-key', base_url: theirs.url, ...settings });
    const reference = await referenceCall(install, ModelsCallRequest.parse(request), chatProviderOf(install.access));
    return { mine, theirs, answer: ModelsCallAnswer.parse(resultOf(body)), reference };
  }

  const same = (answer: ModelsCallAnswerShape, reference: ModelsCallAnswerShape) => {
    // Only the cost's label differs: this module's lines read as the built in client's (`model:<wire>`).
    expect({ ...answer, cost: answer.cost.map((line) => line.microdollars) }).toEqual({ ...reference, cost: reference.cost.map((line) => line.microdollars) });
  };

  test('a plain call, a continued one and a truncated one: the same text, usage, cost, requests and addresses', async () => {
    const scripts: Array<[string, Scripted[], Record<string, unknown>]> = [
      ['plain', [ok({ text: 'hello', usage: { prompt: 12, candidates: 5, thoughts: 7, cached: 4 } })], { ...call }],
      ['continued', [answering({ text: 'a', finish: 'MAX_TOKENS', usage: { prompt: 5, candidates: 100 } }), ok({ text: 'b' })], { ...call }],
      ['truncated', [answering({ text: 'a', finish: 'MAX_TOKENS' })], { ...call, maxContinuations: 2 }],
      ['effort', [ok()], { ...call, effort: 'xhigh' }],
      ['a Pro model', [ok()], { ...call, model: 'sonnet' }],
    ];
    for (const [name, script, request] of scripts) {
      const settings = name === 'a Pro model' ? { model: 'gemini-3.1-pro-preview' } : {};
      const { mine, theirs, answer, reference } = await bothAnswer(script, request, settings);
      same(answer, reference);
      expect({ name, requests: mine.seen.map((one) => [one.path, one.body, one.headers['x-goog-api-key']]) }).toEqual({ name, requests: theirs.seen.map((one) => [one.path, one.body, one.headers['x-goog-api-key']]) });
    }
  });

  test('a schema call: the same data, usage and cost, the same forced function', async () => {
    const schema = { type: 'object', properties: { greeting: { type: 'string' } }, required: ['greeting'], additionalProperties: false };
    const { mine, theirs, answer, reference } = await bothAnswer([answering({ calls: [{ name: 'greet', args: { greeting: 'hello' } }] })], { ...call, schema, toolName: 'greet', toolDescription: 'Say hello.' });
    same(answer, reference);
    // The shared client's schema step adds `$schema` and, where none is named, `additionalProperties: {}`; the body is otherwise the same.
    const strip = (body: unknown) => JSON.parse(JSON.stringify(body, (key, value) => (key === '$schema' ? undefined : value)));
    expect(strip(mine.seen[0].body)).toEqual(strip(theirs.seen[0].body));
  });
});

describe('the models slot\'s own conformance cases, against the repository\'s fake Gemini', () => {
  let served: ServedSlot;
  let vendor: Awaited<ReturnType<typeof fakeGemini>>;
  beforeEach(async () => {
    vendor = await fakeGemini();
    served = await serveSlot({ manifest: MANIFEST, answer: modelsAnswer(() => reachingTo(vendor.url)) });
  });
  afterEach(async () => {
    await served.close();
    await vendor.close();
  });
  for (const conformance of [...commonSlotCases('models', MODELS_METHODS), ...modelsSlotCases]) {
    test(conformance.name, async () => {
      await conformance.run(new SlotClient(served.address, { api_key: 'test-key' }));
    });
  }
});

describe('no part of the key is in what any failure answers', () => {
  const key = 'AIzaSyMadeUp-7Qx9ZpL2vR4mN8kT0aB3';
  const parts = [key, 'MadeUp-7Qx9', '7Qx9ZpL2vR4mN8kT', 'ZpL2vR4m'];
  const echoing = (status: number, body: string, contentType = 'application/json'): Scripted => ({ status, body, contentType });
  const cases: Array<[string, Scripted[]]> = [
    ['a refusal whose raw body repeats the key', [echoing(400, `bad key x-goog-api-key: ${key}`, 'text/plain')]],
    ['a refusal whose message repeats the key', [echoing(400, JSON.stringify({ error: { code: 400, status: 'INVALID_ARGUMENT', message: `API key not valid: ${key}` } }))]],
    ['a refusal whose top level message repeats the key', [echoing(403, JSON.stringify({ message: `forbidden for ${key}` }))]],
    ['a refusal whose address repeats the key', [echoing(404, JSON.stringify({ error: { code: 404, message: `https://generativelanguage.googleapis.com/v1beta/models/x:streamGenerateContent?key=${key} is not found` } }))]],
    ['a server error repeating the key, retried to the end', [echoing(500, `upstream saw x-goog-api-key: ${key}`, 'text/html')]],
    ['a rate limit whose message repeats the key', [echoing(429, JSON.stringify({ error: { code: 429, message: `${key} is slow` } }))]],
    ['an error event repeating the key', [{ stream: `data: {"error":{"code":400,"status":"X","message":"key ${key}"}}\r\n\r\n` }]],
    ['an error event with no message', [{ stream: `data: {"error":{"code":400,"status":"X"},"echo":"${key}"}\r\n\r\n` }]],
    ['a stream event that is not JSON', [{ stream: `data: not json ${key}\r\n\r\n` }]],
    ['a JSON answer that is not JSON', [echoing(200, `{"echo": "${key}"`)]],
    ['a refused prompt whose reason repeats the key', [answering({ blockReason: key, finish: null })]],
    ['a part the module does not carry, with a field named for the key', [answering({ otherParts: [{ [key]: 1 }] })]],
    ['a finish reason that repeats the key', [answering({ text: key, finish: key })]],
    ['a finish message that repeats the key', [answering({ text: 'x', finish: 'SAFETY', finishMessage: `blocked ${key}` })]],
    ['a stream cut short whose text repeats the key', [answering({ text: key, finish: null })]],
    ['a function call that is not an object and repeats the key', [answering({ calls: [{ name: 'answer', args: key }] })]],
  ];
  for (const [name, script] of cases) {
    for (const schema of [undefined, { type: 'object' }]) {
      test(`${name}${schema === undefined ? '' : ' (a schema call)'}`, async () => {
        const api = await fake(script);
        const body = await ask(reachingTo(api.url), 'models.call', { ...call, ...(schema === undefined ? {} : { schema }) }, { api_key: key });
        const said = JSON.stringify(body);
        for (const part of parts) expect(said).not.toContain(part);
        expect(api.seen[0].headers['x-goog-api-key']).toBe(key);
        for (const one of api.seen) expect(one.path).not.toContain('AIza');
        // A plain call has no function to read, so a function call in its reply is ignored, not read.
        if (!name.startsWith('a function call') || schema !== undefined) expect(body).toMatchObject({ ok: false });
      });
    }
  }

  test('a connection that fails, one that hangs, and one whose error repeats the key or the address that holds it', async () => {
    for (const reaching of [
      reachingTo('http://127.0.0.1:9'),
      reachingTo('http://127.0.0.1:9', { requestTimeoutMs: 20, fetch: () => new Promise(() => undefined) }),
      reachingTo('http://127.0.0.1:9', { fetch: async () => { throw new Error(`refused, x-goog-api-key: ${key}`); } }),
      reachingTo('http://127.0.0.1:9', { fetch: async (url) => { throw new Error(`could not reach ${url} with ${key}`); } }),
    ]) {
      const said = JSON.stringify(await ask(reaching, 'models.call', call, { api_key: key }));
      expect(said).toContain('"ok":false');
      for (const part of parts) expect(said).not.toContain(part);
    }
  });

  test('a request that is not the contract\'s, a setting that is not the install\'s, and a missing key', async () => {
    const bad = JSON.stringify(await ask(reachingTo('http://127.0.0.1:9'), 'models.call', { label: 'x' }, { api_key: key }));
    expect(bad).toContain('bad_request');
    const settings = JSON.stringify(await ask(reachingTo('http://127.0.0.1:9'), 'models.call', call, { api_key: key, model: 'gemini-nonesuch' }));
    expect(settings).toContain('bad_setting');
    const mapped = JSON.stringify(await ask(reachingTo('http://127.0.0.1:9'), 'models.call', call, { api_key: key, model_map: `{"claude-sonnet-5": "${key}"}` }));
    expect(mapped).toContain('bad_setting');
    for (const said of [bad, settings, mapped]) for (const part of parts) expect(said).not.toContain(part);
  });

  test('no log line is written: nothing reaches the console while a call fails', async () => {
    const written: unknown[][] = [];
    const spies = (['log', 'info', 'warn', 'error', 'debug'] as const).map((level) => jest.spyOn(console, level).mockImplementation((...args: unknown[]) => void written.push(args)));
    try {
      const api = await fake([echoing(400, `{"error":{"code":400,"message":"${key}"}}`)]);
      await ask(reachingTo(api.url), 'models.call', call, { api_key: key });
    } finally {
      for (const spy of spies) spy.mockRestore();
    }
    expect(JSON.stringify(written)).not.toContain('AIza');
  });
});
