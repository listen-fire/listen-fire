// The client against a fake Chat Completions API: the request it writes held
// equal to the repository's provider's (packages/model-providers/providers/openai.ts),
// the replies it reads held equal to the provider's assembly of the same chunks,
// and the retries of packages/anthropic/behaviour.json (the numbers the shared
// client retries by).

import { HOST_CALL_ENDED, HOST_CALL_PAST_DEADLINE } from '@listen-fire/module-kit/retry_fetch';

import behaviour from '../behaviour.json';
import { fakeCutOffOpenAi, fakeOpenAi, FAKE_TEXT } from './fake_vendor';
import { assembleOpenAiMessage, toOpenAiRequest } from '@listen-fire/model-providers/providers/openai';
import { BEHAVIOUR_BACKOFF, ChatFailure, chatDetailed, chatStructured, vendorWaitMs, type ChatOptions, type ChatReply } from '../openai';
import { fakeChatApi, streamOf, transportTo, type Fake, type Scripted } from './fake_chat_api';

const fakes: Fake[] = [];
afterEach(async () => {
  await Promise.all(fakes.splice(0).map((fake) => fake.close()));
});

async function fake(script: Scripted[]): Promise<Fake> {
  const made = await fakeChatApi(script);
  fakes.push(made);
  return made;
}

function options(more: Partial<ChatOptions> = {}): ChatOptions {
  return { system: 'sys', user: 'hi', model: 'gpt-5-mini', maxTokens: 100, maxContinuations: behaviour.maxChatContinuations, ...more };
}

async function failure(asked: Promise<unknown>): Promise<string> {
  try {
    await asked;
  } catch (error) {
    if (error instanceof ChatFailure) return error.message;
    throw error;
  }
  throw new Error('the call answered');
}

const overloaded: Scripted = { status: 503, body: '{"error":{"message":"The server is overloaded","type":"server_error"}}' };
const ok = (text = 'ok'): Scripted => ({ stream: streamOf({ text, finish: 'stop', usage: { prompt: 1, completion: 1 } }) });
const cutOff = (text: string, prompt = 1): Scripted => ({ stream: streamOf({ text, finish: 'length', usage: { prompt, completion: 100 } }) });

/** The data lines of a stream written by `streamOf`, as the SDK hands them to the provider. */
type Chunk = Parameters<typeof assembleOpenAiMessage>[0] extends AsyncIterable<infer One> ? One : never;

async function* chunksOf(stream: string): AsyncGenerator<Chunk> {
  for (const line of stream.split('\n\n')) {
    const data = line.replace(/^data: /, '');
    if (data !== '' && data !== '[DONE]') yield JSON.parse(data);
  }
}

describe('the request is the provider\'s', () => {
  test('a plain call writes the request toOpenAiRequest writes for the same Anthropic request', async () => {
    const api = await fake([ok()]);
    await chatDetailed(options({ reasoningEffort: 'medium' }), transportTo(api.url));
    const expected = toOpenAiRequest({ model: 'gpt-5-mini', max_tokens: 100, system: 'sys', messages: [{ role: 'user', content: 'hi' }], output_config: { effort: 'medium' } });
    expect(api.seen[0].body).toEqual(expected);
    expect(api.seen[0].path).toBe('/chat/completions');
  });

  test('every effort the provider maps is the module\'s, xhigh included', async () => {
    for (const [asked, sent] of [['low', 'low'], ['medium', 'medium'], ['high', 'high'], ['xhigh', 'high']] as const) {
      expect(toOpenAiRequest({ model: 'm', max_tokens: 1, messages: [], output_config: { effort: asked } }).reasoning_effort).toBe(sent);
    }
  });

  test('a structured call writes the request the provider writes for one forced tool', async () => {
    const schema = { type: 'object', properties: { greeting: { type: 'string' } } };
    const api = await fake([{ stream: streamOf({ calls: [{ name: 'answer', arguments: '{"greeting":"hello"}' }], finish: 'stop' }) }]);
    await chatStructured({ ...options(), structured: { name: 'answer', description: 'The answer.', schema } }, transportTo(api.url));
    const expected = toOpenAiRequest({
      model: 'gpt-5-mini',
      max_tokens: 100,
      system: 'sys',
      messages: [{ role: 'user', content: 'hi' }],
      tools: [{ name: 'answer', description: 'The answer.', input_schema: { type: 'object', properties: { greeting: { type: 'string' } } } }],
      tool_choice: { type: 'tool', name: 'answer' },
    });
    expect(api.seen[0].body).toEqual(expected);
  });

  test('an empty system is left out, and the key is sent as a bearer token', async () => {
    const api = await fake([ok()]);
    await chatDetailed(options({ system: '' }), transportTo(api.url));
    expect(api.seen[0].body).toMatchObject({ messages: [{ role: 'user', content: 'hi' }] });
    expect(api.seen[0].headers.authorization).toBe('Bearer test-key');
  });
});

describe('the reply is read as the provider reads it', () => {
  const cases: Array<[string, string]> = [
    ['text', streamOf({ text: 'hello', finish: 'stop', usage: { prompt: 10, completion: 4 } })],
    ['text with cached tokens', streamOf({ text: 'hello', finish: 'stop', usage: { prompt: 10, completion: 4, cached: 6 } })],
    ['a cut off reply', streamOf({ text: 'hel', finish: 'length', usage: { prompt: 10, completion: 100 } })],
  ];
  for (const [name, stream] of cases) {
    test(name, async () => {
      const message = await assembleOpenAiMessage(chunksOf(stream));
      const api = await fake([{ stream }]);
      const reply = await chatDetailed(options({ maxContinuations: 0 }), transportTo(api.url));
      const first = message.content[0];
      expect(reply.text).toBe(first?.type === 'text' ? first.text : '');
      expect(reply.truncated).toBe(message.stop_reason === 'max_tokens');
      expect(reply.usage).toEqual({
        inputTokens: message.usage.input_tokens,
        outputTokens: message.usage.output_tokens,
        cacheReadTokens: message.usage.cache_read_input_tokens ?? 0,
        cacheCreationTokens: message.usage.cache_creation_input_tokens ?? 0,
      });
    });
  }

  test('a forced function call is answered with its arguments, whether the finish reason is stop or tool_calls', async () => {
    for (const finish of ['stop', 'tool_calls']) {
      const stream = streamOf({ calls: [{ name: 'answer', arguments: '{"greeting":"hello"}' }], finish });
      const message = await assembleOpenAiMessage(chunksOf(stream));
      expect(message.stop_reason).toBe('tool_use');
      const api = await fake([{ stream }]);
      const reply = await chatStructured({ ...options(), structured: { name: 'answer', description: 'd', schema: { type: 'object' } } }, transportTo(api.url));
      expect(reply.data).toEqual({ greeting: 'hello' });
    }
  });
});

describe('the repository\'s own fake OpenAI answers the module', () => {
  test('a text answer and a forced call, with the usage the fake gives', async () => {
    const vendor = await fakeOpenAi();
    try {
      const reply = await chatDetailed(options(), transportTo(vendor.url));
      expect([reply.text, reply.usage.inputTokens, reply.usage.outputTokens]).toEqual([FAKE_TEXT, 10, 4]);
      const structured = await chatStructured({ ...options(), structured: { name: 'answer', description: 'd', schema: { type: 'object' } } }, transportTo(vendor.url));
      expect(structured.data).toEqual({ greeting: 'hello' });
      expect(vendor.received.map((one) => one.path)).toEqual(['/chat/completions', '/chat/completions']);
    } finally {
      await vendor.close();
    }
  });

  test('a reply it cuts off is continued, and one it never finishes is truncated after maxContinuations', async () => {
    const finishing = await fakeCutOffOpenAi(2);
    const never = await fakeCutOffOpenAi(Infinity);
    try {
      const reply = await chatDetailed(options(), transportTo(finishing.url));
      expect([reply.text, reply.continuations, reply.truncated]).toEqual(['part0.part1.done', 2, false]);
      const stuck = await chatDetailed(options({ maxContinuations: 3 }), transportTo(never.url));
      expect([stuck.truncated, stuck.continuations, never.received.length]).toEqual([true, 3, 4]);
    } finally {
      await finishing.close();
      await never.close();
    }
  });
});

test('a streamed reply is reassembled from its pieces', async () => {
  const api = await fake([{ stream: streamOf({ text: '{"a":1}', finish: 'stop', usage: { prompt: 10, completion: 8 } }) }]);
  const reply = await chatDetailed(options(), transportTo(api.url));
  expect(reply.text).toBe('{"a":1}');
  expect(reply.usage).toEqual({ inputTokens: 10, outputTokens: 8, cacheReadTokens: 0, cacheCreationTokens: 0 });
  expect(reply.truncated).toBe(false);
  expect(api.seen[0].body).toMatchObject({ stream: true, stream_options: { include_usage: true }, max_completion_tokens: 100 });
  expect(api.seen[0].body).not.toHaveProperty('reasoning_effort');
});

test('a reply cut at the ceiling is continued where it stopped, each turn asked with the same ceiling', async () => {
  const api = await fake([cutOff('{"a":', 10), { stream: streamOf({ text: '1}', finish: 'stop', usage: { prompt: 30, completion: 2 } }) }]);
  const reply = await chatDetailed(options(), transportTo(api.url));
  expect([reply.text, reply.continuations, reply.truncated]).toEqual(['{"a":1}', 1, false]);
  expect(reply.usage.inputTokens).toBe(40);
  expect(api.seen[1].body).toMatchObject({
    max_completion_tokens: 100,
    messages: [
      { role: 'system', content: 'sys' },
      { role: 'user', content: 'hi' },
      { role: 'assistant', content: '{"a":' },
      { role: 'user', content: 'Continue exactly where you left off.' },
    ],
  });
});

test('a reply still cut off after maxContinuations is truncated, with the continuations made', async () => {
  const api = await fake([cutOff('more')]);
  const reply = await chatDetailed(options(), transportTo(api.url));
  expect([reply.truncated, reply.continuations, api.seen.length]).toEqual([true, behaviour.maxChatContinuations, behaviour.maxChatContinuations + 1]);
  const none = await fake([cutOff('more')]);
  const once = await chatDetailed(options({ maxContinuations: 0 }), transportTo(none.url));
  expect([once.truncated, once.continuations, none.seen.length]).toEqual([true, 0, 1]);
});

test('a reply cut off before any text is not continued', async () => {
  const api = await fake([cutOff('')]);
  const reply = await chatDetailed(options(), transportTo(api.url));
  expect([reply.text, reply.truncated, reply.continuations, api.seen.length]).toEqual(['', true, 0, 1]);
});

describe('a structured answer', () => {
  const structured = { name: 'answer', description: 'd', schema: { type: 'object' } };
  const ask = (script: Scripted[]) => fake(script).then((api) => ({ api, run: () => chatStructured({ ...options(), structured }, transportTo(api.url)) }));

  test('a function call severed at the ceiling is refused, never read', async () => {
    const { run } = await ask([{ stream: streamOf({ calls: [{ name: 'answer', arguments: '{"a":' }], finish: 'length' }) }]);
    expect(await failure(run())).toContain('truncated at the output ceiling');
  });

  test('a reply that calls no function is refused, saying what it did say', async () => {
    const { run } = await ask([{ stream: streamOf({ text: 'in prose', finish: 'stop' }) }]);
    expect(await failure(run())).toBe('the model did not call the "answer" function (finish: end_turn, content blocks: text)');
  });

  test('arguments that are not a JSON object are refused', async () => {
    for (const bad of ['not json', '[1,2]', '3']) {
      const { run } = await ask([{ stream: streamOf({ calls: [{ name: 'answer', arguments: bad }], finish: 'stop' }) }]);
      expect(await failure(run())).toBe('the model\'s "answer" function call carries arguments that are not a JSON object');
    }
  });

  test('a call with no arguments is an empty object', async () => {
    const { run } = await ask([{ stream: streamOf({ calls: [{ name: 'answer', arguments: '' }], finish: 'stop' }) }]);
    expect((await run()).data).toEqual({});
  });
});

describe('a turn the provider raises on is the call\'s failure', () => {
  test('a refusal is refused with its words, and not retried', async () => {
    const api = await fake([{ stream: streamOf({ refusal: 'I cannot help with that', finish: 'stop' }) }]);
    expect(await failure(chatDetailed(options(), transportTo(api.url)))).toBe('the model refused: I cannot help with that');
    expect(api.seen.length).toBe(1);
  });

  test('content_filter and function_call finishes are refused, and not retried', async () => {
    for (const finish of ['content_filter', 'function_call']) {
      const api = await fake([{ stream: streamOf({ text: 'x', finish }) }]);
      expect(await failure(chatDetailed(options(), transportTo(api.url)))).toBe(`the model finished with "${finish}", which this module cannot continue from`);
      expect(api.seen.length).toBe(1);
    }
  });

  test('a finish reason it does not know is refused', async () => {
    const api = await fake([{ stream: streamOf({ text: 'x', finish: 'something_new' }) }]);
    expect(await failure(chatDetailed(options(), transportTo(api.url)))).toBe('the model finished with a reason this module does not know');
  });

  test('a stream with an answer and no usage keeps its answer, counts zero, and is not asked again', async () => {
    const api = await fake([{ stream: streamOf({ text: 'the answer', finish: 'stop', usage: null }) }, ok('a second, paid answer')]);
    const reply = await chatDetailed(options(), transportTo(api.url));
    expect([reply.text, reply.usage, api.seen.length]).toEqual(['the answer', { inputTokens: 0, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0 }, 1]);
  });

  test('a stream with no answer and no usage is the retried "no answer" failure, not an empty reply', async () => {
    const empty: Scripted = { stream: streamOf({ text: '', finish: 'stop', usage: null }) };
    const api = await fake([empty, ok()]);
    expect((await chatDetailed(options(), transportTo(api.url))).text).toBe('ok');
    expect(api.seen.length).toBe(2);
    const always = await fake([empty]);
    expect(await failure(chatDetailed(options(), transportTo(always.url)))).toBe('the model stream carried no answer and no usage');
  });

  test('usage with only some of its counts keeps the counts it has', async () => {
    const stream = `data: {"choices":[{"index":0,"delta":{"content":"hi"},"finish_reason":"stop"}],"usage":{"prompt_tokens":7}}\n\ndata: [DONE]\n\n`;
    const api = await fake([{ stream }]);
    expect((await chatDetailed(options(), transportTo(api.url))).usage).toEqual({ inputTokens: 7, outputTokens: 0, cacheReadTokens: 0, cacheCreationTokens: 0 });
  });

  test('a structured answer with no usage keeps its data', async () => {
    const api = await fake([{ stream: streamOf({ calls: [{ name: 'answer', arguments: '{"a":1}' }], finish: 'stop', usage: null }) }]);
    const reply = await chatStructured({ ...options(), structured: { name: 'answer', description: 'd', schema: { type: 'object' } } }, transportTo(api.url));
    expect([reply.data, reply.usage.inputTokens, api.seen.length]).toEqual([{ a: 1 }, 0, 1]);
  });

  test('a stream with no finish reason is a cut stream: retried, then failed with a fixed text', async () => {
    const cut: Scripted = { stream: streamOf({ text: 'half a reply', finish: null }) };
    const sleeps: number[] = [];
    const api = await fake([cut, ok()]);
    expect((await chatDetailed(options(), transportTo(api.url, { sleeps }))).text).toBe('ok');
    expect([api.seen.length, sleeps]).toEqual([2, [behaviour.retry.initialDelayMs]]);
    const always = await fake([cut]);
    expect(await failure(chatDetailed(options(), transportTo(always.url)))).toBe("the model stream ended before the reply's stop reason");
    expect(always.seen.length).toBe(behaviour.retry.attempts);
  });

  test('a stream with no chunks at all is retried', async () => {
    const api = await fake([{ stream: 'data: [DONE]\n\n' }, ok()]);
    expect((await chatDetailed(options(), transportTo(api.url))).text).toBe('ok');
    expect(api.seen.length).toBe(2);
  });
});

test('a server error is retried, and a bad key or a bad request is not', async () => {
  const sleeps: number[] = [];
  const api = await fake([overloaded, ok()]);
  expect((await chatDetailed(options(), transportTo(api.url, { sleeps }))).text).toBe('ok');
  expect(api.seen.length).toBe(2);
  expect(sleeps).toEqual([behaviour.retry.initialDelayMs]);

  for (const status of [400, 404]) {
    const refusing = await fake([{ status, body: '{"error":{"message":"nope","type":"invalid_request_error"}}' }]);
    expect(await failure(chatDetailed(options(), transportTo(refusing.url)))).toBe(`${status} nope`);
    expect(refusing.seen.length).toBe(1);
  }
  for (const status of [401, 403]) {
    const refusing = await fake([{ status, body: '{"error":{"message":"nope","type":"invalid_request_error"}}' }]);
    expect(await failure(chatDetailed(options(), transportTo(refusing.url)))).toBe(`the OpenAI API answered ${status} to the api_key setting: check that it is a current OpenAI API key that may use this model`);
    expect(refusing.seen.length).toBe(1);
  }
});

test('a failing request is tried behaviour.json\'s attempts, waiting its growing delays', async () => {
  const sleeps: number[] = [];
  const api = await fake([overloaded]);
  expect(await failure(chatDetailed(options(), transportTo(api.url, { sleeps })))).toBe('503 The server is overloaded');
  const { attempts, initialDelayMs, multiple } = behaviour.retry;
  expect(api.seen.length).toBe(attempts);
  expect(sleeps).toEqual(Array.from({ length: attempts - 1 }, (_, at) => initialDelayMs * multiple ** at));
});

test('a 429 waits the provider\'s Retry-After, and one naming no wait waits rateLimitWaitMs', async () => {
  const limited = (headers: Record<string, string> = {}): Scripted => ({ status: 429, body: '{"error":{"message":"slow down","type":"requests"}}', headers });
  const sleeps: number[] = [];
  const api = await fake([limited({ 'retry-after': '1' }), ok()]);
  expect((await chatDetailed(options(), transportTo(api.url, { sleeps }))).text).toBe('ok');
  expect([api.seen.length, sleeps]).toEqual([2, [1000]]);

  const plainSleeps: number[] = [];
  const plain = await fake([limited(), ok()]);
  await chatDetailed(options(), transportTo(plain.url, { sleeps: plainSleeps }));
  expect(plainSleeps).toEqual([behaviour.retry.rateLimitWaitMs]);

  const alwaysSleeps: number[] = [];
  const always = await fake([limited()]);
  expect(await failure(chatDetailed(options(), transportTo(always.url, { sleeps: alwaysSleeps })))).toBe('429 slow down');
  expect(always.seen.length).toBe(behaviour.retry.attempts);
  expect(alwaysSleeps).toEqual(Array(behaviour.retry.attempts - 1).fill(behaviour.retry.rateLimitWaitMs));
});

test('a Retry-After, in either form, is the wait, clamped to [1s, 120s]', () => {
  const now = 1_792_670_400_000;
  expect(vendorWaitMs('7', now)).toBe(7_000);
  expect(vendorWaitMs('Wed, 21 Oct 2026 12:00:30 GMT', 1_792_584_000_000)).toBe(30_000);
  expect(vendorWaitMs('600', now)).toBe(120_000);
  expect(vendorWaitMs('0', now)).toBe(1_000);
  expect(vendorWaitMs('soon', now)).toBeUndefined();
});

test('the client uses behaviour.json\'s retries', () => {
  expect(BEHAVIOUR_BACKOFF).toEqual(behaviour.retry);
});

test('a request past its time limit is abandoned and tried again', async () => {
  const sleeps: number[] = [];
  let release: () => void = () => undefined;
  const released = new Promise<void>((resolve) => void (release = resolve));
  const api = await fake([{ ...(ok('late') as { stream: string }), hold: released }, ok()]);
  const transport = transportTo(api.url, { sleeps });
  // Only the first request has the short limit: a loaded machine cannot make the retry race it.
  let limits = 0;
  Object.defineProperty(transport, 'requestTimeoutMs', { get: () => (limits++ === 0 ? 50 : 10_000) });
  const reply = await chatDetailed(options(), transport);
  release();
  expect(reply.text).toBe('ok');
  expect(api.seen.length).toBe(2);
  expect(sleeps).toEqual([behaviour.retry.initialDelayMs]);
});

test('an error event in the stream is retried when the vendor\'s server failed, and not otherwise', async () => {
  const event = (kind: string) => `data: {"error":{"type":"${kind}","message":"stream ${kind}"}}\n\n`;
  const api = await fake([{ stream: event('server_error') }, ok()]);
  expect((await chatDetailed(options(), transportTo(api.url))).text).toBe('ok');
  const refusing = await fake([{ stream: event('invalid_request_error') }]);
  expect(await failure(chatDetailed(options(), transportTo(refusing.url)))).toBe('stream invalid_request_error');
  expect(refusing.seen.length).toBe(1);
});

test('a 401 or 403 that arrives as an error event inside the stream gives the text a 401 or 403 status gives', async () => {
  const events = [
    [`data: {"error":{"type":"invalid_request_error","code":"invalid_api_key","message":"Incorrect API key provided: sk-proj-echoed"}}\n\n`, 401],
    [`data: {"error":{"code":401,"message":"Unauthorized sk-proj-echoed"}}\n\n`, 401],
    [`data: {"error":{"code":403,"message":"Forbidden sk-proj-echoed"}}\n\n`, 403],
  ] as const;
  for (const [stream, status] of events) {
    const refusing = await fake([{ stream }]);
    expect(await failure(chatDetailed(options(), transportTo(refusing.url)))).toBe(`the OpenAI API answered ${status} to the api_key setting: check that it is a current OpenAI API key that may use this model`);
    expect(refusing.seen.length).toBe(1);
  }
});

test('a stream cut in the second turn of a continued reply keeps the first turn and retries only the cut one', async () => {
  const api = await fake([
    cutOff('{"a":', 10),
    { stream: streamOf({ text: '1', finish: null }) },
    { stream: streamOf({ text: '1}', finish: 'stop', usage: { prompt: 30, completion: 2 } }) },
  ]);
  const reply: ChatReply = await chatDetailed(options(), transportTo(api.url));
  expect([reply.text, reply.continuations, reply.truncated]).toEqual(['{"a":1}', 1, false]);
  expect(api.seen.length).toBe(3);
  expect(api.seen[2].body).toEqual(api.seen[1].body);
});

test('an endpoint that answers JSON rather than a stream is read', async () => {
  const body = JSON.stringify({ choices: [{ message: { role: 'assistant', content: 'whole' }, finish_reason: 'stop' }], usage: { prompt_tokens: 4, completion_tokens: 2 } });
  const api = await fake([{ status: 200, body }]);
  const reply = await chatDetailed(options(), transportTo(api.url));
  expect([reply.text, reply.usage.inputTokens, reply.usage.outputTokens]).toEqual(['whole', 4, 2]);
});

test.each([HOST_CALL_PAST_DEADLINE, HOST_CALL_ENDED])('a request the host says belongs to a call that is over is not retried: %s', async (hostSays) => {
  const sleeps: number[] = [];
  let asked = 0;
  const transport = transportTo('http://127.0.0.1:9', {
    sleeps,
    fetch: async () => {
      asked += 1;
      throw new Error(hostSays);
    },
  });
  expect(await failure(chatDetailed(options(), transport))).toBe('the host ended the call this request was made for (the OpenAI API)');
  expect([asked, sleeps]).toEqual([1, []]);
});

test('a request the host refuses is not retried', async () => {
  const sleeps: number[] = [];
  let asked = 0;
  const refused = Object.assign(new Error('this module may not reach 127.0.0.1: the host refused the request'), { code: 'LF_POLICY_REFUSAL' });
  const transport = transportTo('http://127.0.0.1:9', {
    sleeps,
    fetch: async () => {
      asked += 1;
      throw refused;
    },
  });
  expect(await failure(chatDetailed(options(), transport))).toBe('the host did not let this module reach 127.0.0.1:9 (the OpenAI API)');
  expect([asked, sleeps]).toEqual([1, []]);
});

describe('a model that takes no reasoning effort', () => {
  const refusedEffort = (more: Record<string, unknown> = { param: 'reasoning_effort' }): Scripted => ({
    status: 400,
    body: JSON.stringify({ error: { message: 'Unsupported parameter', type: 'invalid_request_error', code: 'unsupported_parameter', ...more } }),
  });

  test('is asked again once without it when the vendor refuses the field, and the reply says it was dropped', async () => {
    const api = await fake([refusedEffort(), ok('answered')]);
    const reply = await chatDetailed(options({ reasoningEffort: 'high' }), transportTo(api.url));
    expect([reply.text, reply.effortDropped, api.seen.length]).toEqual(['answered', true, 2]);
    expect(api.seen[0].body).toHaveProperty('reasoning_effort', 'high');
    expect(api.seen[1].body).not.toHaveProperty('reasoning_effort');
  });

  test('stays without it for the turns of a continued reply', async () => {
    const api = await fake([refusedEffort(), cutOff('part'), ok('rest')]);
    const reply = await chatDetailed(options({ reasoningEffort: 'low' }), transportTo(api.url));
    expect([reply.text, reply.continuations, api.seen.length]).toEqual(['partrest', 1, 3]);
    expect(api.seen[2].body).not.toHaveProperty('reasoning_effort');
  });

  test('is a failure at once when the 400 names another field, whatever its message says', async () => {
    const api = await fake([refusedEffort({ param: 'max_completion_tokens', message: 'reasoning_effort is fine, max_completion_tokens is not' })]);
    expect(await failure(chatDetailed(options({ reasoningEffort: 'high' }), transportTo(api.url)))).toBe('400 reasoning_effort is fine, max_completion_tokens is not');
    expect(api.seen.length).toBe(1);
  });

  test('is a failure at once when the 400 names no field, or names it null', async () => {
    for (const more of [{}, { param: null }]) {
      const api = await fake([refusedEffort(more)]);
      await failure(chatDetailed(options({ reasoningEffort: 'high' }), transportTo(api.url)));
      expect(api.seen.length).toBe(1);
    }
  });

  test('is a failure when the vendor refuses the field in a call that sent none', async () => {
    const api = await fake([refusedEffort()]);
    await failure(chatDetailed(options(), transportTo(api.url)));
    expect(api.seen.length).toBe(1);
  });

  test('is a failure if the second request is refused too, with no third', async () => {
    const api = await fake([refusedEffort(), refusedEffort({ param: 'something_else' })]);
    await failure(chatDetailed(options({ reasoningEffort: 'high' }), transportTo(api.url)));
    expect(api.seen.length).toBe(2);
  });
});
