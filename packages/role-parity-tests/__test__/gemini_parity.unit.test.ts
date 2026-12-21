// The Gemini role module's answers held equal to those of the older Node models module
// (modules/models), for the same calls against the same fake Gemini API. The older module is
// being retired; until it is, this keeps the two billing and requesting the same. It lives here
// because role-modules/models-gemini must not reach outside its own folder.

import { PROTOCOL_VERSION } from 'engine-contracts';
import { ModelsCallAnswer, ModelsCallRequest, type ModelsCallAnswerShape } from 'engine-contracts/slots';
import { answerSlotRequest } from 'module-runtime/module_wire/slot_answer';

import { chatProviderOf } from '../../model-providers/chat';
import { callModel as referenceCall, readInstall as referenceInstall } from '../../../modules/models/models';
import { BEHAVIOUR_BACKOFF } from '../../../role-modules/models-gemini/gemini';
import { MANIFEST, modelsAnswer, type Reaching } from '../../../role-modules/models-gemini/models';
import { fakeGeminiApi, streamOf, type Chunks, type Fake, type Scripted } from '../../../role-modules/models-gemini/__test__/fake_gemini_api';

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

describe('the answers are the older models module\'s, for the same calls against the same fake', () => {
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
    // Only the cost's label differs: this module's lines read `model:<wire>`.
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

